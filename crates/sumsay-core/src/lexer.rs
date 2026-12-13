use serde::{Deserialize, Serialize};

use crate::{Diagnostic, DiagnosticCode, Span};

/// Maximum byte length of an original SumSay source request.
pub(crate) const MAX_SOURCE_BYTES: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Operator {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Mod,
    ShiftLeft,
    ShiftRight,
    BitAnd,
    BitXor,
    BitOr,
}

/// A documented English operator spelling recognized in an infix or postfix
/// calculator position.
///
/// The lexer records these separately from the canonical operator tokens so
/// callers can transparently report which natural-language vocabulary was
/// used, while the parser and evaluator only need to handle the stable
/// [`Operator`], [`TokenKind::Percent`], and [`TokenKind::PostfixPower`]
/// forms.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperatorVocabularyRule {
    Plus,
    With,
    And,
    Minus,
    Subtract,
    Without,
    Times,
    Mul,
    Multiply,
    MultiplyBy,
    MultipliedBy,
    Divide,
    DivideBy,
    DividedBy,
    Over,
    Per,
    Mod,
    Modulo,
    RaisedTo,
    ToThePowerOf,
    Xor,
    BitwiseAnd,
    BitwiseOr,
    BitwiseXor,
    ShiftLeftBy,
    ShiftRightBy,
    PercentWord,
    PercentageWord,
    Squared,
    Cubed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum TokenKind {
    Number(String),
    /// A decoded, strict JSON-style double-quoted string literal. Strings
    /// remain a deliberately narrow language feature: the parser currently
    /// uses them only as arguments to explicit temporal functions.
    String(String),
    Identifier(String),
    /// A sequence of Unicode superscript digits (and an optional leading
    /// superscript sign). The parser only accepts this token as a unit
    /// exponent, which keeps regular expressions such as `2²` invalid.
    Superscript(String),
    Operator(Operator),
    LeftParen,
    RightParen,
    /// A bracketed collection literal. Brackets are distinct from
    /// parentheses so the parser can keep function arguments and collection
    /// elements on their respective grammar paths.
    LeftBracket,
    RightBracket,
    Comma,
    Colon,
    Equals,
    Semicolon,
    /// A source line boundary at top level. Newlines inside parentheses are
    /// ordinary whitespace, so expressions can still be formatted there.
    Newline,
    Percent,
    /// A contextual calculator postfix such as `squared` or `cubed`.
    ///
    /// This stays distinct from ordinary `^` syntax so the parser can give
    /// it the intended tight postfix precedence. In particular,
    /// `-2 squared` is parsed as `-(2 ^ 2)`, while `-2 ^ 2` retains its
    /// existing strict syntax behavior.
    PostfixPower(i32),
    End,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Token {
    pub(crate) kind: TokenKind,
    pub(crate) span: Span,
}

/// A lexed calculator source together with the natural operator vocabulary
/// that was recognized contextually.
///
/// This is deliberately crate-private for now: public callers receive its
/// stable metadata through [`crate::InputInterpretation`], while the engine
/// needs both the tokens and the recognized rules during one evaluation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LexedSource {
    pub(crate) tokens: Vec<Token>,
    pub(crate) rules: Vec<OperatorVocabularyRule>,
    /// Bounded spelling repairs made while recognizing a contextual English
    /// operator. The engine turns these into the public natural-language
    /// interpretation metadata after it has composed source mappings.
    pub(crate) corrections: Vec<OperatorVocabularyCorrection>,
}

/// One spelling repair made while lowering a contextual English operator.
///
/// This remains lexer-local so the public natural-language layer can decide
/// how to expose confidence and original-source spans after all rewrites have
/// been composed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct OperatorVocabularyCorrection {
    pub(crate) original: String,
    pub(crate) replacement: String,
    pub(crate) span: Span,
    pub(crate) edits: usize,
}

pub(crate) fn lex(source: &str) -> Result<Vec<Token>, Diagnostic> {
    lex_with_metadata(source).map(|lexed| lexed.tokens)
}

/// Lex strict SumSay tokens and contextual English operator vocabulary.
///
/// Bare words always begin as identifiers. They become operators only when a
/// complete documented phrase sits between something that can end an operand
/// and something that can start one. This preserves standalone bindings such
/// as `per`, `over`, and `and` without a hidden consumed-token sentinel.
pub(crate) fn lex_with_metadata(source: &str) -> Result<LexedSource, Diagnostic> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(Diagnostic::new(
            DiagnosticCode::SourceTooLong,
            "expressions are limited to 16 KiB",
            Span::new(0, source.len()),
        ));
    }

    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut cursor = 0;
    // Line breaks delimit source statements only outside a grouped
    // expression. Lists may be formatted over multiple lines just like
    // function calls, so brackets participate in the same nesting counter.
    let mut grouping_depth = 0_usize;
    while cursor < bytes.len() {
        let character = source[cursor..]
            .chars()
            .next()
            .expect("cursor always points inside the UTF-8 source");

        if matches!(character, '\r' | '\n') {
            let start = cursor;
            if character == '\r' && bytes.get(cursor + 1) == Some(&b'\n') {
                cursor += 2;
            } else {
                cursor += character.len_utf8();
            }
            if grouping_depth == 0 {
                tokens.push(Token {
                    kind: TokenKind::Newline,
                    span: Span::new(start, cursor),
                });
            }
            continue;
        }
        if character.is_whitespace() {
            cursor += character.len_utf8();
            continue;
        }
        if character == '/' && bytes.get(cursor + 1) == Some(&b'/') {
            cursor += 2;
            while cursor < bytes.len() && !matches!(bytes[cursor], b'\r' | b'\n') {
                cursor += 1;
            }
            continue;
        }

        let start = cursor;
        let token = match character {
            '+' => {
                cursor += 1;
                TokenKind::Operator(Operator::Add)
            }
            '-' | '−' => {
                cursor += character.len_utf8();
                TokenKind::Operator(Operator::Sub)
            }
            '*' | '·' | '×' => {
                cursor += character.len_utf8();
                TokenKind::Operator(Operator::Mul)
            }
            '/' | '÷' => {
                cursor += character.len_utf8();
                TokenKind::Operator(Operator::Div)
            }
            '^' => {
                cursor += 1;
                TokenKind::Operator(Operator::Pow)
            }
            '<' if bytes.get(cursor + 1) == Some(&b'<') => {
                cursor += 2;
                TokenKind::Operator(Operator::ShiftLeft)
            }
            '>' if bytes.get(cursor + 1) == Some(&b'>') => {
                cursor += 2;
                TokenKind::Operator(Operator::ShiftRight)
            }
            '&' => {
                cursor += 1;
                TokenKind::Operator(Operator::BitAnd)
            }
            '|' => {
                cursor += 1;
                TokenKind::Operator(Operator::BitOr)
            }
            '%' => {
                cursor += 1;
                TokenKind::Percent
            }
            '(' => {
                cursor += 1;
                grouping_depth += 1;
                TokenKind::LeftParen
            }
            ')' => {
                cursor += 1;
                grouping_depth = grouping_depth.saturating_sub(1);
                TokenKind::RightParen
            }
            '[' => {
                cursor += 1;
                grouping_depth += 1;
                TokenKind::LeftBracket
            }
            ']' => {
                cursor += 1;
                grouping_depth = grouping_depth.saturating_sub(1);
                TokenKind::RightBracket
            }
            ',' => {
                cursor += 1;
                TokenKind::Comma
            }
            ':' => {
                cursor += 1;
                TokenKind::Colon
            }
            '=' => {
                cursor += 1;
                TokenKind::Equals
            }
            ';' => {
                cursor += 1;
                TokenKind::Semicolon
            }
            '"' => TokenKind::String(scan_string(source, &mut cursor, start)?),
            '0'..='9' => TokenKind::Number(scan_number(source, &mut cursor)),
            '.' if bytes
                .get(cursor + 1)
                .is_some_and(|next| next.is_ascii_digit()) =>
            {
                TokenKind::Number(scan_number(source, &mut cursor))
            }
            character if is_superscript_character(character) => {
                cursor += character.len_utf8();
                while cursor < bytes.len() {
                    let next = source[cursor..]
                        .chars()
                        .next()
                        .expect("cursor always points inside the UTF-8 source");
                    if !is_superscript_character(next) {
                        break;
                    }
                    cursor += next.len_utf8();
                }
                TokenKind::Superscript(source[start..cursor].to_owned())
            }
            character if is_identifier_start(character) => {
                cursor += character.len_utf8();
                while cursor < bytes.len() {
                    let next = source[cursor..]
                        .chars()
                        .next()
                        .expect("cursor always points inside the UTF-8 source");
                    if !is_identifier_continue(next) {
                        break;
                    }
                    cursor += next.len_utf8();
                }
                TokenKind::Identifier(source[start..cursor].to_owned())
            }
            _ => {
                return Err(Diagnostic::new(
                    DiagnosticCode::UnexpectedCharacter,
                    "unsupported character in expression",
                    Span::new(start, start + character.len_utf8()),
                ));
            }
        };
        tokens.push(Token {
            kind: token,
            span: Span::new(start, cursor),
        });
    }

    tokens.push(Token {
        kind: TokenKind::End,
        span: Span::new(source.len(), source.len()),
    });
    let (tokens, rules, corrections) = normalize_contextual_operators(tokens);
    Ok(LexedSource {
        tokens,
        rules,
        corrections,
    })
}

