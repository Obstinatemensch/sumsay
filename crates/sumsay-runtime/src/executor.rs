//! Concrete bridge from the stateless MCP surface to SumSay's pure engine and
//! durable local state store.

use std::{
    collections::BTreeMap,
    time::{SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as JsonValue, json};
use sumsay_core::{
    Aggregate, DateTimeValue, Diagnostic, ENGINE_VERSION, Engine, EvaluationContext,
    EvaluationResult, EvaluationSettings, InputInterpretation, PLACE_ALIAS_CATALOG_VERSION,
    PROFILE_ID, TYPED_VALUE_VERSION, TemporalContext, Value,
};
use sumsay_state::{
    CellKind, CreateNotebook, CreateSession, ManagedSessionOwner, Notebook, NotebookCell,
    NotebookDocument, ReplaceNotebook, ReplaceNotebookResult, StateError, StateStore,
    StoreExecution,
};
use uuid::Uuid;

use crate::{McpToolOutput, ToolExecutionContext, ToolExecutor, ToolName};

/// The production implementation of SumSay's MCP tools.
#[derive(Clone, Debug)]
pub struct SumSayExecutor {
    engine: Engine,
    store: StateStore,
}

impl SumSayExecutor {
    #[must_use]
    pub fn new(store: StateStore) -> Self {
        Self {
            engine: Engine::new(),
            store,
        }
    }

    #[must_use]
    pub fn with_engine(store: StateStore, engine: Engine) -> Self {
        Self { engine, store }
    }

    #[must_use]
    pub fn store(&self) -> &StateStore {
        &self.store
    }

    async fn calculator_evaluate(&self, arguments: &JsonValue) -> ToolResult {
        let object = object(arguments)?;
        let source = required_string(object, "source")?;
        let settings = optional_settings(object, "settings")?.unwrap_or_default();
        let temporal_context = resolve_temporal_context(
            object.get("temporal_context"),
            &settings,
            "temporal_context",
        )?;
        let variables = match object.get("variables") {
            Some(value) => serde_json::from_value(value.clone()).map_err(|error| {
                ToolFailure::invalid("variables must be canonical SumSay values", Some(error))
            })?,
            None => BTreeMap::new(),
        };
        let result = self.engine.evaluate(
            source,
            &EvaluationContext {
                variables,
                previous: None,
                settings,
                temporal_context: Some(temporal_context.clone()),
            },
        );
        Ok(McpToolOutput::success(evaluation_payload(
            &result,
            &temporal_context,
        )))
    }

    async fn calculator_reference(&self, arguments: &JsonValue) -> ToolResult {
        let arguments = object(arguments)?;
        reject_unknown_keys(arguments, "calculator.reference arguments", &[])?;
        let reference =
            serde_json::to_value(sumsay_core::calculator_reference()).map_err(|error| {
                ToolFailure::internal("serialize the SumSay calculator reference", Some(error))
            })?;
        Ok(McpToolOutput::success(json!({
            "ok": true,
            "reference": reference,
        })))
    }

    async fn session_open(
        &self,
        context: &ToolExecutionContext,
        arguments: &JsonValue,
    ) -> ToolResult {
        let object = object(arguments)?;
        let requested_profile = optional_string(object, "profile")?;
        if let Some(session_id) = optional_uuid(object, "session_id")? {
            let session = self.require_session(context, session_id).await?;
            validate_profile(&session.profile)?;
            if let Some(profile) = requested_profile
                && profile != session.profile
            {
                return Err(ToolFailure::invalid(
                    "requested profile does not match the existing session",
                    None::<serde_json::Error>,
                ));
            }
            return Ok(McpToolOutput::success(
                json!({"ok": true, "session": session}),
            ));
        }

        let profile = requested_profile.unwrap_or_else(|| PROFILE_ID.to_owned());
        validate_profile(&profile)?;
        let request = CreateSession {
            id: None,
            profile,
            active_notebook_id: None,
        };
        let session = match context.managed_caller() {
            Some(caller) => {
                self.store
                    .create_managed_session(request, managed_owner(caller))
                    .await
            }
            None => self.store.create_session(request).await,
        }
        .map_err(ToolFailure::state)?;
        Ok(McpToolOutput::success(
            json!({"ok": true, "session": session}),
        ))
    }

    async fn session_get(
        &self,
        context: &ToolExecutionContext,
        arguments: &JsonValue,
    ) -> ToolResult {
        let session_id = required_uuid(object(arguments)?, "session_id")?;
        let session = self.require_session(context, session_id).await?;
        Ok(McpToolOutput::success(
            json!({"ok": true, "session": session}),
        ))
    }

    async fn notebook_create(
        &self,
        context: &ToolExecutionContext,
        arguments: &JsonValue,
    ) -> ToolResult {
        let object = object(arguments)?;
        let session_id = required_uuid(object, "session_id")?;
        let session = self.require_session(context, session_id).await?;
        validate_profile(&session.profile)?;
        let title =
            optional_string(object, "title")?.unwrap_or_else(|| "Untitled notebook".to_owned());
        let cells = parse_cells(object.get("cells"), false)?;
        let settings = optional_settings(object, "settings")?.unwrap_or_default();
        let settings = settings_json(&settings)?;
        let notebook = self
            .store
            .create_notebook(CreateNotebook {
                id: None,
                session_id,
                title,
                profile: session.profile,
                document: NotebookDocument {
                    schema_version: sumsay_state::NOTEBOOK_SCHEMA_VERSION,
                    settings,
                    cells,
                },
            })
            .await
            .map_err(ToolFailure::state)?;
        Ok(McpToolOutput::success(
            json!({"ok": true, "notebook": notebook}),
        ))
    }

    async fn notebook_get(
        &self,
        context: &ToolExecutionContext,
        arguments: &JsonValue,
    ) -> ToolResult {
        let object = object(arguments)?;
        let session_id = required_uuid(object, "session_id")?;
        let notebook_id = required_uuid(object, "notebook_id")?;
        let notebook = self
            .require_notebook(context, session_id, notebook_id)
            .await?;
        Ok(McpToolOutput::success(
            json!({"ok": true, "notebook": notebook}),
        ))
    }

    async fn notebook_replace(
        &self,
        context: &ToolExecutionContext,
        arguments: &JsonValue,
    ) -> ToolResult {
        let object = object(arguments)?;
        let session_id = required_uuid(object, "session_id")?;
        let notebook_id = required_uuid(object, "notebook_id")?;
        let current = self
            .require_notebook(context, session_id, notebook_id)
            .await?;
        validate_profile(&current.profile)?;
        let expected_revision = required_i64(object, "expected_revision")?;
        if expected_revision < 1 {
            return Err(ToolFailure::invalid(
                "expected_revision must be at least one",
                None::<serde_json::Error>,
            ));
        }
        let cells = parse_cells(object.get("cells"), true)?;
        let settings = match optional_settings(object, "settings")? {
            Some(settings) => settings,
            None => parse_evaluation_settings(&current.document.settings, "notebook settings")?,
        };
        let settings = settings_json(&settings)?;
        let result = self
            .store
            .replace_notebook(ReplaceNotebook {
                notebook_id,
                expected_revision,
                title: optional_string(object, "title")?,
                profile: None,
                document: NotebookDocument {
                    schema_version: sumsay_state::NOTEBOOK_SCHEMA_VERSION,
                    settings,
                    cells,
                },
            })
            .await
            .map_err(ToolFailure::state)?;

        match result {
            ReplaceNotebookResult::Updated { notebook } => Ok(McpToolOutput::success(json!({
                "ok": true,
                "status": "updated",
                "notebook": notebook,
            }))),
            ReplaceNotebookResult::Conflict { current_revision } => {
                // A conflict is an expected CAS outcome, not a protocol failure.
                Ok(McpToolOutput::success(json!({
                    "ok": false,
                    "status": "conflict",
                    "notebook_id": current.id,
                    "current_revision": current_revision,
                })))
            }
        }
    }

    async fn notebook_history(
        &self,
        context: &ToolExecutionContext,
        arguments: &JsonValue,
    ) -> ToolResult {
        let object = object(arguments)?;
        let session_id = required_uuid(object, "session_id")?;
        let notebook_id = required_uuid(object, "notebook_id")?;
        self.require_notebook(context, session_id, notebook_id)
            .await?;
        let revisions = self
            .store
            .notebook_history(notebook_id)
            .await
            .map_err(ToolFailure::state)?;
        Ok(McpToolOutput::success(json!({
            "ok": true,
            "notebook_id": notebook_id,
            "revisions": revisions,
        })))
    }

    async fn notebook_evaluate(
        &self,
        context: &ToolExecutionContext,
        arguments: &JsonValue,
    ) -> ToolResult {
        let object = object(arguments)?;
        let session_id = required_uuid(object, "session_id")?;
        let notebook_id = required_uuid(object, "notebook_id")?;
        let notebook = self
            .require_notebook(context, session_id, notebook_id)
            .await?;
        validate_profile(&notebook.profile)?;
        let settings = parse_evaluation_settings(&notebook.document.settings, "notebook settings")?;
        let temporal_context = resolve_temporal_context(
            object.get("temporal_context"),
            &settings,
            "temporal_context",
        )?;
        let evaluation = self.evaluate_notebook(&notebook, settings, temporal_context);
        let evaluation_json = serde_json::to_value(&evaluation).map_err(|error| {
            ToolFailure::internal("serialize deterministic notebook evaluation", Some(error))
        })?;
        let diagnostics_json = serde_json::to_value(evaluation.diagnostics()).map_err(|error| {
            ToolFailure::internal("serialize notebook diagnostics", Some(error))
        })?;

        let execution = self
            .store
            .record_execution(StoreExecution {
                id: None,
                notebook_id,
                revision: notebook.revision,
                engine_version: evaluation.engine_version.clone(),
                catalog_version: evaluation.catalog_version.clone(),
                profile: notebook.profile.clone(),
                result: evaluation_json.clone(),
                diagnostics: diagnostics_json,
            })
            .await
            .map_err(ToolFailure::state)?;
        Ok(McpToolOutput::success(json!({
            "ok": evaluation.ok,
            "notebook": {"id": notebook_id, "revision": notebook.revision},
            "evaluation": evaluation_json,
            "execution": execution,
        })))
    }

    async fn require_session(
        &self,
        context: &ToolExecutionContext,
        session_id: Uuid,
    ) -> Result<sumsay_state::Session, ToolFailure> {
        let session = self
            .store
            .get_session(session_id)
            .await
            .map_err(ToolFailure::state)?
            .ok_or_else(|| ToolFailure::not_found("session", session_id))?;
        if let Some(caller) = context.managed_caller() {
            let owner = self
                .store
                .managed_session_owner(session_id)
                .await
                .map_err(ToolFailure::state)?;
            if owner.as_ref() != Some(&managed_owner(caller)) {
                // Do not expose whether the session was legacy/unowned or was
                // owned by a different managed task.
                return Err(ToolFailure::access_denied());
            }
        }
        Ok(session)
    }

    async fn require_notebook(
        &self,
        context: &ToolExecutionContext,
        session_id: Uuid,
        notebook_id: Uuid,
    ) -> Result<Notebook, ToolFailure> {
        self.require_session(context, session_id).await?;
        let notebook = self
            .store
            .get_notebook(notebook_id)
            .await
            .map_err(ToolFailure::state)?
            .ok_or_else(|| ToolFailure::not_found("notebook", notebook_id))?;
        if notebook.session_id != session_id {
            return Err(ToolFailure::invalid(
                "notebook_id does not belong to session_id",
                None::<serde_json::Error>,
            ));
        }
        Ok(notebook)
    }

    fn evaluate_notebook(
        &self,
        notebook: &Notebook,
        mut settings: EvaluationSettings,
        temporal_context: TemporalContext,
    ) -> NotebookEvaluation {
        let mut variables = BTreeMap::new();
        let mut previous = None;
        let mut block_values = Vec::new();
        let mut aggregate_diagnostic = None;
        let mut cells = Vec::with_capacity(notebook.document.cells.len());

        for cell in &notebook.document.cells {
            match cell.kind {
                CellKind::Text => cells.push(NotebookCellEvaluation::passive(cell)),
                CellKind::Separator => {
                    block_values.clear();
                    aggregate_diagnostic = None;
                    cells.push(NotebookCellEvaluation::passive(cell));
                }
                CellKind::Calculation => {
                    let mut context_variables = variables.clone();
                    if !block_values.is_empty() {
                        match self.engine.aggregate(Aggregate::Sum, &block_values) {
                            Ok(sum) => {
                                context_variables.insert("sum".to_owned(), sum.clone());
                                context_variables.insert("total".to_owned(), sum);
                            }
                            Err(diagnostic) => aggregate_diagnostic = Some(diagnostic),
                        }
                        match self.engine.aggregate(Aggregate::Average, &block_values) {
                            Ok(average) => {
                                context_variables.insert("avg".to_owned(), average.clone());
                                context_variables.insert("average".to_owned(), average);
                            }
                            Err(diagnostic) => aggregate_diagnostic = Some(diagnostic),
                        }
                    }
                    let result = self.engine.evaluate(
                        &cell.source,
                        &EvaluationContext {
                            variables: context_variables,
                            previous: previous.clone(),
                            settings: settings.clone(),
                            temporal_context: Some(temporal_context.clone()),
                        },
                    );
                    settings = result.settings.clone();
                    if result.is_ok() {
                        for (name, value) in &result.bindings {
                            variables.insert(name.clone(), value.clone());
                        }
                        if let Some(value) = &result.value {
                            previous = Some(value.clone());
                            block_values.push(value.clone());
                        }
                    }
                    cells.push(NotebookCellEvaluation::calculation(cell, result));
                }
            }
        }

        NotebookEvaluation {
            ok: cells.iter().all(NotebookCellEvaluation::is_ok),
            notebook_id: notebook.id,
            revision: notebook.revision,
            profile: notebook.profile.clone(),
            engine_version: ENGINE_VERSION.to_owned(),
            catalog_version: self.engine.catalog().version().to_owned(),
            place_alias_catalog_version: PLACE_ALIAS_CATALOG_VERSION.to_owned(),
            typed_value_version: TYPED_VALUE_VERSION,
            settings,
            temporal_context,
            cells,
            final_bindings: variables,
            previous,
            aggregate_diagnostic,
        }
    }
}

#[async_trait]
impl ToolExecutor for SumSayExecutor {
    async fn execute(&self, tool: ToolName, arguments: JsonValue) -> McpToolOutput {
        let context = ToolExecutionContext::Unmanaged;
        self.execute_with_context(&context, tool, arguments).await
    }

    async fn execute_with_context(
        &self,
        context: &ToolExecutionContext,
        tool: ToolName,
        arguments: JsonValue,
    ) -> McpToolOutput {
        let result = match tool {
            ToolName::CalculatorEvaluate => self.calculator_evaluate(&arguments).await,
            ToolName::CalculatorReference => self.calculator_reference(&arguments).await,
            ToolName::SessionOpen => self.session_open(context, &arguments).await,
            ToolName::SessionGet => self.session_get(context, &arguments).await,
            ToolName::NotebookCreate => self.notebook_create(context, &arguments).await,
            ToolName::NotebookGet => self.notebook_get(context, &arguments).await,
            ToolName::NotebookReplace => self.notebook_replace(context, &arguments).await,
            ToolName::NotebookEvaluate => self.notebook_evaluate(context, &arguments).await,
            ToolName::NotebookHistory => self.notebook_history(context, &arguments).await,
        };
        result.unwrap_or_else(ToolFailure::into_output)
    }
}

type ToolResult = Result<McpToolOutput, ToolFailure>;

fn managed_owner(caller: &crate::ManagedCaller) -> ManagedSessionOwner {
    ManagedSessionOwner {
        user_subject: caller.user_subject.clone(),
        device_id: caller.device_id.clone(),
        agent_instance_id: caller.agent_instance_id.clone(),
        task_id: caller.task_id.clone(),
    }
}

#[derive(Debug)]
struct ToolFailure {
    code: &'static str,
    message: String,
    details: Option<String>,
}

impl ToolFailure {
    fn invalid(message: impl Into<String>, error: Option<impl std::error::Error>) -> Self {
        Self {
            code: "invalid_arguments",
            message: message.into(),
            details: error.map(|error| error.to_string()),
        }
    }

    fn internal(message: impl Into<String>, error: Option<impl std::error::Error>) -> Self {
        Self {
            code: "internal_error",
            message: message.into(),
            details: error.map(|error| error.to_string()),
        }
    }

    fn state(error: StateError) -> Self {
        Self {
            code: "state_error",
            message: error.to_string(),
            details: None,
        }
    }

    fn not_found(kind: &'static str, id: Uuid) -> Self {
        Self {
            code: "not_found",
            message: format!("{kind} with ID {id} was not found"),
            details: None,
        }
    }

    fn access_denied() -> Self {
        Self {
            code: "session_access_denied",
            message: "managed caller is not authorized to access this session".to_owned(),
            details: None,
        }
    }

    fn into_output(self) -> McpToolOutput {
        let mut error = Map::new();
        error.insert("code".to_owned(), json!(self.code));
        error.insert("message".to_owned(), json!(self.message));
        if let Some(details) = self.details {
            error.insert("details".to_owned(), json!(details));
        }
        McpToolOutput {
            structured_content: json!({"ok": false, "error": error}),
            text: Some(format!("{}: {}", self.code, self.message)),
            is_error: true,
        }
    }
}

fn object(arguments: &JsonValue) -> Result<&Map<String, JsonValue>, ToolFailure> {
    arguments.as_object().ok_or_else(|| {
        ToolFailure::invalid(
            "tool arguments must be an object",
            None::<serde_json::Error>,
        )
    })
}

fn required_string<'a>(
    arguments: &'a Map<String, JsonValue>,
    field: &str,
) -> Result<&'a str, ToolFailure> {
    arguments
        .get(field)
        .and_then(JsonValue::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            ToolFailure::invalid(
                format!("{field} must be a non-empty string"),
                None::<serde_json::Error>,
            )
        })
}

