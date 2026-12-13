use std::fmt;

use num_bigint::BigInt;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{
    DateTimeValue, DateValue, Decimal, Dimension, DurationValue, LogarithmicScale,
    SemanticDimension, Unit,
};

/// An exact arbitrary-precision integer.
///
/// Integers deliberately use a separate typed value rather than routing every
/// integer literal through [`Decimal`]. This preserves every bit for radix
/// formatting and programmer operations while normal arithmetic can still
/// explicitly promote an integer to SumSay's public Decimal128-style
/// [`Decimal`] contract.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Integer(BigInt);

impl Integer {
    #[must_use]
    pub fn new(value: BigInt) -> Self {
        Self(value)
    }

    /// Borrow the lossless integer backing value.
    #[must_use]
    pub fn as_bigint(&self) -> &BigInt {
        &self.0
    }

    /// Consume this wrapper and return its lossless backing value.
    #[must_use]
    pub fn into_bigint(self) -> BigInt {
        self.0
    }

    /// Promote this integer to the public Decimal128-style representation.
    ///
    /// This can round integers larger than 34 significant digits. Callers
    /// performing exact programmer operations must use [`Self::as_bigint`]
    /// instead.
    #[must_use]
    pub fn to_decimal(&self) -> Decimal {
        Decimal::from_bigint(self.0.clone())
    }

    /// Return an integer when a Decimal's canonical value is exactly an
    /// ordinary base-10 integer.
    ///
    /// The evaluator uses this for compatibility with pre-v0.6 caller
    /// variables such as `Value::number(3)`. Exponent-form Decimals are
    /// deliberately not expanded here, keeping this bridge bounded; parsed
    /// integer literals use the lossless [`Integer`] path directly.
    #[must_use]
    pub fn from_decimal_exact(value: &Decimal) -> Option<Self> {
        let canonical = value.canonical();
        if canonical.contains('.') || canonical.contains('e') {
            return None;
        }
        BigInt::parse_bytes(canonical.as_bytes(), 10).map(Self::new)
    }

    /// The unambiguous base-10 canonical representation.
    #[must_use]
    pub fn canonical(&self) -> String {
        self.0.to_str_radix(10)
    }

    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.0 == BigInt::from(0_u8)
    }

    #[must_use]
    pub fn is_negative(&self) -> bool {
        self.0.sign() == num_bigint::Sign::Minus
    }
}

impl From<BigInt> for Integer {
    fn from(value: BigInt) -> Self {
        Self::new(value)
    }
}

impl From<Integer> for BigInt {
    fn from(value: Integer) -> Self {
        value.into_bigint()
    }
}

macro_rules! integer_from_primitive {
    ($($type:ty),+ $(,)?) => {
        $(
            impl From<$type> for Integer {
                fn from(value: $type) -> Self {
                    Self::new(BigInt::from(value))
                }
            }
        )+
    };
}

integer_from_primitive!(
    i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize
);

impl Serialize for Integer {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        // JSON numbers are not a lossless cross-client integer encoding.
        // Serialize a human-readable decimal string instead.
        serializer.serialize_str(&self.canonical())
    }
}

impl<'de> Deserialize<'de> for Integer {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let decimal = String::deserialize(deserializer)?;
        BigInt::parse_bytes(decimal.as_bytes(), 10)
            .map(Self::new)
            .ok_or_else(|| serde::de::Error::custom("invalid integer decimal string"))
    }
}

/// Preserved user-facing formatting intent for a numeric value.
///
/// Canonical values always remain decimal. Radix rendering is only meaningful
/// for [`Integer`] values and is validated by the evaluator; the renderer
/// safely falls back to decimal if an invalid descriptor reaches another
/// numeric type.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NumericDisplay {
    #[default]
    Decimal,
    Binary,
    Octal,
    #[serde(rename = "hex")]
    Hexadecimal,
    Scientific,
}

impl NumericDisplay {
    #[must_use]
    pub const fn is_decimal(&self) -> bool {
        matches!(self, Self::Decimal)
    }

    /// Whether this is an integer-only radix descriptor.
    #[must_use]
    pub const fn is_radix(&self) -> bool {
        matches!(self, Self::Binary | Self::Octal | Self::Hexadecimal)
    }

    /// Render a Decimal according to this descriptor.
    ///
    /// Radix descriptors intentionally retain decimal rendering here. The
    /// evaluator rejects them for non-integers before a result is exposed.
    #[must_use]
    pub fn format_decimal(self, value: &Decimal) -> String {
        match self {
            Self::Scientific => format_scientific(&value.canonical()),
            Self::Decimal | Self::Binary | Self::Octal | Self::Hexadecimal => value.canonical(),
        }
    }

