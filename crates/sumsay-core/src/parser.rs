use num_bigint::BigInt;

use crate::{
    Decimal, Diagnostic, DiagnosticCode, NumericDisplay, Span, UnitCatalog,
    lexer::{Operator, Token, TokenKind},
};

const MAX_AST_NODES: usize = 256;
const MAX_PARSE_DEPTH: usize = 64;

#[derive(Clone, Debug)]
pub(crate) struct Program {
    pub(crate) statements: Vec<Statement>,
}

#[derive(Clone, Debug)]
pub(crate) struct Statement {
    pub(crate) label: Option<(String, Span)>,
    pub(crate) expression: Expr,
}

#[derive(Clone, Debug)]
pub(crate) struct Expr {
    pub(crate) kind: ExprKind,
    pub(crate) span: Span,
}

/// A mathematical constant whose identity must survive parsing.  The
/// evaluator produces the rounded public decimal together with a typed-value
/// provenance descriptor, allowing later scientific operations to recognize
/// rational multiples of π without comparing rounded decimal strings.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MathConstant {
    Pi,
    EulerE,
}

/// Canonical built-in function identifiers.
///
/// The lexer deliberately leaves function-looking words as identifiers.  A
/// parser only constructs this enum when a known name occurs immediately in
/// a call position (`name(...)`), so bindings such as `sin = 3` continue to
/// work as ordinary variables outside a call.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Function {
    Abs,
    Floor,
    Ceil,
    Round,
    Min,
    Max,
    Count,
    Sum,
    Mean,
    Median,
    Mode,
    Variance,
    StdDev,
    SampleVariance,
    SampleStdDev,
    Percentile,
    Range,
    Sqrt,
    Cbrt,
    Root,
    Pow,
    Factorial,
    Ln,
    Log,
    Log10,
    Log2,
    Exp,
    Exp2,
    Exp10,
    Sin,
    Cos,
    Tan,
    Sec,
    Csc,
    Cot,
    Asin,
    Acos,
    Atan,
    Sinh,
    Cosh,
    Tanh,
    Nepers,
    Bels,
    Decibels,
    AmplitudeRatio,
    PowerRatio,
    /// Evaluate using the explicit runtime-supplied temporal context.
    Now,
    /// Construct a time-zone-aware instant from exact Unix seconds.
    FromUnix,
    /// Parse a canonical ISO 8601 calendar date.
    Date,
    /// Parse a strict RFC 3339 instant or local ISO datetime.
    DateTime,
    /// Change only the explicit IANA display zone of an instant.
    InTimeZone,
}

/// Calculator-facing temporal atoms. They are represented separately from
/// the legacy function calls so `today + 50 days` and `time in London` can
/// remain concise while the evaluator still receives a deterministic runtime
/// context.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TemporalKeyword {
    Today,
    Tomorrow,
    Yesterday,
    Now,
}

impl TemporalKeyword {
    fn from_identifier(identifier: &str) -> Option<Self> {
        match identifier {
            "today" => Some(Self::Today),
            "tomorrow" => Some(Self::Tomorrow),
            "yesterday" => Some(Self::Yesterday),
            "now" | "time" => Some(Self::Now),
            _ => None,
        }
    }
}

/// An English calendar-date literal such as `30th Sept` or
/// `1st January 1970`. An omitted year is resolved from the one captured
/// evaluation instant in the applicable time zone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CivilDateLiteral {
    pub(crate) day: i8,
    pub(crate) month: i8,
    pub(crate) year: Option<i16>,
}

/// A 24-hour clock literal. AM/PM spellings are normalized during parsing,
/// so the evaluator only needs stable hour/minute fields.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ClockTimeLiteral {
    pub(crate) hour: i8,
    pub(crate) minute: i8,
}

impl Function {
    fn from_identifier(identifier: &str) -> Option<Self> {
        FUNCTION_DESCRIPTORS
            .iter()
            .find(|descriptor| descriptor.aliases.contains(&identifier))
            .map(|descriptor| descriptor.function)
    }
}

/// Parser-owned documentation for one accepted call-position function.
///
/// The public calculator reference is built from this table, and identifier
/// lookup above uses the same aliases.  A future function therefore cannot be
/// documented without becoming parseable, or become parseable without being
/// visible to the local guide.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct FunctionDescriptor {
    pub(crate) function: Function,
    pub(crate) name: &'static str,
    pub(crate) aliases: &'static [&'static str],
    pub(crate) signature: &'static str,
    pub(crate) example: &'static str,
    pub(crate) category: &'static str,
}

pub(crate) fn function_reference_descriptors() -> &'static [FunctionDescriptor] {
    FUNCTION_DESCRIPTORS
}

const FUNCTION_DESCRIPTORS: &[FunctionDescriptor] = &[
    FunctionDescriptor {
        function: Function::Abs,
        name: "abs",
        aliases: &["abs"],
        signature: "abs(value)",
        example: "abs(-3)",
        category: "number",
    },
    FunctionDescriptor {
        function: Function::Floor,
        name: "floor",
        aliases: &["floor"],
        signature: "floor(value)",
        example: "floor(2.8)",
        category: "number",
    },
    FunctionDescriptor {
        function: Function::Ceil,
        name: "ceil",
        aliases: &["ceil", "ceiling"],
        signature: "ceil(value)",
        example: "ceil(2.1)",
        category: "number",
    },
    FunctionDescriptor {
        function: Function::Round,
        name: "round",
        aliases: &["round"],
        signature: "round(value[, places])",
        example: "round(3.14159, 2)",
        category: "number",
    },
    FunctionDescriptor {
        function: Function::Min,
        name: "min",
        aliases: &["min"],
        signature: "min(values) or min(first, second[, ...])",
        example: "min([1 m, 120 cm])",
        category: "statistics",
    },
    FunctionDescriptor {
        function: Function::Max,
        name: "max",
        aliases: &["max"],
        signature: "max(values) or max(first, second[, ...])",
        example: "max([1 m, 120 cm])",
        category: "statistics",
    },
    FunctionDescriptor {
        function: Function::Count,
        name: "count",
        aliases: &["count"],
        signature: "count(values)",
        example: "count([1, 2, 3])",
        category: "statistics",
    },
    FunctionDescriptor {
        function: Function::Sum,
        name: "sum",
        aliases: &["sum"],
        signature: "sum(values)",
        example: "sum([1, 2, 3])",
        category: "statistics",
    },
    FunctionDescriptor {
        function: Function::Mean,
        name: "mean",
        aliases: &["mean", "avg", "average"],
        signature: "mean(values)",
        example: "mean([1, 2, 3])",
        category: "statistics",
    },
    FunctionDescriptor {
        function: Function::Median,
        name: "median",
        aliases: &["median"],
        signature: "median(values)",
        example: "median([1, 4, 9, 16])",
        category: "statistics",
    },
    FunctionDescriptor {
        function: Function::Mode,
        name: "mode",
        aliases: &["mode"],
        signature: "mode(values)",
        example: "mode([1, 1, 2, 2, 3])",
        category: "statistics",
    },
    FunctionDescriptor {
        function: Function::Variance,
        name: "variance",
        aliases: &["variance"],
        signature: "variance(values)",
        example: "variance([1, 2, 3])",
        category: "statistics",
    },
    FunctionDescriptor {
        function: Function::StdDev,
        name: "stddev",
        aliases: &["stddev"],
        signature: "stddev(values)",
        example: "stddev([1, 2, 3])",
        category: "statistics",
    },
    FunctionDescriptor {
        function: Function::SampleVariance,
        name: "sample_variance",
        aliases: &["sample_variance"],
        signature: "sample_variance(values)",
        example: "sample_variance([1, 2, 3])",
        category: "statistics",
    },
    FunctionDescriptor {
        function: Function::SampleStdDev,
        name: "sample_stddev",
        aliases: &["sample_stddev"],
        signature: "sample_stddev(values)",
        example: "sample_stddev([1, 2, 3])",
        category: "statistics",
    },
    FunctionDescriptor {
        function: Function::Percentile,
        name: "percentile",
        aliases: &["percentile"],
        signature: "percentile(values, percentile)",
        example: "percentile([1, 2, 3, 4], 90)",
        category: "statistics",
    },
    FunctionDescriptor {
        function: Function::Range,
        name: "range",
        aliases: &["range"],
        signature: "range(start, end[, step])",
        example: "range(1, 5)",
        category: "statistics",
    },
    FunctionDescriptor {
        function: Function::Sqrt,
        name: "sqrt",
        aliases: &["sqrt"],
        signature: "sqrt(value)",
        example: "sqrt(9)",
        category: "power",
    },
    FunctionDescriptor {
        function: Function::Cbrt,
        name: "cbrt",
        aliases: &["cbrt"],
        signature: "cbrt(value)",
        example: "cbrt(8)",
        category: "power",
    },
    FunctionDescriptor {
        function: Function::Root,
        name: "root",
        aliases: &["root"],
        signature: "root(value, degree)",
        example: "root(16, 4)",
        category: "power",
    },
    FunctionDescriptor {
        function: Function::Pow,
        name: "pow",
        aliases: &["pow"],
        signature: "pow(base, exponent)",
        example: "pow(2, 10)",
        category: "power",
    },
    FunctionDescriptor {
        function: Function::Factorial,
        name: "factorial",
        aliases: &["fact", "factorial"],
        signature: "fact(integer)",
        example: "fact(5)",
        category: "power",
    },
    FunctionDescriptor {
        function: Function::Ln,
        name: "ln",
        aliases: &["ln"],
        signature: "ln(value)",
        example: "ln(e)",
        category: "logarithm",
    },
    FunctionDescriptor {
        function: Function::Log,
        name: "log",
        aliases: &["log"],
        signature: "log(value[, base])",
        example: "log(8, 2)",
        category: "logarithm",
    },
    FunctionDescriptor {
        function: Function::Log10,
        name: "log10",
        aliases: &["log10"],
        signature: "log10(value)",
        example: "log10(1000)",
        category: "logarithm",
    },
    FunctionDescriptor {
        function: Function::Log2,
        name: "log2",
        aliases: &["log2"],
        signature: "log2(value)",
        example: "log2(8)",
        category: "logarithm",
    },
    FunctionDescriptor {
        function: Function::Exp,
        name: "exp",
        aliases: &["exp"],
        signature: "exp(value)",
        example: "exp(1)",
        category: "logarithm",
    },
    FunctionDescriptor {
        function: Function::Exp2,
        name: "exp2",
        aliases: &["exp2"],
        signature: "exp2(value)",
        example: "exp2(10)",
        category: "logarithm",
    },
    FunctionDescriptor {
        function: Function::Exp10,
        name: "exp10",
        aliases: &["exp10"],
        signature: "exp10(value)",
        example: "exp10(3)",
        category: "logarithm",
    },
    FunctionDescriptor {
        function: Function::Sin,
        name: "sin",
        aliases: &["sin", "sine"],
        signature: "sin(angle)",
        example: "sin(90 deg)",
        category: "trigonometry",
    },
    FunctionDescriptor {
        function: Function::Cos,
        name: "cos",
        aliases: &["cos", "cosine"],
        signature: "cos(angle)",
        example: "cos(0 deg)",
        category: "trigonometry",
    },
    FunctionDescriptor {
        function: Function::Tan,
        name: "tan",
        aliases: &["tan", "tangent"],
        signature: "tan(angle)",
        example: "tan(45 deg)",
        category: "trigonometry",
    },
    FunctionDescriptor {
        function: Function::Sec,
        name: "sec",
        aliases: &["sec", "secant"],
        signature: "sec(angle)",
        example: "sec(60 deg)",
        category: "trigonometry",
    },
    FunctionDescriptor {
        function: Function::Csc,
        name: "cosec",
        aliases: &["cosec", "csc", "cosecant"],
        signature: "cosec(angle)",
        example: "cosec(30 deg)",
        category: "trigonometry",
    },
    FunctionDescriptor {
        function: Function::Cot,
        name: "cot",
        aliases: &["cot", "cotangent"],
        signature: "cot(angle)",
        example: "cot(45 deg)",
        category: "trigonometry",
    },
    FunctionDescriptor {
        function: Function::Asin,
        name: "asin",
        aliases: &["asin", "arcsin", "arcsine"],
        signature: "asin(value)",
        example: "asin(1)",
        category: "trigonometry",
    },
    FunctionDescriptor {
        function: Function::Acos,
        name: "acos",
        aliases: &["acos", "arccos", "arccosine"],
        signature: "acos(value)",
        example: "acos(0)",
        category: "trigonometry",
    },
    FunctionDescriptor {
        function: Function::Atan,
        name: "atan",
        aliases: &["atan", "arctan", "arctangent"],
        signature: "atan(value)",
        example: "atan(1)",
        category: "trigonometry",
    },
    FunctionDescriptor {
        function: Function::Sinh,
        name: "sinh",
        aliases: &["sinh"],
        signature: "sinh(value)",
        example: "sinh(1)",
        category: "trigonometry",
    },
    FunctionDescriptor {
        function: Function::Cosh,
        name: "cosh",
        aliases: &["cosh"],
        signature: "cosh(value)",
        example: "cosh(1)",
        category: "trigonometry",
    },
    FunctionDescriptor {
        function: Function::Tanh,
        name: "tanh",
        aliases: &["tanh"],
        signature: "tanh(value)",
        example: "tanh(1)",
        category: "trigonometry",
    },
    FunctionDescriptor {
        function: Function::Nepers,
        name: "nepers",
        aliases: &["nepers"],
        signature: "nepers(ratio)",
        example: "nepers(2)",
        category: "logarithmic_ratio",
    },
    FunctionDescriptor {
        function: Function::Bels,
        name: "bels",
        aliases: &["bels"],
        signature: "bels(ratio)",
        example: "bels(10)",
        category: "logarithmic_ratio",
    },
    FunctionDescriptor {
        function: Function::Decibels,
        name: "decibels",
        aliases: &["decibels"],
        signature: "decibels(ratio)",
        example: "decibels(100)",
        category: "logarithmic_ratio",
    },
    FunctionDescriptor {
        function: Function::AmplitudeRatio,
        name: "amplitude_ratio",
        aliases: &["amplitude_ratio"],
        signature: "amplitude_ratio(nepers)",
        example: "amplitude_ratio(1 Np)",
        category: "logarithmic_ratio",
    },
    FunctionDescriptor {
        function: Function::PowerRatio,
        name: "power_ratio",
        aliases: &["power_ratio"],
        signature: "power_ratio(bels_or_decibels)",
        example: "power_ratio(10 dB)",
        category: "logarithmic_ratio",
    },
    FunctionDescriptor {
        function: Function::Now,
        name: "now",
        aliases: &["now", "time"],
        signature: "now([\"IANA/Zone\"])",
        example: "now(\"Asia/Kolkata\")",
        category: "date_time",
    },
    FunctionDescriptor {
        function: Function::FromUnix,
        name: "fromunix",
        aliases: &["fromunix"],
        signature: "fromunix(seconds[, \"IANA/Zone\"])",
        example: "fromunix(0, \"UTC\")",
        category: "date_time",
    },
    FunctionDescriptor {
        function: Function::Date,
        name: "date",
        aliases: &["date"],
        signature: "date(\"YYYY-MM-DD\")",
        example: "date(\"2026-08-07\")",
        category: "date_time",
    },
    FunctionDescriptor {
        function: Function::DateTime,
        name: "datetime",
        aliases: &["datetime"],
        signature: "datetime(\"ISO date/time\"[, \"IANA/Zone\"])",
        example: "datetime(\"2026-08-07T10:30:00\", \"UTC\")",
        category: "date_time",
    },
    FunctionDescriptor {
        function: Function::InTimeZone,
        name: "in_timezone",
        aliases: &["in_timezone", "to_timezone"],
        signature: "in_timezone(date_time, \"IANA/Zone\")",
        example: "in_timezone(fromunix(0), \"Asia/Kolkata\")",
        category: "date_time",
    },
];

