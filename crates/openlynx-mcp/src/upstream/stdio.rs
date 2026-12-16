//! Generation-owned on-demand resident stdio MCP process supervisor.
use super::{Operation, filter_allowed_tools, is_tool_allowed};
use crate::{
    config::{Config, Server},
    error,
};
use futures::StreamExt;
use rmcp::{
    ClientHandler, RoleClient, RoleServer,
    model::*,
    service::{
        ClientInitializeError, ClientLifecycleMode, Peer, PeerRequestOptions, RequestContext,
        RunningService, serve_client_with_lifecycle_and_ct,
    },
    transport::Transport,
};
use serde_json::Value;
#[cfg(windows)]
use std::path::{Path, PathBuf};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    io,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncWriteExt, BufWriter},
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command},
    sync::{Mutex as AsyncMutex, Notify},
    task::JoinHandle,
    time::Instant,
};
use tokio_util::{
    codec::{FramedRead, LinesCodec},
    sync::CancellationToken,
};

const RELAY_META_KEY: &str = "__openlynx_relay_id";
const MAX_STDERR_LINE_BYTES: usize = 4096;
const GRACEFUL_EOF_TIMEOUT: Duration = Duration::from_secs(2);
const SIGTERM_WAIT_TIMEOUT: Duration = Duration::from_millis(500);

/// Kernel-agnostic lifecycle handle for one stdio MCP service in a generation.
#[derive(Clone)]
pub struct StdioLifecycle {
    inner: Arc<WorkerInner>,
}

impl StdioLifecycle {
    pub fn id(&self) -> &str {
        &self.inner.id
    }

    pub fn activate(&self) {
        self.inner.active.store(true, Ordering::Release);
    }

    pub fn begin_stop(&self) {
        self.inner.begin_stop();
    }

    pub async fn wait_stopped(
        &self,
        deadline: Instant,
        cancel: CancellationToken,
    ) -> Result<(), String> {
        self.inner.wait_stopped(deadline, cancel).await
    }
}

#[derive(Clone)]
pub(crate) struct WorkerHandle {
    inner: Arc<WorkerInner>,
}

impl WorkerHandle {
    pub(crate) fn new(id: String, server: Server, config: Arc<Config>) -> Self {
        Self {
            inner: Arc::new(WorkerInner {
                id,
                server,
                config,
                active: AtomicBool::new(false),
                stopping: AtomicBool::new(false),
                stop_token: CancellationToken::new(),
                spawn_lock: AsyncMutex::new(()),
                session: Mutex::new(None),
                reap_started: AtomicBool::new(false),
                reap_done: AtomicBool::new(false),
                reap_notify: Notify::new(),
                reap_error: Mutex::new(None),
            }),
        }
    }

    pub(crate) fn lifecycle(&self) -> StdioLifecycle {
        StdioLifecycle {
            inner: self.inner.clone(),
        }
    }
}

struct WorkerInner {
    id: String,
    server: Server,
    config: Arc<Config>,
    active: AtomicBool,
    stopping: AtomicBool,
    stop_token: CancellationToken,
    spawn_lock: AsyncMutex<()>,
    session: Mutex<Option<Arc<ResidentSession>>>,
    reap_started: AtomicBool,
    reap_done: AtomicBool,
    reap_notify: Notify,
    reap_error: Mutex<Option<String>>,
}

impl Drop for WorkerInner {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        self.stop_token.cancel();
        if let Some(session) = self.session.lock().unwrap().take() {
            session.force_kill_sync();
        }
        self.reap_done.store(true, Ordering::Release);
        self.reap_notify.notify_waiters();
    }
}

