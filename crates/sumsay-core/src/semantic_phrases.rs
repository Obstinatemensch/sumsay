//! Exact, deterministic semantic calculator phrases.
//!
//! This module deliberately recognizes only complete, documented phrases and
//! always emits ordinary SumSay source. It is not a prose extractor: a phrase
//! embedded in another expression, a multiline program, or an incomplete
//! shape is left for the strict parser to reject.

use crate::Span;

/// The broad semantic family of one normalized phrase.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SemanticPhraseKind {
    Arithmetic,
    Function,
    Percentage,
    Programmer,
    Display,
}

/// An exact semantic phrase used to derive strict SumSay source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SemanticPhraseRule {
    SumOf,
    DifferenceOf,
    DifferenceBetween,
    ProductOf,
    QuotientOf,
    AddTo,
    SubtractFrom,
    MultiplyBy,
    DivideBy,
    SquareRoot,
    CubeRoot,
    OrdinalRoot,
    NaturalLog,
    LogBase,
    FunctionAlias,
    LogarithmicRatioFunction,
    MinimumOf,
    MaximumOf,
    PowerOf,
    RaiseToPower,
    Exponential,
    ExponentialBase2,
    ExponentialBase10,
    PercentIncreaseBy,
    PercentDecreaseBy,
    PercentReduceBy,
    PercentIncreaseFrom,
    PercentDecreaseFrom,
    PercentReductionFrom,
    PercentWhatOf,
    PercentWhatOn,
    PercentWhatOff,
    LeftShift,
    RightShift,
    BitwiseAndOf,
    BitwiseOrOf,
    BitwiseXorOf,
    FormatBinary,
    FormatOctal,
    FormatDecimal,
    FormatHexadecimal,
    FormatScientific,
}

/// A complete exact semantic phrase rewritten into strict SumSay source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SemanticRewrite {
    pub(crate) canonical_source: String,
    pub(crate) kind: SemanticPhraseKind,
    pub(crate) rules: Vec<SemanticPhraseRule>,
}

/// A source-local spelling correction made while recognizing a documented
/// semantic phrase head. The natural-language layer turns this into public
/// interpretation metadata after it composes the enclosing source map.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SemanticPhraseCorrection {
    pub(crate) original: String,
    pub(crate) replacement: String,
    pub(crate) span: Span,
    pub(crate) edits: usize,
}

/// A semantic rewrite plus the bounded phrase-head repairs that made it
/// recognizable. Exact semantic rewrites continue to use [`SemanticRewrite`]
/// directly so ordinary parsing does not pay for correction bookkeeping.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct FuzzySemanticRewrite {
    pub(crate) rewrite: SemanticRewrite,
    pub(crate) corrections: Vec<SemanticPhraseCorrection>,
}

/// Normalize one whole, single-statement semantic calculator phrase.
///
/// The caller is responsible for composing its source-map policy. Reordered
/// forms such as `subtract 5 from 20` intentionally use the caller's broad
/// phrase span rather than claiming a misleading byte-precise mapping.
#[must_use]
pub(crate) fn prepare_semantic_phrase(source: &str) -> Option<SemanticRewrite> {
    let source = source.trim();
    if source.is_empty() || source.contains(['\r', '\n', ';']) {
        return None;
    }
    prepare_fragment(source, 0)
}

/// Rebuilds a whole semantic phrase after bounded corrections to its fixed
/// phrase head, then validates that reconstruction through the exact parser.
///
/// This deliberately never searches an operand or rewrites an arbitrary
/// identifier. Only the documented words at the beginning of a complete
/// semantic form participate, each correction costs exactly one edit, and at
/// most two long words may be corrected. The returned rewrite is therefore
/// indistinguishable from an exact semantic rewrite to the evaluator.
#[must_use]
pub(crate) fn prepare_fuzzy_semantic_phrase(source: &str) -> Option<FuzzySemanticRewrite> {
    let leading_trimmed_bytes = source.len().saturating_sub(source.trim_start().len());
    let source = source.trim();
    if source.is_empty()
        || source.contains(['\r', '\n', ';'])
        || prepare_semantic_phrase(source).is_some()
    {
        return None;
    }

    // `prepare_fragment` accepts this one optional article, so keep it outside
    // the corrected phrase head rather than treating it as a fuzzy token.
    let (article, source, article_bytes) = if let Some(body) = strip_ascii_prefix(source, "the ") {
        ("the ", body, "the ".len())
    } else {
        ("", source, 0)
    };

    for (input_head, canonical_head) in FUZZY_SEMANTIC_HEADS {
        let Some(reconstructed) =
            reconstruct_fuzzy_semantic_head(source, input_head, canonical_head, article)
        else {
            continue;
        };
        if let Some(rewrite) = prepare_semantic_phrase(&reconstructed.source) {
            return Some(FuzzySemanticRewrite {
                rewrite,
                corrections: reconstructed
                    .corrections
                    .into_iter()
                    .map(|mut correction| {
                        correction.span = Span::new(
                            correction
                                .span
                                .start
                                .saturating_add(leading_trimmed_bytes + article_bytes),
                            correction
                                .span
                                .end
                                .saturating_add(leading_trimmed_bytes + article_bytes),
                        );
                        correction
                    })
                    .collect(),
            });
        }
    }

    None
}

/// Documented phrase heads eligible for bounded typo recovery. The left form
/// is what can appear in input; the right form is the exact parser spelling.
/// `shift left`/`shift right` are intentional fixed-head compatibility forms
/// whose exact semantic equivalents use `left shift`/`right shift`.
const FUZZY_SEMANTIC_HEADS: &[(&str, &str)] = &[
    ("absolute value of", "absolute value of"),
    ("acos of", "acos of"),
    ("add", "add"),
    ("amplitude ratio of", "amplitude ratio of"),
    ("arccosine of", "arccosine of"),
    ("arccos of", "arccos of"),
    ("arcsine of", "arcsine of"),
    ("arcsin of", "arcsin of"),
    ("arctangent of", "arctangent of"),
    ("arctan of", "arctan of"),
    ("asin of", "asin of"),
    ("atan of", "atan of"),
    ("base 10 exponential of", "base 10 exponential of"),
    ("base 2 exponential of", "base 2 exponential of"),
    ("bels of", "bels of"),
    ("binary log of", "binary log of"),
    ("binary representation of", "binary representation of"),
    ("bitwise and of", "bitwise and of"),
    ("bitwise or of", "bitwise or of"),
    ("bitwise xor of", "bitwise xor of"),
    ("ceiling of", "ceiling of"),
    ("ceil of", "ceil of"),
    ("common log of", "common log of"),
    ("cosine of", "cosine of"),
    ("cos of", "cos of"),
    ("cosecant of", "cosecant of"),
    ("cosec of", "cosec of"),
    ("cotangent of", "cotangent of"),
    ("cot of", "cot of"),
    ("cube root of", "cube root of"),
    ("cube of", "cube of"),
    ("csc of", "csc of"),
    ("decimal representation of", "decimal representation of"),
    ("decibels of", "decibels of"),
    ("decrease", "decrease"),
    ("difference between", "difference between"),
    ("difference of", "difference of"),
    ("display", "display"),
    ("divide", "divide"),
    ("exclusive or of", "exclusive or of"),
    ("exp of", "exp of"),
    ("exponential of", "exponential of"),
    ("factorial of", "factorial of"),
    ("floor of", "floor of"),
    ("format", "format"),
    (
        "hexadecimal representation of",
        "hexadecimal representation of",
    ),
    ("hyperbolic cosine of", "hyperbolic cosine of"),
    ("hyperbolic sine of", "hyperbolic sine of"),
    ("hyperbolic tangent of", "hyperbolic tangent of"),
    ("increase", "increase"),
    ("left shift", "left shift"),
    ("logarithm base", "logarithm base"),
    ("log base", "log base"),
    ("maximum of", "maximum of"),
    ("minimum of", "minimum of"),
    ("multiply", "multiply"),
    ("natural log of", "natural log of"),
    ("nepers of", "nepers of"),
    ("octal representation of", "octal representation of"),
    ("percent decrease from", "percent decrease from"),
    ("percent increase from", "percent increase from"),
    ("percent reduction from", "percent reduction from"),
    ("percentage decrease from", "percentage decrease from"),
    ("percentage increase from", "percentage increase from"),
    ("percentage reduction from", "percentage reduction from"),
    ("power ratio of", "power ratio of"),
    ("power of", "power of"),
    ("product of", "product of"),
    ("quotient of", "quotient of"),
    ("raise", "raise"),
    ("reduce", "reduce"),
    ("render", "render"),
    ("right shift", "right shift"),
    ("round of", "round of"),
    ("round", "round"),
    ("scientific notation of", "scientific notation of"),
    ("secant of", "secant of"),
    ("sec of", "sec of"),
    ("shift left", "left shift"),
    ("shift right", "right shift"),
    ("show", "show"),
    ("sine of", "sine of"),
    ("sin of", "sin of"),
    ("square root of", "square root of"),
    ("square of", "square of"),
    ("subtract", "subtract"),
    ("sum of", "sum of"),
    ("tangent of", "tangent of"),
    ("tan of", "tan of"),
    ("total of", "total of"),
    ("what percentage is", "what percentage is"),
    ("what percent is", "what percent is"),
];