/// Scan a strict JSON-style double-quoted string without relying on a JSON
/// parser for source-span handling. The lexer deliberately rejects unescaped
/// control characters, unknown escapes, lone UTF-16 surrogates, and an
/// unterminated quote so a date/time-zone argument can never silently change
/// meaning during transport.
fn scan_string(source: &str, cursor: &mut usize, start: usize) -> Result<String, Diagnostic> {
    debug_assert_eq!(source.as_bytes().get(*cursor), Some(&b'"'));
    *cursor += 1;
    let mut value = String::new();

    while *cursor < source.len() {
        let character = source[*cursor..]
            .chars()
            .next()
            .expect("cursor always points inside the UTF-8 source");
        match character {
            '"' => {
                *cursor += 1;
                return Ok(value);
            }
            '\\' => {
                let escape_start = *cursor;
                *cursor += 1;
                let Some(escape) = source[*cursor..].chars().next() else {
                    return Err(invalid_string(
                        "unterminated escape sequence in string literal",
                        Span::new(escape_start, source.len()),
                    ));
                };
                match escape {
                    '"' => {
                        value.push('"');
                        *cursor += 1;
                    }
                    '\\' => {
                        value.push('\\');
                        *cursor += 1;
                    }
                    '/' => {
                        value.push('/');
                        *cursor += 1;
                    }
                    'b' => {
                        value.push('\u{0008}');
                        *cursor += 1;
                    }
                    'f' => {
                        value.push('\u{000C}');
                        *cursor += 1;
                    }
                    'n' => {
                        value.push('\n');
                        *cursor += 1;
                    }
                    'r' => {
                        value.push('\r');
                        *cursor += 1;
                    }
                    't' => {
                        value.push('\t');
                        *cursor += 1;
                    }
                    'u' => value.push(scan_unicode_escape(source, cursor, escape_start)?),
                    _ => {
                        let end = *cursor + escape.len_utf8();
                        return Err(invalid_string(
                            "invalid escape sequence in string literal",
                            Span::new(escape_start, end),
                        ));
                    }
                }
            }
            character if character <= '\u{001F}' => {
                return Err(invalid_string(
                    "unescaped control character in string literal",
                    Span::new(*cursor, *cursor + character.len_utf8()),
                ));
            }
            _ => {
                value.push(character);
                *cursor += character.len_utf8();
            }
        }
    }

    Err(invalid_string(
        "unterminated string literal",
        Span::new(start, source.len()),
    ))
}

/// Decode one JSON `\\uXXXX` sequence. `cursor` points at its `u` byte on
/// entry and immediately after the four hex digits on success. JSON permits
/// non-BMP characters as a UTF-16 surrogate pair, but never a lone surrogate.
fn scan_unicode_escape(
    source: &str,
    cursor: &mut usize,
    escape_start: usize,
) -> Result<char, Diagnostic> {
    let first = scan_unicode_escape_code_unit(source, cursor, escape_start)?;
    if (0xD800..=0xDBFF).contains(&first) {
        let second_escape_start = *cursor;
        if !source[*cursor..].starts_with("\\u") {
            return Err(invalid_string(
                "high surrogate must be followed by a low surrogate escape",
                Span::new(escape_start, *cursor),
            ));
        }
        *cursor += 1;
        let second = scan_unicode_escape_code_unit(source, cursor, second_escape_start)?;
        if !(0xDC00..=0xDFFF).contains(&second) {
            return Err(invalid_string(
                "high surrogate must be followed by a low surrogate escape",
                Span::new(second_escape_start, *cursor),
            ));
        }
        let code_point = 0x1_0000 + (((first - 0xD800) as u32) << 10) + (second - 0xDC00) as u32;
        return char::from_u32(code_point).ok_or_else(|| {
            invalid_string(
                "invalid Unicode escape in string literal",
                Span::new(escape_start, *cursor),
            )
        });
    }
    if (0xDC00..=0xDFFF).contains(&first) {
        return Err(invalid_string(
            "lone low surrogate in string literal",
            Span::new(escape_start, *cursor),
        ));
    }
    char::from_u32(first as u32).ok_or_else(|| {
        invalid_string(
            "invalid Unicode escape in string literal",
            Span::new(escape_start, *cursor),
        )
    })
}