/// A syntactic unit expression. Unit atoms deliberately retain their source
/// spelling; catalog resolution and conversion are evaluation concerns.
#[derive(Clone, Debug)]
pub(crate) enum UnitExpr {
    Atom {
        spelling: String,
        span: Span,
    },
    Product {
        left: Box<UnitExpr>,
        right: Box<UnitExpr>,
        span: Span,
    },
    Quotient {
        left: Box<UnitExpr>,
        right: Box<UnitExpr>,
        span: Span,
    },
    Power {
        base: Box<UnitExpr>,
        exponent: i32,
        span: Span,
    },
    Group {
        expression: Box<UnitExpr>,
        span: Span,
    },
}

impl UnitExpr {
    #[must_use]
    pub(crate) fn span(&self) -> Span {
        match self {
            Self::Atom { span, .. }
            | Self::Product { span, .. }
            | Self::Quotient { span, .. }
            | Self::Power { span, .. }
            | Self::Group { span, .. } => *span,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum ExprKind {
    Number(Decimal),
    /// An exact decimal or radix integer literal. Keeping this distinct from
    /// `Number` lets programmer operations and display bases preserve every
    /// bit instead of passing through the public 34-digit decimal boundary.
    Integer(BigInt),
    /// A decoded strict JSON-style string. It is an internal argument value
    /// for explicit temporal calls, never a fuzzy natural-language token.
    Text(String),
    Constant(MathConstant),
    Variable(String),
    /// A context-derived calculator value such as `today` or `now`. The raw
    /// place spelling is retained until evaluation so structured ambiguity
    /// diagnostics can point to the exact source range.
    Temporal {
        keyword: TemporalKeyword,
        binding_name: String,
        place: Option<(String, Span)>,
    },
    /// Display an already-computed date/time in an exact IANA zone or bundled
    /// place alias, for example `fromunix(0) in London`.
    TimeZone {
        value: Box<Expr>,
        place: String,
        place_span: Span,
    },
    /// Strict calculator-style civil date/time syntax such as `10:10`,
    /// `30th Sept`, or `2:30 pm HKT`. Resolution uses the explicit temporal
    /// context rather than a host clock or time zone.
    TemporalLiteral {
        date: Option<CivilDateLiteral>,
        time: Option<ClockTimeLiteral>,
        source_place: Option<(String, Span)>,
    },
    Unary {
        operator: UnaryOperator,
        operand: Box<Expr>,
    },
    Binary {
        operator: BinaryOperator,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Percent(Box<Expr>),
    Unit {
        value: Box<Expr>,
        unit: UnitExpr,
    },
    Convert {
        value: Box<Expr>,
        unit: UnitExpr,
    },
    /// A display-only numeric conversion such as `255 in hex`. This is
    /// deliberately distinct from [`Self::Convert`], whose target is a
    /// physical unit expression.
    Format {
        value: Box<Expr>,
        display: NumericDisplay,
    },
    /// A strict decimal scale suffix such as `2k` or `3 million`. The engine
    /// applies it exactly, retaining an integer result whenever possible.
    Scale {
        value: Box<Expr>,
        scale: Scale,
    },
    /// A percentage comparison such as `40 as a % of 50`.
    PercentRelation {
        mode: PercentMode,
        value: Box<Expr>,
        base: Box<Expr>,
    },
    /// An inverse percentage calculation such as `5% on what is 210`.
    PercentSolve {
        mode: PercentMode,
        percent: Box<Expr>,
        result: Box<Expr>,
    },
    Call {
        function: Function,
        arguments: Vec<Expr>,
    },
    /// A bracketed, ordered collection. Elements are ordinary expressions,
    /// so list contents retain the same variable, unit, and arithmetic
    /// semantics as a top-level calculation.
    List(Vec<Expr>),
    Group(Box<Expr>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum UnaryOperator {
    Plus,
    Minus,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BinaryOperator {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Mod,
    PercentOf,
    PercentOn,
    PercentOff,
    ShiftLeft,
    ShiftRight,
    BitAnd,
    BitXor,
    BitOr,
}

/// Supported calculator scale suffixes. Symbols remain deliberately
/// case-sensitive: `k` and `M` are scales, while `m` and `K` retain their
/// established metre and kelvin meanings.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Scale {
    Thousand,
    Million,
    Billion,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PercentMode {
    Of,
    On,
    Off,
}

pub(crate) fn parse(tokens: Vec<Token>, catalog: &UnitCatalog) -> Result<Program, Diagnostic> {
    Parser {
        tokens,
        cursor: 0,
        nodes: 0,
        depth: 0,
        text_argument_depth: 0,
        catalog,
    }
    .parse_program()
}

struct Parser<'a> {
    tokens: Vec<Token>,
    cursor: usize,
    nodes: usize,
    depth: usize,
    /// Text is intentionally not a general calculator value. It can appear
    /// only while parsing the arguments of an explicit call, where the
    /// evaluator can validate the relevant temporal function and arity.
    text_argument_depth: usize,
    catalog: &'a UnitCatalog,
}

impl Parser<'_> {
    fn parse_program(&mut self) -> Result<Program, Diagnostic> {
        self.consume_statement_separators();
        if matches!(self.peek().kind, TokenKind::End) {
            return Err(self.error(
                DiagnosticCode::ExpectedExpression,
                "expected an expression",
                self.peek().span,
            ));
        }

        let mut statements = Vec::new();
        loop {
            statements.push(self.parse_statement()?);
            if matches!(self.peek().kind, TokenKind::End) {
                break;
            }
            if !self.is_statement_separator() {
                return Err(self.error(
                    DiagnosticCode::UnexpectedToken,
                    "unexpected token after expression",
                    self.peek().span,
                ));
            }
            self.consume_statement_separators();
            if matches!(self.peek().kind, TokenKind::End) {
                break;
            }
        }

        Ok(Program { statements })
    }

    fn parse_statement(&mut self) -> Result<Statement, Diagnostic> {
        let label = match (&self.peek().kind, &self.peek_n(1).kind) {
            (TokenKind::Identifier(name), TokenKind::Colon | TokenKind::Equals) => {
                let name = name.clone();
                let span = self.advance().span;
                self.advance();
                if is_reserved_assignment_name(&name) {
                    return Err(self.error(
                        DiagnosticCode::InvalidAssignment,
                        format!("`{name}` is reserved and cannot be assigned"),
                        span,
                    ));
                }
                Some((name, span))
            }
            _ => None,
        };
        let expression = self.parse_expression(0)?;
        Ok(Statement { label, expression })
    }

    fn consume_statement_separators(&mut self) {
        while self.is_statement_separator() {
            self.advance();
        }
    }

    fn is_statement_separator(&self) -> bool {
        matches!(self.peek().kind, TokenKind::Newline | TokenKind::Semicolon)
    }

    fn percent_relation_mode(&self) -> Option<PercentMode> {
        if !self.identifier_matches(0, "as")
            || !self.identifier_matches(1, "a")
            || !matches!(self.peek_n(2).kind, TokenKind::Percent)
        {
            return None;
        }
        self.identifier_at(3).and_then(percent_mode)
    }

    fn percent_solve_mode(&self) -> Option<PercentMode> {
        let mode = self.identifier_at(0).and_then(percent_mode)?;
        if self.identifier_matches(1, "what") && self.identifier_matches(2, "is") {
            Some(mode)
        } else {
            None
        }
    }

    fn identifier_at(&self, offset: usize) -> Option<&str> {
        match &self.peek_n(offset).kind {
            TokenKind::Identifier(identifier) => Some(identifier),
            _ => None,
        }
    }

    fn identifier_matches(&self, offset: usize, expected: &str) -> bool {
        self.identifier_matches_at(self.cursor + offset, expected)
    }

    fn identifier_matches_at(&self, cursor: usize, expected: &str) -> bool {
        matches!(
            self.tokens.get(cursor).map(|token| &token.kind),
            Some(TokenKind::Identifier(identifier)) if identifier.eq_ignore_ascii_case(expected)
        )
    }

    fn parse_expression(&mut self, minimum_binding_power: u8) -> Result<Expr, Diagnostic> {
        self.depth += 1;
        if self.depth > MAX_PARSE_DEPTH {
            return Err(self.error(
                DiagnosticCode::ResourceLimit,
                "expression nesting exceeds 64 levels",
                self.peek().span,
            ));
        }
        let result = self.parse_expression_inner(minimum_binding_power);
        self.depth -= 1;
        result
    }

    fn parse_expression_inner(&mut self, minimum_binding_power: u8) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_prefix()?;

        loop {
            if matches!(self.peek().kind, TokenKind::Percent) {
                if 80 < minimum_binding_power {
                    break;
                }
                let end = self.advance().span;
                let span = left.span.join(end);
                left = self.make(ExprKind::Percent(Box::new(left)), span)?;
                continue;
            }

            if let TokenKind::PostfixPower(exponent) = &self.peek().kind {
                if 80 < minimum_binding_power {
                    break;
                }
                let exponent = *exponent;
                let end = self.advance().span;
                let right = self.make(ExprKind::Integer(BigInt::from(exponent)), end)?;
                let span = left.span.join(end);
                left = self.make(
                    ExprKind::Binary {
                        operator: BinaryOperator::Pow,
                        left: Box::new(left),
                        right: Box::new(right),
                    },
                    span,
                )?;
                continue;
            }

            if let Some(mode) = self.percent_relation_mode() {
                if 10 < minimum_binding_power {
                    break;
                }
                // `as a % of|on|off` must be recognized before the ordinary
                // `as <unit>` conversion production.
                self.advance();
                self.advance();
                self.advance();
                self.advance();
                let base = self.parse_expression(11)?;
                let span = left.span.join(base.span);
                left = self.make(
                    ExprKind::PercentRelation {
                        mode,
                        value: Box::new(left),
                        base: Box::new(base),
                    },
                    span,
                )?;
                continue;
            }

            if let TokenKind::Identifier(name) = &self.peek().kind {
                if name.eq_ignore_ascii_case("in")
                    && let Some((word_count, place, place_span)) =
                        self.time_zone_target_at(self.cursor + 1, left.is_temporal_syntax())
                {
                    if 10 < minimum_binding_power {
                        break;
                    }
                    self.advance();
                    for _ in 0..word_count {
                        self.advance();
                    }
                    let span = left.span.join(place_span);
                    if let Some((keyword, binding_name)) = left.temporal_parts() {
                        left = self.make(
                            ExprKind::Temporal {
                                keyword,
                                binding_name,
                                place: Some((place, place_span)),
                            },
                            span,
                        )?;
                    } else {
                        left = self.make(
                            ExprKind::TimeZone {
                                value: Box::new(left),
                                place,
                                place_span,
                            },
                            span,
                        )?;
                    }
                    continue;
                }
                if name.eq_ignore_ascii_case("in")
                    && let Some(display) = self.numeric_display_target_at(1)
                {
                    if 10 < minimum_binding_power {
                        break;
                    }
                    self.advance();
                    let target = self.advance();
                    let span = left.span.join(target.span);
                    left = self.make(
                        ExprKind::Format {
                            value: Box::new(left),
                            display,
                        },
                        span,
                    )?;
                    continue;
                }
                if is_conversion_keyword(name) {
                    if 10 < minimum_binding_power {
                        break;
                    }
                    self.advance();
                    let unit = self.parse_unit_target()?;
                    let span = left.span.join(unit.span());
                    left = self.make(
                        ExprKind::Convert {
                            value: Box::new(left),
                            unit,
                        },
                        span,
                    )?;
                    continue;
                }
                if let Some(scale) = scale_suffix(name) {
                    if 80 < minimum_binding_power {
                        break;
                    }
                    let end = self.advance().span;
                    let span = left.span.join(end);
                    left = self.make(
                        ExprKind::Scale {
                            value: Box::new(left),
                            scale,
                        },
                        span,
                    )?;
                    continue;
                }
                if self.can_start_unit_factor_at(self.cursor) {
                    if 80 < minimum_binding_power {
                        break;
                    }
                    let unit = self.parse_unit_expression()?;
                    let span = left.span.join(unit.span());
                    left = self.make(
                        ExprKind::Unit {
                            value: Box::new(left),
                            unit,
                        },
                        span,
                    )?;
                    continue;
                }
                if let Some(mode) = self.percent_solve_mode() {
                    if 50 < minimum_binding_power {
                        break;
                    }
                    // Consume `of|on|off what is`; outside this exact phrase
                    // `what` and `is` retain their ordinary variable meaning.
                    self.advance();
                    self.advance();
                    self.advance();
                    let result = self.parse_expression(51)?;
                    let span = left.span.join(result.span);
                    left = self.make(
                        ExprKind::PercentSolve {
                            mode,
                            percent: Box::new(left),
                            result: Box::new(result),
                        },
                        span,
                    )?;
                    continue;
                }
                if let Some(operator) = percentage_word(name) {
                    if 50 < minimum_binding_power {
                        break;
                    }
                    self.advance();
                    let right = self.parse_expression(51)?;
                    let span = left.span.join(right.span);
                    left = self.make(
                        ExprKind::Binary {
                            operator,
                            left: Box::new(left),
                            right: Box::new(right),
                        },
                        span,
                    )?;
                    continue;
                }
            }

            if matches!(self.peek().kind, TokenKind::LeftParen) {
                if 50 < minimum_binding_power {
                    break;
                }
                let right = self.parse_expression(51)?;
                let span = left.span.join(right.span);
                left = self.make(
                    ExprKind::Binary {
                        operator: BinaryOperator::Mul,
                        left: Box::new(left),
                        right: Box::new(right),
                    },
                    span,
                )?;
                continue;
            }

            if matches!(self.peek().kind, TokenKind::Number(_)) && left.is_quantified() {
                if 40 < minimum_binding_power {
                    break;
                }
                let right = self.parse_expression(41)?;
                if !right.is_quantified() {
                    return Err(self.error(
                        DiagnosticCode::UnexpectedToken,
                        "adjacent values require a unit on both sides",
                        right.span,
                    ));
                }
                let span = left.span.join(right.span);
                left = self.make(
                    ExprKind::Binary {
                        operator: BinaryOperator::Add,
                        left: Box::new(left),
                        right: Box::new(right),
                    },
                    span,
                )?;
                continue;
            }

            let TokenKind::Operator(operator) = self.peek().kind else {
                break;
            };
            let (left_binding_power, right_binding_power, operator) = infix_binding_power(operator);
            if left_binding_power < minimum_binding_power {
                break;
            }
            self.advance();
            let right = self.parse_expression(right_binding_power)?;
            let span = left.span.join(right.span);
            left = self.make(
                ExprKind::Binary {
                    operator,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            )?;
        }
        Ok(left)
    }

    fn parse_prefix(&mut self) -> Result<Expr, Diagnostic> {
        if let Some(place_time) = self.try_parse_place_time()? {
            return Ok(place_time);
        }
        if let Some(literal) = self.try_parse_natural_temporal_literal()? {
            return Ok(literal);
        }
        if let Some(call) = self.try_parse_natural_function_phrase()? {
            return Ok(call);
        }
        if let Some(conversion) = self.try_parse_implicit_unit_conversion()? {
            return Ok(conversion);
        }

        let token = self.advance();
        match token.kind {
            TokenKind::Number(raw) => self.parse_number_literal(&raw, token.span),
            TokenKind::String(value) if self.text_argument_depth > 0 => {
                self.make(ExprKind::Text(value), token.span)
            }
            TokenKind::String(_) => Err(self.error(
                DiagnosticCode::UnexpectedToken,
                "string literals are only valid as explicit function arguments",
                token.span,
            )),
            TokenKind::Operator(Operator::Add) => {
                let operand = self.parse_expression(70)?;
                let span = token.span.join(operand.span);
                self.make(
                    ExprKind::Unary {
                        operator: UnaryOperator::Plus,
                        operand: Box::new(operand),
                    },
                    span,
                )
            }
            TokenKind::Operator(Operator::Sub) => {
                let operand = self.parse_expression(70)?;
                let span = token.span.join(operand.span);
                self.make(
                    ExprKind::Unary {
                        operator: UnaryOperator::Minus,
                        operand: Box::new(operand),
                    },
                    span,
                )
            }
            TokenKind::Identifier(identifier) => self.parse_identifier(identifier, token.span),
            TokenKind::LeftParen => {
                let expression = self.parse_expression(0)?;
                let closing = self.advance();
                if !matches!(closing.kind, TokenKind::RightParen) {
                    return Err(self.error(
                        DiagnosticCode::ExpectedClosingParenthesis,
                        "expected a closing parenthesis",
                        closing.span,
                    ));
                }
                self.make(
                    ExprKind::Group(Box::new(expression)),
                    token.span.join(closing.span),
                )
            }
            TokenKind::LeftBracket => self.parse_list(token.span),
            _ => Err(self.error(
                DiagnosticCode::ExpectedExpression,
                "expected a number, string, variable, parenthesized expression, or list",
                token.span,
            )),
        }
    }

    /// Parse a comma-separated bracketed list. Newlines inside brackets are
    /// lexer whitespace rather than statement separators, so the same path
    /// naturally supports compact and multiline list literals.
    fn parse_list(&mut self, opening: Span) -> Result<Expr, Diagnostic> {
        let mut values = Vec::new();
        if matches!(self.peek().kind, TokenKind::RightBracket) {
            let closing = self.advance();
            return self.make(ExprKind::List(values), opening.join(closing.span));
        }

        loop {
            values.push(self.parse_expression(0)?);
            if !matches!(self.peek().kind, TokenKind::Comma) {
                break;
            }
            self.advance();
            if matches!(self.peek().kind, TokenKind::RightBracket) {
                return Err(self.error(
                    DiagnosticCode::ExpectedExpression,
                    "expected a list element after `,`",
                    self.peek().span,
                ));
            }
        }

        let closing = self.advance();
        if !matches!(closing.kind, TokenKind::RightBracket) {
            return Err(self.error(
                DiagnosticCode::UnexpectedToken,
                "expected a closing `]` after list elements",
                closing.span,
            ));
        }
        self.make(ExprKind::List(values), opening.join(closing.span))
    }

    fn parse_number_literal(&mut self, raw: &str, span: Span) -> Result<Expr, Diagnostic> {
        match parse_number_literal(raw, span)? {
            NumberLiteral::Integer(value) => self.make(ExprKind::Integer(value), span),
            NumberLiteral::Decimal(value) => self.make(ExprKind::Number(value), span),
        }
    }

    /// Parse a unit expression used as the left side of a conversion without
    /// an explicit numeric quantity. This deliberately begins only with a
    /// unit factor (including contextual `square` / `cubic` shorthand), so
    /// ordinary identifiers retain their variable meaning except in the
    /// narrow `unit_expr to|in|as unit_expr` grammar form.
    fn try_parse_implicit_unit_conversion(&mut self) -> Result<Option<Expr>, Diagnostic> {
        // Parenthesized values deliberately remain ordinary expressions. In
        // particular `(m) to cm` must continue to mean a binding named `m`,
        // not an implicit one-metre source quantity.
        if !matches!(self.peek().kind, TokenKind::Identifier(_)) {
            return Ok(None);
        }
        if !self.can_start_unit_factor_at(self.cursor) {
            return Ok(None);
        }

        let checkpoint = (self.cursor, self.nodes, self.depth);
        let unit = match self.parse_unit_expression() {
            Ok(unit) => unit,
            Err(_) => {
                self.cursor = checkpoint.0;
                self.nodes = checkpoint.1;
                self.depth = checkpoint.2;
                return Ok(None);
            }
        };

        let TokenKind::Identifier(keyword) = &self.peek().kind else {
            self.cursor = checkpoint.0;
            self.nodes = checkpoint.1;
            self.depth = checkpoint.2;
            return Ok(None);
        };
        if !is_conversion_keyword(keyword) {
            self.cursor = checkpoint.0;
            self.nodes = checkpoint.1;
            self.depth = checkpoint.2;
            return Ok(None);
        }

        self.advance();
        let target = self.parse_unit_target()?;
        let unit_span = unit.span();
        let value = self.make(ExprKind::Number(Decimal::one()), unit_span)?;
        let source = self.make(
            ExprKind::Unit {
                value: Box::new(value),
                unit,
            },
            unit_span,
        )?;
        let span = source.span.join(target.span());
        Ok(Some(self.make(
            ExprKind::Convert {
                value: Box::new(source),
                unit: target,
            },
            span,
        )?))
    }

    fn parse_identifier(&mut self, identifier: String, span: Span) -> Result<Expr, Diagnostic> {
        let lowercase = identifier.to_ascii_lowercase();
        if lowercase == "pi" {
            return self.make(ExprKind::Constant(MathConstant::Pi), span);
        }
        if lowercase == "e" {
            return self.make(ExprKind::Constant(MathConstant::EulerE), span);
        }
        if let Some(function) = Function::from_identifier(&lowercase)
            && matches!(self.peek().kind, TokenKind::LeftParen)
        {
            return self.parse_call(function, span);
        }
        if let Some(function) = Function::from_identifier(&lowercase) {
            if let Some(call) = self.try_parse_base_prefixed_call(function, span)? {
                return Ok(call);
            }
            if function == Function::Sqrt && starts_legacy_sqrt_argument(&self.peek().kind) {
                return self.parse_prefix_call(function, span);
            }
            if supports_numeric_prefix_call(function)
                && starts_numeric_prefix_argument(&self.peek().kind)
            {
                return self.parse_prefix_call(function, span);
            }
        }
        if let Some(keyword) = TemporalKeyword::from_identifier(&lowercase) {
            return self.make(
                ExprKind::Temporal {
                    keyword,
                    binding_name: identifier,
                    place: None,
                },
                span,
            );
        }
        self.make(ExprKind::Variable(identifier), span)
    }

    /// Parse an exact, function-led English phrase wherever an expression is
    /// valid. The whole-statement natural-language normalizer already lowers
    /// forms such as `square root of 9`; doing the same narrowly here makes
    /// those phrases composable in parentheses, arithmetic, assignments, and
    /// strict function arguments without treating arbitrary prose as source.
    ///
    /// Only a complete, documented phrase ending in `of` is claimed. A
    /// binding such as `arctangent = 1` or an identifier named `square`
    /// therefore retains its ordinary strict-language meaning.
    fn try_parse_natural_function_phrase(&mut self) -> Result<Option<Expr>, Diagnostic> {
        let start = self.peek().span;
        let (function, words, power) =
            if let Some((function, words, power)) = self.multiword_natural_function_phrase_at() {
                (function, words, power)
            } else {
                let Some(identifier) = self.identifier_at(0) else {
                    return Ok(None);
                };
                let lowercase = identifier.to_ascii_lowercase();
                let Some(function) = Function::from_identifier(&lowercase) else {
                    return Ok(None);
                };
                if !supports_natural_of_phrase(function) || !self.identifier_matches(1, "of") {
                    return Ok(None);
                }
                (function, 1, None)
            };

        // Do not consume anything until the whole fixed phrase has matched.
        // This keeps malformed strict input on its existing diagnostic path.
        for _ in 0..=words {
            self.advance();
        }
        let argument = self.parse_expression(70)?;
        let mut arguments = vec![argument.clone()];
        if let Some(power) = power {
            arguments.push(self.make(ExprKind::Number(Decimal::from(power)), start)?);
        }
        let span = start.join(argument.span);
        self.make_function_call(function, arguments, span).map(Some)
    }

    /// Match multiword aliases before their shorter strict identifiers. For
    /// example, `natural log of` must win over the ordinary variable `natural`
    /// and `square root of` must win over a variable named `square`.
    fn multiword_natural_function_phrase_at(&self) -> Option<(Function, usize, Option<i64>)> {
        for (words, function, power) in [
            (&["absolute", "value"][..], Function::Abs, None),
            (&["square", "root"][..], Function::Sqrt, None),
            (&["cube", "root"][..], Function::Cbrt, None),
            (&["natural", "log"][..], Function::Ln, None),
            (&["common", "log"][..], Function::Log10, None),
            (&["binary", "log"][..], Function::Log2, None),
            (&["hyperbolic", "sine"][..], Function::Sinh, None),
            (&["hyperbolic", "cosine"][..], Function::Cosh, None),
            (&["hyperbolic", "tangent"][..], Function::Tanh, None),
            (&["amplitude", "ratio"][..], Function::AmplitudeRatio, None),
            (&["power", "ratio"][..], Function::PowerRatio, None),
            (&["square"][..], Function::Pow, Some(2)),
            (&["cube"][..], Function::Pow, Some(3)),
        ] {
            if words
                .iter()
                .enumerate()
                .all(|(offset, word)| self.identifier_matches(offset, word))
                && self.identifier_matches(words.len(), "of")
            {
                return Some((function, words.len(), power));
            }
        }
        None
    }

    /// Parse a compact place-led clock query such as `Kolkata time` or
    /// `New York time`. The symmetric `time in Kolkata` form starts with the
    /// ordinary temporal atom and is handled by the temporal `in` postfix.
    fn try_parse_place_time(&mut self) -> Result<Option<Expr>, Diagnostic> {
        let Some((word_count, place, place_span)) = self.time_zone_target_at(self.cursor, false)
        else {
            return Ok(None);
        };
        if !self.identifier_matches_at(self.cursor + word_count, "time") {
            return Ok(None);
        }
        for _ in 0..=word_count {
            self.advance();
        }
        // The consumed `time` token ends immediately before the next cursor.
        // Reconstruct its span from the place span and the token just read so
        // diagnostics consistently cover the whole calculator phrase.
        let span = place_span.join(self.tokens[self.cursor - 1].span);
        self.make(
            ExprKind::Temporal {
                keyword: TemporalKeyword::Now,
                binding_name: "time".to_owned(),
                place: Some((place, place_span)),
            },
            span,
        )
        .map(Some)
    }

    /// Parse a deliberately small, calculator-oriented English civil
    /// date/time literal. This is not natural-language guessing: accepted
    /// forms are exactly `10:10`, `2:30 pm HKT`, `30th Sept`, and
    /// `13:00 16th August 2022`. A missing date or year is resolved from the
    /// one explicit runtime temporal context during evaluation.
    fn try_parse_natural_temporal_literal(&mut self) -> Result<Option<Expr>, Diagnostic> {
        if let Some((time_words, time, time_span)) = self.clock_time_at(self.cursor)? {
            let start = time_span;
            self.cursor += time_words;

            let (date, date_span) = match self.civil_date_at(self.cursor)? {
                Some((words, date, span)) => {
                    self.cursor += words;
                    (Some(date), Some(span))
                }
                None => (None, None),
            };

            // A source-place suffix belongs to a clock literal only. Do not
            // consume the `in` of a following projection such as
            // `2:30 pm HKT in Berlin`.
            let source_place = if self.identifier_matches_at(self.cursor, "in") {
                None
            } else if let Some((words, place, place_span)) =
                self.time_zone_target_at(self.cursor, true)
            {
                self.cursor += words;
                Some((place, place_span))
            } else {
                None
            };

            let end = source_place
                .as_ref()
                .map(|(_, span)| *span)
                .or(date_span)
                .unwrap_or(time_span);
            return self
                .make(
                    ExprKind::TemporalLiteral {
                        date,
                        time: Some(time),
                        source_place,
                    },
                    start.join(end),
                )
                .map(Some);
        }

        let Some((words, date, span)) = self.civil_date_at(self.cursor)? else {
            return Ok(None);
        };
        self.cursor += words;
        self.make(
            ExprKind::TemporalLiteral {
                date: Some(date),
                time: None,
                source_place: None,
            },
            span,
        )
        .map(Some)
    }

    /// Return a normalized clock literal starting at `cursor`. This helper
    /// intentionally treats a colon as a clock delimiter only when it is
    /// directly framed by two exact decimal integer tokens.
    fn clock_time_at(
        &self,
        cursor: usize,
    ) -> Result<Option<(usize, ClockTimeLiteral, Span)>, Diagnostic> {
        let Some(hour) = self.integer_token_at(cursor) else {
            return Ok(None);
        };
        if !matches!(
            self.tokens.get(cursor + 1).map(|token| &token.kind),
            Some(TokenKind::Colon)
        ) {
            return Ok(None);
        }
        let Some(minute) = self.integer_token_at(cursor + 2) else {
            let span = self
                .tokens
                .get(cursor + 1)
                .map(|token| self.tokens[cursor].span.join(token.span))
                .unwrap_or(self.tokens[cursor].span);
            return Err(self.error(
                DiagnosticCode::InvalidNumber,
                "a clock time requires an exact minute after `:`",
                span,
            ));
        };

        let mut words = 3;
        let mut end = self.tokens[cursor + 2].span;
        let meridiem = self
            .identifier_at_absolute(cursor + words)
            .and_then(|value| {
                if value.eq_ignore_ascii_case("am") {
                    Some(false)
                } else if value.eq_ignore_ascii_case("pm") {
                    Some(true)
                } else {
                    None
                }
            });
        if meridiem.is_some() {
            end = self.tokens[cursor + words].span;
            words += 1;
        }

        let hour = match meridiem {
            Some(is_pm) if (1..=12).contains(&hour) => {
                if is_pm {
                    if hour == 12 { 12 } else { hour + 12 }
                } else if hour == 12 {
                    0
                } else {
                    hour
                }
            }
            Some(_) => {
                return Err(self.error(
                    DiagnosticCode::InvalidNumber,
                    "12-hour clock times must use an hour from 1 through 12",
                    self.tokens[cursor].span,
                ));
            }
            None if (0..=23).contains(&hour) => hour,
            None => {
                return Err(self.error(
                    DiagnosticCode::InvalidNumber,
                    "24-hour clock times must use an hour from 0 through 23",
                    self.tokens[cursor].span,
                ));
            }
        };
        if !(0..=59).contains(&minute) {
            return Err(self.error(
                DiagnosticCode::InvalidNumber,
                "clock minutes must be from 0 through 59",
                self.tokens[cursor + 2].span,
            ));
        }

        Ok(Some((
            words,
            ClockTimeLiteral {
                hour: hour as i8,
                minute: minute as i8,
            },
            self.tokens[cursor].span.join(end),
        )))
    }

    /// Return a strict English date literal beginning with a numeric day and
    /// a documented month name. The ordinal suffix is optional, but when it
    /// is present it must match the numeric day (`1st`, `2nd`, `3rd`, `4th`).
    fn civil_date_at(
        &self,
        cursor: usize,
    ) -> Result<Option<(usize, CivilDateLiteral, Span)>, Diagnostic> {
        let Some(day) = self.integer_token_at(cursor) else {
            return Ok(None);
        };
        let mut words = 1;
        if let Some(suffix) = self.identifier_at_absolute(cursor + words)
            && is_ordinal_suffix(suffix)
        {
            if !ordinal_suffix_matches(day, suffix) {
                return Err(self.error(
                    DiagnosticCode::InvalidNumber,
                    "the day ordinal suffix does not match its number",
                    self.tokens[cursor]
                        .span
                        .join(self.tokens[cursor + words].span),
                ));
            }
            words += 1;
        }
        let Some(month_name) = self.identifier_at_absolute(cursor + words) else {
            return Ok(None);
        };
        let Some(month) = english_month(month_name) else {
            return Ok(None);
        };
        let mut end = self.tokens[cursor + words].span;
        words += 1;

        let year = if let Some(year) = self.integer_token_at(cursor + words) {
            let span = self.tokens[cursor + words].span;
            let year = i16::try_from(year).map_err(|_| {
                self.error(
                    DiagnosticCode::InvalidNumber,
                    "date years must fit in the supported calendar range",
                    span,
                )
            })?;
            end = span;
            words += 1;
            Some(year)
        } else {
            None
        };

        if !(1..=31).contains(&day) {
            return Err(self.error(
                DiagnosticCode::InvalidNumber,
                "calendar days must be from 1 through 31",
                self.tokens[cursor].span,
            ));
        }
        Ok(Some((
            words,
            CivilDateLiteral {
                day: day as i8,
                month,
                year,
            },
            self.tokens[cursor].span.join(end),
        )))
    }

    fn identifier_at_absolute(&self, cursor: usize) -> Option<&str> {
        match &self.tokens.get(cursor)?.kind {
            TokenKind::Identifier(identifier) => Some(identifier),
            _ => None,
        }
    }

    fn integer_token_at(&self, cursor: usize) -> Option<i32> {
        let TokenKind::Number(raw) = &self.tokens.get(cursor)?.kind else {
            return None;
        };
        if !is_ascii_integer(raw) {
            return None;
        }
        raw.replace('_', "").parse::<i32>().ok()
    }

    fn numeric_display_target_at(&self, offset: usize) -> Option<NumericDisplay> {
        self.identifier_at(offset).and_then(numeric_display_target)
    }

    /// Return a bounded place-or-zone phrase beginning at `cursor`. Friendly
    /// aliases are matched by their documented words; a canonical IANA path
    /// is accepted only when it is exact. When a temporal expression already
    /// precedes `in`, an unknown phrase is retained so evaluation can return a
    /// structured `unknown_time_zone` or `ambiguous_time_zone` diagnostic.
    fn time_zone_target_at(
        &self,
        cursor: usize,
        allow_unknown: bool,
    ) -> Option<(usize, String, Span)> {
        self.iana_time_zone_at(cursor, allow_unknown)
            .or_else(|| self.place_alias_at(cursor))
            .or_else(|| {
                allow_unknown
                    .then(|| self.unknown_place_phrase_at(cursor))
                    .flatten()
            })
    }

    fn iana_time_zone_at(
        &self,
        cursor: usize,
        allow_unknown: bool,
    ) -> Option<(usize, String, Span)> {
        const MAX_IANA_SEGMENTS: usize = 4;
        let TokenKind::Identifier(first) = &self.tokens.get(cursor)?.kind else {
            return None;
        };
        let mut segments = vec![first.clone()];
        let mut end = self.tokens[cursor].span;
        let mut consumed = 1;
        while segments.len() < MAX_IANA_SEGMENTS
            && matches!(
                self.tokens.get(cursor + consumed).map(|token| &token.kind),
                Some(TokenKind::Operator(Operator::Div))
            )
            && matches!(
                self.tokens
                    .get(cursor + consumed + 1)
                    .map(|token| &token.kind),
                Some(TokenKind::Identifier(_))
            )
        {
            let TokenKind::Identifier(segment) = &self.tokens[cursor + consumed + 1].kind else {
                unreachable!("checked identifier token")
            };
            segments.push(segment.clone());
            end = self.tokens[cursor + consumed + 1].span;
            consumed += 2;
        }
        if segments.len() < 2 {
            return None;
        }
        let candidate = segments.join("/");
        if crate::resolve_place(&candidate).is_ok()
            || (allow_unknown
                && matches!(
                    segments.first().map(String::as_str),
                    Some(
                        "Africa"
                            | "America"
                            | "Antarctica"
                            | "Arctic"
                            | "Asia"
                            | "Atlantic"
                            | "Australia"
                            | "Etc"
                            | "Europe"
                            | "Indian"
                            | "Pacific"
                            | "US"
                    )
                ))
        {
            Some((consumed, candidate, self.tokens[cursor].span.join(end)))
        } else {
            None
        }
    }

    fn place_alias_at(&self, cursor: usize) -> Option<(usize, String, Span)> {
        const MAX_PLACE_WORDS: usize = 4;
        let mut words = Vec::with_capacity(MAX_PLACE_WORDS);
        for offset in 0..MAX_PLACE_WORDS {
            let token = self.tokens.get(cursor + offset)?;
            let TokenKind::Identifier(word) = &token.kind else {
                break;
            };
            words.push(word.as_str());
        }

        // Try the longest phrase first. This preserves existing multiword
        // aliases while allowing the resolver to recognize unique names
        // derived directly from the bundled TZDB, such as `Shanghai` and
        // `Buenos Aires`, without embedding a second city catalog.
        for word_count in (1..=words.len()).rev() {
            let candidate = words[..word_count].join(" ");
            if crate::resolve_place(&candidate).is_ok() {
                let end = self.tokens.get(cursor + word_count - 1)?.span;
                return Some((word_count, candidate, self.tokens[cursor].span.join(end)));
            }
        }
        None
    }

    fn unknown_place_phrase_at(&self, cursor: usize) -> Option<(usize, String, Span)> {
        const MAX_PLACE_WORDS: usize = 4;
        let mut words = Vec::with_capacity(MAX_PLACE_WORDS);
        let mut end = None;
        for offset in 0..MAX_PLACE_WORDS {
            let token = self.tokens.get(cursor + offset)?;
            let TokenKind::Identifier(word) = &token.kind else {
                break;
            };
            words.push(word.clone());
            end = Some(token.span);
        }
        let end = end?;
        Some((
            words.len(),
            words.join(" "),
            self.tokens[cursor].span.join(end),
        ))
    }

    fn parse_call(&mut self, function: Function, start: Span) -> Result<Expr, Diagnostic> {
        debug_assert!(matches!(self.peek().kind, TokenKind::LeftParen));
        self.advance();
        self.text_argument_depth += 1;
        let arguments = self.parse_call_arguments();
        self.text_argument_depth -= 1;
        let arguments = arguments?;
        let closing = self.advance();
        if !matches!(closing.kind, TokenKind::RightParen) {
            return Err(self.error(
                DiagnosticCode::ExpectedClosingParenthesis,
                "expected a closing parenthesis after function arguments",
                closing.span,
            ));
        }
        self.make_function_call(function, arguments, start.join(closing.span))
    }

    /// In normal calculator grammar a postfix unit has higher precedence than
    /// division, so `10 / 2 deg` deliberately means `10 / (2 deg)`. Inside a
    /// parenthesized direct-trig call, however, a final unit is much more
    /// naturally read as the angle unit for the complete calculation:
    /// `cosec(10 / 2 deg)` means `cosec((10 / 2) deg)`.
    ///
    /// This is intentionally narrow: it only affects a one-argument direct
    /// trig call, only lifts an immediate trailing postfix unit, and refuses
    /// to rewrite expressions that already contain a unit. Explicit grouping
    /// remains available whenever ordinary precedence is intended.
    fn normalize_trailing_trig_unit_argument(
        &self,
        function: Function,
        arguments: Vec<Expr>,
    ) -> Vec<Expr> {
        if !matches!(
            function,
            Function::Sin
                | Function::Cos
                | Function::Tan
                | Function::Sec
                | Function::Csc
                | Function::Cot
        ) || arguments.len() != 1
        {
            return arguments;
        }

        let argument = arguments.into_iter().next().expect("checked length");
        let ExprKind::Binary {
            operator,
            left,
            right,
        } = &argument.kind
        else {
            return vec![argument];
        };
        let ExprKind::Unit { value, unit } = &right.kind else {
            return vec![argument];
        };
        if left.contains_unit() || value.contains_unit() {
            return vec![argument];
        }

        let normalized_value = Expr {
            kind: ExprKind::Binary {
                operator: *operator,
                left: left.clone(),
                right: value.clone(),
            },
            span: left.span.join(value.span),
        };
        vec![Expr {
            kind: ExprKind::Unit {
                value: Box::new(normalized_value),
                unit: unit.clone(),
            },
            span: argument.span,
        }]
    }

    fn parse_call_arguments(&mut self) -> Result<Vec<Expr>, Diagnostic> {
        let mut arguments = Vec::new();
        if !matches!(self.peek().kind, TokenKind::RightParen) {
            loop {
                arguments.push(self.parse_expression(0)?);
                if matches!(self.peek().kind, TokenKind::Comma) {
                    self.advance();
                    continue;
                }
                break;
            }
        }
        Ok(arguments)
    }

    /// Parse an unparenthesized one-argument compatibility function. The
    /// higher binding power keeps `sin 45 ^ 2` equivalent to `(sin 45) ^ 2`,
    /// while postfix units and percentages remain part of its argument.
    fn parse_prefix_call(&mut self, function: Function, start: Span) -> Result<Expr, Diagnostic> {
        let argument = self.parse_expression(70)?;
        let span = start.join(argument.span);
        self.make_function_call(function, vec![argument], span)
    }

    /// Construct a function call through the shared direct-trigonometry
    /// compatibility path. Natural `… of …` calls deliberately use this too,
    /// so their behavior remains identical to an equivalent strict call.
    fn make_function_call(
        &mut self,
        function: Function,
        arguments: Vec<Expr>,
        span: Span,
    ) -> Result<Expr, Diagnostic> {
        let arguments = self.normalize_trailing_trig_unit_argument(function, arguments);
        self.make(
            ExprKind::Call {
                function,
                arguments,
            },
            span,
        )
    }

    /// Numi's `log 2 (10)` and `root 2 (8)` forms place the base/degree
    /// before an explicitly parenthesized value. We only claim this shape
    /// when the parenthesized value is present, leaving a bare `log` or
    /// `root` available as a normal binding.
    fn try_parse_base_prefixed_call(
        &mut self,
        function: Function,
        start: Span,
    ) -> Result<Option<Expr>, Diagnostic> {
        if !matches!(function, Function::Log | Function::Root)
            || !starts_numeric_prefix_argument(&self.peek().kind)
        {
            return Ok(None);
        }

        let checkpoint = (self.cursor, self.nodes, self.depth);
        let base_or_degree = match self.parse_expression(51) {
            Ok(value) => value,
            Err(error) => {
                self.cursor = checkpoint.0;
                self.nodes = checkpoint.1;
                self.depth = checkpoint.2;
                return Err(error);
            }
        };
        if !matches!(self.peek().kind, TokenKind::LeftParen) {
            self.cursor = checkpoint.0;
            self.nodes = checkpoint.1;
            self.depth = checkpoint.2;
            return Ok(None);
        }

        self.advance();
        let value = self.parse_expression(0)?;
        let closing = self.advance();
        if !matches!(closing.kind, TokenKind::RightParen) {
            return Err(self.error(
                DiagnosticCode::ExpectedClosingParenthesis,
                "expected a closing parenthesis after prefix function value",
                closing.span,
            ));
        }
        let arguments = match function {
            Function::Log | Function::Root => vec![value, base_or_degree],
            _ => unreachable!("guarded above"),
        };
        self.make(
            ExprKind::Call {
                function,
                arguments,
            },
            start.join(closing.span),
        )
        .map(Some)
    }

    fn parse_unit_target(&mut self) -> Result<UnitExpr, Diagnostic> {
        if !self.can_start_unit_factor_at(self.cursor) {
            let token = self.peek();
            if let TokenKind::Identifier(unit) = &token.kind {
                return Err(self.error(
                    DiagnosticCode::UnknownUnit,
                    format!("unknown unit `{unit}`"),
                    token.span,
                ));
            }
            return Err(self.error(
                DiagnosticCode::ExpectedUnit,
                "expected a unit after conversion operator",
                token.span,
            ));
        }
        self.parse_unit_expression()
    }

    fn parse_unit_expression(&mut self) -> Result<UnitExpr, Diagnostic> {
        self.depth += 1;
        if self.depth > MAX_PARSE_DEPTH {
            self.depth -= 1;
            return Err(self.error(
                DiagnosticCode::ResourceLimit,
                "unit-expression nesting exceeds 64 levels",
                self.peek().span,
            ));
        }
        let result = self.parse_unit_expression_inner();
        self.depth -= 1;
        result
    }

    fn parse_unit_expression_inner(&mut self) -> Result<UnitExpr, Diagnostic> {
        let mut left = self.parse_unit_factor()?;

        loop {
            let operation = match &self.peek().kind {
                TokenKind::Identifier(name) if self.can_start_unit_factor_at(self.cursor) => {
                    Some((UnitBinaryOperator::Product, false))
                }
                TokenKind::Operator(Operator::Mul)
                    if self.can_start_unit_factor_at(self.cursor + 1) =>
                {
                    Some((UnitBinaryOperator::Product, true))
                }
                TokenKind::Operator(Operator::Div)
                    if self.can_start_unit_factor_at(self.cursor + 1) =>
                {
                    Some((UnitBinaryOperator::Quotient, true))
                }
                _ => None,
            };

            let Some((operation, consume_operator)) = operation else {
                break;
            };
            if consume_operator {
                self.advance();
            }
            let right = self.parse_unit_factor()?;
            let span = left.span().join(right.span());
            left = match operation {
                UnitBinaryOperator::Product => self.make_unit(
                    UnitExpr::Product {
                        left: Box::new(left),
                        right: Box::new(right),
                        span,
                    },
                    span,
                )?,
                UnitBinaryOperator::Quotient => self.make_unit(
                    UnitExpr::Quotient {
                        left: Box::new(left),
                        right: Box::new(right),
                        span,
                    },
                    span,
                )?,
            };
        }

        Ok(left)
    }

    fn parse_unit_factor(&mut self) -> Result<UnitExpr, Diagnostic> {
        let mut unit = if let Some((word_count, spelling, span)) = self.unit_phrase_at(self.cursor)
        {
            for _ in 0..word_count {
                self.advance();
            }
            self.make_unit(UnitExpr::Atom { spelling, span }, span)?
        } else {
            let token = self.advance();
            match token.kind {
                TokenKind::Identifier(spelling) => {
                    if let Some(exponent) = unit_power_prefix(&spelling) {
                        if !self.can_start_plain_unit_factor_at(self.cursor) {
                            return Err(self.error(
                                DiagnosticCode::ExpectedUnit,
                                "expected a unit after square or cubic prefix",
                                self.peek().span,
                            ));
                        }
                        let base = self.parse_unit_factor()?;
                        let span = token.span.join(base.span());
                        self.make_unit(
                            UnitExpr::Power {
                                base: Box::new(base),
                                exponent,
                                span,
                            },
                            span,
                        )?
                    } else if !is_conversion_keyword(&spelling)
                        && self.can_parse_unit_atom(&spelling)
                    {
                        self.make_unit(
                            UnitExpr::Atom {
                                spelling,
                                span: token.span,
                            },
                            token.span,
                        )?
                    } else if let Some((exponent, marker_len, base_spelling)) =
                        attached_unit_power_prefix(&spelling)
                    {
                        if !self.can_parse_unit_atom(base_spelling) {
                            return Err(self.error(
                                DiagnosticCode::UnknownUnit,
                                format!("unknown unit `{spelling}`"),
                                token.span,
                            ));
                        }
                        let base_span = Span::new(token.span.start + marker_len, token.span.end);
                        let base = self.make_unit(
                            UnitExpr::Atom {
                                spelling: base_spelling.to_owned(),
                                span: base_span,
                            },
                            base_span,
                        )?;
                        self.make_unit(
                            UnitExpr::Power {
                                base: Box::new(base),
                                exponent,
                                span: token.span,
                            },
                            token.span,
                        )?
                    } else if let Some((exponent, suffix_len, base_spelling)) =
                        attached_unit_power_suffix(&spelling)
                    {
                        if !self.can_parse_unit_atom(base_spelling) {
                            return Err(self.error(
                                DiagnosticCode::UnknownUnit,
                                format!("unknown unit `{spelling}`"),
                                token.span,
                            ));
                        }
                        let base_span = Span::new(token.span.start, token.span.end - suffix_len);
                        let base = self.make_unit(
                            UnitExpr::Atom {
                                spelling: base_spelling.to_owned(),
                                span: base_span,
                            },
                            base_span,
                        )?;
                        self.make_unit(
                            UnitExpr::Power {
                                base: Box::new(base),
                                exponent,
                                span: token.span,
                            },
                            token.span,
                        )?
                    } else {
                        return Err(self.error(
                            DiagnosticCode::UnknownUnit,
                            format!("unknown unit `{spelling}`"),
                            token.span,
                        ));
                    }
                }
                TokenKind::LeftParen => {
                    let expression = self.parse_unit_expression()?;
                    let closing = self.advance();
                    if !matches!(closing.kind, TokenKind::RightParen) {
                        return Err(self.error(
                            DiagnosticCode::ExpectedClosingParenthesis,
                            "expected a closing parenthesis in unit expression",
                            closing.span,
                        ));
                    }
                    let span = token.span.join(closing.span);
                    self.make_unit(
                        UnitExpr::Group {
                            expression: Box::new(expression),
                            span,
                        },
                        span,
                    )?
                }
                _ => {
                    return Err(self.error(
                        DiagnosticCode::ExpectedUnit,
                        "expected a unit",
                        token.span,
                    ));
                }
            }
        };

        loop {
            if matches!(self.peek().kind, TokenKind::Operator(Operator::Pow))
                && self.can_parse_ascii_unit_exponent()
            {
                self.advance();
                let (exponent, exponent_span) = self.parse_ascii_unit_exponent()?;
                let span = unit.span().join(exponent_span);
                unit = self.make_unit(
                    UnitExpr::Power {
                        base: Box::new(unit),
                        exponent,
                        span,
                    },
                    span,
                )?;
                continue;
            }

            if let TokenKind::Superscript(raw) = &self.peek().kind {
                let exponent_span = self.peek().span;
                let exponent = parse_superscript_exponent(raw, exponent_span)?;
                self.advance();
                let span = unit.span().join(exponent_span);
                unit = self.make_unit(
                    UnitExpr::Power {
                        base: Box::new(unit),
                        exponent,
                        span,
                    },
                    span,
                )?;
                continue;
            }

            if let TokenKind::PostfixPower(exponent) = &self.peek().kind {
                let exponent = *exponent;
                let exponent_span = self.advance().span;
                let span = unit.span().join(exponent_span);
                unit = self.make_unit(
                    UnitExpr::Power {
                        base: Box::new(unit),
                        exponent,
                        span,
                    },
                    span,
                )?;
                continue;
            }

            break;
        }

        Ok(unit)
    }

    fn can_start_unit_factor_at(&self, cursor: usize) -> bool {
        if self.unit_phrase_at(cursor).is_some() {
            return true;
        }
        match self.tokens.get(cursor).map(|token| &token.kind) {
            Some(TokenKind::Identifier(name)) => {
                (!is_conversion_keyword(name) && self.can_parse_unit_atom(name))
                    || (unit_power_prefix(name).is_some()
                        && self.can_start_plain_unit_factor_at(cursor + 1))
                    || attached_unit_power_prefix(name)
                        .is_some_and(|(_, _, base)| self.can_parse_unit_atom(base))
                    || attached_unit_power_suffix(name)
                        .is_some_and(|(_, _, base)| self.can_parse_unit_atom(base))
            }
            Some(TokenKind::LeftParen) => self.can_start_unit_factor_at(cursor + 1),
            _ => false,
        }
    }

    fn can_start_plain_unit_factor_at(&self, cursor: usize) -> bool {
        if self.unit_phrase_at(cursor).is_some() {
            return true;
        }
        match self.tokens.get(cursor).map(|token| &token.kind) {
            Some(TokenKind::Identifier(name)) => {
                !is_conversion_keyword(name) && self.can_parse_unit_atom(name)
            }
            Some(TokenKind::LeftParen) => self.can_start_unit_factor_at(cursor + 1),
            _ => false,
        }
    }

    /// Return the longest registered multiword unit atom beginning at
    /// `cursor`. This stays intentionally narrow: it only joins adjacent
    /// identifiers while parsing a unit-only position, so ordinary variables
    /// and multiplication keep their existing meaning elsewhere.
    fn unit_phrase_at(&self, cursor: usize) -> Option<(usize, String, Span)> {
        const MAX_UNIT_PHRASE_WORDS: usize = 4;

        let mut words = Vec::with_capacity(MAX_UNIT_PHRASE_WORDS);
        let mut best = None;
        let mut span: Option<Span> = None;
        for offset in 0..MAX_UNIT_PHRASE_WORDS {
            let token = self.tokens.get(cursor + offset)?;
            let TokenKind::Identifier(word) = &token.kind else {
                break;
            };
            words.push(word.as_str());
            span = Some(match span {
                Some(current) => current.join(token.span),
                None => token.span,
            });

            if words.len() >= 2 {
                let spelling = words.join(" ");
                if self.catalog_can_resolve_atom(&spelling) {
                    best = Some((words.len(), spelling, span.expect("unit phrase span")));
                }
            }
        }
        best
    }

    fn can_parse_ascii_unit_exponent(&self) -> bool {
        let mut cursor = self.cursor + 1;
        if matches!(
            self.tokens.get(cursor).map(|token| &token.kind),
            Some(TokenKind::Operator(Operator::Add | Operator::Sub))
        ) {
            cursor += 1;
        }
        matches!(
            self.tokens.get(cursor).map(|token| &token.kind),
            Some(TokenKind::Number(raw)) if is_ascii_integer(raw)
        )
    }

    fn parse_ascii_unit_exponent(&mut self) -> Result<(i32, Span), Diagnostic> {
        let mut sign = 1_i32;
        let mut span = self.peek().span;
        if let TokenKind::Operator(Operator::Add | Operator::Sub) = self.peek().kind {
            if matches!(self.peek().kind, TokenKind::Operator(Operator::Sub)) {
                sign = -1;
            }
            span = self.advance().span;
        }

        let token = self.advance();
        let TokenKind::Number(raw) = token.kind else {
            return Err(self.error(
                DiagnosticCode::InvalidExponent,
                "unit exponents must be integers",
                token.span,
            ));
        };
        if !is_ascii_integer(&raw) {
            return Err(self.error(
                DiagnosticCode::InvalidExponent,
                "unit exponents must be integers",
                token.span,
            ));
        }
        let magnitude = raw.replace('_', "").parse::<i32>().map_err(|_| {
            self.error(
                DiagnosticCode::InvalidExponent,
                "unit exponent is outside the supported range",
                token.span,
            )
        })?;
        let exponent = magnitude.checked_mul(sign).ok_or_else(|| {
            self.error(
                DiagnosticCode::InvalidExponent,
                "unit exponent is outside the supported range",
                token.span,
            )
        })?;
        span = span.join(token.span);
        Ok((exponent, span))
    }

    fn catalog_can_resolve_atom(&self, spelling: &str) -> bool {
        self.catalog.can_resolve_atom(spelling)
    }

    /// CSS screen units are profile-backed rather than entries in the static
    /// SI catalog. They are admitted only once the parser is already reading
    /// a postfix or conversion unit expression; a standalone `px` or `em`
    /// still takes the ordinary variable path.
    fn can_parse_unit_atom(&self, spelling: &str) -> bool {
        self.catalog_can_resolve_atom(spelling) || is_css_dynamic_unit_atom(spelling)
    }

    fn make(&mut self, kind: ExprKind, span: Span) -> Result<Expr, Diagnostic> {
        self.reserve_node(span)?;
        Ok(Expr { kind, span })
    }

    fn make_unit(&mut self, unit: UnitExpr, span: Span) -> Result<UnitExpr, Diagnostic> {
        self.reserve_node(span)?;
        Ok(unit)
    }

    fn reserve_node(&mut self, span: Span) -> Result<(), Diagnostic> {
        self.nodes += 1;
        if self.nodes > MAX_AST_NODES {
            return Err(self.error(
                DiagnosticCode::ResourceLimit,
                "expressions are limited to 256 syntax nodes",
                span,
            ));
        }
        Ok(())
    }

    fn peek(&self) -> &Token {
        &self.tokens[self.cursor]
    }

    fn peek_n(&self, offset: usize) -> &Token {
        self.tokens
            .get(self.cursor + offset)
            .unwrap_or_else(|| self.tokens.last().expect("parser always has end token"))
    }

    fn advance(&mut self) -> Token {
        let token = self.peek().clone();
        if !matches!(token.kind, TokenKind::End) {
            self.cursor += 1;
        }
        token
    }

    fn error(&self, code: DiagnosticCode, message: impl Into<String>, span: Span) -> Diagnostic {
        Diagnostic::new(code, message, span)
    }
}

impl Expr {
    fn temporal_parts(&self) -> Option<(TemporalKeyword, String)> {
        match &self.kind {
            ExprKind::Temporal {
                keyword,
                binding_name,
                ..
            } => Some((*keyword, binding_name.clone())),
            _ => None,
        }
    }

    fn is_temporal_syntax(&self) -> bool {
        matches!(
            &self.kind,
            ExprKind::Temporal { .. }
                | ExprKind::TimeZone { .. }
                | ExprKind::TemporalLiteral { .. }
                | ExprKind::Call {
                    function: Function::Now
                        | Function::FromUnix
                        | Function::DateTime
                        | Function::InTimeZone,
                    ..
                }
        )
    }

    fn is_quantified(&self) -> bool {
        match &self.kind {
            ExprKind::Unit { .. } => true,
            ExprKind::Group(expression) => expression.is_quantified(),
            ExprKind::Binary {
                operator: BinaryOperator::Add,
                left,
                right,
            } => left.is_quantified() && right.is_quantified(),
            _ => false,
        }
    }

    /// Whether this expression already carries a physical unit anywhere in
    /// its syntax tree. The narrow trig-only trailing-unit normalization uses
    /// this guard to avoid changing already-explicit quantity arithmetic such
    /// as `sin(1 deg + 2 deg)`.
    fn contains_unit(&self) -> bool {
        match &self.kind {
            ExprKind::Unit { .. } | ExprKind::Convert { .. } => true,
            ExprKind::Unary { operand, .. }
            | ExprKind::Percent(operand)
            | ExprKind::Scale { value: operand, .. }
            | ExprKind::Format { value: operand, .. }
            | ExprKind::Group(operand)
            | ExprKind::TimeZone { value: operand, .. } => operand.contains_unit(),
            ExprKind::Binary { left, right, .. }
            | ExprKind::PercentRelation {
                value: left,
                base: right,
                ..
            }
            | ExprKind::PercentSolve {
                percent: left,
                result: right,
                ..
            } => left.contains_unit() || right.contains_unit(),
            ExprKind::Call { arguments, .. } | ExprKind::List(arguments) => {
                arguments.iter().any(Self::contains_unit)
            }
            ExprKind::Number(_)
            | ExprKind::Integer(_)
            | ExprKind::Text(_)
            | ExprKind::Constant(_)
            | ExprKind::Variable(_)
            | ExprKind::Temporal { .. }
            | ExprKind::TemporalLiteral { .. } => false,
        }
    }
}

fn english_month(identifier: &str) -> Option<i8> {
    match identifier.to_ascii_lowercase().as_str() {
        "jan" | "january" => Some(1),
        "feb" | "february" => Some(2),
        "mar" | "march" => Some(3),
        "apr" | "april" => Some(4),
        "may" => Some(5),
        "jun" | "june" => Some(6),
        "jul" | "july" => Some(7),
        "aug" | "august" => Some(8),
        "sep" | "sept" | "september" => Some(9),
        "oct" | "october" => Some(10),
        "nov" | "november" => Some(11),
        "dec" | "december" => Some(12),
        _ => None,
    }
}

fn is_ordinal_suffix(identifier: &str) -> bool {
    matches!(
        identifier.to_ascii_lowercase().as_str(),
        "st" | "nd" | "rd" | "th"
    )
}

fn ordinal_suffix_matches(day: i32, suffix: &str) -> bool {
    let expected = if (11..=13).contains(&(day % 100)) {
        "th"
    } else {
        match day % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        }
    };
    suffix.eq_ignore_ascii_case(expected)
}

#[derive(Clone, Copy)]
enum UnitBinaryOperator {
    Product,
    Quotient,
}

fn is_conversion_keyword(identifier: &str) -> bool {
    matches!(
        identifier.to_ascii_lowercase().as_str(),
        "in" | "into" | "to" | "as"
    )
}

fn is_ascii_integer(raw: &str) -> bool {
    !raw.is_empty()
        && raw
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'_')
}

fn parse_superscript_exponent(raw: &str, span: Span) -> Result<i32, Diagnostic> {
    let mut characters = raw.chars();
    let mut sign = 1_i32;
    let mut saw_digit = false;
    let mut magnitude = 0_i32;

    if let Some(character) = characters.clone().next() {
        match character {
            '⁺' => {
                characters.next();
            }
            '⁻' => {
                sign = -1;
                characters.next();
            }
            _ => {}
        }
    }

    for character in characters {
        let digit = match character {
            '⁰' => 0,
            '¹' => 1,
            '²' => 2,
            '³' => 3,
            '⁴' => 4,
            '⁵' => 5,
            '⁶' => 6,
            '⁷' => 7,
            '⁸' => 8,
            '⁹' => 9,
            _ => {
                return Err(Diagnostic::new(
                    DiagnosticCode::InvalidExponent,
                    "unit exponents must contain only a leading sign and superscript digits",
                    span,
                ));
            }
        };
        saw_digit = true;
        magnitude = magnitude
            .checked_mul(10)
            .and_then(|value| value.checked_add(digit))
            .ok_or_else(|| {
                Diagnostic::new(
                    DiagnosticCode::InvalidExponent,
                    "unit exponent is outside the supported range",
                    span,
                )
            })?;
    }

    if !saw_digit {
        return Err(Diagnostic::new(
            DiagnosticCode::InvalidExponent,
            "unit exponents must contain at least one digit",
            span,
        ));
    }
    magnitude.checked_mul(sign).ok_or_else(|| {
        Diagnostic::new(
            DiagnosticCode::InvalidExponent,
            "unit exponent is outside the supported range",
            span,
        )
    })
}

enum NumberLiteral {
    Integer(BigInt),
    Decimal(Decimal),
}

fn parse_number_literal(raw: &str, span: Span) -> Result<NumberLiteral, Diagnostic> {
    let raw = raw.replace('_', "");
    if let Some((radix, digits)) = raw
        .strip_prefix("0b")
        .or_else(|| raw.strip_prefix("0B"))
        .map(|digits| (2, digits))
        .or_else(|| {
            raw.strip_prefix("0o")
                .or_else(|| raw.strip_prefix("0O"))
                .map(|digits| (8, digits))
        })
        .or_else(|| {
            raw.strip_prefix("0x")
                .or_else(|| raw.strip_prefix("0X"))
                .map(|digits| (16, digits))
        })
    {
        return BigInt::parse_bytes(digits.as_bytes(), radix)
            .map(NumberLiteral::Integer)
            .ok_or_else(|| {
                Diagnostic::new(DiagnosticCode::InvalidNumber, "invalid base literal", span)
            });
    }

    if raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return BigInt::parse_bytes(raw.as_bytes(), 10)
            .map(NumberLiteral::Integer)
            .ok_or_else(|| {
                Diagnostic::new(
                    DiagnosticCode::InvalidNumber,
                    "invalid decimal literal",
                    span,
                )
            });
    }

    Decimal::parse(&raw)
        .map(NumberLiteral::Decimal)
        .map_err(|_| {
            Diagnostic::new(
                DiagnosticCode::InvalidNumber,
                "invalid decimal literal",
                span,
            )
        })
}

fn infix_binding_power(operator: Operator) -> (u8, u8, BinaryOperator) {
    match operator {
        Operator::Add => (40, 41, BinaryOperator::Add),
        Operator::Sub => (40, 41, BinaryOperator::Sub),
        Operator::Mul => (50, 51, BinaryOperator::Mul),
        Operator::Div => (50, 51, BinaryOperator::Div),
        Operator::Mod => (50, 51, BinaryOperator::Mod),
        Operator::Pow => (60, 60, BinaryOperator::Pow),
        Operator::ShiftLeft => (35, 36, BinaryOperator::ShiftLeft),
        Operator::ShiftRight => (35, 36, BinaryOperator::ShiftRight),
        Operator::BitAnd => (30, 31, BinaryOperator::BitAnd),
        Operator::BitXor => (25, 26, BinaryOperator::BitXor),
        Operator::BitOr => (20, 21, BinaryOperator::BitOr),
    }
}

fn numeric_display_target(identifier: &str) -> Option<NumericDisplay> {
    match identifier.to_ascii_lowercase().as_str() {
        "bin" => Some(NumericDisplay::Binary),
        "oct" => Some(NumericDisplay::Octal),
        "dec" => Some(NumericDisplay::Decimal),
        "hex" => Some(NumericDisplay::Hexadecimal),
        "sci" => Some(NumericDisplay::Scientific),
        _ => None,
    }
}

fn scale_suffix(identifier: &str) -> Option<Scale> {
    match identifier {
        "k" => Some(Scale::Thousand),
        "M" => Some(Scale::Million),
        _ if identifier.eq_ignore_ascii_case("thousand") => Some(Scale::Thousand),
        _ if identifier.eq_ignore_ascii_case("million") => Some(Scale::Million),
        _ if identifier.eq_ignore_ascii_case("billion") => Some(Scale::Billion),
        _ => None,
    }
}

/// These units are resolved from the request/notebook CSS profile rather
/// than the immutable SI catalog. CSS spelling is intentionally exact and
/// lower-case, matching the standard unit notation.
fn is_css_dynamic_unit_atom(identifier: &str) -> bool {
    matches!(identifier, "px" | "em")
}

/// Contextual unit-only shorthands. These words intentionally stay ordinary
/// identifiers everywhere outside `parse_unit_factor`.
fn unit_power_prefix(identifier: &str) -> Option<i32> {
    match identifier {
        "sq" | "square" => Some(2),
        "cu" | "cubic" | "cb" => Some(3),
        _ => None,
    }
}

/// Compact forms such as `cbm` and `sqcm`. The marker is ASCII, so its byte
/// length can safely derive the source span of the retained unit atom.
fn attached_unit_power_prefix(identifier: &str) -> Option<(i32, usize, &str)> {
    for (marker, exponent) in [("square", 2), ("cubic", 3), ("sq", 2), ("cu", 3), ("cb", 3)] {
        if let Some(base) = identifier.strip_prefix(marker)
            && !base.is_empty()
        {
            return Some((exponent, marker.len(), base));
        }
    }
    None
}

/// Compact unit-only suffixes such as `m2`, `ft2`, and `km3`. The suffix is
/// ASCII, so subtracting its byte width keeps the base-unit source span exact.
/// Exact catalog symbols retain precedence over this convenience grammar.
fn attached_unit_power_suffix(identifier: &str) -> Option<(i32, usize, &str)> {
    for (suffix, exponent) in [("2", 2), ("3", 3)] {
        if let Some(base) = identifier.strip_suffix(suffix)
            && !base.is_empty()
        {
            return Some((exponent, suffix.len(), base));
        }
    }
    None
}

fn percentage_word(identifier: &str) -> Option<BinaryOperator> {
    match percent_mode(identifier)? {
        PercentMode::Of => Some(BinaryOperator::PercentOf),
        PercentMode::On => Some(BinaryOperator::PercentOn),
        PercentMode::Off => Some(BinaryOperator::PercentOff),
    }
}

fn percent_mode(identifier: &str) -> Option<PercentMode> {
    match identifier.to_ascii_lowercase().as_str() {
        "of" => Some(PercentMode::Of),
        "on" => Some(PercentMode::On),
        "off" => Some(PercentMode::Off),
        _ => None,
    }
}

fn is_reserved_assignment_name(name: &str) -> bool {
    matches!(name, "prev" | "ans" | "_")
}

/// Prefix-style `sqrt` is a long-standing compatibility form and accepts an
/// identifier operand as well as a literal. In particular, `sqrt + 1` still
/// keeps `sqrt` available as a normal variable followed by addition; signed
/// roots use the canonical `sqrt(-1)` call form instead.
fn starts_legacy_sqrt_argument(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Number(_) | TokenKind::Identifier(_) | TokenKind::LeftParen
    )
}

/// New prefix compatibility forms only claim a visibly numeric operand. This
/// keeps expressions such as `sin m` available for a user binding named
/// `sin` with a metre unit, while accepting calculator-friendly `sin 45 deg`
/// and `sin pi`.
fn starts_numeric_prefix_argument(kind: &TokenKind) -> bool {
    matches!(kind, TokenKind::Number(_) | TokenKind::LeftParen)
        || matches!(kind, TokenKind::Identifier(name) if matches!(name.to_ascii_lowercase().as_str(), "pi" | "e"))
}

fn supports_numeric_prefix_call(function: Function) -> bool {
    matches!(
        function,
        Function::Abs
            | Function::Floor
            | Function::Ceil
            | Function::Round
            | Function::Sqrt
            | Function::Cbrt
            | Function::Factorial
            | Function::Ln
            | Function::Log
            | Function::Log10
            | Function::Log2
            | Function::Exp
            | Function::Exp2
            | Function::Exp10
            | Function::Sin
            | Function::Cos
            | Function::Tan
            | Function::Sec
            | Function::Csc
            | Function::Cot
            | Function::Asin
            | Function::Acos
            | Function::Atan
            | Function::Sinh
            | Function::Cosh
            | Function::Tanh
            | Function::Nepers
            | Function::Bels
            | Function::Decibels
            | Function::AmplitudeRatio
            | Function::PowerRatio
    )
}

/// Function identifiers that may form the exact English `name of value`
/// grammar at any expression position. Functions with non-unary or otherwise
/// ambiguous natural forms (`log`, `pow`, `root`, `min`, and `max`) are kept
/// out of this list; their explicit syntax continues to be required.
fn supports_natural_of_phrase(function: Function) -> bool {
    matches!(
        function,
        Function::Abs
            | Function::Floor
            | Function::Ceil
            | Function::Round
            | Function::Sqrt
            | Function::Cbrt
            | Function::Factorial
            | Function::Ln
            | Function::Log10
            | Function::Log2
            | Function::Exp
            | Function::Exp2
            | Function::Exp10
            | Function::Sin
            | Function::Cos
            | Function::Tan
            | Function::Sec
            | Function::Csc
            | Function::Cot
            | Function::Asin
            | Function::Acos
            | Function::Atan
            | Function::Sinh
            | Function::Cosh
            | Function::Tanh
            | Function::Nepers
            | Function::Bels
            | Function::Decibels
            | Function::AmplitudeRatio
            | Function::PowerRatio
    )
}

#[cfg(test)]
mod tests {
    use num_bigint::BigInt;

