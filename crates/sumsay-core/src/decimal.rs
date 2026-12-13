use std::{fmt, num::NonZeroU64, str::FromStr};

use bigdecimal::{BigDecimal, Context, RoundingMode};
use num_bigint::{BigInt, Sign};
use num_traits::{One, Signed, ToPrimitive, Zero};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Decimal arithmetic rounded after every operation to 34 significant digits
/// with IEEE 754 half-even tie breaking.
///
/// The internal representation deliberately uses arbitrary precision so that
/// parser and unit conversion work does not silently fall back to binary
/// floating point.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Decimal(BigDecimal);

/// A source string could not be parsed as a decimal literal.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DecimalParseError;

impl fmt::Display for DecimalParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("invalid decimal literal")
    }
}

impl std::error::Error for DecimalParseError {}

/// A deterministic decimal operation could not produce a result within its
/// documented domain or resource limits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DecimalMathError {
    /// The divisor was zero.
    DivisionByZero,
    /// Square root was requested for a negative value.
    NegativeSquareRoot,
    /// A logarithm was requested for zero or a negative value.
    LogarithmDomain,
    /// A logarithm base was zero, negative, or one.
    LogarithmBaseDomain,
    /// A real power was requested for a zero or negative base.
    PowerDomain,
    /// A root degree was not a supported positive integer.
    RootDegree,
    /// An even root was requested for a negative value.
    NegativeEvenRoot,
    /// An inverse trigonometric function was requested outside its real domain.
    TrigonometricDomain,
    /// Tangent was requested at a pole.
    TangentPole,
    /// A generated scientific exponent exceeded the bounded math range.
    ExponentOutOfRange,
    /// The requested working context is not usable.
    InvalidContext,
    /// The deterministic iteration budget was exhausted before convergence.
    ConvergenceLimit,
}

impl fmt::Display for DecimalMathError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::DivisionByZero => "division by zero",
            Self::NegativeSquareRoot => "square root requires a non-negative value",
            Self::LogarithmDomain => "logarithm requires a positive value",
            Self::LogarithmBaseDomain => "logarithm base must be positive and not equal to one",
            Self::PowerDomain => "real powers require a positive base",
            Self::RootDegree => "root degree must be a supported positive integer",
            Self::NegativeEvenRoot => "even roots require a non-negative value",
            Self::TrigonometricDomain => {
                "inverse trigonometric function is outside its real domain"
            }
            Self::TangentPole => "tangent is undefined at this angle",
            Self::ExponentOutOfRange => "decimal exponent exceeds the deterministic math limit",
            Self::InvalidContext => "invalid decimal math context",
            Self::ConvergenceLimit => "decimal operation did not converge within its limit",
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for DecimalMathError {}

/// Explicit resource limits for expensive deterministic decimal operations.
///
/// Every public [`Decimal`] remains a 34-significant-digit, half-even value.
/// The context controls only the extra working digits and iteration limit used
/// to establish a stable 34-digit result for transcendental operations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DecimalContext {
    guard_digits: usize,
    max_iterations: usize,
}

impl DecimalContext {
    /// Default extra working digits used for Decimal128-style results.
    pub const DEFAULT_GUARD_DIGITS: usize = 32;
    /// Default per-series/Newton iteration limit.
    pub const DEFAULT_MAX_ITERATIONS: usize = 4_096;

    const REFINEMENT_STEPS: usize = 3;
    const MAX_WORKING_PRECISION: usize = 256;

    /// The default Decimal128-style deterministic context.
    #[must_use]
    pub const fn decimal128() -> Self {
        Self {
            guard_digits: Self::DEFAULT_GUARD_DIGITS,
            max_iterations: Self::DEFAULT_MAX_ITERATIONS,
        }
    }

    /// Create a context with explicit guard digits and a per-operation
    /// iteration limit. Invalid limits are reported when an operation runs.
    #[must_use]
    pub const fn new(guard_digits: usize, max_iterations: usize) -> Self {
        Self {
            guard_digits,
            max_iterations,
        }
    }

    #[must_use]
    pub const fn guard_digits(&self) -> usize {
        self.guard_digits
    }

    #[must_use]
    pub const fn max_iterations(&self) -> usize {
        self.max_iterations
    }

    /// Calculate π using Machin's identity and alternating arctangent series.
    pub fn pi(&self) -> Result<Decimal, DecimalMathError> {
        self.refine(raw_pi)
    }

    /// Calculate e through the same bounded exponential implementation.
    pub fn e(&self) -> Result<Decimal, DecimalMathError> {
        self.exp(&Decimal::one())
    }

    /// Calculate a natural logarithm for a positive Decimal.
    pub fn ln(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.refine(|working| raw_ln(&value.0, working))
    }

    /// Calculate e raised to a Decimal power.
    pub fn exp(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.refine(|working| raw_exp(&value.0, working))
    }

    /// Calculate a base-10 logarithm for a positive Decimal.
    pub fn log10(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.refine(|working| raw_log10(&value.0, working))
    }

    /// Calculate a base-2 logarithm for a positive Decimal.
    pub fn log2(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.refine(|working| raw_log2(&value.0, working))
    }

    /// Calculate a logarithm using an explicit positive base other than one.
    pub fn log(&self, value: &Decimal, base: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.refine(|working| raw_log(&value.0, &base.0, working))
    }

    /// Calculate ten raised to a Decimal power.
    pub fn pow10(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        if let Some(exponent) = value.to_i32_exact() {
            return Decimal::ten_to(exponent);
        }
        self.refine(|working| raw_pow10(&value.0, working))
    }

    /// Calculate two raised to a Decimal power.
    pub fn exp2(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        if let Some(exponent) = value.to_i32_exact()
            && (0..=MAX_EXACT_BINARY_EXPONENT).contains(&exponent)
        {
            let exponent =
                u32::try_from(exponent).map_err(|_| DecimalMathError::ExponentOutOfRange)?;
            return Ok(Decimal::from_bigint(BigInt::from(2_u8).pow(exponent)));
        }
        self.refine(|working| raw_exp2(&value.0, working))
    }

    /// Calculate ten raised to a Decimal power.
    pub fn exp10(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.pow10(value)
    }

    /// Calculate a positive real base raised to a real exponent.
    pub fn pow(&self, base: &Decimal, exponent: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.refine(|working| raw_pow(&base.0, &exponent.0, working))
    }

    /// Calculate a square root under the explicit deterministic context.
    pub fn sqrt(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.refine(|working| raw_sqrt(&value.0, working))
    }

    /// Calculate a real cube root under the explicit deterministic context.
    pub fn cbrt(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.refine(|working| raw_nth_root(&value.0, 3, working))
    }

    /// Calculate an integer-degree real root under the explicit deterministic
    /// context. Negative values are permitted for odd degrees.
    pub fn root(&self, value: &Decimal, degree: &Decimal) -> Result<Decimal, DecimalMathError> {
        let degree = degree.to_i32_exact().ok_or(DecimalMathError::RootDegree)?;
        self.refine(|working| raw_nth_root(&value.0, degree, working))
    }

    /// Calculate sine for a radian value.
    pub fn sin(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.refine(|working| raw_sin(&value.0, working))
    }

    /// Calculate cosine for a radian value.
    pub fn cos(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.refine(|working| raw_cos(&value.0, working))
    }

    /// Calculate tangent for a radian value.
    pub fn tan(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.refine(|working| raw_tan(&value.0, working))
    }

    /// Calculate the real inverse sine of a value in [-1, 1].
    pub fn asin(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.refine(|working| raw_asin(&value.0, working))
    }

    /// Calculate the real inverse cosine of a value in [-1, 1].
    pub fn acos(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.refine(|working| raw_acos(&value.0, working))
    }