fn scan_unicode_escape_code_unit(
    source: &str,
    cursor: &mut usize,
    escape_start: usize,
) -> Result<u16, Diagnostic> {
    debug_assert_eq!(source.as_bytes().get(*cursor), Some(&b'u'));
    let digits_start = *cursor + 1;
    let digits_end = digits_start + 4;
    if digits_end > source.len()
        || !source.as_bytes()[digits_start..digits_end]
            .iter()
            .all(u8::is_ascii_hexdigit)
    {
        let end = source.len().min(digits_end);
        return Err(invalid_string(
            "Unicode escapes require exactly four hexadecimal digits",
            Span::new(escape_start, end),
        ));
    }
    let digits = &source[digits_start..digits_end];
    *cursor = digits_end;
    u16::from_str_radix(digits, 16).map_err(|_| {
        invalid_string(
            "invalid Unicode escape in string literal",
            Span::new(escape_start, digits_end),
        )
    })
}

fn invalid_string(message: impl Into<String>, span: Span) -> Diagnostic {
    Diagnostic::new(DiagnosticCode::InvalidString, message, span)
}

fn scan_number(source: &str, cursor: &mut usize) -> String {
    let bytes = source.as_bytes();
    let start = *cursor;
    if bytes.get(*cursor) == Some(&b'0')
        && matches!(
            bytes.get(*cursor + 1),
            Some(b'b' | b'B' | b'o' | b'O' | b'x' | b'X')
        )
    {
        *cursor += 2;
        while *cursor < bytes.len()
            && (bytes[*cursor].is_ascii_alphanumeric() || bytes[*cursor] == b'_')
        {
            *cursor += 1;
        }
        return source[start..*cursor].to_owned();
    }

    // Thousands groups are a display convenience, not a second decimal
    // notation.  Consume them only from an unbroken integer prefix and only
    // when each comma has exactly three following digits.  That makes
    // `max(1,000, 200)` a two-argument call while `max(1,000,200)` follows
    // the documented grouping-wins rule and is a one-argument call.
    //
    // Do not mix the existing underscore literal syntax with comma grouping:
    // joining `10_0,000` after removing the comma would otherwise change its
    // numeric meaning.  Such source remains on the existing parser error
    // path instead of being silently reinterpreted.
    let mut grouped_thousands = false;
    if bytes.get(*cursor).is_some_and(u8::is_ascii_digit) {
        let integer_start = *cursor;
        let mut integer_digits = 0_usize;
        let mut saw_underscore = false;
        while *cursor < bytes.len() && matches!(bytes[*cursor], b'0'..=b'9' | b'_') {
            if bytes[*cursor].is_ascii_digit() {
                integer_digits += 1;
            } else {
                saw_underscore = true;
            }
            *cursor += 1;
        }

        if !saw_underscore && (1..=3).contains(&integer_digits) {
            while has_thousands_group_at(bytes, *cursor) {
                *cursor += 4;
                grouped_thousands = true;
            }
        }

        // The ordinary decimal scanner below owns the rest of the literal.
        // Rewind to let it consume the initial group as well, then skip each
        // validated comma inline so the returned token contains canonical
        // decimal spelling without losing its original source span.
        *cursor = integer_start;
    }

    let mut has_decimal = false;
    while *cursor < bytes.len() {
        match bytes[*cursor] {
            b'0'..=b'9' | b'_' => *cursor += 1,
            b',' if !has_decimal && grouped_thousands && has_thousands_group_at(bytes, *cursor) => {
                *cursor += 4;
            }
            b'.' if !has_decimal => {
                has_decimal = true;
                *cursor += 1;
            }
            b'e' | b'E' => {
                *cursor += 1;
                if matches!(bytes.get(*cursor), Some(b'+' | b'-')) {
                    *cursor += 1;
                }
                while *cursor < bytes.len()
                    && (bytes[*cursor].is_ascii_digit() || bytes[*cursor] == b'_')
                {
                    *cursor += 1;
                }
                break;
            }
            _ => break,
        }
    }
    source[start..*cursor].replace(',', "")
}

/// Whether `cursor` points at a complete, unspaced three-digit thousands
/// group.  The character after the group must not be another digit or an
/// underscore, otherwise the comma would split a longer malformed group.
fn has_thousands_group_at(bytes: &[u8], cursor: usize) -> bool {
    if bytes.get(cursor) != Some(&b',') {
        return false;
    }
    let digits_start = cursor + 1;
    let digits_end = digits_start + 3;
    bytes
        .get(digits_start..digits_end)
        .is_some_and(|digits| digits.iter().all(u8::is_ascii_digit))
        && !matches!(bytes.get(digits_end), Some(b'0'..=b'9' | b'_'))
}

/// Contextually lower documented English operator phrases into canonical
/// tokens. This walks from left to right and writes a fresh token stream, so
/// multiword phrases are represented by one token with their full source
/// span—there is no internal consumed-token marker to leak into parsing.
fn normalize_contextual_operators(
    tokens: Vec<Token>,
) -> (
    Vec<Token>,
    Vec<OperatorVocabularyRule>,
    Vec<OperatorVocabularyCorrection>,
) {
    let mut output: Vec<Token> = Vec::with_capacity(tokens.len());
    let mut rules = Vec::new();
    let mut corrections = Vec::new();
    let mut cursor = 0;

    while cursor < tokens.len() {
        let can_be_infix = output
            .last()
            .is_some_and(|previous| can_end_operand(&previous.kind));
        if can_be_infix
            && let Some(phrase) = operator_phrase_at(&tokens, cursor)
                .map(OperatorPhraseMatch::exact)
                .or_else(|| fuzzy_operator_phrase_at(&tokens, cursor))
            && tokens
                .get(cursor + phrase.word_count)
                .is_some_and(|next| can_start_operand(&next.kind))
        {
            let span = tokens[cursor]
                .span
                .join(tokens[cursor + phrase.word_count - 1].span);
            output.push(Token {
                kind: phrase.kind,
                span,
            });
            rules.push(phrase.rule);
            corrections.extend(phrase.corrections);
            cursor += phrase.word_count;
            continue;
        }

        // A word sign is valid where an operand begins, including immediately
        // after another resolved infix operator. This gives calculator prose
        // the same meaning as strict `+ -9.6` / `* -2` without broadly
        // treating arbitrary adjacent operator words as valid.
        if !can_be_infix
            && let Some(phrase) = unary_sign_phrase_at(&tokens, cursor)
            && tokens
                .get(cursor + phrase.word_count)
                .is_some_and(|next| can_start_operand(&next.kind))
        {
            let span = tokens[cursor]
                .span
                .join(tokens[cursor + phrase.word_count - 1].span);
            output.push(Token {
                kind: phrase.kind,
                span,
            });
            rules.push(phrase.rule);
            corrections.extend(phrase.corrections);
            cursor += phrase.word_count;
            continue;
        }

        if can_be_infix
            && let Some((kind, rule)) = contextual_postfix_at(tokens.get(cursor))
            && can_follow_postfix(&tokens, cursor + 1)
        {
            output.push(Token {
                kind,
                span: tokens[cursor].span,
            });
            rules.push(rule);
            cursor += 1;
            continue;
        }

        output.push(tokens[cursor].clone());
        cursor += 1;
    }

    (output, rules, corrections)
}