impl WorkerInner {
    fn begin_stop(self: &Arc<Self>) {
        self.stopping.store(true, Ordering::Release);
        self.stop_token.cancel();
        if self.reap_started.swap(true, Ordering::AcqRel) {
            return;
        }
        let session = self.session.lock().unwrap().take();
        let Some(session) = session else {
            self.reap_done.store(true, Ordering::Release);
            self.reap_notify.notify_waiters();
            return;
        };
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let inner = self.clone();
            handle.spawn(async move {
                let result = session.shutdown(GRACEFUL_EOF_TIMEOUT).await;
                if let Err(err) = result {
                    *inner.reap_error.lock().unwrap() = Some(err);
                }
                inner.reap_done.store(true, Ordering::Release);
                inner.reap_notify.notify_waiters();
            });
        } else {
            session.force_kill_sync();
            self.reap_done.store(true, Ordering::Release);
            self.reap_notify.notify_waiters();
        }
    }

    async fn wait_stopped(
        self: &Arc<Self>,
        deadline: Instant,
        cancel: CancellationToken,
    ) -> Result<(), String> {
        self.begin_stop();
        loop {
            if self.reap_done.load(Ordering::Acquire) {
                return self.reap_error.lock().unwrap().clone().map_or(Ok(()), Err);
            }
            let notified = self.reap_notify.notified();
            if self.reap_done.load(Ordering::Acquire) {
                return self.reap_error.lock().unwrap().clone().map_or(Ok(()), Err);
            }
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err("MCP stdio cleanup cancelled".into()),
                _ = tokio::time::sleep_until(deadline) => return Err("MCP stdio cleanup deadline exceeded".into()),
                _ = notified => {}
            }
        }
    }

    fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::Acquire) || self.stop_token.is_cancelled()
    }

    async fn ensure_session(
        self: &Arc<Self>,
        cancel: &CancellationToken,
        deadline: Instant,
    ) -> Result<Arc<ResidentSession>, ErrorData> {
        if self.is_stopping() {
            return Err(error::upstream());
        }
        if let Some(existing) = self.live_session() {
            return Ok(existing);
        }
        let _guard = tokio::select! {
            biased;
            _ = self.stop_token.cancelled() => return Err(error::upstream()),
            _ = cancel.cancelled() => return Err(error::upstream()),
            _ = tokio::time::sleep_until(deadline) => return Err(error::upstream()),
            guard = self.spawn_lock.lock() => guard,
        };
        if self.is_stopping() {
            return Err(error::upstream());
        }
        if let Some(existing) = self.live_session() {
            return Ok(existing);
        }
        if let Some(dead) = self.session.lock().unwrap().take() {
            tokio::spawn(async move {
                let _ = dead.shutdown(Duration::from_millis(200)).await;
            });
        }
        let spawned = ResidentSession::spawn(
            self.id.clone(),
            self.server.clone(),
            self.config.clone(),
            self.stop_token.child_token(),
            cancel,
            deadline,
        )
        .await?;
        if self.is_stopping() {
            tokio::spawn(async move {
                let _ = spawned.shutdown(Duration::from_millis(200)).await;
            });
            return Err(error::upstream());
        }
        let session = Arc::new(spawned);
        *self.session.lock().unwrap() = Some(session.clone());
        Ok(session)
    }

    fn live_session(&self) -> Option<Arc<ResidentSession>> {
        let guard = self.session.lock().unwrap();
        let session = guard.as_ref()?;
        if session.is_usable() {
            Some(session.clone())
        } else {
            None
        }
    }

    fn evict_if_same(&self, target: &Arc<ResidentSession>) {
        let mut guard = self.session.lock().unwrap();
        let same = guard
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, target));
        if same && let Some(evicted) = guard.take() {
            tokio::spawn(async move {
                let _ = evicted.shutdown(Duration::from_millis(200)).await;
            });
        }
    }
}

struct ProgressRelay {
    next_id: AtomicU64,
    pending_relays: Mutex<HashMap<u64, (Peer<RoleServer>, ProgressToken)>>,
    by_sdk_token: Mutex<HashMap<ProgressToken, (Peer<RoleServer>, ProgressToken)>>,
    token_by_req_id: Mutex<HashMap<RequestId, ProgressToken>>,
}