const MAX_FUZZY_SEMANTIC_HEAD_CORRECTIONS: usize = 2;
const MIN_FUZZY_SEMANTIC_WORD_BYTES: usize = 4;

struct ReconstructedSemanticHead {
    source: String,
    corrections: Vec<SemanticPhraseCorrection>,
}

fn reconstruct_fuzzy_semantic_head(
    source: &str,
    input_head: &str,
    canonical_head: &str,
    article: &str,
) -> Option<ReconstructedSemanticHead> {
    let expected_words = input_head.split_ascii_whitespace().collect::<Vec<_>>();
    let word_spans = leading_ascii_word_spans(source, expected_words.len());
    if word_spans.len() != expected_words.len() {
        return None;
    }

    let mut corrections = Vec::new();
    for (expected, (start, end)) in expected_words.iter().zip(&word_spans) {
        let actual = source.get(*start..*end)?;
        if actual.eq_ignore_ascii_case(expected) {
            continue;
        }
        if actual.len() < MIN_FUZZY_SEMANTIC_WORD_BYTES
            && expected.len() < MIN_FUZZY_SEMANTIC_WORD_BYTES
        {
            return None;
        }
        if !ascii_word_within_one_edit(actual, expected) {
            return None;
        }
        corrections.push(SemanticPhraseCorrection {
            original: actual.to_owned(),
            replacement: (*expected).to_owned(),
            span: Span::new(*start, *end),
            edits: 1,
        });
        if corrections.len() > MAX_FUZZY_SEMANTIC_HEAD_CORRECTIONS {
            return None;
        }
    }

    let head_end = word_spans.last()?.1;
    let actual_head = source.get(..head_end)?;
    // Exact semantic parsing already failed above. A spelling/spacing recovery
    // or one explicit compatibility-order head must have changed the source.
    if corrections.is_empty() && actual_head.eq_ignore_ascii_case(canonical_head) {
        return None;
    }
    Some(ReconstructedSemanticHead {
        source: format!("{article}{canonical_head}{}", &source[head_end..]),
        corrections,
    })
}

fn leading_ascii_word_spans(source: &str, maximum: usize) -> Vec<(usize, usize)> {
    let bytes = source.as_bytes();
    let mut spans = Vec::with_capacity(maximum);
    let mut cursor = 0_usize;
    while cursor < bytes.len() && spans.len() < maximum {
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor == bytes.len() {
            break;
        }
        let start = cursor;
        while cursor < bytes.len() && !bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        spans.push((start, cursor));
    }
    spans
}

fn ascii_word_within_one_edit(actual: &str, expected: &str) -> bool {
    if !actual.is_ascii() || !expected.is_ascii() {
        return false;
    }
    let actual = actual.as_bytes();
    let expected = expected.as_bytes();
    if actual.len().abs_diff(expected.len()) > 1 {
        return false;
    }

    let first_difference = actual
        .iter()
        .zip(expected)
        .position(|(left, right)| !left.eq_ignore_ascii_case(right));
    let Some(index) = first_difference else {
        return true;
    };

    match actual.len().cmp(&expected.len()) {
        std::cmp::Ordering::Equal => {
            // One replacement or one adjacent transposition (for example,
            // `shfit` → `shift`).
            ascii_bytes_equal_ignore_case(&actual[index + 1..], &expected[index + 1..])
                || (index + 1 < actual.len()
                    && actual[index].eq_ignore_ascii_case(&expected[index + 1])
                    && actual[index + 1].eq_ignore_ascii_case(&expected[index])
                    && ascii_bytes_equal_ignore_case(&actual[index + 2..], &expected[index + 2..]))
        }
        std::cmp::Ordering::Greater => {
            ascii_bytes_equal_ignore_case(&actual[index + 1..], &expected[index..])
        }
        std::cmp::Ordering::Less => {
            ascii_bytes_equal_ignore_case(&actual[index..], &expected[index + 1..])
        }
    }
}

fn ascii_bytes_equal_ignore_case(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| left.eq_ignore_ascii_case(right))
}

const MAX_NESTED_PHRASES: usize = 8;

fn prepare_fragment(source: &str, depth: usize) -> Option<SemanticRewrite> {
    if depth > MAX_NESTED_PHRASES {
        return None;
    }
    let source = strip_leading_article(source.trim());

    try_programmer_phrase(source, depth)
        .or_else(|| try_display_phrase(source, depth))
        .or_else(|| try_percentage_phrase(source, depth))
        .or_else(|| try_function_phrase(source, depth))
        .or_else(|| try_arithmetic_phrase(source, depth))
}