#[derive(Clone, Debug)]
struct OperatorPhraseMatch {
    word_count: usize,
    kind: TokenKind,
    rule: OperatorVocabularyRule,
    corrections: Vec<OperatorVocabularyCorrection>,
}

impl OperatorPhraseMatch {
    fn exact((word_count, kind, rule): (usize, TokenKind, OperatorVocabularyRule)) -> Self {
        Self {
            word_count,
            kind,
            rule,
            corrections: Vec::new(),
        }
    }
}

#[derive(Clone, Copy)]
struct MultiwordOperatorPhrase {
    words: &'static [&'static str],
    operator: Operator,
    rule: OperatorVocabularyRule,
}

#[derive(Clone, Copy)]
struct SingleWordOperatorPhrase {
    word: &'static str,
    operator: Operator,
    rule: OperatorVocabularyRule,
}

/// Longer phrases are listed before their shorter semantic variants so an
/// exact `divide by` cannot be split as `divide` plus a variable named `by`.
const MULTIWORD_OPERATOR_PHRASES: &[MultiwordOperatorPhrase] = &[
    MultiwordOperatorPhrase {
        words: &["to", "the", "power", "of"],
        operator: Operator::Pow,
        rule: OperatorVocabularyRule::ToThePowerOf,
    },
    MultiwordOperatorPhrase {
        words: &["shift", "left", "by"],
        operator: Operator::ShiftLeft,
        rule: OperatorVocabularyRule::ShiftLeftBy,
    },
    MultiwordOperatorPhrase {
        words: &["shift", "right", "by"],
        operator: Operator::ShiftRight,
        rule: OperatorVocabularyRule::ShiftRightBy,
    },
    MultiwordOperatorPhrase {
        words: &["multiply", "by"],
        operator: Operator::Mul,
        rule: OperatorVocabularyRule::MultiplyBy,
    },
    MultiwordOperatorPhrase {
        words: &["multiplied", "by"],
        operator: Operator::Mul,
        rule: OperatorVocabularyRule::MultipliedBy,
    },
    MultiwordOperatorPhrase {
        words: &["divided", "by"],
        operator: Operator::Div,
        rule: OperatorVocabularyRule::DividedBy,
    },
    MultiwordOperatorPhrase {
        words: &["divide", "by"],
        operator: Operator::Div,
        rule: OperatorVocabularyRule::DivideBy,
    },
    MultiwordOperatorPhrase {
        words: &["raised", "to"],
        operator: Operator::Pow,
        rule: OperatorVocabularyRule::RaisedTo,
    },
    MultiwordOperatorPhrase {
        words: &["bitwise", "and"],
        operator: Operator::BitAnd,
        rule: OperatorVocabularyRule::BitwiseAnd,
    },
    MultiwordOperatorPhrase {
        words: &["bitwise", "or"],
        operator: Operator::BitOr,
        rule: OperatorVocabularyRule::BitwiseOr,
    },
    MultiwordOperatorPhrase {
        words: &["bitwise", "xor"],
        operator: Operator::BitXor,
        rule: OperatorVocabularyRule::BitwiseXor,
    },
];

const SINGLE_WORD_OPERATOR_PHRASES: &[SingleWordOperatorPhrase] = &[
    SingleWordOperatorPhrase {
        word: "plus",
        operator: Operator::Add,
        rule: OperatorVocabularyRule::Plus,
    },
    SingleWordOperatorPhrase {
        word: "with",
        operator: Operator::Add,
        rule: OperatorVocabularyRule::With,
    },
    SingleWordOperatorPhrase {
        word: "and",
        operator: Operator::Add,
        rule: OperatorVocabularyRule::And,
    },
    SingleWordOperatorPhrase {
        word: "minus",
        operator: Operator::Sub,
        rule: OperatorVocabularyRule::Minus,
    },
    SingleWordOperatorPhrase {
        word: "subtract",
        operator: Operator::Sub,
        rule: OperatorVocabularyRule::Subtract,
    },
    SingleWordOperatorPhrase {
        word: "without",
        operator: Operator::Sub,
        rule: OperatorVocabularyRule::Without,
    },
    SingleWordOperatorPhrase {
        word: "times",
        operator: Operator::Mul,
        rule: OperatorVocabularyRule::Times,
    },
    SingleWordOperatorPhrase {
        word: "mul",
        operator: Operator::Mul,
        rule: OperatorVocabularyRule::Mul,
    },
    SingleWordOperatorPhrase {
        word: "multiply",
        operator: Operator::Mul,
        rule: OperatorVocabularyRule::Multiply,
    },
    SingleWordOperatorPhrase {
        word: "divide",
        operator: Operator::Div,
        rule: OperatorVocabularyRule::Divide,
    },
    SingleWordOperatorPhrase {
        word: "over",
        operator: Operator::Div,
        rule: OperatorVocabularyRule::Over,
    },
    SingleWordOperatorPhrase {
        word: "per",
        operator: Operator::Div,
        rule: OperatorVocabularyRule::Per,
    },
    SingleWordOperatorPhrase {
        word: "mod",
        operator: Operator::Mod,
        rule: OperatorVocabularyRule::Mod,
    },
    SingleWordOperatorPhrase {
        word: "modulo",
        operator: Operator::Mod,
        rule: OperatorVocabularyRule::Modulo,
    },
    SingleWordOperatorPhrase {
        word: "xor",
        operator: Operator::BitXor,
        rule: OperatorVocabularyRule::Xor,
    },
];

/// Return a complete English infix phrase at `cursor`, preferring the
/// longest spelling so `divide by` and `to the power of` cannot be split into
/// smaller, differently-meaningful words.
fn operator_phrase_at(
    tokens: &[Token],
    cursor: usize,
) -> Option<(usize, TokenKind, OperatorVocabularyRule)> {
    for phrase in MULTIWORD_OPERATOR_PHRASES {
        if identifiers_match(tokens, cursor, phrase.words) {
            return Some((
                phrase.words.len(),
                TokenKind::Operator(phrase.operator),
                phrase.rule,
            ));
        }
    }

    let identifier = identifier_at(tokens, cursor)?;
    let phrase = SINGLE_WORD_OPERATOR_PHRASES
        .iter()
        .find(|phrase| identifier.eq_ignore_ascii_case(phrase.word))?;
    Some((1, TokenKind::Operator(phrase.operator), phrase.rule))
}

/// Recognize only the two English words that have an unambiguous unary form.
/// `and`, `with`, and `subtract` intentionally remain infix-only vocabulary:
/// accepting them as prefix operators would turn common variable names and
/// incomplete prose into silent arithmetic.
fn unary_sign_phrase_at(tokens: &[Token], cursor: usize) -> Option<OperatorPhraseMatch> {
    let phrase = operator_phrase_at(tokens, cursor)
        .map(OperatorPhraseMatch::exact)
        .or_else(|| fuzzy_operator_phrase_at(tokens, cursor))?;
    matches!(
        phrase.rule,
        OperatorVocabularyRule::Plus | OperatorVocabularyRule::Minus
    )
    .then_some(phrase)
}