impl ProgressRelay {
    fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            pending_relays: Mutex::new(HashMap::new()),
            by_sdk_token: Mutex::new(HashMap::new()),
            token_by_req_id: Mutex::new(HashMap::new()),
        }
    }

    fn register_pending(&self, peer: Peer<RoleServer>, client_token: ProgressToken) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.pending_relays
            .lock()
            .unwrap()
            .insert(id, (peer, client_token));
        id
    }

    fn remove_pending(&self, id: u64) {
        self.pending_relays.lock().unwrap().remove(&id);
    }

    fn bind_outgoing(&self, message: &mut ClientJsonRpcMessage) {
        let JsonRpcMessage::Request(request) = message else {
            return;
        };
        let Some(relay_id) = request
            .request
            .get_meta_mut()
            .0
            .remove(RELAY_META_KEY)
            .and_then(|value| value.as_u64())
        else {
            return;
        };
        let Some(binding) = self.pending_relays.lock().unwrap().remove(&relay_id) else {
            return;
        };
        if let Some(sdk_token) = request.request.get_meta().get_progress_token() {
            self.by_sdk_token
                .lock()
                .unwrap()
                .insert(sdk_token.clone(), binding);
            self.token_by_req_id
                .lock()
                .unwrap()
                .insert(request.id.clone(), sdk_token);
        }
    }

    fn finish_request(&self, id: &RequestId) {
        if let Some(sdk_token) = self.token_by_req_id.lock().unwrap().remove(id) {
            self.by_sdk_token.lock().unwrap().remove(&sdk_token);
        }
    }

    fn resolve_progress(
        &self,
        sdk_token: &ProgressToken,
    ) -> Option<(Peer<RoleServer>, ProgressToken)> {
        self.by_sdk_token.lock().unwrap().get(sdk_token).cloned()
    }
}

struct RelayGuard {
    relay: Arc<ProgressRelay>,
    relay_id: Option<u64>,
}

impl Drop for RelayGuard {
    fn drop(&mut self) {
        if let Some(id) = self.relay_id.take() {
            self.relay.remove_pending(id);
        }
    }
}

struct BoundedStdioTransport {
    lines: FramedRead<ChildStdout, LinesCodec>,
    stdin: Arc<AsyncMutex<Option<BufWriter<ChildStdin>>>>,
    relay: Arc<ProgressRelay>,
    exited: Arc<AtomicBool>,
}

impl BoundedStdioTransport {
    fn new(
        stdout: ChildStdout,
        stdin: ChildStdin,
        max_frame_bytes: usize,
        relay: Arc<ProgressRelay>,
        exited: Arc<AtomicBool>,
    ) -> Self {
        Self {
            lines: FramedRead::new(stdout, LinesCodec::new_with_max_length(max_frame_bytes)),
            stdin: Arc::new(AsyncMutex::new(Some(BufWriter::new(stdin)))),
            relay,
            exited,
        }
    }
}

impl Transport<RoleClient> for BoundedStdioTransport {
    type Error = io::Error;

    fn send(
        &mut self,
        mut item: ClientJsonRpcMessage,
    ) -> impl std::future::Future<Output = Result<(), Self::Error>> + Send + 'static {
        self.relay.bind_outgoing(&mut item);
        let stdin = self.stdin.clone();
        let exited = self.exited.clone();
        async move {
            let mut encoded = serde_json::to_vec(&item)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            encoded.push(b'\n');
            let mut guard = stdin.lock().await;
            let Some(writer) = guard.as_mut() else {
                return Err(io::Error::new(
                    io::ErrorKind::NotConnected,
                    "stdio transport is closed",
                ));
            };
            if let Err(err) = writer.write_all(&encoded).await {
                exited.store(true, Ordering::Release);
                return Err(err);
            }
            if let Err(err) = writer.flush().await {
                exited.store(true, Ordering::Release);
                return Err(err);
            }
            Ok(())
        }
    }

    async fn receive(&mut self) -> Option<ServerJsonRpcMessage> {
        loop {
            let line = match self.lines.next().await {
                Some(Ok(line)) => line,
                Some(Err(err)) => {
                    tracing::warn!(target: "openlynx::mcp::stdio", error = %err, "MCP stdio stdout framing failed");
                    self.exited.store(true, Ordering::Release);
                    return None;
                }
                None => {
                    self.exited.store(true, Ordering::Release);
                    return None;
                }
            };
            let trimmed = line
                .strip_prefix('\u{FEFF}')
                .unwrap_or(&line)
                .trim_end_matches('\r');
            if trimmed.is_empty() {
                continue;
            }
            let message = match serde_json::from_str::<ServerJsonRpcMessage>(trimmed) {
                Ok(message) => message,
                Err(err) => {
                    if matches!(
                        err.classify(),
                        serde_json::error::Category::Syntax | serde_json::error::Category::Eof
                    ) {
                        tracing::debug!(target: "openlynx::mcp::stdio", "Ignoring non-JSON line on stdio stdout");
                        continue;
                    }
                    tracing::debug!(target: "openlynx::mcp::stdio", error = %err, "Ignoring unparsable stdio MCP message");
                    continue;
                }
            };
            match &message {
                ServerJsonRpcMessage::Response(response) => {
                    self.relay.finish_request(&response.id);
                    return Some(message);
                }
                ServerJsonRpcMessage::Error(err) => {
                    if let Some(id) = &err.id {
                        self.relay.finish_request(id);
                    }
                    return Some(message);
                }
                ServerJsonRpcMessage::Notification(JsonRpcNotification {
                    notification: ServerNotification::ProgressNotification(progress),
                    ..
                }) => {
                    if let Some((peer, client_token)) =
                        self.relay.resolve_progress(&progress.params.progress_token)
                    {
                        let mut params = progress.params.clone();
                        params.progress_token = client_token;
                        let _ = peer.notify_progress(params).await;
                    }
                    continue;
                }
                _ => return Some(message),
            }
        }
    }

    async fn close(&mut self) -> Result<(), Self::Error> {
        let writer = self.stdin.lock().await.take();
        drop(writer);
        Ok(())
    }
}