    /// Calculate the real inverse tangent of a Decimal value.
    pub fn atan(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.refine(|working| raw_atan_reduced(&value.0, working))
    }

    /// Calculate hyperbolic sine.
    pub fn sinh(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.refine(|working| raw_sinh(&value.0, working))
    }

    /// Calculate hyperbolic cosine.
    pub fn cosh(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.refine(|working| raw_cosh(&value.0, working))
    }

    /// Calculate hyperbolic tangent.
    pub fn tanh(&self, value: &Decimal) -> Result<Decimal, DecimalMathError> {
        self.refine(|working| raw_tanh(&value.0, working))
    }

    fn first_working_precision(&self) -> Result<usize, DecimalMathError> {
        if self.guard_digits == 0 || self.max_iterations == 0 {
            return Err(DecimalMathError::InvalidContext);
        }
        let precision = Decimal::PRECISION
            .checked_add(self.guard_digits)
            .ok_or(DecimalMathError::InvalidContext)?;
        if precision > Self::MAX_WORKING_PRECISION {
            return Err(DecimalMathError::InvalidContext);
        }
        Ok(precision)
    }

    fn refine<F>(&self, mut operation: F) -> Result<Decimal, DecimalMathError>
    where
        F: FnMut(&WorkingContext) -> Result<BigDecimal, DecimalMathError>,
    {
        let mut precision = self.first_working_precision()?;
        let mut previous = None;

        for refinement in 0..Self::REFINEMENT_STEPS {
            let working = WorkingContext::new(precision, self.max_iterations)?;
            let candidate = Decimal::rounded(operation(&working)?);
            if previous.as_ref() == Some(&candidate) {
                return Ok(candidate);
            }
            previous = Some(candidate);

            if refinement + 1 < Self::REFINEMENT_STEPS {
                precision = precision
                    .checked_add(self.guard_digits)
                    .filter(|next| *next <= Self::MAX_WORKING_PRECISION)
                    .ok_or(DecimalMathError::ConvergenceLimit)?;
            }
        }

        Err(DecimalMathError::ConvergenceLimit)
    }
}

impl Default for DecimalContext {
    fn default() -> Self {
        Self::decimal128()
    }
}

impl Decimal {
    pub const PRECISION: usize = 34;
    /// Largest exponent accepted by the bounded scientific-constant and
    /// deterministic transcendental helpers. Parsing remains backwards
    /// compatible and can represent larger exponents for serialization.
    pub const MAX_SCIENTIFIC_EXPONENT: i32 = 1_000_000;

    const MAX_PLAIN_EXPONENT: i64 = 4_096;

    #[must_use]
    pub fn zero() -> Self {
        Self(BigDecimal::zero())
    }

    #[must_use]
    pub fn one() -> Self {
        Self(BigDecimal::one())
    }

    #[must_use]
    pub fn from_bigint(value: BigInt) -> Self {
        Self::rounded(BigDecimal::from(value))
    }

    pub fn parse(value: &str) -> Result<Self, DecimalParseError> {
        BigDecimal::from_str(value)
            .map(Self::rounded)
            .map_err(|_| DecimalParseError)
    }

    /// Construct a decimal exactly from an integer coefficient and decimal
    /// exponent, without routing through binary floating point.
    pub fn scientific(coefficient: i64, exponent: i32) -> Result<Self, DecimalMathError> {
        if exponent.unsigned_abs() > Self::MAX_SCIENTIFIC_EXPONENT as u32 {
            return Err(DecimalMathError::ExponentOutOfRange);
        }
        Ok(Self::rounded(BigDecimal::new(
            BigInt::from(coefficient),
            -i64::from(exponent),
        )))
    }

    /// Construct an exact decimal power of ten, including SI prefix factors
    /// from quecto (`10^-30`) through quetta (`10^30`).
    pub fn ten_to(exponent: i32) -> Result<Self, DecimalMathError> {
        Self::scientific(1, exponent)
    }

    /// Construct a deterministic ratio while reporting a zero denominator.
    pub fn ratio(numerator: i64, denominator: i64) -> Result<Self, DecimalMathError> {
        Self::from(numerator).checked_div(&Self::from(denominator))
    }

    /// Divide using an explicit fixed half-even working context rather than
    /// the dependency's build-time default precision.
    pub fn checked_div(&self, rhs: &Self) -> Result<Self, DecimalMathError> {
        let context = DecimalContext::default();
        let working =
            WorkingContext::new(context.first_working_precision()?, context.max_iterations)?;
        Ok(Self::rounded(working.div(&self.0, &rhs.0)?))
    }

    /// Calculate π using the default bounded deterministic context.
    pub fn pi() -> Result<Self, DecimalMathError> {
        DecimalContext::default().pi()
    }

    /// Calculate e using the default bounded deterministic context.
    pub fn e() -> Result<Self, DecimalMathError> {
        DecimalContext::default().e()
    }

    /// Calculate a natural logarithm using the default bounded deterministic
    /// context.
    pub fn ln(&self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().ln(self)
    }

    /// Calculate e raised to this Decimal power using the default bounded
    /// deterministic context.
    pub fn exp(&self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().exp(self)
    }

    /// Calculate a base-10 logarithm using the default bounded deterministic
    /// context.
    pub fn log10(&self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().log10(self)
    }

    /// Calculate a base-2 logarithm using the default bounded deterministic
    /// context.
    pub fn log2(&self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().log2(self)
    }

    /// Calculate a logarithm using an explicit positive base other than one.
    pub fn log(&self, base: &Self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().log(self, base)
    }

    /// Calculate ten raised to this Decimal power using the default bounded
    /// deterministic context.
    pub fn pow10(&self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().pow10(self)
    }

    /// Calculate two raised to this Decimal power using the default bounded
    /// deterministic context.
    pub fn exp2(&self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().exp2(self)
    }

    /// Calculate ten raised to this Decimal power using the default bounded
    /// deterministic context.
    pub fn exp10(&self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().exp10(self)
    }

    /// Calculate this positive Decimal raised to a real exponent.
    pub fn pow(&self, exponent: &Self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().pow(self, exponent)
    }

    /// Calculate a square root under explicit deterministic working limits.
    pub fn sqrt_with_context(&self, context: &DecimalContext) -> Result<Self, DecimalMathError> {
        context.sqrt(self)
    }

    /// Calculate a square root using the default bounded deterministic
    /// context.
    pub fn sqrt_result(&self) -> Result<Self, DecimalMathError> {
        self.sqrt_with_context(&DecimalContext::default())
    }

    /// Calculate a real cube root using the default bounded deterministic
    /// context.
    pub fn cbrt(&self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().cbrt(self)
    }

    /// Calculate an integer-degree real root using the default bounded
    /// deterministic context.
    pub fn root(&self, degree: &Self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().root(self, degree)
    }

    /// Calculate sine for a radian value using the default bounded context.
    pub fn sin(&self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().sin(self)
    }

    /// Calculate cosine for a radian value using the default bounded context.
    pub fn cos(&self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().cos(self)
    }

    /// Calculate tangent for a radian value using the default bounded context.
    pub fn tan(&self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().tan(self)
    }

    /// Calculate real inverse sine using the default bounded context.
    pub fn asin(&self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().asin(self)
    }

    /// Calculate real inverse cosine using the default bounded context.
    pub fn acos(&self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().acos(self)
    }

    /// Calculate real inverse tangent using the default bounded context.
    pub fn atan(&self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().atan(self)
    }

    /// Calculate hyperbolic sine using the default bounded context.
    pub fn sinh(&self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().sinh(self)
    }

    /// Calculate hyperbolic cosine using the default bounded context.
    pub fn cosh(&self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().cosh(self)
    }

    /// Calculate hyperbolic tangent using the default bounded context.
    pub fn tanh(&self) -> Result<Self, DecimalMathError> {
        DecimalContext::default().tanh(self)
    }