    use crate::{DiagnosticCode, NumericDisplay, UnitCatalog, lexer::lex};

    use super::{
        BinaryOperator, CivilDateLiteral, ClockTimeLiteral, Expr, ExprKind, Function, MathConstant,
        PercentMode, Program, Scale, Statement, TemporalKeyword, UnaryOperator, UnitExpr, parse,
    };

    fn only_statement(program: Program) -> Statement {
        assert_eq!(program.statements.len(), 1);
        program
            .statements
            .into_iter()
            .next()
            .expect("program has one statement")
    }

    fn only_expression(program: Program) -> Expr {
        only_statement(program).expression
    }

    #[test]
    fn parses_right_associative_power_and_label() {
        let program = parse(lex("answer: 2 ^ 3 ^ 2").unwrap(), &UnitCatalog::standard()).unwrap();
        let statement = only_statement(program);
        assert_eq!(statement.label.unwrap().0, "answer");
        assert!(matches!(statement.expression.kind, ExprKind::Binary { .. }));
    }

    #[test]
    fn parses_mixed_units_as_addition() {
        let program = parse(lex("1 m 20 cm").unwrap(), &UnitCatalog::standard()).unwrap();
        assert!(matches!(
            only_expression(program).kind,
            ExprKind::Binary { .. }
        ));
    }

