//! Background lifecycle management for the personal SQLite gateway.

use crate::{personal, serve};
use anyhow::Context;
use clap::Args;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio_util::sync::CancellationToken;
use tracing_subscriber::fmt::MakeWriter;

const RUNTIME_FILE_NAME: &str = "openlynx.json";
const LOCK_FILE_NAME: &str = ".lock";
const LOG_FILE_NAME: &str = "openlynx.log";
const MAX_LOG_BYTES: u64 = 10 * 1024 * 1024;
const MAX_LOG_ARCHIVES: usize = 5;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(15);
const STOP_TIMEOUT: Duration = Duration::from_secs(15);
const READY_POLL_INTERVAL: Duration = Duration::from_millis(25);
const LOCK_STATE_WAIT: Duration = Duration::from_millis(500);
const DEFAULT_LOG_FILTER: &str = "openlynx=info";

#[derive(Args)]
pub(crate) struct StartOptions {
    /// Personal SQLite path (defaults to ~/.openlynx/data/openlynx.db).
    #[arg(long, env = "OPENLYNX_DATABASE", value_name = "PATH")]
    database: Option<PathBuf>,
    #[arg(long, env = "OPENLYNX_LISTEN", default_value = "127.0.0.1:19530")]
    listen: SocketAddr,
    #[arg(long, env = "OPENLYNX_CONCURRENCY", default_value_t = 64)]
    concurrency: usize,
}

#[derive(Args)]
pub(crate) struct RestartOptions {
    /// Personal SQLite path (defaults to the active or default database).
    #[arg(long, env = "OPENLYNX_DATABASE", value_name = "PATH")]
    database: Option<PathBuf>,
    #[arg(long, env = "OPENLYNX_LISTEN")]
    listen: Option<SocketAddr>,
    #[arg(long, env = "OPENLYNX_CONCURRENCY")]
    concurrency: Option<usize>,
}