    #[must_use]
    pub fn canonical(&self) -> String {
        let (mut coefficient, mut scale) = self.0.as_bigint_and_exponent();
        if coefficient.is_zero() {
            return "0".to_owned();
        }

        let ten = BigInt::from(10_u8);
        while (&coefficient % &ten).is_zero() {
            coefficient /= &ten;
            scale -= 1;
        }

        let negative = coefficient.sign() == Sign::Minus;
        let digits = coefficient.abs().to_str_radix(10);
        let sign = if negative { "-" } else { "" };
        if !(-Self::MAX_PLAIN_EXPONENT..=Self::MAX_PLAIN_EXPONENT).contains(&scale) {
            let exponent = i64::try_from(digits.len()).unwrap_or(i64::MAX) - 1 - scale;
            return match digits.len() {
                1 => format!("{sign}{digits}e{exponent}"),
                _ => format!("{sign}{}.{}e{exponent}", &digits[..1], &digits[1..]),
            };
        }
        if scale <= 0 {
            let zeroes = usize::try_from(-scale).expect("bounded plain exponent");
            return format!("{sign}{digits}{}", "0".repeat(zeroes));
        }

        let scale = usize::try_from(scale).expect("positive bounded plain exponent");
        if scale >= digits.len() {
            format!("{sign}0.{}{}", "0".repeat(scale - digits.len()), digits)
        } else {
            let split = digits.len() - scale;
            format!("{sign}{}.{}", &digits[..split], &digits[split..])
        }
    }

    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.0.is_zero()
    }

    #[must_use]
    pub fn is_negative(&self) -> bool {
        self.0.is_negative()
    }

    #[must_use]
    pub fn is_integer(&self) -> bool {
        let (coefficient, scale) = self.0.as_bigint_and_exponent();
        if scale <= 0 {
            return true;
        }
        let digits = coefficient.abs().to_str_radix(10);
        let Ok(scale) = usize::try_from(scale) else {
            return false;
        };
        scale <= digits.len()
            && digits.as_bytes()[digits.len() - scale..]
                .iter()
                .all(|digit| *digit == b'0')
    }

    #[must_use]
    pub fn to_i32_exact(&self) -> Option<i32> {
        if !self.is_integer() {
            return None;
        }
        let (coefficient, scale) = self.0.as_bigint_and_exponent();
        let integer = if scale <= 0 {
            let zeroes = usize::try_from(-scale).ok()?;
            if zeroes > 10 {
                return None;
            }
            coefficient * pow10(zeroes)
        } else {
            let scale = usize::try_from(scale).ok()?;
            coefficient / pow10(scale)
        };
        integer.try_into().ok()
    }

    #[must_use]
    pub fn add(&self, rhs: &Self) -> Self {
        Self::rounded(self.0.clone() + rhs.0.clone())
    }

    #[must_use]
    pub fn sub(&self, rhs: &Self) -> Self {
        Self::rounded(self.0.clone() - rhs.0.clone())
    }

    #[must_use]
    pub fn mul(&self, rhs: &Self) -> Self {
        Self::rounded(self.0.clone() * rhs.0.clone())
    }

    #[must_use]
    pub fn div(&self, rhs: &Self) -> Option<Self> {
        self.checked_div(rhs).ok()
    }

    #[must_use]
    pub fn neg(&self) -> Self {
        Self::rounded(-self.0.clone())
    }

    #[must_use]
    pub fn powi(&self, exponent: i32) -> Option<Self> {
        if exponent < 0 && self.is_zero() {
            return None;
        }
        let mut power = exponent.unsigned_abs();
        let mut base = self.clone();
        let mut result = Self::one();
        while power > 0 {
            if power & 1 == 1 {
                result = result.mul(&base);
            }
            power >>= 1;
            if power > 0 {
                base = base.mul(&base);
            }
        }
        if exponent < 0 {
            Self::one().div(&result)
        } else {
            Some(result)
        }
    }

    pub(crate) fn modulo(&self, rhs: &Self) -> Option<Self> {
        let quotient = self.div(rhs)?;
        Some(self.sub(&rhs.mul(&quotient.floor())))
    }

    #[must_use]
    pub fn abs(&self) -> Self {
        Self::rounded(self.0.abs())
    }

    #[must_use]
    pub fn floor(&self) -> Self {
        let (coefficient, scale) = self.0.as_bigint_and_exponent();
        if scale <= 0 {
            return self.clone();
        }
        let digits = coefficient.abs().to_str_radix(10);
        let scale = usize::try_from(scale).expect("positive decimal scale");
        if scale > digits.len() {
            return if coefficient.is_negative() {
                Self::from(-1_i64)
            } else {
                Self::zero()
            };
        }
        let divisor = pow10(scale);
        let quotient = &coefficient / &divisor;
        let remainder = &coefficient % &divisor;
        let floored = if coefficient.is_negative() && !remainder.is_zero() {
            quotient - BigInt::one()
        } else {
            quotient
        };
        Self::from_bigint(floored)
    }

    #[must_use]
    pub fn ceil(&self) -> Self {
        self.neg().floor().neg()
    }

    /// Round to a decimal-place count, using half-even tie breaking.
    #[must_use]
    pub fn round_places(&self, places: i32) -> Self {
        let (coefficient, scale) = self.0.as_bigint_and_exponent();
        let desired_scale = i64::from(places.max(0));
        if scale <= desired_scale {
            return self.clone();
        }
        let drop = usize::try_from(scale - desired_scale).expect("positive scale difference");
        if drop > coefficient.abs().to_str_radix(10).len() {
            return Self::zero();
        }
        let divisor = pow10(drop);
        let quotient = &coefficient / &divisor;
        let remainder = coefficient.abs() % &divisor;
        let rounded = round_quotient(coefficient.sign(), quotient, remainder, divisor);
        Self::rounded(BigDecimal::new(rounded, desired_scale))
    }

    /// Deterministically add a finite collection of Decimal128-style values.
    ///
    /// The calculation is performed under the same explicitly refined
    /// decimal context used by SumSay's other non-trivial numeric helpers.
    /// Inputs are put in a canonical order first, so equivalent lists with a
    /// different source order cannot accumulate context rounding differently.
    pub(crate) fn statistics_sum(values: &[Self]) -> Result<Self, DecimalMathError> {
        let values = sorted_statistics_values(values)?;
        DecimalContext::default().refine(|working| raw_statistics_sum(&values, working))
    }

    /// Deterministically calculate the arithmetic mean of non-empty values.
    /// Callers validate the arity so this internal helper can keep its narrow
    /// numeric contract.
    pub(crate) fn statistics_mean(values: &[Self]) -> Result<Self, DecimalMathError> {
        let values = sorted_statistics_values(values)?;
        DecimalContext::default().refine(|working| raw_statistics_mean(&values, working))
    }

    /// Deterministically calculate the median of non-empty values.
    pub(crate) fn statistics_median(values: &[Self]) -> Result<Self, DecimalMathError> {
        let values = sorted_statistics_values(values)?;
        DecimalContext::default().refine(|working| raw_statistics_median(&values, working))
    }

    /// Deterministically calculate a population or sample variance.
    ///
    /// `sample` selects Bessel's correction. Callers must require at least
    /// two observations for a sample variance and at least one otherwise.
    pub(crate) fn statistics_variance(
        values: &[Self],
        sample: bool,
    ) -> Result<Self, DecimalMathError> {
        let values = sorted_statistics_values(values)?;
        DecimalContext::default()
            .refine(|working| raw_statistics_variance(&values, sample, working))
    }

    /// Deterministically calculate a population or sample standard
    /// deviation. The square root remains inside the refinement closure so
    /// it never consumes a prematurely rounded variance.
    pub(crate) fn statistics_stddev(
        values: &[Self],
        sample: bool,
    ) -> Result<Self, DecimalMathError> {
        let values = sorted_statistics_values(values)?;
        DecimalContext::default().refine(|working| {
            let variance = raw_statistics_variance(&values, sample, working)?;
            raw_sqrt(&variance, working)
        })
    }

    /// Calculate an inclusive R-7 percentile for non-empty values. The
    /// caller validates that `percent` is within 0 through 100.
    pub(crate) fn statistics_percentile(
        values: &[Self],
        percent: &Self,
    ) -> Result<Self, DecimalMathError> {
        let values = sorted_statistics_values(values)?;
        DecimalContext::default()
            .refine(|working| raw_statistics_percentile(&values, &percent.0, working))
    }

    fn rounded(value: BigDecimal) -> Self {
        let (mut coefficient, mut scale) = value.as_bigint_and_exponent();
        if coefficient.is_zero() {
            return Self(BigDecimal::zero());
        }

        let ten = BigInt::from(10_u8);
        while (&coefficient % &ten).is_zero() {
            coefficient /= &ten;
            scale -= 1;
        }

        let digits = coefficient.abs().to_str_radix(10).len();
        if digits <= Self::PRECISION {
            return Self(BigDecimal::new(coefficient, scale));
        }

        let drop = digits - Self::PRECISION;
        let divisor = pow10(drop);
        let quotient = &coefficient / &divisor;
        let remainder = coefficient.abs() % &divisor;
        coefficient = round_quotient(coefficient.sign(), quotient, remainder, divisor);
        scale -= i64::try_from(drop).expect("expression source bounds decimal digits");

        // A carry such as 9.999… rounded to 34 digits can introduce one extra
        // significant digit. Shift it back into the exponent.
        if coefficient.abs().to_str_radix(10).len() > Self::PRECISION {
            coefficient /= 10_u8;
            scale -= 1;
        }
        Self(BigDecimal::new(coefficient, scale))
    }
}