fn try_arithmetic_phrase(source: &str, depth: usize) -> Option<SemanticRewrite> {
    for (prefix, operator, rule) in [
        ("sum of ", "+", SemanticPhraseRule::SumOf),
        ("total of ", "+", SemanticPhraseRule::SumOf),
        ("product of ", "*", SemanticPhraseRule::ProductOf),
    ] {
        let Some(body) = strip_ascii_prefix(source, prefix) else {
            continue;
        };
        let values = split_top_level_list(body)?;
        if values.len() < 2 {
            return None;
        }
        return Some(join_operation(
            values,
            operator,
            SemanticPhraseKind::Arithmetic,
            rule,
            depth,
        ));
    }

    for (prefix, separator, operator, rule) in [
        (
            "difference of ",
            " and ",
            "-",
            SemanticPhraseRule::DifferenceOf,
        ),
        (
            "difference between ",
            " and ",
            "-",
            SemanticPhraseRule::DifferenceBetween,
        ),
        ("quotient of ", " and ", "/", SemanticPhraseRule::QuotientOf),
    ] {
        let Some(body) = strip_ascii_prefix(source, prefix) else {
            continue;
        };
        let (left, right) = split_exactly_two(body, separator)?;
        return Some(binary_operation(
            left,
            right,
            operator,
            SemanticPhraseKind::Arithmetic,
            rule,
            depth,
        ));
    }

    for (prefix, separator, operator, reverse, rule) in [
        ("add ", " to ", "+", false, SemanticPhraseRule::AddTo),
        (
            "subtract ",
            " from ",
            "-",
            true,
            SemanticPhraseRule::SubtractFrom,
        ),
        (
            "multiply ",
            " by ",
            "*",
            false,
            SemanticPhraseRule::MultiplyBy,
        ),
        ("divide ", " by ", "/", false, SemanticPhraseRule::DivideBy),
    ] {
        let Some(body) = strip_ascii_prefix(source, prefix) else {
            continue;
        };
        let (left, right) = split_exactly_two(body, separator)?;
        let (left, right) = if reverse {
            (right, left)
        } else {
            (left, right)
        };
        return Some(binary_operation(
            left,
            right,
            operator,
            SemanticPhraseKind::Arithmetic,
            rule,
            depth,
        ));
    }

    None
}

fn try_function_phrase(source: &str, depth: usize) -> Option<SemanticRewrite> {
    for (prefix, function, rule) in [
        ("minimum of ", "min", SemanticPhraseRule::MinimumOf),
        ("maximum of ", "max", SemanticPhraseRule::MaximumOf),
    ] {
        let Some(body) = strip_ascii_prefix(source, prefix) else {
            continue;
        };
        let values = split_top_level_list(body)?;
        return Some(function_list(values, function, rule, depth));
    }

    for (prefix, separator, rule) in [
        (
            "raise ",
            " to the power of ",
            SemanticPhraseRule::RaiseToPower,
        ),
        ("power of ", " to ", SemanticPhraseRule::PowerOf),
        ("raise ", " to ", SemanticPhraseRule::RaiseToPower),
    ] {
        let Some(body) = strip_ascii_prefix(source, prefix) else {
            continue;
        };
        let (base, exponent) = split_exactly_two(body, separator)?;
        let base = canonical_fragment(base, depth);
        let exponent = canonical_fragment(exponent, depth);
        let mut rules = vec![rule];
        rules.extend(base.rules);
        rules.extend(exponent.rules);
        return Some(SemanticRewrite {
            canonical_source: format!("pow({}, {})", base.source, exponent.source),
            kind: SemanticPhraseKind::Function,
            rules,
        });
    }

    for (prefix, function, rule) in [
        ("square root of ", "sqrt", SemanticPhraseRule::SquareRoot),
        ("cube root of ", "cbrt", SemanticPhraseRule::CubeRoot),
        ("natural log of ", "ln", SemanticPhraseRule::NaturalLog),
        ("common log of ", "log10", SemanticPhraseRule::FunctionAlias),
        ("binary log of ", "log2", SemanticPhraseRule::FunctionAlias),
        ("square of ", "pow2", SemanticPhraseRule::FunctionAlias),
        ("cube of ", "pow3", SemanticPhraseRule::FunctionAlias),
    ] {
        let Some(body) = strip_ascii_prefix(source, prefix) else {
            continue;
        };
        if body.trim().is_empty() {
            return None;
        }
        if function_phrase_has_top_level_continuation(body) {
            // The parser owns a documented `… of …` function phrase at any
            // expression position. Deferring a trailing top-level operation
            // to it makes `square root of 9 + cube root of 8` unambiguously
            // compose as `sqrt(9) + cbrt(8)`, rather than greedily absorbing
            // the whole remainder into the first function argument.
            continue;
        }
        let fragment = canonical_fragment(body, depth);
        let canonical_source = match function {
            // The strict language intentionally has no separate `pow2` or
            // `pow3` function. Keep these friendly aliases transparent by
            // lowering them to ordinary two-argument powers.
            "pow2" => format!("pow({}, 2)", fragment.source),
            "pow3" => format!("pow({}, 3)", fragment.source),
            _ => format!("{function}({})", fragment.source),
        };
        return Some(SemanticRewrite {
            canonical_source,
            kind: SemanticPhraseKind::Function,
            rules: prepend_rule(rule, fragment.rules),
        });
    }

    for (prefix, function, rule) in [
        (
            "base 2 exponential of ",
            "exp2",
            SemanticPhraseRule::ExponentialBase2,
        ),
        (
            "base 10 exponential of ",
            "exp10",
            SemanticPhraseRule::ExponentialBase10,
        ),
        ("exponential of ", "exp", SemanticPhraseRule::Exponential),
        ("exp of ", "exp", SemanticPhraseRule::Exponential),
    ] {
        let Some(body) = strip_ascii_prefix(source, prefix) else {
            continue;
        };
        if body.trim().is_empty() {
            return None;
        }
        if function_phrase_has_top_level_continuation(body) {
            continue;
        }
        let fragment = canonical_fragment(body, depth);
        return Some(SemanticRewrite {
            canonical_source: format!("{function}({})", fragment.source),
            kind: SemanticPhraseKind::Function,
            rules: prepend_rule(rule, fragment.rules),
        });
    }

    // A decimal-place suffix makes the intended arity unambiguous while
    // leaving strict `round(...)` calls and identifiers untouched.
    if let Some(body) = strip_ascii_prefix(source, "round ")
        && let Some((value, places)) = split_top_level_last(body, " to ")
    {
        let places = places.trim();
        for suffix in [" decimal places", " decimal place", " places", " place"] {
            let Some(count) = strip_ascii_suffix(places, suffix) else {
                continue;
            };
            let count = count.trim();
            if count.is_empty() || value.trim().is_empty() {
                return None;
            }
            let value = canonical_fragment(value, depth);
            let count = canonical_fragment(count, depth);
            let mut rules = vec![SemanticPhraseRule::FunctionAlias];
            rules.extend(value.rules);
            rules.extend(count.rules);
            return Some(SemanticRewrite {
                canonical_source: format!("round({}, {})", value.source, count.source),
                kind: SemanticPhraseKind::Function,
                rules,
            });
        }
    }

    if let Some((degree, body)) = ordinal_root_body(source) {
        let fragment = canonical_fragment(body, depth);
        return Some(SemanticRewrite {
            canonical_source: format!("root({}, {degree})", fragment.source),
            kind: SemanticPhraseKind::Function,
            rules: prepend_rule(SemanticPhraseRule::OrdinalRoot, fragment.rules),
        });
    }

    // These are exact function-led phrases rather than a fuzzy function-name
    // lookup. The output remains an ordinary supported SumSay call, so all
    // domain, dimensional, and resource checks continue to live in the strict
    // evaluator.
    for (prefix, function, rule) in [
        (
            "absolute value of ",
            "abs",
            SemanticPhraseRule::FunctionAlias,
        ),
        ("floor of ", "floor", SemanticPhraseRule::FunctionAlias),
        ("ceiling of ", "ceil", SemanticPhraseRule::FunctionAlias),
        ("ceil of ", "ceil", SemanticPhraseRule::FunctionAlias),
        ("round of ", "round", SemanticPhraseRule::FunctionAlias),
        ("factorial of ", "fact", SemanticPhraseRule::FunctionAlias),
        ("sine of ", "sin", SemanticPhraseRule::FunctionAlias),
        ("sin of ", "sin", SemanticPhraseRule::FunctionAlias),
        ("cosine of ", "cos", SemanticPhraseRule::FunctionAlias),
        ("cos of ", "cos", SemanticPhraseRule::FunctionAlias),
        ("tangent of ", "tan", SemanticPhraseRule::FunctionAlias),
        ("tan of ", "tan", SemanticPhraseRule::FunctionAlias),
        ("secant of ", "sec", SemanticPhraseRule::FunctionAlias),
        ("sec of ", "sec", SemanticPhraseRule::FunctionAlias),
        ("cosecant of ", "cosec", SemanticPhraseRule::FunctionAlias),
        ("cosec of ", "cosec", SemanticPhraseRule::FunctionAlias),
        ("csc of ", "csc", SemanticPhraseRule::FunctionAlias),
        ("cotangent of ", "cot", SemanticPhraseRule::FunctionAlias),
        ("cot of ", "cot", SemanticPhraseRule::FunctionAlias),
        ("arcsine of ", "asin", SemanticPhraseRule::FunctionAlias),
        ("arcsin of ", "asin", SemanticPhraseRule::FunctionAlias),
        ("asin of ", "asin", SemanticPhraseRule::FunctionAlias),
        ("arccosine of ", "acos", SemanticPhraseRule::FunctionAlias),
        ("arccos of ", "acos", SemanticPhraseRule::FunctionAlias),
        ("acos of ", "acos", SemanticPhraseRule::FunctionAlias),
        ("arctangent of ", "atan", SemanticPhraseRule::FunctionAlias),
        ("arctan of ", "atan", SemanticPhraseRule::FunctionAlias),
        ("atan of ", "atan", SemanticPhraseRule::FunctionAlias),
        (
            "hyperbolic sine of ",
            "sinh",
            SemanticPhraseRule::FunctionAlias,
        ),
        ("sinh of ", "sinh", SemanticPhraseRule::FunctionAlias),
        (
            "hyperbolic cosine of ",
            "cosh",
            SemanticPhraseRule::FunctionAlias,
        ),
        ("cosh of ", "cosh", SemanticPhraseRule::FunctionAlias),
        (
            "hyperbolic tangent of ",
            "tanh",
            SemanticPhraseRule::FunctionAlias,
        ),
        ("tanh of ", "tanh", SemanticPhraseRule::FunctionAlias),
        (
            "nepers of ",
            "nepers",
            SemanticPhraseRule::LogarithmicRatioFunction,
        ),
        (
            "bels of ",
            "bels",
            SemanticPhraseRule::LogarithmicRatioFunction,
        ),
        (
            "decibels of ",
            "decibels",
            SemanticPhraseRule::LogarithmicRatioFunction,
        ),
        (
            "amplitude ratio of ",
            "amplitude_ratio",
            SemanticPhraseRule::LogarithmicRatioFunction,
        ),
        (
            "power ratio of ",
            "power_ratio",
            SemanticPhraseRule::LogarithmicRatioFunction,
        ),
    ] {
        let Some(body) = strip_ascii_prefix(source, prefix) else {
            continue;
        };
        if body.trim().is_empty() {
            return None;
        }
        if function_phrase_has_top_level_continuation(body) {
            continue;
        }
        let fragment = canonical_fragment(body, depth);
        return Some(SemanticRewrite {
            canonical_source: format!("{function}({})", fragment.source),
            kind: SemanticPhraseKind::Function,
            rules: prepend_rule(rule, fragment.rules),
        });
    }

    for prefix in ["log base ", "logarithm base "] {
        let Some(body) = strip_ascii_prefix(source, prefix) else {
            continue;
        };
        let (base, value) = split_exactly_two(body, " of ")?;
        let base = canonical_fragment(base, depth);
        let value = canonical_fragment(value, depth);
        let mut rules = vec![SemanticPhraseRule::LogBase];
        rules.extend(base.rules);
        rules.extend(value.rules);
        return Some(SemanticRewrite {
            canonical_source: format!("log({}, {})", value.source, base.source),
            kind: SemanticPhraseKind::Function,
            rules,
        });
    }

    None
}

