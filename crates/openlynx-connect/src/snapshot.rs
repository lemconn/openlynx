use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{AgentId, ConnectEnv, ConnectError, ModelTiers};

/// Persisted snapshot of OpenLynx's connection state for a single agent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct AgentSnapshot {
    pub key_id: String,
    pub model: Option<String>,
    #[serde(default)]
    pub model_tiers: ModelTiers,
    #[serde(default)]
    pub synced_mcps: Vec<String>,
    #[serde(default)]
    pub created_files: Vec<PathBuf>,
    #[serde(default)]
    pub baseline: Value,
}

impl AgentSnapshot {
    pub fn path(env: &ConnectEnv, id: AgentId) -> PathBuf {
        env.state_dir.join(format!("{}.json", id.as_str()))
    }

    pub fn load(env: &ConnectEnv, id: AgentId) -> Result<Option<Self>, ConnectError> {
        let path = Self::path(env, id);
        let Some(bytes) = read_optional_bytes(&path)? else {
            return Ok(None);
        };
        let snapshot =
            serde_json::from_slice(&bytes).map_err(|err| ConnectError::MalformedConfig {
                path,
                message: format!("invalid agent snapshot: {err}"),
            })?;
        Ok(Some(snapshot))
    }

    pub fn save(&self, env: &ConnectEnv, id: AgentId) -> Result<(), ConnectError> {
        let path = Self::path(env, id);
        ensure_private_dir(&env.state_dir)?;
        let prev = read_optional_bytes(&path)?;
        let mut content = serde_json::to_vec_pretty(self).map_err(|err| ConnectError::Io {
            path: path.clone(),
            message: err.to_string(),
        })?;
        content.push(b'\n');
        atomic_write_private(&path, prev.as_deref(), &content)
    }

    pub fn remove(env: &ConnectEnv, id: AgentId) -> Result<(), ConnectError> {
        let path = Self::path(env, id);
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(ConnectError::Io {
                path,
                message: err.to_string(),
            }),
        }
    }
}

/// Read a file as raw bytes if it exists, returning `None` on `NotFound`.
pub(crate) fn read_optional_bytes(path: &Path) -> Result<Option<Vec<u8>>, ConnectError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(ConnectError::Io {
            path: path.to_path_buf(),
            message: err.to_string(),
        }),
    }
}

/// Read a UTF-8 file if it exists, returning `None` on `NotFound`.
pub(crate) fn read_optional_utf8(path: &Path) -> Result<Option<(Vec<u8>, String)>, ConnectError> {
    let Some(bytes) = read_optional_bytes(path)? else {
        return Ok(None);
    };
    let text = String::from_utf8(bytes.clone()).map_err(|err| ConnectError::MalformedConfig {
        path: path.to_path_buf(),
        message: format!("invalid UTF-8: {err}"),
    })?;
    Ok(Some((bytes, text)))
}

/// Ensure a state directory exists with `0700` permissions on Unix.
pub(crate) fn ensure_private_dir(dir: &Path) -> Result<(), ConnectError> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir).map_err(|err| ConnectError::Io {
        path: dir.to_path_buf(),
        message: err.to_string(),
    })
}

/// Atomically write `new_bytes` to `path` with `0600` permissions on Unix, verifying the file
/// has not been modified on disk since `expected_prev_bytes` was read.
pub(crate) fn atomic_write_private(
    path: &Path,
    expected_prev_bytes: Option<&[u8]>,
    new_bytes: &[u8],
) -> Result<(), ConnectError> {
    let current = read_optional_bytes(path)?;
    if current.as_deref() != expected_prev_bytes {
        return Err(ConnectError::ConcurrentModification(path.to_path_buf()));
    }
    if current.as_deref() == Some(new_bytes) {
        return Ok(());
    }

    let parent = path.parent().ok_or_else(|| ConnectError::Io {
        path: path.to_path_buf(),
        message: "target path has no parent directory".to_string(),
    })?;
    fs::create_dir_all(parent).map_err(|err| ConnectError::Io {
        path: parent.to_path_buf(),
        message: err.to_string(),
    })?;

    let tmp_name = format!(
        ".openlynx-tmp-{}-{}",
        std::process::id(),
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config")
    );
    let tmp_path = parent.join(tmp_name);

    let write_res = (|| -> Result<(), ConnectError> {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp_path).map_err(|err| ConnectError::Io {
            path: tmp_path.clone(),
            message: err.to_string(),
        })?;
        file.write_all(new_bytes).map_err(|err| ConnectError::Io {
            path: tmp_path.clone(),
            message: err.to_string(),
        })?;
        file.sync_all().map_err(|err| ConnectError::Io {
            path: tmp_path.clone(),
            message: err.to_string(),
        })?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    fs::rename(&tmp_path, path).map_err(|err| {
        let _ = fs::remove_file(&tmp_path);
        ConnectError::Io {
            path: path.to_path_buf(),
            message: err.to_string(),
        }
    })
}

/// Delete a file if it exists (ignoring `NotFound`).
pub(crate) fn remove_file_if_exists(path: &Path) -> Result<(), ConnectError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(ConnectError::Io {
            path: path.to_path_buf(),
            message: err.to_string(),
        }),
    }
}