struct StdioClient;
impl ClientHandler for StdioClient {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(
            ClientCapabilities::default(),
            Implementation::new("openlynx", env!("CARGO_PKG_VERSION")),
        )
        .with_protocol_version(ProtocolVersion::V_2025_11_25)
    }
}

struct ResidentSession {
    service_id: String,
    client: RunningService<RoleClient, StdioClient>,
    relay: Arc<ProgressRelay>,
    stdin_handle: Arc<AsyncMutex<Option<BufWriter<ChildStdin>>>>,
    child: AsyncMutex<Option<Child>>,
    #[cfg(unix)]
    pgid: Option<i32>,
    session_ct: CancellationToken,
    exited: Arc<AtomicBool>,
    stderr_task: Mutex<Option<JoinHandle<()>>>,
}

impl ResidentSession {
    fn is_usable(&self) -> bool {
        !self.exited.load(Ordering::Acquire) && !self.client.is_closed()
    }

    async fn spawn(
        service_id: String,
        server: Server,
        config: Arc<Config>,
        stop_ct: CancellationToken,
        req_cancel: &CancellationToken,
        deadline: Instant,
    ) -> Result<Self, ErrorData> {
        match Self::spawn_with_mode(
            &service_id,
            &server,
            &config,
            stop_ct.clone(),
            req_cancel,
            deadline,
            ClientLifecycleMode::Initialize,
        )
        .await
        {
            Ok(session) => Ok(session),
            Err(SpawnOutcome::LegacyUnsupported) => Self::spawn_with_mode(
                &service_id,
                &server,
                &config,
                stop_ct,
                req_cancel,
                deadline,
                ClientLifecycleMode::Discover {
                    preferred_versions: vec![ProtocolVersion::V_2026_07_28],
                },
            )
            .await
            .map_err(|_| error::upstream()),
            Err(SpawnOutcome::Failed) => Err(error::upstream()),
        }
    }