fn try_percentage_phrase(source: &str, depth: usize) -> Option<SemanticRewrite> {
    for (separator, keyword, rule) in [
        (
            " is what percent of ",
            "of",
            SemanticPhraseRule::PercentWhatOf,
        ),
        (
            " is what percentage of ",
            "of",
            SemanticPhraseRule::PercentWhatOf,
        ),
        (
            " is what percent on ",
            "on",
            SemanticPhraseRule::PercentWhatOn,
        ),
        (
            " is what percentage on ",
            "on",
            SemanticPhraseRule::PercentWhatOn,
        ),
        (
            " is what percent off ",
            "off",
            SemanticPhraseRule::PercentWhatOff,
        ),
        (
            " is what percentage off ",
            "off",
            SemanticPhraseRule::PercentWhatOff,
        ),
    ] {
        let Some((value, base)) = split_exactly_two(source, separator) else {
            continue;
        };
        return Some(percent_relation(value, base, keyword, rule, depth));
    }

    for prefix in ["what percent is ", "what percentage is "] {
        let Some(body) = strip_ascii_prefix(source, prefix) else {
            continue;
        };
        for (separator, keyword, rule) in [
            (" of ", "of", SemanticPhraseRule::PercentWhatOf),
            (" on ", "on", SemanticPhraseRule::PercentWhatOn),
            (" off ", "off", SemanticPhraseRule::PercentWhatOff),
        ] {
            let Some((value, base)) = split_exactly_two(body, separator) else {
                continue;
            };
            return Some(percent_relation(value, base, keyword, rule, depth));
        }
    }

    for (prefix, keyword, rule) in [
        ("increase ", "on", SemanticPhraseRule::PercentIncreaseBy),
        ("decrease ", "off", SemanticPhraseRule::PercentDecreaseBy),
        ("reduce ", "off", SemanticPhraseRule::PercentReduceBy),
    ] {
        let Some(body) = strip_ascii_prefix(source, prefix) else {
            continue;
        };
        let (value, percent) = split_exactly_two(body, " by ")?;
        return Some(percent_by_value(value, percent, keyword, rule, depth));
    }

    for (prefix, keyword, rule) in [
        (
            "percent increase from ",
            "on",
            SemanticPhraseRule::PercentIncreaseFrom,
        ),
        (
            "percentage increase from ",
            "on",
            SemanticPhraseRule::PercentIncreaseFrom,
        ),
        (
            "percent decrease from ",
            "off",
            SemanticPhraseRule::PercentDecreaseFrom,
        ),
        (
            "percentage decrease from ",
            "off",
            SemanticPhraseRule::PercentDecreaseFrom,
        ),
        (
            "percent reduction from ",
            "off",
            SemanticPhraseRule::PercentReductionFrom,
        ),
        (
            "percentage reduction from ",
            "off",
            SemanticPhraseRule::PercentReductionFrom,
        ),
    ] {
        let Some(body) = strip_ascii_prefix(source, prefix) else {
            continue;
        };
        let (old, new) = split_exactly_two(body, " to ")?;
        let old = canonical_fragment(old, depth);
        let new = canonical_fragment(new, depth);
        let mut rules = vec![rule];
        rules.extend(old.rules);
        rules.extend(new.rules);
        return Some(SemanticRewrite {
            canonical_source: format!("({}) as a % {keyword} ({})", new.source, old.source),
            kind: SemanticPhraseKind::Percentage,
            rules,
        });
    }

    None
}