    /// Render an exact Integer according to this descriptor.
    #[must_use]
    pub fn format_integer(self, value: &Integer) -> String {
        match self {
            Self::Decimal => value.canonical(),
            Self::Binary => prefixed_radix(value.as_bigint(), 2, "0b"),
            Self::Octal => prefixed_radix(value.as_bigint(), 8, "0o"),
            Self::Hexadecimal => prefixed_radix(value.as_bigint(), 16, "0x"),
            Self::Scientific => format_scientific(&value.canonical()),
        }
    }
}

fn prefixed_radix(value: &BigInt, radix: u32, prefix: &str) -> String {
    let rendered = value.to_str_radix(radix);
    match rendered.strip_prefix('-') {
        Some(digits) => format!("-{prefix}{digits}"),
        None => format!("{prefix}{rendered}"),
    }
}

/// Render a canonical decimal as a normalized, deterministic scientific
/// notation string without converting through binary floating point.
fn format_scientific(canonical: &str) -> String {
    let (negative, unsigned) = match canonical.strip_prefix('-') {
        Some(value) => (true, value),
        None => (false, canonical),
    };
    let (mantissa, explicit_exponent) = match unsigned.split_once('e') {
        Some((mantissa, exponent)) => match exponent.parse::<i64>() {
            Ok(exponent) => (mantissa, exponent),
            Err(_) => return canonical.to_owned(),
        },
        None => (unsigned, 0),
    };
    let (digits, decimal_position) = match mantissa.split_once('.') {
        Some((whole, fractional)) => {
            let mut digits = String::with_capacity(whole.len() + fractional.len());
            digits.push_str(whole);
            digits.push_str(fractional);
            (digits, whole.len())
        }
        None => (mantissa.to_owned(), mantissa.len()),
    };
    let Some(first_nonzero) = digits.bytes().position(|byte| byte != b'0') else {
        return "0".to_owned();
    };
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return canonical.to_owned();
    }

    let exponent_offset = match i64::try_from(decimal_position)
        .ok()
        .and_then(|position| position.checked_sub(1))
        .and_then(|position| {
            i64::try_from(first_nonzero)
                .ok()
                .and_then(|first| position.checked_sub(first))
        })
        .and_then(|offset| explicit_exponent.checked_add(offset))
    {
        Some(value) => value,
        None => return canonical.to_owned(),
    };

    let significant = digits[first_nonzero..].trim_end_matches('0');
    let mut rendered = String::new();
    if negative {
        rendered.push('-');
    }
    let mut characters = significant.chars();
    let first = characters.next().expect("nonzero digit is present");
    rendered.push(first);
    let remaining = characters.as_str();
    if !remaining.is_empty() {
        rendered.push('.');
        rendered.push_str(remaining);
    }
    rendered.push('e');
    rendered.push_str(&exponent_offset.to_string());
    rendered
}

/// Exact mathematical provenance retained alongside a rounded public Decimal.
///
/// SumSay's external numeric contract remains Decimal128-style (34
/// significant digits). This descriptor is deliberately narrow: it records
/// only values whose identity matters to deterministic scientific operations,
/// without changing arithmetic values or exposing an unbounded symbolic
/// algebra system. It is serde-defaulted so v1-v4 result payloads remain
/// readable.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ExactMath {
    #[default]
    None,
    PiMultiple {
        numerator: i64,
        denominator: i64,
    },
    EulerE,
}

impl ExactMath {
    /// Construct a normalized rational multiple of π.
    ///
    /// A zero multiple has no useful symbolic provenance and is represented
    /// by [`Self::None`]. `None` is returned only for a zero denominator.
    #[must_use]
    pub fn pi_multiple(numerator: i64, denominator: i64) -> Option<Self> {
        Self::normalized_pi_multiple(i128::from(numerator), i128::from(denominator))
    }

    /// Return the normalized numerator and denominator for a π multiple.
    #[must_use]
    pub const fn as_pi_multiple(self) -> Option<(i64, i64)> {
        match self {
            Self::PiMultiple {
                numerator,
                denominator,
            } => Some((numerator, denominator)),
            Self::None | Self::EulerE => None,
        }
    }

