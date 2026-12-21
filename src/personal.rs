//! Coordinate durable SQLite saves with local gateway activation.
mod catalog;
mod connect;
mod database;
mod http;
mod logs;
mod session;
mod usage;
mod web;

use database::Database;
pub(crate) use http::mount;
pub(crate) use logs::Recorder;

use crate::{bootstrap, client_key, gateway::GatewayRuntime};
use anyhow::Context;
use openlynx_config::gateway::StoredConfig;
use openlynx_control::{
    Error,
    personal::{
        Store,
        resources::{self, Kind},
    },
};
use openlynx_kernel::{Candidate, Host};
use serde_json::Value;
use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::Mutex;
use tokio_util::{sync::CancellationToken, task::TaskTracker};

pub(crate) fn openlynx_home() -> anyhow::Result<PathBuf> {
    Ok(std::env::home_dir()
        .context("could not find the user home directory")?
        .join(".openlynx"))
}

pub(crate) fn ensure_private_dir(directory: &std::path::Path) -> anyhow::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        builder.mode(0o700);
        builder.recursive(true).create(directory)?;
        let metadata = std::fs::metadata(directory)?;
        anyhow::ensure!(
            metadata.uid() == rustix::process::geteuid().as_raw() && metadata.mode() & 0o022 == 0,
            "OpenLynx directory must be owned by the current user and writable only by its owner"
        );
    }
    #[cfg(not(unix))]
    builder.recursive(true).create(directory)?;
    Ok(())
}

pub(crate) fn prepare_openlynx_subdir(name: &str) -> anyhow::Result<PathBuf> {
    let home = openlynx_home()?;
    ensure_private_dir(&home)?;
    let subdir = home.join(name);
    ensure_private_dir(&subdir)?;
    Ok(subdir)
}

pub(crate) fn default_database_path() -> anyhow::Result<PathBuf> {
    Ok(openlynx_home()?.join("data").join("openlynx.db"))
}

pub(crate) fn prepare_default_database() -> anyhow::Result<PathBuf> {
    Ok(prepare_openlynx_subdir("data")?.join("openlynx.db"))
}

struct Managed {
    writable: bool,
    config: StoredConfig,
}

pub(crate) struct Console {
    state: Mutex<Managed>,
    sessions: Mutex<session::Sessions>,
    database: Arc<Database>,
    application: Arc<bootstrap::Application>,
    host: Arc<Host<GatewayRuntime>>,
    origin: String,
    connect_dir: PathBuf,
    connect_lock: Mutex<()>,
    usage_sync_lock: Mutex<()>,
    shutdown: CancellationToken,
    tasks: TaskTracker,
}

fn resolve_connect_dir(db_path: &std::path::Path) -> anyhow::Result<PathBuf> {
    if default_database_path().is_ok_and(|default_db| default_db == db_path) {
        return prepare_openlynx_subdir("connect");
    }
    let parent = db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    let stem = db_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("openlynx.db");
    let dir = parent.join(format!("{stem}.connect"));
    ensure_private_dir(&dir)?;
    Ok(dir)
}