fn try_programmer_phrase(source: &str, depth: usize) -> Option<SemanticRewrite> {
    for (prefix, operator, rule) in [
        ("left shift ", "<<", SemanticPhraseRule::LeftShift),
        ("right shift ", ">>", SemanticPhraseRule::RightShift),
    ] {
        let Some(body) = strip_ascii_prefix(source, prefix) else {
            continue;
        };
        let (value, count) = split_exactly_two(body, " by ")?;
        return Some(binary_operation(
            value,
            count,
            operator,
            SemanticPhraseKind::Programmer,
            rule,
            depth,
        ));
    }

    for (prefix, operator, rule) in [
        ("bitwise and of ", "&", SemanticPhraseRule::BitwiseAndOf),
        ("bitwise or of ", "|", SemanticPhraseRule::BitwiseOrOf),
        ("bitwise xor of ", "xor", SemanticPhraseRule::BitwiseXorOf),
        ("exclusive or of ", "xor", SemanticPhraseRule::BitwiseXorOf),
    ] {
        let Some(body) = strip_ascii_prefix(source, prefix) else {
            continue;
        };
        let (left, right) = split_exactly_two(body, " and ")?;
        return Some(binary_operation(
            left,
            right,
            operator,
            SemanticPhraseKind::Programmer,
            rule,
            depth,
        ));
    }

    None
}

fn try_display_phrase(source: &str, depth: usize) -> Option<SemanticRewrite> {
    for prefix in ["format ", "display ", "show ", "render "] {
        let Some(body) = strip_ascii_prefix(source, prefix) else {
            continue;
        };
        if let Some((value, target)) =
            split_top_level_last(body, " as ").or_else(|| split_top_level_last(body, " in "))
            && let Some((display, rule)) = display_target(target)
        {
            return Some(display_rewrite(value, display, rule, depth));
        }
    }

    for (prefix, display, rule) in [
        (
            "binary representation of ",
            "bin",
            SemanticPhraseRule::FormatBinary,
        ),
        (
            "octal representation of ",
            "oct",
            SemanticPhraseRule::FormatOctal,
        ),
        (
            "decimal representation of ",
            "dec",
            SemanticPhraseRule::FormatDecimal,
        ),
        (
            "hexadecimal representation of ",
            "hex",
            SemanticPhraseRule::FormatHexadecimal,
        ),
        (
            "scientific notation of ",
            "sci",
            SemanticPhraseRule::FormatScientific,
        ),
    ] {
        let Some(value) = strip_ascii_prefix(source, prefix) else {
            continue;
        };
        if !value.trim().is_empty() {
            return Some(display_rewrite(value, display, rule, depth));
        }
    }

    for separator in [" as ", " in ", " to "] {
        if let Some((value, target)) = split_top_level_last(source, separator)
            && let Some((display, rule)) = display_target(target)
        {
            return Some(display_rewrite(value, display, rule, depth));
        }
    }

    None
}

fn binary_operation(
    left: &str,
    right: &str,
    operator: &str,
    kind: SemanticPhraseKind,
    rule: SemanticPhraseRule,
    depth: usize,
) -> SemanticRewrite {
    let left = canonical_fragment(left, depth);
    let right = canonical_fragment(right, depth);
    let mut rules = vec![rule];
    rules.extend(left.rules);
    rules.extend(right.rules);
    SemanticRewrite {
        canonical_source: format!("({}) {operator} ({})", left.source, right.source),
        kind,
        rules,
    }
}

fn join_operation(
    values: Vec<&str>,
    operator: &str,
    kind: SemanticPhraseKind,
    rule: SemanticPhraseRule,
    depth: usize,
) -> SemanticRewrite {
    let fragments = values
        .into_iter()
        .map(|value| canonical_fragment(value, depth))
        .collect::<Vec<_>>();
    let canonical_source = fragments
        .iter()
        .map(|fragment| format!("({})", fragment.source))
        .collect::<Vec<_>>()
        .join(&format!(" {operator} "));
    let mut rules = vec![rule];
    for fragment in fragments {
        rules.extend(fragment.rules);
    }
    SemanticRewrite {
        canonical_source,
        kind,
        rules,
    }
}

