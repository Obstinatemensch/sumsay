use std::{
    fmt, fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use sha2::{Digest, Sha256};
use sqlx::{
    Row, SqlitePool,
    migrate::Migrator,
    pool::PoolConnection,
    query, query_scalar,
    sqlite::{Sqlite, SqliteRow},
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};
use tokio::sync::{Mutex, OwnedMutexGuard};
use uuid::Uuid;

use crate::{
    CreateNotebook, CreateSession, Execution, ManagedSessionOwner, Notebook, NotebookDocument,
    NotebookRevision, ReplaceNotebook, ReplaceNotebookResult, Session, StoreExecution,
};

static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

const DATABASE_NAME: &str = "sumsay.db";
const BUSY_TIMEOUT_MS: i64 = 5_000;

/// Configuration for a local SumSay state directory.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StateConfig {
    /// Directory owned by the local runtime. The database is created inside it.
    pub data_dir: PathBuf,
    /// The filename of the SQLite database. Path components are not allowed.
    pub database_name: String,
    /// Connections used for parallel reads. Writes are serialized separately.
    pub max_connections: u32,
}

impl StateConfig {
    #[must_use]
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            database_name: DATABASE_NAME.to_owned(),
            max_connections: 4,
        }
    }

    #[must_use]
    pub fn database_path(&self) -> PathBuf {
        self.data_dir.join(&self.database_name)
    }
}

