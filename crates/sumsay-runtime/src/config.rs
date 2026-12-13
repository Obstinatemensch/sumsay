use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use directories::ProjectDirs;

/// Filesystem locations owned by a single local SumSay runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimePaths {
    /// Root directory for all durable local runtime state.
    pub data_dir: PathBuf,
    /// SQLite database owned exclusively by the runtime.
    pub database_path: PathBuf,
    /// Advisory/exclusive lock held for the lifetime of the process.
    pub lock_path: PathBuf,
    /// Local bearer token file.
    pub token_path: PathBuf,
    /// Directory for runtime logs.
    pub logs_dir: PathBuf,
    /// Directory for SQLite online-backup exports.
    pub backups_dir: PathBuf,
}

impl RuntimePaths {
    #[must_use]
    pub fn from_data_dir(data_dir: impl Into<PathBuf>) -> Self {
        let data_dir = data_dir.into();
        Self {
            database_path: data_dir.join("sumsay.db"),
            lock_path: data_dir.join("sumsay.lock"),
            token_path: data_dir.join("runtime.token"),
            logs_dir: data_dir.join("logs"),
            backups_dir: data_dir.join("backups"),
            data_dir,
        }
    }

    /// Creates the private runtime layout before the database is opened.
    pub fn ensure_exists(&self) -> Result<()> {
        std::fs::create_dir_all(&self.data_dir).with_context(|| {
            format!("create SumSay data directory {}", self.data_dir.display())
        })?;
        std::fs::create_dir_all(&self.logs_dir)
            .with_context(|| format!("create SumSay log directory {}", self.logs_dir.display()))?;
        std::fs::create_dir_all(&self.backups_dir).with_context(|| {
            format!(
                "create SumSay backup directory {}",
                self.backups_dir.display()
            )
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for directory in [&self.data_dir, &self.logs_dir, &self.backups_dir] {
                std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))
                    .with_context(|| {
                        format!("restrict SumSay directory {}", directory.display())
                    })?;
            }
        }
        Ok(())
    }

    /// Reject obvious network filesystems. SQLite WAL requires same-host shared
    /// memory and must not be used across NFS/SMB mounts.
    pub fn validate_local_filesystem(&self) -> Result<()> {
        let path = self
            .data_dir
            .canonicalize()
            .unwrap_or_else(|_| self.data_dir.clone());
        let display = path.to_string_lossy();

        #[cfg(windows)]
        {
            // UNC paths are SMB/network shares. Drive-letter paths may still be
            // mapped drives, but rejecting UNC removes the dangerous default and
            // keeps the policy explicit for normal local deployments.
            // `canonicalize` emits the extended local form `\\\\?\\C:\\…` on
            // Windows. Reject ordinary UNC shares and extended UNC paths, while
            // accepting that local extended-path prefix.
            if display.starts_with("\\\\?\\UNC\\")
                || (display.starts_with("\\\\") && !display.starts_with("\\\\?\\"))
            {
                bail!(
                    "SumSay state directory must be local; UNC/SMB paths are not supported: {}",
                    path.display()
                );
            }
        }

        #[cfg(not(windows))]
        {
            let _ = display;
            // Filesystem-type inspection is platform-specific and intentionally
            // left to an operator override in a future release. The documented
            // API contract is local-only; callers still receive a clear error for
            // paths that cannot be created or opened.
        }

        Ok(())
    }

    #[must_use]
    pub fn is_under(&self, directory: &Path) -> bool {
        self.data_dir.starts_with(directory)
    }
}

/// Process-level local runtime configuration.
#[derive(Clone, Debug)]
pub struct RuntimeConfig {
    pub paths: RuntimePaths,
    pub bind_addr: SocketAddr,
}

impl RuntimeConfig {
    /// Uses the platform's per-user local application-data directory.
    pub fn local_default() -> Result<Self> {
        let project_dirs = ProjectDirs::from("dev", "SumSay", "SumSay")
            .context("could not resolve a per-user local application-data directory")?;
        Ok(Self {
            paths: RuntimePaths::from_data_dir(project_dirs.data_local_dir()),
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 4317),
        })
    }

    pub fn validate(&self) -> Result<()> {
        if !self.bind_addr.ip().is_loopback() {
            bail!(
                "SumSay only listens on loopback addresses; refusing to bind {}",
                self.bind_addr
            );
        }
        self.paths.ensure_exists()?;
        self.paths.validate_local_filesystem()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_all_runtime_paths_from_one_root() {
        let paths = RuntimePaths::from_data_dir("state");
        assert_eq!(paths.database_path, PathBuf::from("state/sumsay.db"));
        assert_eq!(paths.lock_path, PathBuf::from("state/sumsay.lock"));
        assert_eq!(paths.token_path, PathBuf::from("state/runtime.token"));
    }

    #[test]
    fn rejects_non_loopback_listener() {
        let config = RuntimeConfig {
            paths: RuntimePaths::from_data_dir(tempfile::tempdir().unwrap().path()),
            bind_addr: "0.0.0.0:4317".parse().unwrap(),
        };
        assert!(config.validate().is_err());
    }
}