    #[test]
    fn parses_compound_postfix_and_conversion_units() {
        let program = parse(lex("1 m/s in km/h").unwrap(), &UnitCatalog::standard()).unwrap();
        let ExprKind::Convert { value, unit } = only_expression(program).kind else {
            panic!("expected a conversion expression");
        };
        assert!(matches!(
            unit,
            UnitExpr::Quotient { left, right, .. }
                if matches!(left.as_ref(), UnitExpr::Atom { spelling, .. } if spelling == "km")
                    && matches!(right.as_ref(), UnitExpr::Atom { spelling, .. } if spelling == "h")
        ));
        assert!(matches!(
            value.kind,
            ExprKind::Unit {
                unit: UnitExpr::Quotient { .. },
                ..
            }
        ));
    }

    #[test]
    fn parses_implicit_compound_unit_conversion() {
        let program = parse(lex("m/s to km/h").unwrap(), &UnitCatalog::standard()).unwrap();
        let ExprKind::Convert { value, unit } = only_expression(program).kind else {
            panic!("expected an implicit unit conversion");
        };
        assert!(matches!(
            unit,
            UnitExpr::Quotient { left, right, .. }
                if matches!(left.as_ref(), UnitExpr::Atom { spelling, .. } if spelling == "km")
                    && matches!(right.as_ref(), UnitExpr::Atom { spelling, .. } if spelling == "h")
        ));
        assert!(matches!(
            &value.kind,
            ExprKind::Unit {
                value,
                unit: UnitExpr::Quotient { .. },
            } if matches!(&value.kind, ExprKind::Number(_))
        ));
    }