    async fn spawn_with_mode(
        service_id: &str,
        server: &Server,
        config: &Config,
        stop_ct: CancellationToken,
        req_cancel: &CancellationToken,
        deadline: Instant,
        mode: ClientLifecycleMode,
    ) -> Result<Self, SpawnOutcome> {
        let command_name = server.command.as_deref().ok_or(SpawnOutcome::Failed)?;
        let mut child = spawn_child(command_name, &server.args, &server.env, server.cwd.as_deref())
            .map_err(|err| {
                tracing::warn!(target: "openlynx::mcp::stdio", service = service_id, error = %err, "Failed to spawn stdio MCP command");
                SpawnOutcome::Failed
            })?;
        #[cfg(unix)]
        let pgid = child.id().and_then(|pid| i32::try_from(pid).ok());
        let Some(stdin) = child.stdin.take() else {
            let _ = child.kill().await;
            return Err(SpawnOutcome::Failed);
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill().await;
            return Err(SpawnOutcome::Failed);
        };
        let stderr_task = child.stderr.take().map(|stderr| {
            let redacted_secrets: Vec<String> = server
                .env
                .values()
                .filter(|v| !v.is_empty())
                .cloned()
                .collect();
            let id = service_id.to_owned();
            tokio::spawn(drain_stderr(id, stderr, redacted_secrets))
        });

        let relay = Arc::new(ProgressRelay::new());
        let exited = Arc::new(AtomicBool::new(false));
        let transport = BoundedStdioTransport::new(
            stdout,
            stdin,
            config.max_frame_bytes,
            relay.clone(),
            exited.clone(),
        );
        let stdin_handle = transport.stdin.clone();
        let session_ct = stop_ct.child_token();
        let connect =
            serve_client_with_lifecycle_and_ct(StdioClient, transport, mode, session_ct.clone());
        let connect_result = tokio::select! {
            biased;
            _ = stop_ct.cancelled() => Err(SpawnOutcome::Failed),
            _ = req_cancel.cancelled() => Err(SpawnOutcome::Failed),
            _ = tokio::time::sleep_until(deadline) => Err(SpawnOutcome::Failed),
            result = connect => match result {
                Ok(client) => Ok(client),
                Err(ClientInitializeError::JsonRpcError(err))
                    if err.code == ErrorCode::METHOD_NOT_FOUND =>
                {
                    Err(SpawnOutcome::LegacyUnsupported)
                }
                Err(err) => {
                    tracing::warn!(target: "openlynx::mcp::stdio", service = service_id, error = %err, "MCP stdio handshake failed");
                    Err(SpawnOutcome::Failed)
                }
            },
        };
        let client = match connect_result {
            Ok(client) => client,
            Err(outcome) => {
                session_ct.cancel();
                let _ = stdin_handle.lock().await.take();
                #[cfg(unix)]
                terminate_unix_process_group(pgid, rustix::process::Signal::KILL);
                let _ = child.kill().await;
                let _ = child.wait().await;
                if let Some(task) = stderr_task {
                    task.abort();
                }
                return Err(outcome);
            }
        };
        Ok(Self {
            service_id: service_id.to_owned(),
            client,
            relay,
            stdin_handle,
            child: AsyncMutex::new(Some(child)),
            #[cfg(unix)]
            pgid,
            session_ct,
            exited,
            stderr_task: Mutex::new(stderr_task),
        })
    }

    async fn shutdown(&self, graceful_budget: Duration) -> Result<(), String> {
        self.exited.store(true, Ordering::Release);
        self.session_ct.cancel();
        let _ = self.stdin_handle.lock().await.take();

        let mut child_guard = self.child.lock().await;
        let Some(mut child) = child_guard.take() else {
            return Ok(());
        };
        let result = match tokio::time::timeout(graceful_budget, child.wait()).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(err)) => Err(format!("wait failed for {}: {err}", self.service_id)),
            Err(_) => {
                #[cfg(unix)]
                {
                    terminate_unix_process_group(self.pgid, rustix::process::Signal::TERM);
                    if tokio::time::timeout(SIGTERM_WAIT_TIMEOUT, child.wait())
                        .await
                        .is_err()
                    {
                        terminate_unix_process_group(self.pgid, rustix::process::Signal::KILL);
                        let _ = child.kill().await;
                        let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
                    }
                    Ok(())
                }
                #[cfg(not(unix))]
                {
                    let _ = child.kill().await;
                    let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
                    Ok(())
                }
            }
        };
        if let Some(task) = self.stderr_task.lock().unwrap().take() {
            task.abort();
        }
        result
    }

    fn force_kill_sync(&self) {
        self.exited.store(true, Ordering::Release);
        self.session_ct.cancel();
        if let Ok(mut guard) = self.stdin_handle.try_lock() {
            let _ = guard.take();
        }
        #[cfg(unix)]
        terminate_unix_process_group(self.pgid, rustix::process::Signal::KILL);
        if let Ok(mut guard) = self.child.try_lock()
            && let Some(mut child) = guard.take()
        {
            let _ = child.start_kill();
        }
        if let Some(task) = self.stderr_task.lock().unwrap().take() {
            task.abort();
        }
    }
}

enum SpawnOutcome {
    LegacyUnsupported,
    Failed,
}

