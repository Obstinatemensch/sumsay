//! A deliberately small, deterministic question envelope for calculator input.
//!
//! This is not a general-purpose language model. It recognizes only bounded,
//! documented English wrappers and can recover one strong calculator fragment
//! from surrounding prose; every discarded span is reported to the caller.
//! The extracted expression is delegated to the ordinary SumSay grammar, so
//! the evaluator remains pure and clients can see exactly what was interpreted.

use serde::{Deserialize, Serialize};

use crate::{
    Diagnostic, Span, UnitCatalog,
    lexer::lex,
    parser::parse,
    semantic_phrases::{
        SemanticPhraseKind, SemanticPhraseRule, prepare_fuzzy_semantic_phrase,
        prepare_semantic_phrase,
    },
};

/// The recognized natural-language question form used to derive an ordinary
/// SumSay expression.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NaturalLanguageTemplate {
    /// A strict SumSay expression followed by terminal question punctuation.
    ExpressionQuestion,
    /// `how much is <expression>?`
    HowMuchIs,
    /// `what is <expression>?` or `what's <expression>?`
    WhatIs,
    /// `what is the conversion for <expression>?`
    ConversionQuestion,
    /// `convert <expression>` with optional polite wording.
    Convert,
    /// `how many <target unit> is/are <quantity>?`
    HowManyTargetIsQuantity,
    /// `what is/what's the result/value of <expression>?`
    ResultOrValueOf,
    /// `what is/what's the answer to <expression>?`
    AnswerTo,
    /// `what does <expression> equal [in|to|as <unit>]?`
    WhatDoesEqual,
    /// `what is <expression> converted to <unit>?`
    ConvertedTo,
    /// `how much does <expression> equal [in|to|as <unit>]?`
    HowMuchDoesEqual,
    /// `how many <target unit> does <quantity> equal?`
    HowManyTargetDoesQuantityEqual,
    /// `what time is it [in <place>]?` or `what's the time [in <place>]?`
    TimeQuestion,
    /// `what is/what's today's/tomorrow's/yesterday's date?`
    DateQuestion,
    /// An otherwise strict expression containing documented English operators.
    ///
    /// This is selected by the operator-vocabulary normalizer when no question
    /// envelope matched first.
    OperatorVocabulary,
    /// A complete arithmetic semantic phrase such as `sum of …`.
    SemanticArithmetic,
    /// A complete function-led semantic phrase such as `square root of …`.
    SemanticFunction,
    /// A complete percentage semantic phrase.
    SemanticPercentage,
    /// A complete programmer-calculation semantic phrase.
    SemanticProgrammer,
    /// A complete display/base-format semantic phrase.
    SemanticDisplay,
    /// A relative date/time phrase such as `2 days from today`.
    SemanticTemporal,
}

/// An individual deterministic rule recognized while normalizing calculator
/// input.
///
/// The list in [`InputInterpretation::rules`] is ordered by recognition. It is
/// intentionally more detailed than [`NaturalLanguageTemplate`] so callers can
/// distinguish, for example, an English conversion question that also used
/// `divided by` from one that did not.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NaturalLanguageRule {
    /// One exact courtesy wrapper preceded the documented question form.
    CourtesyPrefix,
    /// A strict expression ended in question punctuation.
    QuestionExpression,
    /// `how much is <expression>`.
    QuestionHowMuchIs,
    /// `what is <expression>`.
    QuestionWhatIs,
    /// `what is the conversion for <expression>`.
    QuestionConversion,
    /// `convert <expression>` or a retained compatible imperative wrapper.
    QuestionConvert,
    /// `how many <unit> is/are <quantity>`.
    QuestionHowManyTargetIsQuantity,
    /// `what is/what's the result/value of <expression>`.
    QuestionResultOrValueOf,
    /// `what is/what's the answer to <expression>`.
    QuestionAnswerTo,
    /// `what does <expression> equal [in|to|as <unit>]`.
    QuestionWhatDoesEqual,
    /// `what is <expression> converted to <unit>`.
    QuestionConvertedTo,
    /// `how much does <expression> equal [in|to|as <unit>]`.
    QuestionHowMuchDoesEqual,
    /// `how many <unit> does <quantity> equal`.
    QuestionHowManyTargetDoesQuantityEqual,
    /// `what time is it [in <place>]` or `what's the time [in <place>]`.
    QuestionTime,
    /// `what is/what's today's/tomorrow's/yesterday's date`.
    QuestionDate,
    /// `plus`.
    Plus,
    /// `with`.
    With,
    /// `and` in an arithmetic infix position.
    And,
    /// `minus`.
    Minus,
    /// `subtract`.
    Subtract,
    /// `without`.
    Without,
    /// `divided by`.
    DivisionDividedBy,
    /// `divide by`.
    DivisionDivideBy,
    /// `divide`.
    DivisionDivide,
    /// `over`.
    DivisionOver,
    /// `per`.
    DivisionPer,
    /// `multiply by`.
    MultiplicationMultiplyBy,
    /// `multiplied by`.
    MultiplicationMultipliedBy,
    /// `multiply`.
    MultiplicationMultiply,
    /// `times`.
    MultiplicationTimes,
    /// `mul`.
    MultiplicationMul,
    /// `mod`.
    RemainderMod,
    /// `modulo`.
    RemainderModulo,
    /// `xor`.
    Xor,
    /// `raised to`.
    PowerRaisedTo,
    /// `to the power of`.
    PowerToThePowerOf,
    /// `bitwise and`.
    BitwiseAnd,
    /// `bitwise or`.
    BitwiseOr,
    /// `bitwise xor`.
    BitwiseXor,
    /// `shift left by`.
    ShiftLeftBy,
    /// `shift right by`.
    ShiftRightBy,
    /// A postfix `percent` spelling.
    PercentWord,
    /// A postfix `percentage` spelling.
    PercentageWord,
    /// A postfix `squared` spelling.
    PowerSquared,
    /// A postfix `cubed` spelling.
    PowerCubed,
    /// `sum of` or `total of`.
    SemanticSumOf,
    /// `difference of`.
    SemanticDifferenceOf,
    /// `difference between`.
    SemanticDifferenceBetween,
    /// `product of`.
    SemanticProductOf,
    /// `quotient of`.
    SemanticQuotientOf,
    /// `add … to …`.
    SemanticAddTo,
    /// `subtract … from …`.
    SemanticSubtractFrom,
    /// `multiply … by …`.
    SemanticMultiplyBy,
    /// `divide … by …`.
    SemanticDivideBy,
    /// `square root of`.
    SemanticSquareRoot,
    /// `cube root of`.
    SemanticCubeRoot,
    /// An ordinal root such as `4th root of`.
    SemanticOrdinalRoot,
    /// `natural log of`.
    SemanticNaturalLog,
    /// `log base … of …`.
    SemanticLogBase,
    /// A documented exact function alias.
    SemanticFunctionAlias,
    /// A logarithmic-ratio helper phrase.
    SemanticLogarithmicRatioFunction,
    /// `minimum of`.
    SemanticMinimumOf,
    /// `maximum of`.
    SemanticMaximumOf,
    /// `power of`.
    SemanticPowerOf,
    /// `raise … to`.
    SemanticRaiseToPower,
    /// An exponential helper phrase.
    SemanticExponential,
    /// A base-two exponential helper phrase.
    SemanticExponentialBase2,
    /// A base-ten exponential helper phrase.
    SemanticExponentialBase10,
    /// `increase … by …`.
    SemanticPercentIncreaseBy,
    /// `decrease … by …`.
    SemanticPercentDecreaseBy,
    /// `reduce … by …`.
    SemanticPercentReduceBy,
    /// `percent increase from … to …`.
    SemanticPercentIncreaseFrom,
    /// `percent decrease from … to …`.
    SemanticPercentDecreaseFrom,
    /// `percent reduction from … to …`.
    SemanticPercentReductionFrom,
    /// `… is what percent of …`.
    SemanticPercentWhatOf,
    /// `… is what percent on …`.
    SemanticPercentWhatOn,
    /// `… is what percent off …`.
    SemanticPercentWhatOff,
    /// `left shift … by …`.
    SemanticLeftShift,
    /// `right shift … by …`.
    SemanticRightShift,
    /// `bitwise and of …`.
    SemanticBitwiseAndOf,
    /// `bitwise or of …`.
    SemanticBitwiseOrOf,
    /// `bitwise xor of …`.
    SemanticBitwiseXorOf,
    /// A binary display/base request.
    SemanticFormatBinary,
    /// An octal display/base request.
    SemanticFormatOctal,
    /// A decimal display/base request.
    SemanticFormatDecimal,
    /// A hexadecimal display/base request.
    SemanticFormatHexadecimal,
    /// A scientific display request.
    SemanticFormatScientific,
    /// A relative temporal phrase such as `20 hours from now`.
    SemanticRelativeTemporal,
}

/// How closely the deterministic natural-language matcher matched the input.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NaturalLanguageConfidence {
    /// Every recognized wrapper term matched exactly.
    #[default]
    Exact,
    /// The matcher removed bounded outer prose and/or corrected one wrapper
    /// term with edit distance one.
    High,
    /// The matcher recovered a bounded natural-language query using either a
    /// two-edit closed-vocabulary correction or a non-boundary prose
    /// fragment. The canonical source remains fully visible to the caller.
    BestEffort,
}

/// One bounded correction made to a natural-language wrapper term.
///
/// Corrections never apply to calculator expressions, variable names, units,
/// labels, or string literals.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NaturalLanguageCorrection {
    /// Original spelling from the user's source.
    pub original: String,
    /// Documented wrapper spelling substituted for matching purposes.
    pub replacement: String,
    /// Byte span in the original source.
    pub span: Span,
}

/// Source text deliberately ignored outside a strong, contiguous calculator
/// candidate.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct IgnoredNaturalLanguageText {
    /// Exact source text that was not evaluated.
    pub text: String,
    /// Byte span in the original source.
    pub span: Span,
}

/// A legacy deterministic calculator interpretation suggestion.
///
/// v4 selects the strongest bounded candidate automatically, but this type is
/// retained so stored/client payloads that include suggested source remain
/// compatible.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NaturalLanguageCandidate {
    /// Strict SumSay expression the user may explicitly select.
    pub canonical_source: String,
    /// Concise reason this candidate was found.
    pub reason: String,
}

/// A transparent record of a recognized question envelope.
///
/// The calculation is always evaluated by the normal SumSay parser using
/// [`Self::normalized_source`]. Callers can render this alongside the original
/// input instead of treating prose removal as hidden magic.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct InputInterpretation {
    /// The exact documented question template that matched.
    pub template: NaturalLanguageTemplate,
    /// The strict SumSay expression derived from the question.
    pub normalized_source: String,
    /// Every documented question or operator rule used to derive the source.
    ///
    /// Older persisted results deserialize without this field, and strict
    /// expressions continue to omit it from serialized output.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<NaturalLanguageRule>,
    /// Match quality for the envelope itself. Existing stored results omit
    /// this field and deserialize as [`NaturalLanguageConfidence::Exact`].
    #[serde(default)]
    pub confidence: NaturalLanguageConfidence,
    /// At most two wrapper-only spelling corrections per statement.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub corrections: Vec<NaturalLanguageCorrection>,
    /// Arbitrary text ignored before a strong contiguous candidate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignored_preamble: Option<IgnoredNaturalLanguageText>,
    /// Arbitrary text ignored after a strong contiguous candidate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignored_suffix: Option<IgnoredNaturalLanguageText>,
    /// Any bounded prose fragments discarded from within a recovered natural
    /// language wrapper. Exact candidates and simple preamble/suffix recovery
    /// leave this empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ignored_fragments: Vec<IgnoredNaturalLanguageText>,
}

/// One statement-level interpretation within a multiline SumSay source.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StatementInterpretation {
    /// Zero-based top-level statement index in the original source.
    pub statement_index: usize,
    /// Trimmed original statement span, including a preserved assignment LHS
    /// when present.
    pub original_span: Span,
    /// The transparent interpretation for this statement.
    #[serde(flatten)]
    pub interpretation: InputInterpretation,
}

/// One segment of a source rewrite supplied to [`PreparedSource::apply_rewrite`].
///
/// `output` is a byte span in the replacement source, while `input` is the
/// corresponding byte span in the source before that replacement. Rewritten
/// operator punctuation should map to the entire source phrase it replaces.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SourceMapSegment {
    /// Span in the replacement source.
    pub output: Span,
    /// Matching span in the source before the replacement.
    pub input: Span,
}

impl SourceMapSegment {
    #[must_use]
    pub(crate) const fn new(output: Span, input: Span) -> Self {
        Self { output, input }
    }
}

#[derive(Clone, Debug)]
enum SpanMapping {
    Identity,
    /// The normalized expression is a contiguous original source slice.
    Offset {
        original_start: usize,
    },
    /// The normalized source reordered two original slices. A diagnostic still
    /// points at the original question, but cannot honestly claim a narrower
    /// contiguous range.
    WholeQuestion {
        span: Span,
    },
    /// A later rewrite supplied explicit output-to-input segments. The input
    /// spans have already been composed back to the original source.
    Segments {
        segments: Vec<SourceMapSegment>,
        fallback: Span,
    },
}

/// Internal source and diagnostic mapping used while evaluating a question.
#[derive(Clone, Debug)]
pub(crate) struct PreparedSource {
    source: String,
    interpretation: Option<InputInterpretation>,
    interpretations: Vec<StatementInterpretation>,
    mapping: SpanMapping,
    initial_diagnostic: Option<Diagnostic>,
}

impl PreparedSource {
    #[must_use]
    pub(crate) fn source(&self) -> &str {
        &self.source
    }

    #[must_use]
    pub(crate) fn interpretation(&self) -> Option<InputInterpretation> {
        self.interpretation.clone()
    }

    /// All statement-level natural-language interpretations in source order.
    ///
    /// [`Self::interpretation`] remains available for existing callers and is
    /// populated only when exactly one statement was rewritten.
    #[must_use]
    pub(crate) fn interpretations(&self) -> &[StatementInterpretation] {
        &self.interpretations
    }

    /// Whether the currently prepared source has more than one top-level
    /// statement. Newlines inside parentheses and statement delimiters inside
    /// strings are deliberately ignored by the shared statement splitter.
    #[must_use]
    pub(crate) fn is_multiline_program(&self) -> bool {
        top_level_statements(&self.source).len() > 1
    }

    /// Current top-level statement spans and their stable program indices.
    /// The spans refer to [`Self::source`] and must be translated before a
    /// later rewrite changes that source.
    #[must_use]
    pub(crate) fn statement_spans(&self) -> Vec<(usize, Span)> {
        top_level_statements(&self.source)
            .into_iter()
            .map(|statement| (statement.index, statement.content))
            .collect()
    }