    #[test]
    fn parses_multiword_fluid_ounce_unit_aliases() {
        let catalog = UnitCatalog::standard();
        for (source, expected_source_unit) in [
            ("1 fl oz to mL", "fl oz"),
            ("1 fluid ounce to mL", "fluid ounce"),
            ("1 fluid ounces to mL", "fluid ounces"),
            ("1 imp fl oz to mL", "imp fl oz"),
            ("1 imperial fluid ounces to mL", "imperial fluid ounces"),
        ] {
            let expression = only_expression(parse(lex(source).unwrap(), &catalog).unwrap());
            let ExprKind::Convert { value, unit } = expression.kind else {
                panic!("expected conversion for `{source}`");
            };
            assert!(matches!(
                unit,
                UnitExpr::Atom { spelling, .. } if spelling == "mL"
            ));
            assert!(matches!(
                value.kind,
                ExprKind::Unit {
                    unit: UnitExpr::Atom { spelling, .. },
                    ..
                } if spelling == expected_source_unit
            ));
        }
    }

    #[test]
    fn parses_implicit_logarithmic_unit_conversion() {
        let program = parse(lex("dB to megabel").unwrap(), &UnitCatalog::standard()).unwrap();
        let ExprKind::Convert { value, unit } = only_expression(program).kind else {
            panic!("expected an implicit unit conversion");
        };
        assert!(matches!(
            unit,
            UnitExpr::Atom { spelling, .. } if spelling == "megabel"
        ));
        assert!(matches!(
            &value.kind,
            ExprKind::Unit {
                value,
                unit: UnitExpr::Atom { spelling, .. },
            } if spelling == "dB" && matches!(&value.kind, ExprKind::Number(_))
        ));
    }