async fn drain_stderr(service_id: String, stderr: ChildStderr, secrets: Vec<String>) {
    let mut lines = FramedRead::new(
        stderr,
        LinesCodec::new_with_max_length(MAX_STDERR_LINE_BYTES),
    );
    while let Some(next) = lines.next().await {
        match next {
            Ok(mut line) => {
                for secret in &secrets {
                    if line.contains(secret) {
                        line = line.replace(secret, "[redacted]");
                    }
                }
                if !line.trim().is_empty() {
                    tracing::debug!(target: "openlynx::mcp::stdio", service = %service_id, stderr = %line, "MCP stdio stderr");
                }
            }
            Err(_) => break,
        }
    }
}

#[cfg(unix)]
fn terminate_unix_process_group(pgid: Option<i32>, signal: rustix::process::Signal) {
    let Some(pgid) = pgid.and_then(rustix::process::Pid::from_raw) else {
        return;
    };
    let _ = rustix::process::kill_process_group(pgid, signal);
}

fn spawn_child(
    command: &str,
    args: &[String],
    env: &std::collections::BTreeMap<String, String>,
    cwd: Option<&str>,
) -> io::Result<Child> {
    let mut effective_env: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(k, _)| {
            !k.to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("OPENLYNX_")
        })
        .collect();
    for (k, v) in env {
        effective_env.retain(|(existing, _)| !env_key_matches(existing, k));
        effective_env.push((OsString::from(k), OsString::from(v)));
    }

    let mut cmd = Command::new(command);
    cmd.args(args)
        .env_clear()
        .envs(effective_env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }

    match cmd.spawn() {
        Ok(child) => Ok(child),
        #[cfg(windows)]
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let Some(resolved) = resolve_windows_command(command, &effective_env) else {
                return Err(err);
            };
            let mut retry = Command::new(resolved);
            retry
                .args(args)
                .env_clear()
                .envs(effective_env.iter().map(|(k, v)| (k, v)))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            if let Some(cwd) = cwd {
                retry.current_dir(cwd);
            }
            use std::os::windows::process::CommandExt;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            retry.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
            retry.spawn()
        }
        Err(err) => Err(err),
    }
}

fn env_key_matches(existing: &OsString, candidate: &str) -> bool {
    #[cfg(windows)]
    {
        existing.to_string_lossy().eq_ignore_ascii_case(candidate)
    }
    #[cfg(not(windows))]
    {
        existing == candidate
    }
}