#[derive(Args)]
pub(crate) struct WorkerOptions {
    #[arg(long, value_name = "PATH")]
    database: PathBuf,
    #[arg(long)]
    listen: SocketAddr,
    #[arg(long)]
    concurrency: usize,
    #[arg(long, value_name = "PATH")]
    ready_file: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct RuntimeState {
    pub(crate) pid: u32,
    pub(crate) version: String,
    pub(crate) started_at_ms: u64,
    pub(crate) listen: SocketAddr,
    pub(crate) concurrency: usize,
    pub(crate) database: PathBuf,
    pub(crate) log_file: PathBuf,
    pub(crate) log_filter: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum ReadyReport {
    Started(RuntimeState),
    Failed { error: String },
}

#[derive(Debug, PartialEq, Eq)]
enum DaemonStatus {
    Stopped,
    Running(RuntimeState),
    LockedWithoutState,
}

struct ReadyFileGuard(PathBuf);

impl Drop for ReadyFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(crate) fn running_background_hint() -> Option<String> {
    match inspect_state().ok()? {
        DaemonStatus::Running(state) => Some(format!(
            "OpenLynx is already running in the background (PID {}, listening on {}). Run 'openlynx status' or 'openlynx stop'.",
            state.pid, state.listen
        )),
        DaemonStatus::LockedWithoutState => Some(
            "OpenLynx background gateway is starting or shutting down. Run 'openlynx status' or 'openlynx stop'."
                .to_owned(),
        ),
        DaemonStatus::Stopped => None,
    }
}

pub(crate) fn active_runtime_state() -> anyhow::Result<Option<RuntimeState>> {
    match inspect_state()? {
        DaemonStatus::Running(state) => Ok(Some(state)),
        DaemonStatus::Stopped => Ok(None),
        DaemonStatus::LockedWithoutState => {
            anyhow::bail!(
                "OpenLynx background gateway is currently starting or stopping; wait a moment and retry."
            )
        }
    }
}

#[cfg(windows)]
pub(crate) async fn stop_for_upgrade() -> anyhow::Result<Option<RuntimeState>> {
    stop_if_running().await
}

pub(crate) async fn start(options: StartOptions) -> anyhow::Result<()> {
    let database = match options.database {
        Some(path) => resolve_user_path(&path)?,
        None => personal::prepare_default_database()?,
    };
    let log_filter = current_log_filter();
    start_with_config(database, options.listen, options.concurrency, log_filter).await
}

pub(crate) async fn status() -> anyhow::Result<()> {
    match inspect_state()? {
        DaemonStatus::Stopped => {
            println!("Status: stopped");
        }
        DaemonStatus::LockedWithoutState => {
            println!("Status: starting or stopping (runtime metadata unavailable)");
        }
        DaemonStatus::Running(state) => {
            let origin = serve::local_origin(state.listen);
            let ready = probe_ready(&origin).await;
            let current_version = env!("CARGO_PKG_VERSION");
            let state_label = if ready {
                "running (ready)"
            } else {
                "running (not ready)"
            };
            println!("Status: {state_label}");
            println!("PID: {}", state.pid);
            if state.version == current_version {
                println!("Version: {}", state.version);
            } else {
                println!(
                    "Version: {} (current binary is {}; run 'openlynx restart' to apply)",
                    state.version, current_version
                );
            }
            println!(
                "Uptime: {}",
                format_uptime(now_ms().saturating_sub(state.started_at_ms))
            );
            println!("Listen: {}", state.listen);
            println!("Console: {origin}/console/");
            println!("Database: {}", state.database.display());
            println!("Logs: {}", state.log_file.display());
        }
    }
    Ok(())
}

pub(crate) async fn stop() -> anyhow::Result<()> {
    if let Some(state) = stop_if_running().await? {
        println!("OpenLynx stopped (PID {}).", state.pid);
    } else {
        println!("OpenLynx is not running in the background.");
    }
    Ok(())
}

pub(crate) async fn restart(options: RestartOptions) -> anyhow::Result<()> {
    let previous = stop_if_running().await?;
    let database = match options.database {
        Some(path) => resolve_user_path(&path)?,
        None => match &previous {
            Some(state) => state.database.clone(),
            None => personal::prepare_default_database()?,
        },
    };
    let listen = options
        .listen
        .or_else(|| env_listen().ok().flatten())
        .or_else(|| previous.as_ref().map(|state| state.listen))
        .unwrap_or_else(|| SocketAddr::from(([127, 0, 0, 1], 19530)));
    let concurrency = options
        .concurrency
        .or_else(|| env_concurrency().ok().flatten())
        .or_else(|| previous.as_ref().map(|state| state.concurrency))
        .unwrap_or(64);
    let log_filter = std::env::var("RUST_LOG")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| previous.as_ref().map(|state| state.log_filter.clone()))
        .unwrap_or_else(|| DEFAULT_LOG_FILTER.to_owned());

    start_with_config(database, listen, concurrency, log_filter).await
}

pub(crate) async fn run_worker(options: WorkerOptions) -> anyhow::Result<()> {
    let run_dir = personal::prepare_openlynx_subdir("run")?;
    let logs_dir = personal::prepare_openlynx_subdir("logs")?;
    let lock_path = run_dir.join(LOCK_FILE_NAME);
    let lock_file = open_private_rw(&lock_path)?;
    match lock_file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            let message = "OpenLynx is already running in the background.";
            let _ = write_ready_report(
                &options.ready_file,
                &ReadyReport::Failed {
                    error: message.to_owned(),
                },
            );
            anyhow::bail!(message);
        }
        Err(TryLockError::Error(error)) => {
            let message = format!("Could not acquire daemon lock: {error}");
            let _ = write_ready_report(
                &options.ready_file,
                &ReadyReport::Failed {
                    error: message.clone(),
                },
            );
            return Err(error).context("Could not acquire daemon lock");
        }
    }

    let log_file = logs_dir.join(LOG_FILE_NAME);
    let writer = RollingLogWriter::new(log_file.clone(), MAX_LOG_BYTES, MAX_LOG_ARCHIVES)?;
    crate::init_tracing(writer, false, DEFAULT_LOG_FILTER);

    let log_filter = current_log_filter();
    let runtime_path = run_dir.join(RUNTIME_FILE_NAME);
    let shutdown = CancellationToken::new();

    #[cfg(windows)]
    let stop_flag = run_dir.join(format!(".stop-{}", std::process::id()));
    #[cfg(windows)]
    {
        let _ = fs::remove_file(&stop_flag);
        let flag = stop_flag.clone();
        let token = shutdown.clone();
        tokio::spawn(async move {
            while !token.is_cancelled() {
                if flag.exists() {
                    token.cancel();
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        });
    }

    let serve_options = serve::Options {
        config: None,
        model: None,
        api_base: None,
        database: Some(options.database),
        listen: options.listen,
        concurrency: options.concurrency,
    };

    let mut reported_ready = false;
    let mut on_ready = |listen: SocketAddr, db_path: &Path| -> anyhow::Result<()> {
        let state = RuntimeState {
            pid: std::process::id(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            started_at_ms: now_ms(),
            listen,
            concurrency: options.concurrency,
            database: db_path.to_path_buf(),
            log_file: log_file.clone(),
            log_filter: log_filter.clone(),
        };
        write_json_atomic(&runtime_path, &state)?;
        write_ready_report(&options.ready_file, &ReadyReport::Started(state))?;
        reported_ready = true;
        Ok(())
    };

    let result = serve::run_with_daemon(
        serve_options,
        Some(serve::DaemonHooks {
            on_ready: &mut on_ready,
            shutdown,
        }),
    )
    .await;

    if let Err(ref error) = result {
        tracing::error!(target: "openlynx::daemon", error = %format!("{error:#}"), "Background gateway failed");
        if !reported_ready {
            let _ = write_ready_report(
                &options.ready_file,
                &ReadyReport::Failed {
                    error: format!("{error:#}"),
                },
            );
        }
    }

    let _ = fs::remove_file(&runtime_path);
    #[cfg(windows)]
    let _ = fs::remove_file(&stop_flag);
    drop(lock_file);
    result
}

async fn start_with_config(
    database: PathBuf,
    listen: SocketAddr,
    concurrency: usize,
    log_filter: String,
) -> anyhow::Result<()> {
    if let DaemonStatus::Running(state) = inspect_state()? {
        anyhow::bail!(
            "OpenLynx is already running in the background (PID {}, listening on {}). Run 'openlynx status' or 'openlynx stop'.",
            state.pid,
            state.listen
        );
    }

    let home = personal::openlynx_home()?;
    personal::ensure_private_dir(&home)?;
    let _logs_dir = personal::prepare_openlynx_subdir("logs")?;
    let run_dir = personal::prepare_openlynx_subdir("run")?;
    if let Some(parent) = database.parent()
        && !parent.as_os_str().is_empty()
    {
        if parent == home.join("data") {
            let _ = personal::prepare_openlynx_subdir("data")?;
        } else {
            fs::create_dir_all(parent).with_context(|| {
                format!("Could not create database directory {}", parent.display())
            })?;
        }
    }

    let ready_path = run_dir.join(format!(".ready-{:016x}.json", rand::random::<u64>()));
    {
        let _ = open_private_rw(&ready_path)?;
    }
    let _ready_guard = ReadyFileGuard(ready_path.clone());

    let executable = std::env::current_exe().context("Could not locate the openlynx binary")?;
    let mut command = Command::new(executable);
    command
        .arg("__daemon-worker")
        .arg("--database")
        .arg(&database)
        .arg("--listen")
        .arg(listen.to_string())
        .arg("--concurrency")
        .arg(concurrency.to_string())
        .arg("--ready-file")
        .arg(&ready_path)
        .env("RUST_LOG", &log_filter)
        .current_dir(&home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    configure_detached(&mut command);

    let mut child = command
        .spawn()
        .context("Could not start background OpenLynx process")?;
    let deadline = Instant::now() + STARTUP_TIMEOUT;

    loop {
        if let Ok(contents) = fs::read_to_string(&ready_path)
            && !contents.trim().is_empty()
            && let Ok(report) = serde_json::from_str::<ReadyReport>(&contents)
        {
            match report {
                ReadyReport::Started(state) => {
                    let origin = serve::local_origin(state.listen);
                    println!("OpenLynx started in background.");
                    println!("PID: {}", state.pid);
                    println!("Listen: {}", state.listen);
                    println!("Console: {origin}/console/");
                    println!("Database: {}", state.database.display());
                    println!("Logs: {}", state.log_file.display());
                    return Ok(());
                }
                ReadyReport::Failed { error } => {
                    let _ = child.try_wait();
                    anyhow::bail!("{error}");
                }
            }
        }

        if let Some(status) = child
            .try_wait()
            .context("Failed while waiting for background OpenLynx process")?
        {
            anyhow::bail!(
                "OpenLynx background process exited before becoming ready ({status}). Check logs in {}",
                home.join("logs").join(LOG_FILE_NAME).display()
            );
        }

        if Instant::now() >= deadline {
            let _ = terminate_pid(child.id());
            let _ = child.wait();
            anyhow::bail!(
                "Timed out waiting for OpenLynx background process to become ready. Check logs in {}",
                home.join("logs").join(LOG_FILE_NAME).display()
            );
        }

        tokio::time::sleep(READY_POLL_INTERVAL).await;
    }
}

async fn stop_if_running() -> anyhow::Result<Option<RuntimeState>> {
    match inspect_state()? {
        DaemonStatus::Stopped => Ok(None),
        DaemonStatus::LockedWithoutState => {
            anyhow::bail!(
                "OpenLynx background lock is held without runtime metadata; wait a moment and retry 'openlynx status'."
            );
        }
        DaemonStatus::Running(state) => {
            request_stop(&state)?;
            let run_dir = personal::openlynx_home()?.join("run");
            let lock_path = run_dir.join(LOCK_FILE_NAME);
            let runtime_path = run_dir.join(RUNTIME_FILE_NAME);
            let deadline = Instant::now() + STOP_TIMEOUT;
            #[cfg(windows)]
            let mut forced = false;

            loop {
                let lock_file = OpenOptions::new().read(true).write(true).open(&lock_path);
                match lock_file {
                    Ok(file) => match file.try_lock() {
                        Ok(()) => {
                            let _ = fs::remove_file(&runtime_path);
                            drop(file);
                            return Ok(Some(state));
                        }
                        Err(TryLockError::WouldBlock) => {}
                        Err(TryLockError::Error(error)) => {
                            return Err(error).context("Could not inspect daemon lock");
                        }
                    },
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        let _ = fs::remove_file(&runtime_path);
                        return Ok(Some(state));
                    }
                    Err(error) => return Err(error).context("Could not open daemon lock"),
                }

                #[cfg(windows)]
                if !forced && Instant::now() + Duration::from_secs(3) >= deadline {
                    forced = true;
                    let _ = terminate_pid(state.pid);
                }

                if Instant::now() >= deadline {
                    anyhow::bail!(
                        "Timed out waiting for OpenLynx background process (PID {}) to stop.",
                        state.pid
                    );
                }
                tokio::time::sleep(READY_POLL_INTERVAL).await;
            }
        }
    }
}

fn inspect_state() -> anyhow::Result<DaemonStatus> {
    let run_dir = personal::openlynx_home()?.join("run");
    inspect_state_in_dir(&run_dir)
}

fn inspect_state_in_dir(run_dir: &Path) -> anyhow::Result<DaemonStatus> {
    if !run_dir.exists() {
        return Ok(DaemonStatus::Stopped);
    }

    let lock_path = run_dir.join(LOCK_FILE_NAME);
    let runtime_path = run_dir.join(RUNTIME_FILE_NAME);

    let lock_file = match OpenOptions::new().read(true).write(true).open(&lock_path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let _ = fs::remove_file(&runtime_path);
            return Ok(DaemonStatus::Stopped);
        }
        Err(error) => return Err(error).context("Could not inspect daemon lock file"),
    };

    match lock_file.try_lock() {
        Ok(()) => {
            // The kernel lock is free, so any leftover metadata file belongs to a dead process.
            let _ = fs::remove_file(&runtime_path);
            drop(lock_file);
            Ok(DaemonStatus::Stopped)
        }
        Err(TryLockError::WouldBlock) => {
            let deadline = Instant::now() + LOCK_STATE_WAIT;
            loop {
                match fs::read_to_string(&runtime_path) {
                    Ok(contents) => match serde_json::from_str::<RuntimeState>(&contents) {
                        Ok(state) => return Ok(DaemonStatus::Running(state)),
                        Err(_) if Instant::now() < deadline => {}
                        Err(_) => return Ok(DaemonStatus::LockedWithoutState),
                    },
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        if Instant::now() >= deadline {
                            return Ok(DaemonStatus::LockedWithoutState);
                        }
                    }
                    Err(error) => {
                        return Err(error).context("Could not read runtime state file");
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        Err(TryLockError::Error(error)) => Err(error).context("Could not probe daemon lock status"),
    }
}

fn resolve_user_path(path: &Path) -> anyhow::Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()
            .context("Could not resolve current working directory")?
            .join(path))
    }
}

fn current_log_filter() -> String {
    std::env::var("RUST_LOG")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_LOG_FILTER.to_owned())
}

