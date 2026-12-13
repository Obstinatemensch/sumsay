//! Durable, local-first notebook persistence for SumSay.
//!
//! [`StateStore`] is the only supported SQLite access boundary. It configures
//! a local database for WAL mode, serializes writes, and retains immutable
//! notebook revisions for reproducible calculation history.

#![forbid(unsafe_code)]

mod store;
mod types;

pub use store::{StateConfig, StateError, StateStore};
pub use types::{
    CellKind, CreateNotebook, CreateSession, Execution, ManagedSessionOwner, Notebook,
    NotebookCell, NotebookDocument, NotebookRevision, ReplaceNotebook, ReplaceNotebookResult,
    Session, StoreExecution,
};

/// The document schema persisted by this release.
pub const NOTEBOOK_SCHEMA_VERSION: u32 = 1;

/// The fixed calculator profile used for new state records in this release.
pub const DEFAULT_PROFILE: &str = "sumsay-si-bipm-v1";