/// A short-lived, explicit BigDecimal context. It is never stored globally,
/// so calculation results do not depend on Cargo feature defaults or mutable
/// process state.
#[derive(Debug)]
struct WorkingContext {
    context: Context,
    epsilon: BigDecimal,
    max_iterations: usize,
}

impl WorkingContext {
    fn new(precision: usize, max_iterations: usize) -> Result<Self, DecimalMathError> {
        let precision = u64::try_from(precision).map_err(|_| DecimalMathError::InvalidContext)?;
        let precision = NonZeroU64::new(precision).ok_or(DecimalMathError::InvalidContext)?;
        let epsilon_scale = i64::try_from(
            precision
                .get()
                .checked_add(8)
                .ok_or(DecimalMathError::InvalidContext)?,
        )
        .map_err(|_| DecimalMathError::InvalidContext)?;
        Ok(Self {
            context: Context::new(precision, RoundingMode::HalfEven),
            epsilon: BigDecimal::new(BigInt::one(), epsilon_scale),
            max_iterations,
        })
    }

    fn add(&self, left: &BigDecimal, right: &BigDecimal) -> BigDecimal {
        self.context.add_refs(left, right)
    }

    fn sub(&self, left: &BigDecimal, right: &BigDecimal) -> BigDecimal {
        let negated = -right.clone();
        self.context.add_refs(left, &negated)
    }

    fn mul(&self, left: &BigDecimal, right: &BigDecimal) -> BigDecimal {
        self.context.multiply(left, right)
    }

    fn div(&self, left: &BigDecimal, right: &BigDecimal) -> Result<BigDecimal, DecimalMathError> {
        if right.is_zero() {
            return Err(DecimalMathError::DivisionByZero);
        }
        let inverse = self.context.invert(right);
        Ok(self.context.multiply(left, &inverse))
    }

    fn below_epsilon(&self, value: &BigDecimal) -> bool {
        value.abs() <= self.epsilon
    }
}

/// Put statistical inputs in one canonical order before every context-bound
/// reduction. Decimal addition is not associative once a finite context is
/// involved, so this is part of SumSay's deterministic collection contract,
/// not merely an optimization.
fn sorted_statistics_values(values: &[Decimal]) -> Result<Vec<Decimal>, DecimalMathError> {
    let mut ordered = values.to_vec();
    for value in &ordered {
        // Keep collection operations inside the same bounded mathematical
        // exponent domain as roots, logarithms, and other refined helpers.
        raw_decimal_exponent(&value.0)?;
    }
    ordered.sort();
    Ok(ordered)
}

fn raw_statistics_count(values: &[Decimal]) -> Result<BigDecimal, DecimalMathError> {
    let count = u64::try_from(values.len()).map_err(|_| DecimalMathError::InvalidContext)?;
    Ok(BigDecimal::from(count))
}

fn raw_statistics_sum(
    values: &[Decimal],
    working: &WorkingContext,
) -> Result<BigDecimal, DecimalMathError> {
    let mut total = BigDecimal::zero();
    for value in values {
        total = working.add(&total, &value.0);
    }
    Ok(total)
}

fn raw_statistics_mean(
    values: &[Decimal],
    working: &WorkingContext,
) -> Result<BigDecimal, DecimalMathError> {
    let total = raw_statistics_sum(values, working)?;
    working.div(&total, &raw_statistics_count(values)?)
}

fn raw_statistics_median(
    values: &[Decimal],
    working: &WorkingContext,
) -> Result<BigDecimal, DecimalMathError> {
    let middle = values.len() / 2;
    if values.len() % 2 == 1 {
        return Ok(values[middle].0.clone());
    }
    let pair_sum = working.add(&values[middle - 1].0, &values[middle].0);
    working.div(&pair_sum, &BigDecimal::from(2_i64))
}

fn raw_statistics_variance(
    values: &[Decimal],
    sample: bool,
    working: &WorkingContext,
) -> Result<BigDecimal, DecimalMathError> {
    let mean = raw_statistics_mean(values, working)?;
    let mut squared_distance_sum = BigDecimal::zero();
    for value in values {
        let distance = working.sub(&value.0, &mean);
        let squared_distance = working.mul(&distance, &distance);
        squared_distance_sum = working.add(&squared_distance_sum, &squared_distance);
    }
    let mut divisor = raw_statistics_count(values)?;
    if sample {
        divisor = working.sub(&divisor, &BigDecimal::one());
    }
    working.div(&squared_distance_sum, &divisor)
}

fn raw_statistics_percentile(
    values: &[Decimal],
    percent: &BigDecimal,
    working: &WorkingContext,
) -> Result<BigDecimal, DecimalMathError> {
    let hundred = BigDecimal::from(100_i64);
    if percent.is_negative() || percent > &hundred {
        return Err(DecimalMathError::InvalidContext);
    }
    if percent.is_zero() || values.len() == 1 {
        return Ok(values[0].0.clone());
    }
    if percent == &hundred {
        return Ok(values
            .last()
            .expect("non-empty percentile values")
            .0
            .clone());
    }

    // R-7 / Excel inclusive: zero-based position is (n - 1) * p / 100.
    let maximum_index =
        u64::try_from(values.len() - 1).map_err(|_| DecimalMathError::InvalidContext)?;
    let position = working.div(
        &working.mul(&BigDecimal::from(maximum_index), percent),
        &hundred,
    )?;
    let lower = raw_floor_to_i64(&position)?;
    let lower = usize::try_from(lower).map_err(|_| DecimalMathError::InvalidContext)?;
    let upper = lower
        .checked_add(1)
        .ok_or(DecimalMathError::InvalidContext)?;
    if lower >= values.len() || upper >= values.len() {
        return Err(DecimalMathError::InvalidContext);
    }
    let fraction = working.sub(&position, &BigDecimal::from(lower as u64));
    let difference = working.sub(&values[upper].0, &values[lower].0);
    Ok(working.add(&values[lower].0, &working.mul(&fraction, &difference)))
}