fn env_listen() -> anyhow::Result<Option<SocketAddr>> {
    match std::env::var("OPENLYNX_LISTEN") {
        Ok(value) if !value.trim().is_empty() => {
            Ok(Some(value.parse().with_context(|| {
                format!("Invalid OPENLYNX_LISTEN value: {value}")
            })?))
        }
        _ => Ok(None),
    }
}

fn env_concurrency() -> anyhow::Result<Option<usize>> {
    match std::env::var("OPENLYNX_CONCURRENCY") {
        Ok(value) if !value.trim().is_empty() => {
            Ok(Some(value.parse().with_context(|| {
                format!("Invalid OPENLYNX_CONCURRENCY value: {value}")
            })?))
        }
        _ => Ok(None),
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn format_uptime(elapsed_ms: u64) -> String {
    let total_secs = elapsed_ms / 1000;
    let days = total_secs / 86_400;
    let hours = (total_secs % 86_400) / 3_600;
    let minutes = (total_secs % 3_600) / 60;
    let seconds = total_secs % 60;
    if days > 0 {
        format!("{days}d {hours}h {minutes}m")
    } else if hours > 0 {
        format!("{hours}h {minutes}m {seconds}s")
    } else if minutes > 0 {
        format!("{minutes}m {seconds}s")
    } else {
        format!("{seconds}s")
    }
}

async fn probe_ready(origin: &str) -> bool {
    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .no_proxy()
        .build()
    else {
        return false;
    };
    client
        .get(format!("{origin}/readyz"))
        .send()
        .await
        .is_ok_and(|response| response.status().is_success())
}

fn open_private_rw(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> anyhow::Result<()> {
    let parent = path
        .parent()
        .context("Target JSON path does not have a parent directory")?;
    let temp = parent.join(format!(
        ".{}.tmp-{:016x}",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("state"),
        rand::random::<u64>()
    ));
    let bytes = serde_json::to_vec_pretty(value)?;
    let mut options = OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| -> io::Result<()> {
        let mut file = options.open(&temp)?;
        file.write_all(&bytes)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result.with_context(|| format!("Could not write {}", path.display()))
}

fn write_ready_report(path: &Path, report: &ReadyReport) -> anyhow::Result<()> {
    write_json_atomic(path, report)
}

#[cfg(unix)]
fn configure_detached(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    unsafe {
        command.pre_exec(|| {
            rustix::process::setsid().map_err(io::Error::from)?;
            Ok(())
        });
    }
}

#[cfg(windows)]
fn configure_detached(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    command.creation_flags(CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS);
}

#[cfg(unix)]
fn request_stop(state: &RuntimeState) -> anyhow::Result<()> {
    use rustix::process::{Pid, Signal, kill_process};
    let pid = i32::try_from(state.pid)
        .ok()
        .and_then(Pid::from_raw)
        .context("Invalid daemon PID")?;
    kill_process(pid, Signal::TERM).context("Could not send stop signal to OpenLynx")?;
    Ok(())
}

#[cfg(windows)]
fn request_stop(state: &RuntimeState) -> anyhow::Result<()> {
    let run_dir = personal::openlynx_home()?.join("run");
    let flag = run_dir.join(format!(".stop-{}", state.pid));
    fs::write(&flag, b"stop\n").context("Could not signal OpenLynx background process")?;
    Ok(())
}

#[cfg(unix)]
fn terminate_pid(pid: u32) -> io::Result<()> {
    use rustix::process::{Pid, Signal, kill_process};
    if let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) {
        kill_process(pid, Signal::KILL).map_err(io::Error::from)?;
    }
    Ok(())
}

#[cfg(windows)]
fn terminate_pid(pid: u32) -> io::Result<()> {
    const PROCESS_TERMINATE: u32 = 0x0001;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, process_id: u32) -> *mut core::ffi::c_void;
        fn TerminateProcess(process: *mut core::ffi::c_void, exit_code: u32) -> i32;
        fn CloseHandle(object: *mut core::ffi::c_void) -> i32;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let ok = TerminateProcess(handle, 1);
        let err = if ok == 0 {
            Some(io::Error::last_os_error())
        } else {
            None
        };
        CloseHandle(handle);
        match err {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }
}

struct RollingLogState {
    path: PathBuf,
    file: Option<File>,
    written: u64,
    max_bytes: u64,
    max_archives: usize,
}

impl RollingLogState {
    fn open_append(path: &Path) -> io::Result<(File, u64)> {
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(path)?;
        let len = file.metadata()?.len();
        Ok((file, len))
    }

    fn rotate_if_needed(&mut self) -> io::Result<()> {
        if self.written < self.max_bytes {
            return Ok(());
        }
        if let Some(mut current) = self.file.take() {
            let _ = current.flush();
            drop(current);
        }
        for index in (1..=self.max_archives).rev() {
            let source = if index == 1 {
                self.path.clone()
            } else {
                archive_path(&self.path, index - 1)
            };
            if !source.exists() {
                continue;
            }
            let target = archive_path(&self.path, index);
            if target.exists() {
                let _ = fs::remove_file(&target);
            }
            fs::rename(&source, &target)?;
        }
        let (file, written) = Self::open_append(&self.path)?;
        self.file = Some(file);
        self.written = written;
        Ok(())
    }

    fn write_bytes(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.file.is_none() {
            let (file, written) = Self::open_append(&self.path)?;
            self.file = Some(file);
            self.written = written;
        }
        let file = self.file.as_mut().expect("log file opened");
        let n = file.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(file) = self.file.as_mut() {
            file.flush()?;
        }
        Ok(())
    }
}

fn archive_path(base: &Path, index: usize) -> PathBuf {
    PathBuf::from(format!("{}.{index}", base.display()))
}

#[derive(Clone)]
struct RollingLogWriter {
    state: Arc<Mutex<RollingLogState>>,
}

impl RollingLogWriter {
    fn new(path: PathBuf, max_bytes: u64, max_archives: usize) -> anyhow::Result<Self> {
        let (file, written) = RollingLogState::open_append(&path)
            .with_context(|| format!("Could not open log file {}", path.display()))?;
        Ok(Self {
            state: Arc::new(Mutex::new(RollingLogState {
                path,
                file: Some(file),
                written,
                max_bytes: max_bytes.max(1),
                max_archives,
            })),
        })
    }
}

struct RollingLogGuard {
    state: Arc<Mutex<RollingLogState>>,
}

impl Write for RollingLogGuard {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.write_bytes(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.flush()
    }
}

impl<'a> MakeWriter<'a> for RollingLogWriter {
    type Writer = RollingLogGuard;

    fn make_writer(&'a self) -> Self::Writer {
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let _ = state.rotate_if_needed();
        }
        RollingLogGuard {
            state: self.state.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::error::ErrorKind;

    #[test]
    fn daemon_subcommands_parse_without_breaking_implicit_serve() {
        for args in [
            &["openlynx", "start"][..],
            &["openlynx", "start", "--listen", "127.0.0.1:19531"],
            &[
                "openlynx",
                "start",
                "--database",
                "custom.db",
                "--concurrency",
                "32",
            ],
            &["openlynx", "stop"],
            &["openlynx", "status"],
            &["openlynx", "restart"],
            &["openlynx", "restart", "--listen", "127.0.0.1:19532"],
        ] {
            let cli = crate::Cli::from_args(args).unwrap();
            assert!(!matches!(cli.command, crate::Command::Serve(_)));
        }
        assert!(matches!(
            crate::Cli::from_args(["openlynx"]).unwrap().command,
            crate::Command::Serve(_)
        ));
        assert!(matches!(
            crate::Cli::from_args(["openlynx", "--listen", "127.0.0.1:19531"])
                .unwrap()
                .command,
            crate::Command::Serve(_)
        ));
        let hidden = crate::Cli::from_args(["openlynx", "--help"]).err().unwrap();
        assert_eq!(hidden.kind(), ErrorKind::DisplayHelp);
        let help = hidden.to_string();
        assert!(help.contains("start"));
        assert!(help.contains("stop"));
        assert!(help.contains("status"));
        assert!(help.contains("restart"));
        assert!(!help.contains("__daemon-worker"));
    }

    #[test]
    fn rolling_log_writer_rotates_by_size_and_caps_archives() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(LOG_FILE_NAME);
        let writer = RollingLogWriter::new(path.clone(), 40, 3).unwrap();

        for i in 0..8 {
            let mut guard = writer.make_writer();
            writeln!(guard, "event-{i:02}-payload-line-0123456789").unwrap();
            guard.flush().unwrap();
        }

        assert!(path.exists());
        assert!(archive_path(&path, 1).exists());
        assert!(archive_path(&path, 2).exists());
        assert!(archive_path(&path, 3).exists());
        assert!(!archive_path(&path, 4).exists());

        let current = fs::read_to_string(&path).unwrap();
        assert!(current.contains("event-07-payload-line-0123456789"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn stale_runtime_file_is_cleaned_without_signaling_live_unrelated_pid() {
        let dir = tempfile::tempdir().unwrap();
        let run_dir = dir.path().join("run");
        fs::create_dir_all(&run_dir).unwrap();
        let lock_file = open_private_rw(&run_dir.join(LOCK_FILE_NAME)).unwrap();
        drop(lock_file);

        let runtime_path = run_dir.join(RUNTIME_FILE_NAME);
        let stale = RuntimeState {
            pid: std::process::id(),
            version: "0.0.0".to_owned(),
            started_at_ms: 1,
            listen: SocketAddr::from(([127, 0, 0, 1], 19530)),
            concurrency: 64,
            database: dir.path().join("openlynx.db"),
            log_file: dir.path().join("openlynx.log"),
            log_filter: DEFAULT_LOG_FILTER.to_owned(),
        };
        write_json_atomic(&runtime_path, &stale).unwrap();
        assert!(runtime_path.exists());

        assert_eq!(
            inspect_state_in_dir(&run_dir).unwrap(),
            DaemonStatus::Stopped
        );
        assert!(!runtime_path.exists());
    }
}