    #[test]
    fn preserves_variable_meaning_outside_implicit_unit_conversion() {
        let catalog = UnitCatalog::standard();

        let variable = parse(lex("m").unwrap(), &catalog).unwrap();
        assert!(matches!(
            only_expression(variable).kind,
            ExprKind::Variable(name) if name == "m"
        ));

        let parenthesized = parse(lex("(m) to cm").unwrap(), &catalog).unwrap();
        assert!(matches!(
            only_expression(parenthesized).kind,
            ExprKind::Convert { value, .. }
                if matches!(&value.kind, ExprKind::Group(grouped)
                    if matches!(&grouped.kind, ExprKind::Variable(name) if name == "m"))
        ));
    }

    #[test]
    fn parses_grouped_ascii_and_unicode_unit_exponents() {
        let program = parse(lex("1 m²/(s^-2)").unwrap(), &UnitCatalog::standard()).unwrap();
        let ExprKind::Unit { unit, .. } = only_expression(program).kind else {
            panic!("expected a unit expression");
        };
        let UnitExpr::Quotient { left, right, .. } = unit else {
            panic!("expected a quotient unit");
        };
        assert!(matches!(*left, UnitExpr::Power { exponent: 2, .. }));
        assert!(matches!(
            *right,
            UnitExpr::Group { expression, .. }
                if matches!(*expression, UnitExpr::Power { exponent: -2, .. })
        ));
    }

    #[test]
    fn parses_percentage_relation_before_as_conversion() {
        for (source, expected_mode) in [
            ("40 AS A % OF 50", PercentMode::Of),
            ("40 AS A % ON 50", PercentMode::On),
            ("40 AS A % OFF 50", PercentMode::Off),
        ] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(matches!(
                expression.kind,
                ExprKind::PercentRelation {
                    mode,
                    value,
                    base,
                } if mode == expected_mode
                    && matches!(value.kind, ExprKind::Integer(_))
                    && matches!(base.kind, ExprKind::Integer(_))
            ));
        }
    }