fn checked_math_exponent(exponent: i64) -> Result<i64, DecimalMathError> {
    if exponent.unsigned_abs() > Decimal::MAX_SCIENTIFIC_EXPONENT as u64 {
        return Err(DecimalMathError::ExponentOutOfRange);
    }
    Ok(exponent)
}

fn raw_ten_to(exponent: i64) -> Result<BigDecimal, DecimalMathError> {
    let exponent = checked_math_exponent(exponent)?;
    Ok(BigDecimal::new(BigInt::one(), -exponent))
}

fn raw_decimal_exponent(value: &BigDecimal) -> Result<i64, DecimalMathError> {
    if value.is_zero() {
        return Ok(0);
    }

    let (mut coefficient, mut scale) = value.as_bigint_and_exponent();
    let ten = BigInt::from(10_u8);
    while (&coefficient % &ten).is_zero() {
        coefficient /= &ten;
        scale = scale
            .checked_sub(1)
            .ok_or(DecimalMathError::ExponentOutOfRange)?;
    }

    let digits = i64::try_from(coefficient.abs().to_str_radix(10).len())
        .map_err(|_| DecimalMathError::ExponentOutOfRange)?;
    let exponent = digits
        .checked_sub(1)
        .and_then(|value| value.checked_sub(scale))
        .ok_or(DecimalMathError::ExponentOutOfRange)?;
    checked_math_exponent(exponent)
}

fn raw_floor_to_i64(value: &BigDecimal) -> Result<i64, DecimalMathError> {
    let truncated = value.to_i64().ok_or(DecimalMathError::ExponentOutOfRange)?;
    if value.is_negative() && value != &BigDecimal::from(truncated) {
        truncated
            .checked_sub(1)
            .ok_or(DecimalMathError::ExponentOutOfRange)
    } else {
        Ok(truncated)
    }
}

fn raw_atan(value: &BigDecimal, working: &WorkingContext) -> Result<BigDecimal, DecimalMathError> {
    if value.is_zero() {
        return Ok(BigDecimal::zero());
    }

    let squared = working.mul(value, value);
    let mut term = value.clone();
    let mut sum = value.clone();
    let mut subtract = true;

    for index in 1..=working.max_iterations {
        term = working.mul(&term, &squared);
        let index = i64::try_from(index).map_err(|_| DecimalMathError::ConvergenceLimit)?;
        let denominator = index
            .checked_mul(2)
            .and_then(|value| value.checked_add(1))
            .ok_or(DecimalMathError::ConvergenceLimit)?;
        let contribution = working.div(&term, &BigDecimal::from(denominator))?;
        sum = if subtract {
            working.sub(&sum, &contribution)
        } else {
            working.add(&sum, &contribution)
        };
        if working.below_epsilon(&contribution) {
            return Ok(sum);
        }
        subtract = !subtract;
    }

    Err(DecimalMathError::ConvergenceLimit)
}

fn raw_atanh_log(
    value: &BigDecimal,
    working: &WorkingContext,
) -> Result<BigDecimal, DecimalMathError> {
    let one = BigDecimal::one();
    let numerator = working.sub(value, &one);
    if numerator.is_zero() {
        return Ok(BigDecimal::zero());
    }
    let denominator = working.add(value, &one);
    let z = working.div(&numerator, &denominator)?;
    let squared = working.mul(&z, &z);
    let mut term = z.clone();
    let mut sum = z;

    for index in 1..=working.max_iterations {
        term = working.mul(&term, &squared);
        let index = i64::try_from(index).map_err(|_| DecimalMathError::ConvergenceLimit)?;
        let denominator = index
            .checked_mul(2)
            .and_then(|value| value.checked_add(1))
            .ok_or(DecimalMathError::ConvergenceLimit)?;
        let contribution = working.div(&term, &BigDecimal::from(denominator))?;
        sum = working.add(&sum, &contribution);
        if working.below_epsilon(&contribution) {
            return Ok(working.mul(&sum, &BigDecimal::from(2_i64)));
        }
    }

    Err(DecimalMathError::ConvergenceLimit)
}

fn raw_ln(value: &BigDecimal, working: &WorkingContext) -> Result<BigDecimal, DecimalMathError> {
    if value.is_zero() || value.is_negative() {
        return Err(DecimalMathError::LogarithmDomain);
    }

    let exponent = raw_decimal_exponent(value)?;
    let power = raw_ten_to(exponent)?;
    let mantissa = working.div(value, &power)?;
    let mantissa_log = raw_atanh_log(&mantissa, working)?;
    if exponent == 0 {
        return Ok(mantissa_log);
    }

    let ten = raw_ten_to(1)?;
    let ln_ten = raw_atanh_log(&ten, working)?;
    let exponent = BigDecimal::from(exponent);
    Ok(working.add(&mantissa_log, &working.mul(&exponent, &ln_ten)))
}

fn raw_exp_series(
    value: &BigDecimal,
    working: &WorkingContext,
) -> Result<BigDecimal, DecimalMathError> {
    let mut term = BigDecimal::one();
    let mut sum = BigDecimal::one();

    for index in 1..=working.max_iterations {
        let index = i64::try_from(index).map_err(|_| DecimalMathError::ConvergenceLimit)?;
        term = working.div(&working.mul(&term, value), &BigDecimal::from(index))?;
        sum = working.add(&sum, &term);
        if working.below_epsilon(&term) {
            return Ok(sum);
        }
    }

    Err(DecimalMathError::ConvergenceLimit)
}

fn raw_exp(value: &BigDecimal, working: &WorkingContext) -> Result<BigDecimal, DecimalMathError> {
    let ten = raw_ten_to(1)?;
    let ln_ten = raw_atanh_log(&ten, working)?;
    let quotient = working.div(value, &ln_ten)?;
    let mut exponent = checked_math_exponent(raw_floor_to_i64(&quotient)?)?;
    let mut reduced = working.sub(value, &working.mul(&BigDecimal::from(exponent), &ln_ten));

    // The quotient is calculated at a bounded precision, so normalize the
    // reduction deterministically in case it landed just outside [0, ln(10)).
    for _ in 0..4 {
        if reduced.is_negative() {
            exponent = checked_math_exponent(
                exponent
                    .checked_sub(1)
                    .ok_or(DecimalMathError::ExponentOutOfRange)?,
            )?;
            reduced = working.add(&reduced, &ln_ten);
        } else if reduced >= ln_ten {
            exponent = checked_math_exponent(
                exponent
                    .checked_add(1)
                    .ok_or(DecimalMathError::ExponentOutOfRange)?,
            )?;
            reduced = working.sub(&reduced, &ln_ten);
        } else {
            break;
        }
    }
    if reduced.is_negative() || reduced >= ln_ten {
        return Err(DecimalMathError::ConvergenceLimit);
    }

    let series = raw_exp_series(&reduced, working)?;
    Ok(working.mul(&series, &raw_ten_to(exponent)?))
}

fn raw_log10(value: &BigDecimal, working: &WorkingContext) -> Result<BigDecimal, DecimalMathError> {
    let ten = raw_ten_to(1)?;
    let ln_ten = raw_atanh_log(&ten, working)?;
    working.div(&raw_ln(value, working)?, &ln_ten)
}

fn raw_log2(value: &BigDecimal, working: &WorkingContext) -> Result<BigDecimal, DecimalMathError> {
    let two = BigDecimal::from(2_i64);
    let ln_two = raw_ln(&two, working)?;
    working.div(&raw_ln(value, working)?, &ln_two)
}

