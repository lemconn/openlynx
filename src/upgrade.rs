//! Self-upgrade command for the OpenLynx binary.

use crate::daemon;
use anyhow::Context;
use clap::Args;
use futures::StreamExt;
use reqwest::{Client, Url, redirect};
use sha2::{Digest, Sha256};
use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const DEFAULT_RELEASE_BASE_URL: &str = "https://github.com/lemconn/openlynx/releases";
const CHECKSUM_MANIFEST: &str = "SHA256SUMS.txt";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Args, Clone, Debug, Default)]
pub(crate) struct Options {
    /// Only check whether a newer release is available without modifying the binary.
    #[arg(long)]
    pub(crate) check: bool,
    /// Install a specific release version (e.g. 2.0.0 or v2.0.0) instead of the latest release.
    #[arg(long, value_name = "VERSION", conflicts_with = "check")]
    pub(crate) version: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

struct StageGuard(Option<PathBuf>);

impl StageGuard {
    fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for StageGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

pub(crate) async fn run(options: Options) -> anyhow::Result<()> {
    let exe_path = resolve_executable_path()?;
    cleanup_previous_windows_binary(&exe_path);

    let current = parse_version(env!("CARGO_PKG_VERSION"))?;
    let base_url = release_base_url()?;
    let client = build_http_client(&base_url)?;

    if options.check {
        let latest = fetch_latest_version(&client, &base_url).await?;
        if latest > current {
            println!("Current version: v{current}");
            println!("Latest version: v{latest}");
            println!("Run 'openlynx upgrade' to install v{latest}.");
        } else {
            println!("OpenLynx is up to date (v{current}).");
        }
        return Ok(());
    }

    let target = match options.version {
        Some(raw) => {
            let requested = parse_version(&raw)?;
            if requested == current {
                println!("OpenLynx v{current} is already installed.");
                return Ok(());
            }
            requested
        }
        None => {
            let latest = fetch_latest_version(&client, &base_url).await?;
            if latest <= current {
                println!("OpenLynx is up to date (v{current}).");
                return Ok(());
            }
            latest
        }
    };

    let asset = current_platform_asset()?;
    let exe_dir = exe_path
        .parent()
        .context("Could not determine the directory containing the openlynx binary")?;
    let (stage_path, stage_file) = create_staging_file(exe_dir)?;
    let mut stage_guard = StageGuard::new(stage_path.clone());

    let manifest_url = format!("{base_url}/download/v{target}/{CHECKSUM_MANIFEST}");
    let manifest_text = fetch_text(&client, &manifest_url)
        .await
        .with_context(|| format!("Could not download {CHECKSUM_MANIFEST} for v{target}"))?;
    let expected_hash = parse_checksum_manifest(&manifest_text, asset)?;

    let asset_url = format!("{base_url}/download/v{target}/{asset}");
    download_and_verify(&client, &asset_url, stage_file, &expected_hash)
        .await
        .with_context(|| format!("Could not download and verify {asset} for v{target}"))?;

    let restarted = install_staged_binary(&stage_path, &exe_path, &mut stage_guard).await?;

    println!(
        "Upgraded OpenLynx from v{current} to v{target} ({}).",
        exe_path.display()
    );
    if let Some(listen) = restarted {
        println!("Restarted background gateway on {listen}.");
    }
    Ok(())
}

fn parse_version(raw: &str) -> anyhow::Result<SemVer> {
    let trimmed = raw.trim();
    let stripped = trimmed.strip_prefix('v').unwrap_or(trimmed);
    let mut parts = stripped.split('.');
    let Some(major_str) = parts.next() else {
        anyhow::bail!("VERSION must be X.Y.Z or vX.Y.Z");
    };
    let Some(minor_str) = parts.next() else {
        anyhow::bail!("VERSION must be X.Y.Z or vX.Y.Z");
    };
    let Some(patch_str) = parts.next() else {
        anyhow::bail!("VERSION must be X.Y.Z or vX.Y.Z");
    };
    if parts.next().is_some()
        || [major_str, minor_str, patch_str]
            .iter()
            .any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
    {
        anyhow::bail!("VERSION must be X.Y.Z or vX.Y.Z");
    }
    Ok(SemVer {
        major: major_str.parse().context("Invalid major version number")?,
        minor: minor_str.parse().context("Invalid minor version number")?,
        patch: patch_str.parse().context("Invalid patch version number")?,
    })
}

fn release_base_url() -> anyhow::Result<String> {
    let raw = std::env::var("OPENLYNX_RELEASE_BASE_URL")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_RELEASE_BASE_URL.to_owned());
    let parsed =
        Url::parse(&raw).with_context(|| format!("Invalid OPENLYNX_RELEASE_BASE_URL: {raw}"))?;
    anyhow::ensure!(
        matches!(parsed.scheme(), "http" | "https"),
        "OPENLYNX_RELEASE_BASE_URL must use http:// or https://"
    );
    Ok(raw.trim_end_matches('/').to_owned())
}

fn build_http_client(base_url: &str) -> anyhow::Result<Client> {
    let mut builder = Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .user_agent(concat!("openlynx/", env!("CARGO_PKG_VERSION")))
        .redirect(redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 10 {
                return attempt.error("Too many redirects while resolving latest release");
            }
            if attempt.url().path().contains("/tag/") {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }));
    if is_loopback_url(base_url) {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .context("Could not initialize HTTP client for upgrade")
}

fn is_loopback_url(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    match parsed.host_str() {
        Some("localhost") | Some("127.0.0.1") | Some("[::1]") | Some("::1") => true,
        Some(host) => host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback()),
        None => false,
    }
}

