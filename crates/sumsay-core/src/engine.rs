use std::collections::{BTreeMap, BTreeSet};

use num_bigint::BigInt;
use num_traits::ToPrimitive;

use serde::{Deserialize, Serialize};

use crate::{
    CalendarPeriod, DateTimeValue, DateValue, Decimal, DecimalMathError, Diagnostic,
    DiagnosticCode, DiagnosticSuggestion, Dimension, DurationValue, ENGINE_VERSION,
    EvaluationSettings, ExactMath, InputInterpretation, Integer, LogarithmicScale,
    LogarithmicUnitDisplay, NaturalLanguageTemplate, NumericDisplay, PLACE_ALIAS_CATALOG_VERSION,
    PROFILE_ID, Quantity, SemanticDimension, Span, TYPED_VALUE_VERSION, TemporalContext,
    TemporalError, Unit, UnitCatalog, Value,
    lexer::{
        LexedSource, MAX_SOURCE_BYTES, Operator, OperatorVocabularyRule, Token, TokenKind,
        lex_with_metadata,
    },
    natural_language::{
        NaturalLanguageConfidence, NaturalLanguageCorrection, NaturalLanguageRule, PreparedSource,
        SourceMapSegment, StatementInterpretation, prepare_source,
    },
    parser::{
        BinaryOperator, CivilDateLiteral, ClockTimeLiteral, Expr, ExprKind, Function, MathConstant,
        PercentMode, Program, Scale, TemporalKeyword, UnaryOperator, UnitExpr,
        function_reference_descriptors, parse,
    },
    place_aliases, resolve_place,
};

/// The fixed semantics selected for the first public calculator profile.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct EngineProfile {
    pub id: String,
    pub angle_mode: AngleMode,
}

impl Default for EngineProfile {
    fn default() -> Self {
        Self {
            id: PROFILE_ID.to_owned(),
            angle_mode: AngleMode::Radians,
        }
    }
}

/// Angle units are explicit configuration even though trigonometry is deferred.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AngleMode {
    Radians,
}

/// The typed aggregation operations a notebook layer can request without
/// duplicating decimal and dimensional arithmetic rules.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Aggregate {
    Sum,
    Average,
}

/// Immutable input supplied by the notebook/session layer.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct EvaluationContext {
    #[serde(default)]
    pub variables: BTreeMap<String, Value>,
    #[serde(default)]
    pub previous: Option<Value>,
    /// Explicit request/notebook-local profile settings. They are cloned into
    /// the evaluator and are never written back into this caller-owned value.
    #[serde(default)]
    pub settings: EvaluationSettings,
    /// A runtime-resolved clock and time-zone snapshot. CSS-only evaluation
    /// carries it through unchanged so later temporal functions use the exact
    /// same context without consulting a clock themselves.
    #[serde(default)]
    pub temporal_context: Option<TemporalContext>,
}

impl EvaluationContext {
    #[must_use]
    pub fn with_variable(mut self, name: impl Into<String>, value: Value) -> Self {
        self.variables.insert(name.into(), value);
        self
    }

    #[must_use]
    pub fn with_previous(mut self, value: Value) -> Self {
        self.previous = Some(value);
        self
    }

    #[must_use]
    pub fn with_settings(mut self, settings: EvaluationSettings) -> Self {
        self.settings = settings;
        self
    }

    #[must_use]
    pub fn with_temporal_context(mut self, temporal_context: TemporalContext) -> Self {
        self.temporal_context = Some(temporal_context);
        self
    }
}

/// A side-effect-free output. `bindings` are proposed changes for the caller
/// to persist only after it has accepted the evaluation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct EvaluationResult {
    /// Version of the canonical `Value` encoding carried by this result.
    #[serde(default = "legacy_typed_value_version")]
    pub typed_value_version: u32,
    pub value: Option<Value>,
    #[serde(default)]
    pub bindings: BTreeMap<String, Value>,
    #[serde(default)]
    pub diagnostics: Vec<Diagnostic>,
    /// The effective settings used for this evaluation. Successful local
    /// `ppi`/`em` setup assignments are reflected here; failed evaluations
    /// return the original caller settings so mutations remain atomic.
    #[serde(default)]
    pub settings: EvaluationSettings,
    #[serde(default)]
    pub temporal_context: Option<TemporalContext>,
    pub profile: EngineProfile,
    pub engine_version: String,
    pub catalog_version: String,
    /// Version of the offline place-name vocabulary used by concise temporal
    /// syntax. Historical results deserialize with an empty value because
    /// they predate this separately-versioned catalog.
    #[serde(default)]
    pub place_alias_catalog_version: String,
    /// A transparent natural-language question envelope, if one was
    /// recognized before the strict expression parser ran.
    #[serde(default)]
    pub input_interpretation: Option<InputInterpretation>,
    /// Per-statement interpretations for a multiline source program. The
    /// legacy singular field remains populated when exactly one statement was
    /// rewritten, so existing clients remain compatible.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_interpretations: Vec<StatementInterpretation>,
}

impl EvaluationResult {
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.diagnostics.is_empty() && self.value.is_some()
    }

    fn success(
        value: Value,
        bindings: BTreeMap<String, Value>,
        settings: EvaluationSettings,
        temporal_context: Option<TemporalContext>,
        input_interpretation: Option<InputInterpretation>,
        input_interpretations: Vec<StatementInterpretation>,
        engine: &Engine,
    ) -> Self {
        Self {
            typed_value_version: TYPED_VALUE_VERSION,
            value: Some(value),
            bindings,
            diagnostics: Vec::new(),
            settings,
            temporal_context,
            profile: engine.profile.clone(),
            engine_version: ENGINE_VERSION.to_owned(),
            catalog_version: engine.catalog.version().to_owned(),
            place_alias_catalog_version: PLACE_ALIAS_CATALOG_VERSION.to_owned(),
            input_interpretation,
            input_interpretations,
        }
    }

    fn failure(
        diagnostic: Diagnostic,
        settings: EvaluationSettings,
        temporal_context: Option<TemporalContext>,
        input_interpretation: Option<InputInterpretation>,
        input_interpretations: Vec<StatementInterpretation>,
        engine: &Engine,
    ) -> Self {
        Self {
            typed_value_version: TYPED_VALUE_VERSION,
            value: None,
            bindings: BTreeMap::new(),
            diagnostics: vec![diagnostic],
            settings,
            temporal_context,
            profile: engine.profile.clone(),
            engine_version: ENGINE_VERSION.to_owned(),
            catalog_version: engine.catalog.version().to_owned(),
            place_alias_catalog_version: PLACE_ALIAS_CATALOG_VERSION.to_owned(),
            input_interpretation,
            input_interpretations,
        }
    }
}

const fn legacy_typed_value_version() -> u32 {
    1
}

/// Pure, reusable deterministic evaluator. Construction allocates the static
/// unit catalog but performs no I/O and keeps no evaluation state.
#[derive(Clone, Debug)]
pub struct Engine {
    profile: EngineProfile,
    catalog: UnitCatalog,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    #[must_use]
    pub fn new() -> Self {
        Self::with_catalog(UnitCatalog::standard())
    }

    #[must_use]
    pub fn with_catalog(catalog: UnitCatalog) -> Self {
        Self {
            profile: EngineProfile::default(),
            catalog,
        }
    }

    #[must_use]
    pub fn profile(&self) -> &EngineProfile {
        &self.profile
    }

    #[must_use]
    pub fn catalog(&self) -> &UnitCatalog {
        &self.catalog
    }

    /// Add conservative, user-selectable recovery candidates to diagnostics
    /// that expose a clear local mistake. This runs before a prepared source
    /// maps its span back to the original request, so the source map itself
    /// remains the sole authority for public diagnostic locations.
    fn enrich_diagnostic(
        &self,
        diagnostic: Diagnostic,
        source: &str,
        variables: &BTreeMap<String, Value>,
        previous_available: bool,
    ) -> Diagnostic {
        if !diagnostic.suggestions.is_empty() {
            return diagnostic;
        }

        let suggestions = diagnostic_suggestions(
            &self.catalog,
            source,
            &diagnostic,
            variables,
            previous_available,
        );
        if suggestions.is_empty() {
            diagnostic
        } else {
            diagnostic.with_suggestions(suggestions)
        }
    }

    /// Parse and evaluate a SumSay source program.
    ///
    /// Complete, documented natural-language question envelopes are normalized
    /// into strict expressions before lexing. All other text stays strict and
    /// is rejected rather than being silently discarded.
    #[must_use]
    pub fn evaluate(&self, source: &str, context: &EvaluationContext) -> EvaluationResult {
        if source.len() > MAX_SOURCE_BYTES {
            return EvaluationResult::failure(
                Diagnostic::new(
                    DiagnosticCode::SourceTooLong,
                    "expressions are limited to 16 KiB",
                    Span::new(0, source.len()),
                ),
                context.settings.clone(),
                context.temporal_context.clone(),
                None,
                Vec::new(),
                self,
            );
        }
        let mut prepared = prepare_source(source);
        if let Some(diagnostic) = prepared.initial_diagnostic() {
            return EvaluationResult::failure(
                prepared.translate_diagnostic(self.enrich_diagnostic(
                    diagnostic,
                    prepared.source(),
                    &context.variables,
                    context.previous.is_some(),
                )),
                context.settings.clone(),
                context.temporal_context.clone(),
                prepared.interpretation(),
                prepared.interpretations().to_vec(),
                self,
            );
        }
        let lexed = match lex_with_metadata(prepared.source()) {
            Ok(lexed) => lexed,
            Err(diagnostic) => {
                return EvaluationResult::failure(
                    prepared.translate_diagnostic(self.enrich_diagnostic(
                        diagnostic,
                        prepared.source(),
                        &context.variables,
                        context.previous.is_some(),
                    )),
                    context.settings.clone(),
                    context.temporal_context.clone(),
                    prepared.interpretation(),
                    prepared.interpretations().to_vec(),
                    self,
                );
            }
        };
        let tokens = match normalize_operator_vocabulary(&mut prepared, lexed) {
            Ok(tokens) => tokens,
            Err(diagnostic) => {
                return EvaluationResult::failure(
                    prepared.translate_diagnostic(self.enrich_diagnostic(
                        diagnostic,
                        prepared.source(),
                        &context.variables,
                        context.previous.is_some(),
                    )),
                    context.settings.clone(),
                    context.temporal_context.clone(),
                    prepared.interpretation(),
                    prepared.interpretations().to_vec(),
                    self,
                );
            }
        };
        let interpretation = prepared.interpretation();
        let interpretations = prepared.interpretations().to_vec();
        let program = match parse(tokens, &self.catalog) {
            Ok(program) => program,
            Err(diagnostic) => {
                return EvaluationResult::failure(
                    prepared.translate_diagnostic(self.enrich_diagnostic(
                        diagnostic,
                        prepared.source(),
                        &context.variables,
                        context.previous.is_some(),
                    )),
                    context.settings.clone(),
                    context.temporal_context.clone(),
                    interpretation,
                    interpretations,
                    self,
                );
            }
        };
        let mut evaluator = Evaluator::new(self, context);
        match evaluator.evaluate_program(&program) {
            Ok((value, bindings)) => EvaluationResult::success(
                value,
                bindings,
                evaluator.settings.clone(),
                evaluator.temporal_context.clone(),
                interpretation,
                interpretations,
                self,
            ),
            Err(diagnostic) => EvaluationResult::failure(
                prepared.translate_diagnostic(self.enrich_diagnostic(
                    diagnostic,
                    prepared.source(),
                    &evaluator.variables,
                    evaluator.previous.is_some(),
                )),
                context.settings.clone(),
                context.temporal_context.clone(),
                interpretation,
                interpretations,
                self,
            ),
        }
    }

    /// Aggregate successful calculation values from one notebook block.
    /// Percentages and affine temperatures are intentionally rejected because
    /// neither has a single unambiguous additive notebook meaning.
    pub fn aggregate(&self, aggregate: Aggregate, values: &[Value]) -> Result<Value, Diagnostic> {
        let Some(first) = values.first().cloned() else {
            return Err(Diagnostic::new(
                DiagnosticCode::Arity,
                "an aggregate requires at least one value",
                Span::default(),
            ));
        };
        if matches!(first, Value::Percent { .. }) || first.is_affine_quantity() {
            return Err(Diagnostic::new(
                DiagnosticCode::InvalidOperation,
                "aggregates require non-affine numbers or compatible quantities",
                Span::default(),
            ));
        }
        let empty_context = EvaluationContext::default();
        let evaluator = Evaluator::new(self, &empty_context);
        let mut total = first;
        for value in &values[1..] {
            if matches!(value, Value::Percent { .. }) || value.is_affine_quantity() {
                return Err(Diagnostic::new(
                    DiagnosticCode::InvalidOperation,
                    "aggregates require non-affine numbers or compatible quantities",
                    Span::default(),
                ));
            }
            total = evaluator.add_or_sub(total, value.clone(), false, Span::default())?;
        }
        match aggregate {
            Aggregate::Sum => Ok(total),
            Aggregate::Average => {
                evaluator.divide(total, Value::number(values.len() as u64), Span::default())
            }
        }
    }
}

const MAX_DIAGNOSTIC_SUGGESTIONS: usize = 3;

/// A deliberately compact, calculator-facing set of spelling candidates.
/// Each suggestion is still checked against the active catalog, so custom
/// catalogs cannot receive a stale or invented unit recommendation. The
/// complete catalog stays intentionally private because generated prefixes
/// are not a useful diagnostic search surface.
const UNIT_SUGGESTION_CANDIDATES: &[&str] = &[
    "m",
    "metre",
    "meter",
    "km",
    "kilometre",
    "kilometer",
    "cm",
    "centimetre",
    "centimeter",
    "mm",
    "millimetre",
    "millimeter",
    "µm",
    "um",
    "micrometre",
    "micrometer",
    "nm",
    "nanometre",
    "nanometer",
    "pm",
    "picometre",
    "picometer",
    "s",
    "second",
    "minute",
    "hour",
    "day",
    "L",
    "litre",
    "liter",
    "mL",
    "millilitre",
    "milliliter",
    "g",
    "gram",
    "kg",
    "kilogram",
    "mg",
    "milligram",
    "A",
    "ampere",
    "K",
    "kelvin",
    "mol",
    "cd",
    "N",
    "newton",
    "Pa",
    "pascal",
    "J",
    "joule",
    "W",
    "watt",
    "Hz",
    "hertz",
    "C",
    "coulomb",
    "V",
    "volt",
    "Ω",
    "ohm",
    "F",
    "farad",
    "°C",
    "°F",
    "degC",
    "degF",
    "rad",
    "deg",
    "degree",
    "ha",
    "hectare",
    "oz",
    "ounce",
    "lb",
    "pound",
    "ft",
    "mile",
    "mi",
    "gal",
    "psi",
    "atm",
    "Wh",
    "kWh",
    "byte",
    "B",
    "bit",
    "b",
    "KB",
    "MB",
    "GB",
    "KiB",
    "MiB",
    "dB",
    "bel",
    "Np",
];

fn diagnostic_suggestions(
    catalog: &UnitCatalog,
    source: &str,
    diagnostic: &Diagnostic,
    variables: &BTreeMap<String, Value>,
    previous_available: bool,
) -> Vec<DiagnosticSuggestion> {
    let suggestions = match diagnostic.code {
        DiagnosticCode::UnknownUnit => unit_suggestions(catalog, source, diagnostic.span),
        DiagnosticCode::UnknownIdentifier => {
            if let Some((name, span)) = call_name_at(source, diagnostic.span) {
                function_suggestions(source, name, span)
            } else {
                variable_suggestions(source, diagnostic.span, variables, previous_available)
            }
        }
        DiagnosticCode::UnknownTimeZone | DiagnosticCode::AmbiguousTimeZone => {
            place_suggestions(source, diagnostic.span)
        }
        DiagnosticCode::AmbiguousUnit => temperature_suggestions(source),
        DiagnosticCode::UnexpectedToken
        | DiagnosticCode::ExpectedExpression
        | DiagnosticCode::ExpectedClosingParenthesis => {
            let mut suggestions = likely_unit_suggestions(catalog, source, diagnostic.span);
            suggestions.extend(function_suggestions_at_diagnostic(source, diagnostic.span));
            suggestions.extend(structural_syntax_suggestions(
                catalog,
                source,
                diagnostic.code,
            ));
            suggestions
        }
        _ => Vec::new(),
    };
    bounded_diagnostic_suggestions(suggestions)
}

fn bounded_diagnostic_suggestions(
    suggestions: impl IntoIterator<Item = DiagnosticSuggestion>,
) -> Vec<DiagnosticSuggestion> {
    let mut seen = BTreeSet::new();
    suggestions
        .into_iter()
        .filter(|suggestion| seen.insert(suggestion.canonical_source.clone()))
        .take(MAX_DIAGNOSTIC_SUGGESTIONS)
        .collect()
}

fn unit_suggestions(catalog: &UnitCatalog, source: &str, span: Span) -> Vec<DiagnosticSuggestion> {
    let Some(spelling) = source_fragment(source, span) else {
        return Vec::new();
    };
    unit_suggestions_for_spelling(catalog, source, spelling, span)
}

/// Some malformed quantity syntax is reported as an unexpected token before
/// the parser knows that the identifier was intended as a unit. Recognize
/// only the two unambiguous unit positions: directly after a numeric/grouped
/// value or immediately after a conversion connector.
fn likely_unit_suggestions(
    catalog: &UnitCatalog,
    source: &str,
    span: Span,
) -> Vec<DiagnosticSuggestion> {
    let Some(spelling) = source_fragment(source, span) else {
        return Vec::new();
    };
    if !is_ascii_identifier(spelling) || !is_likely_unit_position(source, span) {
        return Vec::new();
    }
    unit_suggestions_for_spelling(catalog, source, spelling, span)
}

fn unit_suggestions_for_spelling(
    catalog: &UnitCatalog,
    source: &str,
    spelling: &str,
    span: Span,
) -> Vec<DiagnosticSuggestion> {
    nearest_candidates(
        spelling,
        UNIT_SUGGESTION_CANDIDATES
            .iter()
            .copied()
            .filter(|candidate| catalog.can_resolve_atom(candidate)),
    )
    .into_iter()
    .filter_map(|candidate| {
        replace_source_span(source, span, candidate).map(|canonical_source| {
            DiagnosticSuggestion::new(
                canonical_source,
                format!("`{candidate}` is a known unit spelling"),
            )
        })
    })
    .collect()
}

fn variable_suggestions(
    source: &str,
    span: Span,
    variables: &BTreeMap<String, Value>,
    previous_available: bool,
) -> Vec<DiagnosticSuggestion> {
    let Some(name) = source_fragment(source, span) else {
        return Vec::new();
    };
    if matches!(name, "prev" | "ans" | "_") {
        return Vec::new();
    }

    let mut candidates = variables.keys().cloned().collect::<Vec<_>>();
    candidates.extend(["pi".to_owned(), "e".to_owned()]);
    if previous_available {
        candidates.extend(["prev".to_owned(), "ans".to_owned(), "_".to_owned()]);
    }

    nearest_candidates(name, candidates.iter().map(String::as_str))
        .into_iter()
        .filter_map(|candidate| {
            replace_source_span(source, span, candidate).map(|canonical_source| {
                let reason = if variables.contains_key(candidate) {
                    format!("`{candidate}` is a request-local binding")
                } else if matches!(candidate, "prev" | "ans" | "_") {
                    "a previous successful result is available".to_owned()
                } else {
                    format!("`{candidate}` is a built-in constant")
                };
                DiagnosticSuggestion::new(canonical_source, reason)
            })
        })
        .collect()
}

fn function_suggestions_at_diagnostic(source: &str, span: Span) -> Vec<DiagnosticSuggestion> {
    call_name_at(source, span).map_or_else(Vec::new, |(name, name_span)| {
        function_suggestions(source, name, name_span)
    })
}

fn function_suggestions(source: &str, name: &str, span: Span) -> Vec<DiagnosticSuggestion> {
    nearest_candidates(
        name,
        function_reference_descriptors()
            .iter()
            .map(|descriptor| descriptor.name),
    )
    .into_iter()
    .filter_map(|candidate| {
        replace_source_span(source, span, candidate).map(|canonical_source| {
            DiagnosticSuggestion::new(
                canonical_source,
                format!("`{candidate}` is a supported function"),
            )
        })
    })
    .collect()
}

fn place_suggestions(source: &str, span: Span) -> Vec<DiagnosticSuggestion> {
    let Some(place) = source_fragment(source, span) else {
        return Vec::new();
    };

    let candidates = match resolve_place(place) {
        Err(TemporalError::AmbiguousTimeZone { candidates, .. }) => candidates,
        _ => nearest_candidates(
            place,
            place_aliases()
                .iter()
                .flat_map(|alias| [alias.name(), alias.canonical_time_zone()].into_iter()),
        )
        .into_iter()
        .map(str::to_owned)
        .collect(),
    };

    candidates
        .into_iter()
        .take(MAX_DIAGNOSTIC_SUGGESTIONS)
        .filter_map(|candidate| {
            replace_source_span(source, span, &candidate).map(|canonical_source| {
                DiagnosticSuggestion::new(
                    canonical_source,
                    format!("use the exact place or IANA zone `{candidate}`"),
                )
            })
        })
        .collect()
}

fn temperature_suggestions(source: &str) -> Vec<DiagnosticSuggestion> {
    let temperature_source = replace_temperature_shorthand(source);
    (temperature_source != source)
        .then(|| {
            DiagnosticSuggestion::new(
                temperature_source,
                "use `°C` and `°F` to make temperature intent explicit",
            )
        })
        .into_iter()
        .collect()
}

fn structural_syntax_suggestions(
    catalog: &UnitCatalog,
    source: &str,
    code: DiagnosticCode,
) -> Vec<DiagnosticSuggestion> {
    let mut suggestions = Vec::new();
    if let Some((multiplication, hexadecimal)) = zero_x_suggestions(source) {
        push_parseable_suggestion(
            &mut suggestions,
            catalog,
            multiplication,
            "use `*` for multiplication",
        );
        push_parseable_suggestion(
            &mut suggestions,
            catalog,
            hexadecimal,
            "remove the gap to write a hexadecimal literal",
        );
    }

    if let Some(corrected) = unmatched_final_closing_parenthesis(source) {
        push_parseable_suggestion(
            &mut suggestions,
            catalog,
            corrected,
            "remove the unmatched final `)`",
        );
    } else if matches!(code, DiagnosticCode::ExpectedClosingParenthesis)
        && unmatched_opening_parenthesis_count(source) > 0
    {
        let mut corrected = source.trim_end().to_owned();
        corrected.push(')');
        push_parseable_suggestion(
            &mut suggestions,
            catalog,
            corrected,
            "add the missing closing `)`",
        );
    }
    suggestions
}

fn push_parseable_suggestion(
    suggestions: &mut Vec<DiagnosticSuggestion>,
    catalog: &UnitCatalog,
    canonical_source: String,
    reason: &str,
) {
    if parseable_suggestion(catalog, &canonical_source) {
        suggestions.push(DiagnosticSuggestion::new(canonical_source, reason));
    }
}

fn parseable_suggestion(catalog: &UnitCatalog, source: &str) -> bool {
    lex_with_metadata(source)
        .map(|lexed| parse(lexed.tokens, catalog).is_ok())
        .unwrap_or(false)
}

fn zero_x_suggestions(source: &str) -> Option<(String, String)> {
    let trimmed = source.trim();
    let parts = trimmed.split_ascii_whitespace().collect::<Vec<_>>();
    if parts.len() != 3
        || parts[0] != "0"
        || !parts[1].eq_ignore_ascii_case("x")
        || parts[2].is_empty()
        || !parts[2].bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    Some((format!("0 * {}", parts[2]), format!("0x{}", parts[2])))
}

fn unmatched_final_closing_parenthesis(source: &str) -> Option<String> {
    let trimmed_end = source.trim_end();
    if !trimmed_end.ends_with(')') || parenthesis_balance(trimmed_end) >= 0 {
        return None;
    }
    Some(trimmed_end[..trimmed_end.len() - 1].trim_end().to_owned())
}

fn unmatched_opening_parenthesis_count(source: &str) -> usize {
    usize::try_from(parenthesis_balance(source).max(0)).unwrap_or(0)
}

/// This deliberately lightweight scan is only used after the parser has
/// already reported a parenthesis error. Strings and quoted text are skipped
/// so an ordinary `)` in a temporal string argument never produces a repair.
fn parenthesis_balance(source: &str) -> i32 {
    let mut balance = 0_i32;
    let mut escaped = false;
    let mut in_string = false;
    for character in source.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
            }
            continue;
        }
        match character {
            '"' => in_string = true,
            '(' => balance += 1,
            ')' => balance -= 1,
            _ => {}
        }
    }
    balance
}

fn replace_temperature_shorthand(source: &str) -> String {
    let mut rewritten = String::with_capacity(source.len());
    let mut cursor = 0;
    while cursor < source.len() {
        let rest = &source[cursor..];
        let Some(character) = rest.chars().next() else {
            break;
        };
        let character_len = character.len_utf8();
        if matches!(character, 'C' | 'F')
            && identifier_boundaries(source, cursor, cursor + character_len)
        {
            rewritten.push('°');
            rewritten.push(character);
        } else {
            rewritten.push(character);
        }
        cursor += character_len;
    }
    rewritten
}

fn identifier_boundaries(source: &str, start: usize, end: usize) -> bool {
    let before = source[..start].chars().next_back();
    let after = source[end..].chars().next();
    !before.is_some_and(is_identifier_character) && !after.is_some_and(is_identifier_character)
}

fn is_identifier_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

fn call_name_at(source: &str, diagnostic_span: Span) -> Option<(&str, Span)> {
    let fragment = source_fragment(source, diagnostic_span)?;
    if is_ascii_identifier(fragment) && source[diagnostic_span.end..].trim_start().starts_with('(')
    {
        return Some((fragment, diagnostic_span));
    }

    let opening = source_fragment(source, diagnostic_span)?;
    if opening != "(" {
        return None;
    }
    let bytes = source.as_bytes();
    let mut end = diagnostic_span.start;
    while end > 0 && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && is_ascii_identifier_byte(bytes[start - 1]) {
        start -= 1;
    }
    if start < end {
        source
            .get(start..end)
            .map(|name| (name, Span::new(start, end)))
    } else {
        None
    }
}

fn is_likely_unit_position(source: &str, span: Span) -> bool {
    let prefix = source.get(..span.start).unwrap_or_default().trim_end();
    if prefix
        .chars()
        .next_back()
        .is_some_and(|character| character.is_ascii_digit() || character == ')')
    {
        return true;
    }
    let previous_word = prefix
        .rsplit(|character: char| character.is_whitespace())
        .next()
        .unwrap_or_default();
    matches!(
        previous_word.to_ascii_lowercase().as_str(),
        "in" | "to" | "as" | "into"
    )
}

fn source_fragment(source: &str, span: Span) -> Option<&str> {
    if span.start > span.end
        || span.end > source.len()
        || !source.is_char_boundary(span.start)
        || !source.is_char_boundary(span.end)
    {
        return None;
    }
    source.get(span.start..span.end)
}

fn replace_source_span(source: &str, span: Span, replacement: &str) -> Option<String> {
    let _ = source_fragment(source, span)?;
    Some(format!(
        "{}{}{}",
        &source[..span.start],
        replacement,
        &source[span.end..]
    ))
}

fn is_ascii_identifier(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(is_ascii_identifier_byte)
}

const fn is_ascii_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn nearest_candidates<'a>(
    input: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Vec<&'a str> {
    let maximum_distance = suggestion_distance_limit(input);
    let mut ranked = candidates
        .into_iter()
        .filter_map(|candidate| {
            bounded_damerau_levenshtein(input, candidate, maximum_distance)
                .map(|distance| (distance, candidate))
        })
        .collect::<Vec<_>>();
    ranked.sort_by(|(left_distance, left), (right_distance, right)| {
        left_distance
            .cmp(right_distance)
            .then_with(|| left.to_ascii_lowercase().cmp(&right.to_ascii_lowercase()))
            .then_with(|| left.cmp(right))
    });
    ranked.into_iter().map(|(_, candidate)| candidate).collect()
}

fn suggestion_distance_limit(input: &str) -> usize {
    match input.chars().count() {
        0..=2 => 0,
        3..=4 => 1,
        5..=7 => 2,
        _ => 3,
    }
}

/// Optimal-string-alignment Damerau-Levenshtein distance. It is bounded to
/// small static vocabularies and only drives suggestions, never evaluation.
fn bounded_damerau_levenshtein(left: &str, right: &str, limit: usize) -> Option<usize> {
    let left = left.to_ascii_lowercase().chars().collect::<Vec<_>>();
    let right = right.to_ascii_lowercase().chars().collect::<Vec<_>>();
    if left.len().abs_diff(right.len()) > limit {
        return None;
    }

    let mut before_previous = vec![0_usize; right.len() + 1];
    let mut previous = (0..=right.len()).collect::<Vec<_>>();
    for (left_index, left_character) in left.iter().enumerate() {
        let mut current = vec![left_index + 1; right.len() + 1];
        for (right_index, right_character) in right.iter().enumerate() {
            let substitution =
                previous[right_index] + usize::from(left_character != right_character);
            let insertion = current[right_index] + 1;
            let deletion = previous[right_index + 1] + 1;
            let mut cost = substitution.min(insertion).min(deletion);
            if left_index > 0
                && right_index > 0
                && left_character == &right[right_index - 1]
                && left[left_index - 1] == *right_character
            {
                cost = cost.min(before_previous[right_index - 1] + 1);
            }
            current[right_index + 1] = cost;
        }
        before_previous = previous;
        previous = current;
    }
    (previous[right.len()] <= limit).then_some(previous[right.len()])
}