fn raw_log(
    value: &BigDecimal,
    base: &BigDecimal,
    working: &WorkingContext,
) -> Result<BigDecimal, DecimalMathError> {
    if base.is_zero() || base.is_negative() || base == &BigDecimal::one() {
        return Err(DecimalMathError::LogarithmBaseDomain);
    }
    working.div(&raw_ln(value, working)?, &raw_ln(base, working)?)
}

fn raw_pow10(value: &BigDecimal, working: &WorkingContext) -> Result<BigDecimal, DecimalMathError> {
    let ten = raw_ten_to(1)?;
    let ln_ten = raw_atanh_log(&ten, working)?;
    raw_exp(&working.mul(value, &ln_ten), working)
}

fn raw_exp2(value: &BigDecimal, working: &WorkingContext) -> Result<BigDecimal, DecimalMathError> {
    let two = BigDecimal::from(2_i64);
    let ln_two = raw_ln(&two, working)?;
    raw_exp(&working.mul(value, &ln_two), working)
}

fn raw_pow(
    base: &BigDecimal,
    exponent: &BigDecimal,
    working: &WorkingContext,
) -> Result<BigDecimal, DecimalMathError> {
    if base.is_zero() || base.is_negative() {
        return Err(DecimalMathError::PowerDomain);
    }
    raw_exp(&working.mul(exponent, &raw_ln(base, working)?), working)
}

fn raw_pi(working: &WorkingContext) -> Result<BigDecimal, DecimalMathError> {
    let atan_fifth = raw_atan(
        &working.div(&BigDecimal::one(), &BigDecimal::from(5_i64))?,
        working,
    )?;
    let atan_two_hundred_thirty_ninth = raw_atan(
        &working.div(&BigDecimal::one(), &BigDecimal::from(239_i64))?,
        working,
    )?;
    Ok(working.sub(
        &working.mul(&BigDecimal::from(16_i64), &atan_fifth),
        &working.mul(&BigDecimal::from(4_i64), &atan_two_hundred_thirty_ninth),
    ))
}

fn raw_sqrt(value: &BigDecimal, working: &WorkingContext) -> Result<BigDecimal, DecimalMathError> {
    if value.is_negative() {
        return Err(DecimalMathError::NegativeSquareRoot);
    }
    if value.is_zero() {
        return Ok(BigDecimal::zero());
    }

    let exponent = raw_decimal_exponent(value)?;
    let seed_exponent = exponent.div_euclid(2);
    let mut estimate = raw_ten_to(seed_exponent)?;
    let two = BigDecimal::from(2_i64);
    for _ in 0..working.max_iterations {
        let next = working.div(
            &working.add(&estimate, &working.div(value, &estimate)?),
            &two,
        )?;
        if next == estimate {
            return Ok(next);
        }
        estimate = next;
    }
    Err(DecimalMathError::ConvergenceLimit)
}

// Exact non-negative binary powers are inexpensive at this size and avoid a
// transcendental round-trip for common calculator inputs such as `exp2(10)`.
const MAX_EXACT_BINARY_EXPONENT: i32 = 16_384;
const MAX_ROOT_DEGREE: i32 = 4_096;

fn raw_powi(
    value: &BigDecimal,
    exponent: u32,
    working: &WorkingContext,
) -> Result<BigDecimal, DecimalMathError> {
    let mut exponent = exponent;
    let mut base = value.clone();
    let mut result = BigDecimal::one();
    while exponent > 0 {
        if exponent & 1 == 1 {
            result = working.mul(&result, &base);
        }
        exponent >>= 1;
        if exponent > 0 {
            base = working.mul(&base, &base);
        }
    }
    Ok(result)
}

fn raw_nth_root(
    value: &BigDecimal,
    degree: i32,
    working: &WorkingContext,
) -> Result<BigDecimal, DecimalMathError> {
    if !(1..=MAX_ROOT_DEGREE).contains(&degree) {
        return Err(DecimalMathError::RootDegree);
    }
    if value.is_zero() {
        return Ok(BigDecimal::zero());
    }

    let negative = value.is_negative();
    if negative && degree % 2 == 0 {
        return Err(DecimalMathError::NegativeEvenRoot);
    }
    let radicand = value.abs();
    let exponent = raw_decimal_exponent(&radicand)?;
    let seed_exponent = exponent.div_euclid(i64::from(degree));
    let mut estimate = raw_ten_to(seed_exponent)?;
    let degree_decimal = BigDecimal::from(i64::from(degree));
    let degree_minus_one = BigDecimal::from(i64::from(degree - 1));
    let power = u32::try_from(degree - 1).map_err(|_| DecimalMathError::RootDegree)?;

    for _ in 0..working.max_iterations {
        let denominator = raw_powi(&estimate, power, working)?;
        let correction = working.div(&radicand, &denominator)?;
        let next = working.div(
            &working.add(&working.mul(&degree_minus_one, &estimate), &correction),
            &degree_decimal,
        )?;
        if next == estimate {
            return Ok(if negative { -next } else { next });
        }
        estimate = next;
    }

    Err(DecimalMathError::ConvergenceLimit)
}

fn raw_reduce_trig(
    value: &BigDecimal,
    working: &WorkingContext,
) -> Result<(BigDecimal, BigDecimal), DecimalMathError> {
    let pi = raw_pi(working)?;
    let two_pi = working.mul(&BigDecimal::from(2_i64), &pi);
    let quotient = raw_floor_to_i64(&working.div(value, &two_pi)?)?;
    let mut reduced = working.sub(value, &working.mul(&BigDecimal::from(quotient), &two_pi));

    // The quotient is rounded at the working precision. Correct its residual
    // into a compact, deterministic interval before evaluating a series.
    for _ in 0..4 {
        if reduced > pi {
            reduced = working.sub(&reduced, &two_pi);
        } else if reduced < -pi.clone() {
            reduced = working.add(&reduced, &two_pi);
        } else {
            return Ok((reduced, pi));
        }
    }
    Err(DecimalMathError::ConvergenceLimit)
}

fn raw_sin_series(
    value: &BigDecimal,
    working: &WorkingContext,
) -> Result<BigDecimal, DecimalMathError> {
    let squared = working.mul(value, value);
    let mut term = value.clone();
    let mut sum = value.clone();
    for index in 1..=working.max_iterations {
        let index = i64::try_from(index).map_err(|_| DecimalMathError::ConvergenceLimit)?;
        let denominator = index
            .checked_mul(2)
            .and_then(|value| value.checked_mul(value.checked_add(1)?))
            .ok_or(DecimalMathError::ConvergenceLimit)?;
        let multiplied = working.mul(&term, &squared);
        term = -working.div(&multiplied, &BigDecimal::from(denominator))?;
        sum = working.add(&sum, &term);
        if working.below_epsilon(&term) {
            return Ok(sum);
        }
    }
    Err(DecimalMathError::ConvergenceLimit)
}

fn raw_cos_series(
    value: &BigDecimal,
    working: &WorkingContext,
) -> Result<BigDecimal, DecimalMathError> {
    let squared = working.mul(value, value);
    let mut term = BigDecimal::one();
    let mut sum = BigDecimal::one();
    for index in 1..=working.max_iterations {
        let index = i64::try_from(index).map_err(|_| DecimalMathError::ConvergenceLimit)?;
        let denominator = index
            .checked_mul(2)
            .and_then(|value| value.checked_mul(value.checked_sub(1)?))
            .ok_or(DecimalMathError::ConvergenceLimit)?;
        let multiplied = working.mul(&term, &squared);
        term = -working.div(&multiplied, &BigDecimal::from(denominator))?;
        sum = working.add(&sum, &term);
        if working.below_epsilon(&term) {
            return Ok(sum);
        }
    }
    Err(DecimalMathError::ConvergenceLimit)
}