async fn fetch_latest_version(client: &Client, base_url: &str) -> anyhow::Result<SemVer> {
    let latest_url = format!("{base_url}/latest");
    let response = client
        .get(&latest_url)
        .send()
        .await
        .with_context(|| format!("Could not query latest release at {latest_url}"))?;

    let location_url = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|location| response.url().join(location).ok());

    if let Some(target_url) = location_url.as_ref().or(Some(response.url()))
        && let Some(tag) = extract_tag_from_url(target_url)
    {
        return parse_version(tag);
    }

    if !response.status().is_success() && !response.status().is_redirection() {
        anyhow::bail!(
            "Failed to check latest release (HTTP {}) at {latest_url}",
            response.status()
        );
    }

    anyhow::bail!(
        "Could not determine latest release version from {}",
        response.url()
    )
}

fn extract_tag_from_url(url: &Url) -> Option<&str> {
    let mut segments = url.path_segments()?;
    while let Some(segment) = segments.next() {
        if segment == "tag" {
            return segments.next().filter(|value| !value.is_empty());
        }
    }
    None
}

async fn fetch_text(client: &Client, url: &str) -> anyhow::Result<String> {
    let response = client.get(url).send().await?;
    let status = response.status();
    if !status.is_success() {
        anyhow::bail!("HTTP {status} from {url}");
    }
    response
        .text()
        .await
        .context("Could not read response body")
}

fn parse_checksum_manifest(manifest: &str, asset: &str) -> anyhow::Result<String> {
    let mut matched: Option<&str> = None;
    for line in manifest.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let Some((digest, rest)) = line.split_once(' ') else {
            continue;
        };
        let filename = rest
            .strip_prefix(' ')
            .or_else(|| rest.strip_prefix('*'))
            .unwrap_or(rest);
        if filename == asset {
            anyhow::ensure!(
                digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()),
                "Invalid SHA-256 digest for {asset} in {CHECKSUM_MANIFEST}"
            );
            anyhow::ensure!(
                matched.is_none(),
                "Duplicate SHA-256 entry for {asset} in {CHECKSUM_MANIFEST}"
            );
            matched = Some(digest);
        }
    }
    matched
        .map(|digest| digest.to_ascii_lowercase())
        .with_context(|| format!("No SHA-256 entry found for {asset} in {CHECKSUM_MANIFEST}"))
}

async fn download_and_verify(
    client: &Client,
    url: &str,
    mut file: File,
    expected_hex: &str,
) -> anyhow::Result<()> {
    let response = client.get(url).send().await?;
    let status = response.status();
    if !status.is_success() {
        anyhow::bail!("HTTP {status} from {url}");
    }

    let mut hasher = Sha256::new();
    let mut total_bytes: u64 = 0;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.context("Download stream interrupted")?;
        file.write_all(&bytes)
            .context("Could not write downloaded binary to staging file")?;
        hasher.update(&bytes);
        total_bytes += bytes.len() as u64;
    }

    anyhow::ensure!(total_bytes > 0, "Downloaded binary from {url} was empty");
    file.flush()?;
    file.sync_all()?;
    drop(file);

    let actual_hex = format!("{:x}", hasher.finalize());
    anyhow::ensure!(
        actual_hex == expected_hex,
        "SHA-256 verification failed for downloaded binary (expected {expected_hex}, got {actual_hex})"
    );
    Ok(())
}

fn resolve_executable_path() -> anyhow::Result<PathBuf> {
    let exe = std::env::current_exe().context("Could not locate the openlynx binary")?;
    Ok(fs::canonicalize(&exe).unwrap_or(exe))
}