fn function_list(
    values: Vec<&str>,
    function: &str,
    rule: SemanticPhraseRule,
    depth: usize,
) -> SemanticRewrite {
    let fragments = values
        .into_iter()
        .map(|value| canonical_fragment(value, depth))
        .collect::<Vec<_>>();
    let canonical_source = format!(
        "{function}({})",
        fragments
            .iter()
            .map(|fragment| fragment.source.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let mut rules = vec![rule];
    for fragment in fragments {
        rules.extend(fragment.rules);
    }
    SemanticRewrite {
        canonical_source,
        kind: SemanticPhraseKind::Function,
        rules,
    }
}

fn percent_by_value(
    value: &str,
    percent: &str,
    keyword: &str,
    rule: SemanticPhraseRule,
    depth: usize,
) -> SemanticRewrite {
    let value = canonical_fragment(value, depth);
    let percent = canonical_fragment(percent, depth);
    let mut rules = vec![rule];
    rules.extend(value.rules);
    rules.extend(percent.rules);
    SemanticRewrite {
        canonical_source: format!("({}) {keyword} ({})", percent.source, value.source),
        kind: SemanticPhraseKind::Percentage,
        rules,
    }
}

fn percent_relation(
    value: &str,
    base: &str,
    keyword: &str,
    rule: SemanticPhraseRule,
    depth: usize,
) -> SemanticRewrite {
    let value = canonical_fragment(value, depth);
    let base = canonical_fragment(base, depth);
    let mut rules = vec![rule];
    rules.extend(value.rules);
    rules.extend(base.rules);
    SemanticRewrite {
        canonical_source: format!("({}) as a % {keyword} ({})", value.source, base.source),
        kind: SemanticPhraseKind::Percentage,
        rules,
    }
}

fn display_rewrite(
    value: &str,
    display: &str,
    rule: SemanticPhraseRule,
    depth: usize,
) -> SemanticRewrite {
    let value = canonical_fragment(value, depth);
    let mut rules = vec![rule];
    rules.extend(value.rules);
    SemanticRewrite {
        canonical_source: format!("({}) in {display}", value.source),
        kind: SemanticPhraseKind::Display,
        rules,
    }
}

struct CanonicalFragment {
    source: String,
    rules: Vec<SemanticPhraseRule>,
}

fn canonical_fragment(source: &str, depth: usize) -> CanonicalFragment {
    let source = source.trim();
    if depth < MAX_NESTED_PHRASES
        && let Some(rewrite) = prepare_fragment(source, depth + 1)
    {
        return CanonicalFragment {
            source: rewrite.canonical_source,
            rules: rewrite.rules,
        };
    }
    CanonicalFragment {
        source: source.to_owned(),
        rules: Vec::new(),
    }
}

/// Whether a function-led phrase contains an outer operation that belongs to
/// the enclosing expression rather than its argument. The whole-statement
/// normalizer intentionally leaves those forms to the parser's contextual
/// `… of …` production, which can compose them with normal precedence.
///
/// This is deliberately a conservative recognizer: it only notices clear
/// top-level calculator operators and conversion words, while parentheses and
/// quoted strings remain part of the function argument. If it cannot prove a
/// continuation exists, the established whole-phrase lowering remains in
/// place.
fn function_phrase_has_top_level_continuation(source: &str) -> bool {
    let mut cursor = 0;
    let mut depth = 0_usize;
    let mut quoted = false;
    let mut escaped = false;

    while cursor < source.len() {
        let character = match source[cursor..].chars().next() {
            Some(character) => character,
            None => break,
        };
        if quoted {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                quoted = false;
            }
            cursor += character.len_utf8();
            continue;
        }

        match character {
            '"' => quoted = true,
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            '+' | '*' | '/' | '^' | '×' | '÷' if depth == 0 => {
                if is_binary_symbol(source, cursor, character) {
                    return true;
                }
            }
            '-' if depth == 0 => {
                if is_binary_symbol(source, cursor, character) {
                    return true;
                }
            }
            _ if depth == 0 && character.is_ascii_alphabetic() => {
                let start = cursor;
                cursor += character.len_utf8();
                while cursor < source.len()
                    && source[cursor..]
                        .chars()
                        .next()
                        .is_some_and(|next| next.is_ascii_alphabetic())
                {
                    cursor += source[cursor..]
                        .chars()
                        .next()
                        .expect("checked character")
                        .len_utf8();
                }
                let word = &source[start..cursor];
                if matches!(
                    word.to_ascii_lowercase().as_str(),
                    "plus"
                        | "minus"
                        | "times"
                        | "mul"
                        | "multiply"
                        | "divide"
                        | "divided"
                        | "over"
                        | "per"
                        | "mod"
                        | "modulo"
                        | "raised"
                        | "in"
                        | "to"
                        | "as"
                        | "and"
                        | "or"
                        | "xor"
                ) {
                    return true;
                }
                continue;
            }
            _ => {}
        }
        cursor += character.len_utf8();
    }
    false
}

fn is_binary_symbol(source: &str, cursor: usize, character: char) -> bool {
    let mut preceding = source[..cursor]
        .chars()
        .rev()
        .filter(|character| !character.is_whitespace());
    let previous = preceding.next();
    let next = source[cursor + character.len_utf8()..]
        .chars()
        .find(|character| !character.is_whitespace());
    let Some(previous) = previous else {
        return false;
    };
    if next.is_none() {
        return false;
    }
    if matches!(
        previous,
        '(' | '[' | '{' | ',' | '+' | '-' | '*' | '/' | '^' | '×' | '÷'
    ) {
        return false;
    }
    // A scientific exponent sign belongs to its numeric literal, as does a
    // unit exponent sign following `^` (covered above). Bare Euler's `e`
    // must remain an operand, so only accept an exponent marker that follows
    // a numeric mantissa.
    if matches!(character, '+' | '-') && matches!(previous, 'e' | 'E') {
        return !preceding.next().is_some_and(|before_exponent| {
            before_exponent.is_ascii_digit() || before_exponent == '.'
        });
    }
    true
}

fn prepend_rule(
    rule: SemanticPhraseRule,
    nested_rules: Vec<SemanticPhraseRule>,
) -> Vec<SemanticPhraseRule> {
    let mut rules = vec![rule];
    rules.extend(nested_rules);
    rules
}

fn display_target(source: &str) -> Option<(&'static str, SemanticPhraseRule)> {
    match source.trim().to_ascii_lowercase().as_str() {
        "binary" | "bin" | "base 2" => Some(("bin", SemanticPhraseRule::FormatBinary)),
        "octal" | "oct" | "base 8" => Some(("oct", SemanticPhraseRule::FormatOctal)),
        "decimal" | "dec" | "base 10" => Some(("dec", SemanticPhraseRule::FormatDecimal)),
        "hexadecimal" | "hex" | "base 16" => Some(("hex", SemanticPhraseRule::FormatHexadecimal)),
        "scientific" | "scientific notation" | "sci" => {
            Some(("sci", SemanticPhraseRule::FormatScientific))
        }
        _ => None,
    }
}

fn ordinal_root_body(source: &str) -> Option<(&str, &str)> {
    let (ordinal, remainder) = source.split_once(char::is_whitespace)?;
    let body = strip_ascii_prefix(remainder.trim_start(), "root of ")?;
    let (digits, suffix) = split_ascii_digits(ordinal)?;
    let degree = digits.parse::<u32>().ok()?;
    if !ordinal_suffix_matches(degree, suffix) || body.trim().is_empty() {
        return None;
    }
    Some((digits, body))
}

fn split_ascii_digits(source: &str) -> Option<(&str, &str)> {
    let digits_end = source.bytes().take_while(u8::is_ascii_digit).count();
    if digits_end == 0 || digits_end == source.len() {
        return None;
    }
    Some((&source[..digits_end], &source[digits_end..]))
}

fn ordinal_suffix_matches(value: u32, suffix: &str) -> bool {
    let expected = match value % 100 {
        11..=13 => "th",
        _ => match value % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        },
    };
    suffix.eq_ignore_ascii_case(expected)
}

fn split_exactly_two<'a>(source: &'a str, separator: &str) -> Option<(&'a str, &'a str)> {
    let (left, right) = split_top_level_first(source, separator)?;
    if split_top_level_first(right, separator).is_some() {
        return None;
    }
    let left = left.trim();
    let right = right.trim();
    (!left.is_empty() && !right.is_empty()).then_some((left, right))
}

fn split_top_level_list(source: &str) -> Option<Vec<&str>> {
    let mut values = Vec::new();
    let mut start = 0;
    let mut cursor = 0;
    let mut depth = 0_usize;
    let mut quoted = false;
    let mut escaped = false;

    while cursor < source.len() {
        let character = source[cursor..].chars().next()?;
        if quoted {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                quoted = false;
            }
            cursor += character.len_utf8();
            continue;
        }
        match character {
            '"' => quoted = true,
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                push_list_value(&mut values, &source[start..cursor])?;
                start = cursor + 1;
            }
            _ if depth == 0 && ascii_phrase_at(source, cursor, " and ") => {
                let before = source[start..cursor].trim();
                if before.is_empty() {
                    // Only the Oxford-comma `, and` spelling may have an
                    // empty segment before its final conjunction.
                    if !source[..cursor].trim_end().ends_with(',') {
                        return None;
                    }
                } else {
                    values.push(before);
                }
                cursor += " and ".len();
                start = cursor;
                continue;
            }
            _ => {}
        }
        cursor += character.len_utf8();
    }
    push_list_value(&mut values, &source[start..])?;
    (values.len() >= 2).then_some(values)
}

fn push_list_value<'a>(values: &mut Vec<&'a str>, raw: &'a str) -> Option<()> {
    let value = raw.trim();
    if value.is_empty() {
        return None;
    }
    values.push(value);
    Some(())
}