/// Fuzzy matching is intentionally limited to documented English operators
/// which are already in a valid infix slot. It never touches values, units,
/// variable bindings, punctuation operators, or arbitrary identifiers.
const MAX_FUZZY_OPERATOR_EDITS_PER_WORD: usize = 1;
const MAX_FUZZY_OPERATOR_EDITS_PER_PHRASE: usize = 2;
const MIN_FUZZY_OPERATOR_WORD_BYTES: usize = 4;

/// Attempt a bounded correction only after exact contextual matching failed.
/// A candidate must have a unique closest *operator meaning*. Equivalent
/// spellings such as `divide by` and `divided by` are allowed to share the
/// deterministic table ordering because both lower to the same token.
fn fuzzy_operator_phrase_at(tokens: &[Token], cursor: usize) -> Option<OperatorPhraseMatch> {
    let mut matches = Vec::new();

    for phrase in MULTIWORD_OPERATOR_PHRASES {
        let Some(corrections) = fuzzy_operator_corrections(tokens, cursor, phrase.words) else {
            continue;
        };
        matches.push(OperatorPhraseMatch {
            word_count: phrase.words.len(),
            kind: TokenKind::Operator(phrase.operator),
            rule: phrase.rule,
            corrections,
        });
    }

    for phrase in SINGLE_WORD_OPERATOR_PHRASES {
        let Some(corrections) = fuzzy_operator_corrections(tokens, cursor, &[phrase.word]) else {
            continue;
        };
        matches.push(OperatorPhraseMatch {
            word_count: 1,
            kind: TokenKind::Operator(phrase.operator),
            rule: phrase.rule,
            corrections,
        });
    }

    let fewest_edits = matches.iter().map(fuzzy_operator_edit_count).min()?;
    let mut closest = matches
        .into_iter()
        .filter(|candidate| fuzzy_operator_edit_count(candidate) == fewest_edits);
    let first = closest.next()?;

    // A typo may be equally close to multiple spelling variants of the same
    // operator (for example `divied by`). It is safe to select the first
    // documented spelling in that case because the emitted token is
    // identical. Competing operator meanings stay unresolved.
    if closest.any(|candidate| candidate.kind != first.kind) {
        return None;
    }
    Some(first)
}

fn fuzzy_operator_edit_count(candidate: &OperatorPhraseMatch) -> usize {
    candidate
        .corrections
        .iter()
        .map(|correction| correction.edits)
        .sum()
}

fn fuzzy_operator_corrections(
    tokens: &[Token],
    cursor: usize,
    expected_words: &[&str],
) -> Option<Vec<OperatorVocabularyCorrection>> {
    let mut corrections = Vec::new();
    let mut total_edits = 0_usize;

    for (offset, expected) in expected_words.iter().enumerate() {
        let token = tokens.get(cursor + offset)?;
        let actual = identifier_at(tokens, cursor + offset)?;
        if actual.eq_ignore_ascii_case(expected) {
            continue;
        }
        if !is_fuzzy_operator_word(actual, expected) {
            return None;
        }
        let actual_lower = actual.to_ascii_lowercase();
        let edits =
            bounded_damerau_distance(&actual_lower, expected, MAX_FUZZY_OPERATOR_EDITS_PER_WORD)?;
        total_edits = total_edits.saturating_add(edits);
        if total_edits > MAX_FUZZY_OPERATOR_EDITS_PER_PHRASE {
            return None;
        }
        corrections.push(OperatorVocabularyCorrection {
            original: actual.to_owned(),
            replacement: (*expected).to_owned(),
            span: token.span,
            edits,
        });
    }

    (!corrections.is_empty()).then_some(corrections)
}

/// Short English words are common variable names and unit fragments. They
/// remain exact-only, while longer documented words may be corrected by one
/// insertion, deletion, substitution, or adjacent transposition.
fn is_fuzzy_operator_word(actual: &str, expected: &str) -> bool {
    actual.len() >= MIN_FUZZY_OPERATOR_WORD_BYTES
        && expected.len() >= MIN_FUZZY_OPERATOR_WORD_BYTES
        && actual.bytes().all(|byte| byte.is_ascii_alphabetic())
}

/// A tiny bounded optimal-string-alignment Damerau-Levenshtein calculator.
/// The fuzzy operator vocabulary is ASCII-only and the one-edit limit keeps
/// this deterministic and cheap even for the maximum request size.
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

fn identifiers_match(tokens: &[Token], cursor: usize, words: &[&str]) -> bool {
    words.iter().enumerate().all(|(offset, expected)| {
        identifier_at(tokens, cursor + offset)
            .is_some_and(|actual| actual.eq_ignore_ascii_case(expected))
    })
}

/// Return a documented English postfix only when it follows an already
/// complete operand. The surrounding contextual check deliberately leaves
/// bindings such as `percentage = 5` and `squared = 2` untouched.
fn contextual_postfix_at(token: Option<&Token>) -> Option<(TokenKind, OperatorVocabularyRule)> {
    let TokenKind::Identifier(identifier) = &token?.kind else {
        return None;
    };
    match identifier.to_ascii_lowercase().as_str() {
        "percent" => Some((TokenKind::Percent, OperatorVocabularyRule::PercentWord)),
        "percentage" => Some((TokenKind::Percent, OperatorVocabularyRule::PercentageWord)),
        "squared" => Some((TokenKind::PostfixPower(2), OperatorVocabularyRule::Squared)),
        "cubed" => Some((TokenKind::PostfixPower(3), OperatorVocabularyRule::Cubed)),
        _ => None,
    }
}

fn identifier_at(tokens: &[Token], cursor: usize) -> Option<&str> {
    match &tokens.get(cursor)?.kind {
        TokenKind::Identifier(identifier) => Some(identifier),
        _ => None,
    }
}

fn can_end_operand(token: &TokenKind) -> bool {
    matches!(
        token,
        TokenKind::Number(_)
            | TokenKind::String(_)
            | TokenKind::Identifier(_)
            | TokenKind::Superscript(_)
            | TokenKind::RightParen
            | TokenKind::RightBracket
            | TokenKind::Percent
            | TokenKind::PostfixPower(_)
    )
}

fn can_start_operand(token: &TokenKind) -> bool {
    matches!(
        token,
        TokenKind::Number(_)
            | TokenKind::String(_)
            | TokenKind::Identifier(_)
            | TokenKind::LeftParen
            | TokenKind::LeftBracket
            | TokenKind::Operator(Operator::Add | Operator::Sub)
    )
}

