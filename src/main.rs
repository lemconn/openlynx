mod bootstrap;
mod client_key;
mod console;
mod daemon;
mod gateway;
mod http;
mod personal;
mod serve;
mod upgrade;

use clap::{CommandFactory, Parser, Subcommand};
use std::{ffi::OsString, io::IsTerminal, sync::OnceLock};

pub(crate) fn cli_version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION.get_or_init(|| {
        let musl = if cfg!(all(target_os = "linux", target_env = "musl")) {
            "-musl"
        } else {
            ""
        };
        format!(
            "{} ({}/{}{musl})",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })
}

fn formatted_version_line() -> String {
    format!("{} {}", env!("CARGO_BIN_NAME"), cli_version())
}

#[derive(Parser)]
#[command(
    name = env!("CARGO_BIN_NAME"), version = cli_version(), about,
    override_usage = "openlynx [serve] [OPTIONS]\n       openlynx <COMMAND> [OPTIONS]",
    after_help = "See 'openlynx serve --help' for --config, --model, --database and --listen options."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

impl Cli {
    fn from_args(args: impl IntoIterator<Item = impl Into<OsString>>) -> Result<Self, clap::Error> {
        let mut arguments = args.into_iter().map(Into::into);
        let binary = arguments
            .next()
            .unwrap_or_else(|| env!("CARGO_BIN_NAME").into());
        let arguments = arguments.collect::<Vec<_>>();
        // Let clap validate both spellings with the same serve options.
        let implicit = arguments.first().is_none_or(|arg| {
            arg.as_encoded_bytes().starts_with(b"-")
                && !matches!(arg.to_str(), Some("-h" | "--help" | "-V" | "--version"))
        });
        let console_password = matches!(
            arguments.as_slice(),
            [console, passwd, ..]
                if console == "console" && passwd == "passwd"
        );
        Self::try_parse_from(
            std::iter::once(binary)
                .chain(implicit.then(|| "serve".into()))
                .chain(arguments),
        )
        .map_err(|error| {
            if console_password && error.use_stderr() {
                clap::Error::raw(
                    error.kind(),
                    "invalid console password arguments. Enter the password at the terminal prompt. Run 'openlynx console passwd --help' for usage.",
                )
                .with_cmd(&Self::command())
            } else {
                error
            }
        })
    }
}

#[derive(Subcommand)]
enum Command {
    /// Start the personal SQLite gateway in the foreground, serve a YAML file or serve one model.
    Serve(serve::Options),
    /// Start the personal SQLite gateway in the background.
    Start(daemon::StartOptions),
    /// Stop the background personal SQLite gateway.
    Stop,
    /// Show the status of the background personal SQLite gateway.
    Status,
    /// Restart the background personal SQLite gateway.
    Restart(daemon::RestartOptions),
    /// Upgrade the openlynx binary from GitHub Releases.
    #[command(alias = "update")]
    Upgrade(upgrade::Options),
    /// Print the openlynx version and target platform.
    Version,
    /// Run offline maintenance for the personal console.
    Console(console::Options),
    #[command(name = "__daemon-worker", hide = true)]
    DaemonWorker(daemon::WorkerOptions),
}

pub(crate) fn init_tracing<W>(writer: W, ansi: bool, default_filter: &str)
where
    W: for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static,
{
    use tracing_subscriber::prelude::*;
    let filter = std::env::var("RUST_LOG")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(tracing_subscriber::EnvFilter::new)
        .unwrap_or_else(|| tracing_subscriber::EnvFilter::new(default_filter));
    tracing_subscriber::registry()
        // The SDK emits wire payloads. An independent target filter cannot be
        // overridden by more specific RUST_LOG directives (e.g. rmcp::service).
        .with(tracing_subscriber::filter::filter_fn(|metadata| {
            metadata.target() != "rmcp" && !metadata.target().starts_with("rmcp::")
        }))
        .with(filter)
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(ansi)
                .with_writer(writer),
        )
        .init();
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::from_args(std::env::args_os()).unwrap_or_else(|error| error.exit());
    match cli.command {
        Command::Serve(options) => {
            let stdout_tty = std::io::stdout().is_terminal();
            let interactive = stdout_tty || std::io::stderr().is_terminal();
            let default_filter = if interactive {
                "openlynx=warn"
            } else {
                "openlynx=info"
            };
            init_tracing(std::io::stdout, stdout_tty, default_filter);
            serve::run(options).await
        }
        Command::Start(options) => daemon::start(options).await,
        Command::Stop => daemon::stop().await,
        Command::Status => daemon::status().await,
        Command::Restart(options) => daemon::restart(options).await,
        Command::Upgrade(options) => upgrade::run(options).await,
        Command::Version => {
            println!("{}", formatted_version_line());
            Ok(())
        }
        Command::Console(options) => console::run(options).await,
        Command::DaemonWorker(options) => daemon::run_worker(options).await,
    }
}

async fn shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = terminate.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await
}

#[cfg(test)]
mod console_cli_tests {
    use super::*;

    #[test]
    fn console_and_offline_password_commands_parse_without_a_positional_secret() {
        let cli = Cli::from_args(["openlynx", "console"]).unwrap();
        assert!(matches!(cli.command, Command::Console(_)));
        assert!(
            console::help()
                .render_long_help()
                .to_string()
                .contains("passwd")
        );

        let cli =
            Cli::from_args(["openlynx", "console", "passwd", "--database", "personal.db"]).unwrap();
        assert!(matches!(cli.command, Command::Console(_)));
        assert!(Cli::from_args(["openlynx", "console", "passwd", "--clear"]).is_ok());

        let marker = "accidental-plaintext-marker";
        for argument in [
            marker.to_owned(),
            format!("--clear={marker}"),
            format!("--help={marker}"),
        ] {
            let error = Cli::from_args(["openlynx", "console", "passwd", &argument])
                .err()
                .unwrap();
            assert!(error.use_stderr());
            let rendered = error.to_string();
            assert!(!rendered.contains(marker));
            assert!(rendered.contains("terminal prompt"));
            assert!(rendered.contains("--help"));
        }
        let help = Cli::from_args(["openlynx", "console", "passwd", "--help"])
            .err()
            .unwrap();
        assert_eq!(help.kind(), clap::error::ErrorKind::DisplayHelp);
        assert!(help.to_string().contains("--clear"));
    }

    #[test]
    fn root_help_lists_console_maintenance() {
        let help = Cli::from_args(["openlynx", "--help"])
            .err()
            .unwrap()
            .to_string();
        assert!(help.contains("console"));
        assert!(help.contains("maintenance"));
        assert!(help.contains("openlynx <COMMAND> [OPTIONS]"));
        assert!(help.contains("See 'openlynx serve --help'"));
    }

    #[test]
    fn version_subcommand_matches_version_flags_with_platform() {
        assert!(matches!(
            Cli::from_args(["openlynx", "version"]).unwrap().command,
            Command::Version
        ));
        let expected = formatted_version_line();
        assert!(expected.starts_with(concat!("openlynx ", env!("CARGO_PKG_VERSION"), " (")));
        assert!(expected.ends_with(')'));
        for flag in ["--version", "-V"] {
            let error = Cli::from_args(["openlynx", flag]).err().unwrap();
            assert_eq!(error.kind(), clap::error::ErrorKind::DisplayVersion);
            assert_eq!(error.to_string().trim(), expected);
        }
    }
}