    /// Seed statement-level interpretation records for a strict multiline
    /// program. The lexer uses this when only one statement contains natural
    /// operator vocabulary, so the legacy singular field is never attached
    /// to the whole program by mistake.
    pub(crate) fn add_statement_interpretations(
        &mut self,
        interpretations: impl IntoIterator<Item = StatementInterpretation>,
    ) {
        for interpretation in interpretations {
            if self
                .interpretations
                .iter()
                .all(|existing| existing.statement_index != interpretation.statement_index)
            {
                self.interpretations.push(interpretation);
            }
        }
        self.interpretations
            .sort_by_key(|interpretation| interpretation.statement_index);
        if self.is_multiline_program() && !self.interpretations.is_empty() {
            self.interpretation = None;
        }
    }

    /// A deterministic pre-lexing diagnostic, such as an ambiguous proximity
    /// match. Callers must return it before invoking the lexer.
    #[must_use]
    pub(crate) fn initial_diagnostic(&self) -> Option<Diagnostic> {
        self.initial_diagnostic.clone()
    }

    /// Translate a source span from the current prepared text back to the
    /// original user input. Lexer-side vocabulary recovery uses this before
    /// it replaces word operators with their strict spellings, so public
    /// correction metadata remains anchored to what the user actually typed.
    #[must_use]
    pub(crate) fn translate_source_span(&self, span: Span) -> Span {
        self.mapping.translate_span(span)
    }

    /// Record bounded, contextual spelling repairs that accompanied an
    /// otherwise documented natural-language rule.
    ///
    /// The caller supplies spans already translated to the original input.
    /// Corrections are deliberately additive: a question wrapper may have
    /// its own repair before the lexer repairs an operator inside its strict
    /// expression. A single edit is `high` confidence; two or more edits in
    /// one recovered phrase are surfaced as `best_effort`.
    pub(crate) fn add_corrections(
        &mut self,
        corrections: impl IntoIterator<Item = NaturalLanguageCorrection>,
        confidence: NaturalLanguageConfidence,
    ) {
        let corrections = corrections.into_iter().collect::<Vec<_>>();
        if corrections.is_empty() {
            return;
        }

        // A program that already has statement interpretations is refreshed
        // by the engine one statement at a time. Do not attach a global
        // correction here: it could make a correction in one statement look
        // as though it belonged to every statement.
        if self.is_multiline_program() || self.interpretations.len() > 1 {
            return;
        }

        let source = self.source.clone();
        let interpretation = self
            .interpretation
            .get_or_insert_with(|| InputInterpretation {
                template: NaturalLanguageTemplate::OperatorVocabulary,
                normalized_source: source,
                rules: Vec::new(),
                confidence: NaturalLanguageConfidence::Exact,
                corrections: Vec::new(),
                ignored_preamble: None,
                ignored_suffix: None,
                ignored_fragments: Vec::new(),
            });
        interpretation.corrections.extend(corrections);
        if matches!(confidence, NaturalLanguageConfidence::BestEffort)
            || (matches!(confidence, NaturalLanguageConfidence::High)
                && matches!(interpretation.confidence, NaturalLanguageConfidence::Exact))
        {
            interpretation.confidence = confidence;
        }
        if self.interpretations.len() == 1 {
            self.interpretations[0].interpretation = interpretation.clone();
        } else if self.interpretations.is_empty() {
            self.interpretations.push(StatementInterpretation {
                statement_index: 0,
                original_span: self.mapping.fallback_span(self.source.len()),
                interpretation: interpretation.clone(),
            });
        }
    }

    /// Append natural-language rules without changing the strict source.
    ///
    /// If the source did not have a question envelope, an operator-only
    /// interpretation is created. This lets the lexer-side vocabulary layer
    /// report its work through the same public result field.
    pub(crate) fn add_rules(&mut self, rules: impl IntoIterator<Item = NaturalLanguageRule>) {
        let rules = rules.into_iter().collect::<Vec<_>>();
        if rules.is_empty() {
            return;
        }
        if self.is_multiline_program() || self.interpretations.len() > 1 {
            // The legacy singular field deliberately remains absent for a
            // multi-statement source; callers use `input_interpretations`.
            // The engine refreshes each statement's local operator rules
            // separately after it canonicalizes its expression.
            return;
        }
        let source = self.source.clone();
        let interpretation = self
            .interpretation
            .get_or_insert_with(|| InputInterpretation {
                template: NaturalLanguageTemplate::OperatorVocabulary,
                normalized_source: source,
                rules: Vec::new(),
                confidence: NaturalLanguageConfidence::Exact,
                corrections: Vec::new(),
                ignored_preamble: None,
                ignored_suffix: None,
                ignored_fragments: Vec::new(),
            });
        interpretation.rules.extend(rules);
        if self.interpretations.len() == 1 {
            self.interpretations[0].interpretation = interpretation.clone();
        } else if self.interpretations.is_empty() {
            self.interpretations.push(StatementInterpretation {
                statement_index: 0,
                original_span: self.mapping.fallback_span(self.source.len()),
                interpretation: interpretation.clone(),
            });
        }
    }

    /// Change the interpretation family after a semantic rewrite while
    /// retaining the exact source, rules, and diagnostic mapping already
    /// collected for the statement.
    pub(crate) fn set_template(&mut self, template: NaturalLanguageTemplate) {
        if let Some(interpretation) = &mut self.interpretation {
            interpretation.template = template;
            if self.interpretations.len() == 1 {
                self.interpretations[0].interpretation = interpretation.clone();
            }
        }
    }

    /// Replace the human-facing canonical source without changing the source
    /// text or mappings used for parsing and diagnostics. This is useful for
    /// contextual postfix syntax, whose compact display spelling is not always
    /// a byte-for-byte parse rewrite with the same precedence.
    pub(crate) fn set_interpretation_normalized_source(&mut self, normalized_source: String) {
        if let Some(interpretation) = &mut self.interpretation {
            interpretation.normalized_source = normalized_source;
            if self.interpretations.len() == 1 {
                self.interpretations[0].interpretation = interpretation.clone();
            }
        }
    }

    /// Update the canonical source and local operator vocabulary for one
    /// statement after the engine has rewritten contextual infix phrases.
    pub(crate) fn update_statement_interpretation(
        &mut self,
        statement_index: usize,
        normalized_source: String,
        rules: impl IntoIterator<Item = NaturalLanguageRule>,
        corrections: impl IntoIterator<Item = NaturalLanguageCorrection>,
        confidence: NaturalLanguageConfidence,
    ) {
        let rules = rules.into_iter().collect::<Vec<_>>();
        let corrections = corrections.into_iter().collect::<Vec<_>>();
        if let Some(statement) = self
            .interpretations
            .iter_mut()
            .find(|statement| statement.statement_index == statement_index)
        {
            statement.interpretation.normalized_source = normalized_source;
            statement.interpretation.rules.extend(rules);
            statement.interpretation.corrections.extend(corrections);
            if matches!(confidence, NaturalLanguageConfidence::BestEffort)
                || (matches!(confidence, NaturalLanguageConfidence::High)
                    && matches!(
                        statement.interpretation.confidence,
                        NaturalLanguageConfidence::Exact
                    ))
            {
                statement.interpretation.confidence = confidence;
            }
        }
    }

    /// Replace the strict source after a deterministic rewrite and compose its
    /// byte mappings back to the original user input.
    ///
    /// The supplied segments must refer to the current [`Self::source`] before
    /// replacement. Invalid/incomplete segment sets deliberately fall back to
    /// the original question span instead of producing a false-precise
    /// diagnostic. Rules are appended in recognition order.
    pub(crate) fn apply_rewrite(
        &mut self,
        normalized_source: String,
        segments: impl IntoIterator<Item = SourceMapSegment>,
        rules: impl IntoIterator<Item = NaturalLanguageRule>,
    ) {
        let old_length = self.source.len();
        let fallback = self.mapping.fallback_span(old_length);
        let segments = segments
            .into_iter()
            .filter(|segment| {
                segment.output.start <= segment.output.end
                    && segment.output.end <= normalized_source.len()
                    && segment.input.start <= segment.input.end
                    && segment.input.end <= old_length
            })
            .map(|segment| SourceMapSegment {
                output: segment.output,
                input: self.mapping.translate_span(segment.input),
            })
            .collect::<Vec<_>>();

        self.source = normalized_source;
        self.mapping = if segments.is_empty() {
            SpanMapping::WholeQuestion { span: fallback }
        } else {
            SpanMapping::Segments { segments, fallback }
        };
        self.add_rules(rules);
        if let Some(interpretation) = &mut self.interpretation {
            interpretation.normalized_source = self.source.clone();
            if self.interpretations.len() == 1 {
                self.interpretations[0].interpretation = interpretation.clone();
            }
        }
    }

    #[must_use]
    pub(crate) fn translate_diagnostic(&self, mut diagnostic: Diagnostic) -> Diagnostic {
        diagnostic.span = self.mapping.translate_span(diagnostic.span);
        diagnostic
    }
}

impl SpanMapping {
    fn translate_span(&self, span: Span) -> Span {
        match self {
            Self::Identity => span,
            Self::Offset { original_start } => Span::new(
                original_start.saturating_add(span.start),
                original_start.saturating_add(span.end),
            ),
            Self::WholeQuestion { span } => *span,
            Self::Segments {
                segments,
                fallback: mapping_fallback,
            } => {
                let mut translated: Option<Span> = None;
                for segment in segments {
                    if spans_intersect(segment.output, span) {
                        let mapped = translate_segment_span(*segment, span);
                        translated = Some(match translated {
                            Some(existing) => existing.join(mapped),
                            None => mapped,
                        });
                    }
                }
                translated.unwrap_or(*mapping_fallback)
            }
        }
    }

    fn fallback_span(&self, source_length: usize) -> Span {
        match self {
            Self::Identity => Span::new(0, source_length),
            Self::Offset { original_start } => Span::new(
                *original_start,
                original_start.saturating_add(source_length),
            ),
            Self::WholeQuestion { span } => *span,
            Self::Segments { fallback, .. } => *fallback,
        }
    }

    /// Return the known output-to-input segments for a complete normalized
    /// statement. Program-level rewriting composes these with the statement's
    /// offset in the original program.
    fn source_segments(&self, source_length: usize) -> Vec<SourceMapSegment> {
        if source_length == 0 {
            return Vec::new();
        }
        let output = Span::new(0, source_length);
        match self {
            Self::Identity => vec![SourceMapSegment::new(output, output)],
            Self::Offset { original_start } => vec![SourceMapSegment::new(
                output,
                Span::new(
                    *original_start,
                    original_start.saturating_add(source_length),
                ),
            )],
            Self::WholeQuestion { span } => vec![SourceMapSegment::new(output, *span)],
            Self::Segments { segments, .. } => segments.clone(),
        }
    }
}

/// Map a diagnostic through one rewrite segment. Copied source slices retain
/// their byte-for-byte correspondence; a replacement whose length differs
/// from its original phrase deliberately maps to the full phrase instead.
fn translate_segment_span(segment: SourceMapSegment, span: Span) -> Span {
    let output_length = segment.output.end.saturating_sub(segment.output.start);
    let input_length = segment.input.end.saturating_sub(segment.input.start);
    if output_length != input_length {
        return segment.input;
    }

    let overlap_start = segment.output.start.max(span.start);
    let overlap_end = segment.output.end.min(span.end);
    let offset_start = overlap_start.saturating_sub(segment.output.start);
    let offset_end = overlap_end.saturating_sub(segment.output.start);
    Span::new(
        segment.input.start.saturating_add(offset_start),
        segment.input.start.saturating_add(offset_end),
    )
}

fn spans_intersect(left: Span, right: Span) -> bool {
    if right.start == right.end {
        return left.start <= right.start && right.start <= left.end;
    }
    left.start < right.end && right.start < left.end
}

/// Prepare a complete SumSay program for the strict evaluator.
///
/// Natural-language candidates are considered independently in each top-level
/// statement. Newlines, semicolons, comments, assignments, strings, and
/// parentheses therefore retain their existing program meaning rather than
/// becoming a fuzzy prose-search domain.
#[must_use]
pub(crate) fn prepare_source(source: &str) -> PreparedSource {
    prepare_program_source(source)
}

/// v2-compatible exact preparation for one isolated statement.
///
/// The v3 program wrapper calls this after it has selected a contiguous
/// candidate. Keeping the exact forms separate makes it impossible for a
/// proximity search to change an otherwise strict source such as `1 m to cm`.
fn prepare_exact_source(source: &str) -> PreparedSource {
    let (mut start, mut end) = trim_range(source, 0, source.len());
    if start == end {
        return identity(source);
    }
    if source[start..end].contains(['\r', '\n', ';']) {
        return identity(source);
    }
    let end_before_question_marks = end;
    end = strip_terminal_question_marks(source, start, end);
    let has_terminal_question_mark = end != end_before_question_marks;
    (start, end) = trim_range(source, start, end);
    if start == end {
        return identity(source);
    }

    let question_start = start;
    let (after_courtesy, courtesy_rule) = strip_polite_prefix(source, start, end);
    start = after_courtesy;
    (start, end) = trim_range(source, start, end);
    if start == end {
        return identity(source);
    }

    let base_rules = courtesy_rule.into_iter().collect::<Vec<_>>();

    if let Some(prepared) =
        prepare_temporal_question(source, question_start, start, end, &base_rules)
    {
        return prepared;
    }

    if let Some(prepared) =
        prepare_source_target_conversion(source, question_start, start, end, &base_rules)
    {
        return prepared;
    }

    if let Some(prepared) =
        prepare_how_many_equal_question(source, question_start, start, end, &base_rules)
    {
        return prepared;
    }

    if let Some(prepared) =
        prepare_how_many_question(source, question_start, start, end, &base_rules)
    {
        return prepared;
    }

    for (prefix, template) in [
        ("what does ", NaturalLanguageTemplate::WhatDoesEqual),
        ("how much does ", NaturalLanguageTemplate::HowMuchDoesEqual),
    ] {
        if let Some(prepared) = prepare_equal_question(
            source,
            question_start,
            start,
            end,
            prefix,
            template,
            &base_rules,
        ) {
            return prepared;
        }
    }

    if let Some(prepared) =
        prepare_converted_question(source, question_start, start, end, &base_rules)
    {
        return prepared;
    }

    for (prefix, template) in QUESTION_PREFIXES {
        if let Some(body_start) = strip_ascii_prefix(source, start, end, prefix) {
            let (body_start, body_end) = trim_range(source, body_start, end);
            if body_start < body_end {
                return prepare_prefixed_question(
                    source,
                    question_start,
                    body_start,
                    body_end,
                    *template,
                    rules_for_template(*template, &base_rules),
                );
            }
        }
    }

    // A normal SumSay expression is also a useful direct question when it
    // has only terminal punctuation. This deliberately removes no words,
    // unlike the documented envelope forms above.
    if has_terminal_question_mark && courtesy_rule.is_none() {
        return prepare_prefixed_question(
            source,
            question_start,
            start,
            end,
            NaturalLanguageTemplate::ExpressionQuestion,
            vec![NaturalLanguageRule::QuestionExpression],
        );
    }

    identity(source)
}