#[cfg(windows)]
fn resolve_windows_command(
    command: &str,
    effective_env: &[(OsString, OsString)],
) -> Option<PathBuf> {
    let path = Path::new(command);
    if path.extension().is_some() || path.components().count() > 1 {
        return None;
    }
    let path_var = effective_env
        .iter()
        .find(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case("PATH"))
        .map(|(_, v)| v.as_os_str())?;
    let pathext = effective_env
        .iter()
        .find(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case("PATHEXT"))
        .map(|(_, v)| v.to_string_lossy().into_owned())
        .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".to_owned());
    let exts: Vec<&str> = pathext.split(';').filter(|s| !s.is_empty()).collect();
    for dir in std::env::split_paths(path_var) {
        for ext in &exts {
            let candidate = dir.join(format!("{command}{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

async fn send_request(
    session: &ResidentSession,
    request: ClientRequest,
    peer: &Peer<RoleServer>,
    client_token: Option<ProgressToken>,
    cancel: &CancellationToken,
    deadline: Instant,
) -> Result<ServerResult, ErrorData> {
    let mut options = PeerRequestOptions::no_options();
    let _guard = if let Some(token) = client_token {
        let relay_id = session.relay.register_pending(peer.clone(), token);
        let mut meta = RequestMetaObject::default();
        meta.0.insert(RELAY_META_KEY.into(), Value::from(relay_id));
        options.meta = Some(meta);
        Some(RelayGuard {
            relay: session.relay.clone(),
            relay_id: Some(relay_id),
        })
    } else {
        None
    };

    let mut handle = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(error::upstream()),
        _ = tokio::time::sleep_until(deadline) => return Err(error::upstream()),
        result = session.client.peer().send_request_with_option(request, options) => {
            result.map_err(error::service)?
        }
    };
    let req_id = handle.id.clone();
    tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            session.relay.finish_request(&req_id);
            let _ = handle.cancel(Some("downstream cancelled".into())).await;
            Err(error::upstream())
        }
        _ = tokio::time::sleep_until(deadline) => {
            session.relay.finish_request(&req_id);
            let _ = handle.cancel(Some("request deadline exceeded".into())).await;
            Err(error::upstream())
        }
        result = &mut handle.rx => match result {
            Ok(inner) => inner.map_err(error::service),
            Err(_) => Err(error::upstream()),
        }
    }
}

pub(super) async fn run(
    config: Arc<Config>,
    server: Server,
    worker: WorkerHandle,
    operation: Operation,
    context: RequestContext<RoleServer>,
    deadline: Instant,
) -> Result<ServerResult, ErrorData> {
    let cancel = context.ct;
    let peer = context.peer;
    let client_token = context.meta.get_progress_token();
    let session = worker.inner.ensure_session(&cancel, deadline).await?;

    let outcome = match operation {
        Operation::List(mut params) => {
            if let Some(params) = &mut params {
                params.meta = None;
            }
            let result = send_request(
                &session,
                ClientRequest::ListToolsRequest(ListToolsRequest {
                    method: Default::default(),
                    params,
                    extensions: Default::default(),
                }),
                &peer,
                client_token,
                &cancel,
                deadline,
            )
            .await;
            match result {
                Ok(ServerResult::ListToolsResult(mut list)) => {
                    check_response_size(&list, config.max_response_bytes)?;
                    filter_allowed_tools(&server, &mut list);
                    Ok(ServerResult::ListToolsResult(list))
                }
                Ok(_) => Err(error::upstream()),
                Err(err) => Err(err),
            }
        }
        Operation::Call(mut params, headers) => {
            if !is_tool_allowed(&server, params.name.as_ref()) {
                return Err(ErrorData::invalid_request("Tool access denied", None));
            }
            let mut cursor = None;
            let mut seen = HashSet::new();
            loop {
                let page_res = send_request(
                    &session,
                    ClientRequest::ListToolsRequest(ListToolsRequest {
                        method: Default::default(),
                        params: Some(PaginatedRequestParams::default().with_cursor(cursor)),
                        extensions: Default::default(),
                    }),
                    &peer,
                    None,
                    &cancel,
                    deadline,
                )
                .await;
                let ServerResult::ListToolsResult(page) = page_res? else {
                    return Err(error::upstream());
                };
                check_response_size(&page, config.max_response_bytes)?;
                if let Some(tool) = page.tools.iter().find(|tool| tool.name == params.name) {
                    crate::headers::validate_params(
                        &headers,
                        params.arguments.as_ref(),
                        &tool.input_schema,
                    )?;
                    break;
                }
                cursor = page.next_cursor;
                if cursor.as_ref().is_none_or(|c| !seen.insert(c.clone())) {
                    return Err(ErrorData::invalid_params("Tool unavailable", None));
                }
            }
            params.meta = None;
            let result = send_request(
                &session,
                ClientRequest::CallToolRequest(CallToolRequest::new(params)),
                &peer,
                client_token,
                &cancel,
                deadline,
            )
            .await;
            match result {
                Ok(ServerResult::CallToolResult(call_result)) => {
                    check_response_size(&call_result, config.max_response_bytes)?;
                    Ok(ServerResult::CallToolResult(call_result))
                }
                Ok(ServerResult::InputRequiredResult(_))
                | Ok(ServerResult::CreateTaskResult(_)) => Err(ErrorData::internal_error(
                    "Upstream returned an unsupported MCP capability",
                    None,
                )),
                Ok(_) => Err(error::upstream()),
                Err(err) => Err(err),
            }
        }
    };

    if !session.is_usable() {
        worker.inner.evict_if_same(&session);
    }
    outcome
}

fn check_response_size<T: serde::Serialize>(value: &T, limit: usize) -> Result<(), ErrorData> {
    struct Budget(usize);
    impl io::Write for Budget {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0 = self
                .0
                .checked_sub(buf.len())
                .ok_or(io::ErrorKind::FileTooLarge)?;
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    serde_json::to_writer(Budget(limit), value).map_err(|_| error::upstream())
}