fn raw_sin_cos(
    value: &BigDecimal,
    working: &WorkingContext,
) -> Result<(BigDecimal, BigDecimal), DecimalMathError> {
    let (reduced, pi) = raw_reduce_trig(value, working)?;
    let half_pi = working.div(&pi, &BigDecimal::from(2_i64))?;
    let quarter_pi = working.div(&half_pi, &BigDecimal::from(2_i64))?;
    let negative_sine = reduced.is_negative();
    let mut magnitude = reduced.abs();
    let negative_cosine = magnitude > half_pi;
    if negative_cosine {
        magnitude = working.sub(&pi, &magnitude);
    }

    let (sine, cosine) = if magnitude > quarter_pi {
        let complement = working.sub(&half_pi, &magnitude);
        (
            raw_cos_series(&complement, working)?,
            raw_sin_series(&complement, working)?,
        )
    } else {
        (
            raw_sin_series(&magnitude, working)?,
            raw_cos_series(&magnitude, working)?,
        )
    };
    let sine = if negative_sine { -sine } else { sine };
    let cosine = if negative_cosine { -cosine } else { cosine };
    Ok((sine, cosine))
}

fn raw_sin(value: &BigDecimal, working: &WorkingContext) -> Result<BigDecimal, DecimalMathError> {
    raw_sin_cos(value, working).map(|(sine, _)| sine)
}

fn raw_cos(value: &BigDecimal, working: &WorkingContext) -> Result<BigDecimal, DecimalMathError> {
    raw_sin_cos(value, working).map(|(_, cosine)| cosine)
}

fn raw_tan(value: &BigDecimal, working: &WorkingContext) -> Result<BigDecimal, DecimalMathError> {
    let (sine, cosine) = raw_sin_cos(value, working)?;
    if working.below_epsilon(&cosine) {
        return Err(DecimalMathError::TangentPole);
    }
    working.div(&sine, &cosine)
}

fn raw_atan_reduced(
    value: &BigDecimal,
    working: &WorkingContext,
) -> Result<BigDecimal, DecimalMathError> {
    if value.is_zero() {
        return Ok(BigDecimal::zero());
    }
    let negative = value.is_negative();
    let magnitude = value.abs();
    let one = BigDecimal::one();
    let half = working.div(&one, &BigDecimal::from(2_i64))?;
    let pi = raw_pi(working)?;
    let result = if magnitude > one {
        let inverse = working.div(&one, &magnitude)?;
        let half_pi = working.div(&pi, &BigDecimal::from(2_i64))?;
        working.sub(&half_pi, &raw_atan_reduced(&inverse, working)?)
    } else if magnitude >= half {
        let transformed = working.div(
            &working.sub(&magnitude, &one),
            &working.add(&magnitude, &one),
        )?;
        let quarter_pi = working.div(&pi, &BigDecimal::from(4_i64))?;
        working.add(&quarter_pi, &raw_atan(&transformed, working)?)
    } else {
        raw_atan(&magnitude, working)?
    };
    Ok(if negative { -result } else { result })
}

fn raw_asin(value: &BigDecimal, working: &WorkingContext) -> Result<BigDecimal, DecimalMathError> {
    let one = BigDecimal::one();
    if value > &one || value < &-one.clone() {
        return Err(DecimalMathError::TrigonometricDomain);
    }
    let half_pi = working.div(&raw_pi(working)?, &BigDecimal::from(2_i64))?;
    if value == &one {
        return Ok(half_pi);
    }
    if value == &-one.clone() {
        return Ok(-half_pi);
    }
    let denominator = raw_sqrt(&working.sub(&one, &working.mul(value, value)), working)?;
    raw_atan_reduced(&working.div(value, &denominator)?, working)
}

fn raw_acos(value: &BigDecimal, working: &WorkingContext) -> Result<BigDecimal, DecimalMathError> {
    let half_pi = working.div(&raw_pi(working)?, &BigDecimal::from(2_i64))?;
    Ok(working.sub(&half_pi, &raw_asin(value, working)?))
}

fn raw_sinh(value: &BigDecimal, working: &WorkingContext) -> Result<BigDecimal, DecimalMathError> {
    let positive = raw_exp(value, working)?;
    let negative = raw_exp(&-value.clone(), working)?;
    working.div(&working.sub(&positive, &negative), &BigDecimal::from(2_i64))
}

fn raw_cosh(value: &BigDecimal, working: &WorkingContext) -> Result<BigDecimal, DecimalMathError> {
    let positive = raw_exp(value, working)?;
    let negative = raw_exp(&-value.clone(), working)?;
    working.div(&working.add(&positive, &negative), &BigDecimal::from(2_i64))
}

fn raw_tanh(value: &BigDecimal, working: &WorkingContext) -> Result<BigDecimal, DecimalMathError> {
    if value.is_zero() {
        return Ok(BigDecimal::zero());
    }
    let negative = value.is_negative();
    let exponent = working.mul(&BigDecimal::from(-2_i64), &value.abs());
    let small = match raw_exp(&exponent, working) {
        Ok(value) => value,
        Err(DecimalMathError::ExponentOutOfRange) => BigDecimal::zero(),
        Err(error) => return Err(error),
    };
    let one = BigDecimal::one();
    let result = working.div(&working.sub(&one, &small), &working.add(&one, &small))?;
    Ok(if negative { -result } else { result })
}

fn round_quotient(sign: Sign, quotient: BigInt, remainder: BigInt, divisor: BigInt) -> BigInt {
    let twice_remainder = remainder * 2_u8;
    let rounds_away = twice_remainder > divisor
        || (twice_remainder == divisor && (&quotient % 2_u8).abs() == BigInt::one());
    if !rounds_away {
        return quotient;
    }
    match sign {
        Sign::Minus => quotient - BigInt::one(),
        Sign::NoSign | Sign::Plus => quotient + BigInt::one(),
    }
}

fn pow10(exponent: usize) -> BigInt {
    BigInt::from(10_u8).pow(u32::try_from(exponent).expect("decimal exponent is bounded"))
}

impl From<i64> for Decimal {
    fn from(value: i64) -> Self {
        Self::rounded(BigDecimal::from(value))
    }
}

impl From<i32> for Decimal {
    fn from(value: i32) -> Self {
        Self::from(i64::from(value))
    }
}

impl From<u32> for Decimal {
    fn from(value: u32) -> Self {
        Self::from(u64::from(value))
    }
}

impl From<u64> for Decimal {
    fn from(value: u64) -> Self {
        Self::rounded(BigDecimal::from(value))
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.canonical())
    }
}

impl Serialize for Decimal {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.canonical())
    }
}

impl<'de> Deserialize<'de> for Decimal {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(|_| serde::de::Error::custom("invalid decimal"))
    }
}

#[cfg(test)]
mod tests {
    use super::{Decimal, DecimalContext, DecimalMathError};

    #[test]
    fn canonicalizes_and_uses_half_even() {
        assert_eq!(Decimal::parse("001.2300").unwrap().canonical(), "1.23");
        assert_eq!(
            Decimal::parse("2.5").unwrap().round_places(0).canonical(),
            "2"
        );
        assert_eq!(
            Decimal::parse("3.5").unwrap().round_places(0).canonical(),
            "4"
        );
        assert_eq!(
            Decimal::parse("-2.5").unwrap().round_places(0).canonical(),
            "-2"
        );
    }

    #[test]
    fn rounds_to_thirty_four_significant_digits() {
        let value = Decimal::parse("1.23456789012345678901234567890123456").unwrap();
        assert_eq!(value.canonical(), "1.234567890123456789012345678901235");
    }

    #[test]
    fn uses_scientific_notation_for_extreme_scales() {
        let value = Decimal::parse("1e999999").unwrap();
        assert_eq!(value.canonical(), "1e999999");
        assert!(value.canonical().len() < 32);
        assert_eq!(value.to_i32_exact(), None);
    }