#[derive(Clone, Copy, Debug)]
struct StatementSlice {
    index: usize,
    content: Span,
    has_comment: bool,
}

#[derive(Clone, Debug)]
struct StatementTransform {
    replacement: Span,
    candidate: Span,
    normalized_source: String,
    /// The local mapping produced while normalizing the candidate. Exact
    /// question envelopes often discard only a prefix, so retaining this map
    /// lets program assembly preserve a precise diagnostic span instead of
    /// mapping the entire rewritten statement back to its question.
    mapping: Option<SpanMapping>,
    statement: StatementInterpretation,
}

/// Prepare exact envelopes statement-by-statement and retain the full source
/// program. The proximity phase below extends this with bounded outer-prose
/// matching; keeping this assembly separate makes source-map composition
/// explicit and keeps assignment LHS text untouched.
fn prepare_program_source(source: &str) -> PreparedSource {
    let statements = top_level_statements(source);
    let is_multiline_program = statements.len() > 1;
    if let [statement] = statements.as_slice()
        && !statement.has_comment
        && statement_candidate_span(source, statement.content) == Some(statement.content)
    {
        let exact = prepare_candidate_source(source);
        // An already-valid exact envelope can retain its local mapping. A
        // malformed envelope must continue through statement preparation:
        // the proximity layer may repair one closed-vocabulary wrapper typo,
        // and the composed program map retains an exact diagnostic span when
        // no such high-confidence candidate exists.
        if exact.interpretation().is_some()
            && strict_source_is_valid(exact.source(), &UnitCatalog::standard())
        {
            return exact;
        }
        if exact.interpretation().is_some() {
            // Keep the historical whitespace-trimming behavior for one
            // exact question whose strict body is invalid (for example an
            // unknown unit), but give the typo-aware proximity matcher one
            // chance to produce a valid canonical candidate first.
            match prepare_proximity_statement(
                source,
                *statement,
                statement.content,
                &UnitCatalog::standard(),
            ) {
                ProximityPreparation::Match(transform) => {
                    return prepared_single_proximity(*transform);
                }
                ProximityPreparation::NoMatch => return exact,
            }
        }
    }
    let mut transforms = Vec::new();
    let catalog = UnitCatalog::standard();

    for statement in statements {
        if statement.has_comment {
            continue;
        }
        let Some(replacement) = statement_candidate_span(source, statement.content) else {
            continue;
        };
        let exact = prepare_exact_statement(source, statement, replacement);
        if exact
            .as_ref()
            .is_some_and(|transform| strict_source_is_valid(&transform.normalized_source, &catalog))
        {
            transforms.push(exact.expect("checked as present"));
            continue;
        }

        match prepare_proximity_statement(source, statement, replacement, &catalog) {
            ProximityPreparation::NoMatch => {
                // Preserve v2's transparent wrapper behavior for malformed
                // exact questions. The strict parser will produce its normal
                // diagnostic rather than making the wrapper disappear.
                if let Some(transform) = exact {
                    transforms.push(transform);
                }
            }
            ProximityPreparation::Match(transform) => transforms.push(*transform),
        }
    }

    if transforms.is_empty() {
        return identity(source);
    }

    let mut normalized_source = String::with_capacity(source.len());
    let mut segments = Vec::with_capacity(transforms.len().saturating_mul(2).saturating_add(1));
    let mut input_cursor = 0;
    let mut interpretations = Vec::with_capacity(transforms.len());
    for transform in transforms {
        push_program_segment(
            source,
            &mut normalized_source,
            &mut segments,
            Span::new(input_cursor, transform.replacement.start),
            None,
        );
        if let Some(mapping) = &transform.mapping {
            push_mapped_program_segment(
                &mut normalized_source,
                &mut segments,
                transform.candidate,
                &transform.normalized_source,
                mapping,
            );
        } else {
            push_program_segment(
                source,
                &mut normalized_source,
                &mut segments,
                transform.candidate,
                Some(&transform.normalized_source),
            );
        }
        input_cursor = transform.replacement.end;
        interpretations.push(transform.statement);
    }
    push_program_segment(
        source,
        &mut normalized_source,
        &mut segments,
        Span::new(input_cursor, source.len()),
        None,
    );

    let interpretation = (!is_multiline_program && interpretations.len() == 1)
        .then(|| interpretations[0].interpretation.clone());
    PreparedSource {
        source: normalized_source,
        interpretation,
        interpretations,
        mapping: SpanMapping::Segments {
            segments,
            fallback: Span::new(0, source.len()),
        },
        initial_diagnostic: None,
    }
}

fn prepare_exact_statement(
    source: &str,
    statement: StatementSlice,
    replacement: Span,
) -> Option<StatementTransform> {
    let prepared = prepare_candidate_source(&source[replacement.start..replacement.end]);
    let mut interpretation = prepared.interpretation()?;
    // Statement preparation works on a slice of the original program. Public
    // correction and ignored-text spans produced inside that slice must be
    // lifted back into program coordinates before the statement record is
    // returned to callers.
    offset_interpretation_spans(&mut interpretation, replacement.start);
    interpretation.normalized_source = prepared.source().to_owned();
    Some(StatementTransform {
        replacement,
        candidate: replacement,
        normalized_source: prepared.source().to_owned(),
        mapping: Some(prepared.mapping.clone()),
        statement: StatementInterpretation {
            statement_index: statement.index,
            original_span: statement.content,
            interpretation,
        },
    })
}

fn offset_interpretation_spans(interpretation: &mut InputInterpretation, offset: usize) {
    for correction in &mut interpretation.corrections {
        correction.span = offset_span(correction.span, offset);
    }
    if let Some(ignored) = &mut interpretation.ignored_preamble {
        ignored.span = offset_span(ignored.span, offset);
    }
    if let Some(ignored) = &mut interpretation.ignored_suffix {
        ignored.span = offset_span(ignored.span, offset);
    }
    for ignored in &mut interpretation.ignored_fragments {
        ignored.span = offset_span(ignored.span, offset);
    }
}

/// Assemble a one-statement proximity match without retaining surrounding
/// blank padding. Proximity rewrites may reorder or correct wrapper text, so
/// diagnostics conservatively refer to the selected original candidate rather
/// than claiming a byte-for-byte map that does not exist.
fn prepared_single_proximity(transform: StatementTransform) -> PreparedSource {
    let interpretation = transform.statement.interpretation.clone();
    PreparedSource {
        source: transform.normalized_source,
        interpretation: Some(interpretation),
        interpretations: vec![transform.statement],
        mapping: SpanMapping::WholeQuestion {
            span: transform.candidate,
        },
        initial_diagnostic: None,
    }
}

fn prepare_candidate_source(source: &str) -> PreparedSource {
    let mut prepared = prepare_exact_source(source);
    if let Some(temporal_source) = normalize_concise_temporal_phrase(prepared.source()) {
        if prepared.interpretation().is_none() {
            return interpreted(
                temporal_source,
                NaturalLanguageTemplate::SemanticTemporal,
                vec![NaturalLanguageRule::SemanticRelativeTemporal],
                SpanMapping::WholeQuestion {
                    span: Span::new(0, source.len()),
                },
            );
        }
        prepared.apply_rewrite(
            temporal_source,
            [],
            [NaturalLanguageRule::SemanticRelativeTemporal],
        );
        prepared.set_template(NaturalLanguageTemplate::SemanticTemporal);
        return prepared;
    }
    if let Some(temporal_source) = normalize_relative_temporal_phrase(prepared.source()) {
        if prepared.interpretation().is_none() {
            return interpreted(
                temporal_source,
                NaturalLanguageTemplate::SemanticTemporal,
                vec![NaturalLanguageRule::SemanticRelativeTemporal],
                SpanMapping::WholeQuestion {
                    span: Span::new(0, source.len()),
                },
            );
        }
        prepared.apply_rewrite(
            temporal_source,
            [],
            [NaturalLanguageRule::SemanticRelativeTemporal],
        );
        prepared.set_template(NaturalLanguageTemplate::SemanticTemporal);
        return prepared;
    }
    let (rewrite, corrections) = if let Some(rewrite) = prepare_semantic_phrase(prepared.source()) {
        (rewrite, Vec::new())
    } else if let Some(fuzzy) = prepare_fuzzy_semantic_phrase(prepared.source()) {
        (fuzzy.rewrite, fuzzy.corrections)
    } else {
        return prepared;
    };
    let correction_edits = corrections
        .iter()
        .map(|correction| correction.edits)
        .sum::<usize>();
    let correction_confidence = if correction_edits > 1 || corrections.len() > 1 {
        NaturalLanguageConfidence::BestEffort
    } else {
        NaturalLanguageConfidence::High
    };
    let corrections = corrections
        .into_iter()
        .map(|correction| NaturalLanguageCorrection {
            original: correction.original,
            replacement: correction.replacement,
            span: prepared.translate_source_span(correction.span),
        })
        .collect::<Vec<_>>();
    let template = template_for_semantic_kind(rewrite.kind);
    let rules = rewrite
        .rules
        .into_iter()
        .map(natural_language_rule_for_semantic)
        .collect::<Vec<_>>();
    if prepared.interpretation().is_none() {
        let mut output = interpreted(
            rewrite.canonical_source,
            template,
            rules,
            SpanMapping::WholeQuestion {
                span: Span::new(0, source.len()),
            },
        );
        output.add_corrections(corrections, correction_confidence);
        return output;
    }
    prepared.apply_rewrite(rewrite.canonical_source, [], rules);
    prepared.set_template(template);
    prepared.add_corrections(corrections, correction_confidence);
    prepared
}

/// A few unambiguous noun phrases make the concise temporal surface feel like
/// a calculator rather than an API. They deliberately lower only to existing
/// `time` / `today` syntax; place lookup, clock snapshots, and errors remain
/// entirely in the strict evaluator.
fn normalize_concise_temporal_phrase(source: &str) -> Option<String> {
    let source = source.trim();
    for (prefix, canonical) in [
        ("current time in ", "time in "),
        ("the current time in ", "time in "),
        ("current date in ", "today in "),
        ("the current date in ", "today in "),
    ] {
        let Some(remainder) = strip_ascii_prefix(source, 0, source.len(), prefix) else {
            continue;
        };
        let remainder = source[remainder..].trim();
        if !remainder.is_empty() {
            return Some(format!("{canonical}{remainder}"));
        }
    }
    for (phrase, canonical) in [
        ("current time", "time"),
        ("the current time", "time"),
        ("current date", "today"),
        ("the current date", "today"),
        ("today's date", "today"),
    ] {
        if equals_ascii_case_insensitive(source, phrase) {
            return Some(canonical.to_owned());
        }
    }
    None
}

fn normalize_relative_temporal_phrase(source: &str) -> Option<String> {
    let source = source.trim();
    for connector in [" from ", " after "] {
        let Some((duration, base)) = split_ascii_phrase(source, connector) else {
            continue;
        };
        let duration = duration.trim();
        let base = base.trim();
        if is_relative_temporal_duration(duration) && is_relative_temporal_anchor(base) {
            return Some(format!("{base} + {duration}"));
        }
    }
    for suffix in [" days ago", " day ago"] {
        let Some(duration) = strip_ascii_suffix(source, suffix) else {
            continue;
        };
        let duration = duration.trim();
        if duration
            .chars()
            .next()
            .is_some_and(|character| character.is_ascii_digit())
        {
            return Some(format!("today - {duration} day"));
        }
    }
    None
}

fn is_relative_temporal_anchor(source: &str) -> bool {
    matches!(
        source.to_ascii_lowercase().as_str(),
        "today" | "tomorrow" | "yesterday" | "now"
    )
}

fn is_relative_temporal_duration(source: &str) -> bool {
    let Some(first) = source.chars().next() else {
        return false;
    };
    if !first.is_ascii_digit() {
        return false;
    }
    let lower = source.to_ascii_lowercase();
    [
        " second", " seconds", " minute", " minutes", " hour", " hours", " day", " days", " week",
        " weeks", " month", " months", " year", " years",
    ]
    .iter()
    .any(|unit| lower.ends_with(unit))
}

fn template_for_semantic_kind(kind: SemanticPhraseKind) -> NaturalLanguageTemplate {
    match kind {
        SemanticPhraseKind::Arithmetic => NaturalLanguageTemplate::SemanticArithmetic,
        SemanticPhraseKind::Function => NaturalLanguageTemplate::SemanticFunction,
        SemanticPhraseKind::Percentage => NaturalLanguageTemplate::SemanticPercentage,
        SemanticPhraseKind::Programmer => NaturalLanguageTemplate::SemanticProgrammer,
        SemanticPhraseKind::Display => NaturalLanguageTemplate::SemanticDisplay,
    }
}