    #[test]
    fn retains_generic_as_unit_conversion() {
        let expression =
            only_expression(parse(lex("1 m as cm").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(expression.kind, ExprKind::Convert { .. }));
    }

    #[test]
    fn parses_all_inverse_percentage_phrases() {
        for (source, expected_mode) in [
            ("5% of what is 6", PercentMode::Of),
            ("5% on what is 6", PercentMode::On),
            ("5% off what is 6", PercentMode::Off),
        ] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(matches!(
                expression.kind,
                ExprKind::PercentSolve {
                    mode,
                    percent,
                    result,
                } if mode == expected_mode
                    && matches!(percent.kind, ExprKind::Percent(_))
                    && matches!(result.kind, ExprKind::Integer(_))
            ));
        }
    }

    #[test]
    fn parses_ordered_assignments_with_newlines_and_semicolons() {
        let source =
            "\n// blank/comment lines are allowed\nv = 20\nv2: 5%;\n(v times 7 - v2)\nv + 10\n";
        let program = parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap();
        assert_eq!(program.statements.len(), 4);
        assert_eq!(program.statements[0].label.as_ref().unwrap().0, "v");
        assert_eq!(program.statements[1].label.as_ref().unwrap().0, "v2");
        assert!(program.statements[2].label.is_none());
        assert!(matches!(
            program.statements[3].expression.kind,
            ExprKind::Binary { .. }
        ));
    }

    #[test]
    fn ignores_newlines_inside_parentheses() {
        let source = "v = (\n  20 +\n  1\n)\nv";
        let program = parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap();
        assert_eq!(program.statements.len(), 2);
        assert_eq!(program.statements[0].label.as_ref().unwrap().0, "v");
        assert!(matches!(
            program.statements[0].expression.kind,
            ExprKind::Group(_)
        ));
    }

    #[test]
    fn parses_empty_nested_and_multiline_list_literals() {
        let empty = only_expression(parse(lex("[]").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(empty.kind, ExprKind::List(values) if values.is_empty()));

        let expression = only_expression(
            parse(
                lex("[\n  1,\n  [2, 3 m],\n  4\n]").unwrap(),
                &UnitCatalog::standard(),
            )
            .unwrap(),
        );
        let ExprKind::List(values) = expression.kind else {
            panic!("expected a list literal");
        };
        assert_eq!(values.len(), 3);
        assert!(matches!(&values[0].kind, ExprKind::Integer(_)));
        assert!(matches!(&values[1].kind, ExprKind::List(_)));
        assert!(matches!(&values[2].kind, ExprKind::Integer(_)));

        let program = parse(
            lex("values = [\n  1,\n  2\n]\ncount(values)").unwrap(),
            &UnitCatalog::standard(),
        )
        .unwrap();
        assert_eq!(program.statements.len(), 2);
        assert_eq!(program.statements[0].label.as_ref().unwrap().0, "values");
    }

    #[test]
    fn reports_precise_list_delimiter_errors() {
        let trailing = parse(lex("[1,]").unwrap(), &UnitCatalog::standard()).unwrap_err();
        assert_eq!(trailing.code, DiagnosticCode::ExpectedExpression);
        assert_eq!(trailing.message, "expected a list element after `,`");

        let closing = parse(lex("[1, 2)").unwrap(), &UnitCatalog::standard()).unwrap_err();
        assert_eq!(closing.code, DiagnosticCode::UnexpectedToken);
        assert_eq!(
            closing.message,
            "expected a closing `]` after list elements"
        );
    }

    #[test]
    fn rejects_semicolons_inside_parentheses() {
        let diagnostic = parse(lex("(1; 2)").unwrap(), &UnitCatalog::standard()).unwrap_err();
        assert_eq!(diagnostic.code, DiagnosticCode::ExpectedClosingParenthesis);
    }

    #[test]
    fn rejects_assigning_special_previous_result_variables() {
        for name in ["prev", "ans", "_"] {
            let diagnostic = parse(
                lex(&format!("{name} = 1")).unwrap(),
                &UnitCatalog::standard(),
            )
            .unwrap_err();
            assert_eq!(diagnostic.code, DiagnosticCode::InvalidAssignment);
        }
    }

    #[test]
    fn parses_scientific_calls_and_canonical_aliases() {
        for (source, expected) in [
            ("ln(2)", Function::Ln),
            ("log(8, 2)", Function::Log),
            ("log10(100)", Function::Log10),
            ("log2(8)", Function::Log2),
            ("exp(1)", Function::Exp),
            ("exp2(3)", Function::Exp2),
            ("exp10(2)", Function::Exp10),
            ("sqrt(9)", Function::Sqrt),
            ("cbrt(8)", Function::Cbrt),
            ("root(16, 4)", Function::Root),
            ("pow(2, 3)", Function::Pow),
            ("fact(5)", Function::Factorial),
            ("factorial(5)", Function::Factorial),
            ("sin(1)", Function::Sin),
            ("sine(1)", Function::Sin),
            ("cos(1)", Function::Cos),
            ("cosine(1)", Function::Cos),
            ("tan(1)", Function::Tan),
            ("tangent(1)", Function::Tan),
            ("sec(1)", Function::Sec),
            ("secant(1)", Function::Sec),
            ("cosec(1)", Function::Csc),
            ("csc(1)", Function::Csc),
            ("cosecant(1)", Function::Csc),
            ("cot(1)", Function::Cot),
            ("cotangent(1)", Function::Cot),
            ("asin(1)", Function::Asin),
            ("arcsin(1)", Function::Asin),
            ("arcsine(1)", Function::Asin),
            ("arccos(1)", Function::Acos),
            ("acos(1)", Function::Acos),
            ("arccosine(1)", Function::Acos),
            ("arctan(1)", Function::Atan),
            ("atan(1)", Function::Atan),
            ("arctangent(1)", Function::Atan),
            ("sinh(1)", Function::Sinh),
            ("cosh(1)", Function::Cosh),
            ("tanh(1)", Function::Tanh),
        ] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(matches!(
                expression.kind,
                ExprKind::Call { function, .. } if function == expected
            ));
        }
    }

    #[test]
    fn parses_statistics_calls_and_mean_aliases() {
        for (source, expected, arguments) in [
            ("min([1 m, 120 cm])", Function::Min, 1),
            ("max([1 m, 120 cm])", Function::Max, 1),
            ("max(3, 1, 2)", Function::Max, 3),
            ("count([1, 2, 3])", Function::Count, 1),
            ("sum([1, 2, 3])", Function::Sum, 1),
            ("mean([1, 2, 3])", Function::Mean, 1),
            ("avg([1, 2, 3])", Function::Mean, 1),
            ("average([1, 2, 3])", Function::Mean, 1),
            ("median([1, 4, 9, 16])", Function::Median, 1),
            ("mode([1, 1, 2, 2, 3])", Function::Mode, 1),
            ("variance([1, 2, 3])", Function::Variance, 1),
            ("stddev([1, 2, 3])", Function::StdDev, 1),
            ("sample_variance([1, 2, 3])", Function::SampleVariance, 1),
            ("sample_stddev([1, 2, 3])", Function::SampleStdDev, 1),
            ("percentile([1, 2, 3, 4], 90)", Function::Percentile, 2),
            ("range(1, 5)", Function::Range, 2),
            ("range(1, 5, 2)", Function::Range, 3),
        ] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(matches!(
                expression.kind,
                ExprKind::Call { function, arguments: values }
                    if function == expected && values.len() == arguments
            ));
        }

