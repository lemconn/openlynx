use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::ConnectEnv;

/// Collect binary search directories from `PATH` and common user CLI manager locations.
pub(crate) fn collect_search_paths(home_dir: &Path, isolated: bool) -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    let mut dirs = Vec::new();
    let mut push = |path: PathBuf| {
        if !path.as_os_str().is_empty() && seen.insert(path.clone()) {
            dirs.push(path);
        }
    };

    if let Some(raw_path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&raw_path) {
            if !should_skip_path_dir(&dir) {
                push(dir);
            }
        }
    }

    // User-local CLI manager directories under home_dir (safe even in isolated mode).
    for rel in [
        ".local/bin",
        ".bun/bin",
        ".npm-global/bin",
        ".cargo/bin",
        ".volta/bin",
        ".local/share/pnpm",
    ] {
        push(home_dir.join(rel));
    }

    // nvm versions under ~/.nvm/versions/node/*/bin
    let nvm_versions = home_dir.join(".nvm/versions/node");
    if let Ok(entries) = std::fs::read_dir(nvm_versions) {
        for entry in entries.flatten() {
            let bin = entry.path().join("bin");
            if bin.is_dir() {
                push(bin);
            }
        }
    }

    if !isolated {
        if let Some(pnpm_home) = std::env::var_os("PNPM_HOME").filter(|v| !v.is_empty()) {
            let p = PathBuf::from(pnpm_home);
            push(p.join("bin"));
            push(p);
        }
        if let Some(volta_home) = std::env::var_os("VOLTA_HOME").filter(|v| !v.is_empty()) {
            push(PathBuf::from(volta_home).join("bin"));
        }
        #[cfg(unix)]
        {
            push(PathBuf::from("/opt/homebrew/bin"));
            push(PathBuf::from("/usr/local/bin"));
        }
    }

    dirs
}

/// Collect desktop application bundle directories.
pub(crate) fn collect_app_dirs(home_dir: &Path, isolated: bool) -> Vec<PathBuf> {
    if isolated {
        return Vec::new();
    }
    let mut dirs = Vec::new();
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/Applications"));
        dirs.push(home_dir.join("Applications"));
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = home_dir;
    }
    dirs
}

fn should_skip_path_dir(dir: &Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        let normalized = dir
            .to_string_lossy()
            .replace('/', "\\")
            .to_ascii_lowercase();
        normalized
            .trim_end_matches('\\')
            .ends_with("\\microsoft\\windowsapps")
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = dir;
        false
    }
}

/// Find the first executable matching `name` in `env.search_paths`.
pub(crate) fn find_binary(env: &ConnectEnv, name: &str) -> Option<PathBuf> {
    for dir in &env.search_paths {
        #[cfg(unix)]
        {
            let candidate = dir.join(name);
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
        #[cfg(windows)]
        {
            for ext in ["", ".exe", ".cmd", ".bat"] {
                let candidate = dir.join(format!("{name}{ext}"));
                if is_executable(&candidate) {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// Check if a desktop bundle (e.g. `Codex.app`, `Antigravity.app`) exists in `env.app_dirs`.
pub(crate) fn has_app_bundle(env: &ConnectEnv, bundle_name: &str) -> bool {
    env.app_dirs
        .iter()
        .any(|dir| dir.join(bundle_name).exists())
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}