fn natural_language_rule_for_semantic(rule: SemanticPhraseRule) -> NaturalLanguageRule {
    match rule {
        SemanticPhraseRule::SumOf => NaturalLanguageRule::SemanticSumOf,
        SemanticPhraseRule::DifferenceOf => NaturalLanguageRule::SemanticDifferenceOf,
        SemanticPhraseRule::DifferenceBetween => NaturalLanguageRule::SemanticDifferenceBetween,
        SemanticPhraseRule::ProductOf => NaturalLanguageRule::SemanticProductOf,
        SemanticPhraseRule::QuotientOf => NaturalLanguageRule::SemanticQuotientOf,
        SemanticPhraseRule::AddTo => NaturalLanguageRule::SemanticAddTo,
        SemanticPhraseRule::SubtractFrom => NaturalLanguageRule::SemanticSubtractFrom,
        SemanticPhraseRule::MultiplyBy => NaturalLanguageRule::SemanticMultiplyBy,
        SemanticPhraseRule::DivideBy => NaturalLanguageRule::SemanticDivideBy,
        SemanticPhraseRule::SquareRoot => NaturalLanguageRule::SemanticSquareRoot,
        SemanticPhraseRule::CubeRoot => NaturalLanguageRule::SemanticCubeRoot,
        SemanticPhraseRule::OrdinalRoot => NaturalLanguageRule::SemanticOrdinalRoot,
        SemanticPhraseRule::NaturalLog => NaturalLanguageRule::SemanticNaturalLog,
        SemanticPhraseRule::LogBase => NaturalLanguageRule::SemanticLogBase,
        SemanticPhraseRule::FunctionAlias => NaturalLanguageRule::SemanticFunctionAlias,
        SemanticPhraseRule::LogarithmicRatioFunction => {
            NaturalLanguageRule::SemanticLogarithmicRatioFunction
        }
        SemanticPhraseRule::MinimumOf => NaturalLanguageRule::SemanticMinimumOf,
        SemanticPhraseRule::MaximumOf => NaturalLanguageRule::SemanticMaximumOf,
        SemanticPhraseRule::PowerOf => NaturalLanguageRule::SemanticPowerOf,
        SemanticPhraseRule::RaiseToPower => NaturalLanguageRule::SemanticRaiseToPower,
        SemanticPhraseRule::Exponential => NaturalLanguageRule::SemanticExponential,
        SemanticPhraseRule::ExponentialBase2 => NaturalLanguageRule::SemanticExponentialBase2,
        SemanticPhraseRule::ExponentialBase10 => NaturalLanguageRule::SemanticExponentialBase10,
        SemanticPhraseRule::PercentIncreaseBy => NaturalLanguageRule::SemanticPercentIncreaseBy,
        SemanticPhraseRule::PercentDecreaseBy => NaturalLanguageRule::SemanticPercentDecreaseBy,
        SemanticPhraseRule::PercentReduceBy => NaturalLanguageRule::SemanticPercentReduceBy,
        SemanticPhraseRule::PercentIncreaseFrom => NaturalLanguageRule::SemanticPercentIncreaseFrom,
        SemanticPhraseRule::PercentDecreaseFrom => NaturalLanguageRule::SemanticPercentDecreaseFrom,
        SemanticPhraseRule::PercentReductionFrom => {
            NaturalLanguageRule::SemanticPercentReductionFrom
        }
        SemanticPhraseRule::PercentWhatOf => NaturalLanguageRule::SemanticPercentWhatOf,
        SemanticPhraseRule::PercentWhatOn => NaturalLanguageRule::SemanticPercentWhatOn,
        SemanticPhraseRule::PercentWhatOff => NaturalLanguageRule::SemanticPercentWhatOff,
        SemanticPhraseRule::LeftShift => NaturalLanguageRule::SemanticLeftShift,
        SemanticPhraseRule::RightShift => NaturalLanguageRule::SemanticRightShift,
        SemanticPhraseRule::BitwiseAndOf => NaturalLanguageRule::SemanticBitwiseAndOf,
        SemanticPhraseRule::BitwiseOrOf => NaturalLanguageRule::SemanticBitwiseOrOf,
        SemanticPhraseRule::BitwiseXorOf => NaturalLanguageRule::SemanticBitwiseXorOf,
        SemanticPhraseRule::FormatBinary => NaturalLanguageRule::SemanticFormatBinary,
        SemanticPhraseRule::FormatOctal => NaturalLanguageRule::SemanticFormatOctal,
        SemanticPhraseRule::FormatDecimal => NaturalLanguageRule::SemanticFormatDecimal,
        SemanticPhraseRule::FormatHexadecimal => NaturalLanguageRule::SemanticFormatHexadecimal,
        SemanticPhraseRule::FormatScientific => NaturalLanguageRule::SemanticFormatScientific,
    }
}

enum ProximityPreparation {
    NoMatch,
    Match(Box<StatementTransform>),
}

const MAX_PROXIMITY_ANCHORS: usize = 24;
const MAX_PROXIMITY_ENDS_PER_ANCHOR: usize = 12;
const MAX_WRAPPER_CORRECTIONS: usize = 2;
const MAX_WRAPPER_CORRECTION_EDITS: usize = 2;

#[derive(Clone, Debug)]
struct ProximityMatch {
    transform: StatementTransform,
    score: i32,
    correction_edits: usize,
    ignored_bytes: usize,
    candidate_bytes: usize,
}