/// Errors returned by the local state repository.
#[derive(Debug, thiserror::Error)]
pub enum StateError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("SQLite error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("database migration error: {0}")]
    Migration(#[from] sqlx::migrate::MigrateError),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("backup error: {0}")]
    Backup(#[from] rusqlite::Error),
    #[error("invalid state configuration: {0}")]
    InvalidConfig(String),
    #[error("invalid notebook document: {0}")]
    InvalidDocument(String),
    #[error("invalid notebook metadata: {0}")]
    InvalidMetadata(String),
    #[error("state database is not in WAL mode (reported {actual:?})")]
    WalUnavailable { actual: String },
    #[error("state database PRAGMA {name} has {actual}, expected {expected}")]
    PragmaMismatch {
        name: &'static str,
        actual: i64,
        expected: i64,
    },
    #[error("record {kind} with ID {id} was not found")]
    NotFound { kind: &'static str, id: Uuid },
    #[error("state database contains invalid data: {0}")]
    CorruptData(String),
    #[error("backup task failed: {0}")]
    BackupTask(String),
}

/// SQLite-backed durable repository. Clones share the same database pool and
/// the same in-process writer gate.
#[derive(Clone)]
pub struct StateStore {
    pool: SqlitePool,
    data_dir: PathBuf,
    database_path: PathBuf,
    writer: Arc<Mutex<()>>,
}

impl fmt::Debug for StateStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("StateStore")
            .field("data_dir", &self.data_dir)
            .field("database_path", &self.database_path)
            .finish_non_exhaustive()
    }
}

impl StateStore {
    /// Opens (and, on first use, creates) the local database in `data_dir`.
    ///
    /// The runtime's process-level instance lock must be acquired before this
    /// method is called. This repository intentionally does not own that lock.
    pub async fn open(data_dir: impl Into<PathBuf>) -> Result<Self, StateError> {
        Self::open_with_config(StateConfig::new(data_dir)).await
    }

    /// Opens a state store with explicit local configuration.
    pub async fn open_with_config(config: StateConfig) -> Result<Self, StateError> {
        validate_config(&config)?;
        fs::create_dir_all(&config.data_dir)?;

        let database_path = config.database_path();
        let connect_options = SqliteConnectOptions::new()
            .filename(&database_path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Full)
            .foreign_keys(true)
            .busy_timeout(Duration::from_millis(BUSY_TIMEOUT_MS as u64));

        let max_connections = config.max_connections.max(1);
        let pool = SqlitePoolOptions::new()
            .max_connections(max_connections)
            .after_connect(|connection, _metadata| {
                Box::pin(async move {
                    // These PRAGMAs are connection-scoped, so setting them in
                    // `after_connect` prevents a new pool connection from
                    // silently weakening durability or FK enforcement.
                    query("PRAGMA foreign_keys = ON")
                        .execute(&mut *connection)
                        .await?;
                    query("PRAGMA synchronous = FULL")
                        .execute(&mut *connection)
                        .await?;
                    query("PRAGMA busy_timeout = 5000")
                        .execute(&mut *connection)
                        .await?;
                    Ok(())
                })
            })
            .connect_with(connect_options)
            .await?;

        MIGRATOR.run(&pool).await?;
        verify_pragmas(&pool).await?;

        Ok(Self {
            pool,
            data_dir: config.data_dir,
            database_path,
            writer: Arc::new(Mutex::new(())),
        })
    }

    #[must_use]
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    #[must_use]
    pub fn database_path(&self) -> &Path {
        &self.database_path
    }

    /// Executes a small passive checkpoint. It is safe to call while clients
    /// are reading and is also useful during graceful runtime shutdown.
    pub async fn checkpoint_passive(&self) -> Result<(), StateError> {
        let _writer = Arc::clone(&self.writer).lock_owned().await;
        query("PRAGMA wal_checkpoint(PASSIVE)")
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Closes the pool after attempting a passive WAL checkpoint.
    pub async fn shutdown(&self) -> Result<(), StateError> {
        self.checkpoint_passive().await?;
        self.pool.close().await;
        Ok(())
    }

    /// Uses SQLite's online backup API to copy a consistent database image.
    pub async fn backup_to(&self, destination: impl Into<PathBuf>) -> Result<(), StateError> {
        let destination = destination.into();
        if destination == self.database_path {
            return Err(StateError::InvalidConfig(
                "backup destination must differ from the live database".to_owned(),
            ));
        }
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }

        // A writer gate makes backup behavior predictable for the local
        // runtime, while SQLite's backup API still provides a consistent image.
        let _writer = Arc::clone(&self.writer).lock_owned().await;
        let source = self.database_path.clone();
        tokio::task::spawn_blocking(move || backup_database(&source, &destination))
            .await
            .map_err(|error| StateError::BackupTask(error.to_string()))??;
        Ok(())
    }

    pub async fn create_session(&self, request: CreateSession) -> Result<Session, StateError> {
        validate_profile(&request.profile)?;
        let id = request.id.unwrap_or_else(Uuid::new_v4);
        let now = now_ms();
        let session = Session {
            id,
            active_notebook_id: request.active_notebook_id,
            profile: request.profile,
            created_at_ms: now,
            updated_at_ms: now,
        };

        let (_guard, mut connection) = self.begin_write().await?;
        let result = async {
            query(
                "INSERT INTO sessions (id, active_notebook_id, profile, created_at_ms, updated_at_ms) \
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(session.id.to_string())
            .bind(session.active_notebook_id.map(|value| value.to_string()))
            .bind(&session.profile)
            .bind(session.created_at_ms)
            .bind(session.updated_at_ms)
            .execute(&mut *connection)
            .await?;
            Ok(session)
        }
        .await;
        Self::finish_write(connection, result).await
    }

    /// Creates a session and persists its managed caller ownership in the same
    /// SQLite transaction. A managed provider must use this instead of
    /// `create_session`; an unowned session is intentionally inaccessible from
    /// managed mode.
    pub async fn create_managed_session(
        &self,
        request: CreateSession,
        owner: ManagedSessionOwner,
    ) -> Result<Session, StateError> {
        validate_profile(&request.profile)?;
        validate_managed_owner(&owner)?;
        let id = request.id.unwrap_or_else(Uuid::new_v4);
        let now = now_ms();
        let session = Session {
            id,
            active_notebook_id: request.active_notebook_id,
            profile: request.profile,
            created_at_ms: now,
            updated_at_ms: now,
        };

        let (_guard, mut connection) = self.begin_write().await?;
        let result = async {
            query(
                "INSERT INTO sessions (id, active_notebook_id, profile, created_at_ms, updated_at_ms) \
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(session.id.to_string())
            .bind(session.active_notebook_id.map(|value| value.to_string()))
            .bind(&session.profile)
            .bind(session.created_at_ms)
            .bind(session.updated_at_ms)
            .execute(&mut *connection)
            .await?;
            query(
                "INSERT INTO managed_session_owners \
                 (session_id, user_subject, device_id, agent_instance_id, task_id, created_at_ms) \
                 VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(session.id.to_string())
            .bind(&owner.user_subject)
            .bind(&owner.device_id)
            .bind(&owner.agent_instance_id)
            .bind(&owner.task_id)
            .bind(session.created_at_ms)
            .execute(&mut *connection)
            .await?;
            Ok(session)
        }
        .await;
        Self::finish_write(connection, result).await
    }

    pub async fn get_session(&self, session_id: Uuid) -> Result<Option<Session>, StateError> {
        let row = query(
            "SELECT id, active_notebook_id, profile, created_at_ms, updated_at_ms \
             FROM sessions WHERE id = ?",
        )
        .bind(session_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(session_from_row).transpose()
    }

    /// Returns the immutable managed owner of a session, if it was created by
    /// the managed provider. Legacy and developer-loopback sessions have no
    /// row and must not be adopted by managed mode.
    pub async fn managed_session_owner(
        &self,
        session_id: Uuid,
    ) -> Result<Option<ManagedSessionOwner>, StateError> {
        let row = query(
            "SELECT user_subject, device_id, agent_instance_id, task_id \
             FROM managed_session_owners WHERE session_id = ?",
        )
        .bind(session_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(managed_owner_from_row).transpose()
    }

    pub async fn list_sessions(&self) -> Result<Vec<Session>, StateError> {
        let rows = query(
            "SELECT id, active_notebook_id, profile, created_at_ms, updated_at_ms \
             FROM sessions ORDER BY updated_at_ms DESC, id ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(session_from_row).collect()
    }

    /// Updates a session's active notebook. The notebook must belong to that
    /// session; this prevents a client from crossing workspace boundaries.
    pub async fn set_active_notebook(
        &self,
        session_id: Uuid,
        notebook_id: Option<Uuid>,
    ) -> Result<Session, StateError> {
        let now = now_ms();
        let (_guard, mut connection) = self.begin_write().await?;
        let result = async {
            if let Some(notebook_id) = notebook_id {
                let exists: Option<i64> =
                    query_scalar("SELECT 1 FROM notebooks WHERE id = ? AND session_id = ?")
                        .bind(notebook_id.to_string())
                        .bind(session_id.to_string())
                        .fetch_optional(&mut *connection)
                        .await?;
                if exists.is_none() {
                    return Err(StateError::NotFound {
                        kind: "notebook in session",
                        id: notebook_id,
                    });
                }
            }

            let changed =
                query("UPDATE sessions SET active_notebook_id = ?, updated_at_ms = ? WHERE id = ?")
                    .bind(notebook_id.map(|value| value.to_string()))
                    .bind(now)
                    .bind(session_id.to_string())
                    .execute(&mut *connection)
                    .await?;
            if changed.rows_affected() == 0 {
                return Err(StateError::NotFound {
                    kind: "session",
                    id: session_id,
                });
            }

            let row = query(
                "SELECT id, active_notebook_id, profile, created_at_ms, updated_at_ms \
                 FROM sessions WHERE id = ?",
            )
            .bind(session_id.to_string())
            .fetch_one(&mut *connection)
            .await?;
            session_from_row(&row)
        }
        .await;
        Self::finish_write(connection, result).await
    }

    pub async fn create_notebook(&self, request: CreateNotebook) -> Result<Notebook, StateError> {
        validate_title(&request.title)?;
        validate_profile(&request.profile)?;
        request
            .document
            .validate()
            .map_err(StateError::InvalidDocument)?;

        let id = request.id.unwrap_or_else(Uuid::new_v4);
        let now = now_ms();
        let document_json = canonical_document(&request.document)?;
        let content_hash = content_hash(&document_json);
        let notebook = Notebook {
            id,
            session_id: request.session_id,
            title: request.title,
            profile: request.profile,
            revision: 1,
            document: request.document,
            created_at_ms: now,
            updated_at_ms: now,
        };

        let (_guard, mut connection) = self.begin_write().await?;
        let result = async {
            let session_exists: Option<i64> =
                query_scalar("SELECT 1 FROM sessions WHERE id = ?")
                    .bind(notebook.session_id.to_string())
                    .fetch_optional(&mut *connection)
                    .await?;
            if session_exists.is_none() {
                return Err(StateError::NotFound {
                    kind: "session",
                    id: notebook.session_id,
                });
            }

            query(
                "INSERT INTO notebooks \
                 (id, session_id, title, profile, current_revision, document_json, created_at_ms, updated_at_ms) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(notebook.id.to_string())
            .bind(notebook.session_id.to_string())
            .bind(&notebook.title)
            .bind(&notebook.profile)
            .bind(notebook.revision)
            .bind(&document_json)
            .bind(notebook.created_at_ms)
            .bind(notebook.updated_at_ms)
            .execute(&mut *connection)
            .await?;

            insert_cells(&mut connection, notebook.id, &notebook.document).await?;
            query(
                "INSERT INTO notebook_revisions \
                 (notebook_id, revision, document_json, content_hash, created_at_ms) \
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(notebook.id.to_string())
            .bind(notebook.revision)
            .bind(&document_json)
            .bind(&content_hash)
            .bind(now)
            .execute(&mut *connection)
            .await?;
            Ok(notebook)
        }
        .await;
        Self::finish_write(connection, result).await
    }

    pub async fn get_notebook(&self, notebook_id: Uuid) -> Result<Option<Notebook>, StateError> {
        let row = query(
            "SELECT id, session_id, title, profile, current_revision, document_json, created_at_ms, updated_at_ms \
             FROM notebooks WHERE id = ?",
        )
        .bind(notebook_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(notebook_from_row).transpose()
    }

    pub async fn list_notebooks(&self, session_id: Uuid) -> Result<Vec<Notebook>, StateError> {
        let rows = query(
            "SELECT id, session_id, title, profile, current_revision, document_json, created_at_ms, updated_at_ms \
             FROM notebooks WHERE session_id = ? ORDER BY updated_at_ms DESC, id ASC",
        )
        .bind(session_id.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(notebook_from_row).collect()
    }

    /// Replaces a notebook only if `expected_revision` is still current.
    pub async fn replace_notebook(
        &self,
        request: ReplaceNotebook,
    ) -> Result<ReplaceNotebookResult, StateError> {
        if request.expected_revision < 1 {
            return Err(StateError::InvalidMetadata(
                "expected_revision must be at least one".to_owned(),
            ));
        }
        request
            .document
            .validate()
            .map_err(StateError::InvalidDocument)?;
        if let Some(title) = &request.title {
            validate_title(title)?;
        }
        if let Some(profile) = &request.profile {
            validate_profile(profile)?;
        }

        let document_json = canonical_document(&request.document)?;
        let document_hash = content_hash(&document_json);
        let now = now_ms();
        let (_guard, mut connection) = self.begin_write().await?;
        let result = async {
            let current = query(
                "SELECT id, session_id, title, profile, current_revision, document_json, created_at_ms, updated_at_ms \
                 FROM notebooks WHERE id = ?",
            )
            .bind(request.notebook_id.to_string())
            .fetch_optional(&mut *connection)
            .await?;
            let Some(current) = current else {
                return Err(StateError::NotFound {
                    kind: "notebook",
                    id: request.notebook_id,
                });
            };
            let current = notebook_from_row(&current)?;
            if current.revision != request.expected_revision {
                return Ok(ReplaceNotebookResult::Conflict {
                    current_revision: current.revision,
                });
            }

            let revision = current.revision + 1;
            let title = request.title.unwrap_or(current.title);
            let profile = request.profile.unwrap_or(current.profile);
            let changed = query(
                "UPDATE notebooks \
                 SET title = ?, profile = ?, current_revision = ?, document_json = ?, updated_at_ms = ? \
                 WHERE id = ? AND current_revision = ?",
            )
            .bind(&title)
            .bind(&profile)
            .bind(revision)
            .bind(&document_json)
            .bind(now)
            .bind(request.notebook_id.to_string())
            .bind(request.expected_revision)
            .execute(&mut *connection)
            .await?;
            if changed.rows_affected() == 0 {
                // The in-process writer gate makes this unlikely, but this
                // keeps CAS correct if a future backend adds another writer.
                let actual: Option<i64> = query_scalar(
                    "SELECT current_revision FROM notebooks WHERE id = ?",
                )
                .bind(request.notebook_id.to_string())
                .fetch_optional(&mut *connection)
                .await?;
                return Ok(ReplaceNotebookResult::Conflict {
                    current_revision: actual.unwrap_or(current.revision),
                });
            }

            query("DELETE FROM notebook_cells WHERE notebook_id = ?")
                .bind(request.notebook_id.to_string())
                .execute(&mut *connection)
                .await?;
            insert_cells(&mut connection, request.notebook_id, &request.document).await?;
            query(
                "INSERT INTO notebook_revisions \
                 (notebook_id, revision, document_json, content_hash, created_at_ms) \
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(request.notebook_id.to_string())
            .bind(revision)
            .bind(&document_json)
            .bind(&document_hash)
            .bind(now)
            .execute(&mut *connection)
            .await?;

            Ok(ReplaceNotebookResult::Updated {
                notebook: Notebook {
                    id: current.id,
                    session_id: current.session_id,
                    title,
                    profile,
                    revision,
                    document: request.document,
                    created_at_ms: current.created_at_ms,
                    updated_at_ms: now,
                },
            })
        }
        .await;
        Self::finish_write(connection, result).await
    }

    pub async fn notebook_history(
        &self,
        notebook_id: Uuid,
    ) -> Result<Vec<NotebookRevision>, StateError> {
        let rows = query(
            "SELECT notebook_id, revision, document_json, content_hash, created_at_ms \
             FROM notebook_revisions WHERE notebook_id = ? ORDER BY revision DESC",
        )
        .bind(notebook_id.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(revision_from_row).collect()
    }

    pub async fn get_notebook_revision(
        &self,
        notebook_id: Uuid,
        revision: i64,
    ) -> Result<Option<NotebookRevision>, StateError> {
        let row = query(
            "SELECT notebook_id, revision, document_json, content_hash, created_at_ms \
             FROM notebook_revisions WHERE notebook_id = ? AND revision = ?",
        )
        .bind(notebook_id.to_string())
        .bind(revision)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(revision_from_row).transpose()
    }

    pub async fn record_execution(&self, request: StoreExecution) -> Result<Execution, StateError> {
        if request.revision < 1 {
            return Err(StateError::InvalidMetadata(
                "execution revision must be at least one".to_owned(),
            ));
        }
        validate_profile(&request.profile)?;
        validate_nonempty("engine_version", &request.engine_version, 128)?;
        validate_nonempty("catalog_version", &request.catalog_version, 128)?;
        let id = request.id.unwrap_or_else(Uuid::new_v4);
        let now = now_ms();
        let result_json = serde_json::to_string(&request.result)?;
        let diagnostics_json = serde_json::to_string(&request.diagnostics)?;
        let execution = Execution {
            id,
            notebook_id: request.notebook_id,
            revision: request.revision,
            engine_version: request.engine_version,
            catalog_version: request.catalog_version,
            profile: request.profile,
            result: request.result,
            diagnostics: request.diagnostics,
            created_at_ms: now,
        };

        let (_guard, mut connection) = self.begin_write().await?;
        let result = async {
            let revision_exists: Option<i64> = query_scalar(
                "SELECT 1 FROM notebook_revisions WHERE notebook_id = ? AND revision = ?",
            )
            .bind(execution.notebook_id.to_string())
            .bind(execution.revision)
            .fetch_optional(&mut *connection)
            .await?;
            if revision_exists.is_none() {
                return Err(StateError::NotFound {
                    kind: "notebook revision",
                    id: execution.notebook_id,
                });
            }
            query(
                "INSERT INTO executions \
                 (id, notebook_id, revision, engine_version, catalog_version, profile, result_json, diagnostics_json, created_at_ms) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(execution.id.to_string())
            .bind(execution.notebook_id.to_string())
            .bind(execution.revision)
            .bind(&execution.engine_version)
            .bind(&execution.catalog_version)
            .bind(&execution.profile)
            .bind(&result_json)
            .bind(&diagnostics_json)
            .bind(execution.created_at_ms)
            .execute(&mut *connection)
            .await?;
            Ok(execution)
        }
        .await;
        Self::finish_write(connection, result).await
    }

    pub async fn list_executions(
        &self,
        notebook_id: Uuid,
        revision: Option<i64>,
    ) -> Result<Vec<Execution>, StateError> {
        let rows = if let Some(revision) = revision {
            query(
                "SELECT id, notebook_id, revision, engine_version, catalog_version, profile, result_json, diagnostics_json, created_at_ms \
                 FROM executions WHERE notebook_id = ? AND revision = ? \
                 ORDER BY created_at_ms DESC, id ASC",
            )
            .bind(notebook_id.to_string())
            .bind(revision)
            .fetch_all(&self.pool)
            .await?
        } else {
            query(
                "SELECT id, notebook_id, revision, engine_version, catalog_version, profile, result_json, diagnostics_json, created_at_ms \
                 FROM executions WHERE notebook_id = ? ORDER BY created_at_ms DESC, id ASC",
            )
            .bind(notebook_id.to_string())
            .fetch_all(&self.pool)
            .await?
        };
        rows.iter().map(execution_from_row).collect()
    }

    async fn begin_write(
        &self,
    ) -> Result<(OwnedMutexGuard<()>, PoolConnection<Sqlite>), StateError> {
        let guard = Arc::clone(&self.writer).lock_owned().await;
        let mut connection = self.pool.acquire().await?;
        query("BEGIN IMMEDIATE").execute(&mut *connection).await?;
        Ok((guard, connection))
    }

    async fn finish_write<T>(
        mut connection: PoolConnection<Sqlite>,
        result: Result<T, StateError>,
    ) -> Result<T, StateError> {
        match result {
            Ok(value) => {
                query("COMMIT").execute(&mut *connection).await?;
                Ok(value)
            }
            Err(error) => {
                if let Err(rollback_error) = query("ROLLBACK").execute(&mut *connection).await {
                    tracing::warn!(error = %rollback_error, "failed to roll back SQLite write transaction");
                }
                Err(error)
            }
        }
    }
}

fn validate_config(config: &StateConfig) -> Result<(), StateError> {
    if config.database_name.is_empty()
        || Path::new(&config.database_name).components().count() != 1
        || config.database_name == "."
        || config.database_name == ".."
    {
        return Err(StateError::InvalidConfig(
            "database_name must be a plain filename".to_owned(),
        ));
    }
    // UNC paths are network shares on Windows and incompatible with SQLite WAL
    // single-host assumptions. Network mounts on other platforms must likewise
    // be rejected by the runtime's deployment policy.
    let raw = config.data_dir.to_string_lossy();
    if raw.starts_with(r"\\") || raw.starts_with("//") {
        return Err(StateError::InvalidConfig(
            "SQLite WAL state must be stored on a local filesystem, not a network share".to_owned(),
        ));
    }
    Ok(())
}

async fn verify_pragmas(pool: &SqlitePool) -> Result<(), StateError> {
    let journal_mode: String = query_scalar("PRAGMA journal_mode").fetch_one(pool).await?;
    if !journal_mode.eq_ignore_ascii_case("wal") {
        return Err(StateError::WalUnavailable {
            actual: journal_mode,
        });
    }
    verify_pragma(pool, "synchronous", 2).await?;
    verify_pragma(pool, "foreign_keys", 1).await?;
    verify_pragma(pool, "busy_timeout", BUSY_TIMEOUT_MS).await?;
    Ok(())
}

async fn verify_pragma(
    pool: &SqlitePool,
    name: &'static str,
    expected: i64,
) -> Result<(), StateError> {
    let statement = format!("PRAGMA {name}");
    let actual: i64 = query_scalar(&statement).fetch_one(pool).await?;
    if actual != expected {
        return Err(StateError::PragmaMismatch {
            name,
            actual,
            expected,
        });
    }
    Ok(())
}

fn validate_title(title: &str) -> Result<(), StateError> {
    validate_nonempty("notebook title", title, 256)
}

fn validate_profile(profile: &str) -> Result<(), StateError> {
    validate_nonempty("profile", profile, 128)
}

fn validate_managed_owner(owner: &ManagedSessionOwner) -> Result<(), StateError> {
    for (name, value) in [
        ("managed owner user_subject", &owner.user_subject),
        ("managed owner device_id", &owner.device_id),
        ("managed owner agent_instance_id", &owner.agent_instance_id),
        ("managed owner task_id", &owner.task_id),
    ] {
        validate_nonempty(name, value, 512)?;
    }
    Ok(())
}

fn validate_nonempty(name: &str, value: &str, limit: usize) -> Result<(), StateError> {
    if value.trim().is_empty() || value.len() > limit {
        return Err(StateError::InvalidMetadata(format!(
            "{name} must be non-empty and at most {limit} bytes"
        )));
    }
    Ok(())
}

fn canonical_document(document: &NotebookDocument) -> Result<String, StateError> {
    Ok(serde_json::to_string(document)?)
}

fn content_hash(document_json: &str) -> String {
    let digest = Sha256::digest(document_json.as_bytes());
    format!("{digest:x}")
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

async fn insert_cells(
    connection: &mut PoolConnection<Sqlite>,
    notebook_id: Uuid,
    document: &NotebookDocument,
) -> Result<(), StateError> {
    for (position, cell) in document.cells.iter().enumerate() {
        query(
            "INSERT INTO notebook_cells (notebook_id, cell_id, position, kind, source) \
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(notebook_id.to_string())
        .bind(cell.id.to_string())
        .bind(
            i64::try_from(position).map_err(|_| {
                StateError::InvalidDocument("notebook has too many cells".to_owned())
            })?,
        )
        .bind(cell.kind.as_db())
        .bind(&cell.source)
        .execute(&mut **connection)
        .await?;
    }
    Ok(())
}

fn session_from_row(row: &SqliteRow) -> Result<Session, StateError> {
    let id = uuid_from_row(row, "id")?;
    let active_notebook_id = row
        .try_get::<Option<String>, _>("active_notebook_id")?
        .map(|value| parse_uuid("active_notebook_id", &value))
        .transpose()?;
    Ok(Session {
        id,
        active_notebook_id,
        profile: row.try_get("profile")?,
        created_at_ms: row.try_get("created_at_ms")?,
        updated_at_ms: row.try_get("updated_at_ms")?,
    })
}

fn managed_owner_from_row(row: &SqliteRow) -> Result<ManagedSessionOwner, StateError> {
    Ok(ManagedSessionOwner {
        user_subject: row.try_get("user_subject")?,
        device_id: row.try_get("device_id")?,
        agent_instance_id: row.try_get("agent_instance_id")?,
        task_id: row.try_get("task_id")?,
    })
}

fn notebook_from_row(row: &SqliteRow) -> Result<Notebook, StateError> {
    let document_json: String = row.try_get("document_json")?;
    let document = document_from_json(&document_json)?;
    Ok(Notebook {
        id: uuid_from_row(row, "id")?,
        session_id: uuid_from_row(row, "session_id")?,
        title: row.try_get("title")?,
        profile: row.try_get("profile")?,
        revision: row.try_get("current_revision")?,
        document,
        created_at_ms: row.try_get("created_at_ms")?,
        updated_at_ms: row.try_get("updated_at_ms")?,
    })
}

fn revision_from_row(row: &SqliteRow) -> Result<NotebookRevision, StateError> {
    let document_json: String = row.try_get("document_json")?;
    Ok(NotebookRevision {
        notebook_id: uuid_from_row(row, "notebook_id")?,
        revision: row.try_get("revision")?,
        document: document_from_json(&document_json)?,
        content_hash: row.try_get("content_hash")?,
        created_at_ms: row.try_get("created_at_ms")?,
    })
}

fn execution_from_row(row: &SqliteRow) -> Result<Execution, StateError> {
    let result_json: String = row.try_get("result_json")?;
    let diagnostics_json: String = row.try_get("diagnostics_json")?;
    Ok(Execution {
        id: uuid_from_row(row, "id")?,
        notebook_id: uuid_from_row(row, "notebook_id")?,
        revision: row.try_get("revision")?,
        engine_version: row.try_get("engine_version")?,
        catalog_version: row.try_get("catalog_version")?,
        profile: row.try_get("profile")?,
        result: serde_json::from_str(&result_json).map_err(|error| {
            StateError::CorruptData(format!("invalid stored execution result JSON: {error}"))
        })?,
        diagnostics: serde_json::from_str(&diagnostics_json).map_err(|error| {
            StateError::CorruptData(format!(
                "invalid stored execution diagnostics JSON: {error}"
            ))
        })?,
        created_at_ms: row.try_get("created_at_ms")?,
    })
}

fn document_from_json(value: &str) -> Result<NotebookDocument, StateError> {
    let document: NotebookDocument = serde_json::from_str(value).map_err(|error| {
        StateError::CorruptData(format!("invalid stored notebook document JSON: {error}"))
    })?;
    document.validate().map_err(StateError::CorruptData)?;
    Ok(document)
}

fn uuid_from_row(row: &SqliteRow, column: &str) -> Result<Uuid, StateError> {
    let value: String = row.try_get(column)?;
    parse_uuid(column, &value)
}

fn parse_uuid(column: &str, value: &str) -> Result<Uuid, StateError> {
    Uuid::parse_str(value).map_err(|error| {
        StateError::CorruptData(format!("invalid {column} UUID {value:?}: {error}"))
    })
}

fn backup_database(source_path: &Path, destination_path: &Path) -> Result<(), StateError> {
    let source = rusqlite::Connection::open(source_path)?;
    source.busy_timeout(Duration::from_millis(BUSY_TIMEOUT_MS as u64))?;
    let mut destination = rusqlite::Connection::open(destination_path)?;
    let backup = rusqlite::backup::Backup::new(&source, &mut destination)?;
    backup.run_to_completion(64, Duration::from_millis(5), None)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NotebookCell, types::default_profile};
    use serde_json::json;

    async fn test_store() -> (tempfile::TempDir, StateStore) {
        let directory = tempfile::tempdir().expect("temp directory");
        let store = StateStore::open(directory.path())
            .await
            .expect("open state store");
        (directory, store)
    }

    #[tokio::test]
    async fn creates_wal_database_and_persists_notebook_history() {
        let (_directory, store) = test_store().await;
        let session = store
            .create_session(CreateSession::default())
            .await
            .expect("session");
        let document = NotebookDocument::new(vec![NotebookCell::calculation("2 + 2")]);
        let notebook = store
            .create_notebook(CreateNotebook {
                id: None,
                session_id: session.id,
                title: "Scratch".to_owned(),
                profile: default_profile(),
                document,
            })
            .await
            .expect("notebook");
        let replacement = store
            .replace_notebook(ReplaceNotebook {
                notebook_id: notebook.id,
                expected_revision: 1,
                title: None,
                profile: None,
                document: NotebookDocument::new(vec![NotebookCell::calculation("3 + 3")]),
            })
            .await
            .expect("replacement");
        assert!(matches!(
            replacement,
            ReplaceNotebookResult::Updated { ref notebook } if notebook.revision == 2
        ));
        assert_eq!(
            store
                .notebook_history(notebook.id)
                .await
                .expect("history")
                .len(),
            2
        );
    }

    #[tokio::test]
    async fn compare_and_swap_returns_conflict_without_overwrite() {
        let (_directory, store) = test_store().await;
        let session = store
            .create_session(CreateSession::default())
            .await
            .expect("session");
        let notebook = store
            .create_notebook(CreateNotebook::new(session.id, "Scratch"))
            .await
            .expect("notebook");
        let outcome = store
            .replace_notebook(ReplaceNotebook {
                notebook_id: notebook.id,
                expected_revision: 7,
                title: None,
                profile: None,
                document: NotebookDocument::default(),
            })
            .await
            .expect("conflict result");
        assert_eq!(
            outcome,
            ReplaceNotebookResult::Conflict {
                current_revision: 1
            }
        );
    }

    #[tokio::test]
    async fn stores_execution_against_immutable_revision() {
        let (_directory, store) = test_store().await;
        let session = store
            .create_session(CreateSession::default())
            .await
            .expect("session");
        let notebook = store
            .create_notebook(CreateNotebook::new(session.id, "Scratch"))
            .await
            .expect("notebook");
        store
            .record_execution(StoreExecution {
                id: None,
                notebook_id: notebook.id,
                revision: 1,
                engine_version: "0.1.0".to_owned(),
                catalog_version: "static-v1".to_owned(),
                profile: default_profile(),
                result: json!({"display": "4"}),
                diagnostics: json!([]),
            })
            .await
            .expect("record execution");
        assert_eq!(
            store
                .list_executions(notebook.id, Some(1))
                .await
                .expect("executions")
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn reopens_wal_database_and_retains_history() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().to_path_buf();
        let store = StateStore::open(&path).await.expect("open state store");
        let session = store
            .create_session(CreateSession::default())
            .await
            .expect("session");
        let notebook = store
            .create_notebook(CreateNotebook::new(session.id, "Restart test"))
            .await
            .expect("notebook");

        let connection = rusqlite::Connection::open(store.database_path()).expect("raw SQLite");
        let journal_mode: String = connection
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .expect("journal mode");
        assert_eq!(journal_mode.to_ascii_lowercase(), "wal");
        store.shutdown().await.expect("shutdown");

        let reopened = StateStore::open(path).await.expect("reopen state store");
        let loaded = reopened
            .get_notebook(notebook.id)
            .await
            .expect("query notebook")
            .expect("persisted notebook");
        assert_eq!(loaded.title, "Restart test");
        assert_eq!(
            reopened
                .notebook_history(notebook.id)
                .await
                .expect("history")
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn online_backup_contains_persisted_state() {
        let (directory, store) = test_store().await;
        let session = store
            .create_session(CreateSession::default())
            .await
            .expect("session");
        store
            .create_notebook(CreateNotebook::new(session.id, "Backed up"))
            .await
            .expect("notebook");
        let backup = directory.path().join("backups").join("sumsay-export.db");
        store.backup_to(&backup).await.expect("backup");

        let connection = rusqlite::Connection::open(backup).expect("backup SQLite");
        let sessions: i64 = connection
            .query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))
            .expect("session count");
        let notebooks: i64 = connection
            .query_row("SELECT COUNT(*) FROM notebooks", [], |row| row.get(0))
            .expect("notebook count");
        assert_eq!((sessions, notebooks), (1, 1));
    }

    #[tokio::test]
    async fn concurrent_replacements_allow_exactly_one_winner() {
        let (_directory, store) = test_store().await;
        let session = store
            .create_session(CreateSession::default())
            .await
            .expect("session");
        let notebook = store
            .create_notebook(CreateNotebook::new(session.id, "Concurrent"))
            .await
            .expect("notebook");

        let mut tasks = Vec::new();
        for value in 0..8 {
            let store = store.clone();
            tasks.push(tokio::spawn(async move {
                store
                    .replace_notebook(ReplaceNotebook {
                        notebook_id: notebook.id,
                        expected_revision: 1,
                        title: None,
                        profile: None,
                        document: NotebookDocument::new(vec![NotebookCell::calculation(format!(
                            "{value} + 1"
                        ))]),
                    })
                    .await
            }));
        }
        let mut updated = 0;
        let mut conflicts = 0;
        for task in tasks {
            match task.await.expect("join").expect("replace") {
                ReplaceNotebookResult::Updated { .. } => updated += 1,
                ReplaceNotebookResult::Conflict { .. } => conflicts += 1,
            }
        }
        assert_eq!((updated, conflicts), (1, 7));
    }
}