/// Record contextual English operator vocabulary in the canonical source
/// reported to callers. The parser receives the lowered lexer tokens directly:
/// re-lexing `squared` as `^ 2` would change unary and chained postfix binding
/// semantics, while the original token stream retains the intended grammar and
/// its exact prepared-source spans.
fn normalize_operator_vocabulary(
    prepared: &mut PreparedSource,
    lexed: LexedSource,
) -> Result<Vec<Token>, Diagnostic> {
    if lexed.rules.is_empty() {
        return Ok(lexed.tokens);
    }

    let is_multiline_program = prepared.is_multiline_program();
    if is_multiline_program {
        let interpretations = operator_statement_interpretations(prepared)?;
        prepared.add_statement_interpretations(interpretations);
    }
    let statement_interpretations = prepared.interpretations().to_vec();
    // Capture correction spans before replacing English words with strict
    // punctuation. `PreparedSource` composes the current map back to the
    // original request, including a surrounding natural-language question.
    let corrections = lexed
        .corrections
        .iter()
        .map(|correction| NaturalLanguageCorrection {
            original: correction.original.clone(),
            replacement: correction.replacement.clone(),
            span: prepared.translate_source_span(correction.span),
        })
        .collect::<Vec<_>>();
    let correction_confidence = operator_correction_confidence(&lexed);
    let (normalized_source, _) = canonicalize_operator_vocabulary(prepared.source(), &lexed.tokens);
    prepared.add_rules(
        lexed
            .rules
            .iter()
            .copied()
            .map(natural_language_rule_for_operator),
    );
    if !is_multiline_program {
        prepared.set_interpretation_normalized_source(normalized_source);
    }
    if !is_multiline_program {
        prepared.add_corrections(corrections.clone(), correction_confidence);
    }
    if is_multiline_program {
        for statement in statement_interpretations {
            let local = lex_with_metadata(&statement.interpretation.normalized_source)?;
            if local.rules.is_empty() {
                continue;
            }
            let (normalized, _) = canonicalize_operator_vocabulary(
                &statement.interpretation.normalized_source,
                &local.tokens,
            );
            let local_correction_confidence = operator_correction_confidence(&local);
            prepared.update_statement_interpretation(
                statement.statement_index,
                normalized,
                local
                    .rules
                    .into_iter()
                    .map(natural_language_rule_for_operator),
                corrections
                    .iter()
                    .filter(|correction| spans_overlap(correction.span, statement.original_span))
                    .cloned(),
                local_correction_confidence,
            );
        }
    }
    Ok(lexed.tokens)
}

fn operator_correction_confidence(lexed: &LexedSource) -> NaturalLanguageConfidence {
    if lexed.corrections.is_empty() {
        return NaturalLanguageConfidence::Exact;
    }
    let total_edits = lexed
        .corrections
        .iter()
        .map(|correction| correction.edits)
        .sum::<usize>();
    if total_edits > 1 || lexed.corrections.len() > 1 {
        NaturalLanguageConfidence::BestEffort
    } else {
        NaturalLanguageConfidence::High
    }
}

/// Produce statement-local metadata for a strict multiline program whose
/// only natural-language feature is contextual operator vocabulary. The
/// source is still rewritten in one pass below, but each interpretation stays
/// attached to the statement that actually used an English operator.
fn operator_statement_interpretations(
    prepared: &PreparedSource,
) -> Result<Vec<StatementInterpretation>, Diagnostic> {
    let source = prepared.source();
    let mut interpretations = Vec::new();
    for (statement_index, span) in prepared.statement_spans() {
        let local_source = &source[span.start..span.end];
        let local = lex_with_metadata(local_source)?;
        if local.rules.is_empty() {
            continue;
        }
        interpretations.push(StatementInterpretation {
            statement_index,
            original_span: prepared.translate_source_span(span),
            interpretation: InputInterpretation {
                template: NaturalLanguageTemplate::OperatorVocabulary,
                // Keep the local pre-rewrite source until the engine has
                // translated its correction spans. The refresh below then
                // replaces this with the canonical operator spelling.
                normalized_source: local_source.to_owned(),
                // The engine refreshes the local rules and corrections after
                // it has composed global source spans through the rewrite.
                rules: Vec::new(),
                confidence: NaturalLanguageConfidence::Exact,
                corrections: Vec::new(),
                ignored_preamble: None,
                ignored_suffix: None,
                ignored_fragments: Vec::new(),
            },
        });
    }
    Ok(interpretations)
}

fn spans_overlap(left: Span, right: Span) -> bool {
    left.start < right.end && right.start < left.end
}

/// Build strict source for an operator-vocabulary expression while retaining a
/// complete source-map segment for every copied or replaced token. The lexer
/// has already guaranteed that word operators occupy one combined token span.
fn canonicalize_operator_vocabulary(
    source: &str,
    tokens: &[Token],
) -> (String, Vec<SourceMapSegment>) {
    let mut normalized = String::with_capacity(source.len());
    let mut segments = Vec::with_capacity(tokens.len().saturating_mul(2));
    let mut input_cursor = 0;

    for token in tokens {
        if matches!(token.kind, TokenKind::End) {
            break;
        }

        push_source_segment(
            source,
            &mut normalized,
            &mut segments,
            Span::new(input_cursor, token.span.start),
            None,
        );

        let original = &source[token.span.start..token.span.end];
        push_source_segment(
            source,
            &mut normalized,
            &mut segments,
            token.span,
            canonical_operator_spelling(&token.kind, original),
        );
        input_cursor = token.span.end;
    }

    push_source_segment(
        source,
        &mut normalized,
        &mut segments,
        Span::new(input_cursor, source.len()),
        None,
    );
    (normalized, segments)
}

fn push_source_segment(
    source: &str,
    normalized: &mut String,
    segments: &mut Vec<SourceMapSegment>,
    input: Span,
    replacement: Option<&str>,
) {
    if input.start == input.end {
        return;
    }
    let output_start = normalized.len();
    normalized.push_str(replacement.unwrap_or(&source[input.start..input.end]));
    segments.push(SourceMapSegment::new(
        Span::new(output_start, normalized.len()),
        input,
    ));
}

/// A word-originated operator token is rendered in a compact, documented
/// SumSay spelling. Native symbols remain untouched even when another phrase
/// elsewhere in the same source triggered vocabulary normalization.
fn canonical_operator_spelling(kind: &TokenKind, original: &str) -> Option<&'static str> {
    if !original.chars().any(char::is_alphabetic) {
        return None;
    }
    match kind {
        TokenKind::Operator(Operator::Add) => Some("+"),
        TokenKind::Operator(Operator::Sub) => Some("-"),
        TokenKind::Operator(Operator::Mul) => Some("*"),
        TokenKind::Operator(Operator::Div) => Some("/"),
        TokenKind::Operator(Operator::Pow) => Some("^"),
        // `mod` and `xor` are existing strict SumSay spellings; there is no
        // unambiguous single-character representation for either operation.
        TokenKind::Operator(Operator::Mod) => Some("mod"),
        TokenKind::Operator(Operator::ShiftLeft) => Some("<<"),
        TokenKind::Operator(Operator::ShiftRight) => Some(">>"),
        TokenKind::Operator(Operator::BitAnd) => Some("&"),
        TokenKind::Operator(Operator::BitXor) => Some("xor"),
        TokenKind::Operator(Operator::BitOr) => Some("|"),
        TokenKind::Percent => Some("%"),
        TokenKind::PostfixPower(2) => Some("^ 2"),
        TokenKind::PostfixPower(3) => Some("^ 3"),
        _ => None,
    }
}

fn natural_language_rule_for_operator(rule: OperatorVocabularyRule) -> NaturalLanguageRule {
    match rule {
        OperatorVocabularyRule::Plus => NaturalLanguageRule::Plus,
        OperatorVocabularyRule::With => NaturalLanguageRule::With,
        OperatorVocabularyRule::And => NaturalLanguageRule::And,
        OperatorVocabularyRule::Minus => NaturalLanguageRule::Minus,
        OperatorVocabularyRule::Subtract => NaturalLanguageRule::Subtract,
        OperatorVocabularyRule::Without => NaturalLanguageRule::Without,
        OperatorVocabularyRule::Times => NaturalLanguageRule::MultiplicationTimes,
        OperatorVocabularyRule::Mul => NaturalLanguageRule::MultiplicationMul,
        OperatorVocabularyRule::Multiply => NaturalLanguageRule::MultiplicationMultiply,
        OperatorVocabularyRule::MultiplyBy => NaturalLanguageRule::MultiplicationMultiplyBy,
        OperatorVocabularyRule::MultipliedBy => NaturalLanguageRule::MultiplicationMultipliedBy,
        OperatorVocabularyRule::Divide => NaturalLanguageRule::DivisionDivide,
        OperatorVocabularyRule::DivideBy => NaturalLanguageRule::DivisionDivideBy,
        OperatorVocabularyRule::DividedBy => NaturalLanguageRule::DivisionDividedBy,
        OperatorVocabularyRule::Over => NaturalLanguageRule::DivisionOver,
        OperatorVocabularyRule::Per => NaturalLanguageRule::DivisionPer,
        OperatorVocabularyRule::Mod => NaturalLanguageRule::RemainderMod,
        OperatorVocabularyRule::Modulo => NaturalLanguageRule::RemainderModulo,
        OperatorVocabularyRule::RaisedTo => NaturalLanguageRule::PowerRaisedTo,
        OperatorVocabularyRule::ToThePowerOf => NaturalLanguageRule::PowerToThePowerOf,
        OperatorVocabularyRule::Xor => NaturalLanguageRule::Xor,
        OperatorVocabularyRule::BitwiseAnd => NaturalLanguageRule::BitwiseAnd,
        OperatorVocabularyRule::BitwiseOr => NaturalLanguageRule::BitwiseOr,
        OperatorVocabularyRule::BitwiseXor => NaturalLanguageRule::BitwiseXor,
        OperatorVocabularyRule::ShiftLeftBy => NaturalLanguageRule::ShiftLeftBy,
        OperatorVocabularyRule::ShiftRightBy => NaturalLanguageRule::ShiftRightBy,
        OperatorVocabularyRule::PercentWord => NaturalLanguageRule::PercentWord,
        OperatorVocabularyRule::PercentageWord => NaturalLanguageRule::PercentageWord,
        OperatorVocabularyRule::Squared => NaturalLanguageRule::PowerSquared,
        OperatorVocabularyRule::Cubed => NaturalLanguageRule::PowerCubed,
    }
}

/// One normalized, flat collection accepted by the calculator statistics
/// functions. All numeric entries are represented in canonical base amounts
/// before the decimal helpers run, which makes unit compatibility explicit
/// and lets the helpers use one deterministic sort order.
#[derive(Clone, Debug)]
struct StatisticsSeries {
    values: Vec<Decimal>,
    kind: StatisticsSeriesKind,
    all_integers: bool,
    /// Exact values survive for ordering/equality-oriented operations. The
    /// Decimal vector still drives mean, variance, and interpolation, whose
    /// public contract is Decimal128-style rounding.
    exact_integers: Option<Vec<BigInt>>,
}

#[derive(Clone, Debug)]
enum StatisticsSeriesKind {
    Numbers,
    Quantity {
        dimension: Dimension,
        semantic_dimension: SemanticDimension,
        display_unit: Option<Unit>,
    },
}

impl StatisticsSeries {
    fn value_from_amount(&self, amount: Decimal) -> Value {
        match &self.kind {
            StatisticsSeriesKind::Numbers if self.all_integers => {
                Integer::from_decimal_exact(&amount)
                    .map(Value::integer)
                    .unwrap_or_else(|| Value::number(amount))
            }
            StatisticsSeriesKind::Numbers => Value::number(amount),
            StatisticsSeriesKind::Quantity {
                dimension,
                semantic_dimension,
                display_unit,
            } => {
                let mut quantity = Quantity::base_with_semantic(
                    amount,
                    dimension.clone(),
                    semantic_dimension.clone(),
                );
                quantity.display_unit = display_unit.clone();
                Value::Quantity { quantity }
            }
        }
    }

