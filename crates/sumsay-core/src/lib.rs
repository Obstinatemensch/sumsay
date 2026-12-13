//! A deterministic, side-effect-free expression evaluator for SumSay.
//!
//! The crate deliberately has no database, clock, network, or filesystem
//! dependencies. Persistence layers supply an [`EvaluationContext`] and
//! decide how to retain the [`EvaluationResult`].

mod decimal;
mod diagnostic;
mod engine;
mod lexer;
mod natural_language;
mod parser;
mod reference;
mod semantic_phrases;
mod settings;
mod temporal;
mod units;
mod value;

pub use decimal::{Decimal, DecimalContext, DecimalMathError, DecimalParseError};
pub use diagnostic::{Diagnostic, DiagnosticCode, DiagnosticSuggestion, Span};
pub use engine::{
    Aggregate, AngleMode, Engine, EngineProfile, EvaluationContext, EvaluationResult,
};
pub use natural_language::{
    IgnoredNaturalLanguageText, InputInterpretation, NaturalLanguageCandidate,
    NaturalLanguageConfidence, NaturalLanguageCorrection, NaturalLanguageRule,
    NaturalLanguageTemplate, StatementInterpretation,
};
pub use reference::{
    CALCULATOR_REFERENCE_VERSION, CalculatorFunctionReference, CalculatorPlaceReference,
    CalculatorReference, CalculatorReferenceEntry, CalculatorUnitReference, calculator_reference,
};
pub use settings::{CssSettings, EvaluationSettings, TemporalSettings};
pub use temporal::{
    CalendarPeriod, DateTimeValue, DateValue, DurationValue, PLACE_ALIAS_CATALOG_VERSION,
    PlaceAlias, ResolvedTimeZone, TemporalContext, TemporalError, TimeZoneResolutionSource,
    bundled_tzdb_version, place_aliases, resolve_place,
};
pub use units::{Dimension, LogarithmicScale, SemanticDimension, Unit, UnitCatalog, UnitKind};
pub use value::{
    ExactMath, Integer, LogRatio, LogarithmicUnitDisplay, NumericDisplay, Quantity, Value,
};

/// The compatibility profile implemented by this crate.
pub const PROFILE_ID: &str = "sumsay-si-bipm-v1";

/// Version of the canonical typed-value encoding carried by an evaluation
/// result. Older result payloads that omit this marker are treated as v1.
pub const TYPED_VALUE_VERSION: u32 = 7;

/// Semantic version of the evaluator's result contract.
pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");