fn optional_string(
    arguments: &Map<String, JsonValue>,
    field: &str,
) -> Result<Option<String>, ToolFailure> {
    match arguments.get(field) {
        Some(JsonValue::String(value)) => Ok(Some(value.clone())),
        Some(JsonValue::Null) | None => Ok(None),
        Some(_) => Err(ToolFailure::invalid(
            format!("{field} must be a string"),
            None::<serde_json::Error>,
        )),
    }
}

fn optional_settings(
    arguments: &Map<String, JsonValue>,
    field: &str,
) -> Result<Option<EvaluationSettings>, ToolFailure> {
    match arguments.get(field) {
        Some(value) if value.is_object() => parse_evaluation_settings(value, field).map(Some),
        Some(JsonValue::Null) | None => Ok(None),
        Some(_) => Err(ToolFailure::invalid(
            format!("{field} must be an object"),
            None::<serde_json::Error>,
        )),
    }
}

fn parse_evaluation_settings(
    value: &JsonValue,
    field: &str,
) -> Result<EvaluationSettings, ToolFailure> {
    let object = value.as_object().ok_or_else(|| {
        ToolFailure::invalid(
            format!("{field} must be an object"),
            None::<serde_json::Error>,
        )
    })?;
    reject_unknown_keys(object, field, &["css", "temporal"])?;
    if let Some(css) = object.get("css") {
        let css = css.as_object().ok_or_else(|| {
            ToolFailure::invalid(
                format!("{field}.css must be an object"),
                None::<serde_json::Error>,
            )
        })?;
        reject_unknown_keys(css, &format!("{field}.css"), &["ppi", "em_px"])?;
    }
    if let Some(temporal) = object.get("temporal") {
        let temporal = temporal.as_object().ok_or_else(|| {
            ToolFailure::invalid(
                format!("{field}.temporal must be an object"),
                None::<serde_json::Error>,
            )
        })?;
        reject_unknown_keys(
            temporal,
            &format!("{field}.temporal"),
            &["default_time_zone"],
        )?;
    }

    let settings =
        serde_json::from_value::<EvaluationSettings>(value.clone()).map_err(|error| {
            ToolFailure::invalid(
                format!("{field} must contain canonical SumSay settings"),
                Some(error),
            )
        })?;
    if settings.css.ppi.is_zero() || settings.css.ppi.is_negative() {
        return Err(ToolFailure::invalid(
            format!("{field}.css.ppi must be a positive decimal string"),
            None::<serde_json::Error>,
        ));
    }
    if settings.css.em_px.is_zero() || settings.css.em_px.is_negative() {
        return Err(ToolFailure::invalid(
            format!("{field}.css.em_px must be a positive decimal string"),
            None::<serde_json::Error>,
        ));
    }
    // This performs exact IANA-zone validation through the bundled database;
    // it does not consult a host clock or host time-zone configuration.
    TemporalContext::from_unix_seconds(0, &settings.temporal.default_time_zone).map_err(
        |error| {
            ToolFailure::invalid(
                format!("{field}.temporal.default_time_zone must be an exact IANA time zone"),
                Some(error),
            )
        },
    )?;
    Ok(settings)
}