        let expression = only_expression(
            parse(lex("sum([1, [2, 3]])").unwrap(), &UnitCatalog::standard()).unwrap(),
        );
        assert!(matches!(
            expression.kind,
            ExprKind::Call { arguments, .. }
                if matches!(&arguments[0].kind, ExprKind::List(values)
                    if matches!(&values[1].kind, ExprKind::List(_)))
        ));
    }

    #[test]
    fn parses_function_led_english_phrases_inside_composite_expressions() {
        let expression = only_expression(
            parse(
                lex("(arcsin of 1) + (arctangent of 1)").unwrap(),
                &UnitCatalog::standard(),
            )
            .unwrap(),
        );
        let ExprKind::Binary { left, right, .. } = expression.kind else {
            panic!("expected binary expression");
        };
        assert!(matches!(
            left.kind,
            ExprKind::Group(group)
                if matches!(group.kind, ExprKind::Call { function: Function::Asin, .. })
        ));
        assert!(matches!(
            right.kind,
            ExprKind::Group(group)
                if matches!(group.kind, ExprKind::Call { function: Function::Atan, .. })
        ));

        for (source, expected) in [
            ("square root of 9 + cube root of 8", Function::Sqrt),
            ("natural log of e + common log of 100", Function::Ln),
            ("absolute value of -3 + floor of 2.8", Function::Abs),
            ("sine of 90 deg + cosine of 0 deg", Function::Sin),
            ("square of 4 + cube of 2", Function::Pow),
            ("max(arctangent of 1, arcsin of 1)", Function::Max),
        ] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            let found_expected = match &expression.kind {
                ExprKind::Binary { left, .. } => matches!(
                    &left.kind,
                    ExprKind::Call { function, .. } if *function == expected
                ),
                ExprKind::Call { function, .. } => *function == expected,
                _ => false,
            };
            assert!(found_expected, "{source}");
        }
    }

    #[test]
    fn parses_explicit_temporal_calls_and_strict_text_arguments() {
        for (source, expected, argument_count) in [
            ("now()", Function::Now, 0),
            ("time(\"UTC\")", Function::Now, 1),
            ("fromunix(0, \"Asia/Kolkata\")", Function::FromUnix, 2),
            ("date(\"2026-08-05\")", Function::Date, 1),
            (
                "datetime(\"2026-08-05T12:00:00Z\", \"UTC\")",
                Function::DateTime,
                2,
            ),
            (
                "in_timezone(now(), \"Europe/Berlin\")",
                Function::InTimeZone,
                2,
            ),
            (
                "to_timezone(now(), \"Asia/Kolkata\")",
                Function::InTimeZone,
                2,
            ),
        ] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(matches!(
                expression.kind,
                ExprKind::Call { function, arguments }
                    if function == expected && arguments.len() == argument_count
            ));
        }

        let expression = only_expression(
            parse(
                lex("datetime(\"2026-08-05T12:00:00Z\", \"Asia/Kolkata\")").unwrap(),
                &UnitCatalog::standard(),
            )
            .unwrap(),
        );
        assert!(matches!(
            expression.kind,
            ExprKind::Call { arguments, .. }
                if matches!(&arguments[0].kind, ExprKind::Text(value) if value == "2026-08-05T12:00:00Z")
                    && matches!(&arguments[1].kind, ExprKind::Text(value) if value == "Asia/Kolkata")
        ));

        let diagnostic = parse(lex("now \"UTC\"").unwrap(), &UnitCatalog::standard()).unwrap_err();
        assert_eq!(diagnostic.code, DiagnosticCode::UnexpectedToken);

        let diagnostic = parse(lex("\"UTC\"").unwrap(), &UnitCatalog::standard()).unwrap_err();
        assert_eq!(diagnostic.code, DiagnosticCode::UnexpectedToken);
    }

    #[test]
    fn parses_human_friendly_temporal_atoms_places_and_civil_literals() {
        let catalog = UnitCatalog::standard();

        let today = only_expression(parse(lex("today in Kolkata").unwrap(), &catalog).unwrap());
        assert!(matches!(
            today.kind,
            ExprKind::Temporal {
                keyword: TemporalKeyword::Today,
                place: Some((place, _)),
                ..
            } if place == "Kolkata"
        ));

        let place_led = only_expression(parse(lex("New York time").unwrap(), &catalog).unwrap());
        assert!(matches!(
            place_led.kind,
            ExprKind::Temporal {
                keyword: TemporalKeyword::Now,
                place: Some((place, _)),
                ..
            } if place == "New York"
        ));

        let date = only_expression(parse(lex("30th Sept").unwrap(), &catalog).unwrap());
        assert!(matches!(
            date.kind,
            ExprKind::TemporalLiteral {
                date: Some(CivilDateLiteral {
                    day: 30,
                    month: 9,
                    year: None
                }),
                time: None,
                source_place: None,
            }
        ));

        let time = only_expression(parse(lex("2:30 pm HKT in Berlin").unwrap(), &catalog).unwrap());
        assert!(matches!(
            time.kind,
            ExprKind::TimeZone {
                value,
                place,
                ..
            } if place == "Berlin"
                && matches!(value.kind,
                    ExprKind::TemporalLiteral {
                        date: None,
                        time: Some(ClockTimeLiteral { hour: 14, minute: 30 }),
                        source_place: Some((ref source, _)),
                    } if source == "HKT")
        ));

        let datetime =
            only_expression(parse(lex("13:00 16th August 2022").unwrap(), &catalog).unwrap());
        assert!(matches!(
            datetime.kind,
            ExprKind::TemporalLiteral {
                date: Some(CivilDateLiteral {
                    day: 16,
                    month: 8,
                    year: Some(2022)
                }),
                time: Some(ClockTimeLiteral {
                    hour: 13,
                    minute: 0
                }),
                ..
            }
        ));
    }

    #[test]
    fn rejects_invalid_human_friendly_clock_and_date_literals() {
        let catalog = UnitCatalog::standard();
        for source in [
            "24:00",
            "12:60",
            "13:00 pm",
            "31st February 2024",
            "3th May",
        ] {
            let parsed = parse(lex(source).unwrap(), &catalog);
            if source == "31st February 2024" {
                // Calendar validity belongs to the deterministic evaluator.
                assert!(parsed.is_ok(), "{source}: {parsed:?}");
            } else {
                let diagnostic = parsed.unwrap_err();
                assert_eq!(diagnostic.code, DiagnosticCode::InvalidNumber, "{source}");
            }
        }
    }

    #[test]
    fn keeps_function_names_as_variables_outside_call_positions() {
        let program = parse(
            lex("sin = 3\nsin + 1\ncos\nsqrt + 1").unwrap(),
            &UnitCatalog::standard(),
        )
        .unwrap();

        assert_eq!(program.statements[0].label.as_ref().unwrap().0, "sin");
        assert!(matches!(
            &program.statements[1].expression.kind,
            ExprKind::Binary { left, .. }
                if matches!(&left.kind, ExprKind::Variable(name) if name == "sin")
        ));
        assert!(matches!(
            &program.statements[2].expression.kind,
            ExprKind::Variable(name) if name == "cos"
        ));
        assert!(matches!(
            &program.statements[3].expression.kind,
            ExprKind::Binary { left, .. }
                if matches!(&left.kind, ExprKind::Variable(name) if name == "sqrt")
        ));

        let call =
            only_expression(parse(lex("sin(1)").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(
            call.kind,
            ExprKind::Call {
                function: Function::Sin,
                ..
            }
        ));
    }

    #[test]
    fn retains_safe_prefix_function_compatibility() {
        let expression =
            only_expression(parse(lex("sqrt 81").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(
            expression.kind,
            ExprKind::Call {
                function: Function::Sqrt,
                arguments,
            } if arguments.len() == 1
        ));

        let sine = only_expression(parse(lex("sin 1").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(
            sine.kind,
            ExprKind::Call {
                function: Function::Sin,
                arguments,
            } if arguments.len() == 1
        ));
    }

    #[test]
    fn preserves_pi_and_e_as_constants_in_the_ast() {
        let pi = only_expression(parse(lex("pi").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(pi.kind, ExprKind::Constant(MathConstant::Pi)));

        let e = only_expression(parse(lex("E").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(e.kind, ExprKind::Constant(MathConstant::EulerE)));

        let expression =
            only_expression(parse(lex("pi / 2").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(
            expression.kind,
            ExprKind::Binary { left, .. }
                if matches!(left.kind, ExprKind::Constant(MathConstant::Pi))
        ));
    }

    #[test]
    fn preserves_integer_literals_for_programmer_math() {
        for source in ["42", "0b101010", "0o52", "0x2a", "123_456_789"] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(
                matches!(expression.kind, ExprKind::Integer(_)),
                "{source} should remain an exact integer"
            );
        }

        let decimal =
            only_expression(parse(lex("42.5").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(decimal.kind, ExprKind::Number(_)));
    }

    #[test]
    fn parses_programmer_operator_precedence() {
        let expression = only_expression(
            parse(
                lex("1 | 2 xor 3 & 4 << 1 + 1").unwrap(),
                &UnitCatalog::standard(),
            )
            .unwrap(),
        );
        let ExprKind::Binary {
            operator: BinaryOperator::BitOr,
            right,
            ..
        } = expression.kind
        else {
            panic!("expected bitwise OR at the outer precedence level");
        };
        let ExprKind::Binary {
            operator: BinaryOperator::BitXor,
            right,
            ..
        } = right.kind
        else {
            panic!("expected XOR above OR");
        };
        let ExprKind::Binary {
            operator: BinaryOperator::BitAnd,
            right,
            ..
        } = right.kind
        else {
            panic!("expected AND above XOR");
        };
        assert!(matches!(
            right.kind,
            ExprKind::Binary {
                operator: BinaryOperator::ShiftLeft,
                ..
            }
        ));

        let expression = only_expression(
            parse(lex("0x10 plus 0b10 * 3").unwrap(), &UnitCatalog::standard()).unwrap(),
        );
        assert!(matches!(
            expression.kind,
            ExprKind::Binary {
                operator: BinaryOperator::Add,
                ..
            }
        ));

        let diagnostic = parse(lex("0 x 10").unwrap(), &UnitCatalog::standard()).unwrap_err();
        assert_eq!(diagnostic.code, DiagnosticCode::UnexpectedToken);
    }

    #[test]
    fn parses_contextual_english_operator_vocabulary() {
        for source in [
            "8 divided by 2",
            "8 divide by 2",
            "8 divide 2",
            "8 over 2",
            "8 per 2",
            "8 ÷ 2",
        ] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(
                matches!(
                    expression.kind,
                    ExprKind::Binary {
                        operator: BinaryOperator::Div,
                        ..
                    }
                ),
                "{source}"
            );
        }

        for source in [
            "2 multiply by 3",
            "2 multiplied by 3",
            "2 multiply 3",
            "2 times 3",
            "2 mul 3",
            "2 × 3",
        ] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(
                matches!(
                    expression.kind,
                    ExprKind::Binary {
                        operator: BinaryOperator::Mul,
                        ..
                    }
                ),
                "{source}"
            );
        }

        for (source, expected) in [
            ("7 mod 3", BinaryOperator::Mod),
            ("7 modulo 3", BinaryOperator::Mod),
            ("2 raised to 3", BinaryOperator::Pow),
            ("2 to the power of 3", BinaryOperator::Pow),
            ("6 bitwise and 3", BinaryOperator::BitAnd),
            ("6 bitwise or 3", BinaryOperator::BitOr),
            ("6 bitwise xor 3", BinaryOperator::BitXor),
            ("6 shift left by 3", BinaryOperator::ShiftLeft),
            ("6 shift right by 3", BinaryOperator::ShiftRight),
        ] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(
                matches!(expression.kind, ExprKind::Binary { operator, .. } if operator == expected),
                "{source}"
            );
        }

        let percentage = only_expression(
            parse(lex("5 percent of 80").unwrap(), &UnitCatalog::standard()).unwrap(),
        );
        assert!(matches!(
            percentage.kind,
            ExprKind::Binary {
                operator: BinaryOperator::PercentOf,
                left,
                ..
            } if matches!(left.kind, ExprKind::Percent(_))
        ));

        let quantity = only_expression(
            parse(
                lex("20 miles per gallon").unwrap(),
                &UnitCatalog::standard(),
            )
            .unwrap(),
        );
        assert!(matches!(
            quantity.kind,
            ExprKind::Unit {
                unit: UnitExpr::Quotient { .. },
                ..
            }
        ));
    }

    #[test]
    fn keeps_bare_contextual_operator_words_available_as_bindings() {
        for source in ["per", "over", "and"] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(
                matches!(expression.kind, ExprKind::Variable(ref name) if name == source),
                "{source}"
            );
        }

        let addition =
            only_expression(parse(lex("1 and 2").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(
            addition.kind,
            ExprKind::Binary {
                operator: BinaryOperator::Add,
                ..
            }
        ));

        let conversion =
            only_expression(parse(lex("1 m to cm").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(conversion.kind, ExprKind::Convert { .. }));
    }

    #[test]
    fn parses_numeric_display_targets_without_claiming_units() {
        for (source, display) in [
            ("255 in bin", NumericDisplay::Binary),
            ("255 in oct", NumericDisplay::Octal),
            ("255 in dec", NumericDisplay::Decimal),
            ("255 in hex", NumericDisplay::Hexadecimal),
            ("5300 in sci", NumericDisplay::Scientific),
        ] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(matches!(
                expression.kind,
                ExprKind::Format { display: actual, .. } if actual == display
            ));
        }

        let unit_conversion =
            only_expression(parse(lex("1 m in cm").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(unit_conversion.kind, ExprKind::Convert { .. }));
    }

    #[test]
    fn parses_scales_without_colliding_with_metre_or_kelvin() {
        for (source, expected) in [
            ("2k", Scale::Thousand),
            ("3M", Scale::Million),
            ("4 thousand", Scale::Thousand),
            ("5 million", Scale::Million),
            ("6 billion", Scale::Billion),
        ] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(matches!(
                expression.kind,
                ExprKind::Scale { scale, value } if scale == expected && matches!(value.kind, ExprKind::Integer(_))
            ));
        }

        for source in ["2 m", "2 K"] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(matches!(expression.kind, ExprKind::Unit { .. }), "{source}");
        }
    }

    #[test]
    fn parses_parenthesized_multiplication_and_safe_prefix_calls() {
        let implicit =
            only_expression(parse(lex("6 (3)").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(
            implicit.kind,
            ExprKind::Binary {
                operator: BinaryOperator::Mul,
                ..
            }
        ));

        let sine =
            only_expression(parse(lex("sin 45 deg").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(
            sine.kind,
            ExprKind::Call {
                function: Function::Sin,
                arguments,
            } if arguments.len() == 1 && matches!(arguments[0].kind, ExprKind::Unit { .. })
        ));

        for (source, function) in [
            ("log 2 (10)", Function::Log),
            ("root 2 (8)", Function::Root),
        ] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(matches!(
                expression.kind,
                ExprKind::Call { function: actual, arguments }
                    if actual == function
                        && arguments.len() == 2
                        && matches!(arguments[0].kind, ExprKind::Integer(_))
                        && matches!(arguments[1].kind, ExprKind::Integer(_))
            ));
        }

        let variable =
            only_expression(parse(lex("sin m").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(
            variable.kind,
            ExprKind::Unit { value, .. }
                if matches!(&value.kind, ExprKind::Variable(name) if name == "sin")
        ));
    }

    #[test]
    fn normalizes_a_trailing_unit_only_inside_direct_trig_calls() {
        let expression = only_expression(
            parse(lex("cosec (10 / 2 deg)").unwrap(), &UnitCatalog::standard()).unwrap(),
        );
        let ExprKind::Call {
            function: Function::Csc,
            arguments,
        } = expression.kind
        else {
            panic!("expected a cosecant call");
        };
        assert_eq!(arguments.len(), 1);
        let ExprKind::Unit { value, unit } = &arguments[0].kind else {
            panic!("expected the whole trig argument to carry degrees");
        };
        assert!(matches!(
            unit,
            UnitExpr::Atom { spelling, .. } if spelling == "deg"
        ));
        assert!(matches!(
            &value.kind,
            ExprKind::Binary {
                operator: BinaryOperator::Div,
                left,
                right,
            } if matches!(&left.kind, ExprKind::Integer(_))
                && matches!(&right.kind, ExprKind::Integer(_))
        ));

        let ordinary =
            only_expression(parse(lex("10 / 2 deg").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(
            ordinary.kind,
            ExprKind::Binary {
                operator: BinaryOperator::Div,
                right,
                ..
            } if matches!(right.kind, ExprKind::Unit { .. })
        ));
    }

    #[test]
    fn parses_contextual_square_and_cubic_unit_shorthand() {
        for (source, exponent, spelling) in [
            ("20 sq cm", 2, "cm"),
            ("20 square cm", 2, "cm"),
            ("11 cbm", 3, "m"),
            ("11 cubic m", 3, "m"),
        ] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(matches!(
                expression.kind,
                ExprKind::Unit {
                    unit: UnitExpr::Power { base, exponent: actual, .. },
                    ..
                } if actual == exponent
                    && matches!(*base, UnitExpr::Atom { spelling: ref actual, .. } if actual == spelling)
            ));
        }

        let conversion = only_expression(
            parse(lex("sq cm to sq m").unwrap(), &UnitCatalog::standard()).unwrap(),
        );
        assert!(matches!(conversion.kind, ExprKind::Convert { .. }));

        let variable =
            only_expression(parse(lex("square + 1").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(
            variable.kind,
            ExprKind::Binary {
                left,
                operator: BinaryOperator::Add,
                ..
            } if matches!(&left.kind, ExprKind::Variable(name) if name == "square")
        ));
    }

    #[test]
    fn parses_into_as_a_strict_conversion_keyword() {
        for source in ["1 m into cm", "m into cm", "m/s into km/h"] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(
                matches!(expression.kind, ExprKind::Convert { .. }),
                "{source}"
            );
        }

        let statement =
            only_statement(parse(lex("into = 5").unwrap(), &UnitCatalog::standard()).unwrap());
        assert_eq!(
            statement.label.as_ref().map(|(name, _)| name.as_str()),
            Some("into")
        );
    }

    #[test]
    fn parses_contextual_postfix_percentage_and_powers() {
        let percentage = only_expression(
            parse(lex("5 percentage of 80").unwrap(), &UnitCatalog::standard()).unwrap(),
        );
        assert!(matches!(
            percentage.kind,
            ExprKind::Binary {
                operator: BinaryOperator::PercentOf,
                left,
                ..
            } if matches!(left.kind, ExprKind::Percent(_))
        ));

        for (source, exponent) in [("5 squared", 2), ("2 cubed", 3)] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(matches!(
                expression.kind,
                ExprKind::Binary {
                    operator: BinaryOperator::Pow,
                    right,
                    ..
                } if matches!(right.kind, ExprKind::Integer(ref actual) if actual == &BigInt::from(exponent))
            ));
        }

        let negated =
            only_expression(parse(lex("-2 squared").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(
            negated.kind,
            ExprKind::Unary {
                operator: UnaryOperator::Minus,
                operand,
            } if matches!(operand.kind, ExprKind::Binary { operator: BinaryOperator::Pow, .. })
        ));

        let unit_power = only_expression(
            parse(lex("2 metres squared").unwrap(), &UnitCatalog::standard()).unwrap(),
        );
        assert!(matches!(
            unit_power.kind,
            ExprKind::Unit {
                unit: UnitExpr::Power { base, exponent: 2, .. },
                ..
            } if matches!(base.as_ref(), UnitExpr::Atom { spelling, .. } if spelling == "metres")
        ));

        let quantity_power = only_expression(
            parse(lex("(2 m) squared").unwrap(), &UnitCatalog::standard()).unwrap(),
        );
        assert!(matches!(
            quantity_power.kind,
            ExprKind::Binary {
                operator: BinaryOperator::Pow,
                left,
                ..
            } if matches!(left.kind, ExprKind::Group(_))
        ));

        let trig_power = only_expression(
            parse(
                lex("cosec (10 / 2 deg) squared").unwrap(),
                &UnitCatalog::standard(),
            )
            .unwrap(),
        );
        assert!(matches!(
            trig_power.kind,
            ExprKind::Binary {
                operator: BinaryOperator::Pow,
                left,
                ..
            } if matches!(left.kind, ExprKind::Call { function: Function::Csc, .. })
        ));
    }

    #[test]
    fn parses_ascii_unit_power_suffixes_only_in_unit_positions() {
        for (source, expected_exponent) in [("1 m2", 2), ("1 m3", 3), ("1 ft2", 2), ("1 km3", 3)] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(
                matches!(
                    expression.kind,
                    ExprKind::Unit {
                        unit: UnitExpr::Power { exponent, .. },
                        ..
                    } if exponent == expected_exponent
                ),
                "{source}"
            );
        }

        let conversion =
            only_expression(parse(lex("m2 into cm2").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(conversion.kind, ExprKind::Convert { .. }));

        let binding =
            only_statement(parse(lex("m2 = 3").unwrap(), &UnitCatalog::standard()).unwrap());
        assert_eq!(
            binding.label.as_ref().map(|(name, _)| name.as_str()),
            Some("m2")
        );

        let variable =
            only_expression(parse(lex("m2").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(variable.kind, ExprKind::Variable(name) if name == "m2"));

        let source = "1 m2";
        let expression =
            only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
        let ExprKind::Unit {
            unit: UnitExpr::Power { base, .. },
            ..
        } = expression.kind
        else {
            panic!("expected a unit power");
        };
        let UnitExpr::Atom { span, .. } = *base else {
            panic!("expected a unit atom");
        };
        assert_eq!(&source[span.start..span.end], "m");
    }

    #[test]
    fn parses_four_word_unit_aliases_only_in_unit_positions() {
        let expression = only_expression(
            parse(
                lex("1 unified atomic mass unit into g").unwrap(),
                &UnitCatalog::standard(),
            )
            .unwrap(),
        );
        assert!(matches!(
            expression.kind,
            ExprKind::Convert {
                value,
                unit: UnitExpr::Atom { spelling: target, .. },
            } if target == "g"
                && matches!(&value.kind, ExprKind::Unit { unit: UnitExpr::Atom { spelling, .. }, .. } if spelling == "unified atomic mass unit")
        ));
    }

    #[test]
    fn parses_contextual_css_units_without_claiming_standalone_bindings() {
        let conversion =
            only_expression(parse(lex("1 cm in px").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(
            conversion.kind,
            ExprKind::Convert {
                unit: UnitExpr::Atom { spelling, .. },
                ..
            } if spelling == "px"
        ));

        let em = only_expression(parse(lex("1.2 em").unwrap(), &UnitCatalog::standard()).unwrap());
        assert!(matches!(
            em.kind,
            ExprKind::Unit {
                value,
                unit: UnitExpr::Atom { spelling, .. },
            } if matches!(value.kind, ExprKind::Number(_)) && spelling == "em"
        ));

        let program = parse(lex("em = 20 px").unwrap(), &UnitCatalog::standard()).unwrap();
        let statement = only_statement(program);
        assert_eq!(
            statement.label.as_ref().map(|(name, _)| name.as_str()),
            Some("em")
        );
        assert!(matches!(
            statement.expression.kind,
            ExprKind::Unit {
                unit: UnitExpr::Atom { spelling, .. },
                ..
            } if spelling == "px"
        ));

        for source in ["px", "em", "PX", "EM"] {
            let expression =
                only_expression(parse(lex(source).unwrap(), &UnitCatalog::standard()).unwrap());
            assert!(matches!(
                expression.kind,
                ExprKind::Variable(name) if name == source
            ));
        }
    }
}
