use std::{
    collections::HashSet,
    fmt,
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use anyhow::{Context, Result, bail};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use fs2::FileExt;
use subtle::ConstantTimeEq;

/// A process-lifetime exclusive lock guarding one runtime data directory.
#[derive(Debug)]
pub struct InstanceLock {
    path: PathBuf,
    file: File,
    registered_path: PathBuf,
}

fn in_process_locks() -> &'static Mutex<HashSet<PathBuf>> {
    static LOCKS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(HashSet::new()))
}

impl InstanceLock {
    /// Acquires a non-blocking exclusive lock. Keeping this value alive keeps
    /// the lock held; another runtime exits without opening the database.
    pub fn acquire(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_owned();
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .with_context(|| format!("open runtime lock {}", path.display()))?;

        let registered_path = path.canonicalize().unwrap_or_else(|_| path.clone());
        {
            let mut locks = in_process_locks()
                .lock()
                .expect("SumSay in-process lock registry must not be poisoned");
            if !locks.insert(registered_path.clone()) {
                bail!(
                    "another SumSay runtime already owns {}",
                    registered_path.display()
                );
            }
        }

        if let Err(error) = file.try_lock_exclusive() {
            in_process_locks()
                .lock()
                .expect("SumSay in-process lock registry must not be poisoned")
                .remove(&registered_path);
            return Err(anyhow::anyhow!(
                "another SumSay runtime already owns {}: {error}",
                path.display()
            ));
        }
        Ok(Self {
            path,
            file,
            registered_path,
        })
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        // Dropping a lock file releases the operating-system lock. Explicitly
        // unlock first to make shutdown intent clear; errors cannot be handled
        // safely from Drop and OS process exit releases the lock as a fallback.
        let _ = self.file.unlock();
        if let Ok(mut locks) = in_process_locks().lock() {
            locks.remove(&self.registered_path);
        }
    }
}

/// A local bearer token. The token is never logged or serialized.
#[derive(Clone)]
pub struct RuntimeToken(String);

impl fmt::Debug for RuntimeToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("RuntimeToken(<redacted>)")
    }
}

impl RuntimeToken {
    /// Loads a pre-existing token or creates a 256-bit token atomically.
    pub fn load_or_create(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if path.exists() {
            return Self::read(path);
        }

        let parent = path
            .parent()
            .context("runtime token path must have a parent directory")?;
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create token directory {}", parent.display()))?;

        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes)
            .map_err(|error| anyhow::anyhow!("generate local runtime token: {error}"))?;
        let value = URL_SAFE_NO_PAD.encode(bytes);

        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }

        match options.open(path) {
            Ok(mut file) => {
                file.write_all(value.as_bytes())
                    .context("write local runtime token")?;
                file.write_all(b"\n")
                    .context("terminate local runtime token")?;
                file.sync_all()
                    .context("durably save local runtime token")?;
                Ok(Self(value))
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Self::read(path),
            Err(error) => {
                Err(error).with_context(|| format!("create local runtime token {}", path.display()))
            }
        }
    }

    fn read(path: &Path) -> Result<Self> {
        let mut contents = String::new();
        File::open(path)
            .with_context(|| format!("open local runtime token {}", path.display()))?
            .read_to_string(&mut contents)
            .with_context(|| format!("read local runtime token {}", path.display()))?;
        let token = contents.trim();
        if token.len() != 43
            || !token
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        {
            bail!("local runtime token {} is malformed", path.display());
        }
        Ok(Self(token.to_owned()))
    }

    /// Tests a bearer token without early-returning on equal-length values.
    #[must_use]
    pub fn matches(&self, candidate: &str) -> bool {
        self.0.as_bytes().ct_eq(candidate.as_bytes()).into()
    }

    #[cfg(test)]
    pub(crate) fn expose_for_test(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_is_created_once_and_reused() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("runtime.token");
        let first = RuntimeToken::load_or_create(&path).unwrap();
        let second = RuntimeToken::load_or_create(&path).unwrap();
        assert!(first.matches(second.expose_for_test()));
        assert!(!first.matches("wrong"));
    }

    #[test]
    fn second_lock_is_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sumsay.lock");
        let _first = InstanceLock::acquire(&path).unwrap();
        assert!(InstanceLock::acquire(&path).is_err());
    }
}