fn settings_json(settings: &EvaluationSettings) -> Result<JsonValue, ToolFailure> {
    serde_json::to_value(settings)
        .map_err(|error| ToolFailure::internal("serialize canonical SumSay settings", Some(error)))
}

fn resolve_temporal_context(
    value: Option<&JsonValue>,
    settings: &EvaluationSettings,
    field: &str,
) -> Result<TemporalContext, ToolFailure> {
    match value {
        Some(value) if value.is_object() => parse_temporal_context(value, settings, field),
        Some(JsonValue::Null) | None => temporal_context_from_system_clock(settings, field),
        Some(_) => Err(ToolFailure::invalid(
            format!("{field} must be an object"),
            None::<serde_json::Error>,
        )),
    }
}

fn parse_temporal_context(
    value: &JsonValue,
    settings: &EvaluationSettings,
    field: &str,
) -> Result<TemporalContext, ToolFailure> {
    let object = value.as_object().ok_or_else(|| {
        ToolFailure::invalid(
            format!("{field} must be an object"),
            None::<serde_json::Error>,
        )
    })?;
    reject_unknown_keys(object, field, &["now", "default_time_zone", "tzdb_version"])?;
    if let Some(now) = object.get("now") {
        let now = now.as_object().ok_or_else(|| {
            ToolFailure::invalid(
                format!("{field}.now must be an object"),
                None::<serde_json::Error>,
            )
        })?;
        reject_unknown_keys(
            now,
            &format!("{field}.now"),
            &["unix_seconds", "nanosecond", "time_zone"],
        )?;
    }
    let supplied = serde_json::from_value::<TemporalContext>(value.clone()).map_err(|error| {
        ToolFailure::invalid(
            format!("{field} must be a canonical SumSay temporal context"),
            Some(error),
        )
    })?;
    supplied.validate_bundled_tzdb().map_err(|error| {
        ToolFailure::invalid(
            format!("{field}.tzdb_version must match this runtime"),
            Some(error),
        )
    })?;
    // Validate the supplied display zone before the context is normalized to
    // its default zone. This catches forged/deserialized invalid zone names.
    supplied.now.display().map_err(|error| {
        ToolFailure::invalid(
            format!("{field}.now must contain a valid timestamp and IANA time zone"),
            Some(error),
        )
    })?;
    let context =
        TemporalContext::new(supplied.now, &supplied.default_time_zone).map_err(|error| {
            ToolFailure::invalid(
                format!("{field}.default_time_zone must be an exact IANA time zone"),
                Some(error),
            )
        })?;
    if context.default_time_zone != settings.temporal.default_time_zone {
        return Err(ToolFailure::invalid(
            format!("{field}.default_time_zone must match settings.temporal.default_time_zone"),
            None::<serde_json::Error>,
        ));
    }
    Ok(context)
}

fn temporal_context_from_system_clock(
    settings: &EvaluationSettings,
    field: &str,
) -> Result<TemporalContext, ToolFailure> {
    // Capture `now` exactly once at the runtime boundary. The pure core only
    // receives the resulting serializable context and never reads a clock.
    let now = SystemTime::now();
    let (seconds, nanosecond) = system_time_unix_parts(now)?;
    let datetime =
        DateTimeValue::from_unix_parts(seconds, nanosecond, &settings.temporal.default_time_zone)
            .map_err(|error| {
            ToolFailure::invalid(
                format!("{field} could not resolve settings.temporal.default_time_zone"),
                Some(error),
            )
        })?;
    TemporalContext::new(datetime, &settings.temporal.default_time_zone).map_err(|error| {
        ToolFailure::invalid(
            format!("{field} could not create a temporal context"),
            Some(error),
        )
    })
}