fn split_top_level_first<'a>(source: &'a str, phrase: &str) -> Option<(&'a str, &'a str)> {
    let mut cursor = 0;
    let mut depth = 0_usize;
    let mut quoted = false;
    let mut escaped = false;
    while cursor < source.len() {
        let character = source[cursor..].chars().next()?;
        if quoted {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                quoted = false;
            }
            cursor += character.len_utf8();
            continue;
        }
        match character {
            '"' => quoted = true,
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 && ascii_phrase_at(source, cursor, phrase) => {
                return Some((&source[..cursor], &source[cursor + phrase.len()..]));
            }
            _ => {}
        }
        cursor += character.len_utf8();
    }
    None
}

fn split_top_level_last<'a>(source: &'a str, phrase: &str) -> Option<(&'a str, &'a str)> {
    let mut candidate = None;
    let mut remainder = source;
    let mut consumed = 0;
    while let Some((left, right)) = split_top_level_first(remainder, phrase) {
        let position = consumed + left.len();
        candidate = Some((&source[..position], &source[position + phrase.len()..]));
        consumed = position + phrase.len();
        remainder = right;
    }
    candidate
}

fn strip_leading_article(source: &str) -> &str {
    strip_ascii_prefix(source, "the ").unwrap_or(source)
}

fn strip_ascii_prefix<'a>(source: &'a str, prefix: &str) -> Option<&'a str> {
    source
        .get(..prefix.len())?
        .eq_ignore_ascii_case(prefix)
        .then_some(&source[prefix.len()..])
}

fn strip_ascii_suffix<'a>(source: &'a str, suffix: &str) -> Option<&'a str> {
    let start = source.len().checked_sub(suffix.len())?;
    source
        .get(start..)?
        .eq_ignore_ascii_case(suffix)
        .then_some(source.get(..start)?)
}

fn ascii_phrase_at(source: &str, start: usize, phrase: &str) -> bool {
    source
        .get(start..start.saturating_add(phrase.len()))
        .is_some_and(|candidate| candidate.eq_ignore_ascii_case(phrase))
}

#[cfg(test)]
mod tests {
    use crate::{Engine, EvaluationContext, NaturalLanguageTemplate};

    use super::{
        SemanticPhraseKind, SemanticPhraseRule, prepare_fuzzy_semantic_phrase,
        prepare_semantic_phrase,
    };

    fn rewrite(source: &str) -> super::SemanticRewrite {
        prepare_semantic_phrase(source).unwrap_or_else(|| panic!("no rewrite for {source}"))
    }

    fn fuzzy_rewrite(source: &str) -> super::SemanticRewrite {
        prepare_fuzzy_semantic_phrase(source)
            .unwrap_or_else(|| panic!("no fuzzy rewrite for {source}"))
            .rewrite
    }

    #[test]
    fn normalizes_exact_arithmetic_noun_and_action_phrases() {
        for (source, expected, rule) in [
            (
                "sum of 1, 2 and 3",
                "(1) + (2) + (3)",
                SemanticPhraseRule::SumOf,
            ),
            (
                "difference between 9 and 4",
                "(9) - (4)",
                SemanticPhraseRule::DifferenceBetween,
            ),
            (
                "product of 2 and 3",
                "(2) * (3)",
                SemanticPhraseRule::ProductOf,
            ),
            (
                "quotient of 8 and 2",
                "(8) / (2)",
                SemanticPhraseRule::QuotientOf,
            ),
            (
                "subtract 5 from 20",
                "(20) - (5)",
                SemanticPhraseRule::SubtractFrom,
            ),
            ("add 5 to 20", "(5) + (20)", SemanticPhraseRule::AddTo),
            (
                "multiply 5 by 20",
                "(5) * (20)",
                SemanticPhraseRule::MultiplyBy,
            ),
            ("divide 20 by 5", "(20) / (5)", SemanticPhraseRule::DivideBy),
        ] {
            let rewrite = rewrite(source);
            assert_eq!(rewrite.kind, SemanticPhraseKind::Arithmetic, "{source}");
            assert_eq!(rewrite.canonical_source, expected, "{source}");
            assert_eq!(rewrite.rules[0], rule, "{source}");
        }
    }

    #[test]
    fn defers_function_phrases_with_top_level_continuations_to_the_parser() {
        for source in [
            "arctangent of 1 + arcsin of 1",
            "arctangent of 1 plus arcsin of 1",
            "arctangent of 1 in deg",
            "square root of 9 + cube root of 8",
        ] {
            assert!(prepare_semantic_phrase(source).is_none(), "{source}");
        }

        // Parentheses and scientific exponents remain part of one argument,
        // so the established whole-phrase lowering remains available.
        assert!(prepare_semantic_phrase("arctangent of (1 + 1)").is_some());
        assert!(prepare_semantic_phrase("square root of 1e-2").is_some());
    }

    #[test]
    fn treats_bracketed_lists_as_one_fragment_when_splitting_phrases() {
        let rewrite = rewrite("sum of [1, 2] and 3");
        assert_eq!(rewrite.canonical_source, "([1, 2]) + (3)");

        // The `+` belongs to the list expression, not the surrounding
        // function phrase, so it must not be treated as a top-level
        // continuation.
        assert!(prepare_semantic_phrase("square root of [1 + 2]").is_some());
    }

    #[test]
    fn normalizes_function_and_percentage_phrases() {
        for (source, expected, kind, rule) in [
            (
                "square root of 81",
                "sqrt(81)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::SquareRoot,
            ),
            (
                "cube root of 27",
                "cbrt(27)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::CubeRoot,
            ),
            (
                "4th root of 81",
                "root(81, 4)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::OrdinalRoot,
            ),
            (
                "log base 2 of 8",
                "log(8, 2)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::LogBase,
            ),
            (
                "common log of 100",
                "log10(100)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::FunctionAlias,
            ),
            (
                "binary log of 8",
                "log2(8)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::FunctionAlias,
            ),
            (
                "square of 9",
                "pow(9, 2)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::FunctionAlias,
            ),
            (
                "round 1.235 to 2 decimal places",
                "round(1.235, 2)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::FunctionAlias,
            ),
            (
                "raise 2 to the power of 3",
                "pow(2, 3)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::RaiseToPower,
            ),
            (
                "minimum of 9, 4 and 7",
                "min(9, 4, 7)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::MinimumOf,
            ),
            (
                "power of 2 to 8",
                "pow(2, 8)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::PowerOf,
            ),
            (
                "base 2 exponential of 3",
                "exp2(3)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::ExponentialBase2,
            ),
            (
                "sine of 90 deg",
                "sin(90 deg)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::FunctionAlias,
            ),
            (
                "arctangent of 1",
                "atan(1)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::FunctionAlias,
            ),
            (
                "amplitude ratio of 1 Np",
                "amplitude_ratio(1 Np)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::LogarithmicRatioFunction,
            ),
            (
                "increase 100 by 5%",
                "(5%) on (100)",
                SemanticPhraseKind::Percentage,
                SemanticPhraseRule::PercentIncreaseBy,
            ),
            (
                "reduce 100 by 5%",
                "(5%) off (100)",
                SemanticPhraseKind::Percentage,
                SemanticPhraseRule::PercentReduceBy,
            ),
            (
                "percent increase from 20 to 30",
                "(30) as a % on (20)",
                SemanticPhraseKind::Percentage,
                SemanticPhraseRule::PercentIncreaseFrom,
            ),
            (
                "percentage decrease from 30 to 20",
                "(20) as a % off (30)",
                SemanticPhraseKind::Percentage,
                SemanticPhraseRule::PercentDecreaseFrom,
            ),
            (
                "20 is what percent of 50",
                "(20) as a % of (50)",
                SemanticPhraseKind::Percentage,
                SemanticPhraseRule::PercentWhatOf,
            ),
            (
                "what percentage is 30 off 50",
                "(30) as a % off (50)",
                SemanticPhraseKind::Percentage,
                SemanticPhraseRule::PercentWhatOff,
            ),
        ] {
            let rewrite = rewrite(source);
            assert_eq!(rewrite.kind, kind, "{source}");
            assert_eq!(rewrite.canonical_source, expected, "{source}");
            assert_eq!(rewrite.rules[0], rule, "{source}");
        }
    }