#[derive(Clone, Debug)]
struct WrapperCorrection {
    original: String,
    replacement: String,
    span: Span,
    edits: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ProximityCandidate {
    span: Span,
    /// The candidate stopped immediately before a recognized terminal
    /// courtesy closing such as `, thanks!`.
    has_courtesy_suffix: bool,
}

/// Find a bounded, contiguous calculator fragment headed by a documented
/// intent word. A candidate must normalize into strict, parseable SumSay
/// source; arbitrary words are never removed from inside that candidate.
fn prepare_proximity_statement(
    source: &str,
    statement: StatementSlice,
    replacement: Span,
    catalog: &UnitCatalog,
) -> ProximityPreparation {
    let mut matches = Vec::new();
    for candidate in proximity_candidate_ranges(source, replacement) {
        if candidate.span.start > replacement.start
            && !is_ignorable_outer_prose(&source[replacement.start..candidate.span.start])
        {
            continue;
        }
        let Some(found) =
            prepare_proximity_candidate(source, statement, replacement, candidate, catalog)
        else {
            continue;
        };
        if let Some(existing) = matches.iter_mut().find(|existing: &&mut ProximityMatch| {
            existing.transform.normalized_source == found.transform.normalized_source
        }) {
            if proximity_match_precedes(&found, existing) {
                *existing = found;
            }
        } else {
            matches.push(found);
        }
    }

    if matches.is_empty() {
        return ProximityPreparation::NoMatch;
    }
    matches.sort_by(|left, right| {
        if proximity_match_precedes(left, right) {
            core::cmp::Ordering::Less
        } else if proximity_match_precedes(right, left) {
            core::cmp::Ordering::Greater
        } else {
            core::cmp::Ordering::Equal
        }
    });
    let best = matches.remove(0);
    ProximityPreparation::Match(Box::new(best.transform))
}

/// Select one transparent natural-language candidate deterministically. The
/// primary score encodes grammar evidence and recovery cost. Ties prefer fewer
/// typo edits, a longer valid query, less discarded prose, then stable source
/// order and canonical text; no speculative ambiguity is surfaced to callers.
fn proximity_match_precedes(left: &ProximityMatch, right: &ProximityMatch) -> bool {
    right
        .score
        .cmp(&left.score)
        .then_with(|| left.correction_edits.cmp(&right.correction_edits))
        .then_with(|| right.candidate_bytes.cmp(&left.candidate_bytes))
        .then_with(|| left.ignored_bytes.cmp(&right.ignored_bytes))
        .then_with(|| {
            left.transform
                .candidate
                .start
                .cmp(&right.transform.candidate.start)
        })
        .then_with(|| {
            left.transform
                .normalized_source
                .cmp(&right.transform.normalized_source)
        })
        .is_lt()
}

/// A discarded preamble must look like prose, not the beginning of a SumSay
/// expression. This stops a natural anchor such as `what` from being pulled
/// out of an existing strict phrase like `5% of what is 6`.
fn is_ignorable_outer_prose(source: &str) -> bool {
    !source.chars().any(|character| {
        character.is_ascii_digit()
            || matches!(
                character,
                '+' | '-' | '*' | '/' | '^' | '%' | '<' | '>' | '&' | '|' | '=' | '(' | ')' | '"'
            )
    })
}

fn prepare_proximity_candidate(
    source: &str,
    statement: StatementSlice,
    replacement: Span,
    candidate: ProximityCandidate,
    catalog: &UnitCatalog,
) -> Option<ProximityMatch> {
    let raw = source.get(candidate.span.start..candidate.span.end)?;
    let (corrected, corrections) = correct_wrapper_terms(raw)?;
    let normalized_wrapper = normalize_proximity_wrapper(&corrected);
    let prepared = prepare_candidate_source(&normalized_wrapper);
    let mut interpretation = prepared.interpretation()?;
    if !strict_source_is_valid(prepared.source(), catalog) {
        return None;
    }

    let correction_edits = corrections
        .iter()
        .map(|correction| correction.edits)
        .sum::<usize>();
    interpretation.confidence = if correction_edits > 1
        || corrections.len() > 1
        || !interpretation.ignored_fragments.is_empty()
    {
        NaturalLanguageConfidence::BestEffort
    } else {
        NaturalLanguageConfidence::High
    };
    for correction in corrections {
        interpretation.corrections.push(NaturalLanguageCorrection {
            original: correction.original,
            replacement: correction.replacement,
            span: Span::new(
                candidate.span.start.saturating_add(correction.span.start),
                candidate.span.start.saturating_add(correction.span.end),
            ),
        });
    }
    if replacement.start < candidate.span.start {
        interpretation.ignored_preamble = Some(IgnoredNaturalLanguageText {
            text: source[replacement.start..candidate.span.start].to_owned(),
            span: Span::new(replacement.start, candidate.span.start),
        });
    }
    if candidate.span.end < replacement.end {
        interpretation.ignored_suffix = Some(IgnoredNaturalLanguageText {
            text: source[candidate.span.end..replacement.end].to_owned(),
            span: Span::new(candidate.span.end, replacement.end),
        });
    }
    interpretation.normalized_source = prepared.source().to_owned();

    // A parser-valid documented wrapper is the baseline. Favor one with more
    // exact grammar evidence, then account for bounded recovery work. A known
    // terminal courtesy closing is evidence that the shorter candidate is the
    // user's complete query rather than an omitted expression operand.
    let mut score = 120_i32 + i32::try_from(interpretation.rules.len()).unwrap_or(i32::MAX);
    score -= i32::try_from(correction_edits.saturating_mul(12)).unwrap_or(i32::MAX);
    if interpretation.ignored_preamble.is_some() {
        score -= 4;
    }
    if interpretation.ignored_suffix.is_some() {
        if candidate.has_courtesy_suffix {
            score += 20;
        } else {
            score -= 6;
        }
    }
    let ignored_bytes = replacement
        .end
        .saturating_sub(replacement.start)
        .saturating_sub(candidate.span.end.saturating_sub(candidate.span.start));
    score -= i32::try_from(ignored_bytes / 48).unwrap_or(i32::MAX);
    Some(ProximityMatch {
        transform: StatementTransform {
            replacement,
            candidate: candidate.span,
            normalized_source: prepared.source().to_owned(),
            // Proximity candidates may have typo corrections and ignored
            // surrounding prose. Their local exact map refers to the
            // corrected wrapper rather than the original text, so a whole
            // candidate mapping is the only honest fallback here.
            mapping: None,
            statement: StatementInterpretation {
                statement_index: statement.index,
                original_span: statement.content,
                interpretation,
            },
        },
        score,
        correction_edits,
        ignored_bytes,
        candidate_bytes: candidate.span.end.saturating_sub(candidate.span.start),
    })
}

fn proximity_candidate_ranges(source: &str, replacement: Span) -> Vec<ProximityCandidate> {
    let mut starts = Vec::new();
    for word in ascii_word_spans(&source[replacement.start..replacement.end]) {
        let spelling = &source[replacement.start + word.start..replacement.start + word.end];
        if is_proximity_anchor(spelling) {
            starts.push(replacement.start + word.start);
            if starts.len() == MAX_PROXIMITY_ANCHORS {
                break;
            }
        }
    }

    let mut ranges = Vec::new();
    for start in starts {
        for candidate_end in proximity_candidate_ends(source, start, replacement.end)
            .into_iter()
            .take(MAX_PROXIMITY_ENDS_PER_ANCHOR)
        {
            let (start, end) = trim_range(source, start, candidate_end.end);
            if start < end {
                let candidate = ProximityCandidate {
                    span: Span::new(start, end),
                    has_courtesy_suffix: candidate_end.has_courtesy_suffix,
                };
                if let Some(existing) = ranges
                    .iter_mut()
                    .find(|existing: &&mut ProximityCandidate| existing.span == candidate.span)
                {
                    existing.has_courtesy_suffix |= candidate.has_courtesy_suffix;
                } else {
                    ranges.push(candidate);
                }
            }
        }
    }
    ranges
}

fn is_proximity_anchor(word: &str) -> bool {
    const ANCHORS: &[&str] = &[
        "what",
        "how",
        "convert",
        "conversion",
        "equivalent",
        "calculate",
        "compute",
        "solve",
        "work",
        "evaluate",
        "give",
        "sum",
        "total",
        "difference",
        "product",
        "quotient",
        "add",
        "subtract",
        "multiply",
        "divide",
        "square",
        "cube",
        "natural",
        "log",
        "logarithm",
        "absolute",
        "floor",
        "ceiling",
        "ceil",
        "round",
        "factorial",
        "sine",
        "sin",
        "cosine",
        "cos",
        "tangent",
        "tan",
        "secant",
        "sec",
        "cosecant",
        "cosec",
        "csc",
        "cotangent",
        "cot",
        "arcsine",
        "arcsin",
        "asin",
        "arccosine",
        "arccos",
        "acos",
        "arctangent",
        "arctan",
        "atan",
        "hyperbolic",
        "sinh",
        "cosh",
        "tanh",
        "nepers",
        "bels",
        "decibels",
        "amplitude",
        "power",
        "increase",
        "decrease",
        "reduce",
        "percent",
        "percentage",
        "left",
        "right",
        "bitwise",
        "exclusive",
        "format",
        "display",
        "show",
        "render",
        "binary",
        "octal",
        "decimal",
        "hexadecimal",
        "scientific",
        "current",
        "time",
        "date",
    ];
    let lower = word.to_ascii_lowercase();
    ANCHORS.iter().any(|anchor| lower == *anchor) || is_fuzzy_query_lead(&lower)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ProximityCandidateEnd {
    end: usize,
    has_courtesy_suffix: bool,
}

fn proximity_candidate_ends(
    source: &str,
    start: usize,
    statement_end: usize,
) -> Vec<ProximityCandidateEnd> {
    let mut ends = vec![ProximityCandidateEnd {
        end: statement_end,
        has_courtesy_suffix: false,
    }];
    let slice = &source[start..statement_end];
    let mut cursor = 0;
    while cursor < slice.len() {
        let character = slice[cursor..]
            .chars()
            .next()
            .expect("cursor stays at a UTF-8 boundary");
        if matches!(character, '?' | '!') {
            let end = start + cursor + character.len_utf8();
            ends.push(ProximityCandidateEnd {
                end,
                has_courtesy_suffix: false,
            });
        }
        cursor += character.len_utf8();
    }

    for end in terminal_courtesy_candidate_ends(source, start, statement_end) {
        ends.push(ProximityCandidateEnd {
            end,
            has_courtesy_suffix: true,
        });
    }
    ends.sort_by(|left, right| {
        right
            .has_courtesy_suffix
            .cmp(&left.has_courtesy_suffix)
            .then_with(|| right.end.cmp(&left.end))
    });
    ends.dedup_by(|left, right| {
        if left.end == right.end {
            left.has_courtesy_suffix |= right.has_courtesy_suffix;
            true
        } else {
            false
        }
    });
    ends
}

/// Closed terminal courtesies are deliberately recognized only at the end of
/// a strong natural-language request. This prevents a calculator variable
/// named `thanks` from disappearing from ordinary strict SumSay source.
fn terminal_courtesy_candidate_ends(source: &str, start: usize, end: usize) -> Vec<usize> {
    let Some(candidate_end) = terminal_courtesy_chain_start(source, start, end) else {
        return Vec::new();
    };
    if candidate_end > start && has_courtesy_query_context(source, start, candidate_end, end) {
        vec![candidate_end]
    } else {
        Vec::new()
    }
}

/// Strip one or more adjacent terminal courtesies as a single closing. This
/// handles conversational tails such as `please thanks` and `thanks, please`
/// without accidentally passing an earlier courtesy word into an arithmetic
/// list as though it were a variable.
fn terminal_courtesy_chain_start(source: &str, start: usize, end: usize) -> Option<usize> {
    const CLOSINGS: &[&str] = &[
        "thank you",
        "right now",
        "for me",
        "thanks",
        "please",
        "thx",
    ];

    let mut cursor = trim_terminal_courtesy_punctuation(source, start, end);
    let mut found = false;
    loop {
        let closing = CLOSINGS.iter().find(|closing| {
            let Some(closing_start) = cursor.checked_sub(closing.len()) else {
                return false;
            };
            source
                .get(closing_start..cursor)
                .is_some_and(|text| text.eq_ignore_ascii_case(closing))
                && has_ascii_word_boundaries(source, closing_start, cursor)
        });
        let Some(closing) = closing else {
            break;
        };
        found = true;
        let closing_start = cursor - closing.len();
        cursor = trim_courtesy_separator(source, start, closing_start);
    }
    found.then_some(cursor)
}

fn has_ascii_word_boundaries(source: &str, start: usize, end: usize) -> bool {
    let bytes = source.as_bytes();
    let before_is_word = start
        .checked_sub(1)
        .and_then(|index| bytes.get(index))
        .is_some_and(u8::is_ascii_alphanumeric);
    let after_is_word = bytes.get(end).is_some_and(u8::is_ascii_alphanumeric);
    !before_is_word && !after_is_word
}

fn trim_terminal_courtesy_punctuation(source: &str, start: usize, mut end: usize) -> usize {
    while end > start {
        let character = source[..end]
            .chars()
            .next_back()
            .expect("non-empty bounded source slice");
        if character.is_whitespace() || matches!(character, '?' | '!' | '.' | ',') {
            end -= character.len_utf8();
        } else {
            break;
        }
    }
    end
}

fn trim_courtesy_separator(source: &str, start: usize, mut end: usize) -> usize {
    while end > start {
        let character = source[..end]
            .chars()
            .next_back()
            .expect("non-empty bounded source slice");
        if character.is_whitespace() || matches!(character, ',' | ':' | ';' | '-' | '\u{2014}') {
            end -= character.len_utf8();
        } else {
            break;
        }
    }
    end
}

fn has_courtesy_query_context(
    source: &str,
    start: usize,
    candidate_end: usize,
    statement_end: usize,
) -> bool {
    if source[candidate_end..statement_end]
        .chars()
        .any(|character| matches!(character, '?' | '!'))
    {
        return true;
    }
    ascii_word_spans(&source[start..candidate_end])
        .into_iter()
        .map(|span| &source[start + span.start..start + span.end])
        .any(is_query_wrapper_word)
}

fn is_query_wrapper_word(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "what"
            | "how"
            | "convert"
            | "conversion"
            | "calculate"
            | "compute"
            | "solve"
            | "work"
            | "evaluate"
            | "give"
            | "show"
            | "display"
            | "time"
            | "date"
    )
}

fn is_fuzzy_query_lead(word: &str) -> bool {
    wrapper_replacement(word).is_some_and(|(replacement, _)| is_query_lead_wrapper(replacement))
}

fn is_query_lead_wrapper(word: &str) -> bool {
    matches!(
        word,
        "what"
            | "how"
            | "convert"
            | "conversion"
            | "calculate"
            | "compute"
            | "solve"
            | "please"
            | "give"
            | "show"
            | "display"
            | "format"
            | "current"
    )
}

/// Closed vocabulary eligible for bounded typo recovery. This intentionally
/// excludes calculator operands, unit spellings, natural operators, and
/// variable-like terms such as `plus`, so math input is never silently edited.
const CLOSED_WRAPPER_WORDS: &[&str] = &[
    "what",
    "how",
    "much",
    "does",
    "conversion",
    "convert",
    "calculate",
    "compute",
    "solve",
    "equivalent",
    "equal",
    "result",
    "value",
    "answer",
    "please",
    "give",
    "show",
    "display",
    "format",
    "current",
    "time",
    "date",
];

/// Apply up to two edits across at most two early closed-vocabulary wrapper
/// words. Calculator identifiers, units, values, and operators are
/// intentionally never corrected here.
fn correct_wrapper_terms(source: &str) -> Option<(String, Vec<WrapperCorrection>)> {
    let mut corrections = Vec::new();
    let mut total_edits = 0_usize;
    let words = ascii_word_spans(source);
    for (index, span) in words.iter().copied().enumerate().take(7) {
        if corrections.len() == MAX_WRAPPER_CORRECTIONS {
            break;
        }
        let original = &source[span.start..span.end];
        let lower = original.to_ascii_lowercase();
        let Some((replacement, edits)) = wrapper_replacement(&lower) else {
            continue;
        };
        if !is_safe_wrapper_correction(source, &words, index, replacement, &corrections) {
            continue;
        }
        if total_edits.saturating_add(edits) > MAX_WRAPPER_CORRECTION_EDITS {
            continue;
        }
        corrections.push(WrapperCorrection {
            original: original.to_owned(),
            replacement: replacement.to_owned(),
            span,
            edits,
        });
        total_edits = total_edits.saturating_add(edits);
    }

    if corrections.is_empty() {
        return Some((source.to_owned(), corrections));
    }

    let mut corrected = String::with_capacity(source.len().saturating_add(4));
    let mut cursor = 0;
    for correction in &corrections {
        corrected.push_str(&source[cursor..correction.span.start]);
        corrected.push_str(&correction.replacement);
        cursor = correction.span.end;
    }
    corrected.push_str(&source[cursor..]);
    Some((corrected, corrections))
}

/// Keep typo repair out of the expression portion of a request. Only a
/// leading question/calculation word, a documented question-heading slot, or
/// the terminal `equal` slot of an equality question is eligible. In
/// particular, `calculate timd + 1` cannot turn a variable named `timd` into
/// the temporal atom `time`.
fn is_safe_wrapper_correction(
    source: &str,
    words: &[Span],
    index: usize,
    replacement: &str,
    corrections: &[WrapperCorrection],
) -> bool {
    if index == 0 {
        return is_query_lead_wrapper(replacement);
    }
    let prefix = words[..index]
        .iter()
        .map(|span| {
            corrections
                .iter()
                .find(|correction| correction.span == *span)
                .map(|correction| correction.replacement.as_str())
                .unwrap_or_else(|| &source[span.start..span.end])
                .to_ascii_lowercase()
        })
        .collect::<Vec<_>>();

    match replacement {
        "conversion" | "result" | "value" | "answer" => {
            matches!(prefix.as_slice(), [what, is, the] if what == "what" && is == "is" && the == "the")
        }
        "time" | "date" => {
            matches!(prefix.as_slice(), [what] if what == "what")
                || matches!(prefix.as_slice(), [what, is, the] if what == "what" && is == "is" && the == "the")
        }
        "equal" => {
            index >= 3
                && (matches!(prefix.as_slice(), [what, does, ..] if what == "what" && does == "does")
                    || matches!(prefix.as_slice(), [how, much, does, ..] if how == "how" && much == "much" && does == "does"))
        }
        _ => false,
    }
}

/// Return a unique closed-vocabulary replacement and its bounded
/// Damerau-Levenshtein distance. Two edits are allowed only for wrappers; an
/// exact word is not a correction.
fn wrapper_replacement(word: &str) -> Option<(&'static str, usize)> {
    if word.len() < 4 {
        return None;
    }
    let mut best = None;
    let mut tied = false;
    for candidate in CLOSED_WRAPPER_WORDS {
        if candidate.len() < 4 || word == *candidate {
            continue;
        }
        let Some(edits) = bounded_damerau_distance(word, candidate, MAX_WRAPPER_CORRECTION_EDITS)
        else {
            continue;
        };
        match best {
            None => {
                best = Some((*candidate, edits));
                tied = false;
            }
            Some((_, best_edits)) if edits < best_edits => {
                best = Some((*candidate, edits));
                tied = false;
            }
            Some((_, best_edits)) if edits == best_edits => tied = true,
            Some(_) => {}
        }
    }
    (!tied).then_some(best?).filter(|(_, edits)| *edits > 0)
}

/// A tiny, bounded optimal-string-alignment Damerau-Levenshtein calculator.
/// Inputs are ASCII wrapper words (not user expressions), and rows exceeding
/// the caller's limit exit early to keep recovery deterministic and cheap.
fn bounded_damerau_distance(left: &str, right: &str, limit: usize) -> Option<usize> {
    let left = left.as_bytes();
    let right = right.as_bytes();
    if left.len().abs_diff(right.len()) > limit {
        return None;
    }

    let mut previous_previous = vec![0_usize; right.len() + 1];
    let mut previous = (0..=right.len()).collect::<Vec<_>>();
    for (left_index, actual) in left.iter().enumerate() {
        let mut current = vec![left_index + 1; right.len() + 1];
        let mut row_minimum = current[0];
        for (right_index, expected) in right.iter().enumerate() {
            let column = right_index + 1;
            let substitution_cost = usize::from(actual != expected);
            let mut value = previous[column]
                .saturating_add(1)
                .min(current[column - 1].saturating_add(1))
                .min(previous[column - 1].saturating_add(substitution_cost));
            if left_index > 0
                && right_index > 0
                && actual == &right[right_index - 1]
                && left[left_index - 1] == *expected
            {
                value = value.min(previous_previous[right_index - 1].saturating_add(1));
            }
            current[column] = value;
            row_minimum = row_minimum.min(value);
        }
        if row_minimum > limit {
            return None;
        }
        previous_previous = previous;
        previous = current;
    }
    (previous[right.len()] <= limit).then_some(previous[right.len()])
}

fn normalize_proximity_wrapper(source: &str) -> String {
    let mut normalized = source
        .trim()
        .trim_end_matches(['?', '!', ',', '.'])
        .trim_end()
        .to_owned();
    for (prefix, replacement) in [
        ("compute ", "calculate "),
        ("solve ", "calculate "),
        ("work out ", "calculate "),
        ("give me the result of ", "what is the result of "),
        ("give me the value of ", "what is the value of "),
        ("give me the answer to ", "what is the answer to "),
        ("tell me the result of ", "what is the result of "),
        ("what is conversion for ", "what is the conversion for "),
        ("what's conversion for ", "what is the conversion for "),
        ("what is conversion of ", "what is the conversion of "),
        ("what's conversion of ", "what is the conversion of "),
        ("what is equivalent to ", "what is the equivalent of "),
        ("what date is ", "what is "),
    ] {
        if let Some(after) = strip_ascii_prefix(&normalized, 0, normalized.len(), prefix) {
            normalized = format!("{replacement}{}", &normalized[after..]);
            break;
        }
    }

    if normalized.to_ascii_lowercase().starts_with("how many ")
        && !normalized.to_ascii_lowercase().contains(" does ")
        && let Some((target, quantity)) =
            split_ascii_phrase(&normalized["how many ".len()..], " equal ")
    {
        normalized = format!("how many {} does {} equal", target.trim(), quantity.trim());
    }

    let lower = normalized.to_ascii_lowercase();
    if (lower.contains("conversion")
        || lower.starts_with("convert ")
        || lower.contains(" converted "))
        && let Some((left, right)) = split_ascii_phrase(&normalized, " into ")
    {
        normalized = format!("{} to {}", left.trim_end(), right.trim_start());
    }
    normalized
}

fn strict_source_is_valid(source: &str, catalog: &UnitCatalog) -> bool {
    lex(source)
        .and_then(|tokens| parse(tokens, catalog))
        .is_ok()
}

fn ascii_word_spans(source: &str) -> Vec<Span> {
    let bytes = source.as_bytes();
    let mut spans = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        if bytes[cursor].is_ascii_alphabetic() {
            let start = cursor;
            cursor += 1;
            while cursor < bytes.len() && bytes[cursor].is_ascii_alphabetic() {
                cursor += 1;
            }
            spans.push(Span::new(start, cursor));
        } else {
            cursor += 1;
        }
    }
    spans
}

fn push_program_segment(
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

/// Append a statement rewritten by an exact natural-language envelope while
/// retaining the precise local map produced for its canonical expression.
fn push_mapped_program_segment(
    normalized: &mut String,
    segments: &mut Vec<SourceMapSegment>,
    candidate: Span,
    replacement: &str,
    mapping: &SpanMapping,
) {
    let output_start = normalized.len();
    normalized.push_str(replacement);
    for segment in mapping.source_segments(replacement.len()) {
        segments.push(SourceMapSegment::new(
            offset_span(segment.output, output_start),
            offset_span(segment.input, candidate.start),
        ));
    }
}

fn offset_span(span: Span, offset: usize) -> Span {
    Span::new(
        offset.saturating_add(span.start),
        offset.saturating_add(span.end),
    )
}

fn top_level_statements(source: &str) -> Vec<StatementSlice> {
    let mut statements = Vec::new();
    let mut start = 0;
    let mut cursor = 0;
    let mut depth = 0_usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut in_comment = false;
    let mut has_comment = false;
    let mut index = 0;

    while cursor < source.len() {
        let character = source[cursor..]
            .chars()
            .next()
            .expect("cursor remains inside the UTF-8 source");

        if in_comment {
            if matches!(character, '\r' | '\n') {
                let delimiter_start = cursor;
                cursor = consume_newline(source, cursor, character);
                push_statement_slice(
                    source,
                    Span::new(start, delimiter_start),
                    has_comment,
                    &mut index,
                    &mut statements,
                );
                start = cursor;
                in_comment = false;
                has_comment = false;
            } else {
                cursor += character.len_utf8();
            }
            continue;
        }

        if in_string {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
            }
            cursor += character.len_utf8();
            continue;
        }

        if character == '"' {
            in_string = true;
            cursor += character.len_utf8();
            continue;
        }
        if character == '/' && source.as_bytes().get(cursor + 1) == Some(&b'/') {
            in_comment = true;
            has_comment = true;
            cursor += 2;
            continue;
        }
        match character {
            '(' => {
                depth += 1;
                cursor += 1;
            }
            ')' => {
                depth = depth.saturating_sub(1);
                cursor += 1;
            }
            ';' if depth == 0 => {
                push_statement_slice(
                    source,
                    Span::new(start, cursor),
                    has_comment,
                    &mut index,
                    &mut statements,
                );
                cursor += 1;
                start = cursor;
                has_comment = false;
            }
            '\r' | '\n' if depth == 0 => {
                let delimiter_start = cursor;
                cursor = consume_newline(source, cursor, character);
                push_statement_slice(
                    source,
                    Span::new(start, delimiter_start),
                    has_comment,
                    &mut index,
                    &mut statements,
                );
                start = cursor;
                has_comment = false;
            }
            _ => cursor += character.len_utf8(),
        }
    }
    push_statement_slice(
        source,
        Span::new(start, source.len()),
        has_comment,
        &mut index,
        &mut statements,
    );
    statements
}