    /// Scale a π multiple by an exact rational factor.
    ///
    /// `None` means that this value is not a π multiple or that the supplied
    /// factor has a zero denominator / cannot be represented within the
    /// bounded i64 provenance form.
    #[must_use]
    pub fn scale_pi_multiple(self, numerator: i64, denominator: i64) -> Option<Self> {
        let (base_numerator, base_denominator) = self.as_pi_multiple()?;
        let numerator = i128::from(base_numerator).checked_mul(i128::from(numerator))?;
        let denominator = i128::from(base_denominator).checked_mul(i128::from(denominator))?;
        Self::normalized_pi_multiple(numerator, denominator)
    }

    /// Add two exact rational multiples of π.
    ///
    /// `None` means that either input lacks π provenance or the bounded
    /// rational representation would overflow.
    #[must_use]
    pub fn add_pi_multiple(self, other: Self) -> Option<Self> {
        let (left_numerator, left_denominator) = self.as_pi_multiple()?;
        let (right_numerator, right_denominator) = other.as_pi_multiple()?;
        let left = i128::from(left_numerator).checked_mul(i128::from(right_denominator))?;
        let right = i128::from(right_numerator).checked_mul(i128::from(left_denominator))?;
        let numerator = left.checked_add(right)?;
        let denominator =
            i128::from(left_denominator).checked_mul(i128::from(right_denominator))?;
        Self::normalized_pi_multiple(numerator, denominator)
    }

    /// Whether this carries no symbolic math provenance.
    #[must_use]
    pub const fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    fn normalized_pi_multiple(numerator: i128, denominator: i128) -> Option<Self> {
        if denominator == 0 {
            return None;
        }
        // `i128::abs` cannot represent `i128::MIN`; callers that combine two
        // bounded i64 rational factors can theoretically reach it, so drop
        // provenance rather than risking a debug-build panic.
        if numerator == i128::MIN || denominator == i128::MIN {
            return None;
        }
        if numerator == 0 {
            return Some(Self::None);
        }

        let (mut numerator, mut denominator) = (numerator, denominator);
        if denominator < 0 {
            numerator = numerator.checked_neg()?;
            denominator = denominator.checked_neg()?;
        }
        let divisor = gcd_i128(numerator, denominator);
        numerator /= divisor;
        denominator /= divisor;
        Some(Self::PiMultiple {
            numerator: i64::try_from(numerator).ok()?,
            denominator: i64::try_from(denominator).ok()?,
        })
    }
}

fn gcd_i128(mut left: i128, mut right: i128) -> i128 {
    left = left.abs();
    right = right.abs();
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left
}

/// A quantity is stored in canonical base units. `display_unit` carries only
/// presentation/conversion intent; arithmetic always uses `amount`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Quantity {
    pub amount: Decimal,
    pub dimension: Dimension,
    #[serde(default)]
    pub semantic_dimension: SemanticDimension,
    pub display_unit: Option<Unit>,
    /// User-facing numeric notation. The unit itself remains represented by
    /// `display_unit`, so this is independent of unit-conversion intent.
    #[serde(default, skip_serializing_if = "NumericDisplay::is_decimal")]
    pub numeric_display: NumericDisplay,
    /// Exact math evidence is meaningful only for semantic plane-angle
    /// quantities today, but lives on quantities so conversions preserve it
    /// without a parallel wrapper value.
    #[serde(default, skip_serializing_if = "ExactMath::is_none")]
    pub exact_math: ExactMath,
}

impl Quantity {
    #[must_use]
    pub(crate) fn from_unit(value: Decimal, unit: Unit) -> Self {
        let amount = unit.to_base(&value);
        Self {
            amount,
            dimension: unit.dimension().clone(),
            semantic_dimension: unit.semantic_dimension().clone(),
            display_unit: Some(unit),
            numeric_display: NumericDisplay::Decimal,
            exact_math: ExactMath::None,
        }
    }

    #[must_use]
    pub(crate) fn base_with_semantic(
        amount: Decimal,
        dimension: Dimension,
        semantic_dimension: SemanticDimension,
    ) -> Self {
        Self {
            amount,
            dimension,
            semantic_dimension,
            display_unit: None,
            numeric_display: NumericDisplay::Decimal,
            exact_math: ExactMath::None,
        }
    }

    pub(crate) fn convert_to(&self, unit: Unit) -> Option<Self> {
        if !unit.is_linear()
            || self.dimension != *unit.dimension()
            || self.semantic_dimension != *unit.semantic_dimension()
        {
            return None;
        }
        Some(Self {
            amount: self.amount.clone(),
            dimension: self.dimension.clone(),
            semantic_dimension: self.semantic_dimension.clone(),
            display_unit: Some(unit),
            numeric_display: self.numeric_display,
            exact_math: self.exact_math,
        })
    }