fn can_follow_postfix(tokens: &[Token], cursor: usize) -> bool {
    match tokens.get(cursor).map(|token| &token.kind) {
        None
        | Some(
            TokenKind::End
            | TokenKind::RightParen
            | TokenKind::RightBracket
            | TokenKind::Comma
            | TokenKind::Newline
            | TokenKind::Semicolon
            | TokenKind::Operator(_)
            | TokenKind::Percent
            | TokenKind::PostfixPower(_),
        ) => true,
        Some(TokenKind::Identifier(identifier)) => {
            matches!(
                identifier.to_ascii_lowercase().as_str(),
                "of" | "on" | "off" | "in" | "into" | "to" | "as"
            ) || operator_phrase_at(tokens, cursor).is_some_and(|(word_count, _, _)| {
                tokens
                    .get(cursor + word_count)
                    .is_some_and(|next| can_start_operand(&next.kind))
            })
        }
        _ => false,
    }
}

const fn is_unit_punctuation(character: char) -> bool {
    matches!(character, '°' | '′' | '″')
}

fn is_identifier_start(character: char) -> bool {
    character.is_alphabetic()
        || matches!(character, '_' | 'µ' | 'Ω')
        || is_unit_punctuation(character)
}

fn is_identifier_continue(character: char) -> bool {
    !is_superscript_character(character)
        && (character.is_alphanumeric()
            || matches!(character, '_' | 'µ' | 'Ω')
            || is_unit_punctuation(character))
}

const fn is_superscript_character(character: char) -> bool {
    matches!(
        character,
        '⁰' | '¹' | '²' | '³' | '⁴' | '⁵' | '⁶' | '⁷' | '⁸' | '⁹' | '⁺' | '⁻'
    )
}

#[cfg(test)]
mod tests {
    use crate::DiagnosticCode;

    use super::{Operator, OperatorVocabularyRule, TokenKind, lex, lex_with_metadata};

    #[test]
    fn understands_word_aliases_and_comments() {
        let tokens = lex("2 multiplied by 3 // ignored").unwrap();
        assert!(matches!(tokens[1].kind, TokenKind::Operator(Operator::Mul)));
        assert!(matches!(tokens[3].kind, TokenKind::End));

        let tokens = lex("8 divide 2").unwrap();
        assert!(matches!(tokens[1].kind, TokenKind::Operator(Operator::Div)));
    }