impl Console {
    pub(crate) async fn open(
        path: &std::path::Path,
        application: Arc<bootstrap::Application>,
        host: Arc<Host<GatewayRuntime>>,
        address: SocketAddr,
    ) -> anyhow::Result<Arc<Self>> {
        let mut store = Store::open(path, client_key::generate).await?;
        let config = store.load().await?;
        let sessions = session::Sessions::new(store.console_password().await?, address.port());
        let connect_dir = resolve_connect_dir(path)?;
        let origin = crate::serve::local_origin(address);
        let runtime = candidate(&application, &config)?;
        let database = Database::start(store)?;
        if let Err(error) = bootstrap::activate(&host, runtime).await {
            database.close().await?;
            return Err(error);
        }
        let console = Arc::new(Self {
            sessions: Mutex::new(sessions),
            state: Mutex::new(Managed {
                writable: true,
                config,
            }),
            database,
            application,
            host,
            origin,
            connect_dir,
            connect_lock: Mutex::new(()),
            usage_sync_lock: Mutex::new(()),
            shutdown: CancellationToken::new(),
            tasks: TaskTracker::new(),
        });
        let worker = console.clone();
        let cancel = console.shutdown.clone();
        console.tasks.spawn(async move {
            if let Err(error) = worker.sync_agent_usage().await {
                tracing::warn!(%error, "Could not sync local agent usage on startup");
            }
            let hour = Duration::from_secs(3600);
            let mut interval = tokio::time::interval_at(tokio::time::Instant::now() + hour, hour);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = interval.tick() => {
                        if let Err(error) = worker.sync_agent_usage().await {
                            tracing::warn!(%error, "Could not sync local agent usage");
                        }
                    }
                }
            }
        });
        Ok(console)
    }

    pub(super) async fn sync_agent_usage(&self) -> Result<(), Error> {
        let _guard = self.usage_sync_lock.lock().await;
        if self.shutdown.is_cancelled() {
            return Ok(());
        }
        let known = self.database.agent_usage_sources().await?;
        let Some(env) = openlynx_usage::UsageEnv::from_process() else {
            return Ok(());
        };
        let plan = openlynx_usage::plan_local_usage_sync(&env, &known).await;
        if !plan.updates.is_empty() || !plan.superseded_keys.is_empty() {
            self.database
                .sync_agent_usage(plan.updates, plan.superseded_keys)
                .await?;
        }
        Ok(())
    }

    pub(crate) async fn resource_counts(&self) -> (usize, usize, usize) {
        let state = self.state.lock().await;
        (
            state.config.models.len(),
            state.config.mcps.len(),
            state.config.keys.len(),
        )
    }

    pub(crate) async fn close(&self) -> anyhow::Result<()> {
        self.state.lock().await.writable = false;
        self.shutdown.cancel();
        self.tasks.close();
        self.tasks.wait().await;
        self.database.close().await?;
        Ok(())
    }

    async fn mutate(
        self: Arc<Self>,
        kind: Kind,
        id: Option<String>,
        body: Option<Value>,
    ) -> Result<Option<Value>, Error> {
        // An accepted write owns both the database commit and runtime activation,
        // even if its HTTP client disconnects between them.
        tokio::spawn(async move {
            let mut state = self.state.lock().await;
            let Managed { writable, config } = &mut *state;
            if !*writable {
                return Err(Error::Storage);
            }
            let db = &self.database;
            let mut next = config.clone();
            let response =
                resources::edit(&mut next, kind, id.as_deref(), body, client_key::generate)?;
            let runtime = candidate(&self.application, &next)?;
            if let Err(error) = db.save(&next).await {
                if matches!(error, Error::OutcomeUnknown) {
                    *writable = false;
                    let _ = db.close().await;
                }
                return Err(error);
            }
            if bootstrap::activate(&self.host, runtime).await.is_err() {
                // Kernel publication failed, so the preceding generation still serves.
                if db.save(config).await.is_err() {
                    *writable = false;
                    let _ = db.close().await;
                    return Err(Error::OutcomeUnknown);
                }
                return Err(Error::Storage);
            }
            *config = next;
            Ok(response)
        })
        .await
        .map_err(|_| Error::Storage)?
    }
}

fn candidate(
    app: &bootstrap::Application,
    config: &StoredConfig,
) -> Result<Candidate<GatewayRuntime>, Error> {
    let compiled = config
        .compile_for_console()
        .map_err(Error::InvalidResource)?;
    app.candidate("openlynx-sqlite", compiled)
        .map_err(|_| Error::Storage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn failed_activation_restores_the_durable_configuration() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("personal.db");
        let host = Arc::new(Host::new(Default::default()));
        let app = Arc::new(bootstrap::Application::new(1).unwrap());
        let console = Console::open(&path, app, host.clone(), "127.0.0.1:19530".parse().unwrap())
            .await
            .unwrap();
        host.shutdown().await.unwrap();
        let result = console
            .clone()
            .mutate(
                Kind::Keys,
                None,
                Some(json!({"id":"unpublished", "key":"test-secret"})),
            )
            .await;
        assert!(matches!(result, Err(Error::Storage)));
        assert!(
            !console
                .state
                .lock()
                .await
                .config
                .keys
                .contains_key("unpublished")
        );
        console.close().await.unwrap();

        let mut reopened = Store::open(&path, || unreachable!()).await.unwrap();

        let config = reopened.load().await.unwrap();
        assert!(config.keys.contains_key("default"));
        assert!(!config.keys.contains_key("unpublished"));
        reopened.close().await.unwrap();
    }
}