fn consume_newline(source: &str, cursor: usize, character: char) -> usize {
    if character == '\r' && source.as_bytes().get(cursor + 1) == Some(&b'\n') {
        cursor + 2
    } else {
        cursor + character.len_utf8()
    }
}

fn push_statement_slice(
    source: &str,
    raw: Span,
    has_comment: bool,
    index: &mut usize,
    statements: &mut Vec<StatementSlice>,
) {
    let (start, end) = trim_range(source, raw.start, raw.end);
    if start == end || source[start..end].starts_with("//") {
        return;
    }
    statements.push(StatementSlice {
        index: *index,
        content: Span::new(start, end),
        has_comment,
    });
    *index += 1;
}

fn statement_candidate_span(source: &str, content: Span) -> Option<Span> {
    let Some(separator) = top_level_assignment_separator(source, content) else {
        return Some(content);
    };
    let (lhs_start, lhs_end) = trim_range(source, content.start, separator);
    if !is_binding_name(&source[lhs_start..lhs_end]) {
        return None;
    }
    let (rhs_start, rhs_end) = trim_range(source, separator + 1, content.end);
    (rhs_start < rhs_end).then_some(Span::new(rhs_start, rhs_end))
}

fn top_level_assignment_separator(source: &str, content: Span) -> Option<usize> {
    let mut cursor = content.start;
    let mut depth = 0_usize;
    let mut in_string = false;
    let mut escaped = false;
    while cursor < content.end {
        let character = source[cursor..]
            .chars()
            .next()
            .expect("cursor remains inside the UTF-8 source");
        if in_string {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
            }
            cursor += character.len_utf8();
            continue;
        }
        match character {
            '"' => in_string = true,
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            '=' | ':' if depth == 0 => return Some(cursor),
            _ => {}
        }
        cursor += character.len_utf8();
    }
    None
}

fn is_binding_name(source: &str) -> bool {
    let mut characters = source.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    (first == '_' || first.is_alphabetic())
        && characters.all(|character| character == '_' || character.is_alphanumeric())
}

const QUESTION_PREFIXES: &[(&str, NaturalLanguageTemplate)] = &[
    (
        "what is the conversion for ",
        NaturalLanguageTemplate::ConversionQuestion,
    ),
    (
        "what's the conversion for ",
        NaturalLanguageTemplate::ConversionQuestion,
    ),
    (
        "what is the conversion of ",
        NaturalLanguageTemplate::ConversionQuestion,
    ),
    (
        "what's the conversion of ",
        NaturalLanguageTemplate::ConversionQuestion,
    ),
    (
        "what is the conversion from ",
        NaturalLanguageTemplate::ConversionQuestion,
    ),
    (
        "what's the conversion from ",
        NaturalLanguageTemplate::ConversionQuestion,
    ),
    (
        "what is the equivalent of ",
        NaturalLanguageTemplate::ConversionQuestion,
    ),
    (
        "what's the equivalent of ",
        NaturalLanguageTemplate::ConversionQuestion,
    ),
    (
        "what is the result of ",
        NaturalLanguageTemplate::ResultOrValueOf,
    ),
    (
        "what's the result of ",
        NaturalLanguageTemplate::ResultOrValueOf,
    ),
    (
        "what is the value of ",
        NaturalLanguageTemplate::ResultOrValueOf,
    ),
    (
        "what's the value of ",
        NaturalLanguageTemplate::ResultOrValueOf,
    ),
    ("what is the answer to ", NaturalLanguageTemplate::AnswerTo),
    ("what's the answer to ", NaturalLanguageTemplate::AnswerTo),
    ("how much is ", NaturalLanguageTemplate::HowMuchIs),
    ("what is ", NaturalLanguageTemplate::WhatIs),
    ("what's ", NaturalLanguageTemplate::WhatIs),
    ("how do i convert ", NaturalLanguageTemplate::Convert),
    ("calculate ", NaturalLanguageTemplate::Convert),
    ("evaluate ", NaturalLanguageTemplate::Convert),
    ("convert ", NaturalLanguageTemplate::Convert),
];

fn identity(source: &str) -> PreparedSource {
    PreparedSource {
        source: source.to_owned(),
        interpretation: None,
        interpretations: Vec::new(),
        mapping: SpanMapping::Identity,
        initial_diagnostic: None,
    }
}

fn prepare_prefixed_question(
    source: &str,
    question_start: usize,
    body_start: usize,
    body_end: usize,
    template: NaturalLanguageTemplate,
    rules: Vec<NaturalLanguageRule>,
) -> PreparedSource {
    let body = &source[body_start..body_end];
    if matches!(template, NaturalLanguageTemplate::Convert)
        && let Some((left, right)) = split_ascii_phrase(body, " into ")
    {
        let left = left.trim();
        let right = right.trim();
        if !left.is_empty() && !right.is_empty() {
            let normalized_source = format!("{left} to {right}");
            return interpreted(
                normalized_source,
                template,
                rules,
                SpanMapping::WholeQuestion {
                    span: Span::new(question_start, body_end),
                },
            );
        }
    }

    interpreted(
        body.to_owned(),
        template,
        rules,
        SpanMapping::Offset {
            original_start: body_start,
        },
    )
}

fn prepare_temporal_question(
    source: &str,
    question_start: usize,
    start: usize,
    end: usize,
    base_rules: &[NaturalLanguageRule],
) -> Option<PreparedSource> {
    for prefix in [
        "what time is it",
        "what time",
        "what's the time",
        "what is the time",
        "what's the current time",
        "what is the current time",
        "what is current time",
    ] {
        let Some(after_prefix) = strip_ascii_prefix(source, start, end, prefix) else {
            continue;
        };
        if after_prefix == end {
            return Some(interpreted(
                "time".to_owned(),
                NaturalLanguageTemplate::TimeQuestion,
                with_rule(base_rules, NaturalLanguageRule::QuestionTime),
                SpanMapping::WholeQuestion {
                    span: Span::new(question_start, end),
                },
            ));
        }
        if equals_ascii_case_insensitive(source[after_prefix..end].trim(), "now") {
            return Some(interpreted(
                "time".to_owned(),
                NaturalLanguageTemplate::TimeQuestion,
                with_rule(base_rules, NaturalLanguageRule::QuestionTime),
                SpanMapping::WholeQuestion {
                    span: Span::new(question_start, end),
                },
            ));
        }
        let place_start = strip_ascii_prefix(source, after_prefix, end, " in ")?;
        let (place_start, place_end) = trim_range(source, place_start, end);
        if place_start >= place_end {
            return None;
        }
        return Some(interpreted(
            format!("time in {}", &source[place_start..place_end]),
            NaturalLanguageTemplate::TimeQuestion,
            with_rule(base_rules, NaturalLanguageRule::QuestionTime),
            SpanMapping::WholeQuestion {
                span: Span::new(question_start, end),
            },
        ));
    }

    for (phrase, canonical) in [
        ("what is today's date", "today"),
        ("what's today's date", "today"),
        ("what is tomorrow's date", "tomorrow"),
        ("what's tomorrow's date", "tomorrow"),
        ("what is yesterday's date", "yesterday"),
        ("what's yesterday's date", "yesterday"),
        ("what is the date today", "today"),
        ("what's the date today", "today"),
        ("what date is it today", "today"),
        ("what date is today", "today"),
        ("what is the current date", "today"),
        ("what's the current date", "today"),
        ("what date is it", "today"),
    ] {
        if equals_ascii_case_insensitive(&source[start..end], phrase) {
            return Some(interpreted(
                canonical.to_owned(),
                NaturalLanguageTemplate::DateQuestion,
                with_rule(base_rules, NaturalLanguageRule::QuestionDate),
                SpanMapping::WholeQuestion {
                    span: Span::new(question_start, end),
                },
            ));
        }
    }

    for (prefix, canonical) in [
        ("what is today's date in ", "today"),
        ("what's today's date in ", "today"),
        ("what is tomorrow's date in ", "tomorrow"),
        ("what's tomorrow's date in ", "tomorrow"),
        ("what is yesterday's date in ", "yesterday"),
        ("what's yesterday's date in ", "yesterday"),
        ("what is the date today in ", "today"),
        ("what's the date today in ", "today"),
    ] {
        let Some(place_start) = strip_ascii_prefix(source, start, end, prefix) else {
            continue;
        };
        let (place_start, place_end) = trim_range(source, place_start, end);
        if place_start >= place_end {
            return None;
        }
        return Some(interpreted(
            format!("{canonical} in {}", &source[place_start..place_end]),
            NaturalLanguageTemplate::DateQuestion,
            with_rule(base_rules, NaturalLanguageRule::QuestionDate),
            SpanMapping::WholeQuestion {
                span: Span::new(question_start, end),
            },
        ));
    }

    for prefix in ["what is the date ", "what's the date "] {
        let Some(body_start) = strip_ascii_prefix(source, start, end, prefix) else {
            continue;
        };
        let (body_start, body_end) = trim_range(source, body_start, end);
        let body = &source[body_start..body_end];
        if body.is_empty()
            || (!is_relative_temporal_anchor(body)
                && normalize_relative_temporal_phrase(body).is_none())
        {
            continue;
        }
        return Some(interpreted(
            body.to_owned(),
            NaturalLanguageTemplate::DateQuestion,
            with_rule(base_rules, NaturalLanguageRule::QuestionDate),
            SpanMapping::WholeQuestion {
                span: Span::new(question_start, end),
            },
        ));
    }

    None
}

/// `convert 500 from mL to L` is a standard source/target unit wording. It
/// deliberately accepts only the complete, imperative form, then emits the
/// regular quantity syntax so the strict parser retains authority over the
/// value and both unit expressions.
fn prepare_source_target_conversion(
    source: &str,
    question_start: usize,
    start: usize,
    end: usize,
    base_rules: &[NaturalLanguageRule],
) -> Option<PreparedSource> {
    let body_start = strip_ascii_prefix(source, start, end, "convert ")?;
    let (body_start, body_end) = trim_range(source, body_start, end);
    let body = &source[body_start..body_end];
    let (value, remainder) = split_ascii_phrase(body, " from ")?;
    let (source_unit, target_unit) = split_ascii_phrase(remainder, " to ")
        .or_else(|| split_ascii_phrase(remainder, " into "))?;
    let value = value.trim();
    let source_unit = source_unit.trim();
    let target_unit = target_unit.trim();
    if value.is_empty() || source_unit.is_empty() || target_unit.is_empty() {
        return None;
    }
    Some(interpreted(
        format!("{value} {source_unit} to {target_unit}"),
        NaturalLanguageTemplate::Convert,
        with_rule(base_rules, NaturalLanguageRule::QuestionConvert),
        SpanMapping::WholeQuestion {
            span: Span::new(question_start, end),
        },
    ))
}

fn prepare_equal_question(
    source: &str,
    question_start: usize,
    start: usize,
    end: usize,
    prefix: &str,
    template: NaturalLanguageTemplate,
    base_rules: &[NaturalLanguageRule],
) -> Option<PreparedSource> {
    let body_start = strip_ascii_prefix(source, start, end, prefix)?;
    let (body_start, body_end) = trim_range(source, body_start, end);
    let body = &source[body_start..body_end];
    let (value, target) = split_ascii_phrase(body, " equal ")
        .or_else(|| strip_ascii_suffix(body, " equal").map(|value| (value, "")))?;
    let value = value.trim();
    let target = target.trim();
    if value.is_empty() {
        return None;
    }

    let rule = match template {
        NaturalLanguageTemplate::WhatDoesEqual => NaturalLanguageRule::QuestionWhatDoesEqual,
        NaturalLanguageTemplate::HowMuchDoesEqual => NaturalLanguageRule::QuestionHowMuchDoesEqual,
        _ => return None,
    };
    let rules = with_rule(base_rules, rule);
    if target.is_empty() {
        let value_offset = body_start + (body.len() - body.trim_start().len());
        return Some(interpreted(
            value.to_owned(),
            template,
            rules,
            SpanMapping::Offset {
                original_start: value_offset,
            },
        ));
    }

    for keyword in ["in", "to", "as"] {
        let Some(target_start) =
            strip_ascii_prefix(target, 0, target.len(), &format!("{keyword} "))
        else {
            continue;
        };
        let converted_target = target[target_start..].trim();
        if converted_target.is_empty() {
            return None;
        }
        return Some(interpreted(
            format!("{value} {keyword} {converted_target}"),
            template,
            rules,
            SpanMapping::WholeQuestion {
                span: Span::new(question_start, end),
            },
        ));
    }

    None
}

fn prepare_converted_question(
    source: &str,
    question_start: usize,
    start: usize,
    end: usize,
    base_rules: &[NaturalLanguageRule],
) -> Option<PreparedSource> {
    for prefix in ["what is ", "what's "] {
        let Some(body_start) = strip_ascii_prefix(source, start, end, prefix) else {
            continue;
        };
        let (body_start, body_end) = trim_range(source, body_start, end);
        let body = &source[body_start..body_end];
        let Some((value, target)) = split_ascii_phrase(body, " converted to ") else {
            continue;
        };
        let value = value.trim();
        let target = target.trim();
        if value.is_empty() || target.is_empty() {
            return None;
        }
        return Some(interpreted(
            format!("{value} to {target}"),
            NaturalLanguageTemplate::ConvertedTo,
            with_rule(base_rules, NaturalLanguageRule::QuestionConvertedTo),
            SpanMapping::WholeQuestion {
                span: Span::new(question_start, end),
            },
        ));
    }
    None
}