    #[test]
    fn recognizes_complete_contextual_operator_phrases_without_sentinels() {
        let lexed = lex_with_metadata(
            "2 divided by 3 plus 4 multiplied by 5 modulo 3 raised to 2 \
             bitwise xor 1 shift left by 2",
        )
        .unwrap();
        let operators = lexed
            .tokens
            .iter()
            .filter_map(|token| match token.kind {
                TokenKind::Operator(operator) => Some(operator),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            operators,
            vec![
                Operator::Div,
                Operator::Add,
                Operator::Mul,
                Operator::Mod,
                Operator::Pow,
                Operator::BitXor,
                Operator::ShiftLeft,
            ]
        );
        assert_eq!(
            lexed.rules,
            vec![
                OperatorVocabularyRule::DividedBy,
                OperatorVocabularyRule::Plus,
                OperatorVocabularyRule::MultipliedBy,
                OperatorVocabularyRule::Modulo,
                OperatorVocabularyRule::RaisedTo,
                OperatorVocabularyRule::BitwiseXor,
                OperatorVocabularyRule::ShiftLeftBy,
            ]
        );
        assert!(lexed.corrections.is_empty());

        let divided = lex("2 divided by 3").unwrap();
        assert_eq!(
            &"2 divided by 3"[divided[1].span.start..divided[1].span.end],
            "divided by"
        );
    }

    #[test]
    fn recovers_bounded_typos_in_contextual_operator_phrases() {
        for (source, expected_operator, expected_rule, original, replacement) in [
            (
                "20 divied by 4",
                Operator::Div,
                OperatorVocabularyRule::DividedBy,
                "divied",
                "divided",
            ),
            (
                "20 devided by 4",
                Operator::Div,
                OperatorVocabularyRule::DividedBy,
                "devided",
                "divided",
            ),
            (
                "20 plsu 4",
                Operator::Add,
                OperatorVocabularyRule::Plus,
                "plsu",
                "plus",
            ),
            (
                "3 multiplid by 4",
                Operator::Mul,
                OperatorVocabularyRule::MultipliedBy,
                "multiplid",
                "multiplied",
            ),
            (
                "2 raisd to 8",
                Operator::Pow,
                OperatorVocabularyRule::RaisedTo,
                "raisd",
                "raised",
            ),
            (
                "1 shfit left by 3",
                Operator::ShiftLeft,
                OperatorVocabularyRule::ShiftLeftBy,
                "shfit",
                "shift",
            ),
            (
                "0b110 bitwies xor 0b101",
                Operator::BitXor,
                OperatorVocabularyRule::BitwiseXor,
                "bitwies",
                "bitwise",
            ),
        ] {
            let lexed = lex_with_metadata(source).unwrap();
            let operators = lexed
                .tokens
                .iter()
                .filter_map(|token| match token.kind {
                    TokenKind::Operator(operator) => Some(operator),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(operators, vec![expected_operator], "{source}");
            assert_eq!(lexed.rules, vec![expected_rule], "{source}");
            assert_eq!(lexed.corrections.len(), 1, "{source}");
            let correction = &lexed.corrections[0];
            assert_eq!(correction.original, original, "{source}");
            assert_eq!(correction.replacement, replacement, "{source}");
            assert_eq!(correction.edits, 1, "{source}");
            assert_eq!(
                &source[correction.span.start..correction.span.end],
                original,
                "{source}"
            );
        }

        let lexed = lex_with_metadata("1 shfit leff by 3").unwrap();
        assert_eq!(lexed.rules, vec![OperatorVocabularyRule::ShiftLeftBy]);
        assert_eq!(lexed.corrections.len(), 2);
        assert_eq!(
            lexed
                .corrections
                .iter()
                .map(|correction| correction.edits)
                .sum::<usize>(),
            2
        );
    }

    #[test]
    fn fuzzy_operator_recovery_keeps_short_aliases_and_data_unchanged() {
        let binding = lex_with_metadata("plsu = 1").unwrap();
        assert!(binding.rules.is_empty());
        assert!(binding.corrections.is_empty());
        assert!(matches!(&binding.tokens[0].kind, TokenKind::Identifier(name) if name == "plsu"));

        let exact_short = lex_with_metadata("1 per 2").unwrap();
        assert_eq!(exact_short.rules, vec![OperatorVocabularyRule::Per]);
        assert!(exact_short.corrections.is_empty());

        for source in ["20 pe 4", "20 pxxs 4", "1 km pr hr"] {
            let lexed = lex_with_metadata(source).unwrap();
            assert!(lexed.rules.is_empty(), "{source}");
            assert!(lexed.corrections.is_empty(), "{source}");
        }
    }

    #[test]
    fn preserves_bare_operator_words_as_identifiers() {
        for source in ["per", "over", "and", "per = 1", "over = 1", "and = 1"] {
            let tokens = lex(source).unwrap();
            assert!(
                matches!(&tokens[0].kind, TokenKind::Identifier(name) if name.eq_ignore_ascii_case(source.split_whitespace().next().unwrap())),
                "{source}"
            );
        }

        let infix = lex("1 per 2 and 3 over 4").unwrap();
        assert!(matches!(infix[1].kind, TokenKind::Operator(Operator::Div)));
        assert!(matches!(infix[3].kind, TokenKind::Operator(Operator::Add)));
        assert!(matches!(infix[5].kind, TokenKind::Operator(Operator::Div)));
    }

    #[test]
    fn recognizes_word_signs_after_resolved_infix_operators() {
        let source = "49 didvide by 7 times 21 subtract 8 and minus 9.6";
        let lexed = lex_with_metadata(source).unwrap();
        let operators = lexed
            .tokens
            .iter()
            .filter_map(|token| match token.kind {
                TokenKind::Operator(operator) => Some(operator),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            operators,
            vec![
                Operator::Div,
                Operator::Mul,
                Operator::Sub,
                Operator::Add,
                Operator::Sub,
            ]
        );
        assert_eq!(
            lexed.rules,
            vec![
                OperatorVocabularyRule::DivideBy,
                OperatorVocabularyRule::Times,
                OperatorVocabularyRule::Subtract,
                OperatorVocabularyRule::And,
                OperatorVocabularyRule::Minus,
            ]
        );
        assert_eq!(lexed.corrections.len(), 1);
        assert_eq!(lexed.corrections[0].original, "didvide");
        assert_eq!(lexed.corrections[0].replacement, "divide");

        let strict_equivalent = lex("1 * minus 2").unwrap();
        assert!(matches!(
            strict_equivalent[1].kind,
            TokenKind::Operator(Operator::Mul)
        ));
        assert!(matches!(
            strict_equivalent[2].kind,
            TokenKind::Operator(Operator::Sub)
        ));

        let binding = lex("minus = 2").unwrap();
        assert!(matches!(
            &binding[0].kind,
            TokenKind::Identifier(name) if name == "minus"
        ));
    }

    #[test]
    fn lexes_unicode_multiply_and_divide_symbols() {
        let source = "6 × 7 ÷ 3";
        let tokens = lex(source).unwrap();
        assert!(matches!(tokens[1].kind, TokenKind::Operator(Operator::Mul)));
        assert!(matches!(tokens[3].kind, TokenKind::Operator(Operator::Div)));
        assert_eq!(&source[tokens[1].span.start..tokens[1].span.end], "×");
        assert_eq!(&source[tokens[3].span.start..tokens[3].span.end], "÷");
    }

    #[test]
    fn lexes_unicode_minus_with_its_original_utf8_span() {
        let source = "−1 + 2";
        let tokens = lex(source).unwrap();

        assert!(matches!(tokens[0].kind, TokenKind::Operator(Operator::Sub)));
        assert_eq!(&source[tokens[0].span.start..tokens[0].span.end], "−");
        assert!(matches!(&tokens[1].kind, TokenKind::Number(value) if value == "1"));
    }

    #[test]
    fn normalizes_complete_thousands_groups_without_changing_source_spans() {
        for (source, expected) in [
            ("1,000", "1000"),
            ("100,000", "100000"),
            ("1,234.5", "1234.5"),
            ("1,000e2", "1000e2"),
        ] {
            let tokens = lex(source).unwrap();
            assert!(matches!(&tokens[0].kind, TokenKind::Number(value) if value == expected));
            assert_eq!(&source[tokens[0].span.start..tokens[0].span.end], source);
        }
    }

    #[test]
    fn lets_grouped_literals_win_over_unspaced_function_separators() {
        let spaced = lex("max(1,000, 200)").unwrap();
        assert!(matches!(&spaced[2].kind, TokenKind::Number(value) if value == "1000"));
        assert!(matches!(spaced[3].kind, TokenKind::Comma));
        assert!(matches!(&spaced[4].kind, TokenKind::Number(value) if value == "200"));

        let unspaced = lex("max(1,000,200)").unwrap();
        assert!(matches!(&unspaced[2].kind, TokenKind::Number(value) if value == "1000200"));
        assert!(matches!(unspaced[3].kind, TokenKind::RightParen));
    }

    #[test]
    fn grouped_literals_keep_original_utf8_spans_across_crlf() {
        let source = "\r\n1,000 − 2\r\n";
        let tokens = lex(source).unwrap();

        let grouped = tokens
            .iter()
            .find(|token| matches!(&token.kind, TokenKind::Number(value) if value == "1000"))
            .unwrap();
        assert_eq!(&source[grouped.span.start..grouped.span.end], "1,000");

        let minus = tokens
            .iter()
            .find(|token| matches!(token.kind, TokenKind::Operator(Operator::Sub)))
            .unwrap();
        assert_eq!(&source[minus.span.start..minus.span.end], "−");
    }

    #[test]
    fn does_not_treat_malformed_groups_or_decimal_commas_as_thousands() {
        for source in ["1,00", "1,0000", "1.2,300", "1_000,000"] {
            let tokens = lex(source).unwrap();
            assert!(matches!(tokens[1].kind, TokenKind::Comma), "{source}");
        }
    }

    #[test]
    fn recognizes_percent_and_percentage_only_as_postfix_words() {
        let lexed = lex_with_metadata("5 percent of 80").unwrap();
        assert!(matches!(lexed.tokens[1].kind, TokenKind::Percent));
        assert_eq!(lexed.rules, vec![OperatorVocabularyRule::PercentWord]);

        let lexed = lex_with_metadata("5 percentage of 80").unwrap();
        assert!(matches!(lexed.tokens[1].kind, TokenKind::Percent));
        assert_eq!(lexed.rules, vec![OperatorVocabularyRule::PercentageWord]);

        let lexed = lex_with_metadata("5 percent divided by 2").unwrap();
        assert!(matches!(lexed.tokens[1].kind, TokenKind::Percent));
        assert!(matches!(
            lexed.tokens[2].kind,
            TokenKind::Operator(Operator::Div)
        ));
        assert_eq!(
            lexed.rules,
            vec![
                OperatorVocabularyRule::PercentWord,
                OperatorVocabularyRule::DividedBy,
            ]
        );

        let bare = lex("percent = 5").unwrap();
        assert!(matches!(&bare[0].kind, TokenKind::Identifier(name) if name == "percent"));

        let bare = lex("percentage = 5").unwrap();
        assert!(matches!(&bare[0].kind, TokenKind::Identifier(name) if name == "percentage"));
    }

    #[test]
    fn recognizes_squared_and_cubed_only_as_contextual_postfixes() {
        for (source, exponent, rule) in [
            ("2 squared", 2, OperatorVocabularyRule::Squared),
            ("2 cubed", 3, OperatorVocabularyRule::Cubed),
            ("2 metres squared", 2, OperatorVocabularyRule::Squared),
        ] {
            let lexed = lex_with_metadata(source).unwrap();
            assert!(matches!(
                lexed.tokens[lexed.tokens.len() - 2].kind,
                TokenKind::PostfixPower(actual) if actual == exponent
            ));
            assert_eq!(lexed.rules, vec![rule]);
        }

        for source in ["squared = 2", "cubed = 3"] {
            let tokens = lex(source).unwrap();
            assert!(
                matches!(&tokens[0].kind, TokenKind::Identifier(name) if name == source.split_whitespace().next().unwrap())
            );
        }
    }

    #[test]
    fn preserves_utf8_byte_spans_for_unit_symbols() {
        let source = "1 µm·Ω °C m² s⁻¹ 2′ 3″";
        let tokens = lex(source).unwrap();

        assert!(matches!(&tokens[1].kind, TokenKind::Identifier(name) if name == "µm"));
        assert!(matches!(tokens[2].kind, TokenKind::Operator(Operator::Mul)));
        assert!(matches!(&tokens[3].kind, TokenKind::Identifier(name) if name == "Ω"));
        assert!(matches!(&tokens[4].kind, TokenKind::Identifier(name) if name == "°C"));
        assert!(matches!(&tokens[5].kind, TokenKind::Identifier(name) if name == "m"));
        assert!(matches!(&tokens[6].kind, TokenKind::Superscript(value) if value == "²"));
        assert!(matches!(&tokens[7].kind, TokenKind::Identifier(name) if name == "s"));
        assert!(matches!(&tokens[8].kind, TokenKind::Superscript(value) if value == "⁻¹"));
        assert!(matches!(&tokens[10].kind, TokenKind::Identifier(name) if name == "′"));
        assert!(matches!(&tokens[12].kind, TokenKind::Identifier(name) if name == "″"));

        let micro = &tokens[1];
        assert_eq!(&source[micro.span.start..micro.span.end], "µm");
        let superscript = &tokens[8];
        assert_eq!(&source[superscript.span.start..superscript.span.end], "⁻¹");
    }

    #[test]
    fn emits_top_level_statement_boundaries_but_not_nested_newlines() {
        let source = "v=1\r\n// comment\r\n(2\n+3)\nw:4;";
        let tokens = lex(source).unwrap();

        assert!(matches!(&tokens[0].kind, TokenKind::Identifier(name) if name == "v"));
        assert!(matches!(tokens[1].kind, TokenKind::Equals));
        assert!(matches!(&tokens[2].kind, TokenKind::Number(value) if value == "1"));
        assert!(matches!(tokens[3].kind, TokenKind::Newline));
        assert_eq!(&source[tokens[3].span.start..tokens[3].span.end], "\r\n");
        assert!(matches!(tokens[4].kind, TokenKind::Newline));
        assert!(matches!(tokens[5].kind, TokenKind::LeftParen));
        assert!(matches!(tokens[9].kind, TokenKind::RightParen));
        assert!(matches!(tokens[10].kind, TokenKind::Newline));
        assert!(matches!(&tokens[11].kind, TokenKind::Identifier(name) if name == "w"));
        assert!(matches!(tokens[12].kind, TokenKind::Colon));
        assert!(matches!(tokens[14].kind, TokenKind::Semicolon));
        assert!(matches!(tokens[15].kind, TokenKind::End));
    }

    #[test]
    fn lexes_bracketed_lists_and_treats_nested_newlines_as_whitespace() {
        let source = "values = [\r\n  1,\r\n  [2,\n   3]\r\n]\r\nnext = 4";
        let tokens = lex(source).unwrap();

        assert!(matches!(tokens[2].kind, TokenKind::LeftBracket));
        assert!(matches!(tokens[5].kind, TokenKind::LeftBracket));
        assert!(matches!(tokens[9].kind, TokenKind::RightBracket));
        assert!(matches!(tokens[10].kind, TokenKind::RightBracket));
        assert!(matches!(tokens[11].kind, TokenKind::Newline));
        assert_eq!(&source[tokens[11].span.start..tokens[11].span.end], "\r\n");
        assert!(matches!(&tokens[12].kind, TokenKind::Identifier(name) if name == "next"));
    }

    #[test]
    fn treats_bracketed_lists_as_operands_for_contextual_operators() {
        let lexed = lex_with_metadata("[1, 2] plus [3, 4]").unwrap();
        assert!(matches!(lexed.tokens[0].kind, TokenKind::LeftBracket));
        assert!(matches!(lexed.tokens[4].kind, TokenKind::RightBracket));
        assert!(matches!(
            lexed.tokens[5].kind,
            TokenKind::Operator(Operator::Add)
        ));
        assert!(matches!(lexed.tokens[6].kind, TokenKind::LeftBracket));
        assert_eq!(lexed.rules, vec![OperatorVocabularyRule::Plus]);
    }

    #[test]
    fn lexes_programmer_operators_without_claiming_ascii_x() {
        let tokens = lex("1 << 2 >> 3 & 4 xor 5 | 6").unwrap();
        assert!(matches!(
            tokens[1].kind,
            TokenKind::Operator(Operator::ShiftLeft)
        ));
        assert!(matches!(
            tokens[3].kind,
            TokenKind::Operator(Operator::ShiftRight)
        ));
        assert!(matches!(
            tokens[5].kind,
            TokenKind::Operator(Operator::BitAnd)
        ));
        assert!(matches!(
            tokens[7].kind,
            TokenKind::Operator(Operator::BitXor)
        ));
        assert!(matches!(
            tokens[9].kind,
            TokenKind::Operator(Operator::BitOr)
        ));

        let x = lex("0 x 10").unwrap();
        assert!(matches!(&x[1].kind, TokenKind::Identifier(name) if name == "x"));
    }

    #[test]
    fn decodes_strict_json_style_strings_with_byte_spans() {
        let source = "datetime(\"2026-08-05T12:00:00Z\", \"Asia\\u002FKolkata\")";
        let tokens = lex(source).unwrap();

        assert!(matches!(
            &tokens[2].kind,
            TokenKind::String(value) if value == "2026-08-05T12:00:00Z"
        ));
        assert!(matches!(
            &tokens[4].kind,
            TokenKind::String(value) if value == "Asia/Kolkata"
        ));
        assert_eq!(
            &source[tokens[4].span.start..tokens[4].span.end],
            "\"Asia\\u002FKolkata\""
        );

        let emoji = lex("\"\\uD83D\\uDE00\"").unwrap();
        assert!(matches!(&emoji[0].kind, TokenKind::String(value) if value == "😀"));
    }

    #[test]
    fn rejects_non_json_or_malformed_string_literals() {
        for source in [
            "\"unterminated",
            "\"bad\\q\"",
            "\"bad\nnewline\"",
            "\"\\uD83D\"",
            "\"\\uDE00\"",
            "\"\\u12G4\"",
        ] {
            let error = lex(source).unwrap_err();
            assert_eq!(error.code, DiagnosticCode::InvalidString, "{source}");
        }
    }
}