    #[test]
    fn normalizes_programmer_and_display_phrases() {
        for (source, expected, kind, rule) in [
            (
                "left shift 3 by 4",
                "(3) << (4)",
                SemanticPhraseKind::Programmer,
                SemanticPhraseRule::LeftShift,
            ),
            (
                "bitwise xor of 6 and 3",
                "(6) xor (3)",
                SemanticPhraseKind::Programmer,
                SemanticPhraseRule::BitwiseXorOf,
            ),
            (
                "format 255 as binary",
                "(255) in bin",
                SemanticPhraseKind::Display,
                SemanticPhraseRule::FormatBinary,
            ),
            (
                "255 as hexadecimal",
                "(255) in hex",
                SemanticPhraseKind::Display,
                SemanticPhraseRule::FormatHexadecimal,
            ),
            (
                "scientific notation of 5300",
                "(5300) in sci",
                SemanticPhraseKind::Display,
                SemanticPhraseRule::FormatScientific,
            ),
        ] {
            let rewrite = rewrite(source);
            assert_eq!(rewrite.kind, kind, "{source}");
            assert_eq!(rewrite.canonical_source, expected, "{source}");
            assert_eq!(rewrite.rules[0], rule, "{source}");
        }
    }

    #[test]
    fn nests_only_complete_semantic_fragments_and_keeps_other_text_strict() {
        let rewrite = rewrite("sum of square root of 9 and cube root of 8");
        assert_eq!(rewrite.canonical_source, "(sqrt(9)) + (cbrt(8))");
        assert_eq!(
            rewrite.rules,
            vec![
                SemanticPhraseRule::SumOf,
                SemanticPhraseRule::SquareRoot,
                SemanticPhraseRule::CubeRoot,
            ]
        );

        for source in [
            "x + sum of 1 and 2",
            "one plus two",
            "subtract 5 from 20; 2 + 2",
            "sum of 1\nand 2",
            "difference of 1 and 2 and 3",
        ] {
            assert!(prepare_semantic_phrase(source).is_none(), "{source}");
        }
    }

    #[test]
    fn fuzzily_recovers_only_documented_semantic_heads() {
        for (source, expected, kind, rule) in [
            (
                "sume of 12 and 30",
                "(12) + (30)",
                SemanticPhraseKind::Arithmetic,
                SemanticPhraseRule::SumOf,
            ),
            (
                "subtrct 5 from 20",
                "(20) - (5)",
                SemanticPhraseKind::Arithmetic,
                SemanticPhraseRule::SubtractFrom,
            ),
            (
                "squre root of 81",
                "sqrt(81)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::SquareRoot,
            ),
            (
                "natual log of 10",
                "ln(10)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::NaturalLog,
            ),
            (
                "increse 20 by 5%",
                "(5%) on (20)",
                SemanticPhraseKind::Percentage,
                SemanticPhraseRule::PercentIncreaseBy,
            ),
            (
                "shfit left 4 by 1",
                "(4) << (1)",
                SemanticPhraseKind::Programmer,
                SemanticPhraseRule::LeftShift,
            ),
            (
                "squre rooot of 81",
                "sqrt(81)",
                SemanticPhraseKind::Function,
                SemanticPhraseRule::SquareRoot,
            ),
        ] {
            assert!(prepare_semantic_phrase(source).is_none(), "{source}");
            let rewrite = fuzzy_rewrite(source);
            assert_eq!(rewrite.canonical_source, expected, "{source}");
            assert_eq!(rewrite.kind, kind, "{source}");
            assert_eq!(rewrite.rules[0], rule, "{source}");
        }
    }

    #[test]
    fn fuzzy_semantic_recovery_never_edits_operands_or_short_connectors() {
        let operand_is_preserved = fuzzy_rewrite("sume of 12 and foour");
        assert_eq!(operand_is_preserved.canonical_source, "(12) + (foour)");

        for source in [
            "sum of 12 and 30",
            "sm of 12 and 30",
            "sume off 12 and 30",
            "sume of 12 adn 30",
            "sume of 12 and 30; 1 + 1",
            "sume of 12\nand 30",
        ] {
            assert!(prepare_fuzzy_semantic_phrase(source).is_none(), "{source}");
        }
    }

    #[test]
    fn generated_source_evaluates_through_the_normal_engine_path() {
        let engine = Engine::new();
        for (source, display, template, normalized_source) in [
            (
                "sum of 1, 2 and 3",
                "6",
                NaturalLanguageTemplate::SemanticArithmetic,
                "(1) + (2) + (3)",
            ),
            (
                "subtract 5 from 20",
                "15",
                NaturalLanguageTemplate::SemanticArithmetic,
                "(20) - (5)",
            ),
            (
                "square root of 81",
                "9",
                NaturalLanguageTemplate::SemanticFunction,
                "sqrt(81)",
            ),
            (
                "log base 2 of 8",
                "3",
                NaturalLanguageTemplate::SemanticFunction,
                "log(8, 2)",
            ),
            (
                "common log of 100",
                "2",
                NaturalLanguageTemplate::SemanticFunction,
                "log10(100)",
            ),
            (
                "round 1.235 to 2 decimal places",
                "1.24",
                NaturalLanguageTemplate::SemanticFunction,
                "round(1.235, 2)",
            ),
            (
                "increase 100 by 5%",
                "105",
                NaturalLanguageTemplate::SemanticPercentage,
                "(5%) on (100)",
            ),
            (
                "percent decrease from 30 to 20",
                "33.33333333333333333333333333333333%",
                NaturalLanguageTemplate::SemanticPercentage,
                "(20) as a % off (30)",
            ),
            (
                "20 is what percent of 50",
                "40%",
                NaturalLanguageTemplate::SemanticPercentage,
                "(20) as a % of (50)",
            ),
            (
                "left shift 3 by 4",
                "48",
                NaturalLanguageTemplate::SemanticProgrammer,
                "(3) << (4)",
            ),
            (
                "format 255 as hexadecimal",
                "0xff",
                NaturalLanguageTemplate::SemanticDisplay,
                "(255) in hex",
            ),
        ] {
            let result = engine.evaluate(source, &EvaluationContext::default());
            assert!(result.is_ok(), "{source}: {:?}", result.diagnostics);
            assert_eq!(
                result.value.as_ref().unwrap().as_display(),
                display,
                "{source}"
            );
            let interpretation = result.input_interpretation.unwrap();
            assert_eq!(interpretation.template, template, "{source}");
            assert_eq!(
                interpretation.normalized_source, normalized_source,
                "{source}"
            );
        }
    }
}