fn prepare_how_many_equal_question(
    source: &str,
    question_start: usize,
    start: usize,
    end: usize,
    base_rules: &[NaturalLanguageRule],
) -> Option<PreparedSource> {
    let target_start = strip_ascii_prefix(source, start, end, "how many ")?;
    let body = &source[target_start..end];
    let (target, remainder) = split_ascii_phrase(body, " does ")?;
    let target = target.trim();
    let quantity = strip_ascii_suffix(remainder.trim(), " equal")?.trim();
    if target.is_empty() || quantity.is_empty() {
        return None;
    }
    Some(interpreted(
        format!("{quantity} in {target}"),
        NaturalLanguageTemplate::HowManyTargetDoesQuantityEqual,
        with_rule(
            base_rules,
            NaturalLanguageRule::QuestionHowManyTargetDoesQuantityEqual,
        ),
        SpanMapping::WholeQuestion {
            span: Span::new(question_start, end),
        },
    ))
}

fn prepare_how_many_question(
    source: &str,
    question_start: usize,
    start: usize,
    end: usize,
    base_rules: &[NaturalLanguageRule],
) -> Option<PreparedSource> {
    let target_start = strip_ascii_prefix(source, start, end, "how many ")?;
    for separator in [
        " are there in ",
        " is there in ",
        " are in ",
        " is in ",
        " is ",
        " are ",
    ] {
        let remainder = &source[target_start..end];
        let Some((target, quantity)) = split_ascii_phrase(remainder, separator) else {
            continue;
        };
        let target = target.trim();
        let quantity = quantity.trim();
        if target.is_empty() || quantity.is_empty() {
            return None;
        }
        let normalized_source = format!("{quantity} in {target}");
        return Some(interpreted(
            normalized_source,
            NaturalLanguageTemplate::HowManyTargetIsQuantity,
            with_rule(
                base_rules,
                NaturalLanguageRule::QuestionHowManyTargetIsQuantity,
            ),
            SpanMapping::WholeQuestion {
                span: Span::new(question_start, end),
            },
        ));
    }
    None
}

fn interpreted(
    normalized_source: String,
    template: NaturalLanguageTemplate,
    rules: Vec<NaturalLanguageRule>,
    mapping: SpanMapping,
) -> PreparedSource {
    let interpretation = InputInterpretation {
        template,
        normalized_source: normalized_source.clone(),
        rules,
        confidence: NaturalLanguageConfidence::Exact,
        corrections: Vec::new(),
        ignored_preamble: None,
        ignored_suffix: None,
        ignored_fragments: Vec::new(),
    };
    PreparedSource {
        source: normalized_source,
        interpretation: Some(interpretation.clone()),
        interpretations: vec![StatementInterpretation {
            statement_index: 0,
            original_span: mapping.fallback_span(interpretation.normalized_source.len()),
            interpretation,
        }],
        mapping,
        initial_diagnostic: None,
    }
}

fn rules_for_template(
    template: NaturalLanguageTemplate,
    base_rules: &[NaturalLanguageRule],
) -> Vec<NaturalLanguageRule> {
    let rule = match template {
        NaturalLanguageTemplate::ExpressionQuestion => NaturalLanguageRule::QuestionExpression,
        NaturalLanguageTemplate::HowMuchIs => NaturalLanguageRule::QuestionHowMuchIs,
        NaturalLanguageTemplate::WhatIs => NaturalLanguageRule::QuestionWhatIs,
        NaturalLanguageTemplate::ConversionQuestion => NaturalLanguageRule::QuestionConversion,
        NaturalLanguageTemplate::Convert => NaturalLanguageRule::QuestionConvert,
        NaturalLanguageTemplate::HowManyTargetIsQuantity => {
            NaturalLanguageRule::QuestionHowManyTargetIsQuantity
        }
        NaturalLanguageTemplate::ResultOrValueOf => NaturalLanguageRule::QuestionResultOrValueOf,
        NaturalLanguageTemplate::AnswerTo => NaturalLanguageRule::QuestionAnswerTo,
        NaturalLanguageTemplate::WhatDoesEqual => NaturalLanguageRule::QuestionWhatDoesEqual,
        NaturalLanguageTemplate::ConvertedTo => NaturalLanguageRule::QuestionConvertedTo,
        NaturalLanguageTemplate::HowMuchDoesEqual => NaturalLanguageRule::QuestionHowMuchDoesEqual,
        NaturalLanguageTemplate::HowManyTargetDoesQuantityEqual => {
            NaturalLanguageRule::QuestionHowManyTargetDoesQuantityEqual
        }
        NaturalLanguageTemplate::TimeQuestion => NaturalLanguageRule::QuestionTime,
        NaturalLanguageTemplate::DateQuestion => NaturalLanguageRule::QuestionDate,
        NaturalLanguageTemplate::OperatorVocabulary
        | NaturalLanguageTemplate::SemanticArithmetic
        | NaturalLanguageTemplate::SemanticFunction
        | NaturalLanguageTemplate::SemanticPercentage
        | NaturalLanguageTemplate::SemanticProgrammer
        | NaturalLanguageTemplate::SemanticDisplay
        | NaturalLanguageTemplate::SemanticTemporal => return base_rules.to_vec(),
    };
    with_rule(base_rules, rule)
}

fn with_rule(
    base_rules: &[NaturalLanguageRule],
    rule: NaturalLanguageRule,
) -> Vec<NaturalLanguageRule> {
    let mut rules = base_rules.to_vec();
    rules.push(rule);
    rules
}

fn strip_polite_prefix(
    source: &str,
    start: usize,
    end: usize,
) -> (usize, Option<NaturalLanguageRule>) {
    for prefix in [
        "can you please tell me ",
        "could you please tell me ",
        "would you please tell me ",
        "can you tell me ",
        "could you tell me ",
        "would you tell me ",
        "can you please ",
        "could you please ",
        "would you please ",
        "please tell me ",
        "please, tell me ",
        "tell me ",
        "please, ",
        "please ",
        "can you ",
        "could you ",
        "would you ",
    ] {
        if let Some(after_prefix) = strip_ascii_prefix(source, start, end, prefix) {
            return (after_prefix, Some(NaturalLanguageRule::CourtesyPrefix));
        }
    }
    (start, None)
}

fn strip_terminal_question_marks(source: &str, start: usize, mut end: usize) -> usize {
    loop {
        let (_, trimmed_end) = trim_range(source, start, end);
        end = trimmed_end;
        if source[..end].ends_with('?') {
            end -= '?'.len_utf8();
        } else {
            return end;
        }
    }
}

fn trim_range(source: &str, start: usize, end: usize) -> (usize, usize) {
    let slice = &source[start..end];
    let left = slice.trim_start();
    let start = start + slice.len() - left.len();
    let slice = &source[start..end];
    let right = slice.trim_end();
    (start, start + right.len())
}

fn strip_ascii_prefix(source: &str, start: usize, end: usize, prefix: &str) -> Option<usize> {
    let candidate = source.get(start..end)?;
    candidate
        .get(..prefix.len())?
        .eq_ignore_ascii_case(prefix)
        .then_some(start + prefix.len())
}

fn strip_ascii_suffix<'a>(source: &'a str, suffix: &str) -> Option<&'a str> {
    let start = source.len().checked_sub(suffix.len())?;
    source
        .get(start..)?
        .eq_ignore_ascii_case(suffix)
        .then_some(source.get(..start)?)
}

fn equals_ascii_case_insensitive(source: &str, expected: &str) -> bool {
    source.eq_ignore_ascii_case(expected)
}