    /// Attach exact-math provenance to a freshly constructed quantity.
    #[must_use]
    pub fn with_exact_math(mut self, exact_math: ExactMath) -> Self {
        self.exact_math = exact_math;
        self
    }

    /// Attach numeric rendering intent without altering the unit conversion.
    #[must_use]
    pub fn with_numeric_display(mut self, numeric_display: NumericDisplay) -> Self {
        self.numeric_display = numeric_display;
        self
    }

    #[must_use]
    pub(crate) fn has_affine_display_unit(&self) -> bool {
        self.display_unit.as_ref().is_some_and(Unit::is_affine)
    }

    #[must_use]
    pub(crate) fn is_plain_dimensionless_ratio(&self) -> bool {
        self.dimension.is_dimensionless() && self.semantic_dimension.is_empty()
    }

    #[must_use]
    pub fn display(&self) -> String {
        match &self.display_unit {
            Some(unit) => {
                let value = unit
                    .value_from_base(&self.amount)
                    .expect("static unit factor is nonzero");
                format!(
                    "{} {}",
                    self.numeric_display.format_decimal(&value),
                    unit.id()
                )
            }
            None if self.dimension.is_dimensionless() && self.semantic_dimension.is_empty() => {
                self.numeric_display.format_decimal(&self.amount)
            }
            None => format!(
                "{} {}",
                self.numeric_display.format_decimal(&self.amount),
                describe_dimensions(&self.dimension, &self.semantic_dimension)
            ),
        }
    }
}

/// A BIPM logarithmic-ratio value. Its reference quantity stays explicit in
/// the source expression rather than being guessed by the evaluator.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LogRatio {
    pub value: Decimal,
    pub scale: LogarithmicScale,
    #[serde(default)]
    pub log_unit: LogarithmicUnitDisplay,
    #[serde(default, skip_serializing_if = "NumericDisplay::is_decimal")]
    pub numeric_display: NumericDisplay,
}

impl LogRatio {
    #[must_use]
    pub fn display(&self) -> String {
        format!(
            "{} {}",
            self.numeric_display.format_decimal(&self.value),
            self.log_unit.display_spelling(self.scale)
        )
    }
}

/// The preserved spelling and multiplier of a logarithmic display unit.
///
/// `multiple` states how many units of `scale` are represented by one shown
/// unit. It is one for `Np`, `bel`, and `dB`; a SumSay compatibility unit
/// such as `megabel` carries one million bels. The empty spelling is the
/// serde-compatible representation of pre-v3 values, which fall back to the
/// standard spelling for their scale.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LogarithmicUnitDisplay {
    #[serde(default)]
    pub spelling: String,
    #[serde(default = "one")]
    pub multiple: Decimal,
}

impl Default for LogarithmicUnitDisplay {
    fn default() -> Self {
        Self {
            spelling: String::new(),
            multiple: one(),
        }
    }
}

impl LogarithmicUnitDisplay {
    /// Create the canonical display descriptor for an unprefixed scale.
    #[must_use]
    pub fn standard(scale: LogarithmicScale) -> Self {
        Self {
            spelling: scale.symbol().to_owned(),
            multiple: one(),
        }
    }

    /// Create a display descriptor from a resolved logarithmic catalog unit.
    #[must_use]
    pub fn from_unit(unit: &Unit) -> Option<Self> {
        Some(Self {
            spelling: unit.logarithmic_display()?.to_owned(),
            multiple: unit.logarithmic_multiple()?.clone(),
        })
    }

    /// Return the user-facing unit spelling, including a safe legacy fallback.
    #[must_use]
    pub fn display_spelling(&self, scale: LogarithmicScale) -> &str {
        if self.spelling.is_empty() {
            scale.symbol()
        } else {
            &self.spelling
        }
    }
}