fn create_staging_file(exe_dir: &Path) -> anyhow::Result<(PathBuf, File)> {
    let stage_path = exe_dir.join(format!(
        ".openlynx-upgrade-{:016x}.tmp",
        rand::random::<u64>()
    ));
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o755);
    }
    let file = options.open(&stage_path).map_err(|error| {
        if error.kind() == io::ErrorKind::PermissionDenied {
            anyhow::anyhow!(
                "Cannot write to {} (permission denied). Re-run with write access to that directory.",
                exe_dir.display()
            )
        } else {
            anyhow::Error::new(error).context(format!(
                "Could not create staging file in {}",
                exe_dir.display()
            ))
        }
    })?;
    Ok((stage_path, file))
}

#[cfg(unix)]
async fn install_staged_binary(
    stage_path: &Path,
    exe_path: &Path,
    stage_guard: &mut StageGuard,
) -> anyhow::Result<Option<std::net::SocketAddr>> {
    let running = daemon::active_runtime_state()?;
    fs::rename(stage_path, exe_path).with_context(|| {
        format!(
            "Could not replace {} with the upgraded binary",
            exe_path.display()
        )
    })?;
    stage_guard.disarm();

    if let Some(prev) = running {
        let output = Command::new(exe_path)
            .arg("restart")
            .arg("--database")
            .arg(&prev.database)
            .arg("--listen")
            .arg(prev.listen.to_string())
            .arg("--concurrency")
            .arg(prev.concurrency.to_string())
            .env("RUST_LOG", &prev.log_filter)
            .output()
            .context("Upgraded binary succeeded, but failed to restart background gateway")?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!(
                "Upgraded binary succeeded, but restarting the background gateway failed: {}",
                stderr.trim()
            );
        }
        Ok(Some(prev.listen))
    } else {
        Ok(None)
    }
}

#[cfg(windows)]
async fn install_staged_binary(
    stage_path: &Path,
    exe_path: &Path,
    stage_guard: &mut StageGuard,
) -> anyhow::Result<Option<std::net::SocketAddr>> {
    let running = daemon::stop_for_upgrade().await?;
    let old_path = windows_old_binary_path(exe_path);
    let _ = fs::remove_file(&old_path);

    fs::rename(exe_path, &old_path).with_context(|| {
        format!(
            "Could not move running binary {} aside for upgrade",
            exe_path.display()
        )
    })?;

    if let Err(error) = fs::rename(stage_path, exe_path) {
        let _ = fs::rename(&old_path, exe_path);
        return Err(error)
            .with_context(|| format!("Could not place upgraded binary at {}", exe_path.display()));
    }
    stage_guard.disarm();
    let _ = fs::remove_file(&old_path);

    if let Some(prev) = running {
        let output = Command::new(exe_path)
            .arg("start")
            .arg("--database")
            .arg(&prev.database)
            .arg("--listen")
            .arg(prev.listen.to_string())
            .arg("--concurrency")
            .arg(prev.concurrency.to_string())
            .env("RUST_LOG", &prev.log_filter)
            .output()
            .context("Upgraded binary succeeded, but failed to start background gateway")?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!(
                "Upgraded binary succeeded, but starting the background gateway failed: {}",
                stderr.trim()
            );
        }
        Ok(Some(prev.listen))
    } else {
        Ok(None)
    }
}

fn cleanup_previous_windows_binary(exe_path: &Path) {
    #[cfg(windows)]
    {
        let _ = fs::remove_file(windows_old_binary_path(exe_path));
    }
    #[cfg(not(windows))]
    let _ = exe_path;
}

#[cfg(windows)]
fn windows_old_binary_path(exe_path: &Path) -> PathBuf {
    let parent = exe_path.parent().unwrap_or_else(|| Path::new("."));
    parent.join(".openlynx-old.exe")
}

fn current_platform_asset() -> anyhow::Result<&'static str> {
    let is_musl = cfg!(all(target_os = "linux", target_env = "musl"));
    platform_asset_for(std::env::consts::OS, std::env::consts::ARCH, is_musl)
}