fn split_ascii_phrase<'a>(source: &'a str, phrase: &str) -> Option<(&'a str, &'a str)> {
    if phrase.is_empty() || source.len() < phrase.len() {
        return None;
    }
    for start in 0..=source.len() - phrase.len() {
        if !source.is_char_boundary(start) || !source.is_char_boundary(start + phrase.len()) {
            continue;
        }
        if source[start..start + phrase.len()].eq_ignore_ascii_case(phrase) {
            return Some((&source[..start], &source[start + phrase.len()..]));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{NaturalLanguageRule, NaturalLanguageTemplate, SourceMapSegment, prepare_source};
    use crate::{
        Diagnostic, DiagnosticCode, Engine, EvaluationContext, Span, TemporalContext, Value,
    };

    #[test]
    fn prepares_documented_question_wrappers_without_fuzzy_text_removal() {
        for (source, expected, template, rules) in [
            (
                "how much is 1 pound in kg ?",
                "1 pound in kg",
                NaturalLanguageTemplate::HowMuchIs,
                vec![NaturalLanguageRule::QuestionHowMuchIs],
            ),
            (
                "What is the conversion for 1 kg to g",
                "1 kg to g",
                NaturalLanguageTemplate::ConversionQuestion,
                vec![NaturalLanguageRule::QuestionConversion],
            ),
            (
                "Could you convert 1 kg into g?",
                "1 kg to g",
                NaturalLanguageTemplate::Convert,
                vec![
                    NaturalLanguageRule::CourtesyPrefix,
                    NaturalLanguageRule::QuestionConvert,
                ],
            ),
            (
                "convert 500 from mL to L",
                "500 mL to L",
                NaturalLanguageTemplate::Convert,
                vec![NaturalLanguageRule::QuestionConvert],
            ),
            (
                "how many kg are 1 pound?",
                "1 pound in kg",
                NaturalLanguageTemplate::HowManyTargetIsQuantity,
                vec![NaturalLanguageRule::QuestionHowManyTargetIsQuantity],
            ),
            (
                "how many kg are in 1 pound?",
                "1 pound in kg",
                NaturalLanguageTemplate::HowManyTargetIsQuantity,
                vec![NaturalLanguageRule::QuestionHowManyTargetIsQuantity],
            ),
            (
                "how many g are there in 1 kg?",
                "1 kg in g",
                NaturalLanguageTemplate::HowManyTargetIsQuantity,
                vec![NaturalLanguageRule::QuestionHowManyTargetIsQuantity],
            ),
            (
                "1 kg to g?",
                "1 kg to g",
                NaturalLanguageTemplate::ExpressionQuestion,
                vec![NaturalLanguageRule::QuestionExpression],
            ),
            (
                "What is the equivalent of 1 kg in g?",
                "1 kg in g",
                NaturalLanguageTemplate::ConversionQuestion,
                vec![NaturalLanguageRule::QuestionConversion],
            ),
        ] {
            let prepared = prepare_source(source);
            assert_eq!(prepared.source(), expected, "{source}");
            let interpretation = prepared.interpretation().unwrap();
            assert_eq!(interpretation.template, template, "{source}");
            assert_eq!(interpretation.rules, rules, "{source}");
        }

        let unsupported = prepare_source("tell me a story about 1 pound");
        assert_eq!(unsupported.source(), "tell me a story about 1 pound");
        assert!(unsupported.interpretation().is_none());
    }

    #[test]
    fn prepares_new_exact_math_and_conversion_question_forms() {
        for (source, expected, template, rule) in [
            (
                "what is the result of 1 + 2?",
                "1 + 2",
                NaturalLanguageTemplate::ResultOrValueOf,
                NaturalLanguageRule::QuestionResultOrValueOf,
            ),
            (
                "what's the value of 2 * 3?",
                "2 * 3",
                NaturalLanguageTemplate::ResultOrValueOf,
                NaturalLanguageRule::QuestionResultOrValueOf,
            ),
            (
                "what is the answer to 7 - 3?",
                "7 - 3",
                NaturalLanguageTemplate::AnswerTo,
                NaturalLanguageRule::QuestionAnswerTo,
            ),
            (
                "what's the answer to 7 - 3?",
                "7 - 3",
                NaturalLanguageTemplate::AnswerTo,
                NaturalLanguageRule::QuestionAnswerTo,
            ),
            (
                "what does 1 kg equal in g?",
                "1 kg in g",
                NaturalLanguageTemplate::WhatDoesEqual,
                NaturalLanguageRule::QuestionWhatDoesEqual,
            ),
            (
                "what does 1 kg equal?",
                "1 kg",
                NaturalLanguageTemplate::WhatDoesEqual,
                NaturalLanguageRule::QuestionWhatDoesEqual,
            ),
            (
                "what is 1 kg converted to g?",
                "1 kg to g",
                NaturalLanguageTemplate::ConvertedTo,
                NaturalLanguageRule::QuestionConvertedTo,
            ),
            (
                "what's 1 kg converted to g?",
                "1 kg to g",
                NaturalLanguageTemplate::ConvertedTo,
                NaturalLanguageRule::QuestionConvertedTo,
            ),
            (
                "how much does 1 kg equal as g?",
                "1 kg as g",
                NaturalLanguageTemplate::HowMuchDoesEqual,
                NaturalLanguageRule::QuestionHowMuchDoesEqual,
            ),
            (
                "how many g does 1 kg equal?",
                "1 kg in g",
                NaturalLanguageTemplate::HowManyTargetDoesQuantityEqual,
                NaturalLanguageRule::QuestionHowManyTargetDoesQuantityEqual,
            ),
        ] {
            let prepared = prepare_source(source);
            assert_eq!(prepared.source(), expected, "{source}");
            let interpretation = prepared.interpretation().unwrap();
            assert_eq!(interpretation.template, template, "{source}");
            assert_eq!(interpretation.rules, vec![rule], "{source}");
        }
    }

    #[test]
    fn prepares_time_and_date_questions_using_existing_strict_syntax() {
        for (source, expected, template) in [
            (
                "what time is it?",
                "time",
                NaturalLanguageTemplate::TimeQuestion,
            ),
            (
                "what's the time in Kolkata?",
                "time in Kolkata",
                NaturalLanguageTemplate::TimeQuestion,
            ),
            (
                "what is the current time in Kolkata?",
                "time in Kolkata",
                NaturalLanguageTemplate::TimeQuestion,
            ),
            (
                "what time is it now?",
                "time",
                NaturalLanguageTemplate::TimeQuestion,
            ),
            (
                "What is today's date?",
                "today",
                NaturalLanguageTemplate::DateQuestion,
            ),
            (
                "what's tomorrow's date?",
                "tomorrow",
                NaturalLanguageTemplate::DateQuestion,
            ),
            (
                "what is yesterday's date?",
                "yesterday",
                NaturalLanguageTemplate::DateQuestion,
            ),
            (
                "what is the date today?",
                "today",
                NaturalLanguageTemplate::DateQuestion,
            ),
            (
                "what date is it?",
                "today",
                NaturalLanguageTemplate::DateQuestion,
            ),
            (
                "what is today's date in Kolkata?",
                "today in Kolkata",
                NaturalLanguageTemplate::DateQuestion,
            ),
        ] {
            let prepared = prepare_source(source);
            assert_eq!(prepared.source(), expected, "{source}");
            assert_eq!(
                prepared.interpretation().unwrap().template,
                template,
                "{source}"
            );
        }
    }

    #[test]
    fn prepares_concise_current_time_and_date_phrases() {
        for (source, expected) in [
            ("current time in Kolkata", "time in Kolkata"),
            ("the current date", "today"),
            ("today's date", "today"),
        ] {
            let prepared = prepare_source(source);
            assert_eq!(prepared.source(), expected, "{source}");
            assert_eq!(
                prepared.interpretation().unwrap().template,
                NaturalLanguageTemplate::SemanticTemporal,
                "{source}"
            );
        }
    }

    #[test]
    fn evaluates_added_percentage_conversion_and_temporal_question_forms() {
        let engine = Engine::new();
        for (source, expected) in [
            ("20 is what percent of 50", "40%"),
            ("what percentage is 30 off 50", "40%"),
            ("convert 500 from mL to L", "0.5 L"),
            ("how many g are there in 1 kg?", "1000 g"),
        ] {
            let result = engine.evaluate(source, &EvaluationContext::default());
            assert!(result.is_ok(), "{source}: {:?}", result.diagnostics);
            assert_eq!(result.value.unwrap().as_display(), expected, "{source}");
        }

        let temporal_context = TemporalContext::from_unix_seconds(0, "UTC").unwrap();
        let context = EvaluationContext::default().with_temporal_context(temporal_context);
        let result = engine.evaluate("what is the current time in Kolkata?", &context);
        assert!(matches!(
            result.value,
            Some(Value::DateTime { ref value })
                if value.unix_seconds() == 0 && value.time_zone() == "Asia/Kolkata"
        ));
    }

    #[test]
    fn accepts_exact_courtesy_wrappers_and_rejects_unrecognized_prose() {
        for source in [
            "please what is the result of 1 + 2?",
            "tell me what is the result of 1 + 2?",
            "please tell me what is the result of 1 + 2?",
            "can you what is the result of 1 + 2?",
            "could you please what is the result of 1 + 2?",
            "would you tell me what is the result of 1 + 2?",
            "can you please tell me what is the result of 1 + 2?",
        ] {
            let prepared = prepare_source(source);
            assert_eq!(prepared.source(), "1 + 2", "{source}");
            assert_eq!(
                prepared.interpretation().unwrap().rules,
                vec![
                    NaturalLanguageRule::CourtesyPrefix,
                    NaturalLanguageRule::QuestionResultOrValueOf,
                ],
                "{source}"
            );
        }

        for source in [
            "tell me a story about 1 + 2",
            "what time is it beside Kolkata",
            "how does 1 + 2 equal",
        ] {
            let prepared = prepare_source(source);
            assert_eq!(prepared.source(), source, "{source}");
            assert!(prepared.interpretation().is_none(), "{source}");
        }

        // v3 permits prose only outside one contiguous, documented
        // calculator query. The extracted query remains transparent to the
        // caller rather than silently discarding the preamble.
        let outer_prose = prepare_source("tell me that how much is 1 kg in g");
        assert_eq!(outer_prose.source(), "1 kg in g");
        let interpretation = outer_prose.interpretation().unwrap();
        assert_eq!(
            interpretation.confidence,
            super::NaturalLanguageConfidence::High
        );
        assert_eq!(
            interpretation.ignored_preamble.unwrap().text,
            "tell me that "
        );

        // Terminal punctuation alone is permitted for strict expressions. It
        // does not make unrecognized English valid; the strict evaluator will
        // still reject this source after the transparent punctuation cleanup.
        let malformed_question = prepare_source("what time is it beside Kolkata?");
        assert_eq!(
            malformed_question.source(),
            "what time is it beside Kolkata"
        );
        assert_eq!(
            malformed_question.interpretation().unwrap().template,
            NaturalLanguageTemplate::ExpressionQuestion
        );

        // The generic documented `what is <expression>` wrapper is retained.
        // Word numbers are still rejected later by the strict grammar rather
        // than causing this exact question envelope to be silently discarded.
        let word_numbers = prepare_source("what is one plus two?");
        assert_eq!(word_numbers.source(), "one plus two");
        assert_eq!(
            word_numbers.interpretation().unwrap().template,
            NaturalLanguageTemplate::WhatIs
        );
    }

    #[test]
    fn accepts_outer_blank_lines_and_normalizes_each_program_statement() {
        for source in [
            "\nwhat is the conversion for 1 kg to g?\n\n",
            "\r\n\twhat is the conversion for 1 kg to g?  \r\n\r\n",
        ] {
            let prepared = prepare_source(source);
            assert_eq!(prepared.source(), "1 kg to g", "{source:?}");
            assert_eq!(
                prepared.interpretation().unwrap().template,
                NaturalLanguageTemplate::ConversionQuestion,
                "{source:?}"
            );
        }

        for (source, expected) in [
            (
                "what is the conversion for 1 kg to g?\n1 + 1",
                "1 kg to g\n1 + 1",
            ),
            (
                "what is the conversion for 1 kg to g?; 1 + 1",
                "1 kg to g; 1 + 1",
            ),
            (
                "// conversion question\nwhat is the conversion for 1 kg to g?",
                "// conversion question\n1 kg to g",
            ),
            (
                "what is the conversion for 1 kg to g?\n// conversion question",
                "1 kg to g\n// conversion question",
            ),
        ] {
            let prepared = prepare_source(source);
            assert_eq!(prepared.source(), expected, "{source:?}");
            assert_eq!(prepared.interpretations().len(), 1, "{source:?}");
        }
    }

    #[test]
    fn maps_slice_diagnostics_back_to_the_original_question() {
        let source = "\r\n  how much is 1 pound in madeupunit?  \r\n";
        let prepared = prepare_source(source);
        let mapped = prepared.translate_diagnostic(Diagnostic::new(
            DiagnosticCode::UnknownUnit,
            "unknown unit",
            Span::new(11, 21),
        ));
        let expected_start = source.find("madeupunit").unwrap();
        assert_eq!(mapped.span, Span::new(expected_start, expected_start + 10));
    }

    #[test]
    fn composes_operator_rewrite_mapping_and_updates_interpretation() {
        let source = "what is the result of 10 divided by bad?";
        let mut prepared = prepare_source(source);
        let before = prepared.source().to_owned();
        assert_eq!(before, "10 divided by bad");
        prepared.apply_rewrite(
            "10 / bad".to_owned(),
            [
                SourceMapSegment::new(Span::new(0, 2), Span::new(0, 2)),
                SourceMapSegment::new(Span::new(3, 4), Span::new(3, 13)),
                SourceMapSegment::new(Span::new(5, 8), Span::new(14, 17)),
            ],
            [NaturalLanguageRule::DivisionDividedBy],
        );
        assert_eq!(prepared.source(), "10 / bad");
        let interpretation = prepared.interpretation().unwrap();
        assert_eq!(
            interpretation.template,
            NaturalLanguageTemplate::ResultOrValueOf
        );
        assert_eq!(interpretation.normalized_source, "10 / bad");
        assert_eq!(
            interpretation.rules,
            vec![
                NaturalLanguageRule::QuestionResultOrValueOf,
                NaturalLanguageRule::DivisionDividedBy,
            ]
        );
        let mapped = prepared.translate_diagnostic(Diagnostic::new(
            DiagnosticCode::UnknownIdentifier,
            "unknown identifier",
            Span::new(5, 8),
        ));
        let expected_start = source.find("bad").unwrap();
        assert_eq!(mapped.span, Span::new(expected_start, expected_start + 3));
    }

    #[test]
    fn terminal_courtesy_suffix_wins_over_a_variable_like_list_item() {
        let source = "Please calculate the sum of 12 and 30, thanks!";
        let prepared = prepare_source(source);
        assert_eq!(prepared.source(), "(12) + (30)");
        let interpretation = prepared.interpretation().unwrap();
        assert_eq!(
            interpretation.confidence,
            super::NaturalLanguageConfidence::High
        );
        assert_eq!(interpretation.ignored_preamble.unwrap().text, "Please ");
        assert_eq!(interpretation.ignored_suffix.unwrap().text, ", thanks!");
        assert!(interpretation.ignored_fragments.is_empty());

        let evaluated = Engine::new().evaluate(source, &EvaluationContext::default());
        assert!(evaluated.is_ok(), "{:?}", evaluated.diagnostics);
        assert_eq!(evaluated.value.unwrap().as_display(), "42");

        for source in [
            "calculate the sum of 12 and 30, thank you!",
            "calculate the sum of 12 and 30, thx!",
            "calculate the sum of 12 and 30, please!",
            "calculate the sum of 12 and 30, thanks!\r\n",
            "calculate the sum of 12 and 30, please thanks!",
            "calculate the sum of 12 and 30, thanks, please!",
        ] {
            assert_eq!(prepare_source(source).source(), "(12) + (30)", "{source}");
        }

        let chained = Engine::new().evaluate(
            "hey, calculate sum of 1, 2 and 3 please thanks",
            &EvaluationContext::default(),
        );
        assert!(chained.is_ok(), "{:?}", chained.diagnostics);
        assert_eq!(chained.value.unwrap().as_display(), "6");

        // An ordinary strict binding named `thanks` is never treated as a
        // courtesy suffix because there is no natural-language query context.
        let strict = "thanks = 7\nthanks";
        let prepared = prepare_source(strict);
        assert_eq!(prepared.source(), strict);
        assert!(prepared.interpretation().is_none());
    }

    #[test]
    fn bounded_wrapper_typos_recover_concise_time_queries_only() {
        let exact = prepare_source("what time in Kolkata");
        assert_eq!(exact.source(), "time in Kolkata");
        assert_eq!(
            exact.interpretation().unwrap().confidence,
            super::NaturalLanguageConfidence::Exact
        );

        let one_edit = prepare_source("whay time");
        assert_eq!(one_edit.source(), "time");
        let interpretation = one_edit.interpretation().unwrap();
        assert_eq!(
            interpretation.confidence,
            super::NaturalLanguageConfidence::High
        );
        assert_eq!(interpretation.corrections.len(), 1);
        assert_eq!(interpretation.corrections[0].original, "whay");
        assert_eq!(interpretation.corrections[0].replacement, "what");

        let two_edits = prepare_source("wahs time in Kolkata");
        assert_eq!(two_edits.source(), "time in Kolkata");
        let interpretation = two_edits.interpretation().unwrap();
        assert_eq!(
            interpretation.confidence,
            super::NaturalLanguageConfidence::BestEffort
        );
        assert_eq!(interpretation.corrections.len(), 1);
        assert_eq!(interpretation.corrections[0].original, "wahs");
        assert_eq!(interpretation.corrections[0].replacement, "what");

        let two_tokens = prepare_source("whay tiem");
        assert_eq!(two_tokens.source(), "time");
        let interpretation = two_tokens.interpretation().unwrap();
        assert_eq!(
            interpretation.confidence,
            super::NaturalLanguageConfidence::BestEffort
        );
        assert_eq!(interpretation.corrections.len(), 2);
        assert_eq!(interpretation.corrections[0].replacement, "what");
        assert_eq!(interpretation.corrections[1].replacement, "time");

        let conversion = prepare_source("whay is the convertion for 1 kg into g?");
        assert_eq!(conversion.source(), "1 kg to g");
        assert_eq!(conversion.interpretation().unwrap().corrections.len(), 2);

        let temporal_context = TemporalContext::from_unix_seconds(0, "UTC").unwrap();
        let context = EvaluationContext::default().with_temporal_context(temporal_context);
        let evaluated = Engine::new().evaluate("wahs time in Kolkata", &context);
        assert!(evaluated.is_ok(), "{:?}", evaluated.diagnostics);
        assert!(matches!(
            evaluated.value,
            Some(Value::DateTime { ref value }) if value.time_zone() == "Asia/Kolkata"
        ));
    }

    #[test]
    fn fuzzy_recovery_never_edits_calculator_data_or_scoped_variables() {
        for source in [
            "what is plsu 1 and 2?",
            "what time in Kolkta",
            "value = 1\nvalue",
            "measure = 1 kg\nmeasure",
        ] {
            let prepared = prepare_source(source);
            let corrections = prepared
                .interpretations()
                .iter()
                .flat_map(|statement| statement.interpretation.corrections.iter())
                .collect::<Vec<_>>();
            assert!(corrections.is_empty(), "{source}: {prepared:?}");
        }

        let assigned = prepare_source("answer = Please calculate the sum of 12 and 30, thanks!");
        assert_eq!(assigned.source(), "answer = (12) + (30)");
        assert_eq!(assigned.interpretations().len(), 1);

        let variable_like = prepare_source("calculate timd + 1, thanks!");
        assert_eq!(variable_like.source(), "timd + 1");
        assert!(
            variable_like
                .interpretation()
                .unwrap()
                .corrections
                .is_empty()
        );
    }

    #[test]
    fn proximity_matcher_accepts_wrapper_typo_and_outer_prose() {
        let source = "could you please tell me what is the convertion for 1 kg into g?";
        let (corrected, corrections) =
            super::correct_wrapper_terms("what is the convertion for 1 kg into g?").unwrap();
        assert_eq!(corrected, "what is the conversion for 1 kg into g?");
        assert_eq!(corrections[0].original, "convertion");
        assert!(super::strict_source_is_valid(
            "1 kg to g",
            &crate::UnitCatalog::standard()
        ));
        let what_start = source.find("what").unwrap();
        let direct = super::prepare_proximity_candidate(
            source,
            super::StatementSlice {
                index: 0,
                content: Span::new(0, source.len()),
                has_comment: false,
            },
            Span::new(0, source.len()),
            super::ProximityCandidate {
                span: Span::new(what_start, source.len()),
                has_courtesy_suffix: false,
            },
            &crate::UnitCatalog::standard(),
        )
        .unwrap();
        assert_eq!(direct.transform.normalized_source, "1 kg to g");
        let prepared = prepare_source(source);
        assert_eq!(prepared.source(), "1 kg to g");
        let interpretation = prepared.interpretation().unwrap();
        assert_eq!(
            interpretation.template,
            NaturalLanguageTemplate::ConversionQuestion
        );
        assert_eq!(
            interpretation.confidence,
            super::NaturalLanguageConfidence::High
        );
        assert_eq!(interpretation.corrections[0].original, "convertion");
        assert_eq!(interpretation.corrections[0].replacement, "conversion");
    }
}