/// A typed output of the deterministic evaluator.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Value {
    /// An internal strict-string argument for explicit temporal functions.
    ///
    /// The evaluator never exposes text as a successful top-level calculator
    /// result, but retaining it as a typed value keeps function argument
    /// validation deterministic and avoids a parallel untyped channel.
    Text {
        value: String,
    },
    Number {
        value: Decimal,
        #[serde(default, skip_serializing_if = "ExactMath::is_none")]
        exact_math: ExactMath,
        #[serde(default, skip_serializing_if = "NumericDisplay::is_decimal")]
        numeric_display: NumericDisplay,
    },
    Integer {
        value: Integer,
        #[serde(default, skip_serializing_if = "NumericDisplay::is_decimal")]
        numeric_display: NumericDisplay,
    },
    Percent {
        value: Decimal,
        #[serde(default, skip_serializing_if = "NumericDisplay::is_decimal")]
        numeric_display: NumericDisplay,
    },
    Quantity {
        quantity: Quantity,
    },
    LogRatio {
        value: Decimal,
        scale: LogarithmicScale,
        #[serde(default)]
        log_unit: LogarithmicUnitDisplay,
        #[serde(default, skip_serializing_if = "NumericDisplay::is_decimal")]
        numeric_display: NumericDisplay,
    },
    /// A validated ISO 8601 calendar-only date.
    Date {
        value: DateValue,
    },
    /// A timeline instant carrying an explicit IANA display time zone.
    DateTime {
        value: DateTimeValue,
    },
    /// An exact elapsed, fixed-second duration.
    Duration {
        value: DurationValue,
    },
    /// An ordered calculator collection. List elements retain their complete
    /// typed values, including units and display intent, rather than being
    /// coerced into an untyped JSON array.
    List {
        values: Vec<Value>,
    },
}

impl Value {
    /// Construct an internal strict text argument.
    #[must_use]
    pub fn text(value: impl Into<String>) -> Self {
        Self::Text {
            value: value.into(),
        }
    }

    #[must_use]
    pub fn number(value: impl Into<Decimal>) -> Self {
        Self::Number {
            value: value.into(),
            exact_math: ExactMath::None,
            numeric_display: NumericDisplay::Decimal,
        }
    }

    /// Construct a number with exact mathematical provenance.
    #[must_use]
    pub fn number_with_exact_math(value: impl Into<Decimal>, exact_math: ExactMath) -> Self {
        Self::Number {
            value: value.into(),
            exact_math,
            numeric_display: NumericDisplay::Decimal,
        }
    }

    /// Construct a lossless integer value with ordinary decimal display.
    #[must_use]
    pub fn integer(value: impl Into<Integer>) -> Self {
        Self::Integer {
            value: value.into(),
            numeric_display: NumericDisplay::Decimal,
        }
    }

    #[must_use]
    pub fn percent(value: Decimal) -> Self {
        Self::Percent {
            value,
            numeric_display: NumericDisplay::Decimal,
        }
    }

    /// Construct a validated calendar date value.
    #[must_use]
    pub fn date(value: DateValue) -> Self {
        Self::Date { value }
    }

    /// Construct a time-zone-aware instant value.
    #[must_use]
    pub fn datetime(value: DateTimeValue) -> Self {
        Self::DateTime { value }
    }

    /// Construct a fixed-second duration value.
    #[must_use]
    pub fn duration(value: DurationValue) -> Self {
        Self::Duration { value }
    }

    /// Construct an ordered typed list.
    #[must_use]
    pub fn list(values: Vec<Value>) -> Self {
        Self::List { values }
    }

    /// Attach formatting intent without changing the canonical value.
    #[must_use]
    pub fn with_numeric_display(mut self, numeric_display: NumericDisplay) -> Self {
        match &mut self {
            Self::Number {
                numeric_display: current,
                ..
            }
            | Self::Integer {
                numeric_display: current,
                ..
            }
            | Self::Percent {
                numeric_display: current,
                ..
            }
            | Self::LogRatio {
                numeric_display: current,
                ..
            } => *current = numeric_display,
            Self::Quantity { quantity } => quantity.numeric_display = numeric_display,
            Self::Text { .. }
            | Self::Date { .. }
            | Self::DateTime { .. }
            | Self::Duration { .. }
            | Self::List { .. } => {}
        }
        self
    }

    /// Return the preserved formatting intent.
    #[must_use]
    pub const fn numeric_display(&self) -> NumericDisplay {
        match self {
            Self::Number {
                numeric_display, ..
            }
            | Self::Integer {
                numeric_display, ..
            }
            | Self::Percent {
                numeric_display, ..
            }
            | Self::LogRatio {
                numeric_display, ..
            } => *numeric_display,
            Self::Quantity { quantity } => quantity.numeric_display,
            Self::Text { .. }
            | Self::Date { .. }
            | Self::DateTime { .. }
            | Self::Duration { .. }
            | Self::List { .. } => NumericDisplay::Decimal,
        }
    }

