use serde::{Deserialize, Serialize};

/// A half-open byte range in the original UTF-8 expression source.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    #[must_use]
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    #[must_use]
    pub const fn join(self, other: Self) -> Self {
        let start = if self.start < other.start {
            self.start
        } else {
            other.start
        };
        let end = if self.end > other.end {
            self.end
        } else {
            other.end
        };
        Self::new(start, end)
    }
}

/// A stable machine-readable error category.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticCode {
    SourceTooLong,
    UnexpectedCharacter,
    InvalidString,
    InvalidNumber,
    UnexpectedToken,
    ExpectedExpression,
    ExpectedClosingParenthesis,
    ExpectedUnit,
    UnknownIdentifier,
    UnknownUnit,
    AmbiguousUnit,
    UnknownTimeZone,
    AmbiguousTimeZone,
    /// More than one deterministic natural-language interpretation was
    /// plausible, so SumSay deliberately declined to guess.
    AmbiguousNaturalLanguage,
    DuplicateLabel,
    InvalidAssignment,
    DivisionByZero,
    InvalidExponent,
    InvalidOperation,
    DimensionMismatch,
    AffineUnitOperation,
    Arity,
    ResourceLimit,
}

/// A safe canonical expression offered when natural-language input is
/// incomplete or ambiguous. Clients may present it for the user to select,
/// but the engine never evaluates a suggestion implicitly.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DiagnosticSuggestion {
    /// Strict SumSay source that the user can copy or explicitly select.
    pub canonical_source: String,
    /// Concise explanation of why this candidate was offered.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

impl DiagnosticSuggestion {
    #[must_use]
    pub fn new(canonical_source: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            canonical_source: canonical_source.into(),
            reason: reason.into(),
        }
    }
}

/// A user-facing evaluation diagnostic. The message is intentionally concise;
/// clients should use [`DiagnosticCode`] for programmatic handling.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub code: DiagnosticCode,
    pub message: String,
    pub span: Span,
    /// Canonical alternatives for diagnostics where choosing automatically
    /// would be unsafe. Older stored diagnostics omit this field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggestions: Vec<DiagnosticSuggestion>,
}

impl Diagnostic {
    #[must_use]
    pub fn new(code: DiagnosticCode, message: impl Into<String>, span: Span) -> Self {
        Self {
            code,
            message: message.into(),
            span,
            suggestions: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_suggestions(
        mut self,
        suggestions: impl IntoIterator<Item = DiagnosticSuggestion>,
    ) -> Self {
        self.suggestions = suggestions.into_iter().collect();
        self
    }
}
