use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::collections::HashSet;
use uuid::Uuid;

use crate::{DEFAULT_PROFILE, NOTEBOOK_SCHEMA_VERSION};

/// A cell's role in an ordered notebook document.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CellKind {
    Calculation,
    Text,
    Separator,
}

impl CellKind {
    pub(crate) const fn as_db(self) -> &'static str {
        match self {
            Self::Calculation => "calculation",
            Self::Text => "text",
            Self::Separator => "separator",
        }
    }
}

/// One stable notebook cell. Cell IDs survive revisions so clients can make
/// precise edits without relying on positions.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct NotebookCell {
    pub id: Uuid,
    pub kind: CellKind,
    pub source: String,
}

impl NotebookCell {
    #[must_use]
    pub fn calculation(source: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            kind: CellKind::Calculation,
            source: source.into(),
        }
    }

    #[must_use]
    pub fn text(source: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            kind: CellKind::Text,
            source: source.into(),
        }
    }

    #[must_use]
    pub fn separator() -> Self {
        Self {
            id: Uuid::new_v4(),
            kind: CellKind::Separator,
            source: String::new(),
        }
    }
}

/// Canonical persistent notebook representation.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct NotebookDocument {
    pub schema_version: u32,
    /// Explicit calculator settings retained with the immutable source
    /// document. The state crate stores this JSON losslessly; the runtime
    /// validates it against the active core profile before evaluation.
    #[serde(default = "default_settings")]
    pub settings: JsonValue,
    pub cells: Vec<NotebookCell>,
}

impl Default for NotebookDocument {
    fn default() -> Self {
        Self {
            schema_version: NOTEBOOK_SCHEMA_VERSION,
            settings: default_settings(),
            cells: Vec::new(),
        }
    }
}

impl NotebookDocument {
    #[must_use]
    pub fn new(cells: Vec<NotebookCell>) -> Self {
        Self {
            schema_version: NOTEBOOK_SCHEMA_VERSION,
            settings: default_settings(),
            cells,
        }
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.schema_version != NOTEBOOK_SCHEMA_VERSION {
            return Err(format!(
                "unsupported notebook document schema version {}; expected {}",
                self.schema_version, NOTEBOOK_SCHEMA_VERSION
            ));
        }
        if self.cells.len() > 10_000 {
            return Err("a notebook may contain at most 10,000 cells".to_owned());
        }
        if !self.settings.is_object() {
            return Err("notebook settings must be a JSON object".to_owned());
        }

        let mut seen = HashSet::with_capacity(self.cells.len());
        for cell in &self.cells {
            if !seen.insert(cell.id) {
                return Err(format!("notebook contains duplicate cell ID {}", cell.id));
            }
            let limit = match cell.kind {
                CellKind::Calculation => 16 * 1024,
                CellKind::Text | CellKind::Separator => 64 * 1024,
            };
            if cell.source.len() > limit {
                return Err(format!(
                    "{} cell {} exceeds its {limit}-byte source limit",
                    cell.kind.as_db(),
                    cell.id
                ));
            }
            if cell.kind == CellKind::Separator && !cell.source.is_empty() {
                return Err(format!("separator cell {} must have empty source", cell.id));
            }
        }
        Ok(())
    }
}

fn default_settings() -> JsonValue {
    JsonValue::Object(Default::default())
}

/// A durable local workspace addressed explicitly by MCP calls.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Session {
    pub id: Uuid,
    pub active_notebook_id: Option<Uuid>,
    pub profile: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Non-secret durable identity that owns a session created through the managed
/// local-provider transport. It intentionally excludes credentials,
/// capabilities, arguments, and invocation proofs.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ManagedSessionOwner {
    pub user_subject: String,
    pub device_id: String,
    pub agent_instance_id: String,
    pub task_id: String,
}

/// Parameters for a new session.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CreateSession {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    #[serde(default = "default_profile")]
    pub profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_notebook_id: Option<Uuid>,
}

impl Default for CreateSession {
    fn default() -> Self {
        Self {
            id: None,
            profile: default_profile(),
            active_notebook_id: None,
        }
    }
}

/// A notebook's current materialized document.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Notebook {
    pub id: Uuid,
    pub session_id: Uuid,
    pub title: String,
    pub profile: String,
    pub revision: i64,
    pub document: NotebookDocument,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Parameters for a new notebook. Revision one is created atomically with the
/// current document and its immutable snapshot.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CreateNotebook {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    pub session_id: Uuid,
    pub title: String,
    #[serde(default = "default_profile")]
    pub profile: String,
    #[serde(default)]
    pub document: NotebookDocument,
}

impl CreateNotebook {
    #[must_use]
    pub fn new(session_id: Uuid, title: impl Into<String>) -> Self {
        Self {
            id: None,
            session_id,
            title: title.into(),
            profile: default_profile(),
            document: NotebookDocument::default(),
        }
    }
}

/// A compare-and-swap replacement of a notebook's current document.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReplaceNotebook {
    pub notebook_id: Uuid,
    pub expected_revision: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub document: NotebookDocument,
}

/// The unambiguous outcome of a compare-and-swap notebook write.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ReplaceNotebookResult {
    Updated { notebook: Notebook },
    Conflict { current_revision: i64 },
}

/// An immutable notebook document snapshot.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct NotebookRevision {
    pub notebook_id: Uuid,
    pub revision: i64,
    pub document: NotebookDocument,
    pub content_hash: String,
    pub created_at_ms: i64,
}

/// Result retained after a notebook evaluation. The evaluator owns the JSON
/// contract; the state layer preserves it losslessly and version-tags it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Execution {
    pub id: Uuid,
    pub notebook_id: Uuid,
    pub revision: i64,
    pub engine_version: String,
    pub catalog_version: String,
    pub profile: String,
    pub result: JsonValue,
    pub diagnostics: JsonValue,
    pub created_at_ms: i64,
}

/// Parameters for recording an evaluation associated with an immutable
/// notebook revision.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct StoreExecution {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    pub notebook_id: Uuid,
    pub revision: i64,
    pub engine_version: String,
    pub catalog_version: String,
    pub profile: String,
    pub result: JsonValue,
    #[serde(default)]
    pub diagnostics: JsonValue,
}

pub(crate) fn default_profile() -> String {
    DEFAULT_PROFILE.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_state_records_default_to_the_current_profile() {
        assert_eq!(CreateSession::default().profile, DEFAULT_PROFILE);
        assert_eq!(
            CreateNotebook::new(Uuid::nil(), "Scratch").profile,
            DEFAULT_PROFILE
        );

        let from_json: CreateSession = serde_json::from_str("{}").unwrap();
        assert_eq!(from_json.profile, DEFAULT_PROFILE);
    }

    #[test]
    fn notebook_document_defaults_to_an_object_settings_payload() {
        let document = NotebookDocument::default();
        assert!(document.settings.is_object());
        assert!(document.validate().is_ok());

        let mut invalid = document;
        invalid.settings = JsonValue::Null;
        assert!(invalid.validate().is_err());
    }
}