    #[must_use]
    pub fn as_display(&self) -> String {
        match self {
            Self::Text { value } => value.clone(),
            Self::Number {
                value,
                numeric_display,
                ..
            } => numeric_display.format_decimal(value),
            Self::Integer {
                value,
                numeric_display,
            } => numeric_display.format_integer(value),
            Self::Percent {
                value,
                numeric_display,
            } => format!("{}%", numeric_display.format_decimal(value)),
            Self::Quantity { quantity } => quantity.display(),
            Self::LogRatio {
                value,
                scale,
                log_unit,
                numeric_display,
            } => LogRatio {
                value: value.clone(),
                scale: *scale,
                log_unit: log_unit.clone(),
                numeric_display: *numeric_display,
            }
            .display(),
            Self::Date { value } => value.display(),
            Self::DateTime { value } => temporal_datetime_display(value),
            Self::Duration { value } => value.display(),
            Self::List { values } => display_list(values),
        }
    }

    #[must_use]
    pub fn canonical(&self) -> String {
        match self {
            Self::Text { value } => value.clone(),
            Self::Number { value, .. } => value.canonical(),
            Self::Integer { value, .. } => value.canonical(),
            Self::Percent { value, .. } => format!("{}%", value.canonical()),
            Self::Quantity { quantity } => quantity.amount.canonical(),
            Self::LogRatio { value, .. } => value.canonical(),
            Self::Date { value } => value.display(),
            // Canonical date/time serialization is the UTC RFC 3339 instant;
            // the display zone remains explicit in the typed value itself.
            Self::DateTime { value } => temporal_datetime_canonical(value),
            Self::Duration { value } => value.display(),
            Self::List { values } => canonical_list(values),
        }
    }

    #[must_use]
    pub(crate) fn as_quantity(&self) -> Option<&Quantity> {
        match self {
            Self::Quantity { quantity } => Some(quantity),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn is_affine_quantity(&self) -> bool {
        self.as_quantity()
            .is_some_and(Quantity::has_affine_display_unit)
    }
}

impl fmt::Display for Value {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.as_display())
    }
}

fn temporal_datetime_display(value: &DateTimeValue) -> String {
    // Deserialized temporal values are normally guaranteed by their
    // constructors. Keep rendering total even if a legacy/corrupt persisted
    // payload violates that invariant; evaluation paths validate before use.
    value
        .human_display()
        .or_else(|_| value.display())
        .or_else(|_| value.rfc3339())
        .unwrap_or_else(|_| "<invalid datetime>".to_owned())
}

fn temporal_datetime_canonical(value: &DateTimeValue) -> String {
    value
        .rfc3339()
        .unwrap_or_else(|_| temporal_datetime_display(value))
}