    fn variance_value(&self, amount: Decimal) -> Option<Value> {
        match &self.kind {
            StatisticsSeriesKind::Numbers => Some(self.value_from_amount(amount)),
            StatisticsSeriesKind::Quantity {
                dimension,
                semantic_dimension,
                ..
            } => Some(Value::Quantity {
                quantity: Quantity::base_with_semantic(
                    amount,
                    dimension.powi(2)?,
                    semantic_dimension.powi(2)?,
                ),
            }),
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum CollectionStatistic {
    Count,
    Sum,
    Mean,
    Median,
    Mode,
    Variance { sample: bool },
    StdDev { sample: bool },
}

struct Evaluator<'a> {
    engine: &'a Engine,
    /// A request-local variable environment. It begins as a clone of the
    /// caller-provided context and is never written back to it.
    variables: BTreeMap<String, Value>,
    /// The previous successful statement in this source program, or the
    /// caller-provided previous result before the first statement.
    previous: Option<Value>,
    /// A mutable evaluator-local settings snapshot. Source assignments may
    /// update CSS inputs, but the caller context remains immutable.
    settings: EvaluationSettings,
    /// Immutable resolved temporal context carried through this CSS increment.
    temporal_context: Option<TemporalContext>,
}

impl<'a> Evaluator<'a> {
    fn new(engine: &'a Engine, context: &EvaluationContext) -> Self {
        Self {
            engine,
            variables: context.variables.clone(),
            previous: context.previous.clone(),
            settings: context.settings.clone(),
            temporal_context: context.temporal_context.clone(),
        }
    }

    fn evaluate_program(
        &mut self,
        program: &Program,
    ) -> Result<(Value, BTreeMap<String, Value>), Diagnostic> {
        let mut bindings = BTreeMap::new();
        let mut final_value = None;

        for statement in &program.statements {
            let value = self.evaluate_expression(&statement.expression)?;
            if matches!(value, Value::Text { .. }) {
                return Err(self.error(
                    DiagnosticCode::InvalidOperation,
                    "string literals are only valid as temporal function arguments",
                    statement.expression.span,
                ));
            }
            if let Some((name, label_span)) = &statement.label {
                self.apply_local_css_setting(name, &value, *label_span)?;
                self.variables.insert(name.clone(), value.clone());
                bindings.insert(name.clone(), value.clone());
            }
            self.previous = Some(value.clone());
            final_value = Some(value);
        }

        final_value.map(|value| (value, bindings)).ok_or_else(|| {
            self.error(
                DiagnosticCode::ExpectedExpression,
                "expected an expression",
                Span::default(),
            )
        })
    }

    /// Interpret the two documented source-local CSS setup assignments while
    /// retaining ordinary binding semantics. The evaluated value is still
    /// available through `ppi`/`em` as a normal request-local variable; only
    /// the private evaluator settings snapshot receives the additional unit
    /// configuration effect.
    fn apply_local_css_setting(
        &mut self,
        name: &str,
        value: &Value,
        span: Span,
    ) -> Result<(), Diagnostic> {
        match name {
            "ppi" => {
                let ppi = self.require_number(
                    value.clone(),
                    span,
                    "a positive dimensionless pixels-per-inch value",
                )?;
                if ppi.is_zero() || ppi.is_negative() {
                    return Err(self.error(
                        DiagnosticCode::InvalidOperation,
                        "ppi must be a positive dimensionless value",
                        span,
                    ));
                }
                self.settings.css.ppi = ppi;
            }
            "em" => {
                let Value::Quantity { quantity } = value else {
                    return Err(self.error(
                        DiagnosticCode::InvalidOperation,
                        "em must be assigned a positive length expressed in px",
                        span,
                    ));
                };
                let pixel = self.resolve_css_pixel(span)?;
                if quantity.display_unit.as_ref().map(Unit::id) != Some("px")
                    || quantity.dimension != *pixel.dimension()
                    || quantity.semantic_dimension != *pixel.semantic_dimension()
                {
                    return Err(self.error(
                        DiagnosticCode::InvalidOperation,
                        "em must be assigned a positive length expressed in px",
                        span,
                    ));
                }
                let em_px = quantity
                    .amount
                    .div(pixel.factor())
                    .expect("a CSS pixel factor is always nonzero");
                if em_px.is_zero() || em_px.is_negative() {
                    return Err(self.error(
                        DiagnosticCode::InvalidOperation,
                        "em must be assigned a positive length expressed in px",
                        span,
                    ));
                }
                self.settings.css.em_px = em_px;
            }
            _ => {}
        }
        Ok(())
    }

    fn evaluate_expression(&mut self, expression: &Expr) -> Result<Value, Diagnostic> {
        match &expression.kind {
            ExprKind::Number(value) => Ok(Value::number(value.clone())),
            ExprKind::Integer(value) => Ok(Value::integer(value.clone())),
            ExprKind::Text(value) => Ok(Value::text(value.clone())),
            ExprKind::List(expressions) => expressions
                .iter()
                .map(|element| self.evaluate_expression(element))
                .collect::<Result<Vec<_>, _>>()
                .map(|values| Value::List { values }),
            ExprKind::Constant(constant) => self.evaluate_constant(*constant, expression.span),
            ExprKind::Variable(name) => self.resolve_variable(name, expression.span),
            ExprKind::Temporal {
                keyword,
                binding_name,
                place,
            } => self.evaluate_temporal_keyword(
                *keyword,
                binding_name,
                place.as_ref().map(|(place, span)| (place.as_str(), *span)),
                expression.span,
            ),
            ExprKind::TimeZone {
                value,
                place,
                place_span,
            } => {
                let value = self.evaluate_expression(value)?;
                self.project_value_to_place(value, place, *place_span)
            }
            ExprKind::TemporalLiteral {
                date,
                time,
                source_place,
            } => self.evaluate_temporal_literal(
                *date,
                *time,
                source_place
                    .as_ref()
                    .map(|(place, span)| (place.as_str(), *span)),
                expression.span,
            ),
            ExprKind::Group(expression) => self.evaluate_expression(expression),
            ExprKind::Unary { operator, operand } => {
                let value = self.evaluate_expression(operand)?;
                self.unary(*operator, value, expression.span)
            }
            ExprKind::Percent(value) => {
                let value = self.evaluate_expression(value)?;
                let scalar = self.require_number(value, expression.span, "a percentage")?;
                Ok(Value::percent(scalar))
            }
            ExprKind::Unit { value, unit } => {
                let value = self.evaluate_expression(value)?;
                let (scalar, exact_math) = self.require_number_with_exact_math(
                    value,
                    expression.span,
                    "a unit magnitude",
                )?;
                let unit = self.resolve_unit_expression(unit)?;
                Ok(self.value_from_unit(scalar, exact_math, unit))
            }
            ExprKind::Convert { value, unit } => {
                self.evaluate_conversion(value, unit, expression.span)
            }
            ExprKind::Format { value, display } => {
                let value = self.evaluate_expression(value)?;
                self.format_value(value, *display, expression.span)
            }
            ExprKind::Scale { value, scale } => {
                let value = self.evaluate_expression(value)?;
                self.apply_named_scale(value, *scale, expression.span)
            }
            ExprKind::PercentRelation { mode, value, base } => {
                let value = self.evaluate_expression(value)?;
                let base = self.evaluate_expression(base)?;
                self.percent_relation(*mode, value, base, expression.span)
            }
            ExprKind::PercentSolve {
                mode,
                percent,
                result,
            } => {
                let percent = self.evaluate_expression(percent)?;
                let result = self.evaluate_expression(result)?;
                self.percent_solve(*mode, percent, result, expression.span)
            }
            ExprKind::Binary {
                operator,
                left,
                right,
            } if matches!(*operator, BinaryOperator::Add | BinaryOperator::Sub) => self
                .evaluate_add_or_sub_expression(
                    left,
                    right,
                    matches!(*operator, BinaryOperator::Sub),
                    expression.span,
                ),
            ExprKind::Binary {
                operator,
                left,
                right,
            } => {
                let left = self.evaluate_expression(left)?;
                let right = self.evaluate_expression(right)?;
                self.binary(*operator, left, right, expression.span)
            }
            ExprKind::Call {
                function,
                arguments,
            } => {
                let values = arguments
                    .iter()
                    .map(|argument| self.evaluate_expression(argument))
                    .collect::<Result<Vec<_>, _>>()?;
                self.call(*function, values, expression.span)
            }
        }
    }

    fn evaluate_constant(&self, constant: MathConstant, span: Span) -> Result<Value, Diagnostic> {
        match constant {
            MathConstant::Pi => Decimal::pi()
                .map(|value| {
                    Value::number_with_exact_math(
                        value,
                        ExactMath::pi_multiple(1, 1).expect("one pi is representable"),
                    )
                })
                .map_err(|error| self.math_error(error, span)),
            MathConstant::EulerE => Decimal::e()
                .map(|value| Value::number_with_exact_math(value, ExactMath::EulerE))
                .map_err(|error| self.math_error(error, span)),
        }
    }

    fn evaluate_conversion(
        &mut self,
        source: &Expr,
        target: &UnitExpr,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let target_units = self.resolve_unit_expression_candidates(target)?;

        if let Some((magnitude, source_unit)) = direct_unit_expression(source) {
            let magnitude = self.evaluate_expression(magnitude)?;
            let (magnitude, exact_math) =
                self.require_number_with_exact_math(magnitude, span, "a unit magnitude")?;
            let source_units = self.resolve_unit_expression_candidates(source_unit)?;
            return self.convert_unit_candidates(
                magnitude,
                exact_math,
                source_units,
                target_units,
                span,
            );
        }

        let value = self.evaluate_expression(source)?;
        self.convert_value_candidates(value, target_units, span)
    }

    fn evaluate_add_or_sub_expression(
        &mut self,
        left_expression: &Expr,
        right_expression: &Expr,
        subtract: bool,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let left = self.evaluate_expression(left_expression)?;
        if matches!(&left, Value::Date { .. } | Value::DateTime { .. })
            && let Some(period) = self.calendar_period_from_expression(right_expression)
        {
            return self.temporal_add_calendar_period(left, period?, subtract, span);
        }
        let right = self.evaluate_expression(right_expression)?;
        let original = self.add_or_sub(left.clone(), right.clone(), subtract, span);
        if original.is_ok() {
            return original;
        }

        if is_temperature_quantity(&left)
            && let Some(right) = self.contextual_temperature_value(right_expression)
        {
            return self.add_or_sub(left, right?, subtract, span);
        }
        if is_temperature_quantity(&right)
            && let Some(left) = self.contextual_temperature_value(left_expression)
        {
            return self.add_or_sub(left?, right, subtract, span);
        }
        original
    }

    /// Detect a calendar-relative right operand before it is collapsed into a
    /// fixed-second quantity. This preserves the useful distinction between
    /// `now + 1 day` (same local wall-clock time tomorrow) and `now + 24
    /// hours` (exactly 86,400 elapsed seconds).
    fn calendar_period_from_expression(
        &mut self,
        expression: &Expr,
    ) -> Option<Result<CalendarPeriod, Diagnostic>> {
        let (magnitude, unit_expression) = direct_unit_expression(expression)?;
        let spelling = standalone_unit_atom(unit_expression)?;
        let calendar_unit = calendar_period_unit(spelling)?;
        Some((|| {
            let magnitude = self.evaluate_expression(magnitude)?;
            let count = self.require_exact_integer(
                magnitude,
                expression.span,
                "calendar arithmetic requires an exact whole unit count",
            )?;
            let count = count.as_bigint().to_i32().ok_or_else(|| {
                self.error(
                    DiagnosticCode::InvalidOperation,
                    "calendar unit count must fit in a signed 32-bit integer",
                    expression.span,
                )
            })?;
            Ok(match calendar_unit {
                CalendarUnit::Day => CalendarPeriod::days(count),
                CalendarUnit::Week => CalendarPeriod::weeks(count),
                CalendarUnit::Month => CalendarPeriod::months(count),
                CalendarUnit::Year => CalendarPeriod::years(count),
            })
        })())
    }

    fn temporal_add_calendar_period(
        &self,
        left: Value,
        period: CalendarPeriod,
        subtract: bool,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        match left {
            Value::Date { value } => {
                let value = if subtract {
                    value.checked_sub_calendar_period(period)
                } else {
                    value.checked_add_calendar_period(period)
                }
                .map_err(|error| self.temporal_error(error, span))?;
                Ok(Value::date(value))
            }
            Value::DateTime { value } => {
                let value = if subtract {
                    value.checked_sub_calendar_period(period)
                } else {
                    value.checked_add_calendar_period(period)
                }
                .map_err(|error| self.temporal_error(error, span))?;
                Ok(Value::datetime(value))
            }
            value => Err(self.error(
                DiagnosticCode::InvalidOperation,
                format!(
                    "calendar arithmetic requires a date/time, not {}",
                    kind_name(&value)
                ),
                span,
            )),
        }
    }

    fn contextual_temperature_value(
        &mut self,
        expression: &Expr,
    ) -> Option<Result<Value, Diagnostic>> {
        let (magnitude, unit_expression) = direct_unit_expression(expression)?;
        let unit = self.contextual_temperature_unit(unit_expression)?;
        Some((|| {
            let magnitude = self.evaluate_expression(magnitude)?;
            let (magnitude, exact_math) = self.require_number_with_exact_math(
                magnitude,
                expression.span,
                "a unit magnitude",
            )?;
            Ok(self.value_from_unit(magnitude, exact_math, unit))
        })())
    }

    fn convert_unit_candidates(
        &self,
        magnitude: Decimal,
        exact_math: ExactMath,
        sources: Vec<Unit>,
        targets: Vec<Unit>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let mut matches = Vec::new();
        let mut best_score = None;
        let mut first_failure = None;

        for (source_rank, source) in sources.into_iter().enumerate() {
            let value = self.value_from_unit(magnitude.clone(), exact_math, source);
            for (target_rank, target) in targets.iter().cloned().enumerate() {
                match self.convert_value_to_unit(value.clone(), target, span) {
                    Ok(converted) => {
                        let score = source_rank + target_rank;
                        match best_score {
                            Some(current) if score > current => {}
                            Some(current) if score == current => matches.push(converted),
                            _ => {
                                best_score = Some(score);
                                matches.clear();
                                matches.push(converted);
                            }
                        }
                    }
                    Err(error) if first_failure.is_none() => first_failure = Some(error),
                    Err(_) => {}
                }
            }
        }

        match matches.len() {
            0 => Err(first_failure.unwrap_or_else(|| {
                self.error(
                    DiagnosticCode::DimensionMismatch,
                    "cannot convert values with different dimensions or unit kinds",
                    span,
                )
            })),
            1 => Ok(matches.remove(0)),
            _ => Err(self.error(
                DiagnosticCode::AmbiguousUnit,
                "unit shorthand is ambiguous; use an explicit unit symbol such as °C or °F",
                span,
            )),
        }
    }

    fn convert_value_candidates(
        &self,
        value: Value,
        targets: Vec<Unit>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let mut matches = Vec::new();
        let mut first_failure = None;

        for (rank, target) in targets.into_iter().enumerate() {
            match self.convert_value_to_unit(value.clone(), target, span) {
                Ok(converted) => {
                    if rank == 0 {
                        return Ok(converted);
                    }
                    matches.push(converted);
                }
                Err(error) if first_failure.is_none() => first_failure = Some(error),
                Err(_) => {}
            }
        }

        match matches.len() {
            0 => Err(first_failure.unwrap_or_else(|| {
                self.error(
                    DiagnosticCode::DimensionMismatch,
                    "cannot convert values with different dimensions or unit kinds",
                    span,
                )
            })),
            1 => Ok(matches.remove(0)),
            _ => Err(self.error(
                DiagnosticCode::AmbiguousUnit,
                "unit shorthand is ambiguous; use an explicit unit symbol such as °C or °F",
                span,
            )),
        }
    }

    fn convert_value_to_unit(
        &self,
        value: Value,
        unit: Unit,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        match value {
            Value::Quantity { quantity } => {
                if let Some(quantity) = self.exact_angle_conversion(&quantity, &unit) {
                    return Ok(Value::Quantity { quantity });
                }
                quantity
                    .convert_to(unit)
                    .map(|quantity| Value::Quantity { quantity })
                    .ok_or_else(|| {
                        self.error(
                            DiagnosticCode::DimensionMismatch,
                            "cannot convert values with different dimensions or unit kinds",
                            span,
                        )
                    })
            }
            Value::LogRatio {
                value,
                scale,
                log_unit,
                ..
            } => {
                let Some(target_scale) = unit.logarithmic_scale() else {
                    return Err(self.error(
                        DiagnosticCode::InvalidOperation,
                        "logarithmic values can only convert to logarithmic ratio units",
                        span,
                    ));
                };
                let target_log_unit = LogarithmicUnitDisplay::from_unit(&unit)
                    .expect("resolved logarithmic unit has a display descriptor");
                self.convert_log_ratio(value, scale, log_unit, target_scale, target_log_unit, span)
            }
            _ => Err(self.error(
                DiagnosticCode::InvalidOperation,
                "only quantities and logarithmic values can be converted",
                span,
            )),
        }
    }

    fn value_from_unit(&self, value: Decimal, exact_math: ExactMath, unit: Unit) -> Value {
        if let Some(scale) = unit.logarithmic_scale() {
            let log_unit = LogarithmicUnitDisplay::from_unit(&unit)
                .expect("resolved logarithmic unit has a display descriptor");
            Value::LogRatio {
                value,
                scale,
                log_unit,
                numeric_display: NumericDisplay::Decimal,
            }
        } else {
            Value::Quantity {
                quantity: Quantity::from_unit(value.clone(), unit.clone())
                    .with_exact_math(self.unit_exact_math(&value, exact_math, &unit)),
            }
        }
    }

    /// Retain the exact identity of radian quantities and derive it for the
    /// exact SI definitions of degrees, arcminutes, and arcseconds. The
    /// rounded Decimal amount remains the public value; this descriptor only
    /// lets trig recognize cardinal angles without comparing rounded π text.
    fn unit_exact_math(&self, value: &Decimal, source: ExactMath, unit: &Unit) -> ExactMath {
        if unit.id() == "rad" {
            return source;
        }
        if !source.is_none() {
            return ExactMath::None;
        }
        let Some((numerator, denominator)) = decimal_i64_ratio(value) else {
            return ExactMath::None;
        };
        match unit.id() {
            "°" => denominator
                .checked_mul(180)
                .and_then(|denominator| ExactMath::pi_multiple(numerator, denominator))
                .unwrap_or(ExactMath::None),
            "′" => denominator
                .checked_mul(10_800)
                .and_then(|denominator| ExactMath::pi_multiple(numerator, denominator))
                .unwrap_or(ExactMath::None),
            "″" => denominator
                .checked_mul(648_000)
                .and_then(|denominator| ExactMath::pi_multiple(numerator, denominator))
                .unwrap_or(ExactMath::None),
            _ => ExactMath::None,
        }
    }

    fn exact_angle_conversion(&self, quantity: &Quantity, target: &Unit) -> Option<Quantity> {
        if quantity.dimension != Dimension::dimensionless()
            || quantity.semantic_dimension != SemanticDimension::plane_angle()
        {
            return None;
        }
        let (numerator, denominator) = quantity.exact_math.as_pi_multiple()?;
        let display_value = match target.id() {
            "°" => Decimal::from(numerator)
                .mul(&Decimal::from(180_i64))
                .div(&Decimal::from(denominator))?,
            "′" => Decimal::from(numerator)
                .mul(&Decimal::from(10_800_i64))
                .div(&Decimal::from(denominator))?,
            "″" => Decimal::from(numerator)
                .mul(&Decimal::from(648_000_i64))
                .div(&Decimal::from(denominator))?,
            "rad" => Decimal::pi()
                .ok()?
                .mul(&Decimal::from(numerator))
                .div(&Decimal::from(denominator))?,
            _ => return None,
        };
        Some(
            Quantity::from_unit(display_value, target.clone()).with_exact_math(quantity.exact_math),
        )
    }

    fn resolve_variable(&self, name: &str, span: Span) -> Result<Value, Diagnostic> {
        if matches!(name, "prev" | "ans" | "_") {
            return self.previous.clone().ok_or_else(|| {
                self.error(
                    DiagnosticCode::UnknownIdentifier,
                    "there is no previous successful result",
                    span,
                )
            });
        }
        self.variables.get(name).cloned().ok_or_else(|| {
            self.error(
                DiagnosticCode::UnknownIdentifier,
                format!("unknown variable `{name}`"),
                span,
            )
        })
    }

    fn resolve_unit_expression(&self, expression: &UnitExpr) -> Result<Unit, Diagnostic> {
        match expression {
            UnitExpr::Atom { spelling, span } => self.resolve_unit_atom(spelling, *span),
            UnitExpr::Product { left, right, span } => {
                let left = self.resolve_unit_expression(left)?;
                let right = self.resolve_unit_expression(right)?;
                left.multiply(&right).ok_or_else(|| {
                    self.error(
                        DiagnosticCode::InvalidOperation,
                        "affine and logarithmic units cannot form compound units",
                        *span,
                    )
                })
            }
            UnitExpr::Quotient { left, right, span } => {
                let left = self.resolve_unit_expression(left)?;
                let right = self.resolve_unit_expression(right)?;
                left.divide(&right).ok_or_else(|| {
                    self.error(
                        DiagnosticCode::InvalidOperation,
                        "affine and logarithmic units cannot form compound units",
                        *span,
                    )
                })
            }
            UnitExpr::Power {
                base,
                exponent,
                span,
            } => self
                .resolve_unit_expression(base)?
                .powi(*exponent)
                .ok_or_else(|| {
                    self.error(
                        DiagnosticCode::InvalidExponent,
                        "unit exponents must keep dimensions within the supported range",
                        *span,
                    )
                }),
            UnitExpr::Group { expression, .. } => self.resolve_unit_expression(expression),
        }
    }

    /// Resolve static catalog atoms plus the two request-local CSS units.
    /// `px` and `em` are intentionally absent from the immutable catalog: a
    /// caller's settings define their factors, so they must never leak across
    /// evaluations or into a global unit cache.
    fn resolve_unit_atom(&self, spelling: &str, span: Span) -> Result<Unit, Diagnostic> {
        match spelling {
            "px" => self.resolve_css_pixel(span),
            "em" => self.resolve_css_em(span),
            _ => self.engine.catalog.resolve_owned(spelling).ok_or_else(|| {
                self.error(
                    DiagnosticCode::UnknownUnit,
                    format!("unknown unit `{spelling}`"),
                    span,
                )
            }),
        }
    }

    fn resolve_css_pixel(&self, span: Span) -> Result<Unit, Diagnostic> {
        Unit::css_pixel(&self.settings.css.ppi).ok_or_else(|| {
            self.error(
                DiagnosticCode::InvalidOperation,
                "CSS ppi must be a positive dimensionless value",
                span,
            )
        })
    }

    fn resolve_css_em(&self, span: Span) -> Result<Unit, Diagnostic> {
        Unit::css_em(&self.settings.css.ppi, &self.settings.css.em_px).ok_or_else(|| {
            self.error(
                DiagnosticCode::InvalidOperation,
                "CSS ppi and em_px must be positive dimensionless values",
                span,
            )
        })
    }

    fn resolve_unit_expression_candidates(
        &self,
        expression: &UnitExpr,
    ) -> Result<Vec<Unit>, Diagnostic> {
        let exact = self.resolve_unit_expression(expression)?;
        let mut candidates = vec![exact];
        if let Some(temperature) = self.contextual_temperature_unit(expression)
            && candidates.first() != Some(&temperature)
        {
            candidates.push(temperature);
        }
        if let Some(fluid_ounce) = self.contextual_fluid_ounce_unit(expression)
            && candidates.first() != Some(&fluid_ounce)
        {
            candidates.push(fluid_ounce);
        }
        Ok(candidates)
    }

    fn contextual_temperature_unit(&self, expression: &UnitExpr) -> Option<Unit> {
        let spelling = standalone_unit_atom(expression)?;
        let temperature_symbol = match spelling {
            "C" => "°C",
            "F" => "°F",
            _ => return None,
        };
        self.engine.catalog.resolve_owned(temperature_symbol)
    }

    /// In ordinary calculations unqualified ounce spellings remain the
    /// existing avoirdupois mass unit. Conversion syntax is allowed to
    /// consider the documented US fluid-ounce candidate as well, so the
    /// opposing unit's dimension can select `1 ounce to mL` without inventing
    /// a density-based mass/volume conversion. `convert_unit_candidates`
    /// retains the rank-zero mass interpretation when both sides are
    /// otherwise unconstrained.
    fn contextual_fluid_ounce_unit(&self, expression: &UnitExpr) -> Option<Unit> {
        let spelling = standalone_unit_atom(expression)?;
        if !matches!(
            spelling.to_ascii_lowercase().as_str(),
            "oz" | "ounce" | "ounces"
        ) {
            return None;
        }
        self.engine.catalog.resolve_owned("fl oz")
    }

    fn convert_log_ratio(
        &self,
        value: Decimal,
        source: LogarithmicScale,
        source_unit: LogarithmicUnitDisplay,
        target: LogarithmicScale,
        target_unit: LogarithmicUnitDisplay,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if source == LogarithmicScale::Neper || target == LogarithmicScale::Neper {
            if source != target {
                return Err(self.error(
                    DiagnosticCode::InvalidOperation,
                    "Np and bel/dB require explicit amplitude or power ratio functions",
                    span,
                ));
            }
            let converted = value
                .mul(&source_unit.multiple)
                .div(&target_unit.multiple)
                .expect("logarithmic unit multiples are static and nonzero");
            return Ok(Value::LogRatio {
                value: converted,
                scale: target,
                log_unit: target_unit,
                numeric_display: NumericDisplay::Decimal,
            });
        }
        if !(source.is_power_level() && target.is_power_level()) {
            return Err(self.error(
                DiagnosticCode::InvalidOperation,
                "Np and bel/dB require explicit amplitude or power ratio functions",
                span,
            ));
        }
        let source_scale_multiple = log_scale_to_bels(source);
        let target_scale_multiple = log_scale_to_bels(target);
        let bels = value.mul(&source_unit.multiple).mul(&source_scale_multiple);
        let converted = bels
            .div(&target_scale_multiple.mul(&target_unit.multiple))
            .expect("logarithmic unit multiples are static and nonzero");
        Ok(Value::LogRatio {
            value: converted,
            scale: target,
            log_unit: target_unit,
            numeric_display: NumericDisplay::Decimal,
        })
    }

    fn unary(
        &self,
        operator: UnaryOperator,
        value: Value,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        match operator {
            UnaryOperator::Plus => match value {
                Value::Text { .. }
                | Value::Date { .. }
                | Value::DateTime { .. }
                | Value::List { .. } => Err(self.error(
                    DiagnosticCode::InvalidOperation,
                    "unary plus requires a numeric or duration value",
                    span,
                )),
                value => Ok(value),
            },
            UnaryOperator::Minus => match value {
                Value::Number {
                    value,
                    exact_math,
                    numeric_display,
                } => Ok(Value::Number {
                    value: value.neg(),
                    exact_math: scale_exact_pi(exact_math, -1, 1),
                    numeric_display,
                }),
                Value::Integer {
                    value,
                    numeric_display,
                } => Ok(Value::integer(Integer::new(-value.into_bigint()))
                    .with_numeric_display(numeric_display)),
                Value::Percent {
                    value,
                    numeric_display,
                } => Ok(Value::percent(value.neg()).with_numeric_display(numeric_display)),
                Value::Quantity { quantity } if !quantity.has_affine_display_unit() => {
                    Ok(Value::Quantity {
                        quantity: Quantity {
                            amount: quantity.amount.neg(),
                            exact_math: scale_exact_pi(quantity.exact_math, -1, 1),
                            ..quantity
                        },
                    })
                }
                Value::Quantity { .. } => Err(self.affine_error(span)),
                Value::LogRatio {
                    value,
                    scale,
                    log_unit,
                    numeric_display,
                } => Ok(Value::LogRatio {
                    value: value.neg(),
                    scale,
                    log_unit,
                    numeric_display,
                }),
                Value::Duration { value } => value
                    .checked_negated()
                    .map(Value::duration)
                    .map_err(|error| self.temporal_error(error, span)),
                Value::Text { .. }
                | Value::Date { .. }
                | Value::DateTime { .. }
                | Value::List { .. } => Err(self.error(
                    DiagnosticCode::InvalidOperation,
                    "unary minus requires a numeric or duration value",
                    span,
                )),
            },
        }
    }

    fn binary(
        &self,
        operator: BinaryOperator,
        left: Value,
        right: Value,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        match operator {
            BinaryOperator::Add => self.add_or_sub(left, right, false, span),
            BinaryOperator::Sub => self.add_or_sub(left, right, true, span),
            BinaryOperator::Mul => self.multiply(left, right, span),
            BinaryOperator::Div => self.divide(left, right, span),
            BinaryOperator::Pow => self.power(left, right, span),
            BinaryOperator::Mod => self.modulo(left, right, span),
            BinaryOperator::PercentOf => self.percent_of(left, right, span),
            BinaryOperator::PercentOn => self.percent_on_off(left, right, false, span),
            BinaryOperator::PercentOff => self.percent_on_off(left, right, true, span),
            BinaryOperator::ShiftLeft => self.shift(left, right, true, span),
            BinaryOperator::ShiftRight => self.shift(left, right, false, span),
            BinaryOperator::BitAnd => self.bitwise(left, right, BitwiseOperator::And, span),
            BinaryOperator::BitXor => self.bitwise(left, right, BitwiseOperator::Xor, span),
            BinaryOperator::BitOr => self.bitwise(left, right, BitwiseOperator::Or, span),
        }
    }

    fn add_or_sub(
        &self,
        left: Value,
        right: Value,
        subtract: bool,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if is_temporal_value(&left) || is_temporal_value(&right) {
            return self.temporal_add_or_sub(left, right, subtract, span);
        }
        match (left, right) {
            (Value::Percent { value: left, .. }, Value::Percent { value: right, .. }) => {
                Ok(Value::percent(if subtract {
                    left.sub(&right)
                } else {
                    left.add(&right)
                }))
            }
            (left, Value::Percent { value: percent, .. }) => {
                self.apply_relative_percent(left, percent, subtract, span)
            }
            (Value::Integer { value: left, .. }, Value::Integer { value: right, .. }) => {
                let left = left.into_bigint();
                let right = right.into_bigint();
                Ok(Value::integer(if subtract {
                    left - right
                } else {
                    left + right
                }))
            }
            (
                Value::Number {
                    value: left,
                    exact_math: left_exact_math,
                    ..
                },
                Value::Number {
                    value: right,
                    exact_math: right_exact_math,
                    ..
                },
            ) => Ok(Value::number_with_exact_math(
                if subtract {
                    left.sub(&right)
                } else {
                    left.add(&right)
                },
                add_exact_pi(left_exact_math, right_exact_math, subtract),
            )),
            (Value::Integer { value: left, .. }, Value::Number { value: right, .. }) => {
                let left = left.to_decimal();
                Ok(Value::number(if subtract {
                    left.sub(&right)
                } else {
                    left.add(&right)
                }))
            }
            (Value::Number { value: left, .. }, Value::Integer { value: right, .. }) => {
                let right = right.to_decimal();
                Ok(Value::number(if subtract {
                    left.sub(&right)
                } else {
                    left.add(&right)
                }))
            }
            (Value::Quantity { quantity: left }, Value::Quantity { quantity: right }) => {
                if left.dimension != right.dimension
                    || left.semantic_dimension != right.semantic_dimension
                {
                    return Err(self.error(
                        DiagnosticCode::DimensionMismatch,
                        "cannot add or subtract quantities with different dimensions or unit kinds",
                        span,
                    ));
                }
                if is_temperature_dimensions(&left.dimension, &left.semantic_dimension) {
                    let right_interval = temperature_interval_amount(&right);
                    let amount = if subtract {
                        left.amount.sub(&right_interval)
                    } else {
                        left.amount.add(&right_interval)
                    };
                    let exact_math = add_exact_pi(left.exact_math, right.exact_math, subtract);
                    return Ok(Value::Quantity {
                        quantity: Quantity {
                            amount,
                            exact_math,
                            ..left
                        },
                    });
                }
                if left.has_affine_display_unit() || right.has_affine_display_unit() {
                    return Err(self.affine_error(span));
                }
                let amount = if subtract {
                    left.amount.sub(&right.amount)
                } else {
                    left.amount.add(&right.amount)
                };
                let exact_math = add_exact_pi(left.exact_math, right.exact_math, subtract);
                Ok(Value::Quantity {
                    quantity: Quantity {
                        amount,
                        exact_math,
                        ..left
                    },
                })
            }
            (
                Value::LogRatio {
                    value: left,
                    scale: left_scale,
                    log_unit: left_log_unit,
                    numeric_display,
                },
                Value::LogRatio {
                    value: right,
                    scale: right_scale,
                    log_unit: right_log_unit,
                    ..
                },
            ) => {
                let right = self
                    .convert_log_ratio(
                        right,
                        right_scale,
                        right_log_unit,
                        left_scale,
                        left_log_unit.clone(),
                        span,
                    )
                    .map(|value| match value {
                        Value::LogRatio { value, .. } => value,
                        _ => unreachable!("log conversion always returns a log value"),
                    })?;
                Ok(Value::LogRatio {
                    value: if subtract {
                        left.sub(&right)
                    } else {
                        left.add(&right)
                    },
                    scale: left_scale,
                    log_unit: left_log_unit,
                    numeric_display,
                })
            }
            (left, right) => Err(self.error(
                DiagnosticCode::InvalidOperation,
                format!("cannot add {} and {}", kind_name(&left), kind_name(&right)),
                span,
            )),
        }
    }

    fn temporal_add_or_sub(
        &self,
        left: Value,
        right: Value,
        subtract: bool,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        match (left, right) {
            (Value::Date { value: left }, Value::Duration { value: right }) => {
                self.date_with_duration(left, right, subtract, span)
            }
            (Value::Date { value: left }, Value::Quantity { quantity: right }) => self
                .date_with_duration(
                    left,
                    self.duration_from_quantity(&right, span)?,
                    subtract,
                    span,
                ),
            (Value::Duration { value: left }, Value::Date { value: right }) if !subtract => {
                self.date_with_duration(right, left, false, span)
            }
            (Value::Quantity { quantity: left }, Value::Date { value: right }) if !subtract => self
                .date_with_duration(
                    right,
                    self.duration_from_quantity(&left, span)?,
                    false,
                    span,
                ),
            (Value::DateTime { value: left }, Value::Duration { value: right }) => {
                self.datetime_with_duration(left, right, subtract, span)
            }
            (Value::DateTime { value: left }, Value::Quantity { quantity: right }) => self
                .datetime_with_duration(
                    left,
                    self.duration_from_quantity(&right, span)?,
                    subtract,
                    span,
                ),
            (Value::Duration { value: left }, Value::DateTime { value: right }) if !subtract => {
                self.datetime_with_duration(right, left, false, span)
            }
            (Value::Quantity { quantity: left }, Value::DateTime { value: right }) if !subtract => {
                self.datetime_with_duration(
                    right,
                    self.duration_from_quantity(&left, span)?,
                    false,
                    span,
                )
            }
            (Value::Duration { value: left }, Value::Duration { value: right }) => {
                let seconds = if subtract {
                    left.seconds.checked_sub(right.seconds)
                } else {
                    left.seconds.checked_add(right.seconds)
                }
                .ok_or_else(|| self.temporal_error(TemporalError::ArithmeticOverflow, span))?;
                Ok(Value::duration(DurationValue::from_seconds(seconds)))
            }
            (Value::Duration { value: left }, Value::Quantity { quantity: right }) => self
                .duration_with_duration(
                    left,
                    self.duration_from_quantity(&right, span)?,
                    subtract,
                    span,
                ),
            (Value::Quantity { quantity: left }, Value::Duration { value: right }) => self
                .duration_with_duration(
                    self.duration_from_quantity(&left, span)?,
                    right,
                    subtract,
                    span,
                ),
            (Value::Date { value: left }, Value::Date { value: right }) if subtract => left
                .duration_since(&right)
                .map(Value::duration)
                .map_err(|error| self.temporal_error(error, span)),
            (Value::DateTime { value: left }, Value::DateTime { value: right }) if subtract => left
                .duration_since(&right)
                .map(Value::duration)
                .map_err(|error| self.temporal_error(error, span)),
            (left, right) => Err(self.error(
                DiagnosticCode::InvalidOperation,
                format!(
                    "temporal arithmetic does not support {} and {}",
                    kind_name(&left),
                    kind_name(&right)
                ),
                span,
            )),
        }
    }

    fn date_with_duration(
        &self,
        date: DateValue,
        duration: DurationValue,
        subtract: bool,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let date = if subtract {
            date.checked_sub(duration)
        } else {
            date.checked_add(duration)
        }
        .map_err(|error| self.temporal_error(error, span))?;
        Ok(Value::date(date))
    }

    fn datetime_with_duration(
        &self,
        datetime: DateTimeValue,
        duration: DurationValue,
        subtract: bool,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let datetime = if subtract {
            datetime.checked_sub(duration)
        } else {
            datetime.checked_add(duration)
        }
        .map_err(|error| self.temporal_error(error, span))?;
        Ok(Value::datetime(datetime))
    }

    fn duration_with_duration(
        &self,
        left: DurationValue,
        right: DurationValue,
        subtract: bool,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let seconds = if subtract {
            left.seconds.checked_sub(right.seconds)
        } else {
            left.seconds.checked_add(right.seconds)
        }
        .ok_or_else(|| self.temporal_error(TemporalError::ArithmeticOverflow, span))?;
        Ok(Value::duration(DurationValue::from_seconds(seconds)))
    }

    fn duration_from_quantity(
        &self,
        quantity: &Quantity,
        span: Span,
    ) -> Result<DurationValue, Diagnostic> {
        if quantity.has_affine_display_unit() {
            return Err(self.affine_error(span));
        }
        let second = self
            .engine
            .catalog
            .resolve_owned("s")
            .expect("standard second unit");
        if quantity.dimension != *second.dimension()
            || quantity.semantic_dimension != *second.semantic_dimension()
        {
            return Err(self.error(
                DiagnosticCode::InvalidOperation,
                "temporal arithmetic requires an exact whole-second time quantity",
                span,
            ));
        }
        let seconds = Integer::from_decimal_exact(&quantity.amount)
            .and_then(|value| value.as_bigint().to_i64())
            .ok_or_else(|| {
                self.error(
                    DiagnosticCode::InvalidOperation,
                    "temporal arithmetic requires an exact whole-second time quantity",
                    span,
                )
            })?;
        Ok(DurationValue::from_seconds(seconds))
    }

    fn apply_relative_percent(
        &self,
        left: Value,
        percent: Decimal,
        subtract: bool,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let fraction = percent
            .div(&Decimal::from(100_i64))
            .expect("nonzero constant");
        let multiplier = if subtract {
            Decimal::one().sub(&fraction)
        } else {
            Decimal::one().add(&fraction)
        };
        self.scale(left, &multiplier, span)
    }

    fn multiply(&self, left: Value, right: Value, span: Span) -> Result<Value, Diagnostic> {
        if left.is_affine_quantity() || right.is_affine_quantity() {
            return Err(self.affine_error(span));
        }
        match (left, right) {
            (Value::Integer { value: left, .. }, Value::Integer { value: right, .. }) => {
                Ok(Value::integer(left.into_bigint() * right.into_bigint()))
            }
            (
                Value::Number {
                    value: left,
                    exact_math: left_exact_math,
                    ..
                },
                Value::Number {
                    value: right,
                    exact_math: right_exact_math,
                    ..
                },
            ) => Ok(Value::number_with_exact_math(
                left.mul(&right),
                scale_exact_by_number(left_exact_math, &right)
                    .or_else(|| scale_exact_by_number(right_exact_math, &left))
                    .unwrap_or(ExactMath::None),
            )),
            (
                Value::Integer { value: left, .. },
                Value::Number {
                    value: right,
                    exact_math,
                    ..
                },
            )
            | (
                Value::Number {
                    value: right,
                    exact_math,
                    ..
                },
                Value::Integer { value: left, .. },
            ) => {
                let left = left.to_decimal();
                Ok(Value::number_with_exact_math(
                    left.mul(&right),
                    scale_exact_by_number(exact_math, &left).unwrap_or(ExactMath::None),
                ))
            }
            (Value::Percent { value: left, .. }, right) => {
                self.scale(right, &percent_fraction(&left), span)
            }
            (left, Value::Percent { value: right, .. }) => {
                self.scale(left, &percent_fraction(&right), span)
            }
            (
                Value::Number {
                    value,
                    exact_math: number_exact_math,
                    ..
                },
                Value::Quantity { quantity },
            )
            | (
                Value::Quantity { quantity },
                Value::Number {
                    value,
                    exact_math: number_exact_math,
                    ..
                },
            ) => Ok(Value::Quantity {
                quantity: Quantity {
                    amount: quantity.amount.mul(&value),
                    exact_math: scale_exact_by_number(quantity.exact_math, &value)
                        .or_else(|| scale_exact_by_number(number_exact_math, &quantity.amount))
                        .unwrap_or(ExactMath::None),
                    ..quantity
                },
            }),
            (Value::Integer { value, .. }, Value::Quantity { quantity })
            | (Value::Quantity { quantity }, Value::Integer { value, .. }) => {
                let value = value.to_decimal();
                Ok(Value::Quantity {
                    quantity: Quantity {
                        amount: quantity.amount.mul(&value),
                        exact_math: scale_exact_by_number(quantity.exact_math, &value)
                            .unwrap_or(ExactMath::None),
                        ..quantity
                    },
                })
            }
            (Value::Quantity { quantity: left }, Value::Quantity { quantity: right }) => {
                Ok(Value::Quantity {
                    quantity: Quantity::base_with_semantic(
                        left.amount.mul(&right.amount),
                        left.dimension.mul(&right.dimension),
                        left.semantic_dimension.mul(&right.semantic_dimension),
                    ),
                })
            }
            (Value::LogRatio { .. }, _) | (_, Value::LogRatio { .. }) => Err(self.error(
                DiagnosticCode::InvalidOperation,
                "logarithmic values cannot participate in physical multiplication",
                span,
            )),
            (left, right) => Err(self.error(
                DiagnosticCode::InvalidOperation,
                format!(
                    "cannot multiply {} and {}",
                    kind_name(&left),
                    kind_name(&right)
                ),
                span,
            )),
        }
    }

    fn divide(&self, left: Value, right: Value, span: Span) -> Result<Value, Diagnostic> {
        if left.is_affine_quantity() || right.is_affine_quantity() {
            return Err(self.affine_error(span));
        }
        match (left, right) {
            (Value::Integer { value: left, .. }, Value::Integer { value: right, .. }) => {
                let left = left.into_bigint();
                let right = right.into_bigint();
                if right == BigInt::from(0_u8) {
                    return Err(self.division_by_zero(span));
                }
                if &left % &right == BigInt::from(0_u8) {
                    Ok(Value::integer(left / right))
                } else {
                    Decimal::from_bigint(left)
                        .div(&Decimal::from_bigint(right))
                        .map(Value::number)
                        .ok_or_else(|| self.division_by_zero(span))
                }
            }
            (
                Value::Number {
                    value: left,
                    exact_math: left_exact_math,
                    ..
                },
                Value::Number { value: right, .. },
            ) => left
                .div(&right)
                .map(|value| {
                    Value::number_with_exact_math(
                        value,
                        divide_exact_by_number(left_exact_math, &right),
                    )
                })
                .ok_or_else(|| self.division_by_zero(span)),
            (Value::Integer { value: left, .. }, Value::Number { value: right, .. }) => left
                .to_decimal()
                .div(&right)
                .map(Value::number)
                .ok_or_else(|| self.division_by_zero(span)),
            (
                Value::Number {
                    value: left,
                    exact_math,
                    ..
                },
                Value::Integer { value: right, .. },
            ) => {
                let right = right.to_decimal();
                left.div(&right)
                    .map(|value| {
                        Value::number_with_exact_math(
                            value,
                            divide_exact_by_number(exact_math, &right),
                        )
                    })
                    .ok_or_else(|| self.division_by_zero(span))
            }
            (Value::Percent { value: left, .. }, Value::Percent { value: right, .. }) => {
                percent_fraction(&left)
                    .div(&percent_fraction(&right))
                    .map(Value::number)
                    .ok_or_else(|| self.division_by_zero(span))
            }
            (Value::Percent { value: left, .. }, Value::Number { value: right, .. }) => left
                .div(&right)
                .map(Value::percent)
                .ok_or_else(|| self.division_by_zero(span)),
            (Value::Percent { value: left, .. }, Value::Integer { value: right, .. }) => left
                .div(&right.to_decimal())
                .map(Value::percent)
                .ok_or_else(|| self.division_by_zero(span)),
            (Value::Percent { value, .. }, Value::Quantity { quantity }) => {
                percent_fraction(&value)
                    .div(&quantity.amount)
                    .map(|amount| Value::Quantity {
                        quantity: Quantity::base_with_semantic(
                            amount,
                            Dimension::dimensionless().div(&quantity.dimension),
                            SemanticDimension::default().div(&quantity.semantic_dimension),
                        ),
                    })
                    .ok_or_else(|| self.division_by_zero(span))
            }
            (left, Value::Percent { value: right, .. }) => {
                self.divide_by_scalar(left, &percent_fraction(&right), span)
            }
            (Value::Quantity { quantity }, Value::Number { value, .. }) => {
                if value.is_zero() {
                    Err(self.division_by_zero(span))
                } else {
                    Ok(Value::Quantity {
                        quantity: Quantity {
                            amount: quantity.amount.div(&value).expect("checked nonzero"),
                            exact_math: divide_exact_by_number(quantity.exact_math, &value),
                            ..quantity
                        },
                    })
                }
            }
            (Value::Quantity { quantity }, Value::Integer { value, .. }) => {
                let value = value.to_decimal();
                if value.is_zero() {
                    Err(self.division_by_zero(span))
                } else {
                    Ok(Value::Quantity {
                        quantity: Quantity {
                            amount: quantity.amount.div(&value).expect("checked nonzero"),
                            exact_math: divide_exact_by_number(quantity.exact_math, &value),
                            ..quantity
                        },
                    })
                }
            }
            (Value::Number { value, .. }, Value::Quantity { quantity }) => value
                .div(&quantity.amount)
                .map(|amount| Value::Quantity {
                    quantity: Quantity::base_with_semantic(
                        amount,
                        Dimension::dimensionless().div(&quantity.dimension),
                        SemanticDimension::default().div(&quantity.semantic_dimension),
                    ),
                })
                .ok_or_else(|| self.division_by_zero(span)),
            (Value::Integer { value, .. }, Value::Quantity { quantity }) => value
                .to_decimal()
                .div(&quantity.amount)
                .map(|amount| Value::Quantity {
                    quantity: Quantity::base_with_semantic(
                        amount,
                        Dimension::dimensionless().div(&quantity.dimension),
                        SemanticDimension::default().div(&quantity.semantic_dimension),
                    ),
                })
                .ok_or_else(|| self.division_by_zero(span)),
            (Value::Quantity { quantity: left }, Value::Quantity { quantity: right }) => left
                .amount
                .div(&right.amount)
                .map(|amount| Value::Quantity {
                    quantity: Quantity::base_with_semantic(
                        amount,
                        left.dimension.div(&right.dimension),
                        left.semantic_dimension.div(&right.semantic_dimension),
                    ),
                })
                .ok_or_else(|| self.division_by_zero(span)),
            (Value::LogRatio { .. }, _) | (_, Value::LogRatio { .. }) => Err(self.error(
                DiagnosticCode::InvalidOperation,
                "logarithmic values cannot participate in physical division",
                span,
            )),
            (left, right) => Err(self.error(
                DiagnosticCode::InvalidOperation,
                format!(
                    "cannot divide {} by {}",
                    kind_name(&left),
                    kind_name(&right)
                ),
                span,
            )),
        }
    }

    fn divide_by_scalar(
        &self,
        left: Value,
        scalar: &Decimal,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if scalar.is_zero() {
            return Err(self.division_by_zero(span));
        }
        if left.is_affine_quantity() {
            return Err(self.affine_error(span));
        }
        match left {
            Value::Number {
                value, exact_math, ..
            } => Ok(Value::number_with_exact_math(
                value.div(scalar).expect("checked nonzero"),
                divide_exact_by_number(exact_math, scalar),
            )),
            Value::Integer { value, .. } => {
                if let Some(divisor) = Integer::from_decimal_exact(scalar) {
                    let divisor = divisor.into_bigint();
                    if divisor != BigInt::from(0_u8)
                        && value.as_bigint() % &divisor == BigInt::from(0_u8)
                    {
                        return Ok(Value::integer(value.into_bigint() / divisor));
                    }
                }
                Ok(Value::number(
                    value.to_decimal().div(scalar).expect("checked nonzero"),
                ))
            }
            Value::Percent { value, .. } => {
                Ok(Value::percent(value.div(scalar).expect("checked nonzero")))
            }
            Value::Quantity { quantity } => Ok(Value::Quantity {
                quantity: Quantity {
                    amount: quantity.amount.div(scalar).expect("checked nonzero"),
                    exact_math: divide_exact_by_number(quantity.exact_math, scalar),
                    ..quantity
                },
            }),
            Value::LogRatio { .. } => Err(self.error(
                DiagnosticCode::InvalidOperation,
                "logarithmic values cannot participate in physical division",
                span,
            )),
            Value::Text { .. }
            | Value::Date { .. }
            | Value::DateTime { .. }
            | Value::Duration { .. }
            | Value::List { .. } => Err(self.error(
                DiagnosticCode::InvalidOperation,
                "only numeric values and linear quantities can be divided",
                span,
            )),
        }
    }

    fn power(&self, left: Value, right: Value, span: Span) -> Result<Value, Diagnostic> {
        let exponent = self.require_number(right, span, "an exponent")?;
        let exponent = exponent
            .to_i32_exact()
            .filter(|value| (-128..=128).contains(value))
            .ok_or_else(|| {
                self.error(
                    DiagnosticCode::InvalidExponent,
                    "exponents must be dimensionless integers from -128 through 128",
                    span,
                )
            })?;
        match left {
            Value::Number { value, .. } => value
                .powi(exponent)
                .map(Value::number)
                .ok_or_else(|| self.division_by_zero(span)),
            Value::Integer { value, .. } if exponent >= 0 => {
                Ok(Value::integer(value.into_bigint().pow(exponent as u32)))
            }
            Value::Integer { value, .. } => value
                .to_decimal()
                .powi(exponent)
                .map(Value::number)
                .ok_or_else(|| self.division_by_zero(span)),
            Value::Quantity { quantity } => {
                if quantity.has_affine_display_unit() {
                    return Err(self.affine_error(span));
                }
                let dimension = quantity.dimension.powi(exponent).ok_or_else(|| {
                    self.error(
                        DiagnosticCode::InvalidExponent,
                        "quantity dimension overflow",
                        span,
                    )
                })?;
                let semantic_dimension =
                    quantity.semantic_dimension.powi(exponent).ok_or_else(|| {
                        self.error(
                            DiagnosticCode::InvalidExponent,
                            "quantity semantic dimension overflow",
                            span,
                        )
                    })?;
                quantity
                    .amount
                    .powi(exponent)
                    .map(|amount| Value::Quantity {
                        quantity: Quantity::base_with_semantic(
                            amount,
                            dimension,
                            semantic_dimension,
                        ),
                    })
                    .ok_or_else(|| self.division_by_zero(span))
            }
            Value::Percent { value, .. } => percent_fraction(&value)
                .powi(exponent)
                .map(Value::number)
                .ok_or_else(|| self.division_by_zero(span)),
            Value::LogRatio { .. } => Err(self.error(
                DiagnosticCode::InvalidOperation,
                "logarithmic values cannot be exponentiated directly",
                span,
            )),
            Value::Text { .. }
            | Value::Date { .. }
            | Value::DateTime { .. }
            | Value::Duration { .. }
            | Value::List { .. } => Err(self.error(
                DiagnosticCode::InvalidOperation,
                "only numeric values and linear quantities can be exponentiated",
                span,
            )),
        }
    }

    fn modulo(&self, left: Value, right: Value, span: Span) -> Result<Value, Diagnostic> {
        match (left, right) {
            (Value::Integer { value: left, .. }, Value::Integer { value: right, .. }) => {
                let left = left.into_bigint();
                let right = right.into_bigint();
                if right == BigInt::from(0_u8) {
                    Err(self.division_by_zero(span))
                } else {
                    Ok(Value::integer(left % right))
                }
            }
            (left, right) => {
                let left = self.require_number(left, span, "a number")?;
                let right = self.require_number(right, span, "a number")?;
                left.modulo(&right)
                    .map(Value::number)
                    .ok_or_else(|| self.division_by_zero(span))
            }
        }
    }

    fn percent_of(&self, left: Value, right: Value, span: Span) -> Result<Value, Diagnostic> {
        let Value::Percent { value, .. } = left else {
            return Err(self.error(
                DiagnosticCode::InvalidOperation,
                "the left side of `of` must be a percentage",
                span,
            ));
        };
        self.scale(right, &percent_fraction(&value), span)
    }

    fn percent_on_off(
        &self,
        left: Value,
        right: Value,
        subtract: bool,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let Value::Percent { value, .. } = left else {
            return Err(self.error(
                DiagnosticCode::InvalidOperation,
                "the left side of `on` or `off` must be a percentage",
                span,
            ));
        };
        self.apply_relative_percent(right, value, subtract, span)
    }

    /// Evaluate `value as a % of|on|off base` using canonical quantity
    /// amounts. The result is always a percentage, irrespective of the
    /// display unit chosen by either input.
    fn percent_relation(
        &self,
        mode: PercentMode,
        value: Value,
        base: Value,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if value.is_affine_quantity() || base.is_affine_quantity() {
            return Err(self.affine_error(span));
        }

        let (value, base) = match (value, base) {
            (Value::Number { value, .. }, Value::Number { value: base, .. })
            | (Value::Percent { value, .. }, Value::Percent { value: base, .. }) => (value, base),
            (Value::Integer { value, .. }, Value::Integer { value: base, .. }) => {
                (value.to_decimal(), base.to_decimal())
            }
            (Value::Integer { value, .. }, Value::Number { value: base, .. }) => {
                (value.to_decimal(), base)
            }
            (Value::Number { value, .. }, Value::Integer { value: base, .. }) => {
                (value, base.to_decimal())
            }
            (Value::Quantity { quantity: value }, Value::Quantity { quantity: base }) => {
                if value.dimension != base.dimension
                    || value.semantic_dimension != base.semantic_dimension
                {
                    return Err(self.error(
                        DiagnosticCode::DimensionMismatch,
                        "percentage comparisons require matching dimensions and unit kinds",
                        span,
                    ));
                }
                (value.amount, base.amount)
            }
            (Value::LogRatio { .. }, _) | (_, Value::LogRatio { .. }) => {
                return Err(self.error(
                    DiagnosticCode::InvalidOperation,
                    "logarithmic values cannot participate in percentage comparisons",
                    span,
                ));
            }
            _ => {
                return Err(self.error(
                    DiagnosticCode::InvalidOperation,
                    "percentage comparison requires matching numbers, percentages, or compatible quantities",
                    span,
                ));
            }
        };

        let numerator = match mode {
            PercentMode::Of => value,
            PercentMode::On => value.sub(&base),
            PercentMode::Off => base.sub(&value),
        };
        let ratio = numerator
            .div(&base)
            .ok_or_else(|| self.division_by_zero(span))?;
        Ok(Value::percent(ratio.mul(&Decimal::from(100_i64))))
    }

    /// Solve `p% of|on|off what is result`. Division preserves a quantity's
    /// display unit, so the result remains easy to read and round-trips
    /// through later unit conversions.
    fn percent_solve(
        &self,
        mode: PercentMode,
        percent: Value,
        result: Value,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let Value::Percent { value, .. } = percent else {
            return Err(self.error(
                DiagnosticCode::InvalidOperation,
                "the inverse percentage form requires a percentage",
                span,
            ));
        };

        let fraction = percent_fraction(&value);
        let divisor = match mode {
            PercentMode::Of => fraction,
            PercentMode::On => Decimal::one().add(&fraction),
            PercentMode::Off => Decimal::one().sub(&fraction),
        };
        self.divide_by_scalar(result, &divisor, span)
    }

    fn scale(&self, value: Value, scalar: &Decimal, span: Span) -> Result<Value, Diagnostic> {
        if value.is_affine_quantity() {
            return Err(self.affine_error(span));
        }
        match value {
            Value::Number {
                value, exact_math, ..
            } => Ok(Value::number_with_exact_math(
                value.mul(scalar),
                scale_exact_by_number(exact_math, scalar).unwrap_or(ExactMath::None),
            )),
            Value::Integer { value, .. } => {
                if let Some(scalar) = Integer::from_decimal_exact(scalar) {
                    return Ok(Value::integer(value.into_bigint() * scalar.into_bigint()));
                }
                Ok(Value::number(value.to_decimal().mul(scalar)))
            }
            Value::Percent { value, .. } => Ok(Value::percent(value.mul(scalar))),
            Value::Quantity { quantity } => Ok(Value::Quantity {
                quantity: Quantity {
                    amount: quantity.amount.mul(scalar),
                    exact_math: scale_exact_by_number(quantity.exact_math, scalar)
                        .unwrap_or(ExactMath::None),
                    ..quantity
                },
            }),
            Value::LogRatio { .. } => Err(self.error(
                DiagnosticCode::InvalidOperation,
                "logarithmic values cannot participate in percentage arithmetic",
                span,
            )),
            Value::Text { .. }
            | Value::Date { .. }
            | Value::DateTime { .. }
            | Value::Duration { .. }
            | Value::List { .. } => Err(self.error(
                DiagnosticCode::InvalidOperation,
                "percentage arithmetic requires a numeric value or linear quantity",
                span,
            )),
        }
    }

    /// Apply the explicit display-only formatter selected by an `in` target.
    /// Radix formats deliberately remain limited to exact integers: rendering
    /// a rounded Decimal as hexadecimal would make the public canonical value
    /// lie about the source calculation.
    fn format_value(
        &self,
        value: Value,
        display: NumericDisplay,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if !matches!(
            value,
            Value::Number { .. }
                | Value::Integer { .. }
                | Value::Percent { .. }
                | Value::Quantity { .. }
                | Value::LogRatio { .. }
        ) {
            return Err(self.error(
                DiagnosticCode::InvalidOperation,
                "numeric formatting requires a numeric value",
                span,
            ));
        }
        if display.is_radix() && !matches!(value, Value::Integer { .. }) {
            return Err(self.error(
                DiagnosticCode::InvalidOperation,
                "binary, octal, and hexadecimal formatting require an exact integer",
                span,
            ));
        }
        Ok(value.with_numeric_display(display))
    }

    /// Apply strict calculator scale suffixes without routing Integer values
    /// through Decimal128-style rounding.
    fn apply_named_scale(
        &self,
        value: Value,
        scale: Scale,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let factor = match scale {
            Scale::Thousand => BigInt::from(1_000_u32),
            Scale::Million => BigInt::from(1_000_000_u32),
            Scale::Billion => BigInt::from(1_000_000_000_u64),
        };
        match value {
            Value::Integer { value, .. } => Ok(Value::integer(value.into_bigint() * factor)),
            value => self.scale(value, &Decimal::from_bigint(factor), span),
        }
    }

    fn bitwise(
        &self,
        left: Value,
        right: Value,
        operation: BitwiseOperator,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let left = self.require_nonnegative_integer(left, span, "bitwise operations")?;
        let right = self.require_nonnegative_integer(right, span, "bitwise operations")?;
        let value = match operation {
            BitwiseOperator::And => left.into_bigint() & right.into_bigint(),
            BitwiseOperator::Xor => left.into_bigint() ^ right.into_bigint(),
            BitwiseOperator::Or => left.into_bigint() | right.into_bigint(),
        };
        Ok(Value::integer(value))
    }

    fn shift(
        &self,
        value: Value,
        amount: Value,
        left: bool,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        const MAX_SHIFT_BITS: usize = 1_000_000;

        let value = self.require_nonnegative_integer(value, span, "shift operations")?;
        let amount = self.require_nonnegative_integer(amount, span, "shift operations")?;
        let shift = amount.as_bigint().to_usize().ok_or_else(|| {
            self.error(
                DiagnosticCode::ResourceLimit,
                "shift counts are limited to 1000000 bits",
                span,
            )
        })?;
        if shift > MAX_SHIFT_BITS {
            return Err(self.error(
                DiagnosticCode::ResourceLimit,
                "shift counts are limited to 1000000 bits",
                span,
            ));
        }
        let value = if left {
            value.into_bigint() << shift
        } else {
            value.into_bigint() >> shift
        };
        Ok(Value::integer(value))
    }

    fn require_nonnegative_integer(
        &self,
        value: Value,
        span: Span,
        operation: &str,
    ) -> Result<Integer, Diagnostic> {
        let integer = self.require_exact_integer(
            value,
            span,
            &format!("{operation} require exact whole integers, not fractional values"),
        )?;
        if integer.is_negative() {
            return Err(self.error(
                DiagnosticCode::InvalidOperation,
                format!("{operation} require non-negative exact integers (0, 1, 2, ...)"),
                span,
            ));
        }
        Ok(integer)
    }

    fn require_exact_integer(
        &self,
        value: Value,
        span: Span,
        message: &str,
    ) -> Result<Integer, Diagnostic> {
        match value {
            Value::Integer { value, .. } => Ok(value),
            Value::Number { value, .. } => Integer::from_decimal_exact(&value)
                .ok_or_else(|| self.error(DiagnosticCode::InvalidOperation, message, span)),
            _ => Err(self.error(DiagnosticCode::InvalidOperation, message, span)),
        }
    }

    fn call(
        &self,
        function: Function,
        values: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        match function {
            Function::Abs => self.unary_numeric(values, span, "abs", Decimal::abs),
            Function::Floor => self.unary_numeric(values, span, "floor", Decimal::floor),
            Function::Ceil => self.unary_numeric(values, span, "ceil", Decimal::ceil),
            Function::Round => self.round(values, span),
            Function::Min => self.minimum_or_maximum(values, false, span),
            Function::Max => self.minimum_or_maximum(values, true, span),
            Function::Count => self.collection_statistic(values, CollectionStatistic::Count, span),
            Function::Sum => self.collection_statistic(values, CollectionStatistic::Sum, span),
            Function::Mean => self.collection_statistic(values, CollectionStatistic::Mean, span),
            Function::Median => {
                self.collection_statistic(values, CollectionStatistic::Median, span)
            }
            Function::Mode => self.collection_statistic(values, CollectionStatistic::Mode, span),
            Function::Variance => self.collection_statistic(
                values,
                CollectionStatistic::Variance { sample: false },
                span,
            ),
            Function::StdDev => self.collection_statistic(
                values,
                CollectionStatistic::StdDev { sample: false },
                span,
            ),
            Function::SampleVariance => self.collection_statistic(
                values,
                CollectionStatistic::Variance { sample: true },
                span,
            ),
            Function::SampleStdDev => self.collection_statistic(
                values,
                CollectionStatistic::StdDev { sample: true },
                span,
            ),
            Function::Percentile => self.collection_percentile(values, span),
            Function::Range => self.collection_range(values, span),
            Function::Sqrt => self.root_value(values, Decimal::from(2_i64), span, "sqrt"),
            Function::Cbrt => self.root_value(values, Decimal::from(3_i64), span, "cbrt"),
            Function::Root => self.root(values, span),
            Function::Pow => self.real_power(values, span),
            Function::Factorial => self.factorial(values, span),
            Function::Ln => self.natural_log(values, span),
            Function::Log => self.logarithm(values, span),
            Function::Log10 => self.unary_dimensionless_math(values, span, "log10", Decimal::log10),
            Function::Log2 => self.unary_dimensionless_math(values, span, "log2", Decimal::log2),
            Function::Exp => self.unary_dimensionless_math(values, span, "exp", Decimal::exp),
            Function::Exp2 => self.unary_dimensionless_math(values, span, "exp2", Decimal::exp2),
            Function::Exp10 => self.unary_dimensionless_math(values, span, "exp10", Decimal::exp10),
            Function::Sin => self.trigonometric(values, span, "sin", Decimal::sin, TrigKind::Sin),
            Function::Cos => self.trigonometric(values, span, "cos", Decimal::cos, TrigKind::Cos),
            Function::Tan => self.trigonometric(values, span, "tan", Decimal::tan, TrigKind::Tan),
            Function::Sec => {
                self.reciprocal_trigonometric(values, span, "sec", ReciprocalTrigKind::Sec)
            }
            Function::Csc => {
                self.reciprocal_trigonometric(values, span, "cosec", ReciprocalTrigKind::Csc)
            }
            Function::Cot => {
                self.reciprocal_trigonometric(values, span, "cot", ReciprocalTrigKind::Cot)
            }
            Function::Asin => self.inverse_trigonometric(
                values,
                span,
                "asin",
                Decimal::asin,
                InverseTrigKind::Asin,
            ),
            Function::Acos => self.inverse_trigonometric(
                values,
                span,
                "acos",
                Decimal::acos,
                InverseTrigKind::Acos,
            ),
            Function::Atan => self.inverse_trigonometric(
                values,
                span,
                "atan",
                Decimal::atan,
                InverseTrigKind::Atan,
            ),
            Function::Sinh => self.unary_dimensionless_math(values, span, "sinh", Decimal::sinh),
            Function::Cosh => self.unary_dimensionless_math(values, span, "cosh", Decimal::cosh),
            Function::Tanh => self.unary_dimensionless_math(values, span, "tanh", Decimal::tanh),
            Function::Nepers => self.log_from_ratio(values, span, LogarithmicScale::Neper),
            Function::Bels => self.log_from_ratio(values, span, LogarithmicScale::Bel),
            Function::Decibels => self.log_from_ratio(values, span, LogarithmicScale::Decibel),
            Function::AmplitudeRatio => self.ratio_from_log(values, span, LogarithmicScale::Neper),
            Function::PowerRatio => self.power_ratio_from_log(values, span),
            Function::Now => self.temporal_now(values, span),
            Function::FromUnix => self.temporal_from_unix(values, span),
            Function::Date => self.temporal_date(values, span),
            Function::DateTime => self.temporal_datetime(values, span),
            Function::InTimeZone => self.temporal_in_time_zone(values, span),
        }
    }

    /// Evaluate a calculator-facing temporal atom such as `today` or `now`.
    /// A scoped binding with the same spelling wins, preserving the existing
    /// variable model for users who intentionally assigned `today` or `time`.
    fn evaluate_temporal_keyword(
        &self,
        keyword: TemporalKeyword,
        binding_name: &str,
        place: Option<(&str, Span)>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if let Some(value) = self.variables.get(binding_name).cloned() {
            return match place {
                Some((place, place_span)) => self.project_value_to_place(value, place, place_span),
                None => Ok(value),
            };
        }

        let context = self.require_temporal_context(span)?;
        match (keyword, place) {
            (TemporalKeyword::Now, Some((place, place_span))) => context
                .time_in_place(place)
                .map(Value::datetime)
                .map_err(|error| self.temporal_error(error, place_span)),
            (TemporalKeyword::Now, None) => context
                .current_datetime()
                .map(Value::datetime)
                .map_err(|error| self.temporal_error(error, span)),
            (TemporalKeyword::Today, Some((place, place_span))) => context
                .today_in_place(place)
                .map(Value::date)
                .map_err(|error| self.temporal_error(error, place_span)),
            (TemporalKeyword::Today, None) => context
                .today()
                .map(Value::date)
                .map_err(|error| self.temporal_error(error, span)),
            (TemporalKeyword::Tomorrow, Some((place, place_span))) => context
                .tomorrow_in_place(place)
                .map(Value::date)
                .map_err(|error| self.temporal_error(error, place_span)),
            (TemporalKeyword::Tomorrow, None) => context
                .tomorrow()
                .map(Value::date)
                .map_err(|error| self.temporal_error(error, span)),
            (TemporalKeyword::Yesterday, Some((place, place_span))) => context
                .yesterday_in_place(place)
                .map(Value::date)
                .map_err(|error| self.temporal_error(error, place_span)),
            (TemporalKeyword::Yesterday, None) => context
                .yesterday()
                .map(Value::date)
                .map_err(|error| self.temporal_error(error, span)),
        }
    }

    /// Resolve a strict calculator-style civil date/time literal. It is
    /// deliberately built from the request's captured temporal context, so
    /// short forms never reach for a host clock or host time-zone setting.
    fn evaluate_temporal_literal(
        &self,
        date: Option<CivilDateLiteral>,
        time: Option<ClockTimeLiteral>,
        source_place: Option<(&str, Span)>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        // A fully specified date is already deterministic and does not need
        // a runtime context. All other forms use the context to select an
        // omitted year, a default date, a local time zone, or a place.
        let needs_context = time.is_some()
            || source_place.is_some()
            || date.is_none_or(|literal| literal.year.is_none());
        let current = if needs_context {
            let context = self.require_temporal_context(span)?;
            Some(match source_place {
                Some((place, place_span)) => context
                    .time_in_place(place)
                    .map_err(|error| self.temporal_error(error, place_span))?,
                None => context
                    .current_datetime()
                    .map_err(|error| self.temporal_error(error, span))?,
            })
        } else {
            None
        };

        let date = match date {
            Some(literal) => DateValue::new(
                literal.year.unwrap_or_else(|| {
                    current
                        .as_ref()
                        .expect("an omitted date year requires a temporal context")
                        .date()
                        .expect("a validated temporal context has a date")
                        .year()
                }),
                literal.month,
                literal.day,
            )
            .map_err(|error| self.temporal_error(error, span))?,
            None => current
                .as_ref()
                .expect("a clock literal requires a temporal context")
                .date()
                .map_err(|error| self.temporal_error(error, span))?,
        };

        let Some(time) = time else {
            return Ok(Value::date(date));
        };
        let local = format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:00",
            date.year(),
            date.month(),
            date.day(),
            time.hour,
            time.minute,
        );
        DateTimeValue::parse_local_iso(
            &local,
            current
                .as_ref()
                .expect("a clock literal requires a temporal context")
                .time_zone(),
        )
        .map(Value::datetime)
        .map_err(|error| self.temporal_error(error, span))
    }

    /// Project an already-computed instant into a friendly place alias or
    /// exact IANA zone. Dates intentionally cannot be projected after the
    /// fact because they do not retain an instant; users should write `today
    /// in Tokyo` so the date is derived from the one captured context instant.
    fn project_value_to_place(
        &self,
        value: Value,
        place: &str,
        place_span: Span,
    ) -> Result<Value, Diagnostic> {
        match value {
            Value::DateTime { value } => value
                .in_place(place)
                .map(Value::datetime)
                .map_err(|error| self.temporal_error(error, place_span)),
            Value::Date { .. } => Err(self.error(
                DiagnosticCode::InvalidOperation,
                "a date has no time zone projection; write `today in <place>` before date arithmetic",
                place_span,
            )),
            value => Err(self.error(
                DiagnosticCode::InvalidOperation,
                format!("time-zone projection requires a date/time, not {}", kind_name(&value)),
                place_span,
            )),
        }
    }

    fn require_temporal_context(&self, span: Span) -> Result<&TemporalContext, Diagnostic> {
        self.validate_temporal_context_if_present(span)?;
        self.temporal_context.as_ref().ok_or_else(|| {
            self.error(
                DiagnosticCode::InvalidOperation,
                "temporal calculator expressions require an explicit runtime temporal context",
                span,
            )
        })
    }

    /// Return the runtime-resolved `now` instant. The evaluator deliberately
    /// cannot manufacture a temporal context: doing so would introduce a
    /// hidden system-clock dependency into the pure calculation core.
    fn temporal_now(&self, values: Vec<Value>, span: Span) -> Result<Value, Diagnostic> {
        if values.len() > 1 {
            return Err(self.error(
                DiagnosticCode::Arity,
                "now expects zero arguments or one IANA time zone",
                span,
            ));
        }
        self.validate_temporal_context_if_present(span)?;
        let context = self.temporal_context.as_ref().ok_or_else(|| {
            self.error(
                DiagnosticCode::InvalidOperation,
                "now requires an explicit runtime temporal context",
                span,
            )
        })?;

        let datetime = if let Some(zone) = values.into_iter().next() {
            let zone = self.require_text(zone, span, "an IANA time zone")?;
            context
                .now
                .in_time_zone(&zone)
                .map_err(|error| self.temporal_error(error, span))?
        } else {
            context.now.clone()
        };
        Ok(Value::datetime(datetime))
    }

    /// Construct a timeline instant from exact Unix seconds. The zone only
    /// controls display; the canonical value stays the represented instant.
    fn temporal_from_unix(&self, values: Vec<Value>, span: Span) -> Result<Value, Diagnostic> {
        if !(1..=2).contains(&values.len()) {
            return Err(self.error(
                DiagnosticCode::Arity,
                "fromunix expects exact Unix seconds and an optional IANA time zone",
                span,
            ));
        }
        self.validate_temporal_context_if_present(span)?;
        let mut values = values.into_iter();
        let seconds = self.require_exact_integer(
            values.next().expect("checked arity"),
            span,
            "fromunix requires exact whole Unix seconds",
        )?;
        let seconds = seconds.as_bigint().to_i64().ok_or_else(|| {
            self.error(
                DiagnosticCode::InvalidOperation,
                "fromunix seconds must fit in a signed 64-bit integer",
                span,
            )
        })?;
        let zone = match values.next() {
            Some(zone) => self.require_text(zone, span, "an IANA time zone")?,
            None => self.default_time_zone(span)?,
        };
        DateTimeValue::from_unix_seconds(seconds, &zone)
            .map(Value::datetime)
            .map_err(|error| self.temporal_error(error, span))
    }

    fn temporal_date(&self, values: Vec<Value>, span: Span) -> Result<Value, Diagnostic> {
        self.expect_arity(&values, 1, span, "date")?;
        let value = self.require_text(
            values.into_iter().next().expect("checked arity"),
            span,
            "a canonical ISO date string",
        )?;
        DateValue::parse(&value)
            .map(Value::date)
            .map_err(|error| self.temporal_error(error, span))
    }

    /// Parse either an RFC 3339 instant or a local ISO datetime. Local civil
    /// date/times have no intrinsic zone, so accepting one without an explicit
    /// second string argument would make its meaning accidental; reject it.
    fn temporal_datetime(&self, values: Vec<Value>, span: Span) -> Result<Value, Diagnostic> {
        if !(1..=2).contains(&values.len()) {
            return Err(self.error(
                DiagnosticCode::Arity,
                "datetime expects an ISO date/time and an optional IANA time zone",
                span,
            ));
        }
        self.validate_temporal_context_if_present(span)?;
        let has_explicit_zone = values.len() == 2;
        let mut values = values.into_iter();
        let input = self.require_text(
            values.next().expect("checked arity"),
            span,
            "a canonical ISO date/time string",
        )?;
        let zone = match values.next() {
            Some(zone) => self.require_text(zone, span, "an IANA time zone")?,
            None => self.default_time_zone(span)?,
        };

        let is_rfc3339 = input
            .split_once('T')
            .is_some_and(|(_, time)| time.ends_with('Z') || time.rfind(['+', '-']).is_some());
        if is_rfc3339 {
            DateTimeValue::parse_rfc3339(&input, &zone)
        } else if has_explicit_zone {
            DateTimeValue::parse_local_iso(&input, &zone)
        } else {
            return Err(self.error(
                DiagnosticCode::InvalidOperation,
                "local ISO datetimes require an explicit IANA time zone",
                span,
            ));
        }
        .map(Value::datetime)
        .map_err(|error| self.temporal_error(error, span))
    }

    fn temporal_in_time_zone(&self, values: Vec<Value>, span: Span) -> Result<Value, Diagnostic> {
        self.expect_arity(&values, 2, span, "in_timezone")?;
        self.validate_temporal_context_if_present(span)?;
        let mut values = values.into_iter();
        let Value::DateTime { value } = values.next().expect("checked arity") else {
            return Err(self.error(
                DiagnosticCode::InvalidOperation,
                "in_timezone requires a date/time value",
                span,
            ));
        };
        let zone = self.require_text(
            values.next().expect("checked arity"),
            span,
            "an IANA time zone",
        )?;
        value
            .in_time_zone(&zone)
            .map(Value::datetime)
            .map_err(|error| self.temporal_error(error, span))
    }

    fn default_time_zone(&self, span: Span) -> Result<String, Diagnostic> {
        if let Some(context) = &self.temporal_context {
            self.validate_temporal_context_if_present(span)?;
            Ok(context.default_time_zone.clone())
        } else {
            Ok(self.settings.temporal.default_time_zone.clone())
        }
    }

    fn validate_temporal_context_if_present(&self, span: Span) -> Result<(), Diagnostic> {
        if let Some(context) = &self.temporal_context {
            context
                .validate_bundled_tzdb()
                .map_err(|error| self.temporal_error(error, span))?;
            context
                .now
                .display()
                .map_err(|error| self.temporal_error(error, span))?;
        }
        Ok(())
    }

    fn unary_dimensionless_math(
        &self,
        values: Vec<Value>,
        span: Span,
        name: &str,
        operation: fn(&Decimal) -> Result<Decimal, DecimalMathError>,
    ) -> Result<Value, Diagnostic> {
        self.expect_arity(&values, 1, span, name)?;
        let value = self.require_dimensionless_ratio(
            values.into_iter().next().expect("checked arity"),
            span,
            "a dimensionless number",
        )?;
        operation(&value)
            .map(Value::number)
            .map_err(|error| self.math_error(error, span))
    }

    fn natural_log(&self, values: Vec<Value>, span: Span) -> Result<Value, Diagnostic> {
        self.expect_arity(&values, 1, span, "ln")?;
        if matches!(
            values.first(),
            Some(Value::Number {
                exact_math: ExactMath::EulerE,
                ..
            })
        ) {
            return Ok(Value::number(Decimal::one()));
        }
        self.unary_dimensionless_math(values, span, "ln", Decimal::ln)
    }

    fn logarithm(&self, values: Vec<Value>, span: Span) -> Result<Value, Diagnostic> {
        match values.len() {
            1 => self.unary_dimensionless_math(values, span, "log", Decimal::log10),
            2 => {
                let mut values = values.into_iter();
                let value = self.require_dimensionless_ratio(
                    values.next().expect("checked arity"),
                    span,
                    "a dimensionless number",
                )?;
                let base = self.require_dimensionless_ratio(
                    values.next().expect("checked arity"),
                    span,
                    "a dimensionless logarithm base",
                )?;
                value
                    .log(&base)
                    .map(Value::number)
                    .map_err(|error| self.math_error(error, span))
            }
            _ => Err(self.error(
                DiagnosticCode::Arity,
                "log expects one value and an optional base",
                span,
            )),
        }
    }

    fn real_power(&self, values: Vec<Value>, span: Span) -> Result<Value, Diagnostic> {
        self.expect_arity(&values, 2, span, "pow")?;
        let mut values = values.into_iter();
        let base = self.require_dimensionless_ratio(
            values.next().expect("checked arity"),
            span,
            "a positive dimensionless base",
        )?;
        let exponent = self.require_dimensionless_ratio(
            values.next().expect("checked arity"),
            span,
            "a dimensionless exponent",
        )?;
        base.pow(&exponent)
            .map(Value::number)
            .map_err(|error| self.math_error(error, span))
    }

    fn root(&self, values: Vec<Value>, span: Span) -> Result<Value, Diagnostic> {
        self.expect_arity(&values, 2, span, "root")?;
        let mut values = values.into_iter();
        let value = values.next().expect("checked arity");
        let degree = self.require_number(
            values.next().expect("checked arity"),
            span,
            "a positive integer root degree",
        )?;
        self.root_single_value(value, degree, span, "root")
    }

    fn root_value(
        &self,
        values: Vec<Value>,
        degree: Decimal,
        span: Span,
        name: &str,
    ) -> Result<Value, Diagnostic> {
        self.expect_arity(&values, 1, span, name)?;
        self.root_single_value(
            values.into_iter().next().expect("checked arity"),
            degree,
            span,
            name,
        )
    }

    fn root_single_value(
        &self,
        value: Value,
        degree: Decimal,
        span: Span,
        name: &str,
    ) -> Result<Value, Diagnostic> {
        let degree_integer = degree
            .to_i32_exact()
            .filter(|degree| *degree > 0)
            .ok_or_else(|| {
                self.error(
                    DiagnosticCode::InvalidOperation,
                    format!("{name} requires a positive integer root degree"),
                    span,
                )
            })?;

        match value {
            Value::Number { value, .. } => self
                .decimal_root(&value, &degree, degree_integer)
                .map(Value::number)
                .map_err(|error| self.math_error(error, span)),
            Value::Integer { value, .. } => self
                .decimal_root(&value.to_decimal(), &degree, degree_integer)
                .map(Value::number)
                .map_err(|error| self.math_error(error, span)),
            Value::Quantity { quantity } => {
                if quantity.has_affine_display_unit() {
                    return Err(self.affine_error(span));
                }
                let Some(dimension) = root_dimension(&quantity.dimension, degree_integer) else {
                    return Err(self.error(
                        DiagnosticCode::DimensionMismatch,
                        format!("{name} requires quantity dimensions divisible by the root degree"),
                        span,
                    ));
                };
                let Some(semantic_dimension) =
                    root_semantic_dimension(&quantity.semantic_dimension, degree_integer)
                else {
                    return Err(self.error(
                        DiagnosticCode::DimensionMismatch,
                        format!("{name} requires semantic dimensions divisible by the root degree"),
                        span,
                    ));
                };
                self.decimal_root(&quantity.amount, &degree, degree_integer)
                    .map(|amount| Value::Quantity {
                        quantity: Quantity::base_with_semantic(
                            amount,
                            dimension,
                            semantic_dimension,
                        ),
                    })
                    .map_err(|error| self.math_error(error, span))
            }
            Value::Percent { .. } | Value::LogRatio { .. } => Err(self.error(
                DiagnosticCode::InvalidOperation,
                format!("{name} requires a number or a non-affine linear quantity"),
                span,
            )),
            Value::Text { .. }
            | Value::Date { .. }
            | Value::DateTime { .. }
            | Value::Duration { .. }
            | Value::List { .. } => Err(self.error(
                DiagnosticCode::InvalidOperation,
                format!("{name} requires a number or a non-affine linear quantity"),
                span,
            )),
        }
    }

    fn decimal_root(
        &self,
        value: &Decimal,
        degree: &Decimal,
        degree_integer: i32,
    ) -> Result<Decimal, DecimalMathError> {
        if degree_integer == 2 {
            value.sqrt_result()
        } else {
            value.root(degree)
        }
    }

    fn factorial(&self, values: Vec<Value>, span: Span) -> Result<Value, Diagnostic> {
        const MAX_FACTORIAL_INPUT: i32 = 10_000;

        self.expect_arity(&values, 1, span, "factorial")?;
        let input = self.require_exact_integer(
            values.into_iter().next().expect("checked arity"),
            span,
            "factorial requires a non-negative integer",
        )?;
        let input = input
            .as_bigint()
            .to_i32()
            .filter(|input| *input >= 0)
            .ok_or_else(|| {
                self.error(
                    DiagnosticCode::InvalidOperation,
                    "factorial requires a non-negative integer",
                    span,
                )
            })?;
        if input > MAX_FACTORIAL_INPUT {
            return Err(self.error(
                DiagnosticCode::ResourceLimit,
                format!("factorial input is limited to {MAX_FACTORIAL_INPUT}"),
                span,
            ));
        }
        let mut result = BigInt::from(1_i64);
        for factor in 2..=input {
            result *= factor;
        }
        Ok(Value::integer(result))
    }

    fn trigonometric(
        &self,
        values: Vec<Value>,
        span: Span,
        name: &str,
        operation: fn(&Decimal) -> Result<Decimal, DecimalMathError>,
        kind: TrigKind,
    ) -> Result<Value, Diagnostic> {
        self.expect_arity(&values, 1, span, name)?;
        let (angle, exact_math) =
            self.require_plane_angle(values.into_iter().next().expect("checked arity"), span)?;
        let result = special_trigonometric(kind, exact_math).unwrap_or_else(|| operation(&angle));
        result
            .map(Value::number)
            .map_err(|error| self.math_error(error, span))
    }

    /// Deterministic reciprocal trigonometric functions. These deliberately
    /// evaluate their denominators through the existing fixed-precision trig
    /// implementation rather than using floating point. Exact cardinal-angle
    /// provenance is handled first so poles produce a stable diagnostic.
    fn reciprocal_trigonometric(
        &self,
        values: Vec<Value>,
        span: Span,
        name: &str,
        kind: ReciprocalTrigKind,
    ) -> Result<Value, Diagnostic> {
        self.expect_arity(&values, 1, span, name)?;
        let (angle, exact_math) =
            self.require_plane_angle(values.into_iter().next().expect("checked arity"), span)?;

        match kind {
            ReciprocalTrigKind::Sec => {
                if let Some(result) = special_trigonometric(TrigKind::Cos, exact_math) {
                    return self.reciprocal_trigonometric_result(result, name, span);
                }
                let cosine = angle.cos().map_err(|error| self.math_error(error, span))?;
                self.reciprocal_trigonometric_value(Decimal::one(), cosine, name, span)
            }
            ReciprocalTrigKind::Csc => {
                if let Some(result) = special_trigonometric(TrigKind::Sin, exact_math) {
                    return self.reciprocal_trigonometric_result(result, name, span);
                }
                let sine = angle.sin().map_err(|error| self.math_error(error, span))?;
                self.reciprocal_trigonometric_value(Decimal::one(), sine, name, span)
            }
            ReciprocalTrigKind::Cot => {
                if let Some(result) = special_trigonometric(TrigKind::Tan, exact_math) {
                    return match result {
                        Ok(tangent) => {
                            self.reciprocal_trigonometric_value(Decimal::one(), tangent, name, span)
                        }
                        // Tangent's vertical asymptotes are cotangent's
                        // exact zeroes, not cotangent poles.
                        Err(DecimalMathError::TangentPole) => Ok(Value::number(Decimal::zero())),
                        Err(error) => Err(self.math_error(error, span)),
                    };
                }
                let cosine = angle.cos().map_err(|error| self.math_error(error, span))?;
                let sine = angle.sin().map_err(|error| self.math_error(error, span))?;
                self.reciprocal_trigonometric_value(cosine, sine, name, span)
            }
        }
    }

    fn reciprocal_trigonometric_result(
        &self,
        result: Result<Decimal, DecimalMathError>,
        name: &str,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        match result {
            Ok(denominator) => {
                self.reciprocal_trigonometric_value(Decimal::one(), denominator, name, span)
            }
            Err(error) => Err(self.math_error(error, span)),
        }
    }

    fn reciprocal_trigonometric_value(
        &self,
        numerator: Decimal,
        denominator: Decimal,
        name: &str,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if denominator.is_zero() {
            return Err(self.error(
                DiagnosticCode::InvalidOperation,
                format!("{name} is undefined at this angle"),
                span,
            ));
        }
        numerator
            .checked_div(&denominator)
            .map(Value::number)
            .map_err(|error| self.math_error(error, span))
    }

    fn inverse_trigonometric(
        &self,
        values: Vec<Value>,
        span: Span,
        name: &str,
        operation: fn(&Decimal) -> Result<Decimal, DecimalMathError>,
        kind: InverseTrigKind,
    ) -> Result<Value, Diagnostic> {
        self.expect_arity(&values, 1, span, name)?;
        let value = self.require_dimensionless_ratio(
            values.into_iter().next().expect("checked arity"),
            span,
            "a dimensionless number",
        )?;
        let result = operation(&value).map_err(|error| self.math_error(error, span))?;
        let exact_math = inverse_trig_exact_math(kind, &value);
        let radian = self
            .engine
            .catalog
            .resolve_owned("rad")
            .expect("standard radian unit");
        Ok(self.value_from_unit(result, exact_math, radian))
    }

    fn require_plane_angle(
        &self,
        value: Value,
        span: Span,
    ) -> Result<(Decimal, ExactMath), Diagnostic> {
        match value {
            Value::Number {
                value, exact_math, ..
            } => Ok((value, exact_math)),
            Value::Integer { value, .. } => Ok((value.to_decimal(), ExactMath::None)),
            Value::Quantity { quantity }
                if quantity.dimension.is_dimensionless()
                    && quantity.semantic_dimension == SemanticDimension::plane_angle() =>
            {
                Ok((quantity.amount, quantity.exact_math))
            }
            _ => Err(self.error(
                DiagnosticCode::InvalidOperation,
                "trigonometric functions require radians or a plane-angle quantity",
                span,
            )),
        }
    }

    fn log_from_ratio(
        &self,
        values: Vec<Value>,
        span: Span,
        scale: LogarithmicScale,
    ) -> Result<Value, Diagnostic> {
        self.expect_arity(&values, 1, span, scale.symbol())?;
        let ratio = self.require_dimensionless_ratio(
            values.into_iter().next().expect("checked arity"),
            span,
            "a positive dimensionless ratio",
        )?;
        if ratio.is_zero() || ratio.is_negative() {
            return Err(self.error(
                DiagnosticCode::InvalidOperation,
                "logarithmic ratio functions require a positive ratio",
                span,
            ));
        }
        let value = match scale {
            LogarithmicScale::Neper => ratio.ln(),
            LogarithmicScale::Bel => ratio.log10(),
            LogarithmicScale::Decibel => {
                ratio.log10().map(|value| value.mul(&Decimal::from(10_i64)))
            }
        }
        .map_err(|error| self.math_error(error, span))?;
        Ok(Value::LogRatio {
            value,
            scale,
            log_unit: LogarithmicUnitDisplay::standard(scale),
            numeric_display: NumericDisplay::Decimal,
        })
    }

    fn ratio_from_log(
        &self,
        values: Vec<Value>,
        span: Span,
        expected: LogarithmicScale,
    ) -> Result<Value, Diagnostic> {
        self.expect_arity(&values, 1, span, "amplitude_ratio")?;
        let (value, scale, _) =
            self.require_log_ratio(values.into_iter().next().expect("checked arity"), span)?;
        if scale != expected {
            return Err(self.error(
                DiagnosticCode::InvalidOperation,
                "amplitude_ratio requires a value in nepers",
                span,
            ));
        }
        let value = value.exp().map_err(|error| self.math_error(error, span))?;
        Ok(Value::number(value))
    }

    fn power_ratio_from_log(&self, values: Vec<Value>, span: Span) -> Result<Value, Diagnostic> {
        self.expect_arity(&values, 1, span, "power_ratio")?;
        let (value, scale, log_unit) =
            self.require_log_ratio(values.into_iter().next().expect("checked arity"), span)?;
        if !scale.is_power_level() {
            return Err(self.error(
                DiagnosticCode::InvalidOperation,
                "power_ratio requires a value in bel or dB",
                span,
            ));
        }
        let bels = value.mul(&log_unit.multiple).mul(&log_scale_to_bels(scale));
        let value = bels.pow10().map_err(|error| self.math_error(error, span))?;
        Ok(Value::number(value))
    }

    fn unary_numeric(
        &self,
        values: Vec<Value>,
        span: Span,
        name: &str,
        operation: fn(&Decimal) -> Decimal,
    ) -> Result<Value, Diagnostic> {
        self.expect_arity(&values, 1, span, name)?;
        match values.into_iter().next().expect("checked arity") {
            Value::Number { value, .. } => Ok(Value::number(operation(&value))),
            Value::Integer { value, .. } => match name {
                "abs" => {
                    let value = value.into_bigint();
                    Ok(Value::integer(if value < BigInt::from(0_u8) {
                        -value
                    } else {
                        value
                    }))
                }
                "floor" | "ceil" => Ok(Value::integer(value)),
                _ => Ok(Value::number(operation(&value.to_decimal()))),
            },
            Value::Percent { value, .. } => Ok(Value::percent(operation(&value))),
            Value::Quantity { quantity } if !quantity.has_affine_display_unit() => {
                Ok(Value::Quantity {
                    quantity: Quantity {
                        amount: operation(&quantity.amount),
                        ..quantity
                    },
                })
            }
            Value::Quantity { .. } => Err(self.affine_error(span)),
            Value::LogRatio { .. } => Err(self.error(
                DiagnosticCode::InvalidOperation,
                format!("{name} does not accept logarithmic values"),
                span,
            )),
            Value::Text { .. }
            | Value::Date { .. }
            | Value::DateTime { .. }
            | Value::Duration { .. }
            | Value::List { .. } => Err(self.error(
                DiagnosticCode::InvalidOperation,
                format!("{name} requires a numeric value or a linear quantity"),
                span,
            )),
        }
    }

    fn round(&self, values: Vec<Value>, span: Span) -> Result<Value, Diagnostic> {
        if !(1..=2).contains(&values.len()) {
            return Err(self.error(
                DiagnosticCode::Arity,
                "round expects one value and an optional number of decimal places",
                span,
            ));
        }
        let places = if let Some(value) = values.get(1) {
            self.require_number(value.clone(), span, "a decimal-place count")?
                .to_i32_exact()
                .ok_or_else(|| {
                    self.error(
                        DiagnosticCode::InvalidOperation,
                        "round places must be an integer",
                        span,
                    )
                })?
        } else {
            0
        };
        match values.into_iter().next().expect("checked arity") {
            Value::Number { value, .. } => Ok(Value::number(value.round_places(places))),
            Value::Integer { value, .. } if places >= 0 => Ok(Value::integer(value)),
            Value::Integer { value, .. } => {
                Ok(Value::number(value.to_decimal().round_places(places)))
            }
            Value::Percent { value, .. } => Ok(Value::percent(value.round_places(places))),
            Value::Quantity { quantity } if !quantity.has_affine_display_unit() => {
                Ok(Value::Quantity {
                    quantity: Quantity {
                        amount: quantity.amount.round_places(places),
                        ..quantity
                    },
                })
            }
            Value::Quantity { .. } => Err(self.affine_error(span)),
            Value::LogRatio { .. } => Err(self.error(
                DiagnosticCode::InvalidOperation,
                "round does not accept logarithmic values",
                span,
            )),
            Value::Text { .. }
            | Value::Date { .. }
            | Value::DateTime { .. }
            | Value::Duration { .. }
            | Value::List { .. } => Err(self.error(
                DiagnosticCode::InvalidOperation,
                "round requires a numeric value or a linear quantity",
                span,
            )),
        }
    }

    fn minimum_or_maximum(
        &self,
        values: Vec<Value>,
        maximum: bool,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if let [Value::List { values }] = values.as_slice() {
            return self.collection_minimum_or_maximum(values, maximum, span);
        }
        if values.len() < 2 {
            return Err(self.error(
                DiagnosticCode::Arity,
                "min and max expect at least two values",
                span,
            ));
        }
        let mut current = values.into_iter();
        let mut best = current.next().expect("checked length");
        for candidate in current {
            let ordering = self.compare_values(&best, &candidate, span)?;
            if (maximum && ordering.is_lt()) || (!maximum && ordering.is_gt()) {
                best = candidate;
            }
        }
        Ok(best)
    }

    /// Apply min/max to a list without broadening the long-standing scalar
    /// call behavior. Collection ordering is deliberately limited to the
    /// same numeric/linear-quantity families as the statistical functions.
    fn collection_minimum_or_maximum(
        &self,
        values: &[Value],
        maximum: bool,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if values.is_empty() {
            return Err(self.error(
                DiagnosticCode::Arity,
                "min and max require a non-empty list",
                span,
            ));
        }
        let series = self.statistics_series(values, span, "min and max")?;
        if let Some(integers) = &series.exact_integers {
            let selected = if maximum {
                integers
                    .iter()
                    .max()
                    .expect("checked non-empty collection")
                    .clone()
            } else {
                integers
                    .iter()
                    .min()
                    .expect("checked non-empty collection")
                    .clone()
            };
            return Ok(Value::integer(selected));
        }
        let selected = if maximum {
            series
                .values
                .iter()
                .max()
                .expect("checked non-empty collection")
                .clone()
        } else {
            series
                .values
                .iter()
                .min()
                .expect("checked non-empty collection")
                .clone()
        };
        Ok(series.value_from_amount(selected))
    }

    fn collection_statistic(
        &self,
        arguments: Vec<Value>,
        statistic: CollectionStatistic,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let name = match statistic {
            CollectionStatistic::Count => "count",
            CollectionStatistic::Sum => "sum",
            CollectionStatistic::Mean => "mean",
            CollectionStatistic::Median => "median",
            CollectionStatistic::Mode => "mode",
            CollectionStatistic::Variance { sample: false } => "variance",
            CollectionStatistic::Variance { sample: true } => "sample_variance",
            CollectionStatistic::StdDev { sample: false } => "stddev",
            CollectionStatistic::StdDev { sample: true } => "sample_stddev",
        };
        let values = self.collection_list_argument(arguments, span, name)?;
        // Counting is intentionally type-agnostic: a list is already a
        // finite typed collection, so its outer length does not depend on
        // whether its members are numeric, temporal, or nested lists.
        if matches!(statistic, CollectionStatistic::Count) {
            return Ok(Value::integer(
                i64::try_from(values.len()).expect("list length is bounded by parser source"),
            ));
        }
        if values.is_empty() {
            return match statistic {
                CollectionStatistic::Count => unreachable!("count returns before empty handling"),
                CollectionStatistic::Sum => Ok(Value::integer(0_i64)),
                CollectionStatistic::Variance { sample: true }
                | CollectionStatistic::StdDev { sample: true } => Err(self.error(
                    DiagnosticCode::Arity,
                    format!("{name} requires at least two list values"),
                    span,
                )),
                CollectionStatistic::Mean
                | CollectionStatistic::Median
                | CollectionStatistic::Mode
                | CollectionStatistic::Variance { sample: false }
                | CollectionStatistic::StdDev { sample: false } => Err(self.error(
                    DiagnosticCode::Arity,
                    format!("{name} requires a non-empty list"),
                    span,
                )),
            };
        }

        let series = self.statistics_series(&values, span, name)?;
        match statistic {
            CollectionStatistic::Count => unreachable!("count returns before normalization"),
            CollectionStatistic::Sum => match &series.exact_integers {
                Some(integers) => Ok(Value::integer(
                    integers
                        .iter()
                        .fold(BigInt::from(0_i64), |total, value| total + value),
                )),
                None => Decimal::statistics_sum(&series.values)
                    .map(|amount| series.value_from_amount(amount))
                    .map_err(|error| self.math_error(error, span)),
            },
            CollectionStatistic::Mean => Decimal::statistics_mean(&series.values)
                .map(|amount| series.value_from_amount(amount))
                .map_err(|error| self.math_error(error, span)),
            CollectionStatistic::Median => Decimal::statistics_median(&series.values)
                .map(|amount| series.value_from_amount(amount))
                .map_err(|error| self.math_error(error, span)),
            CollectionStatistic::Mode => Ok(self.collection_mode(&series)),
            CollectionStatistic::Variance { sample } => {
                if sample && series.values.len() < 2 {
                    return Err(self.error(
                        DiagnosticCode::Arity,
                        "sample_variance requires at least two list values",
                        span,
                    ));
                }
                Decimal::statistics_variance(&series.values, sample)
                    .map_err(|error| self.math_error(error, span))
                    .and_then(|amount| {
                        series.variance_value(amount).ok_or_else(|| {
                            self.error(
                                DiagnosticCode::InvalidExponent,
                                "variance dimensions exceed the supported range",
                                span,
                            )
                        })
                    })
            }
            CollectionStatistic::StdDev { sample } => {
                if sample && series.values.len() < 2 {
                    return Err(self.error(
                        DiagnosticCode::Arity,
                        "sample_stddev requires at least two list values",
                        span,
                    ));
                }
                Decimal::statistics_stddev(&series.values, sample)
                    .map(|amount| series.value_from_amount(amount))
                    .map_err(|error| self.math_error(error, span))
            }
        }
    }

    fn collection_percentile(
        &self,
        arguments: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        self.expect_arity(&arguments, 2, span, "percentile")?;
        let mut arguments = arguments.into_iter();
        let values = match arguments.next().expect("checked arity") {
            Value::List { values } => values,
            _ => {
                return Err(self.error(
                    DiagnosticCode::InvalidOperation,
                    "percentile expects a list as its first argument",
                    span,
                ));
            }
        };
        let percent = self.require_number(
            arguments.next().expect("checked arity"),
            span,
            "a percentile between 0 and 100",
        )?;
        if percent.is_negative() || percent > Decimal::from(100_i64) {
            return Err(self.error(
                DiagnosticCode::InvalidOperation,
                "percentile must be between 0 and 100 inclusive",
                span,
            ));
        }
        if values.is_empty() {
            return Err(self.error(
                DiagnosticCode::Arity,
                "percentile requires a non-empty list",
                span,
            ));
        }
        let series = self.statistics_series(&values, span, "percentile")?;
        Decimal::statistics_percentile(&series.values, &percent)
            .map(|amount| series.value_from_amount(amount))
            .map_err(|error| self.math_error(error, span))
    }

    fn collection_range(&self, arguments: Vec<Value>, span: Span) -> Result<Value, Diagnostic> {
        const MAX_RANGE_ITEMS: usize = 1_024;

        if !matches!(arguments.len(), 2 | 3) {
            return Err(self.error(
                DiagnosticCode::Arity,
                format!(
                    "range expects two or three arguments; received {}",
                    arguments.len()
                ),
                span,
            ));
        }
        let mut arguments = arguments.into_iter();
        let start = self
            .require_exact_integer(
                arguments.next().expect("checked arity"),
                span,
                "range endpoints must be exact dimensionless integers",
            )?
            .into_bigint();
        let end = self
            .require_exact_integer(
                arguments.next().expect("checked arity"),
                span,
                "range endpoints must be exact dimensionless integers",
            )?
            .into_bigint();
        let step = match arguments.next() {
            Some(value) => self
                .require_exact_integer(
                    value,
                    span,
                    "range step must be a non-zero exact dimensionless integer",
                )?
                .into_bigint(),
            None if start <= end => BigInt::from(1_i64),
            None => BigInt::from(-1_i64),
        };
        let zero = BigInt::from(0_i64);
        if step == zero {
            return Err(self.error(
                DiagnosticCode::InvalidOperation,
                "range step must be non-zero",
                span,
            ));
        }
        if start != end && ((start < end && step < zero) || (start > end && step > zero)) {
            return Err(self.error(
                DiagnosticCode::InvalidOperation,
                "range step must point from the start toward the end",
                span,
            ));
        }

        let ascending = step > zero;
        let mut current = start;
        let mut values = Vec::new();
        loop {
            let in_bounds = if ascending {
                current <= end
            } else {
                current >= end
            };
            if !in_bounds {
                break;
            }
            if values.len() >= MAX_RANGE_ITEMS {
                return Err(self.error(
                    DiagnosticCode::ResourceLimit,
                    format!("range results are limited to {MAX_RANGE_ITEMS} items"),
                    span,
                ));
            }
            values.push(Value::integer(current.clone()));
            current += &step;
        }
        Ok(Value::List { values })
    }

    fn collection_list_argument(
        &self,
        arguments: Vec<Value>,
        span: Span,
        name: &str,
    ) -> Result<Vec<Value>, Diagnostic> {
        self.expect_arity(&arguments, 1, span, name)?;
        match arguments.into_iter().next().expect("checked arity") {
            Value::List { values } => Ok(values),
            _ => Err(self.error(
                DiagnosticCode::InvalidOperation,
                format!("{name} expects one list argument"),
                span,
            )),
        }
    }

    fn statistics_series(
        &self,
        values: &[Value],
        span: Span,
        name: &str,
    ) -> Result<StatisticsSeries, Diagnostic> {
        let first = values.first().expect("statistics callers check emptiness");
        match first {
            Value::Integer { .. } | Value::Number { .. } => {
                let mut amounts = Vec::with_capacity(values.len());
                let mut all_integers = true;
                let mut exact_integers = Vec::with_capacity(values.len());
                for value in values {
                    match value {
                        Value::Integer { value, .. } => {
                            exact_integers.push(value.as_bigint().clone());
                            amounts.push(value.to_decimal());
                        }
                        Value::Number { value, .. } => {
                            all_integers = false;
                            amounts.push(value.clone());
                        }
                        _ => return Err(self.statistics_type_error(name, span)),
                    }
                }
                Ok(StatisticsSeries {
                    values: amounts,
                    kind: StatisticsSeriesKind::Numbers,
                    all_integers,
                    exact_integers: all_integers.then_some(exact_integers),
                })
            }
            Value::Quantity { quantity } if is_statistics_quantity(quantity) => {
                let dimension = quantity.dimension.clone();
                let semantic_dimension = quantity.semantic_dimension.clone();
                let display_unit = quantity.display_unit.clone();
                let mut amounts = Vec::with_capacity(values.len());
                for value in values {
                    let Value::Quantity { quantity } = value else {
                        return Err(self.statistics_type_error(name, span));
                    };
                    if !is_statistics_quantity(quantity) {
                        return Err(self.affine_error(span));
                    }
                    if quantity.dimension != dimension
                        || quantity.semantic_dimension != semantic_dimension
                    {
                        return Err(self.error(
                            DiagnosticCode::DimensionMismatch,
                            format!(
                                "{name} requires quantities with matching dimensions and unit kinds"
                            ),
                            span,
                        ));
                    }
                    amounts.push(quantity.amount.clone());
                }
                Ok(StatisticsSeries {
                    values: amounts,
                    kind: StatisticsSeriesKind::Quantity {
                        dimension,
                        semantic_dimension,
                        display_unit,
                    },
                    all_integers: false,
                    exact_integers: None,
                })
            }
            Value::Quantity { .. } => Err(self.affine_error(span)),
            _ => Err(self.statistics_type_error(name, span)),
        }
    }

    fn statistics_type_error(&self, name: &str, span: Span) -> Diagnostic {
        self.error(
            DiagnosticCode::InvalidOperation,
            format!(
                "{name} requires a flat list of numbers or compatible non-affine linear quantities"
            ),
            span,
        )
    }

    fn collection_mode(&self, series: &StatisticsSeries) -> Value {
        if let Some(integers) = &series.exact_integers {
            let mut counts = BTreeMap::<BigInt, usize>::new();
            for value in integers {
                *counts.entry(value.clone()).or_default() += 1;
            }
            let highest = counts.values().copied().max().unwrap_or(0);
            if highest <= 1 {
                return Value::List { values: Vec::new() };
            }
            return Value::List {
                values: counts
                    .into_iter()
                    .filter_map(|(value, count)| {
                        (count == highest).then_some(Value::integer(value))
                    })
                    .collect(),
            };
        }
        let mut values = series.values.clone();
        values.sort();
        let mut best_count = 0_usize;
        let mut modes = Vec::new();
        let mut start = 0_usize;
        while start < values.len() {
            let mut end = start + 1;
            while end < values.len() && values[end] == values[start] {
                end += 1;
            }
            let count = end - start;
            if count > best_count {
                best_count = count;
                modes.clear();
                modes.push(values[start].clone());
            } else if count == best_count {
                modes.push(values[start].clone());
            }
            start = end;
        }
        if best_count <= 1 {
            return Value::List { values: Vec::new() };
        }
        Value::List {
            values: modes
                .into_iter()
                .map(|amount| series.value_from_amount(amount))
                .collect(),
        }
    }

    fn compare_values(
        &self,
        left: &Value,
        right: &Value,
        span: Span,
    ) -> Result<std::cmp::Ordering, Diagnostic> {
        match (left, right) {
            (Value::Number { value: left, .. }, Value::Number { value: right, .. })
            | (Value::Percent { value: left, .. }, Value::Percent { value: right, .. }) => {
                Ok(left.cmp(right))
            }
            (Value::Integer { value: left, .. }, Value::Integer { value: right, .. }) => {
                Ok(left.cmp(right))
            }
            (Value::Integer { value: left, .. }, Value::Number { value: right, .. }) => {
                Ok(left.to_decimal().cmp(right))
            }
            (Value::Number { value: left, .. }, Value::Integer { value: right, .. }) => {
                Ok(left.cmp(&right.to_decimal()))
            }
            (Value::Quantity { quantity: left }, Value::Quantity { quantity: right })
                if left.dimension == right.dimension
                    && left.semantic_dimension == right.semantic_dimension =>
            {
                Ok(left.amount.cmp(&right.amount))
            }
            (
                Value::LogRatio {
                    value: left,
                    scale: left_scale,
                    log_unit: left_log_unit,
                    ..
                },
                Value::LogRatio {
                    value: right,
                    scale: right_scale,
                    log_unit: right_log_unit,
                    ..
                },
            ) => {
                let right = self.convert_log_ratio(
                    right.clone(),
                    *right_scale,
                    right_log_unit.clone(),
                    *left_scale,
                    left_log_unit.clone(),
                    span,
                )?;
                let Value::LogRatio { value: right, .. } = right else {
                    unreachable!("log conversion always returns a log value");
                };
                Ok(left.cmp(&right))
            }
            _ => Err(self.error(
                DiagnosticCode::InvalidOperation,
                "min and max require values of the same type and dimension",
                span,
            )),
        }
    }

    fn expect_arity(
        &self,
        values: &[Value],
        expected: usize,
        span: Span,
        name: &str,
    ) -> Result<(), Diagnostic> {
        if values.len() == expected {
            return Ok(());
        }
        Err(self.error(
            DiagnosticCode::Arity,
            format!(
                "{name} expects {expected} argument(s); received {}",
                values.len()
            ),
            span,
        ))
    }

    fn require_number(
        &self,
        value: Value,
        span: Span,
        description: &str,
    ) -> Result<Decimal, Diagnostic> {
        match value {
            Value::Number { value, .. } => Ok(value),
            Value::Integer { value, .. } => Ok(value.to_decimal()),
            _ => Err(self.error(
                DiagnosticCode::InvalidOperation,
                format!("expected {description}"),
                span,
            )),
        }
    }

    fn require_number_with_exact_math(
        &self,
        value: Value,
        span: Span,
        description: &str,
    ) -> Result<(Decimal, ExactMath), Diagnostic> {
        match value {
            Value::Number {
                value, exact_math, ..
            } => Ok((value, exact_math)),
            Value::Integer { value, .. } => Ok((value.to_decimal(), ExactMath::None)),
            _ => Err(self.error(
                DiagnosticCode::InvalidOperation,
                format!("expected {description}"),
                span,
            )),
        }
    }

    fn require_dimensionless_ratio(
        &self,
        value: Value,
        span: Span,
        description: &str,
    ) -> Result<Decimal, Diagnostic> {
        match value {
            Value::Number { value, .. } => Ok(value),
            Value::Integer { value, .. } => Ok(value.to_decimal()),
            Value::Quantity { quantity } if quantity.is_plain_dimensionless_ratio() => {
                Ok(quantity.amount)
            }
            _ => Err(self.error(
                DiagnosticCode::InvalidOperation,
                format!("expected {description}"),
                span,
            )),
        }
    }

    fn require_text(
        &self,
        value: Value,
        span: Span,
        description: &str,
    ) -> Result<String, Diagnostic> {
        match value {
            Value::Text { value } => Ok(value),
            _ => Err(self.error(
                DiagnosticCode::InvalidOperation,
                format!("expected {description}"),
                span,
            )),
        }
    }

    fn require_log_ratio(
        &self,
        value: Value,
        span: Span,
    ) -> Result<(Decimal, LogarithmicScale, LogarithmicUnitDisplay), Diagnostic> {
        match value {
            Value::LogRatio {
                value,
                scale,
                log_unit,
                ..
            } => Ok((value, scale, log_unit)),
            _ => Err(self.error(
                DiagnosticCode::InvalidOperation,
                "expected a logarithmic ratio value",
                span,
            )),
        }
    }

    fn error(&self, code: DiagnosticCode, message: impl Into<String>, span: Span) -> Diagnostic {
        Diagnostic::new(code, message, span)
    }

    fn division_by_zero(&self, span: Span) -> Diagnostic {
        self.error(
            DiagnosticCode::DivisionByZero,
            "division by zero is undefined; use a non-zero divisor",
            span,
        )
    }

    fn temporal_error(&self, error: TemporalError, span: Span) -> Diagnostic {
        let code = match &error {
            TemporalError::UnknownTimeZone { .. } => DiagnosticCode::UnknownTimeZone,
            TemporalError::AmbiguousTimeZone { .. } => DiagnosticCode::AmbiguousTimeZone,
            _ => DiagnosticCode::InvalidOperation,
        };
        self.error(code, error.to_string(), span)
    }

    fn math_error(&self, error: DecimalMathError, span: Span) -> Diagnostic {
        if matches!(error, DecimalMathError::DivisionByZero) {
            return self.division_by_zero(span);
        }
        let code = match error {
            DecimalMathError::ConvergenceLimit | DecimalMathError::ExponentOutOfRange => {
                DiagnosticCode::ResourceLimit
            }
            _ => DiagnosticCode::InvalidOperation,
        };
        let message = match error {
            DecimalMathError::NegativeSquareRoot => {
                "domain error: square root requires a non-negative value"
            }
            DecimalMathError::LogarithmDomain => {
                "domain error: logarithm requires a positive value"
            }
            DecimalMathError::LogarithmBaseDomain => {
                "domain error: logarithm base must be positive and not equal to one"
            }
            DecimalMathError::PowerDomain => "domain error: real powers require a positive base",
            DecimalMathError::RootDegree => {
                "domain error: root degree must be a supported positive integer"
            }
            DecimalMathError::NegativeEvenRoot => {
                "domain error: even roots require a non-negative value"
            }
            DecimalMathError::TrigonometricDomain => {
                "domain error: inverse trigonometric input must be between -1 and 1"
            }
            DecimalMathError::TangentPole => "tangent is undefined at this angle",
            DecimalMathError::ExponentOutOfRange => {
                "decimal exponent exceeds the deterministic math limit"
            }
            DecimalMathError::InvalidContext => "invalid decimal math context",
            DecimalMathError::ConvergenceLimit => {
                "decimal operation did not converge within its deterministic limit"
            }
            DecimalMathError::DivisionByZero => unreachable!("handled before selecting a message"),
        };
        self.error(code, message, span)
    }

    fn affine_error(&self, span: Span) -> Diagnostic {
        self.error(
            DiagnosticCode::AffineUnitOperation,
            "affine temperatures such as °C and °F may be converted or added/subtracted as intervals, but cannot be multiplied, divided, or exponentiated",
            span,
        )
    }
}

#[derive(Clone, Copy)]
enum TrigKind {
    Sin,
    Cos,
    Tan,
}

#[derive(Clone, Copy)]
enum CalendarUnit {
    Day,
    Week,
    Month,
    Year,
}

fn calendar_period_unit(spelling: &str) -> Option<CalendarUnit> {
    match spelling.to_ascii_lowercase().as_str() {
        "d" | "day" | "days" => Some(CalendarUnit::Day),
        "wk" | "week" | "weeks" => Some(CalendarUnit::Week),
        "month" | "months" => Some(CalendarUnit::Month),
        "year" | "years" => Some(CalendarUnit::Year),
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum ReciprocalTrigKind {
    Sec,
    Csc,
    Cot,
}

#[derive(Clone, Copy)]
enum InverseTrigKind {
    Asin,
    Acos,
    Atan,
}

#[derive(Clone, Copy)]
enum BitwiseOperator {
    And,
    Xor,
    Or,
}

fn scale_exact_pi(exact_math: ExactMath, numerator: i64, denominator: i64) -> ExactMath {
    exact_math
        .scale_pi_multiple(numerator, denominator)
        .unwrap_or(ExactMath::None)
}

fn add_exact_pi(left: ExactMath, right: ExactMath, subtract: bool) -> ExactMath {
    let right = if subtract {
        scale_exact_pi(right, -1, 1)
    } else {
        right
    };
    left.add_pi_multiple(right).unwrap_or(ExactMath::None)
}

fn scale_exact_by_number(exact_math: ExactMath, scalar: &Decimal) -> Option<ExactMath> {
    let (numerator, denominator) = decimal_i64_ratio(scalar)?;
    exact_math.scale_pi_multiple(numerator, denominator)
}

fn divide_exact_by_number(exact_math: ExactMath, divisor: &Decimal) -> ExactMath {
    let Some((numerator, denominator)) = decimal_i64_ratio(divisor) else {
        return ExactMath::None;
    };
    if numerator == 0 {
        return ExactMath::None;
    }
    scale_exact_pi(exact_math, denominator, numerator)
}

/// Convert ordinary finite Decimal notation into the bounded rational form
/// used by exact π provenance. Scientific notation and coefficients beyond
/// `i64` deliberately fall back to ordinary deterministic Decimal math.
fn decimal_i64_ratio(value: &Decimal) -> Option<(i64, i64)> {
    let canonical = value.canonical();
    if canonical.contains('e') {
        return None;
    }
    let (sign, magnitude) = canonical
        .strip_prefix('-')
        .map_or(("", canonical.as_str()), |magnitude| ("-", magnitude));
    let (whole, fraction) = magnitude.split_once('.').unwrap_or((magnitude, ""));
    let denominator = 10_i64.checked_pow(u32::try_from(fraction.len()).ok()?)?;
    let numerator = format!("{sign}{whole}{fraction}").parse::<i64>().ok()?;
    Some((numerator, denominator))
}

fn root_dimension(dimension: &Dimension, degree: i32) -> Option<Dimension> {
    let divide = |exponent: i8| {
        let exponent = i32::from(exponent);
        (exponent % degree == 0).then_some((exponent / degree) as i8)
    };
    Some(Dimension::full(
        divide(dimension.length)?,
        divide(dimension.mass)?,
        divide(dimension.time)?,
        divide(dimension.electric_current)?,
        divide(dimension.temperature)?,
        divide(dimension.amount_of_substance)?,
        divide(dimension.luminous_intensity)?,
        divide(dimension.data)?,
    ))
}

fn root_semantic_dimension(
    dimension: &SemanticDimension,
    degree: i32,
) -> Option<SemanticDimension> {
    let divide = |exponent: i8| {
        let exponent = i32::from(exponent);
        (exponent % degree == 0).then_some((exponent / degree) as i8)
    };
    Some(SemanticDimension {
        plane_angle: divide(dimension.plane_angle)?,
        solid_angle: divide(dimension.solid_angle)?,
    })
}

fn special_trigonometric(
    kind: TrigKind,
    exact_math: ExactMath,
) -> Option<Result<Decimal, DecimalMathError>> {
    let (numerator, denominator) = exact_math.as_pi_multiple()?;
    let numerator = i128::from(numerator);
    let denominator = i128::from(denominator);

    match kind {
        TrigKind::Sin | TrigKind::Cos => {
            let doubled = numerator.checked_mul(2)?;
            if doubled % denominator == 0 {
                let quadrant = (doubled / denominator).rem_euclid(4);
                let value = match (kind, quadrant) {
                    (TrigKind::Sin, 0 | 2) | (TrigKind::Cos, 1 | 3) => Decimal::zero(),
                    (TrigKind::Sin, 1) | (TrigKind::Cos, 0) => Decimal::one(),
                    (TrigKind::Sin, 3) | (TrigKind::Cos, 2) => Decimal::one().neg(),
                    _ => unreachable!("quadrants are reduced modulo four"),
                };
                return Some(Ok(value));
            }

            // The other rational values at exact sixth turns are ±1/2.
            // Keep them exact so reciprocal forms such as sec(60 deg) and
            // cosec(30 deg) do not inherit a rounded transcendental residue.
            let sixths = numerator.checked_mul(6)?;
            if sixths % denominator != 0 {
                return None;
            }
            let sixth_turn = (sixths / denominator).rem_euclid(12);
            let half = Decimal::ratio(1, 2).expect("one half is representable");
            let value = match (kind, sixth_turn) {
                (TrigKind::Sin, 1 | 5) => half,
                (TrigKind::Sin, 7 | 11) => half.neg(),
                (TrigKind::Cos, 2 | 10) => half,
                (TrigKind::Cos, 4 | 8) => half.neg(),
                _ => return None,
            };
            Some(Ok(value))
        }
        TrigKind::Tan => {
            let quadrupled = numerator.checked_mul(4)?;
            if quadrupled % denominator != 0 {
                return None;
            }
            let eighth_turn = (quadrupled / denominator).rem_euclid(4);
            let value = match eighth_turn {
                0 => Ok(Decimal::zero()),
                1 => Ok(Decimal::one()),
                2 => Err(DecimalMathError::TangentPole),
                3 => Ok(Decimal::one().neg()),
                _ => unreachable!("eighth turns are reduced modulo four"),
            };
            Some(value)
        }
    }
}

fn inverse_trig_exact_math(kind: InverseTrigKind, value: &Decimal) -> ExactMath {
    let one = Decimal::one();
    let negative_one = one.neg();
    let two = Decimal::from(2_i64);
    let sqrt_half = two.sqrt_result().ok().and_then(|root| root.div(&two));
    match kind {
        InverseTrigKind::Asin if value == &one => {
            ExactMath::pi_multiple(1, 2).expect("one half pi is representable")
        }
        InverseTrigKind::Asin if value == &negative_one => {
            ExactMath::pi_multiple(-1, 2).expect("negative one half pi is representable")
        }
        InverseTrigKind::Acos if value == &negative_one => {
            ExactMath::pi_multiple(1, 1).expect("one pi is representable")
        }
        InverseTrigKind::Acos if value.is_zero() => {
            ExactMath::pi_multiple(1, 2).expect("one half pi is representable")
        }
        InverseTrigKind::Acos if sqrt_half.as_ref() == Some(value) => {
            ExactMath::pi_multiple(1, 4).expect("one quarter pi is representable")
        }
        InverseTrigKind::Acos if sqrt_half.as_ref().is_some_and(|root| value == &root.neg()) => {
            ExactMath::pi_multiple(3, 4).expect("three quarters pi is representable")
        }
        InverseTrigKind::Asin if sqrt_half.as_ref() == Some(value) => {
            ExactMath::pi_multiple(1, 4).expect("one quarter pi is representable")
        }
        InverseTrigKind::Asin if sqrt_half.as_ref().is_some_and(|root| value == &root.neg()) => {
            ExactMath::pi_multiple(-1, 4).expect("negative one quarter pi is representable")
        }
        InverseTrigKind::Atan if value == &one => {
            ExactMath::pi_multiple(1, 4).expect("one quarter pi is representable")
        }
        InverseTrigKind::Atan if value == &negative_one => {
            ExactMath::pi_multiple(-1, 4).expect("negative one quarter pi is representable")
        }
        _ => ExactMath::None,
    }
}

fn direct_unit_expression(expression: &Expr) -> Option<(&Expr, &UnitExpr)> {
    match &expression.kind {
        ExprKind::Unit { value, unit } => Some((value, unit)),
        ExprKind::Group(inner) => direct_unit_expression(inner),
        _ => None,
    }
}

fn standalone_unit_atom(expression: &UnitExpr) -> Option<&str> {
    match expression {
        UnitExpr::Atom { spelling, .. } => Some(spelling),
        UnitExpr::Group { expression, .. } => standalone_unit_atom(expression),
        UnitExpr::Product { .. } | UnitExpr::Quotient { .. } | UnitExpr::Power { .. } => None,
    }
}

fn is_temperature_quantity(value: &Value) -> bool {
    value.as_quantity().is_some_and(|quantity| {
        is_temperature_dimensions(&quantity.dimension, &quantity.semantic_dimension)
    })
}

fn is_temperature_dimensions(
    dimension: &Dimension,
    semantic_dimension: &SemanticDimension,
) -> bool {
    *dimension == Dimension::full(0, 0, 0, 0, 1, 0, 0, 0) && semantic_dimension.is_empty()
}

/// Collection statistics intentionally operate only on linear quantities.
/// An affine display unit would turn an average or variance into a hidden
/// temperature-origin operation, while logarithmic units are represented by
/// a different Value variant and therefore never reach this check.
fn is_statistics_quantity(quantity: &Quantity) -> bool {
    !quantity.has_affine_display_unit()
        && quantity.display_unit.as_ref().is_none_or(Unit::is_linear)
}

fn temperature_interval_amount(quantity: &Quantity) -> Decimal {
    match &quantity.display_unit {
        Some(unit) => unit
            .value_from_base(&quantity.amount)
            .expect("static unit factor is nonzero")
            .mul(unit.factor()),
        None => quantity.amount.clone(),
    }
}

fn log_scale_to_bels(scale: LogarithmicScale) -> Decimal {
    match scale {
        LogarithmicScale::Bel => Decimal::one(),
        LogarithmicScale::Decibel => Decimal::parse("0.1").expect("static decimal"),
        LogarithmicScale::Neper => unreachable!("nepers are not power-level units"),
    }
}

fn percent_fraction(value: &Decimal) -> Decimal {
    value
        .div(&Decimal::from(100_i64))
        .expect("nonzero constant")
}

fn is_temporal_value(value: &Value) -> bool {
    matches!(
        value,
        Value::Date { .. } | Value::DateTime { .. } | Value::Duration { .. }
    )
}

fn kind_name(value: &Value) -> &'static str {
    match value {
        Value::Text { .. } => "text",
        Value::Number { .. } => "a number",
        Value::Integer { .. } => "an integer",
        Value::Percent { .. } => "a percentage",
        Value::Quantity { .. } => "a quantity",
        Value::LogRatio { .. } => "a logarithmic ratio",
        Value::Date { .. } => "a date",
        Value::DateTime { .. } => "a date/time",
        Value::Duration { .. } => "a duration",
        Value::List { .. } => "a list",
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        DateTimeValue, Decimal, DiagnosticCode, Engine, EvaluationContext, EvaluationResult,
        EvaluationSettings, NaturalLanguageConfidence, NaturalLanguageRule,
        NaturalLanguageTemplate, Span, TYPED_VALUE_VERSION, TemporalContext, Value,
    };

    fn evaluate(source: &str) -> Value {
        let output = Engine::new().evaluate(source, &EvaluationContext::default());
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        output.value.unwrap()
    }

    #[test]
    fn arithmetic_aliases_and_bases_are_deterministic() {
        assert_eq!(evaluate("0x10 plus 0b10 times 3").canonical(), "22");
        assert_eq!(evaluate("2 ^ 3 ^ 2").canonical(), "512");
        assert_eq!(evaluate("17 mod 5").canonical(), "2");
        let unsupported_x = Engine::new().evaluate("0 x 10", &EvaluationContext::default());
        assert_eq!(
            unsupported_x.diagnostics[0].code,
            DiagnosticCode::UnexpectedToken
        );
    }

    #[test]
    fn grouped_thousands_literals_evaluate_with_the_documented_separator_rule() {
        assert_eq!(evaluate("1,000 + 2").canonical(), "1002");
        assert_eq!(evaluate("max(1,000, 200)").canonical(), "1000");

        // With no space, each complete three-digit group belongs to one
        // literal. A visible argument separator therefore needs whitespace.
        let unspaced = Engine::new().evaluate("max(1,000,200)", &EvaluationContext::default());
        assert_eq!(unspaced.diagnostics[0].code, DiagnosticCode::Arity);
        assert!(
            unspaced.diagnostics[0]
                .message
                .contains("at least two values")
        );
    }

    #[test]
    fn diagnostics_offer_bounded_selectable_recovery_candidates() {
        let engine = Engine::new();

        let unit = engine.evaluate("1 milimeter to m", &EvaluationContext::default());
        let unit_diagnostic = &unit.diagnostics[0];
        assert!(matches!(
            unit_diagnostic.code,
            DiagnosticCode::UnknownUnit | DiagnosticCode::UnexpectedToken
        ));
        assert_eq!(unit_diagnostic.span, Span::new(2, 11));
        assert!(
            unit_diagnostic
                .suggestions
                .iter()
                .any(|suggestion| suggestion.canonical_source == "1 millimeter to m")
        );

        let function = engine.evaluate("sqrtt(9)", &EvaluationContext::default());
        let function_diagnostic = &function.diagnostics[0];
        assert_eq!(function_diagnostic.code, DiagnosticCode::UnknownIdentifier);
        assert!(
            function_diagnostic
                .suggestions
                .iter()
                .any(|suggestion| suggestion.canonical_source == "sqrt(9)")
        );

        let variables = EvaluationContext::default().with_variable("total", Value::number(4));
        let variable = engine.evaluate("totla + 1", &variables);
        assert_eq!(
            variable.diagnostics[0].code,
            DiagnosticCode::UnknownIdentifier
        );
        assert!(
            variable.diagnostics[0]
                .suggestions
                .iter()
                .any(|suggestion| suggestion.canonical_source == "total + 1")
        );

        let invalid_x = engine.evaluate("0 x 10", &EvaluationContext::default());
        let x_suggestions = &invalid_x.diagnostics[0].suggestions;
        assert_eq!(x_suggestions.len(), 2);
        assert_eq!(x_suggestions[0].canonical_source, "0 * 10");
        assert_eq!(x_suggestions[1].canonical_source, "0x10");

        let closing = engine.evaluate("1 + 2)", &EvaluationContext::default());
        assert!(
            closing.diagnostics[0]
                .suggestions
                .iter()
                .any(|suggestion| suggestion.canonical_source == "1 + 2")
        );
    }

    #[test]
    fn diagnostics_suggest_explicit_temperatures_and_places_without_guessing() {
        let engine = Engine::new();
        let temporal = EvaluationContext::default()
            .with_temporal_context(TemporalContext::from_unix_seconds(0, "UTC").unwrap());

        let ambiguous_place = engine.evaluate("time in IST", &temporal);
        assert_eq!(
            ambiguous_place.diagnostics[0].code,
            DiagnosticCode::AmbiguousTimeZone
        );
        assert_eq!(
            ambiguous_place.diagnostics[0]
                .suggestions
                .iter()
                .map(|suggestion| suggestion.canonical_source.as_str())
                .collect::<Vec<_>>(),
            vec![
                "time in Asia/Kolkata",
                "time in Asia/Jerusalem",
                "time in Europe/Dublin",
            ]
        );

        assert_eq!(
            super::temperature_suggestions("1 C to F")[0].canonical_source,
            "1 °C to °F"
        );
    }

    #[test]
    fn key_calculator_rule_errors_explain_the_required_constraint() {
        let engine = Engine::new();

        let dimension = engine.evaluate("1 m to s", &EvaluationContext::default());
        assert_eq!(
            dimension.diagnostics[0].code,
            DiagnosticCode::DimensionMismatch
        );
        assert!(
            dimension.diagnostics[0]
                .message
                .contains("different dimensions")
        );

        let affine = engine.evaluate("1 °C * 2", &EvaluationContext::default());
        assert_eq!(
            affine.diagnostics[0].code,
            DiagnosticCode::AffineUnitOperation
        );
        assert!(affine.diagnostics[0].message.contains("added/subtracted"));

        let logarithmic = engine.evaluate("1 dB * 2", &EvaluationContext::default());
        assert_eq!(
            logarithmic.diagnostics[0].code,
            DiagnosticCode::InvalidOperation
        );
        assert!(
            logarithmic.diagnostics[0]
                .message
                .contains("logarithmic values")
        );

        let programmer = engine.evaluate("1.5 bitwise and 1", &EvaluationContext::default());
        assert_eq!(
            programmer.diagnostics[0].code,
            DiagnosticCode::InvalidOperation
        );
        assert!(
            programmer.diagnostics[0]
                .message
                .contains("exact whole integers")
        );

        let division = engine.evaluate("1 / 0", &EvaluationContext::default());
        assert_eq!(division.diagnostics[0].code, DiagnosticCode::DivisionByZero);
        assert!(division.diagnostics[0].message.contains("non-zero divisor"));

        let arity = engine.evaluate("sqrt()", &EvaluationContext::default());
        assert_eq!(arity.diagnostics[0].code, DiagnosticCode::Arity);
        assert!(arity.diagnostics[0].message.contains("received 0"));
    }

    #[test]
    fn natural_language_v3_proximity_and_semantic_forms_are_transparent() {
        let engine = Engine::new();
        for (source, expected, normalized, template) in [
            (
                "Hello teammate, calculate 2 plus 2, thanks!",
                "4",
                "2 + 2",
                NaturalLanguageTemplate::Convert,
            ),
            (
                "could you please tell me what is the convertion for 1 kg into g?",
                "1000 g",
                "1 kg to g",
                NaturalLanguageTemplate::ConversionQuestion,
            ),
            (
                "what is the square root of 81?",
                "9",
                "sqrt(81)",
                NaturalLanguageTemplate::SemanticFunction,
            ),
            (
                "subtract 5 from 20",
                "15",
                "(20) - (5)",
                NaturalLanguageTemplate::SemanticArithmetic,
            ),
            (
                "increase 100 by 5%",
                "105",
                "(5%) on (100)",
                NaturalLanguageTemplate::SemanticPercentage,
            ),
            (
                "show 255 in hexadecimal",
                "0xff",
                "(255) in hex",
                NaturalLanguageTemplate::SemanticDisplay,
            ),
            (
                "bitwise xor of 6 and 3",
                "5",
                "(6) xor (3)",
                NaturalLanguageTemplate::SemanticProgrammer,
            ),
            (
                "sine of 90 deg",
                "1",
                "sin(90 deg)",
                NaturalLanguageTemplate::SemanticFunction,
            ),
            (
                "log base 2 of 8",
                "3",
                "log(8, 2)",
                NaturalLanguageTemplate::SemanticFunction,
            ),
        ] {
            let result = engine.evaluate(source, &EvaluationContext::default());
            assert!(result.is_ok(), "{source}: {:?}", result.diagnostics);
            assert_eq!(result.value.unwrap().as_display(), expected, "{source}");
            let interpretation = result.input_interpretation.unwrap();
            assert_eq!(interpretation.normalized_source, normalized, "{source}");
            assert_eq!(interpretation.template, template, "{source}");
        }

        let tolerant = engine.evaluate(
            "Hello teammate, calculate 2 plus 2, thanks!",
            &EvaluationContext::default(),
        );
        let interpretation = tolerant.input_interpretation.unwrap();
        assert_eq!(interpretation.confidence, NaturalLanguageConfidence::High);
        assert_eq!(
            interpretation.ignored_preamble.unwrap().text,
            "Hello teammate, "
        );
        assert_eq!(interpretation.ignored_suffix.unwrap().text, ", thanks!");

        let corrected = engine.evaluate(
            "what is the convertion for 1 kg into g?",
            &EvaluationContext::default(),
        );
        assert!(corrected.is_ok(), "{:?}", corrected.diagnostics);
        let correction = &corrected.input_interpretation.unwrap().corrections[0];
        assert_eq!(correction.original, "convertion");
        assert_eq!(correction.replacement, "conversion");

        let temporal_context = TemporalContext::from_unix_seconds(0, "UTC").unwrap();
        let temporal = EvaluationContext::default().with_temporal_context(temporal_context);
        let relative_date = engine.evaluate("what date is 2 days from today", &temporal);
        assert!(relative_date.is_ok(), "{:?}", relative_date.diagnostics);
        assert_eq!(relative_date.value.unwrap().as_display(), "1970-01-03");
        let interpretation = relative_date.input_interpretation.unwrap();
        assert_eq!(
            interpretation.template,
            NaturalLanguageTemplate::SemanticTemporal
        );
        assert_eq!(interpretation.normalized_source, "today + 2 days");

        let relative_time = engine.evaluate("calculate 20 hours from now", &temporal);
        assert!(relative_time.is_ok(), "{:?}", relative_time.diagnostics);
        assert_eq!(
            relative_time
                .input_interpretation
                .unwrap()
                .normalized_source,
            "now + 20 hours"
        );

        let program = engine.evaluate(
            "v = calculate 2 plus 2\nwhat is v times 3?",
            &EvaluationContext::default(),
        );
        assert!(program.is_ok(), "{:?}", program.diagnostics);
        assert_eq!(program.value.unwrap().canonical(), "12");
        assert_eq!(program.input_interpretations.len(), 2);
        assert!(program.input_interpretation.is_none());

        let colon_program = engine.evaluate(
            "v: calculate 2 plus 2\nwhat is v times 3?",
            &EvaluationContext::default(),
        );
        assert!(colon_program.is_ok(), "{:?}", colon_program.diagnostics);
        assert_eq!(colon_program.value.unwrap().canonical(), "12");
        assert_eq!(colon_program.input_interpretations.len(), 2);

        let composed_question = engine.evaluate(
            "what is 2 + square root of 9",
            &EvaluationContext::default(),
        );
        assert!(
            composed_question.is_ok(),
            "{:?}",
            composed_question.diagnostics
        );
        assert_eq!(composed_question.value.unwrap().canonical(), "5");

        for source in ["calculate 2 mystery plus 2", "what is one plus two?"] {
            let rejected = engine.evaluate(source, &EvaluationContext::default());
            assert!(!rejected.is_ok(), "{source}");
        }
    }

    #[test]
    fn exact_integers_power_programmer_operations_and_radix_formats() {
        let bitwise = evaluate("0xff & 0b1010 in hex");
        assert_eq!(bitwise.canonical(), "10");
        assert_eq!(bitwise.as_display(), "0xa");
        assert_eq!(evaluate("1 << 12").canonical(), "4096");
        assert_eq!(evaluate("256 >> 4").canonical(), "16");
        assert_eq!(evaluate("0b1010 xor 0b1100").as_display(), "6");
        assert_eq!(evaluate("0b1010 | 0b0101 in bin").as_display(), "0b1111");
        assert_eq!(evaluate("255 in bin").as_display(), "0b11111111");
        assert_eq!(evaluate("0o1435343 in hex").as_display(), "0x63ae3");

        let large = evaluate("0x123456789abcdef123456789abcdef in hex");
        assert_eq!(large.as_display(), "0x123456789abcdef123456789abcdef");
        assert!(matches!(large, Value::Integer { .. }));
    }

    #[test]
    fn integer_scales_and_scientific_display_preserve_canonical_values() {
        let scaled = evaluate("2k + 3M");
        assert_eq!(scaled.canonical(), "3002000");
        assert!(matches!(scaled, Value::Integer { .. }));
        assert_eq!(evaluate("2 million").canonical(), "2000000");
        assert_eq!(evaluate("1 billion").canonical(), "1000000000");

        let scientific = evaluate("5300 in sci");
        assert_eq!(scientific.canonical(), "5300");
        assert_eq!(scientific.as_display(), "5.3e3");
        assert_eq!(evaluate("255 in dec").as_display(), "255");
    }

    #[test]
    fn programmer_operations_have_bounded_exact_integer_inputs() {
        let engine = Engine::new();
        for source in ["3.5 & 1", "1 m << 2", "-1 | 1", "1 >> -1"] {
            let result = engine.evaluate(source, &EvaluationContext::default());
            assert_eq!(
                result.diagnostics[0].code,
                DiagnosticCode::InvalidOperation,
                "{source}"
            );
        }

        let huge_shift = engine.evaluate("1 << 1000001", &EvaluationContext::default());
        assert_eq!(
            huge_shift.diagnostics[0].code,
            DiagnosticCode::ResourceLimit
        );

        let formatted_fraction = engine.evaluate("3.5 in hex", &EvaluationContext::default());
        assert_eq!(
            formatted_fraction.diagnostics[0].code,
            DiagnosticCode::InvalidOperation
        );
    }

    #[test]
    fn exact_integer_compatibility_extends_to_context_variables_and_factorials() {
        let context = EvaluationContext::default().with_variable("value", Value::number(2_i64));
        let shifted = Engine::new().evaluate("value << 4", &context);
        assert!(shifted.is_ok(), "{:?}", shifted.diagnostics);
        assert_eq!(shifted.value.unwrap().canonical(), "32");

        let factorial = evaluate("fact(50)");
        assert!(matches!(factorial, Value::Integer { .. }));
        assert_eq!(
            factorial.canonical(),
            "30414093201713378043612608166064768844377641568960512000000000000"
        );
    }

    #[test]
    fn percent_forms_are_explicit() {
        assert_eq!(evaluate("10% of 200").canonical(), "20");
        assert_eq!(evaluate("200 - 10%").canonical(), "180");
        assert_eq!(evaluate("10% on 200").canonical(), "220");
        assert_eq!(evaluate("10% off 200").canonical(), "180");
        assert_eq!(evaluate("10% + 20%").canonical(), "30%");
    }

    #[test]
    fn natural_language_questions_normalize_transparently_into_strict_expressions() {
        let engine = Engine::new();
        for (source, display, template, normalized_source) in [
            (
                "how much is 1 pound in kg ?",
                "0.45359237 kg",
                NaturalLanguageTemplate::HowMuchIs,
                "1 pound in kg",
            ),
            (
                "\r\n  what is the conversion for 1 kg to g?\r\n\r\n",
                "1000 g",
                NaturalLanguageTemplate::ConversionQuestion,
                "1 kg to g",
            ),
            (
                "Could you convert 1 kg into g?",
                "1000 g",
                NaturalLanguageTemplate::Convert,
                "1 kg to g",
            ),
            (
                "how many kg are 1 pound?",
                "0.45359237 kg",
                NaturalLanguageTemplate::HowManyTargetIsQuantity,
                "1 pound in kg",
            ),
            (
                "how many kg are in 1 pound?",
                "0.45359237 kg",
                NaturalLanguageTemplate::HowManyTargetIsQuantity,
                "1 pound in kg",
            ),
            (
                "1 kg to g?",
                "1000 g",
                NaturalLanguageTemplate::ExpressionQuestion,
                "1 kg to g",
            ),
            (
                "What is 25% of 80?",
                "20",
                NaturalLanguageTemplate::WhatIs,
                "25% of 80",
            ),
        ] {
            let result = engine.evaluate(source, &EvaluationContext::default());
            assert!(result.is_ok(), "{source}: {:?}", result.diagnostics);
            assert_eq!(result.value.unwrap().as_display(), display, "{source}");
            let interpretation = result
                .input_interpretation
                .expect("question interpretation");
            assert_eq!(interpretation.template, template, "{source}");
            assert_eq!(
                interpretation.normalized_source, normalized_source,
                "{source}"
            );
        }

        let courteous = engine.evaluate(
            "tell me how much is 1 pound in kg",
            &EvaluationContext::default(),
        );
        assert!(courteous.is_ok(), "{:?}", courteous.diagnostics);
        assert_eq!(courteous.value.unwrap().as_display(), "0.45359237 kg");
        let interpretation = courteous.input_interpretation.unwrap();
        assert_eq!(interpretation.template, NaturalLanguageTemplate::HowMuchIs);
        assert_eq!(
            interpretation.rules,
            vec![
                NaturalLanguageRule::CourtesyPrefix,
                NaturalLanguageRule::QuestionHowMuchIs,
            ]
        );

        let source = "how much is 1 pound in madeupunit?";
        let unknown = engine.evaluate(source, &EvaluationContext::default());
        assert_eq!(unknown.diagnostics[0].code, DiagnosticCode::UnknownUnit);
        let expected_start = source.find("madeupunit").unwrap();
        assert_eq!(
            unknown.diagnostics[0].span.start, expected_start,
            "diagnostic must refer to the original question"
        );
    }

    #[test]
    fn deterministic_english_question_forms_report_the_exact_interpretation() {
        let engine = Engine::new();
        for (source, display, template, normalized_source, rules) in [
            (
                "what is the result of 20 divided by 4?",
                "5",
                NaturalLanguageTemplate::ResultOrValueOf,
                "20 / 4",
                vec![
                    NaturalLanguageRule::QuestionResultOrValueOf,
                    NaturalLanguageRule::DivisionDividedBy,
                ],
            ),
            (
                "what's the value of 2 multiply by 3?",
                "6",
                NaturalLanguageTemplate::ResultOrValueOf,
                "2 * 3",
                vec![
                    NaturalLanguageRule::QuestionResultOrValueOf,
                    NaturalLanguageRule::MultiplicationMultiplyBy,
                ],
            ),
            (
                "what is the answer to 2 to the power of 3?",
                "8",
                NaturalLanguageTemplate::AnswerTo,
                "2 ^ 3",
                vec![
                    NaturalLanguageRule::QuestionAnswerTo,
                    NaturalLanguageRule::PowerToThePowerOf,
                ],
            ),
            (
                "what does 1 kg equal in g?",
                "1000 g",
                NaturalLanguageTemplate::WhatDoesEqual,
                "1 kg in g",
                vec![NaturalLanguageRule::QuestionWhatDoesEqual],
            ),
            (
                "what is 1 kg converted to g?",
                "1000 g",
                NaturalLanguageTemplate::ConvertedTo,
                "1 kg to g",
                vec![NaturalLanguageRule::QuestionConvertedTo],
            ),
            (
                "how much does 1 kg equal as g?",
                "1000 g",
                NaturalLanguageTemplate::HowMuchDoesEqual,
                "1 kg as g",
                vec![NaturalLanguageRule::QuestionHowMuchDoesEqual],
            ),
            (
                "how many g does 1 kg equal?",
                "1000 g",
                NaturalLanguageTemplate::HowManyTargetDoesQuantityEqual,
                "1 kg in g",
                vec![NaturalLanguageRule::QuestionHowManyTargetDoesQuantityEqual],
            ),
        ] {
            let result = engine.evaluate(source, &EvaluationContext::default());
            assert!(result.is_ok(), "{source}: {:?}", result.diagnostics);
            assert_eq!(result.value.unwrap().as_display(), display, "{source}");
            let interpretation = result.input_interpretation.unwrap();
            assert_eq!(interpretation.template, template, "{source}");
            assert_eq!(
                interpretation.normalized_source, normalized_source,
                "{source}"
            );
            assert_eq!(interpretation.rules, rules, "{source}");
        }

        let temporal_context = TemporalContext::from_unix_seconds(0, "UTC").unwrap();
        let temporal = EvaluationContext::default().with_temporal_context(temporal_context);
        let time = engine.evaluate("what time is it in Kolkata?", &temporal);
        assert!(matches!(
            time.value,
            Some(Value::DateTime { ref value })
                if value.unix_seconds() == 0 && value.time_zone() == "Asia/Kolkata"
        ));
        let interpretation = time.input_interpretation.unwrap();
        assert_eq!(
            interpretation.template,
            NaturalLanguageTemplate::TimeQuestion
        );
        assert_eq!(interpretation.normalized_source, "time in Kolkata");
        assert_eq!(
            interpretation.rules,
            vec![NaturalLanguageRule::QuestionTime]
        );

        let shanghai_time = engine.evaluate("what time is it in Shanghai?", &temporal);
        assert!(shanghai_time.is_ok(), "{:?}", shanghai_time.diagnostics);
        assert!(matches!(
            shanghai_time.value,
            Some(Value::DateTime { ref value })
                if value.unix_seconds() == 0 && value.time_zone() == "Asia/Shanghai"
        ));
        assert_eq!(
            shanghai_time
                .input_interpretation
                .unwrap()
                .normalized_source,
            "time in Shanghai"
        );

        let date = engine.evaluate("what's tomorrow's date?", &temporal);
        assert!(date.is_ok(), "{:?}", date.diagnostics);
        assert_eq!(date.value.unwrap().as_display(), "1970-01-02");
        let interpretation = date.input_interpretation.unwrap();
        assert_eq!(
            interpretation.template,
            NaturalLanguageTemplate::DateQuestion
        );
        assert_eq!(interpretation.normalized_source, "tomorrow");
        assert_eq!(
            interpretation.rules,
            vec![NaturalLanguageRule::QuestionDate]
        );
    }

    #[test]
    fn contextual_english_operators_are_precedence_safe_and_source_mapped() {
        let engine = Engine::new();
        for (source, expected, normalized_source, rules) in [
            (
                "20 DIVIDED BY 4",
                "5",
                "20 / 4",
                vec![NaturalLanguageRule::DivisionDividedBy],
            ),
            (
                "3 multiplied by 4 plus 2",
                "14",
                "3 * 4 + 2",
                vec![
                    NaturalLanguageRule::MultiplicationMultipliedBy,
                    NaturalLanguageRule::Plus,
                ],
            ),
            (
                "20 modulo 6",
                "2",
                "20 mod 6",
                vec![NaturalLanguageRule::RemainderModulo],
            ),
            (
                "2 raised to 8",
                "256",
                "2 ^ 8",
                vec![NaturalLanguageRule::PowerRaisedTo],
            ),
            (
                "0b1100 bitwise and 0b1010",
                "8",
                "0b1100 & 0b1010",
                vec![NaturalLanguageRule::BitwiseAnd],
            ),
            (
                "1 shift left by 3",
                "8",
                "1 << 3",
                vec![NaturalLanguageRule::ShiftLeftBy],
            ),
            (
                "20 percent of 80",
                "16",
                "20 % of 80",
                vec![NaturalLanguageRule::PercentWord],
            ),
            (
                "5 percentage of 80",
                "4",
                "5 % of 80",
                vec![NaturalLanguageRule::PercentageWord],
            ),
            (
                "5 squared",
                "25",
                "5 ^ 2",
                vec![NaturalLanguageRule::PowerSquared],
            ),
            (
                "2 cubed",
                "8",
                "2 ^ 3",
                vec![NaturalLanguageRule::PowerCubed],
            ),
            (
                "1 m per s in km/h",
                "3.6 km/h",
                "1 m / s in km/h",
                vec![NaturalLanguageRule::DivisionPer],
            ),
        ] {
            let result = engine.evaluate(source, &EvaluationContext::default());
            assert!(result.is_ok(), "{source}: {:?}", result.diagnostics);
            assert_eq!(result.value.unwrap().as_display(), expected, "{source}");
            let interpretation = result.input_interpretation.unwrap();
            assert_eq!(
                interpretation.template,
                NaturalLanguageTemplate::OperatorVocabulary
            );
            assert_eq!(
                interpretation.normalized_source, normalized_source,
                "{source}"
            );
            assert_eq!(interpretation.rules, rules, "{source}");
        }

        let variable = engine.evaluate("per = 4; per + 1", &EvaluationContext::default());
        assert!(variable.is_ok(), "{:?}", variable.diagnostics);
        assert_eq!(variable.value.unwrap().canonical(), "5");
        assert!(variable.input_interpretation.is_none());

        let strict_conversion = engine.evaluate("1 m to cm", &EvaluationContext::default());
        assert!(
            strict_conversion.is_ok(),
            "{:?}",
            strict_conversion.diagnostics
        );
        assert!(strict_conversion.input_interpretation.is_none());
        let unicode = engine.evaluate("6 × 7 ÷ 3", &EvaluationContext::default());
        assert!(unicode.is_ok(), "{:?}", unicode.diagnostics);
        assert_eq!(unicode.value.unwrap().canonical(), "14");
        assert!(unicode.input_interpretation.is_none());

        // The evaluator retains lowered postfix tokens instead of re-lexing
        // their display spelling, so unary prefix precedence stays intact.
        let negated = engine.evaluate("-2 squared", &EvaluationContext::default());
        assert!(negated.is_ok(), "{:?}", negated.diagnostics);
        assert_eq!(negated.value.unwrap().canonical(), "-4");

        let source = "what is the result of 10 divided by madeupunit?";
        let failed = engine.evaluate(source, &EvaluationContext::default());
        assert_eq!(
            failed.diagnostics[0].code,
            DiagnosticCode::UnknownIdentifier
        );
        let expected_start = source.find("madeupunit").unwrap();
        assert_eq!(
            failed.diagnostics[0].span,
            Span::new(expected_start, expected_start + "madeupunit".len())
        );
        let interpretation = failed.input_interpretation.unwrap();
        assert_eq!(interpretation.normalized_source, "10 / madeupunit");

        for source in ["0 x 10", "what is one plus two?"] {
            let rejected = engine.evaluate(source, &EvaluationContext::default());
            assert!(!rejected.is_ok(), "{source}");
        }

        let reverse_action = engine.evaluate("subtract 5 from 20", &EvaluationContext::default());
        assert!(reverse_action.is_ok(), "{:?}", reverse_action.diagnostics);
        assert_eq!(reverse_action.value.unwrap().canonical(), "15");
        assert_eq!(
            reverse_action.input_interpretation.unwrap().template,
            NaturalLanguageTemplate::SemanticArithmetic
        );
    }

    #[test]
    fn contextual_operator_typos_are_repaired_transparently_and_safely() {
        let engine = Engine::new();

        let repaired = engine.evaluate("20 divied by 4", &EvaluationContext::default());
        assert!(repaired.is_ok(), "{:?}", repaired.diagnostics);
        assert_eq!(repaired.value.unwrap().canonical(), "5");
        let interpretation = repaired.input_interpretation.unwrap();
        assert_eq!(interpretation.normalized_source, "20 / 4");
        assert_eq!(
            interpretation.rules,
            vec![NaturalLanguageRule::DivisionDividedBy]
        );
        assert_eq!(interpretation.confidence, NaturalLanguageConfidence::High);
        assert_eq!(interpretation.corrections.len(), 1);
        assert_eq!(interpretation.corrections[0].original, "divied");
        assert_eq!(interpretation.corrections[0].replacement, "divided");
        assert_eq!(
            interpretation.corrections[0].span,
            Span::new(3, 3 + "divied".len())
        );

        let adjacent_operators = engine.evaluate(
            "49 didvide by 7 times 21 subtract 8 and minus 9.6",
            &EvaluationContext::default(),
        );
        assert!(
            adjacent_operators.is_ok(),
            "{:?}",
            adjacent_operators.diagnostics
        );
        assert_eq!(adjacent_operators.value.unwrap().canonical(), "129.4");
        let interpretation = adjacent_operators.input_interpretation.unwrap();
        assert_eq!(interpretation.normalized_source, "49 / 7 * 21 - 8 + - 9.6");
        assert_eq!(
            interpretation.rules,
            vec![
                NaturalLanguageRule::DivisionDivideBy,
                NaturalLanguageRule::MultiplicationTimes,
                NaturalLanguageRule::Subtract,
                NaturalLanguageRule::And,
                NaturalLanguageRule::Minus,
            ]
        );
        assert_eq!(interpretation.corrections.len(), 1);
        assert_eq!(interpretation.corrections[0].original, "didvide");
        assert_eq!(interpretation.corrections[0].replacement, "divide");

        let two_edits = engine.evaluate("1 shfit leff by 3", &EvaluationContext::default());
        assert!(two_edits.is_ok(), "{:?}", two_edits.diagnostics);
        assert_eq!(two_edits.value.unwrap().canonical(), "8");
        let interpretation = two_edits.input_interpretation.unwrap();
        assert_eq!(interpretation.normalized_source, "1 << 3");
        assert_eq!(
            interpretation.confidence,
            NaturalLanguageConfidence::BestEffort
        );
        assert_eq!(interpretation.corrections.len(), 2);

        let program = engine.evaluate(
            "v = 20 divied by 4\nv plus 2",
            &EvaluationContext::default(),
        );
        assert!(program.is_ok(), "{:?}", program.diagnostics);
        assert_eq!(program.value.unwrap().canonical(), "7");
        assert!(program.input_interpretation.is_none());
        assert_eq!(program.input_interpretations.len(), 2);
        let first = &program.input_interpretations[0];
        assert_eq!(first.statement_index, 0);
        assert_eq!(first.interpretation.normalized_source, "v = 20 / 4");
        assert_eq!(
            first.interpretation.rules,
            vec![NaturalLanguageRule::DivisionDividedBy]
        );
        assert_eq!(first.interpretation.corrections.len(), 1);
        let second = &program.input_interpretations[1];
        assert_eq!(second.statement_index, 1);
        assert_eq!(second.interpretation.normalized_source, "v + 2");
        assert_eq!(second.interpretation.rules, vec![NaturalLanguageRule::Plus]);
        assert!(second.interpretation.corrections.is_empty());

        // Fuzzy matching only runs in a proven infix operator position. It
        // must not rewrite bindings, units, or standalone identifiers.
        let binding = engine.evaluate("divied = 4\ndivied + 2", &EvaluationContext::default());
        assert!(binding.is_ok(), "{:?}", binding.diagnostics);
        assert_eq!(binding.value.unwrap().canonical(), "6");
        assert!(binding.input_interpretation.is_none());
        assert!(binding.input_interpretations.is_empty());

        for source in ["1 km pr hr", "20 pe 4", "20 pxxs 4"] {
            let rejected = engine.evaluate(source, &EvaluationContext::default());
            assert!(!rejected.is_ok(), "{source}");
            assert!(rejected.input_interpretation.is_none(), "{source}");
        }
    }

    #[test]
    fn semantic_phrase_typos_are_repaired_without_touching_operands() {
        let engine = Engine::new();

        let repaired = engine.evaluate("sume of 12 and 30", &EvaluationContext::default());
        assert!(repaired.is_ok(), "{:?}", repaired.diagnostics);
        assert_eq!(repaired.value.unwrap().canonical(), "42");
        let interpretation = repaired.input_interpretation.unwrap();
        assert_eq!(
            interpretation.template,
            NaturalLanguageTemplate::SemanticArithmetic
        );
        assert_eq!(interpretation.normalized_source, "(12) + (30)");
        assert_eq!(interpretation.confidence, NaturalLanguageConfidence::High);
        assert_eq!(interpretation.corrections.len(), 1);
        assert_eq!(interpretation.corrections[0].original, "sume");
        assert_eq!(interpretation.corrections[0].replacement, "sum");
        assert_eq!(interpretation.corrections[0].span, Span::new(0, 4));

        let two_edits = engine.evaluate("squre rooot of 81", &EvaluationContext::default());
        assert!(two_edits.is_ok(), "{:?}", two_edits.diagnostics);
        assert_eq!(two_edits.value.unwrap().canonical(), "9");
        let interpretation = two_edits.input_interpretation.unwrap();
        assert_eq!(
            interpretation.template,
            NaturalLanguageTemplate::SemanticFunction
        );
        assert_eq!(
            interpretation.confidence,
            NaturalLanguageConfidence::BestEffort
        );
        assert_eq!(interpretation.corrections.len(), 2);

        let multiline_source = "v = 1\nsume of 12 and 30";
        let multiline = engine.evaluate(multiline_source, &EvaluationContext::default());
        assert!(multiline.is_ok(), "{:?}", multiline.diagnostics);
        assert_eq!(multiline.value.unwrap().canonical(), "42");
        assert!(multiline.input_interpretation.is_none());
        assert_eq!(multiline.input_interpretations.len(), 1);
        let correction = &multiline.input_interpretations[0]
            .interpretation
            .corrections[0];
        let start = multiline_source.find("sume").unwrap();
        assert_eq!(correction.span, Span::new(start, start + "sume".len()));

        // The phrase head may be repaired, but calculator data is never a
        // fuzzy target. The misspelled operand therefore remains visible to
        // the normal strict evaluator as an unknown identifier.
        let operand = engine.evaluate("sume of 12 and foour", &EvaluationContext::default());
        assert!(!operand.is_ok());
        assert_eq!(
            operand.diagnostics[0].code,
            DiagnosticCode::UnknownIdentifier
        );
        let interpretation = operand.input_interpretation.unwrap();
        assert_eq!(interpretation.corrections.len(), 1);
        assert_eq!(interpretation.corrections[0].original, "sume");

        for source in ["sm = 2\nsm", "sume = 2\nsume"] {
            let binding = engine.evaluate(source, &EvaluationContext::default());
            assert!(binding.is_ok(), "{source}: {:?}", binding.diagnostics);
            assert_eq!(binding.value.unwrap().canonical(), "2", "{source}");
            assert!(binding.input_interpretation.is_none(), "{source}");
            assert!(binding.input_interpretations.is_empty(), "{source}");
        }
    }

    #[test]
    fn percentage_relationships_and_inverse_forms_are_deterministic() {
        assert_eq!(evaluate("20% of 10").canonical(), "2");
        assert_eq!(evaluate("5% on 30").canonical(), "31.5");
        assert_eq!(evaluate("6% off 40").canonical(), "37.6");

        assert_eq!(evaluate("50 as a % of 100").canonical(), "50%");
        assert_eq!(evaluate("70 as a % on 20").canonical(), "250%");
        let off = evaluate("20 as a % off 70");
        let round_trip = Engine::new().evaluate(
            "discount off 70",
            &EvaluationContext::default().with_variable("discount", off),
        );
        assert!(round_trip.is_ok(), "{:?}", round_trip.diagnostics);
        assert_eq!(round_trip.value.unwrap().canonical(), "20");

        assert_eq!(evaluate("5% of what is 6").canonical(), "120");
        assert_eq!(evaluate("5% on what is 210").canonical(), "200");
        assert_eq!(evaluate("5% off what is 190").canonical(), "200");
        assert_eq!(evaluate("50 cm as a % of 1 m").canonical(), "50%");
        assert_eq!(evaluate("5% of what is 6 L").as_display(), "120 L");
    }

    #[test]
    fn percentage_relationships_reject_invalid_value_families() {
        let engine = Engine::new();
        for (source, code) in [
            ("1 as a % of 1%", DiagnosticCode::InvalidOperation),
            ("1 m as a % of 1 s", DiagnosticCode::DimensionMismatch),
            ("1 °C as a % of 2 °C", DiagnosticCode::AffineUnitOperation),
            ("1 dB as a % of 2 dB", DiagnosticCode::InvalidOperation),
            ("0 as a % of 0", DiagnosticCode::DivisionByZero),
            ("0% of what is 1", DiagnosticCode::DivisionByZero),
            ("-100% on what is 1", DiagnosticCode::DivisionByZero),
            ("100% off what is 1", DiagnosticCode::DivisionByZero),
            ("5% of what is 6 °C", DiagnosticCode::AffineUnitOperation),
            ("5% of what is 1 dB", DiagnosticCode::InvalidOperation),
        ] {
            let result = engine.evaluate(source, &EvaluationContext::default());
            assert_eq!(result.diagnostics[0].code, code, "{source}");
            assert!(result.bindings.is_empty(), "{source}");
        }
    }

    #[test]
    fn multiline_assignments_are_request_local_and_atomic() {
        let engine = Engine::new();
        let result = engine.evaluate(
            "v = 20\nv2 = 5%\nv times 7 - v2\nv + 10",
            &EvaluationContext::default(),
        );
        assert!(result.is_ok(), "{:?}", result.diagnostics);
        assert_eq!(result.value.unwrap().canonical(), "30");
        assert_eq!(result.bindings["v"].canonical(), "20");
        assert_eq!(result.bindings["v2"].canonical(), "5%");

        let previous = engine.evaluate("first: 2\nprev + first", &EvaluationContext::default());
        assert!(previous.is_ok(), "{:?}", previous.diagnostics);
        assert_eq!(previous.value.unwrap().canonical(), "4");

        let context = EvaluationContext::default().with_variable("v", Value::number(3_i64));
        let shadowed = engine.evaluate("v = v + 1; v", &context);
        assert!(shadowed.is_ok(), "{:?}", shadowed.diagnostics);
        assert_eq!(shadowed.value.unwrap().canonical(), "4");
        assert_eq!(context.variables["v"].canonical(), "3");

        let reassigned = engine.evaluate("v = 1\nv = 2\nv", &EvaluationContext::default());
        assert!(reassigned.is_ok(), "{:?}", reassigned.diagnostics);
        assert_eq!(reassigned.bindings["v"].canonical(), "2");

        let failed = engine.evaluate("v = 20\nv + missing", &EvaluationContext::default());
        assert!(!failed.is_ok());
        assert!(failed.value.is_none());
        assert!(failed.bindings.is_empty());

        let isolated = engine.evaluate("v", &EvaluationContext::default());
        assert_eq!(
            isolated.diagnostics[0].code,
            DiagnosticCode::UnknownIdentifier
        );
    }

    #[test]
    fn units_convert_and_mixed_units_add() {
        let value = evaluate("1 m 20 cm in cm");
        assert_eq!(value.as_display(), "120 cm");
        assert_eq!(evaluate("m/s to km/h").as_display(), "3.6 km/h");
    }

    #[test]
    fn css_units_use_explicit_request_local_settings() {
        assert_eq!(evaluate("1.2 em in px").as_display(), "19.2 px");
        assert_eq!(evaluate("96 px in inch").as_display(), "1 in");
        assert_eq!(evaluate("72 pt in inch").as_display(), "1 in");

        let mut settings = EvaluationSettings::default();
        settings.css.ppi = Decimal::from(326_u64);
        settings.css.em_px = Decimal::from(20_u64);
        let context = EvaluationContext::default().with_settings(settings.clone());
        let engine = Engine::new();

        assert_eq!(
            engine
                .evaluate("1 em in px", &context)
                .value
                .unwrap()
                .as_display(),
            "20 px"
        );
        assert_eq!(
            engine
                .evaluate("326 px in inch", &context)
                .value
                .unwrap()
                .as_display(),
            "1 in"
        );
        assert_eq!(context.settings, settings);
    }

    #[test]
    fn css_source_setup_is_sequential_atomic_and_not_global() {
        let engine = Engine::new();
        let context = EvaluationContext::default();
        let configured = engine.evaluate("ppi = 192\nem = 20 px\n1.2 em in px", &context);
        assert!(configured.is_ok(), "{:?}", configured.diagnostics);
        assert_eq!(configured.value.as_ref().unwrap().as_display(), "24 px");
        assert_eq!(configured.bindings["ppi"].canonical(), "192");
        assert_eq!(configured.bindings["em"].as_display(), "20 px");
        assert_eq!(configured.settings.css.ppi.canonical(), "192");
        assert_eq!(configured.settings.css.em_px.canonical(), "20");
        assert_eq!(context.settings, EvaluationSettings::default());

        let replay = EvaluationContext::default().with_settings(configured.settings.clone());
        assert_eq!(
            engine
                .evaluate("1 em in px", &replay)
                .value
                .unwrap()
                .as_display(),
            "20 px"
        );
        assert_eq!(
            engine
                .evaluate("1 em in px", &EvaluationContext::default())
                .value
                .unwrap()
                .as_display(),
            "16 px"
        );

        for source in ["ppi = 0\n1 px", "ppi = 1 m", "em = 0 px", "em = 1 cm"] {
            let failed = engine.evaluate(source, &context);
            assert_eq!(
                failed.diagnostics[0].code,
                DiagnosticCode::InvalidOperation,
                "{source}"
            );
            assert!(failed.bindings.is_empty(), "{source}");
            assert_eq!(failed.settings, EvaluationSettings::default(), "{source}");
        }

        let mut invalid_settings = EvaluationSettings::default();
        invalid_settings.css.ppi = Decimal::zero();
        let invalid_context = EvaluationContext::default().with_settings(invalid_settings);
        let invalid = engine.evaluate("1 px", &invalid_context);
        assert_eq!(
            invalid.diagnostics[0].code,
            DiagnosticCode::InvalidOperation
        );
    }

    #[test]
    fn temporal_functions_use_only_the_explicit_runtime_context() {
        let engine = Engine::new();
        let temporal_context = TemporalContext::from_unix_seconds(0, "UTC").unwrap();
        let context = EvaluationContext::default().with_temporal_context(temporal_context.clone());

        let now = engine.evaluate("now()", &context);
        assert!(now.is_ok(), "{:?}", now.diagnostics);
        assert_eq!(now.temporal_context, Some(temporal_context.clone()));
        assert!(matches!(
            now.value,
            Some(Value::DateTime { ref value })
                if value.unix_seconds() == 0 && value.time_zone() == "UTC"
        ));

        let in_india = engine.evaluate("time(\"Asia/Kolkata\")", &context);
        assert!(in_india.is_ok(), "{:?}", in_india.diagnostics);
        assert!(matches!(
            in_india.value,
            Some(Value::DateTime { ref value })
                if value.unix_seconds() == 0 && value.time_zone() == "Asia/Kolkata"
        ));

        let unix = engine.evaluate("fromunix(0, \"Asia/Kolkata\")", &context);
        assert!(unix.is_ok(), "{:?}", unix.diagnostics);
        assert!(matches!(
            unix.value,
            Some(Value::DateTime { ref value })
                if value.unix_seconds() == 0 && value.time_zone() == "Asia/Kolkata"
        ));

        let date = engine.evaluate("date(\"2026-08-05\")", &context);
        assert!(date.is_ok(), "{:?}", date.diagnostics);
        assert_eq!(date.value.unwrap().as_display(), "2026-08-05");

        let instant = engine.evaluate("datetime(\"2026-08-05T12:00:00Z\")", &context);
        assert!(instant.is_ok(), "{:?}", instant.diagnostics);
        assert_eq!(instant.value.unwrap().canonical(), "2026-08-05T12:00:00Z");

        let local = engine.evaluate(
            "datetime(\"2026-08-05T12:00:00\", \"Asia/Kolkata\")",
            &context,
        );
        assert!(local.is_ok(), "{:?}", local.diagnostics);
        assert!(matches!(
            local.value,
            Some(Value::DateTime { ref value }) if value.time_zone() == "Asia/Kolkata"
        ));

        let converted = engine.evaluate("in_timezone(fromunix(0), \"Europe/Berlin\")", &context);
        assert!(converted.is_ok(), "{:?}", converted.diagnostics);
        assert!(matches!(
            converted.value,
            Some(Value::DateTime { ref value })
                if value.unix_seconds() == 0 && value.time_zone() == "Europe/Berlin"
        ));

        let missing_context = engine.evaluate("now()", &EvaluationContext::default());
        assert_eq!(
            missing_context.diagnostics[0].code,
            DiagnosticCode::InvalidOperation
        );
    }

    #[test]
    fn temporal_arithmetic_uses_exact_durations_and_rejects_invalid_forms() {
        let engine = Engine::new();
        let context = EvaluationContext::default()
            .with_temporal_context(TemporalContext::from_unix_seconds(0, "UTC").unwrap());

        let next_day = engine.evaluate("date(\"2024-02-28\") + 1 day", &context);
        assert!(next_day.is_ok(), "{:?}", next_day.diagnostics);
        assert_eq!(next_day.value.unwrap().as_display(), "2024-02-29");

        let date_duration =
            engine.evaluate("date(\"2024-03-01\") - date(\"2024-02-29\")", &context);
        assert!(date_duration.is_ok(), "{:?}", date_duration.diagnostics);
        assert_eq!(date_duration.value.unwrap().as_display(), "PT86400S");

        let later = engine.evaluate("fromunix(0) + 1 h", &context);
        assert!(later.is_ok(), "{:?}", later.diagnostics);
        assert_eq!(later.value.unwrap().canonical(), "1970-01-01T01:00:00Z");

        let difference = engine.evaluate("fromunix(3600) - fromunix(0)", &context);
        assert!(difference.is_ok(), "{:?}", difference.diagnostics);
        assert_eq!(difference.value.unwrap().as_display(), "PT3600S");

        let duration_plus_quantity = engine.evaluate(
            "date(\"2024-01-02\") - date(\"2024-01-01\") + 1 h",
            &context,
        );
        assert!(
            duration_plus_quantity.is_ok(),
            "{:?}",
            duration_plus_quantity.diagnostics
        );
        assert_eq!(
            duration_plus_quantity.value.unwrap().as_display(),
            "PT90000S"
        );

        for source in [
            "date(\"2024-01-01\") + 1 h",
            "datetime(\"2026-08-05T12:00:00\")",
            "datetime(\"2026-08-05T12:00:00.5Z\") - datetime(\"2026-08-05T12:00:00Z\")",
            "date(\"2024-01-01\") * 2",
            "date(\"2024-01-01\") in sci",
        ] {
            let result = engine.evaluate(source, &context);
            assert_eq!(
                result.diagnostics[0].code,
                DiagnosticCode::InvalidOperation,
                "{source}"
            );
            assert!(result.value.is_none(), "{source}");
            assert!(result.bindings.is_empty(), "{source}");
        }

        // Raw strings are rejected by the strict grammar before evaluation.
        // Text injected by a caller is still rejected by evaluator paths that
        // could otherwise expose it as a calculator result or binding.
        for source in ["\"not an expression\"", "text = \"not a binding\""] {
            let result = engine.evaluate(source, &context);
            assert_eq!(
                result.diagnostics[0].code,
                DiagnosticCode::UnexpectedToken,
                "{source}"
            );
        }
        let text_context = context.with_variable("injected_text", Value::text("not a number"));
        for source in [
            "injected_text",
            "value = injected_text",
            "injected_text + 1",
        ] {
            let result = engine.evaluate(source, &text_context);
            assert_eq!(
                result.diagnostics[0].code,
                DiagnosticCode::InvalidOperation,
                "{source}"
            );
            assert!(result.value.is_none(), "{source}");
            assert!(result.bindings.is_empty(), "{source}");
        }
    }

    #[test]
    fn human_friendly_temporal_syntax_uses_one_explicit_context() {
        let engine = Engine::new();
        let context = EvaluationContext::default()
            .with_temporal_context(TemporalContext::from_unix_seconds(0, "UTC").unwrap());

        let future_date = engine.evaluate("today + 50 days", &context);
        assert!(future_date.is_ok(), "{:?}", future_date.diagnostics);
        assert_eq!(future_date.value.unwrap().as_display(), "1970-02-20");

        let future_time = engine.evaluate("now + 20 hours", &context);
        assert!(future_time.is_ok(), "{:?}", future_time.diagnostics);
        assert_eq!(
            future_time.value.unwrap().canonical(),
            "1970-01-01T20:00:00Z"
        );

        let kolkata = engine.evaluate("time in Kolkata", &context);
        assert!(matches!(
            kolkata.value,
            Some(Value::DateTime { ref value })
                if value.unix_seconds() == 0 && value.time_zone() == "Asia/Kolkata"
        ));
        let shanghai = engine.evaluate("time in Shanghai", &context);
        assert!(shanghai.is_ok(), "{:?}", shanghai.diagnostics);
        assert!(matches!(
            shanghai.value,
            Some(Value::DateTime { ref value })
                if value.unix_seconds() == 0 && value.time_zone() == "Asia/Shanghai"
        ));
        let place_led = engine.evaluate("New York time", &context);
        assert!(matches!(
            place_led.value,
            Some(Value::DateTime { ref value })
                if value.unix_seconds() == 0 && value.time_zone() == "America/New_York"
        ));

        assert_eq!(
            engine
                .evaluate("30th Sept", &context)
                .value
                .unwrap()
                .as_display(),
            "1970-09-30"
        );
        // A fully specified date remains a pure calendar value even without
        // a caller-supplied temporal context.
        assert_eq!(
            engine
                .evaluate("1st January 1970", &EvaluationContext::default())
                .value
                .unwrap()
                .as_display(),
            "1970-01-01"
        );

        let projected = engine.evaluate("2:30 pm HKT in Berlin", &context);
        assert!(matches!(
            projected.value,
            Some(Value::DateTime { ref value })
                if value.unix_seconds() == 23_400 && value.time_zone() == "Europe/Berlin"
        ));

        let overridden = engine.evaluate("today = 3\ntoday + 1", &context);
        assert!(overridden.is_ok(), "{:?}", overridden.diagnostics);
        assert_eq!(overridden.value.unwrap().canonical(), "4");

        for (source, code) in [
            ("time in Middle Earth", DiagnosticCode::UnknownTimeZone),
            ("time in IST", DiagnosticCode::AmbiguousTimeZone),
            ("31st February 2024", DiagnosticCode::InvalidOperation),
        ] {
            let result = engine.evaluate(source, &context);
            assert_eq!(result.diagnostics[0].code, code, "{source}");
        }
    }

    #[test]
    fn human_friendly_calendar_periods_preserve_dst_wall_time() {
        let engine = Engine::new();
        let now = DateTimeValue::parse_rfc3339("2024-03-09T17:00:00Z", "UTC").unwrap();
        let context = EvaluationContext::default()
            .with_temporal_context(TemporalContext::new(now, "UTC").unwrap());

        let calendar_day = engine.evaluate("now in New York + 1 day", &context);
        assert!(calendar_day.is_ok(), "{:?}", calendar_day.diagnostics);
        assert_eq!(
            calendar_day.value.unwrap().as_display(),
            "10 Mar 2024, 12:00 PM (America/New_York)"
        );

        let elapsed_day = engine.evaluate("now in New York + 24 hours", &context);
        assert!(elapsed_day.is_ok(), "{:?}", elapsed_day.diagnostics);
        assert_eq!(
            elapsed_day.value.unwrap().as_display(),
            "10 Mar 2024, 1:00 PM (America/New_York)"
        );
    }

    #[test]
    fn labels_and_previous_result_are_context_driven() {
        let engine = Engine::new();
        let result = engine.evaluate("tax: 10% of 50", &EvaluationContext::default());
        assert_eq!(result.bindings["tax"].canonical(), "5");
        let context = EvaluationContext::default()
            .with_variable("tax", result.bindings["tax"].clone())
            .with_previous(result.value.unwrap());
        assert_eq!(
            engine
                .evaluate("tax + prev", &context)
                .value
                .unwrap()
                .canonical(),
            "10"
        );
    }

    #[test]
    fn aggregate_and_error_paths_are_typed() {
        let engine = Engine::new();
        let values = [evaluate("1 m"), evaluate("20 cm")];
        assert_eq!(
            engine
                .aggregate(super::Aggregate::Sum, &values)
                .unwrap()
                .as_display(),
            "1.2 m"
        );
        let error = engine.evaluate("1 / 0", &EvaluationContext::default());
        assert_eq!(
            error.diagnostics[0].code,
            crate::DiagnosticCode::DivisionByZero
        );
    }

    #[test]
    fn list_statistics_ranges_and_collection_min_max_are_deterministic() {
        assert_eq!(evaluate("count([])").canonical(), "0");
        assert_eq!(evaluate("sum([])").canonical(), "0");
        assert_eq!(evaluate("count([1, 2, 3])").canonical(), "3");
        assert_eq!(
            evaluate("count([[1], date(\"2026-08-07\")])").canonical(),
            "2"
        );
        assert_eq!(evaluate("sum([1, 2, 3])").canonical(), "6");
        assert_eq!(evaluate("mean([1, 2, 3])").canonical(), "2");
        assert_eq!(evaluate("median([1, 4, 9, 16])").canonical(), "6.5");
        assert_eq!(
            evaluate("variance([1, 2, 3])").canonical(),
            "0.6666666666666666666666666666666667"
        );
        assert_eq!(evaluate("sample_variance([1, 2, 3])").canonical(), "1");
        assert_eq!(evaluate("sample_stddev([1, 2, 3])").canonical(), "1");
        assert_eq!(evaluate("percentile([1, 2, 3, 4], 90)").canonical(), "3.7");
        assert_eq!(evaluate("mode([1, 1, 2, 2, 3])").as_display(), "[1, 2]");
        assert_eq!(evaluate("mode([1, 2, 3])").as_display(), "[]");

        assert_eq!(evaluate("sum([1 m, 120 cm])").as_display(), "2.2 m");
        assert_eq!(evaluate("mean([1 m, 120 cm])").as_display(), "1.1 m");
        assert_eq!(evaluate("median([1 m, 120 cm])").as_display(), "1.1 m");
        assert_eq!(evaluate("variance([1 m, 120 cm])").as_display(), "0.01 m^2");
        assert_eq!(evaluate("stddev([1 m, 120 cm])").as_display(), "0.1 m");
        assert_eq!(evaluate("min([1 m, 120 cm])").as_display(), "1 m");
        assert_eq!(evaluate("max([1 m, 120 cm])").as_display(), "1.2 m");

        assert_eq!(evaluate("range(1, 5)").as_display(), "[1, 2, 3, 4, 5]");
        assert_eq!(evaluate("range(5, 1, -2)").as_display(), "[5, 3, 1]");
        assert_eq!(evaluate("range(1, 6, 2)").as_display(), "[1, 3, 5]");

        // Integer literals retain arbitrary precision, so ordering and mode
        // grouping must not collapse neighboring values at Decimal128's
        // 34-significant-digit boundary.
        let low = "10000000000000000000000000000000001";
        let high = "10000000000000000000000000000000002";
        assert_eq!(evaluate(&format!("min([{high}, {low}])")).canonical(), low);
        assert_eq!(
            evaluate(&format!("mode([{high}, {low}, {high}, {low}])")).canonical(),
            format!("[{low}, {high}]")
        );
    }

    #[test]
    fn collection_statistics_reject_invalid_families_and_bounds() {
        let engine = Engine::new();
        for (source, code) in [
            ("mean([])", DiagnosticCode::Arity),
            ("sample_variance([1])", DiagnosticCode::Arity),
            ("mean([1, 2%])", DiagnosticCode::InvalidOperation),
            ("mean([1 °C, 2 °C])", DiagnosticCode::AffineUnitOperation),
            ("mean([[1], [2]])", DiagnosticCode::InvalidOperation),
            ("percentile([1, 2], 101)", DiagnosticCode::InvalidOperation),
            ("range(1, 5, 0)", DiagnosticCode::InvalidOperation),
            ("range(1, 5, -1)", DiagnosticCode::InvalidOperation),
            ("range(1, 1025)", DiagnosticCode::ResourceLimit),
        ] {
            let result = engine.evaluate(source, &EvaluationContext::default());
            assert_eq!(result.diagnostics[0].code, code, "{source}: {result:?}");
        }
    }

    #[test]
    fn scientific_functions_are_deterministic_and_keep_log_values_distinct() {
        assert_eq!(evaluate("sqrt(81)").canonical(), "9");
        assert_eq!(evaluate("cbrt(-8)").canonical(), "-2");
        assert_eq!(evaluate("root(81, 4)").canonical(), "3");
        assert_eq!(evaluate("root(27, 3)").canonical(), "3");
        assert_eq!(evaluate("pow(9, 0.5)").canonical(), "3");
        assert_eq!(evaluate("fact(10)").canonical(), "3628800");
        assert_eq!(evaluate("factorial(0)").canonical(), "1");

        assert_eq!(evaluate("ln(1)").canonical(), "0");
        assert_eq!(evaluate("ln(e)").canonical(), "1");
        assert_eq!(evaluate("log(1000)").canonical(), "3");
        assert_eq!(evaluate("log10(1000)").canonical(), "3");
        assert_eq!(evaluate("log2(8)").canonical(), "3");
        assert_eq!(evaluate("log(8, 2)").canonical(), "3");
        assert_eq!(evaluate("exp(0)").canonical(), "1");
        assert_eq!(evaluate("exp(ln(2))").canonical(), "2");
        assert_eq!(evaluate("exp2(3)").canonical(), "8");
        assert_eq!(evaluate("exp10(3)").canonical(), "1000");
        assert_eq!(evaluate("sinh(0) + cosh(0) + tanh(0)").canonical(), "1");

        assert!(matches!(evaluate("log(100)"), Value::Number { .. }));
        assert!(matches!(evaluate("decibels(10)"), Value::LogRatio { .. }));
    }

    #[test]
    fn trigonometry_accepts_plane_angles_and_preserves_pi_provenance() {
        assert_eq!(evaluate("sin(90 deg)").canonical(), "1");
        assert_eq!(evaluate("cos(pi / 2)").canonical(), "0");
        assert_eq!(evaluate("cos(0.5 * pi)").canonical(), "0");
        assert_eq!(evaluate("tan(45 deg)").canonical(), "1");
        assert_eq!(evaluate("theta = 90 deg\nsin(theta)").canonical(), "1");

        assert_eq!(evaluate("asin(0)").as_display(), "0 rad");
        assert_eq!(evaluate("acos(1) in deg").as_display(), "0 °");
        assert_eq!(evaluate("atan(1) in deg").as_display(), "45 °");
        assert_eq!(evaluate("acos(sqrt(2) / 2) in deg").as_display(), "45 °");
        assert!(evaluate("atan(1)").as_display().ends_with(" rad"));
    }

    #[test]
    fn function_led_english_phrases_are_composable_in_strict_expressions() {
        assert_eq!(
            evaluate("((arcsin of 1) + (arctangent of 1)) in deg").as_display(),
            "135 °"
        );
        assert_eq!(
            evaluate("arcsin of 1 + arctangent of 1").canonical(),
            evaluate("asin(1) + atan(1)").canonical()
        );
        assert_eq!(
            evaluate("arcsin of 1 plus arctangent of 1").canonical(),
            evaluate("asin(1) + atan(1)").canonical()
        );
        assert_eq!(evaluate("arctangent of 1 in deg").as_display(), "45 °");
        assert_eq!(
            evaluate("sine of 90 deg + cosine of 0 deg").canonical(),
            "2"
        );
        assert_eq!(
            evaluate("square root of 9 + cube root of 8").canonical(),
            "5"
        );
        assert_eq!(evaluate("square root of 1e-2").canonical(), "0.1");
        assert_eq!(
            evaluate("natural log of e + common log of 100").canonical(),
            "3"
        );
        assert_eq!(
            evaluate("absolute value of -3 + floor of 2.8").canonical(),
            "5"
        );
        assert_eq!(evaluate("square of 4 + cube of 2").canonical(), "24");
        assert_eq!(
            evaluate("max(arctangent of 1, arcsin of 1)").canonical(),
            evaluate("max(atan(1), asin(1))").canonical()
        );
        assert_eq!(
            evaluate("angle = arctangent of 1\nangle in deg").as_display(),
            "45 °"
        );
        assert_eq!(evaluate("arctangent = 3\narctangent").canonical(), "3");
    }

    #[test]
    fn reciprocal_trigonometry_supports_aliases_prefix_calls_and_poles() {
        assert_eq!(evaluate("sec(60 deg)").canonical(), "2");
        assert_eq!(evaluate("cosec(30 deg)").canonical(), "2");
        assert_eq!(evaluate("cot(45 deg)").canonical(), "1");
        assert_eq!(evaluate("secant(60 deg)").canonical(), "2");
        assert_eq!(evaluate("csc(30 deg)").canonical(), "2");
        assert_eq!(evaluate("cosecant(30 deg)").canonical(), "2");
        assert_eq!(evaluate("cotangent(45 deg)").canonical(), "1");
        assert_eq!(evaluate("cot 45 deg").canonical(), "1");
        assert_eq!(evaluate("sec(0)").canonical(), "1");
        assert_eq!(evaluate("csc(pi / 2)").canonical(), "1");

        let normalized = evaluate("cosec (10 / 2 deg)");
        assert_eq!(
            normalized.canonical(),
            evaluate("cosec((10 / 2) deg)").canonical()
        );

        let engine = Engine::new();
        for (source, name) in [
            ("sec(90 deg)", "sec"),
            ("cosec(0 deg)", "cosec"),
            ("cot(0 deg)", "cot"),
        ] {
            let result = engine.evaluate(source, &EvaluationContext::default());
            assert_eq!(result.diagnostics[0].code, DiagnosticCode::InvalidOperation);
            assert!(result.diagnostics[0].message.contains(name));
        }
    }

    #[test]
    fn roots_are_dimension_safe_and_scientific_domains_are_structured() {
        assert_eq!(evaluate("sqrt(4 m^2)").as_display(), "2 m");
        assert_eq!(evaluate("root(8 m^3, 3)").as_display(), "2 m");

        let engine = Engine::new();
        for (source, code) in [
            ("ln(1 m)", DiagnosticCode::InvalidOperation),
            ("ln(0)", DiagnosticCode::InvalidOperation),
            ("sin(1 m)", DiagnosticCode::InvalidOperation),
            ("sec(1 m)", DiagnosticCode::InvalidOperation),
            ("asin(2)", DiagnosticCode::InvalidOperation),
            ("tan(pi / 2)", DiagnosticCode::InvalidOperation),
            ("sqrt(4 m)", DiagnosticCode::DimensionMismatch),
            ("sqrt(2 m)", DiagnosticCode::DimensionMismatch),
            ("sqrt(1 °C)", DiagnosticCode::AffineUnitOperation),
            ("root(-4, 2)", DiagnosticCode::InvalidOperation),
            ("log(1, 1)", DiagnosticCode::InvalidOperation),
            ("fact(-1)", DiagnosticCode::InvalidOperation),
            ("fact(10001)", DiagnosticCode::ResourceLimit),
        ] {
            let result = engine.evaluate(source, &EvaluationContext::default());
            assert_eq!(result.diagnostics[0].code, code, "{source}");
        }

        let sin_binding = engine.evaluate("sin = 3\nsin + 2", &EvaluationContext::default());
        assert!(sin_binding.is_ok(), "{:?}", sin_binding.diagnostics);
        assert_eq!(sin_binding.value.unwrap().canonical(), "5");
    }

    #[test]
    fn scalar_functions_and_affine_conversion_work_without_floats() {
        assert_eq!(evaluate("sqrt 81").canonical(), "9");
        assert_eq!(evaluate("0 °C to degF").as_display(), "32 °F");
        assert_eq!(evaluate("1 °C + 1 °C").as_display(), "2 °C");
        let result = Engine::new().evaluate("1 °C * 2", &EvaluationContext::default());
        assert_eq!(
            result.diagnostics[0].code,
            crate::DiagnosticCode::AffineUnitOperation
        );
    }

    #[test]
    fn evaluates_unicode_and_compound_si_units() {
        assert_eq!(evaluate("1 m/s in km/h").as_display(), "3.6 km/h");
        assert_eq!(evaluate("1 N·m in J").as_display(), "1 J");
        assert_eq!(
            evaluate("1 J/(mol K) in J/(mol K)").as_display(),
            "1 J/mol K"
        );
        assert_eq!(evaluate("1 µm in nm").as_display(), "1000 nm");
        assert_eq!(evaluate("1 Ω in ohm").as_display(), "1 Ω");
        assert_eq!(evaluate("1 arcsec in ″").as_display(), "1 ″");
    }

    #[test]
    fn measurement_shorthand_preserves_postfix_and_conversion_meaning() {
        assert_eq!(evaluate("5 percentage of 80").canonical(), "4");
        assert_eq!(evaluate("-2 squared").canonical(), "-4");
        assert_eq!(evaluate("(2 m) squared").as_display(), "4 m^2");
        assert_eq!(evaluate("2 metres squared").as_display(), "2 m^2");
        assert_eq!(
            evaluate("1 hectare into metres squared").as_display(),
            "10000 m^2"
        );
        assert_eq!(
            evaluate("0.0000000001 millimeter into picometre").as_display(),
            "0.1 pm"
        );
        assert_eq!(evaluate("1 m2 into cm2").as_display(), "10000 cm^2");
        assert_eq!(
            evaluate("dB into megabel").as_display(),
            "0.0000001 megabel"
        );

        assert_eq!(
            evaluate("cosec (10 / 2 deg) squared").canonical(),
            evaluate("cosec((10 / 2) deg) ^ 2").canonical()
        );
    }

    #[test]
    fn contextual_ounces_resolve_by_conversion_dimension() {
        assert_eq!(evaluate("1 oz to mL").as_display(), "29.5735295625 mL");
        assert_eq!(evaluate("1 oz to ml").as_display(), "29.5735295625 mL");
        assert_eq!(evaluate("1 ounce to mL").as_display(), "29.5735295625 mL");
        assert_eq!(evaluate("1 ounces to mL").as_display(), "29.5735295625 mL");
        assert_eq!(evaluate("1 oz to g").as_display(), "28.349523125 g");
        assert_eq!(evaluate("1 ounce to g").as_display(), "28.349523125 g");
        assert_eq!(evaluate("1 imp fl oz to mL").as_display(), "28.4130625 mL");
        assert!(evaluate("1 mL to oz").as_display().ends_with(" fl oz"));
        assert!(evaluate("1 mL to ounces").as_display().ends_with(" fl oz"));

        // Outside a conversion, the short spelling keeps its established
        // mass meaning; we never invent a density to mix it with volume.
        for source in ["1 oz + 1 mL", "1 ounce + 1 mL", "1 ounces + 1 mL"] {
            let incompatible = Engine::new().evaluate(source, &EvaluationContext::default());
            assert_eq!(
                incompatible.diagnostics[0].code,
                DiagnosticCode::DimensionMismatch,
                "{source}"
            );
        }
    }

    #[test]
    fn data_casing_and_prefixed_affine_units_are_explicit() {
        assert_eq!(evaluate("1 B in b").as_display(), "8 b");
        assert_eq!(evaluate("1 KB in B").as_display(), "1000 B");
        assert_eq!(evaluate("1 KiB in B").as_display(), "1024 B");
        assert_eq!(evaluate("0 m°C in K").as_display(), "273.15 K");
    }

    #[test]
    fn contextual_temperature_shorthand_preserves_si_units_elsewhere() {
        assert_eq!(evaluate("25 C to F").as_display(), "77 °F");
        assert_eq!(evaluate("(25 C to F) + 10 F").as_display(), "87 °F");
        assert_eq!(evaluate("10 F + (25 C to F)").as_display(), "87 °F");
        assert_eq!(evaluate("1 C in A s").as_display(), "1 A s");
        assert_eq!(evaluate("1 C to C").as_display(), "1 C");
        assert_eq!(evaluate("1 mC in C").as_display(), "0.001 C");

        let incompatible = Engine::new().evaluate("1 C + 1 F", &EvaluationContext::default());
        assert_eq!(
            incompatible.diagnostics[0].code,
            DiagnosticCode::DimensionMismatch
        );
    }

    #[test]
    fn implicit_units_prefixable_litres_and_prefixed_bels_are_deterministic() {
        assert_eq!(evaluate("500L to decilitre").as_display(), "5000 dL");
        assert_eq!(evaluate("500L to dL").as_display(), "5000 dL");
        let megabel = evaluate("dB to megabel");
        assert_eq!(megabel.as_display(), "0.0000001 megabel");
        let serialized = serde_json::to_value(megabel).unwrap();
        assert_eq!(serialized["log_unit"]["spelling"], "megabel");
        assert_eq!(serialized["log_unit"]["multiple"], "1000000");
        assert_eq!(evaluate("10 dB to bel").as_display(), "1 bel");
        assert_eq!(evaluate("1 megabel to dB").as_display(), "10000000 dB");

        let unsupported = Engine::new().evaluate("1 megadB", &EvaluationContext::default());
        assert!(!unsupported.is_ok());
    }

    #[test]
    fn prevents_angle_cross_conversions_and_models_logarithmic_ratios() {
        let incompatible = Engine::new().evaluate("1 rad in sr", &EvaluationContext::default());
        assert_eq!(
            incompatible.diagnostics[0].code,
            DiagnosticCode::DimensionMismatch
        );

        assert_eq!(evaluate("10 dB in bel").as_display(), "1 bel");
        assert_eq!(evaluate("decibels(10)").as_display(), "10 dB");
        assert_eq!(evaluate("power_ratio(10 dB)").canonical(), "10");

        let incompatible_logs = Engine::new().evaluate("1 Np in dB", &EvaluationContext::default());
        assert_eq!(
            incompatible_logs.diagnostics[0].code,
            DiagnosticCode::InvalidOperation
        );
        let invalid_ratio = Engine::new().evaluate("decibels(0)", &EvaluationContext::default());
        assert_eq!(
            invalid_ratio.diagnostics[0].code,
            DiagnosticCode::InvalidOperation
        );
    }

    #[test]
    fn tags_new_results_and_reads_legacy_typed_value_payloads() {
        let result = Engine::new().evaluate("1 m", &EvaluationContext::default());
        assert_eq!(result.typed_value_version, TYPED_VALUE_VERSION);
        assert!(!result.place_alias_catalog_version.is_empty());

        let old = r#"{
            "value": {
                "kind": "quantity",
                "quantity": {
                    "amount": "1",
                    "dimension": {"length": 1, "mass": 0, "time": 0, "temperature": 0, "data": 0},
                    "display_unit": null
                }
            },
            "bindings": {},
            "diagnostics": [],
            "profile": {"id": "numi-core-v1", "angle_mode": "radians"},
            "engine_version": "0.1.0",
            "catalog_version": "numi-core-v1"
        }"#;
        let legacy: EvaluationResult = serde_json::from_str(old).unwrap();
        assert_eq!(legacy.typed_value_version, 1);
        assert!(legacy.place_alias_catalog_version.is_empty());
        assert!(legacy.input_interpretations.is_empty());
        assert_eq!(legacy.value.unwrap().as_display(), "1 m");
    }
}