fn system_time_unix_parts(now: SystemTime) -> Result<(i64, i32), ToolFailure> {
    match now.duration_since(UNIX_EPOCH) {
        Ok(duration) => {
            let seconds = i64::try_from(duration.as_secs()).map_err(|error| {
                ToolFailure::internal("system clock seconds exceed SumSay range", Some(error))
            })?;
            let nanosecond = i32::try_from(duration.subsec_nanos()).map_err(|error| {
                ToolFailure::internal("system clock nanoseconds exceed SumSay range", Some(error))
            })?;
            Ok((seconds, nanosecond))
        }
        Err(error) => {
            let duration = error.duration();
            let seconds = i64::try_from(duration.as_secs()).map_err(|error| {
                ToolFailure::internal("system clock seconds exceed SumSay range", Some(error))
            })?;
            let negative_seconds = seconds.checked_neg().ok_or_else(|| {
                ToolFailure::internal(
                    "system clock seconds exceed SumSay range",
                    None::<serde_json::Error>,
                )
            })?;
            let nanosecond = i32::try_from(duration.subsec_nanos()).map_err(|error| {
                ToolFailure::internal("system clock nanoseconds exceed SumSay range", Some(error))
            })?;
            Ok((negative_seconds, -nanosecond))
        }
    }
}

fn reject_unknown_keys(
    object: &Map<String, JsonValue>,
    field: &str,
    allowed: &[&str],
) -> Result<(), ToolFailure> {
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(ToolFailure::invalid(
            format!("{field} contains unsupported field `{key}`"),
            None::<serde_json::Error>,
        ));
    }
    Ok(())
}

fn required_uuid(arguments: &Map<String, JsonValue>, field: &str) -> Result<Uuid, ToolFailure> {
    let value = required_string(arguments, field)?;
    value
        .parse()
        .map_err(|error| ToolFailure::invalid(format!("{field} must be a UUID"), Some(error)))
}

fn optional_uuid(
    arguments: &Map<String, JsonValue>,
    field: &str,
) -> Result<Option<Uuid>, ToolFailure> {
    match optional_string(arguments, field)? {
        Some(value) => value
            .parse()
            .map(Some)
            .map_err(|error| ToolFailure::invalid(format!("{field} must be a UUID"), Some(error))),
        None => Ok(None),
    }
}

fn required_i64(arguments: &Map<String, JsonValue>, field: &str) -> Result<i64, ToolFailure> {
    arguments
        .get(field)
        .and_then(JsonValue::as_i64)
        .ok_or_else(|| {
            ToolFailure::invalid(
                format!("{field} must be an integer"),
                None::<serde_json::Error>,
            )
        })
}

fn validate_profile(profile: &str) -> Result<(), ToolFailure> {
    if profile == PROFILE_ID {
        Ok(())
    } else {
        Err(ToolFailure::invalid(
            format!("profile must be {PROFILE_ID}"),
            None::<serde_json::Error>,
        ))
    }
}

#[derive(Debug, Deserialize)]
struct IncomingCell {
    #[serde(default)]
    id: Option<Uuid>,
    kind: CellKind,
    source: String,
}

fn parse_cells(
    value: Option<&JsonValue>,
    require_id: bool,
) -> Result<Vec<NotebookCell>, ToolFailure> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let incoming: Vec<IncomingCell> = serde_json::from_value(value.clone()).map_err(|error| {
        ToolFailure::invalid("cells must be an array of notebook cells", Some(error))
    })?;
    incoming
        .into_iter()
        .map(|cell| {
            let id = match cell.id {
                Some(id) => id,
                None if require_id => {
                    return Err(ToolFailure::invalid(
                        "each replacement cell must include its stable id",
                        None::<serde_json::Error>,
                    ));
                }
                None => Uuid::new_v4(),
            };
            Ok(NotebookCell {
                id,
                kind: cell.kind,
                source: cell.source,
            })
        })
        .collect()
}

fn evaluation_payload(result: &EvaluationResult, temporal_context: &TemporalContext) -> JsonValue {
    let display = result.value.as_ref().map(Value::as_display);
    let canonical = result.value.as_ref().map(Value::canonical);
    let mut payload = json!({
        "ok": result.is_ok(),
        "value": result.value,
        "display": display,
        "canonical": canonical,
        "bindings": result.bindings,
        "diagnostics": result.diagnostics,
        "settings": result.settings,
        "temporal_context": temporal_context,
        "profile": result.profile,
        "engine_version": result.engine_version,
        "catalog_version": result.catalog_version,
        "place_alias_catalog_version": result.place_alias_catalog_version,
        "input_interpretation": result.input_interpretation,
        "typed_value_version": result.typed_value_version,
    });
    insert_optional_result_field(&mut payload, result, "input_interpretations");
    payload
}

/// Surface additive core result fields without coupling this runtime release to
/// a particular core struct revision. This lets a newer core expose a
/// statement-level `input_interpretations` array while older cores continue to
/// emit the established singular `input_interpretation` field unchanged.
fn insert_optional_result_field(payload: &mut JsonValue, result: &EvaluationResult, field: &str) {
    let Some(value) = optional_result_field(result, field) else {
        return;
    };
    let Some(object) = payload.as_object_mut() else {
        return;
    };
    object.insert(field.to_owned(), value);
}

fn optional_result_field(result: &EvaluationResult, field: &str) -> Option<JsonValue> {
    let serialized = serde_json::to_value(result).ok()?;
    serialized
        .as_object()?
        .get(field)
        .cloned()
        .filter(|value| !value.is_null())
}

#[derive(Clone, Debug, Serialize)]
struct NotebookEvaluation {
    ok: bool,
    notebook_id: Uuid,
    revision: i64,
    profile: String,
    engine_version: String,
    catalog_version: String,
    place_alias_catalog_version: String,
    typed_value_version: u32,
    settings: EvaluationSettings,
    temporal_context: TemporalContext,
    cells: Vec<NotebookCellEvaluation>,
    final_bindings: BTreeMap<String, Value>,
    previous: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    aggregate_diagnostic: Option<Diagnostic>,
}

impl NotebookEvaluation {
    fn diagnostics(&self) -> Vec<NotebookDiagnostic> {
        let mut diagnostics = self
            .cells
            .iter()
            .filter(|cell| !cell.diagnostics.is_empty())
            .map(|cell| NotebookDiagnostic {
                cell_id: cell.cell_id,
                diagnostics: cell.diagnostics.clone(),
            })
            .collect::<Vec<_>>();
        if let Some(diagnostic) = &self.aggregate_diagnostic {
            diagnostics.push(NotebookDiagnostic {
                cell_id: Uuid::nil(),
                diagnostics: vec![diagnostic.clone()],
            });
        }
        diagnostics
    }
}

#[derive(Clone, Debug, Serialize)]
struct NotebookDiagnostic {
    cell_id: Uuid,
    diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Debug, Serialize)]
struct NotebookCellEvaluation {
    cell_id: Uuid,
    kind: CellKind,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    display: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    canonical: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_interpretation: Option<InputInterpretation>,
    /// A newer core may provide one interpretation per statement. It is kept
    /// as serialized JSON to preserve forward compatibility with the runtime
    /// binary while retaining the established singular typed field above.
    #[serde(skip_serializing_if = "Option::is_none")]
    input_interpretations: Option<JsonValue>,
    bindings: BTreeMap<String, Value>,
    diagnostics: Vec<Diagnostic>,
}

impl NotebookCellEvaluation {
    fn passive(cell: &NotebookCell) -> Self {
        Self {
            cell_id: cell.id,
            kind: cell.kind,
            ok: true,
            value: None,
            display: None,
            canonical: None,
            input_interpretation: None,
            input_interpretations: None,
            bindings: BTreeMap::new(),
            diagnostics: Vec::new(),
        }
    }

    fn calculation(cell: &NotebookCell, result: EvaluationResult) -> Self {
        let display = result.value.as_ref().map(Value::as_display);
        let canonical = result.value.as_ref().map(Value::canonical);
        let input_interpretations = optional_result_field(&result, "input_interpretations");
        Self {
            cell_id: cell.id,
            kind: cell.kind,
            ok: result.is_ok(),
            value: result.value,
            display,
            canonical,
            input_interpretation: result.input_interpretation,
            input_interpretations,
            bindings: result.bindings,
            diagnostics: result.diagnostics,
        }
    }