fn display_list(values: &[Value]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(Value::as_display)
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn canonical_list(values: &[Value]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(Value::canonical)
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn describe_dimensions(dimension: &Dimension, semantic: &SemanticDimension) -> String {
    let mut parts = Vec::new();
    add_dimension(&mut parts, "m", dimension.length);
    add_dimension(&mut parts, "kg", dimension.mass);
    add_dimension(&mut parts, "s", dimension.time);
    add_dimension(&mut parts, "A", dimension.electric_current);
    add_dimension(&mut parts, "K", dimension.temperature);
    add_dimension(&mut parts, "mol", dimension.amount_of_substance);
    add_dimension(&mut parts, "cd", dimension.luminous_intensity);
    add_dimension(&mut parts, "b", dimension.data);
    add_dimension(&mut parts, "rad", semantic.plane_angle);
    add_dimension(&mut parts, "sr", semantic.solid_angle);
    parts.join(" ")
}

fn add_dimension(parts: &mut Vec<String>, name: &str, exponent: i8) {
    match exponent {
        0 => {}
        1 => parts.push(name.to_owned()),
        _ => parts.push(format!("{name}^{exponent}")),
    }
}

fn one() -> Decimal {
    Decimal::one()
}

#[cfg(test)]
mod tests {
    use num_bigint::BigInt;

    use super::{ExactMath, Integer, LogarithmicUnitDisplay, NumericDisplay, Quantity, Value};
    use crate::{DateTimeValue, DateValue, Decimal, DurationValue, LogarithmicScale, UnitCatalog};

    #[test]
    fn old_payloads_default_to_no_exact_math_and_decimal_display() {
        let number: Value = serde_json::from_str(r#"{"kind":"number","value":"1"}"#).unwrap();
        assert!(matches!(
            number,
            Value::Number {
                exact_math: ExactMath::None,
                numeric_display: NumericDisplay::Decimal,
                ..
            }
        ));

        let percent: Value = serde_json::from_str(r#"{"kind":"percent","value":"5"}"#).unwrap();
        assert_eq!(percent.numeric_display(), NumericDisplay::Decimal);

        let catalog = UnitCatalog::standard();
        let unit = catalog.resolve_owned("rad").unwrap();
        let legacy = serde_json::json!({
            "kind": "quantity",
            "quantity": {
                "amount": "1",
                "dimension": unit.dimension(),
                "semantic_dimension": unit.semantic_dimension(),
                "display_unit": unit,
            }
        });
        let quantity: Value = serde_json::from_value(legacy).unwrap();
        assert!(matches!(
            quantity,
            Value::Quantity {
                quantity: Quantity {
                    exact_math: ExactMath::None,
                    numeric_display: NumericDisplay::Decimal,
                    ..
                }
            }
        ));
    }

    #[test]
    fn exact_math_normalizes_and_serializes_pi_provenance() {
        let half_pi = ExactMath::pi_multiple(2, 4).unwrap();
        assert_eq!(half_pi.as_pi_multiple(), Some((1, 2)));
        assert_eq!(
            half_pi.scale_pi_multiple(3, 1).unwrap().as_pi_multiple(),
            Some((3, 2))
        );
        assert_eq!(
            half_pi.add_pi_multiple(half_pi).unwrap().as_pi_multiple(),
            Some((1, 1))
        );

        let value = Value::number_with_exact_math(
            Decimal::parse("3.141592653589793238462643383279503").unwrap(),
            ExactMath::pi_multiple(1, 1).unwrap(),
        );
        let json = serde_json::to_value(value).unwrap();
        assert_eq!(json["exact_math"]["kind"], "pi_multiple");
        assert_eq!(json["exact_math"]["numerator"], 1);
        assert_eq!(json["exact_math"]["denominator"], 1);
    }

    #[test]
    fn old_log_ratio_payload_uses_the_safe_bel_display() {
        let value: Value =
            serde_json::from_str(r#"{"kind":"log_ratio","value":"1","scale":"bel"}"#).unwrap();

        let Value::LogRatio {
            value: magnitude,
            scale,
            log_unit,
            numeric_display,
        } = value
        else {
            panic!("expected logarithmic value");
        };
        assert_eq!(magnitude, Decimal::one());
        assert_eq!(scale, LogarithmicScale::Bel);
        assert_eq!(log_unit, LogarithmicUnitDisplay::default());
        assert_eq!(numeric_display, NumericDisplay::Decimal);
        assert_eq!(
            Value::LogRatio {
                value: magnitude,
                scale,
                log_unit,
                numeric_display,
            }
            .as_display(),
            "1 bel"
        );
    }

    #[test]
    fn logarithmic_display_preserves_a_prefixed_bel() {
        let catalog = UnitCatalog::standard();
        let unit = catalog.resolve_owned("megabel").unwrap();
        let log_unit = LogarithmicUnitDisplay::from_unit(&unit).unwrap();
        let value = Value::LogRatio {
            value: Decimal::one(),
            scale: LogarithmicScale::Bel,
            log_unit,
            numeric_display: NumericDisplay::Decimal,
        };

        assert_eq!(value.as_display(), "1 megabel");
        let json = serde_json::to_value(&value).unwrap();
        assert_eq!(json["log_unit"]["spelling"], "megabel");
        assert_eq!(json["log_unit"]["multiple"], "1000000");
    }

    #[test]
    fn integers_serialize_losslessly_as_decimal_strings() {
        let digits = "12345678901234567890123456789012345678901234567890";
        let integer = Integer::new(BigInt::parse_bytes(digits.as_bytes(), 10).unwrap());
        let value = Value::integer(integer.clone());

        assert_eq!(value.canonical(), digits);
        assert_eq!(value.as_display(), digits);
        assert_eq!(serde_json::to_value(&value).unwrap()["value"], digits);

        let round_trip: Value =
            serde_json::from_value(serde_json::to_value(value).unwrap()).unwrap();
        assert_eq!(round_trip.canonical(), digits);
        assert_ne!(integer.to_decimal().canonical(), digits);
        assert_eq!(
            Integer::from_decimal_exact(&integer.to_decimal())
                .unwrap()
                .canonical(),
            integer.to_decimal().canonical()
        );
        assert_eq!(
            Integer::from_decimal_exact(&Decimal::from(42_i64))
                .unwrap()
                .canonical(),
            "42"
        );
    }

    #[test]
    fn numeric_display_formats_lossless_integers_and_scientific_decimals() {
        let integer = Value::integer(255_i64);
        assert_eq!(
            integer
                .clone()
                .with_numeric_display(NumericDisplay::Binary)
                .as_display(),
            "0b11111111"
        );
        assert_eq!(
            integer
                .clone()
                .with_numeric_display(NumericDisplay::Octal)
                .as_display(),
            "0o377"
        );
        let hexadecimal = integer.with_numeric_display(NumericDisplay::Hexadecimal);
        assert_eq!(hexadecimal.as_display(), "0xff");
        assert_eq!(hexadecimal.canonical(), "255");
        assert_eq!(
            serde_json::to_value(hexadecimal).unwrap()["numeric_display"],
            "hex"
        );

        assert_eq!(
            Value::number(Decimal::from(5300_i64))
                .with_numeric_display(NumericDisplay::Scientific)
                .as_display(),
            "5.3e3"
        );
        assert_eq!(
            Value::number(Decimal::parse("-0.0012").unwrap())
                .with_numeric_display(NumericDisplay::Scientific)
                .as_display(),
            "-1.2e-3"
        );
    }

    #[test]
    fn typed_lists_display_canonicalize_and_round_trip() {
        let value = Value::list(vec![
            Value::integer(1_i64),
            Value::list(vec![
                Value::number(2_i64),
                Value::percent(Decimal::from(3_i64)),
            ]),
        ]);

        assert_eq!(value.as_display(), "[1, [2, 3%]]");
        assert_eq!(value.canonical(), "[1, [2, 3%]]");

        let encoded = serde_json::to_value(&value).unwrap();
        assert_eq!(encoded["kind"], "list");
        assert_eq!(encoded["values"][0]["kind"], "integer");
        assert_eq!(encoded["values"][1]["kind"], "list");
        assert_eq!(serde_json::from_value::<Value>(encoded).unwrap(), value);
    }

    #[test]
    fn temporal_typed_values_have_stable_display_and_canonical_forms() {
        let date = Value::date(DateValue::parse("2026-08-05").unwrap());
        assert_eq!(date.as_display(), "2026-08-05");
        assert_eq!(date.canonical(), "2026-08-05");

        let datetime = Value::datetime(
            DateTimeValue::parse_rfc3339("2026-08-05T12:00:00Z", "Asia/Kolkata").unwrap(),
        );
        assert_eq!(datetime.as_display(), "05 Aug 2026, 5:30 PM (Asia/Kolkata)");
        assert_eq!(datetime.canonical(), "2026-08-05T12:00:00Z");

        let fractional = Value::datetime(
            DateTimeValue::parse_rfc3339("2026-08-06T06:09:16.1031507Z", "Asia/Kolkata").unwrap(),
        );
        assert_eq!(
            fractional.as_display(),
            "06 Aug 2026, 11:39 AM (Asia/Kolkata)"
        );
        assert_eq!(fractional.canonical(), "2026-08-06T06:09:16.1031507Z");
        let encoded = serde_json::to_value(&fractional).unwrap();
        assert_eq!(encoded["value"]["nanosecond"], 103_150_700);
        assert_eq!(encoded["value"]["time_zone"], "Asia/Kolkata");

        let duration = Value::duration(DurationValue::from_seconds(-60));
        assert_eq!(duration.as_display(), "-PT60S");
        assert_eq!(duration.canonical(), "-PT60S");

        let text = Value::text("Asia/Kolkata");
        assert_eq!(text.as_display(), "Asia/Kolkata");
        assert_eq!(text.canonical(), "Asia/Kolkata");
    }

    #[test]
    fn temporal_values_round_trip_without_changing_legacy_value_payloads() {
        let datetime =
            Value::datetime(DateTimeValue::parse_rfc3339("2026-08-05T12:00:00Z", "UTC").unwrap());
        let encoded = serde_json::to_value(&datetime).unwrap();
        assert_eq!(encoded["kind"], "date_time");
        assert_eq!(serde_json::from_value::<Value>(encoded).unwrap(), datetime);

        // A v1-style numeric payload omits every later optional field and
        // must remain readable after the v6 temporal-value extension.
        let legacy: Value = serde_json::from_str(r#"{"kind":"number","value":"42"}"#).unwrap();
        assert!(matches!(legacy, Value::Number { .. }));
    }
}