    #[test]
    fn builds_exact_scientific_si_prefix_factors() {
        assert_eq!(
            Decimal::ten_to(30).unwrap(),
            Decimal::parse("1e30").unwrap()
        );
        assert_eq!(
            Decimal::ten_to(-30).unwrap(),
            Decimal::parse("1e-30").unwrap()
        );
        assert_eq!(
            Decimal::scientific(602_214_076, 15).unwrap(),
            Decimal::parse("6.02214076e23").unwrap()
        );
        assert_eq!(
            Decimal::ten_to(Decimal::MAX_SCIENTIFIC_EXPONENT + 1),
            Err(DecimalMathError::ExponentOutOfRange)
        );
    }

    #[test]
    fn explicit_division_does_not_depend_on_bigdecimal_defaults() {
        assert_eq!(
            Decimal::one()
                .checked_div(&Decimal::from(3_i64))
                .unwrap()
                .canonical(),
            "0.3333333333333333333333333333333333"
        );
        assert_eq!(
            Decimal::one().checked_div(&Decimal::zero()),
            Err(DecimalMathError::DivisionByZero)
        );
    }

    #[test]
    fn deterministic_transcendentals_produce_decimal128_results() {
        assert_eq!(
            Decimal::pi().unwrap().canonical(),
            "3.141592653589793238462643383279503"
        );
        assert_eq!(
            Decimal::from(10_i64).ln().unwrap().canonical(),
            "2.302585092994045684017991454684364"
        );
        assert_eq!(
            Decimal::one().exp().unwrap().canonical(),
            "2.718281828459045235360287471352662"
        );
        assert_eq!(
            Decimal::from(1_000_i64).log10().unwrap(),
            Decimal::from(3_i64)
        );
        assert_eq!(
            Decimal::from(3_i64).pow10().unwrap(),
            Decimal::from(1_000_i64)
        );
    }

    #[test]
    fn math_helpers_enforce_domains_and_limits() {
        assert_eq!(Decimal::zero().ln(), Err(DecimalMathError::LogarithmDomain));
        assert_eq!(
            Decimal::from(-1_i64).log10(),
            Err(DecimalMathError::LogarithmDomain)
        );
        assert_eq!(
            DecimalContext::new(0, 100).pi(),
            Err(DecimalMathError::InvalidContext)
        );
        assert_eq!(
            DecimalContext::new(8, 1).pi(),
            Err(DecimalMathError::ConvergenceLimit)
        );
    }

    #[test]
    fn square_root_uses_the_explicit_context() {
        assert_eq!(
            Decimal::from(2_i64).sqrt_result().unwrap().canonical(),
            "1.414213562373095048801688724209698"
        );
        assert_eq!(
            Decimal::from(-1_i64).sqrt_result(),
            Err(DecimalMathError::NegativeSquareRoot)
        );
    }

    #[test]
    fn extended_logs_exponentials_and_powers_are_decimal_deterministic() {
        assert_eq!(Decimal::from(8_i64).log2().unwrap(), Decimal::from(3_i64));
        assert_eq!(
            Decimal::from(100_i64).log(&Decimal::from(10_i64)).unwrap(),
            Decimal::from(2_i64)
        );
        assert_eq!(
            Decimal::from(10_i64).exp2().unwrap(),
            Decimal::from(1_024_i64)
        );
        assert_eq!(
            Decimal::from(2_i64).exp10().unwrap(),
            Decimal::from(100_i64)
        );
        assert_eq!(
            Decimal::from(9_i64)
                .pow(&Decimal::ratio(1, 2).unwrap())
                .unwrap(),
            Decimal::from(3_i64)
        );
        assert_eq!(
            Decimal::from(-1_i64).pow(&Decimal::from(2_i64)),
            Err(DecimalMathError::PowerDomain)
        );
        assert_eq!(
            Decimal::from(8_i64).log(&Decimal::one()),
            Err(DecimalMathError::LogarithmBaseDomain)
        );
    }

    #[test]
    fn roots_are_real_and_bounded() {
        assert_eq!(Decimal::from(27_i64).cbrt().unwrap(), Decimal::from(3_i64));
        assert_eq!(Decimal::from(-8_i64).cbrt().unwrap(), Decimal::from(-2_i64));
        assert_eq!(
            Decimal::from(81_i64).root(&Decimal::from(4_i64)).unwrap(),
            Decimal::from(3_i64)
        );
        assert_eq!(
            Decimal::from(-16_i64).root(&Decimal::from(2_i64)),
            Err(DecimalMathError::NegativeEvenRoot)
        );
        assert_eq!(
            Decimal::from(16_i64).root(&Decimal::zero()),
            Err(DecimalMathError::RootDegree)
        );
    }

    #[test]
    fn trigonometric_and_hyperbolic_basics_are_deterministic() {
        let zero = Decimal::zero();
        assert_eq!(zero.sin().unwrap(), Decimal::zero());
        assert_eq!(zero.cos().unwrap(), Decimal::one());
        assert_eq!(zero.tan().unwrap(), Decimal::zero());
        assert_eq!(zero.sinh().unwrap(), Decimal::zero());
        assert_eq!(zero.cosh().unwrap(), Decimal::one());
        assert_eq!(zero.tanh().unwrap(), Decimal::zero());
        assert_eq!(
            Decimal::one().atan().unwrap().canonical(),
            "0.7853981633974483096156608458198757"
        );
        assert_eq!(
            Decimal::one().asin().unwrap().canonical(),
            "1.570796326794896619231321691639751"
        );
        assert_eq!(
            Decimal::from(2_i64).asin(),
            Err(DecimalMathError::TrigonometricDomain)
        );
    }

    #[test]
    fn statistics_use_refined_decimal_math_and_r7_percentiles() {
        let values = [
            Decimal::from(1_i64),
            Decimal::from(2_i64),
            Decimal::from(3_i64),
        ];
        assert_eq!(
            Decimal::statistics_sum(&values).unwrap(),
            Decimal::from(6_i64)
        );
        assert_eq!(
            Decimal::statistics_mean(&values).unwrap(),
            Decimal::from(2_i64)
        );
        assert_eq!(
            Decimal::statistics_median(&values).unwrap(),
            Decimal::from(2_i64)
        );
        assert_eq!(
            Decimal::statistics_variance(&values, false)
                .unwrap()
                .canonical(),
            "0.6666666666666666666666666666666667"
        );
        assert_eq!(
            Decimal::statistics_variance(&values, true).unwrap(),
            Decimal::from(1_i64)
        );
        assert_eq!(
            Decimal::statistics_stddev(&values, true).unwrap(),
            Decimal::from(1_i64)
        );

        let percentile_values = [
            Decimal::from(1_i64),
            Decimal::from(2_i64),
            Decimal::from(3_i64),
            Decimal::from(4_i64),
        ];
        assert_eq!(
            Decimal::statistics_percentile(&percentile_values, &Decimal::from(90_i64))
                .unwrap()
                .canonical(),
            "3.7"
        );
        assert_eq!(Decimal::statistics_sum(&[]).unwrap(), Decimal::zero());
    }

    #[test]
    fn statistics_canonicalize_reduction_order_before_refinement() {
        let first = [
            Decimal::parse("1e34").unwrap(),
            Decimal::one(),
            Decimal::parse("-1e34").unwrap(),
        ];
        let second = [
            Decimal::parse("-1e34").unwrap(),
            Decimal::parse("1e34").unwrap(),
            Decimal::one(),
        ];
        assert_eq!(
            Decimal::statistics_sum(&first).unwrap(),
            Decimal::statistics_sum(&second).unwrap()
        );
        assert_eq!(Decimal::statistics_sum(&first).unwrap(), Decimal::one());
    }
}