    fn is_ok(&self) -> bool {
        self.ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn executor() -> SumSayExecutor {
        let directory = tempfile::tempdir().unwrap();
        // Keep the directory alive for the test process by intentionally
        // leaking it; SQLite owns open file handles until the async test ends.
        let path = directory.keep();
        SumSayExecutor::new(StateStore::open(path).await.unwrap())
    }

    fn managed_context(task_id: &str) -> ToolExecutionContext {
        ToolExecutionContext::Managed(crate::ManagedCaller::new(
            "user-1".to_owned(),
            "device-1".to_owned(),
            "agent-1".to_owned(),
            task_id.to_owned(),
        ))
    }

    fn assert_session_access_denied(output: &McpToolOutput) {
        assert!(output.is_error);
        assert_eq!(
            output.structured_content["error"]["code"],
            "session_access_denied"
        );
    }

    #[tokio::test]
    async fn managed_sessions_are_isolated_across_tasks_for_all_stateful_tools() {
        let executor = executor().await;
        let owner_a = managed_context("task-a");
        let owner_b = managed_context("task-b");
        let session = executor
            .execute_with_context(&owner_a, ToolName::SessionOpen, json!({}))
            .await;
        assert!(!session.is_error);
        let session_id = session.structured_content["session"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let owner = executor
            .store()
            .managed_session_owner(session_id.parse().unwrap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(owner.task_id, "task-a");

        let notebook = executor
            .execute_with_context(
                &owner_a,
                ToolName::NotebookCreate,
                json!({"session_id": session_id, "title": "managed", "cells": []}),
            )
            .await;
        assert!(!notebook.is_error);
        let notebook_id = notebook.structured_content["notebook"]["id"]
            .as_str()
            .unwrap()
            .to_owned();

        for (tool, arguments) in [
            (ToolName::SessionOpen, json!({"session_id": session_id})),
            (ToolName::SessionGet, json!({"session_id": session_id})),
            (
                ToolName::NotebookCreate,
                json!({"session_id": session_id, "title": "forbidden", "cells": []}),
            ),
            (
                ToolName::NotebookGet,
                json!({"session_id": session_id, "notebook_id": notebook_id}),
            ),
            (
                ToolName::NotebookReplace,
                json!({"session_id": session_id, "notebook_id": notebook_id, "expected_revision": 1, "cells": []}),
            ),
            (
                ToolName::NotebookEvaluate,
                json!({"session_id": session_id, "notebook_id": notebook_id}),
            ),
            (
                ToolName::NotebookHistory,
                json!({"session_id": session_id, "notebook_id": notebook_id}),
            ),
        ] {
            let denied = executor
                .execute_with_context(&owner_b, tool, arguments)
                .await;
            assert_session_access_denied(&denied);
        }

        let allowed = executor
            .execute_with_context(
                &owner_a,
                ToolName::NotebookEvaluate,
                json!({"session_id": session_id, "notebook_id": notebook_id}),
            )
            .await;
        assert!(!allowed.is_error);
    }

    #[tokio::test]
    async fn managed_mode_rejects_unowned_developer_sessions_without_adopting_them() {
        let executor = executor().await;
        let developer_session = executor.execute(ToolName::SessionOpen, json!({})).await;
        assert!(!developer_session.is_error);
        let session_id = developer_session.structured_content["session"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(
            executor
                .store()
                .managed_session_owner(session_id.parse().unwrap())
                .await
                .unwrap()
                .is_none()
        );

        let managed = managed_context("task-a");
        let denied = executor
            .execute_with_context(
                &managed,
                ToolName::SessionOpen,
                json!({"session_id": session_id}),
            )
            .await;
        assert_session_access_denied(&denied);
        assert!(
            executor
                .store()
                .managed_session_owner(session_id.parse().unwrap())
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn managed_session_owner_survives_restart_and_rejects_a_new_task() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().to_path_buf();
        let owner_a = managed_context("task-a");
        let session_id = {
            let store = StateStore::open(&path).await.unwrap();
            let executor = SumSayExecutor::new(store.clone());
            let created = executor
                .execute_with_context(&owner_a, ToolName::SessionOpen, json!({}))
                .await;
            assert!(!created.is_error);
            let session_id = created.structured_content["session"]["id"]
                .as_str()
                .unwrap()
                .to_owned();
            drop(executor);
            store.shutdown().await.unwrap();
            session_id
        };

        let reopened_store = StateStore::open(&path).await.unwrap();
        let reopened = SumSayExecutor::new(reopened_store.clone());
        let resumed = reopened
            .execute_with_context(
                &owner_a,
                ToolName::SessionOpen,
                json!({"session_id": session_id}),
            )
            .await;
        assert!(!resumed.is_error);

        let denied = reopened
            .execute_with_context(
                &managed_context("task-b"),
                ToolName::SessionGet,
                json!({"session_id": session_id}),
            )
            .await;
        assert_session_access_denied(&denied);
        drop(reopened);
        reopened_store.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn evaluates_a_pure_expression_with_canonical_output() {
        let executor = executor().await;
        let output = executor
            .execute(ToolName::CalculatorEvaluate, json!({"source": "1 plus 2"}))
            .await;
        assert!(!output.is_error);
        assert_eq!(output.structured_content["canonical"], "3");
        assert_eq!(
            output.structured_content["typed_value_version"],
            TYPED_VALUE_VERSION
        );
    }

    #[tokio::test]
    async fn calculator_reference_is_read_only_and_requires_no_arguments() {
        let executor = executor().await;
        let output = executor
            .execute(ToolName::CalculatorReference, json!({}))
            .await;

        assert!(!output.is_error);
        assert_eq!(output.structured_content["ok"], true);
        let reference = &output.structured_content["reference"];
        assert_eq!(
            reference["reference_version"],
            "sumsay-calculator-reference-v2"
        );
        assert_eq!(reference["profile_id"], PROFILE_ID);
        assert!(
            reference["functions"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
        );
        assert!(
            reference["operators"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
        );
        assert!(
            reference["units"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
        );
        assert!(
            reference["places"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
        );
        for function in [
            "count",
            "sum",
            "mean",
            "median",
            "mode",
            "variance",
            "stddev",
            "sample_variance",
            "sample_stddev",
            "percentile",
            "range",
        ] {
            assert!(
                reference["functions"]
                    .as_array()
                    .is_some_and(|items| { items.iter().any(|item| item["name"] == function) }),
                "missing collection function from calculator.reference: {function}"
            );
        }
        for rule in [
            "lists",
            "integer_ranges",
            "collection_statistics",
            "collection_units",
        ] {
            assert!(
                reference["operators"]
                    .as_array()
                    .is_some_and(|items| { items.iter().any(|item| item["name"] == rule) }),
                "missing collection rule from calculator.reference: {rule}"
            );
        }

        let invalid = executor
            .execute(ToolName::CalculatorReference, json!({"source": "1 + 1"}))
            .await;
        assert!(invalid.is_error);
        assert_eq!(
            invalid.structured_content["error"]["code"],
            "invalid_arguments"
        );
    }

    #[tokio::test]
    async fn calculator_questions_report_the_strict_interpretation_used() {
        let executor = executor().await;
        let output = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({"source": "\nwhat is the conversion for 1 kg to g?\r\n\r\n"}),
            )
            .await;

        assert!(!output.is_error);
        assert_eq!(output.structured_content["ok"], true);
        assert_eq!(output.structured_content["display"], "1000 g");
        assert_eq!(
            output.structured_content["input_interpretation"]["template"],
            "conversion_question"
        );
        assert_eq!(
            output.structured_content["input_interpretation"]["normalized_source"],
            "1 kg to g"
        );
        assert_eq!(
            output.structured_content["input_interpretation"]["rules"],
            json!(["question_conversion"])
        );
    }

    #[tokio::test]
    async fn calculator_v4_best_effort_language_is_transparent_and_strict_input_stays_strict() {
        let executor = executor().await;

        let fuzzy_conversion = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({
                    "source": "could you please tell me what is the convertion for 1 kg into g?"
                }),
            )
            .await;
        assert!(!fuzzy_conversion.is_error);
        assert_eq!(fuzzy_conversion.structured_content["display"], "1000 g");
        let conversion = &fuzzy_conversion.structured_content["input_interpretation"];
        assert_eq!(conversion["normalized_source"], "1 kg to g");
        assert_eq!(conversion["confidence"], "high");
        assert_eq!(conversion["corrections"][0]["original"], "convertion");
        assert_eq!(conversion["corrections"][0]["replacement"], "conversion");

        let courtesy_sum = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({"source": "hey, calculate sum of 1, 2 and 3 please thanks"}),
            )
            .await;
        assert!(!courtesy_sum.is_error);
        assert_eq!(courtesy_sum.structured_content["display"], "6");
        let sum = &courtesy_sum.structured_content["input_interpretation"];
        assert_eq!(sum["normalized_source"], "(1) + (2) + (3)");
        assert_eq!(sum["confidence"], "high");
        assert_eq!(sum["ignored_preamble"]["text"], "hey, ");
        assert_eq!(sum["ignored_suffix"]["text"], " please thanks");
        assert!(
            sum["rules"]
                .as_array()
                .unwrap()
                .iter()
                .any(|rule| rule == "semantic_sum_of")
        );

        let strict_conversion = executor
            .execute(ToolName::CalculatorEvaluate, json!({"source": "1 m to cm"}))
            .await;
        assert!(!strict_conversion.is_error);
        assert_eq!(strict_conversion.structured_content["display"], "100 cm");
        assert!(strict_conversion.structured_content["input_interpretation"].is_null());
    }

    #[tokio::test]
    async fn calculator_exposes_corrected_operator_metadata_without_rewriting_a_binding() {
        let executor = executor().await;

        let corrected = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({"source": "20 divied by 4"}),
            )
            .await;
        assert!(!corrected.is_error);
        assert_eq!(corrected.structured_content["ok"], true);
        assert_eq!(corrected.structured_content["display"], "5");
        let interpretation = &corrected.structured_content["input_interpretation"];
        assert_eq!(interpretation["template"], "operator_vocabulary");
        assert_eq!(interpretation["normalized_source"], "20 / 4");
        assert_eq!(interpretation["rules"], json!(["division_divided_by"]));
        assert_eq!(interpretation["confidence"], "high");
        assert_eq!(
            interpretation["corrections"],
            json!([
                {
                    "original": "divied",
                    "replacement": "divided",
                    "span": {"start": 3, "end": 9}
                }
            ])
        );

        let binding = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({"source": "divied = 20\ndivied"}),
            )
            .await;
        assert!(!binding.is_error);
        assert_eq!(binding.structured_content["display"], "20");
        assert!(binding.structured_content["input_interpretation"].is_null());
        assert!(binding.structured_content["input_interpretations"].is_null());
    }

    #[test]
    fn serialized_result_metadata_bridge_preserves_additive_interpretations() {
        let result = Engine::new().evaluate("20 divided by 4", &EvaluationContext::default());
        let mut payload = json!({"ok": result.is_ok()});
        insert_optional_result_field(&mut payload, &result, "input_interpretation");

        assert_eq!(
            payload["input_interpretation"]["normalized_source"],
            "20 / 4"
        );
        assert_eq!(
            payload["input_interpretation"]["rules"],
            json!(["division_divided_by"])
        );

        let multiline = Engine::new().evaluate(
            "v = calculate 2 plus 2\nwhat is v times 3?",
            &EvaluationContext::default(),
        );
        let mut multiline_payload = json!({"ok": multiline.is_ok()});
        insert_optional_result_field(&mut multiline_payload, &multiline, "input_interpretations");
        assert_eq!(
            multiline_payload["input_interpretations"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            multiline_payload["input_interpretations"][0]["normalized_source"],
            "2 + 2"
        );
        assert_eq!(
            multiline_payload["input_interpretations"][1]["normalized_source"],
            "v * 3"
        );
    }

    #[tokio::test]
    async fn calculator_reports_question_and_operator_vocabulary_rules() {
        let executor = executor().await;
        let question = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({"source": "what does 1 kg equal in g?"}),
            )
            .await;
        assert!(!question.is_error);
        assert_eq!(question.structured_content["display"], "1000 g");
        assert_eq!(
            question.structured_content["input_interpretation"]["template"],
            "what_does_equal"
        );
        assert_eq!(
            question.structured_content["input_interpretation"]["normalized_source"],
            "1 kg in g"
        );
        assert_eq!(
            question.structured_content["input_interpretation"]["rules"],
            json!(["question_what_does_equal"])
        );

        let vocabulary = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({"source": "0b1100 bitwise and 0b1010"}),
            )
            .await;
        assert!(!vocabulary.is_error);
        assert_eq!(vocabulary.structured_content["canonical"], "8");
        assert_eq!(
            vocabulary.structured_content["input_interpretation"]["template"],
            "operator_vocabulary"
        );
        assert_eq!(
            vocabulary.structured_content["input_interpretation"]["normalized_source"],
            "0b1100 & 0b1010"
        );
        assert_eq!(
            vocabulary.structured_content["input_interpretation"]["rules"],
            json!(["bitwise_and"])
        );

        let time = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({
                    "source": "what time is it in Kolkata?",
                    "temporal_context": explicit_temporal_context("UTC", 0)
                }),
            )
            .await;
        assert!(!time.is_error);
        assert_eq!(
            time.structured_content["value"]["value"]["time_zone"],
            "Asia/Kolkata"
        );
        assert_eq!(
            time.structured_content["input_interpretation"]["template"],
            "time_question"
        );
    }

    #[tokio::test]
    async fn calculator_requests_are_stateless_while_multiline_bindings_stay_local() {
        let executor = executor().await;
        let assigned = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({
                    "source": "v = 20; v2 = 5%\nv times 7 - v2\nv + 10"
                }),
            )
            .await;
        assert!(!assigned.is_error);
        assert_eq!(assigned.structured_content["ok"], true);
        assert_eq!(assigned.structured_content["canonical"], "30");
        assert!(assigned.structured_content["bindings"]["v"].is_object());
        assert!(assigned.structured_content["bindings"]["v2"].is_object());

        let later_request = executor
            .execute(ToolName::CalculatorEvaluate, json!({"source": "v + 10"}))
            .await;
        assert!(!later_request.is_error);
        assert_eq!(later_request.structured_content["ok"], false);
        assert_eq!(later_request.structured_content["bindings"], json!({}));
    }

    #[tokio::test]
    async fn calculator_collections_are_typed_and_remain_request_local() {
        let executor = executor().await;

        let range = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({"source": "range(1, 5)"}),
            )
            .await;
        assert!(!range.is_error);
        assert_eq!(range.structured_content["ok"], true);
        assert_eq!(range.structured_content["display"], "[1, 2, 3, 4, 5]");
        assert_eq!(range.structured_content["canonical"], "[1, 2, 3, 4, 5]");
        assert_eq!(range.structured_content["value"]["kind"], "list");
        let values = range.structured_content["value"]["values"]
            .as_array()
            .expect("range must return serialized list elements");
        assert_eq!(values.len(), 5);
        assert!(values.iter().all(|value| value["kind"] == "integer"));

        let assigned = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({"source": "values = range(1, 3); sum(values)"}),
            )
            .await;
        assert!(!assigned.is_error);
        assert_eq!(assigned.structured_content["canonical"], "6");
        assert_eq!(
            assigned.structured_content["bindings"]["values"]["kind"],
            "list"
        );

        let later_request = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({"source": "sum(values)"}),
            )
            .await;
        assert!(!later_request.is_error);
        assert_eq!(later_request.structured_content["ok"], false);
        assert_eq!(later_request.structured_content["bindings"], json!({}));
    }

    #[tokio::test]
    async fn calculator_accepts_serialized_list_values_in_explicit_variables() {
        let executor = executor().await;
        let readings = serde_json::to_value(Value::list(vec![
            Value::integer(1_i64),
            Value::integer(2_i64),
            Value::integer(3_i64),
        ]))
        .expect("typed list values must serialize for the MCP variables field");

        let output = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({
                    "source": "mean(readings)",
                    "variables": {"readings": readings},
                }),
            )
            .await;

        assert!(!output.is_error);
        assert_eq!(output.structured_content["ok"], true);
        assert_eq!(output.structured_content["canonical"], "2");
        assert_eq!(output.structured_content["display"], "2");
    }

    #[tokio::test]
    async fn persists_notebook_and_keeps_handles_explicit() {
        let executor = executor().await;
        let session = executor.execute(ToolName::SessionOpen, json!({})).await;
        assert_eq!(session.structured_content["session"]["profile"], PROFILE_ID);
        let session_id = session.structured_content["session"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let create = executor
            .execute(
                ToolName::NotebookCreate,
                json!({
                    "session_id": session_id,
                    "title": "test",
                    "cells": [
                        {"kind": "calculation", "source": "first: 2"},
                        {"kind": "calculation", "source": "prev plus first"}
                    ]
                }),
            )
            .await;
        assert!(!create.is_error);
        let notebook_id = create.structured_content["notebook"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let evaluation = executor
            .execute(
                ToolName::NotebookEvaluate,
                json!({"session_id": session_id, "notebook_id": notebook_id}),
            )
            .await;
        assert!(!evaluation.is_error);
        assert_eq!(
            evaluation.structured_content["evaluation"]["cells"][1]["canonical"],
            "4"
        );
        assert_eq!(
            evaluation.structured_content["evaluation"]["typed_value_version"],
            TYPED_VALUE_VERSION
        );
        assert_eq!(
            evaluation.structured_content["evaluation"]["cells"][1]["input_interpretation"]["template"],
            "operator_vocabulary"
        );
        assert_eq!(
            evaluation.structured_content["evaluation"]["cells"][1]["input_interpretation"]["normalized_source"],
            "prev + first"
        );
    }

    #[tokio::test]
    async fn notebook_evaluation_scopes_multiline_bindings_to_its_notebook() {
        let executor = executor().await;
        let session = executor.execute(ToolName::SessionOpen, json!({})).await;
        let session_id = session.structured_content["session"]["id"]
            .as_str()
            .unwrap()
            .to_owned();

        let first_notebook = executor
            .execute(
                ToolName::NotebookCreate,
                json!({
                    "session_id": session_id,
                    "title": "multiline",
                    "cells": [
                        {
                            "kind": "calculation",
                            "source": "v = 20\nv2 = 5%\nv times 7 - v2\nv + 10"
                        },
                        {"kind": "calculation", "source": "v * 2"}
                    ]
                }),
            )
            .await;
        let first_notebook_id = first_notebook.structured_content["notebook"]["id"]
            .as_str()
            .unwrap()
            .to_owned();

        let first_evaluation = executor
            .execute(
                ToolName::NotebookEvaluate,
                json!({"session_id": session_id, "notebook_id": first_notebook_id}),
            )
            .await;
        assert!(!first_evaluation.is_error);
        assert_eq!(
            first_evaluation.structured_content["evaluation"]["cells"][0]["canonical"],
            "30"
        );
        assert_eq!(
            first_evaluation.structured_content["evaluation"]["cells"][1]["canonical"],
            "40"
        );

        let repeated_evaluation = executor
            .execute(
                ToolName::NotebookEvaluate,
                json!({"session_id": session_id, "notebook_id": first_notebook_id}),
            )
            .await;
        assert_eq!(
            repeated_evaluation.structured_content["evaluation"]["cells"][1]["canonical"],
            "40"
        );

        let isolated_notebook = executor
            .execute(
                ToolName::NotebookCreate,
                json!({
                    "session_id": session_id,
                    "title": "isolated",
                    "cells": [{"kind": "calculation", "source": "v + 1"}]
                }),
            )
            .await;
        let isolated_notebook_id = isolated_notebook.structured_content["notebook"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let isolated_evaluation = executor
            .execute(
                ToolName::NotebookEvaluate,
                json!({"session_id": session_id, "notebook_id": isolated_notebook_id}),
            )
            .await;
        assert!(!isolated_evaluation.is_error);
        assert_eq!(
            isolated_evaluation.structured_content["evaluation"]["ok"],
            false
        );
        assert_eq!(
            isolated_evaluation.structured_content["evaluation"]["cells"][0]["ok"],
            false
        );
        assert_eq!(
            isolated_evaluation.structured_content["evaluation"]["final_bindings"],
            json!({})
        );
    }

    #[tokio::test]
    async fn notebook_collection_bindings_stay_with_their_notebook() {
        let executor = executor().await;
        let session = executor.execute(ToolName::SessionOpen, json!({})).await;
        let session_id = session.structured_content["session"]["id"]
            .as_str()
            .unwrap()
            .to_owned();

        let notebook = executor
            .execute(
                ToolName::NotebookCreate,
                json!({
                    "session_id": session_id,
                    "title": "collection bindings",
                    "cells": [
                        {"kind": "calculation", "source": "values = range(1, 3)"},
                        {"kind": "calculation", "source": "sum(values)"},
                    ],
                }),
            )
            .await;
        assert!(!notebook.is_error);
        let notebook_id = notebook.structured_content["notebook"]["id"]
            .as_str()
            .unwrap()
            .to_owned();

        let evaluation = executor
            .execute(
                ToolName::NotebookEvaluate,
                json!({"session_id": session_id, "notebook_id": notebook_id}),
            )
            .await;
        assert!(!evaluation.is_error);
        let result = &evaluation.structured_content["evaluation"];
        assert_eq!(result["cells"][0]["value"]["kind"], "list");
        assert_eq!(result["cells"][1]["canonical"], "6");
        assert_eq!(result["final_bindings"]["values"]["kind"], "list");

        let isolated_notebook = executor
            .execute(
                ToolName::NotebookCreate,
                json!({
                    "session_id": session_id,
                    "title": "collection isolation",
                    "cells": [{"kind": "calculation", "source": "sum(values)"}],
                }),
            )
            .await;
        assert!(!isolated_notebook.is_error);
        let isolated_notebook_id = isolated_notebook.structured_content["notebook"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let isolated_evaluation = executor
            .execute(
                ToolName::NotebookEvaluate,
                json!({"session_id": session_id, "notebook_id": isolated_notebook_id}),
            )
            .await;
        assert!(!isolated_evaluation.is_error);
        assert_eq!(
            isolated_evaluation.structured_content["evaluation"]["cells"][0]["ok"],
            false
        );
        assert_eq!(
            isolated_evaluation.structured_content["evaluation"]["final_bindings"],
            json!({})
        );
    }

    #[tokio::test]
    async fn accepts_legacy_typed_values_in_explicit_variables() {
        let executor = executor().await;
        let legacy_meter = json!({
            "kind": "quantity",
            "quantity": {
                "amount": "1",
                "dimension": {
                    "length": 1,
                    "mass": 0,
                    "time": 0,
                    "temperature": 0,
                    "data": 0
                },
                "display_unit": null
            }
        });
        let output = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({"source": "distance in cm", "variables": {"distance": legacy_meter}}),
            )
            .await;

        assert!(!output.is_error);
        assert_eq!(output.structured_content["display"], "100 cm");
    }

    #[tokio::test]
    async fn calculator_settings_and_explicit_context_are_serialized_canonically() {
        let executor = executor().await;
        let output = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({
                    "source": "1 plus 2",
                    "settings": {
                        "css": {"ppi": "192", "em_px": "20"},
                        "temporal": {"default_time_zone": "UTC"}
                    },
                    "temporal_context": explicit_temporal_context("UTC", 1_786_320_000)
                }),
            )
            .await;

        assert!(!output.is_error);
        assert_eq!(output.structured_content["canonical"], "3");
        assert_eq!(output.structured_content["settings"]["css"]["ppi"], "192");
        assert_eq!(
            output.structured_content["settings"]["temporal"]["default_time_zone"],
            "UTC"
        );
        assert_eq!(
            output.structured_content["temporal_context"]["now"]["unix_seconds"],
            1_786_320_000_i64
        );
        assert_eq!(
            output.structured_content["temporal_context"]["tzdb_version"],
            sumsay_core::bundled_tzdb_version()
        );
    }

    #[tokio::test]
    async fn calculator_replays_temporal_now_from_the_explicit_context() {
        let executor = executor().await;
        let output = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({
                    "source": "now()",
                    "temporal_context": explicit_temporal_context("UTC", 0)
                }),
            )
            .await;

        assert!(!output.is_error);
        assert_eq!(
            output.structured_content["canonical"],
            "1970-01-01T00:00:00Z"
        );
        assert_eq!(
            output.structured_content["temporal_context"]["now"]["unix_seconds"],
            0
        );
    }

    #[tokio::test]
    async fn calculator_datetime_display_is_concise_while_exact_fields_are_preserved() {
        let executor = executor().await;
        let output = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({
                    "source": "datetime(\"2026-08-06T06:09:16.1031507Z\", \"Asia/Kolkata\")"
                }),
            )
            .await;

        assert!(!output.is_error);
        assert_eq!(
            output.structured_content["display"],
            "06 Aug 2026, 11:39 AM (Asia/Kolkata)"
        );
        assert_eq!(
            output.structured_content["canonical"],
            "2026-08-06T06:09:16.1031507Z"
        );
        assert_eq!(output.structured_content["value"]["kind"], "date_time");
        assert_eq!(
            output.structured_content["value"]["value"]["unix_seconds"],
            1_785_996_556_i64
        );
        assert_eq!(
            output.structured_content["value"]["value"]["nanosecond"],
            103_150_700
        );
        assert_eq!(
            output.structured_content["value"]["value"]["time_zone"],
            "Asia/Kolkata"
        );
    }

    #[tokio::test]
    async fn calculator_supports_human_friendly_dates_times_and_places() {
        let executor = executor().await;
        let arguments = |source| {
            json!({
                "source": source,
                "temporal_context": explicit_temporal_context("UTC", 0),
            })
        };

        let future = executor
            .execute(ToolName::CalculatorEvaluate, arguments("today + 50 days"))
            .await;
        assert!(!future.is_error);
        assert_eq!(future.structured_content["display"], "1970-02-20");
        assert_eq!(
            future.structured_content["place_alias_catalog_version"],
            PLACE_ALIAS_CATALOG_VERSION
        );

        let place_time = executor
            .execute(ToolName::CalculatorEvaluate, arguments("time in Kolkata"))
            .await;
        assert!(!place_time.is_error);
        assert_eq!(
            place_time.structured_content["value"]["value"]["time_zone"],
            "Asia/Kolkata"
        );

        let projected = executor
            .execute(
                ToolName::CalculatorEvaluate,
                arguments("2:30 pm HKT in Berlin"),
            )
            .await;
        assert!(!projected.is_error);
        assert_eq!(
            projected.structured_content["canonical"],
            "1970-01-01T06:30:00Z"
        );
        assert_eq!(
            projected.structured_content["display"],
            "01 Jan 1970, 7:30 AM (Europe/Berlin)"
        );
    }

    #[tokio::test]
    async fn rejects_invalid_or_incoherent_runtime_settings_and_context() {
        let executor = executor().await;
        for arguments in [
            json!({
                "source": "1",
                "settings": {"css": {"ppi": "0"}}
            }),
            json!({
                "source": "1",
                "settings": {"unknown": {}}
            }),
            json!({
                "source": "1",
                "settings": {"temporal": {"default_time_zone": "utc"}}
            }),
            json!({
                "source": "1",
                "settings": {"temporal": {"default_time_zone": "UTC"}},
                "temporal_context": explicit_temporal_context("Asia/Kolkata", 0)
            }),
            json!({
                "source": "1",
                "temporal_context": {
                    "now": {"unix_seconds": 0, "nanosecond": 0, "time_zone": "UTC"},
                    "default_time_zone": "UTC",
                    "tzdb_version": "not-the-bundled-version"
                }
            }),
        ] {
            let output = executor
                .execute(ToolName::CalculatorEvaluate, arguments)
                .await;
            assert!(output.is_error);
            assert_eq!(
                output.structured_content["error"]["code"],
                "invalid_arguments"
            );
        }
    }

    #[tokio::test]
    async fn notebook_evaluation_flows_settings_and_persists_effective_context() {
        let executor = executor().await;
        let session = executor.execute(ToolName::SessionOpen, json!({})).await;
        let session_id = session.structured_content["session"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let create = executor
            .execute(
                ToolName::NotebookCreate,
                json!({
                    "session_id": session_id,
                    "title": "settings flow",
                    "settings": {
                        "css": {"ppi": "192", "em_px": "16"},
                        "temporal": {"default_time_zone": "UTC"}
                    },
                    "cells": [
                        {"kind": "calculation", "source": "em = 20 px"},
                        {"kind": "calculation", "source": "1 em in px"}
                    ]
                }),
            )
            .await;
        assert!(!create.is_error);
        let notebook_id = create.structured_content["notebook"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(
            create.structured_content["notebook"]["document"]["settings"]["css"]["em_px"],
            "16"
        );

        let evaluation = executor
            .execute(
                ToolName::NotebookEvaluate,
                json!({
                    "session_id": session_id,
                    "notebook_id": notebook_id,
                    "temporal_context": explicit_temporal_context("UTC", 1_786_320_000)
                }),
            )
            .await;
        assert!(!evaluation.is_error);
        assert_eq!(
            evaluation.structured_content["evaluation"]["cells"][1]["display"],
            "20 px"
        );
        assert_eq!(
            evaluation.structured_content["evaluation"]["settings"]["css"]["em_px"],
            "20"
        );
        assert_eq!(
            evaluation.structured_content["evaluation"]["temporal_context"]["now"]["unix_seconds"],
            1_786_320_000_i64
        );
        assert_eq!(
            evaluation.structured_content["execution"]["result"]["settings"]["css"]["em_px"],
            "20"
        );
        assert_eq!(
            evaluation.structured_content["execution"]["result"]["temporal_context"]["now"]["unix_seconds"],
            1_786_320_000_i64
        );

        let notebook = executor
            .store()
            .get_notebook(notebook_id.parse().unwrap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(notebook.document.settings["css"]["em_px"], "16");
    }

    #[tokio::test]
    async fn notebook_replace_preserves_or_canonicalizes_settings() {
        let executor = executor().await;
        let session = executor.execute(ToolName::SessionOpen, json!({})).await;
        let session_id = session.structured_content["session"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let create = executor
            .execute(
                ToolName::NotebookCreate,
                json!({
                    "session_id": session_id,
                    "title": "settings replacement",
                    "settings": {"css": {"ppi": "192", "em_px": "18"}},
                    "cells": []
                }),
            )
            .await;
        let notebook_id = create.structured_content["notebook"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let revision = create.structured_content["notebook"]["revision"]
            .as_i64()
            .unwrap();

        let preserved = executor
            .execute(
                ToolName::NotebookReplace,
                json!({
                    "session_id": session_id,
                    "notebook_id": notebook_id,
                    "expected_revision": revision,
                    "cells": []
                }),
            )
            .await;
        assert!(!preserved.is_error);
        assert_eq!(
            preserved.structured_content["notebook"]["document"]["settings"]["css"]["ppi"],
            "192"
        );
        assert_eq!(
            preserved.structured_content["notebook"]["document"]["settings"]["css"]["em_px"],
            "18"
        );

        let replaced = executor
            .execute(
                ToolName::NotebookReplace,
                json!({
                    "session_id": session_id,
                    "notebook_id": notebook_id,
                    "expected_revision": revision + 1,
                    "settings": {"temporal": {"default_time_zone": "Asia/Kolkata"}},
                    "cells": []
                }),
            )
            .await;
        assert!(!replaced.is_error);
        assert_eq!(
            replaced.structured_content["notebook"]["document"]["settings"]["css"]["ppi"],
            "96"
        );
        assert_eq!(
            replaced.structured_content["notebook"]["document"]["settings"]["temporal"]["default_time_zone"],
            "Asia/Kolkata"
        );
    }

    #[tokio::test]
    async fn omitted_temporal_context_is_resolved_at_the_runtime_boundary() {
        let executor = executor().await;
        let output = executor
            .execute(
                ToolName::CalculatorEvaluate,
                json!({
                    "source": "1",
                    "settings": {"temporal": {"default_time_zone": "Asia/Kolkata"}}
                }),
            )
            .await;
        assert!(!output.is_error);
        let context = &output.structured_content["temporal_context"];
        assert_eq!(context["default_time_zone"], "Asia/Kolkata");
        assert_eq!(context["now"]["time_zone"], "Asia/Kolkata");
        assert!(context["now"]["unix_seconds"].is_i64());
    }

    #[tokio::test]
    async fn rejects_notebook_evaluation_for_an_unsupported_persisted_profile() {
        let executor = executor().await;
        let legacy_profile = "numi-core-v1".to_owned();
        let session = executor
            .store()
            .create_session(CreateSession {
                id: None,
                profile: legacy_profile.clone(),
                active_notebook_id: None,
            })
            .await
            .unwrap();
        let notebook = executor
            .store()
            .create_notebook(CreateNotebook {
                id: None,
                session_id: session.id,
                title: "Legacy".to_owned(),
                profile: legacy_profile,
                document: NotebookDocument::new(vec![NotebookCell::calculation("1 plus 2")]),
            })
            .await
            .unwrap();

        let resume = executor
            .execute(ToolName::SessionOpen, json!({"session_id": session.id}))
            .await;
        assert!(resume.is_error);
        assert_eq!(
            resume.structured_content["error"]["code"],
            "invalid_arguments"
        );

        let output = executor
            .execute(
                ToolName::NotebookEvaluate,
                json!({"session_id": session.id, "notebook_id": notebook.id}),
            )
            .await;

        assert!(output.is_error);
        assert_eq!(
            output.structured_content["error"]["code"],
            "invalid_arguments"
        );
        assert_eq!(
            output.structured_content["error"]["message"],
            format!("profile must be {PROFILE_ID}")
        );
        assert!(
            executor
                .store()
                .list_executions(notebook.id, None)
                .await
                .unwrap()
                .is_empty()
        );
    }

    fn explicit_temporal_context(time_zone: &str, unix_seconds: i64) -> JsonValue {
        json!({
            "now": {
                "unix_seconds": unix_seconds,
                "nanosecond": 0,
                "time_zone": time_zone,
            },
            "default_time_zone": time_zone,
            "tzdb_version": sumsay_core::bundled_tzdb_version(),
        })
    }
}