fn platform_asset_for(os: &str, arch: &str, is_musl: bool) -> anyhow::Result<&'static str> {
    match (os, arch, is_musl) {
        ("linux", "x86_64", true) => Ok("openlynx-linux-x86_64-musl"),
        ("linux", "x86_64", false) => Ok("openlynx-linux-x86_64"),
        ("linux", "aarch64", true) => Ok("openlynx-linux-aarch64-musl"),
        ("linux", "aarch64", false) => Ok("openlynx-linux-aarch64"),
        ("macos", "x86_64", _) => Ok("openlynx-macos-x86_64"),
        ("macos", "aarch64", _) => Ok("openlynx-macos-aarch64"),
        ("windows", "x86_64", _) => Ok("openlynx-windows-x86_64.exe"),
        ("windows", "aarch64", _) => Ok("openlynx-windows-arm64.exe"),
        _ => anyhow::bail!("Unsupported platform for self-upgrade: {os}/{arch}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::error::ErrorKind;

    #[test]
    fn cli_parses_upgrade_and_update_alias() {
        for subcommand in ["upgrade", "update"] {
            let cli = crate::Cli::from_args(["openlynx", subcommand]).unwrap();
            assert!(matches!(cli.command, crate::Command::Upgrade(_)));

            let cli = crate::Cli::from_args(["openlynx", subcommand, "--check"]).unwrap();
            let crate::Command::Upgrade(opts) = cli.command else {
                panic!("expected upgrade command");
            };
            assert!(opts.check);
            assert!(opts.version.is_none());

            let cli =
                crate::Cli::from_args(["openlynx", subcommand, "--version", "2.0.0"]).unwrap();
            let crate::Command::Upgrade(opts) = cli.command else {
                panic!("expected upgrade command");
            };
            assert!(!opts.check);
            assert_eq!(opts.version.as_deref(), Some("2.0.0"));

            let conflict =
                crate::Cli::from_args(["openlynx", subcommand, "--check", "--version", "2.0.0"])
                    .err()
                    .unwrap();
            assert_eq!(conflict.kind(), ErrorKind::ArgumentConflict);
        }
    }

    #[test]
    fn platform_assets_match_all_release_targets() {
        assert_eq!(
            platform_asset_for("linux", "x86_64", false).unwrap(),
            "openlynx-linux-x86_64"
        );
        assert_eq!(
            platform_asset_for("linux", "x86_64", true).unwrap(),
            "openlynx-linux-x86_64-musl"
        );
        assert_eq!(
            platform_asset_for("linux", "aarch64", false).unwrap(),
            "openlynx-linux-aarch64"
        );
        assert_eq!(
            platform_asset_for("linux", "aarch64", true).unwrap(),
            "openlynx-linux-aarch64-musl"
        );
        assert_eq!(
            platform_asset_for("macos", "x86_64", false).unwrap(),
            "openlynx-macos-x86_64"
        );
        assert_eq!(
            platform_asset_for("macos", "aarch64", false).unwrap(),
            "openlynx-macos-aarch64"
        );
        assert_eq!(
            platform_asset_for("windows", "x86_64", false).unwrap(),
            "openlynx-windows-x86_64.exe"
        );
        assert_eq!(
            platform_asset_for("windows", "aarch64", false).unwrap(),
            "openlynx-windows-arm64.exe"
        );
        assert!(platform_asset_for("freebsd", "x86_64", false).is_err());
    }

    #[test]
    fn version_parsing_and_numeric_comparison() {
        let v1_9 = parse_version("1.9.0").unwrap();
        let v1_10 = parse_version("v1.10.0").unwrap();
        assert!(v1_10 > v1_9);
        assert_eq!(v1_10.to_string(), "1.10.0");

        for bad in ["", "2.0", "2.0.0.1", "v2.0.0-beta", "../2.0.0", "2.a.0"] {
            assert!(parse_version(bad).is_err(), "expected {bad:?} to fail");
        }
    }

    #[test]
    fn checksum_manifest_extracts_exact_asset_and_rejects_duplicates_or_invalid_hashes() {
        let asset = "openlynx-macos-aarch64";
        let valid_hash = "0123456789abcdef".repeat(4);
        let manifest = format!(
            "{}  openlynx-linux-x86_64\n{}  {asset}\n",
            "a".repeat(64),
            valid_hash.to_ascii_uppercase()
        );
        assert_eq!(
            parse_checksum_manifest(&manifest, asset).unwrap(),
            valid_hash
        );

        let bsd_manifest = format!("{valid_hash} *{asset}\n");
        assert_eq!(
            parse_checksum_manifest(&bsd_manifest, asset).unwrap(),
            valid_hash
        );

        assert!(parse_checksum_manifest(&manifest, "openlynx-windows-x86_64.exe").is_err());

        let dup_manifest = format!("{valid_hash}  {asset}\n{valid_hash}  {asset}\n");
        assert!(parse_checksum_manifest(&dup_manifest, asset).is_err());

        let bad_hash = format!("not-a-hex-digest  {asset}\n");
        assert!(parse_checksum_manifest(&bad_hash, asset).is_err());
    }
}
