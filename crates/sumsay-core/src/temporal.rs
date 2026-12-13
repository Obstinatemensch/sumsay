//! Deterministic temporal primitives for the calculator profile.
//!
//! This module deliberately never reads the system clock or system time-zone
//! configuration. A runtime resolves those inputs once, then supplies a
//! serializable [`TemporalContext`]. Time-zone lookup always uses Jiff's
//! embedded IANA database, making a calculation independent of the host's
//! zoneinfo files.

use std::{fmt, str::FromStr};

use jiff::{
    Span as JiffSpan, Timestamp,
    civil::{Date, DateTime},
    tz::{TimeZone, TimeZoneDatabase},
};
use serde::{Deserialize, Serialize};

/// The IANA time-zone database version compiled into this SumSay build.
///
/// The value is recorded with a temporal evaluation context so callers can
/// detect a replay against different time-zone rules.
#[must_use]
pub fn bundled_tzdb_version() -> &'static str {
    jiff_tzdb::VERSION.unwrap_or("unknown")
}

/// Version of SumSay's deliberately small, offline place-name catalog.
///
/// This catalog is separate from the IANA data version. IANA controls the
/// rules for a zone after it has been selected; this version records the
/// human-friendly spelling rules used to select it. The resolver never does
/// geocoding, network lookups, or host locale inspection.
pub const PLACE_ALIAS_CATALOG_VERSION: &str = "sumsay-place-aliases-2026-v3";

/// A deterministic temporal error intended for conversion into an evaluator
/// diagnostic by a higher layer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TemporalError {
    /// A civil ISO date was invalid or not in canonical ISO form.
    InvalidDate { input: String },
    /// A local ISO datetime was invalid or not in canonical ISO form.
    InvalidDateTime { input: String },
    /// An RFC 3339 timestamp was invalid.
    InvalidTimestamp { input: String },
    /// A supplied time-zone name was not an exact IANA identifier in the
    /// bundled database.
    InvalidTimeZone { name: String },
    /// A human-friendly place name did not match the bundled alias catalog
    /// or an exact canonical IANA name.
    UnknownTimeZone { name: String },
    /// A human-friendly place name intentionally maps to more than one
    /// possible IANA zone. Callers must ask for an explicit place or zone
    /// instead of guessing.
    AmbiguousTimeZone {
        /// The original user-supplied place spelling.
        name: String,
        /// Canonical IANA names that the user can choose between.
        candidates: Vec<String>,
    },
    /// The timestamp could not be represented by Jiff.
    TimestampOutOfRange,
    /// Fixed-second temporal arithmetic overflowed the supported range.
    ArithmeticOverflow,
    /// Calendar-aware arithmetic exceeded Jiff's representable civil range.
    CalendarArithmeticOverflow,
    /// A calendar-only date can only be adjusted by a whole number of days.
    DateDurationRequiresWholeDays,
    /// A whole-second duration cannot represent a sub-second difference.
    SubsecondDifference,
    /// Recorded time-zone data differs from the bundled rules in this build.
    TzdbVersionMismatch { expected: String, actual: String },
}

impl fmt::Display for TemporalError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDate { input } => write!(formatter, "invalid ISO date `{input}`"),
            Self::InvalidDateTime { input } => {
                write!(formatter, "invalid local ISO datetime `{input}`")
            }
            Self::InvalidTimestamp { input } => {
                write!(formatter, "invalid RFC 3339 timestamp `{input}`")
            }
            Self::InvalidTimeZone { name } => {
                write!(formatter, "invalid IANA time zone `{name}`")
            }
            Self::UnknownTimeZone { name } => {
                write!(formatter, "unknown time zone or place `{name}`")
            }
            Self::AmbiguousTimeZone { name, candidates } => write!(
                formatter,
                "ambiguous time zone or place `{name}`; use one of: {}",
                candidates.join(", ")
            ),
            Self::TimestampOutOfRange => formatter.write_str("timestamp is out of range"),
            Self::ArithmeticOverflow => {
                formatter.write_str("fixed-second temporal arithmetic overflowed")
            }
            Self::CalendarArithmeticOverflow => {
                formatter.write_str("calendar-aware temporal arithmetic overflowed")
            }
            Self::DateDurationRequiresWholeDays => {
                formatter.write_str("date arithmetic requires a whole number of 86,400-second days")
            }
            Self::SubsecondDifference => formatter
                .write_str("whole-second duration cannot represent a sub-second difference"),
            Self::TzdbVersionMismatch { expected, actual } => write!(
                formatter,
                "time-zone database version mismatch: recorded `{expected}`, bundled `{actual}`"
            ),
        }
    }
}

impl std::error::Error for TemporalError {}

/// How [`resolve_place`] selected a time zone.
///
/// `Iana` is deliberately strict: it is accepted only when the input is an
/// exact canonical IANA identifier from the bundled database. `Alias` means a
/// documented SumSay convenience spelling selected from the versioned local
/// catalog. `TzdbName` means a unique city-like final component derived from
/// an already bundled canonical IANA identifier.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeZoneResolutionSource {
    /// Exact canonical IANA input such as `Asia/Kolkata`.
    #[default]
    Iana,
    /// A case-insensitive, whitespace-normalized local place alias.
    Alias,
    /// A unique, normalized final component of a canonical bundled IANA name,
    /// such as `Shanghai` from `Asia/Shanghai`.
    TzdbName,
}

/// A resolved time zone together with the catalog provenance used to select
/// it. Persisting this value is optional, but it lets callers explain a
/// historical human-friendly input without re-resolving it under a newer
/// catalog.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ResolvedTimeZone {
    canonical_name: String,
    #[serde(default)]
    source: TimeZoneResolutionSource,
    #[serde(default = "place_alias_catalog_version_owned")]
    catalog_version: String,
}

impl ResolvedTimeZone {
    /// The exact canonical IANA name that should be used for temporal
    /// arithmetic and persisted display values.
    #[must_use]
    pub fn canonical_name(&self) -> &str {
        &self.canonical_name
    }

    /// Whether this result came from an exact IANA name or a local alias.
    #[must_use]
    pub const fn source(&self) -> TimeZoneResolutionSource {
        self.source
    }

    /// Version of the place-alias catalog used for this resolution.
    #[must_use]
    pub fn catalog_version(&self) -> &str {
        &self.catalog_version
    }
}

/// A documented, offline human-friendly place spelling.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlaceAlias {
    name: &'static str,
    canonical_time_zone: &'static str,
}

impl PlaceAlias {
    /// The accepted human-friendly spelling.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The canonical IANA zone selected by this spelling.
    #[must_use]
    pub const fn canonical_time_zone(&self) -> &'static str {
        self.canonical_time_zone
    }
}

#[derive(Clone, Copy, Debug)]
struct AmbiguousPlaceAlias {
    name: &'static str,
    candidates: &'static [&'static str],
}

/// Return the complete, deliberately small alias catalog bundled with this
/// build. It is suitable for UI suggestions and parser phrase matching.
///
/// Alias matching is case-insensitive and collapses whitespace, but it never
/// uses fuzzy matching or a remote geocoder. Canonical IANA input remains
/// exact and case-sensitive.
#[must_use]
pub fn place_aliases() -> &'static [PlaceAlias] {
    PLACE_ALIASES
}

/// Resolve a human-friendly place alias or an exact canonical IANA zone.
///
/// An exact canonical IANA name wins before alias lookup. This means
/// `Asia/Kolkata` is always accepted, while `asia/kolkata` remains invalid
/// rather than being silently normalized. Next, SumSay checks its small
/// curated compatibility catalog. Finally, it derives a city-like name from
/// the final component of the already embedded IANA database: `Shanghai`
/// resolves to `Asia/Shanghai`, but a zero- or multi-match name never guesses.
/// This is deliberately not a geocoder, so it does not add non-IANA cities or
/// country-wide aliases. Ambiguous abbreviations such as `IST` deliberately
/// fail with [`TemporalError::AmbiguousTimeZone`].
pub fn resolve_place(input: impl AsRef<str>) -> Result<ResolvedTimeZone, TemporalError> {
    let original = input.as_ref();
    let trimmed = original.trim();
    if trimmed.is_empty() {
        return Err(TemporalError::UnknownTimeZone {
            name: original.to_owned(),
        });
    }

    if let Ok((_, canonical_name)) = bundled_time_zone(trimmed) {
        return Ok(ResolvedTimeZone {
            canonical_name,
            source: TimeZoneResolutionSource::Iana,
            catalog_version: place_alias_catalog_version_owned(),
        });
    }

    let normalized = normalize_place_name(trimmed);
    if let Some(alias) = PLACE_ALIASES
        .iter()
        .find(|alias| normalize_place_name(alias.name) == normalized)
    {
        let (_, canonical_name) = bundled_time_zone(alias.canonical_time_zone)?;
        return Ok(ResolvedTimeZone {
            canonical_name,
            source: TimeZoneResolutionSource::Alias,
            catalog_version: place_alias_catalog_version_owned(),
        });
    }

    if let Some(alias) = AMBIGUOUS_PLACE_ALIASES
        .iter()
        .find(|alias| normalize_place_name(alias.name) == normalized)
    {
        return Err(TemporalError::AmbiguousTimeZone {
            name: original.to_owned(),
            candidates: alias
                .candidates
                .iter()
                .map(|candidate| (*candidate).to_owned())
                .collect(),
        });
    }

    let candidates = derived_tzdb_place_candidates(&normalized);
    match candidates.as_slice() {
        [] => {}
        [canonical_name] => {
            return Ok(ResolvedTimeZone {
                canonical_name: canonical_name.clone(),
                source: TimeZoneResolutionSource::TzdbName,
                catalog_version: place_alias_catalog_version_owned(),
            });
        }
        _ => {
            return Err(TemporalError::AmbiguousTimeZone {
                name: original.to_owned(),
                candidates,
            });
        }
    }

    Err(TemporalError::UnknownTimeZone {
        name: original.to_owned(),
    })
}

const PLACE_ALIASES: &[PlaceAlias] = &[
    PlaceAlias {
        name: "Kolkata",
        canonical_time_zone: "Asia/Kolkata",
    },
    PlaceAlias {
        name: "Calcutta",
        canonical_time_zone: "Asia/Kolkata",
    },
    PlaceAlias {
        name: "New York",
        canonical_time_zone: "America/New_York",
    },
    PlaceAlias {
        name: "NYC",
        canonical_time_zone: "America/New_York",
    },
    PlaceAlias {
        name: "London",
        canonical_time_zone: "Europe/London",
    },
    PlaceAlias {
        name: "Tokyo",
        canonical_time_zone: "Asia/Tokyo",
    },
    PlaceAlias {
        name: "Madrid",
        canonical_time_zone: "Europe/Madrid",
    },
    PlaceAlias {
        name: "India",
        canonical_time_zone: "Asia/Kolkata",
    },
    PlaceAlias {
        name: "UTC",
        canonical_time_zone: "UTC",
    },
    // `GMT` is an exact canonical bundled identifier and therefore wins the
    // exact-IANA check before this compatibility entry is consulted. Keeping
    // it listed still makes the supported compatibility vocabulary explicit.
    PlaceAlias {
        name: "GMT",
        canonical_time_zone: "GMT",
    },
    PlaceAlias {
        name: "Berlin",
        canonical_time_zone: "Europe/Berlin",
    },
    PlaceAlias {
        name: "Paris",
        canonical_time_zone: "Europe/Paris",
    },
    PlaceAlias {
        name: "Singapore",
        canonical_time_zone: "Asia/Singapore",
    },
    PlaceAlias {
        name: "Dubai",
        canonical_time_zone: "Asia/Dubai",
    },
    PlaceAlias {
        name: "Sydney",
        canonical_time_zone: "Australia/Sydney",
    },
    PlaceAlias {
        name: "Los Angeles",
        canonical_time_zone: "America/Los_Angeles",
    },
    PlaceAlias {
        name: "San Francisco",
        canonical_time_zone: "America/Los_Angeles",
    },
    PlaceAlias {
        name: "Chicago",
        canonical_time_zone: "America/Chicago",
    },
    // A deliberately small compatibility set for common calculator clock
    // queries. These abbreviations select a regional IANA zone, so a request
    // made during daylight saving time displays PDT rather than pretending
    // the wall clock still uses the literal `PST` abbreviation.
    PlaceAlias {
        name: "PST",
        canonical_time_zone: "America/Los_Angeles",
    },
    PlaceAlias {
        name: "PDT",
        canonical_time_zone: "America/Los_Angeles",
    },
    PlaceAlias {
        name: "JST",
        canonical_time_zone: "Asia/Tokyo",
    },
    PlaceAlias {
        name: "HKT",
        canonical_time_zone: "Asia/Hong_Kong",
    },
    PlaceAlias {
        name: "Hong Kong",
        canonical_time_zone: "Asia/Hong_Kong",
    },
];

const AMBIGUOUS_PLACE_ALIASES: &[AmbiguousPlaceAlias] = &[
    AmbiguousPlaceAlias {
        name: "IST",
        candidates: &["Asia/Kolkata", "Asia/Jerusalem", "Europe/Dublin"],
    },
    AmbiguousPlaceAlias {
        name: "CST",
        candidates: &["America/Chicago", "Asia/Shanghai", "Australia/Darwin"],
    },
    AmbiguousPlaceAlias {
        name: "Georgia",
        candidates: &["Asia/Tbilisi", "America/New_York"],
    },
    AmbiguousPlaceAlias {
        name: "Springfield",
        candidates: &["America/Chicago", "America/New_York"],
    },
];

fn normalize_place_name(input: &str) -> String {
    input
        .split_whitespace()
        .map(|word| {
            word.chars()
                .flat_map(char::to_lowercase)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Return canonical, city-like IANA names whose final path component matches
/// a human-friendly normalized place spelling. The complete TZDB is already
/// embedded by Jiff, so this scans fewer than 600 identifiers on an explicit
/// temporal lookup and stores no second city database.
fn derived_tzdb_place_candidates(normalized_input: &str) -> Vec<String> {
    let mut candidates = jiff_tzdb::available()
        .filter(|name| derived_tzdb_place_key(name).is_some_and(|key| key == normalized_input))
        // `available` includes the crate's complete identifier vocabulary;
        // retain only SumSay's exact canonical IANA spellings so a derived
        // name cannot bypass the existing exact-IANA policy.
        .filter_map(|name| bundled_time_zone(name).ok().map(|(_, canonical)| canonical))
        .collect::<Vec<_>>();
    candidates.sort_unstable();
    candidates.dedup();
    candidates
}

/// Derive only conventional geographic IANA zone tails. This excludes
/// technical entries such as `Etc/GMT+5` and compatibility namespaces such
/// as `US/Eastern`; it also deliberately does not infer cities that are not
/// represented by their own IANA identifier.
fn derived_tzdb_place_key(iana_name: &str) -> Option<String> {
    let (region, remainder) = iana_name.split_once('/')?;
    if !matches!(
        region,
        "Africa"
            | "America"
            | "Antarctica"
            | "Arctic"
            | "Asia"
            | "Atlantic"
            | "Australia"
            | "Europe"
            | "Indian"
            | "Pacific"
    ) {
        return None;
    }
    let final_component = remainder.rsplit('/').next()?;
    let words = final_component.replace(['_', '-'], " ");
    let normalized = normalize_place_name(&words);
    (!normalized.is_empty()).then_some(normalized)
}

fn place_alias_catalog_version_owned() -> String {
    PLACE_ALIAS_CATALOG_VERSION.to_owned()
}

/// A calendar-relative period. Unlike [`DurationValue`], its days, weeks,
/// months, and years are applied in a selected civil time zone. This is what
/// lets `now + 1 day` preserve local wall-clock time across DST while
/// `now + 24 hours` uses a [`DurationValue`] and means exactly 86,400 elapsed
/// seconds.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct CalendarPeriod {
    years: i32,
    months: i32,
    weeks: i32,
    days: i32,
}

impl CalendarPeriod {
    /// Construct a period containing the supplied calendar fields.
    #[must_use]
    pub const fn new(years: i32, months: i32, weeks: i32, days: i32) -> Self {
        Self {
            years,
            months,
            weeks,
            days,
        }
    }

    /// Construct a calendar-year period.
    #[must_use]
    pub const fn years(years: i32) -> Self {
        Self::new(years, 0, 0, 0)
    }

    /// Construct a calendar-month period.
    #[must_use]
    pub const fn months(months: i32) -> Self {
        Self::new(0, months, 0, 0)
    }

    /// Construct a calendar-week period.
    #[must_use]
    pub const fn weeks(weeks: i32) -> Self {
        Self::new(0, 0, weeks, 0)
    }

    /// Construct a calendar-day period.
    #[must_use]
    pub const fn days(days: i32) -> Self {
        Self::new(0, 0, 0, days)
    }

    /// Calendar years in this period.
    #[must_use]
    pub const fn year_count(self) -> i32 {
        self.years
    }

    /// Calendar months in this period.
    #[must_use]
    pub const fn month_count(self) -> i32 {
        self.months
    }

    /// Calendar weeks in this period.
    #[must_use]
    pub const fn week_count(self) -> i32 {
        self.weeks
    }

    /// Calendar days in this period.
    #[must_use]
    pub const fn day_count(self) -> i32 {
        self.days
    }

    /// Return the additive inverse unless a field equals `i32::MIN`.
    pub fn checked_negated(self) -> Result<Self, TemporalError> {
        Ok(Self::new(
            self.years
                .checked_neg()
                .ok_or(TemporalError::CalendarArithmeticOverflow)?,
            self.months
                .checked_neg()
                .ok_or(TemporalError::CalendarArithmeticOverflow)?,
            self.weeks
                .checked_neg()
                .ok_or(TemporalError::CalendarArithmeticOverflow)?,
            self.days
                .checked_neg()
                .ok_or(TemporalError::CalendarArithmeticOverflow)?,
        ))
    }

    fn to_jiff_span(self) -> JiffSpan {
        JiffSpan::new()
            .years(i64::from(self.years))
            .months(i64::from(self.months))
            .weeks(i64::from(self.weeks))
            .days(i64::from(self.days))
    }
}

/// A validated, calendar-only ISO 8601 date.
///
/// The fields are kept private to preserve the invariant that values produced
/// by constructors are valid dates. Serde deserialization is revalidated by
/// consumers before calendar arithmetic or display conversion.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DateValue {
    year: i16,
    month: i8,
    day: i8,
}

impl DateValue {
    /// Parse a canonical extended ISO date such as `2026-08-05`.
    pub fn parse(input: &str) -> Result<Self, TemporalError> {
        let date = Date::from_str(input).map_err(|_| TemporalError::InvalidDate {
            input: input.to_owned(),
        })?;
        if date.to_string() != input {
            return Err(TemporalError::InvalidDate {
                input: input.to_owned(),
            });
        }
        Ok(Self::from_jiff(date))
    }

    /// Construct a calendar date after validating its ISO fields.
    pub fn new(year: i16, month: i8, day: i8) -> Result<Self, TemporalError> {
        Date::new(year, month, day)
            .map(Self::from_jiff)
            .map_err(|_| TemporalError::InvalidDate {
                input: format!("{year:04}-{month:02}-{day:02}"),
            })
    }

    /// Calendar year.
    #[must_use]
    pub const fn year(&self) -> i16 {
        self.year
    }

    /// Calendar month from 1 through 12.
    #[must_use]
    pub const fn month(&self) -> i8 {
        self.month
    }

    /// Calendar day of month.
    #[must_use]
    pub const fn day(&self) -> i8 {
        self.day
    }

    /// Return the canonical extended ISO 8601 display form.
    #[must_use]
    pub fn display(&self) -> String {
        self.to_jiff()
            .map_or_else(|_| self.fallback_display(), |date| date.to_string())
    }

    /// Add a calendar-relative period. Months and years use calendar-aware
    /// end-of-month behavior (for example, 2024-01-31 + 1 month becomes
    /// 2024-02-29) instead of an arbitrary fixed-second approximation.
    pub fn checked_add_calendar_period(
        &self,
        period: CalendarPeriod,
    ) -> Result<Self, TemporalError> {
        let date = self.to_jiff()?;
        let result = date
            .checked_add(period.to_jiff_span())
            .map_err(|_| TemporalError::CalendarArithmeticOverflow)?;
        Ok(Self::from_jiff(result))
    }

    /// Subtract a calendar-relative period.
    pub fn checked_sub_calendar_period(
        &self,
        period: CalendarPeriod,
    ) -> Result<Self, TemporalError> {
        self.checked_add_calendar_period(period.checked_negated()?)
    }

    /// Add whole calendar days, retaining the date-only value type.
    pub fn checked_add_calendar_days(&self, days: i32) -> Result<Self, TemporalError> {
        self.checked_add_calendar_period(CalendarPeriod::days(days))
    }

    /// Subtract whole calendar days, retaining the date-only value type.
    pub fn checked_sub_calendar_days(&self, days: i32) -> Result<Self, TemporalError> {
        self.checked_sub_calendar_period(CalendarPeriod::days(days))
    }

    /// Add a fixed elapsed duration to a calendar date.
    ///
    /// Calendar-only dates have no time of day, so the duration must be an
    /// exact multiple of 86,400 seconds. The operation is evaluated against
    /// UTC calendar midnights and therefore never consults a local time zone.
    pub fn checked_add(&self, duration: DurationValue) -> Result<Self, TemporalError> {
        if duration.seconds % SECONDS_PER_DAY != 0 {
            return Err(TemporalError::DateDurationRequiresWholeDays);
        }
        let timestamp = self.utc_midnight_timestamp()?;
        let seconds = timestamp
            .as_second()
            .checked_add(duration.seconds)
            .ok_or(TemporalError::ArithmeticOverflow)?;
        let result = Timestamp::new(seconds, 0).map_err(|_| TemporalError::TimestampOutOfRange)?;
        Ok(Self::from_jiff(result.to_zoned(TimeZone::UTC).date()))
    }

    /// Subtract a fixed elapsed duration from a calendar date.
    pub fn checked_sub(&self, duration: DurationValue) -> Result<Self, TemporalError> {
        self.checked_add(duration.checked_negated()?)
    }

    /// Return the exact whole-second duration from `earlier` to this date.
    pub fn duration_since(&self, earlier: &Self) -> Result<DurationValue, TemporalError> {
        let seconds = self
            .utc_midnight_timestamp()?
            .as_second()
            .checked_sub(earlier.utc_midnight_timestamp()?.as_second())
            .ok_or(TemporalError::ArithmeticOverflow)?;
        Ok(DurationValue::from_seconds(seconds))
    }

    fn from_jiff(date: Date) -> Self {
        Self {
            year: date.year(),
            month: date.month(),
            day: date.day(),
        }
    }

    fn to_jiff(&self) -> Result<Date, TemporalError> {
        Date::new(self.year, self.month, self.day).map_err(|_| TemporalError::InvalidDate {
            input: self.fallback_display(),
        })
    }

    fn utc_midnight_timestamp(&self) -> Result<Timestamp, TemporalError> {
        self.to_jiff()?
            .to_zoned(TimeZone::UTC)
            .map(|zoned| zoned.timestamp())
            .map_err(|_| TemporalError::TimestampOutOfRange)
    }

    fn fallback_display(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl fmt::Display for DateValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.display())
    }
}

/// A fixed, timeline duration. Calendar months and years are deliberately not
/// represented here because their meaning depends on a relative date.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct DurationValue {
    /// Whole elapsed seconds. This is intentionally exact and has no clock
    /// dependency.
    pub seconds: i64,
}

const SECONDS_PER_DAY: i64 = 86_400;

impl DurationValue {
    /// Construct a duration expressed in exact elapsed seconds.
    #[must_use]
    pub const fn from_seconds(seconds: i64) -> Self {
        Self { seconds }
    }

    /// Return the additive inverse unless it would overflow `i64`.
    pub fn checked_negated(self) -> Result<Self, TemporalError> {
        self.seconds
            .checked_neg()
            .map(Self::from_seconds)
            .ok_or(TemporalError::ArithmeticOverflow)
    }

    /// Render a stable ISO 8601 duration with a seconds-only resolution.
    #[must_use]
    pub fn display(self) -> String {
        if self.seconds < 0 {
            match self.seconds.checked_abs() {
                Some(seconds) => format!("-PT{seconds}S"),
                None => "-PT9223372036854775808S".to_owned(),
            }
        } else {
            format!("PT{}S", self.seconds)
        }
    }
}

impl fmt::Display for DurationValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.display())
    }
}

/// A time-zone-aware instant with an explicitly selected IANA display zone.
///
/// `unix_seconds` and `nanosecond` identify the instant; `time_zone` affects
/// only civil display and date extraction. The zone is always validated against
/// the bundled database before it is used.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DateTimeValue {
    unix_seconds: i64,
    #[serde(default)]
    nanosecond: i32,
    time_zone: String,
}

impl DateTimeValue {
    /// Build a whole-second instant in an explicit IANA time zone.
    pub fn from_unix_seconds(
        unix_seconds: i64,
        time_zone: impl AsRef<str>,
    ) -> Result<Self, TemporalError> {
        Self::from_unix_parts(unix_seconds, 0, time_zone)
    }

    /// Build an instant from Unix seconds and a signed fractional nanosecond
    /// component, as defined by Jiff's [`Timestamp`] representation.
    pub fn from_unix_parts(
        unix_seconds: i64,
        nanosecond: i32,
        time_zone: impl AsRef<str>,
    ) -> Result<Self, TemporalError> {
        let timestamp = Timestamp::new(unix_seconds, nanosecond)
            .map_err(|_| TemporalError::TimestampOutOfRange)?;
        let (_, canonical_time_zone) = bundled_time_zone(time_zone.as_ref())?;
        Ok(Self::from_timestamp(timestamp, canonical_time_zone))
    }

    /// Parse an RFC 3339 instant and select an explicit IANA display zone.
    ///
    /// The source timestamp must contain a `T` separator and a UTC `Z` or
    /// numeric offset. It never consults the host time zone.
    pub fn parse_rfc3339(input: &str, time_zone: impl AsRef<str>) -> Result<Self, TemporalError> {
        if !looks_like_rfc3339_instant(input) {
            return Err(TemporalError::InvalidTimestamp {
                input: input.to_owned(),
            });
        }
        let timestamp =
            Timestamp::from_str(input).map_err(|_| TemporalError::InvalidTimestamp {
                input: input.to_owned(),
            })?;
        let (_, canonical_time_zone) = bundled_time_zone(time_zone.as_ref())?;
        Ok(Self::from_timestamp(timestamp, canonical_time_zone))
    }

    /// Parse a canonical local ISO datetime in an explicit IANA zone.
    ///
    /// DST folds and gaps use Jiff's documented `compatible` resolution:
    /// select the earlier instant in a fold and the later civil time in a gap.
    pub fn parse_local_iso(input: &str, time_zone: impl AsRef<str>) -> Result<Self, TemporalError> {
        if has_rfc3339_offset(input) {
            return Err(TemporalError::InvalidDateTime {
                input: input.to_owned(),
            });
        }
        let datetime = DateTime::from_str(input).map_err(|_| TemporalError::InvalidDateTime {
            input: input.to_owned(),
        })?;
        if datetime.to_string() != input {
            return Err(TemporalError::InvalidDateTime {
                input: input.to_owned(),
            });
        }
        let (time_zone, canonical_time_zone) = bundled_time_zone(time_zone.as_ref())?;
        let zoned = time_zone
            .to_zoned(datetime)
            .map_err(|_| TemporalError::TimestampOutOfRange)?;
        Ok(Self::from_timestamp(zoned.timestamp(), canonical_time_zone))
    }

    /// Exact elapsed Unix seconds, truncated toward zero when a fractional
    /// component is present.
    #[must_use]
    pub const fn unix_seconds(&self) -> i64 {
        self.unix_seconds
    }

    /// Signed fractional nanoseconds in Jiff's timestamp representation.
    #[must_use]
    pub const fn nanosecond(&self) -> i32 {
        self.nanosecond
    }

    /// The explicit canonical IANA zone used for display.
    #[must_use]
    pub fn time_zone(&self) -> &str {
        &self.time_zone
    }

    /// Convert this instant to a different explicit IANA display zone.
    pub fn in_time_zone(&self, time_zone: impl AsRef<str>) -> Result<Self, TemporalError> {
        let (_, canonical_time_zone) = bundled_time_zone(time_zone.as_ref())?;
        self.timestamp()?;
        Ok(Self {
            unix_seconds: self.unix_seconds,
            nanosecond: self.nanosecond,
            time_zone: canonical_time_zone,
        })
    }

    /// Convert this instant to a zone selected through [`resolve_place`].
    ///
    /// This is the calculator-facing companion to [`Self::in_time_zone`]: it
    /// accepts bundled aliases such as `Kolkata` and `New York`, while the
    /// older method remains deliberately strict for advanced IANA callers.
    pub fn in_place(&self, place: impl AsRef<str>) -> Result<Self, TemporalError> {
        let resolved = resolve_place(place)?;
        self.in_time_zone(resolved.canonical_name())
    }

    /// Add a calendar-relative period in this value's selected display zone.
    ///
    /// Unlike [`Self::checked_add`], a one-day period preserves local
    /// wall-clock time across daylight-saving changes. Fixed elapsed hours
    /// and seconds should continue to use [`DurationValue`] with
    /// [`Self::checked_add`].
    pub fn checked_add_calendar_period(
        &self,
        period: CalendarPeriod,
    ) -> Result<Self, TemporalError> {
        let zoned = self.zoned()?;
        let result = zoned
            .checked_add(period.to_jiff_span())
            .map_err(|_| TemporalError::CalendarArithmeticOverflow)?;
        Ok(Self::from_timestamp(
            result.timestamp(),
            self.time_zone.clone(),
        ))
    }

    /// Subtract a calendar-relative period in this value's selected display
    /// zone.
    pub fn checked_sub_calendar_period(
        &self,
        period: CalendarPeriod,
    ) -> Result<Self, TemporalError> {
        self.checked_add_calendar_period(period.checked_negated()?)
    }

    /// Add whole calendar days in this value's selected display zone.
    pub fn checked_add_calendar_days(&self, days: i32) -> Result<Self, TemporalError> {
        self.checked_add_calendar_period(CalendarPeriod::days(days))
    }

    /// Subtract whole calendar days in this value's selected display zone.
    pub fn checked_sub_calendar_days(&self, days: i32) -> Result<Self, TemporalError> {
        self.checked_sub_calendar_period(CalendarPeriod::days(days))
    }

    /// Add an exact elapsed duration to this instant.
    pub fn checked_add(&self, duration: DurationValue) -> Result<Self, TemporalError> {
        let seconds = self
            .unix_seconds
            .checked_add(duration.seconds)
            .ok_or(TemporalError::ArithmeticOverflow)?;
        let timestamp = Timestamp::new(seconds, self.nanosecond)
            .map_err(|_| TemporalError::TimestampOutOfRange)?;
        let (_, canonical_time_zone) = bundled_time_zone(&self.time_zone)?;
        Ok(Self::from_timestamp(timestamp, canonical_time_zone))
    }

    /// Subtract an exact elapsed duration from this instant.
    pub fn checked_sub(&self, duration: DurationValue) -> Result<Self, TemporalError> {
        self.checked_add(duration.checked_negated()?)
    }

    /// Return the exact whole-second duration from `earlier` to this instant.
    ///
    /// [`DurationValue`] intentionally has a seconds-only representation, so
    /// differing fractional nanoseconds cannot be represented losslessly.
    pub fn duration_since(&self, earlier: &Self) -> Result<DurationValue, TemporalError> {
        let current = self.timestamp()?;
        let earlier = earlier.timestamp()?;
        if current.subsec_nanosecond() != earlier.subsec_nanosecond() {
            return Err(TemporalError::SubsecondDifference);
        }
        let seconds = current
            .as_second()
            .checked_sub(earlier.as_second())
            .ok_or(TemporalError::ArithmeticOverflow)?;
        Ok(DurationValue::from_seconds(seconds))
    }

    /// Extract the calendar date in this value's explicit display zone.
    pub fn date(&self) -> Result<DateValue, TemporalError> {
        let zoned = self.zoned()?;
        Ok(DateValue::from_jiff(zoned.date()))
    }

    /// Return the canonical RFC 3339 representation of the instant in UTC.
    pub fn rfc3339(&self) -> Result<String, TemporalError> {
        Ok(self.timestamp()?.to_string())
    }

    /// Return the stable local representation including its explicit IANA
    /// zone, for example `2026-08-05T17:30:00+05:30[Asia/Kolkata]`.
    pub fn display(&self) -> Result<String, TemporalError> {
        Ok(self.zoned()?.to_string())
    }

    /// Return a concise, deterministic English display form for calculator
    /// results, for example `05 Aug 2026, 5:30 PM (Asia/Kolkata)`.
    ///
    /// This intentionally omits seconds and fractional seconds. Callers that
    /// need the exact instant should use [`Self::rfc3339`] or the structured
    /// Unix-second/nanosecond fields instead.
    pub fn human_display(&self) -> Result<String, TemporalError> {
        let zoned = self.zoned()?;
        let hour = zoned.hour();
        let (display_hour, meridiem) = match hour {
            0 => (12, "AM"),
            1..=11 => (hour, "AM"),
            12 => (12, "PM"),
            13..=23 => (hour - 12, "PM"),
            _ => unreachable!("Jiff produces a valid civil hour"),
        };
        let month = match zoned.month() {
            1 => "Jan",
            2 => "Feb",
            3 => "Mar",
            4 => "Apr",
            5 => "May",
            6 => "Jun",
            7 => "Jul",
            8 => "Aug",
            9 => "Sep",
            10 => "Oct",
            11 => "Nov",
            12 => "Dec",
            _ => unreachable!("Jiff produces a valid civil month"),
        };
        Ok(format!(
            "{:02} {month} {:04}, {display_hour}:{:02} {meridiem} ({})",
            zoned.day(),
            zoned.year(),
            zoned.minute(),
            self.time_zone,
        ))
    }

    fn from_timestamp(timestamp: Timestamp, time_zone: String) -> Self {
        Self {
            unix_seconds: timestamp.as_second(),
            nanosecond: timestamp.subsec_nanosecond(),
            time_zone,
        }
    }

    fn timestamp(&self) -> Result<Timestamp, TemporalError> {
        Timestamp::new(self.unix_seconds, self.nanosecond)
            .map_err(|_| TemporalError::TimestampOutOfRange)
    }

    fn zoned(&self) -> Result<jiff::Zoned, TemporalError> {
        let (time_zone, _) = bundled_time_zone(&self.time_zone)?;
        Ok(self.timestamp()?.to_zoned(time_zone))
    }
}

/// Explicit runtime-supplied temporal inputs for a single deterministic
/// evaluation. The core never creates one from the system clock.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TemporalContext {
    /// The single resolved instant that `now`-style language support will use.
    pub now: DateTimeValue,
    /// The exact IANA zone used when a temporal expression omits a target.
    pub default_time_zone: String,
    /// Version of the bundled IANA data used to resolve this context.
    #[serde(default = "default_tzdb_version")]
    pub tzdb_version: String,
}

impl TemporalContext {
    /// Construct a context from a runtime-resolved instant and explicit zone.
    pub fn new(
        now: DateTimeValue,
        default_time_zone: impl AsRef<str>,
    ) -> Result<Self, TemporalError> {
        let (_, default_time_zone) = bundled_time_zone(default_time_zone.as_ref())?;
        Ok(Self {
            now: now.in_time_zone(&default_time_zone)?,
            default_time_zone,
            tzdb_version: default_tzdb_version(),
        })
    }

    /// Convenience constructor for a runtime that has resolved `now` as Unix
    /// seconds. It does not read any clocks itself.
    pub fn from_unix_seconds(
        now_unix_seconds: i64,
        default_time_zone: impl AsRef<str>,
    ) -> Result<Self, TemporalError> {
        let now = DateTimeValue::from_unix_seconds(now_unix_seconds, default_time_zone.as_ref())?;
        Self::new(now, default_time_zone)
    }

    /// Return the one captured evaluation instant in the default display
    /// zone. This method never consults a clock or the host time-zone
    /// configuration.
    pub fn current_datetime(&self) -> Result<DateTimeValue, TemporalError> {
        self.now.in_time_zone(&self.default_time_zone)
    }

    /// Return the calendar date of the captured instant in the default zone.
    pub fn today(&self) -> Result<DateValue, TemporalError> {
        self.current_datetime()?.date()
    }

    /// Return tomorrow's calendar date in the default zone.
    pub fn tomorrow(&self) -> Result<DateValue, TemporalError> {
        self.today()?.checked_add_calendar_days(1)
    }

    /// Return yesterday's calendar date in the default zone.
    pub fn yesterday(&self) -> Result<DateValue, TemporalError> {
        self.today()?.checked_sub_calendar_days(1)
    }

    /// Return the captured instant displayed in an exact IANA zone or a
    /// bundled place alias. This is the semantic helper for `time in London`
    /// and `New York time` language forms.
    pub fn time_in_place(&self, place: impl AsRef<str>) -> Result<DateTimeValue, TemporalError> {
        self.current_datetime()?.in_place(place)
    }

    /// Alias for [`Self::time_in_place`] matching `now in <place>` language
    /// forms.
    pub fn now_in_place(&self, place: impl AsRef<str>) -> Result<DateTimeValue, TemporalError> {
        self.time_in_place(place)
    }

    /// Return today's date for the captured instant in an exact IANA zone or
    /// bundled place alias. It intentionally derives the date from the same
    /// captured instant as [`Self::current_datetime`].
    pub fn today_in_place(&self, place: impl AsRef<str>) -> Result<DateValue, TemporalError> {
        self.time_in_place(place)?.date()
    }

    /// Return tomorrow's calendar date for the supplied place.
    pub fn tomorrow_in_place(&self, place: impl AsRef<str>) -> Result<DateValue, TemporalError> {
        self.today_in_place(place)?.checked_add_calendar_days(1)
    }

    /// Return yesterday's calendar date for the supplied place.
    pub fn yesterday_in_place(&self, place: impl AsRef<str>) -> Result<DateValue, TemporalError> {
        self.today_in_place(place)?.checked_sub_calendar_days(1)
    }

    /// Reject replay when this result's recorded IANA rules do not match the
    /// rules compiled into the current SumSay binary.
    pub fn validate_bundled_tzdb(&self) -> Result<(), TemporalError> {
        let actual = bundled_tzdb_version().to_owned();
        if self.tzdb_version == actual {
            Ok(())
        } else {
            Err(TemporalError::TzdbVersionMismatch {
                expected: self.tzdb_version.clone(),
                actual,
            })
        }
    }
}

fn default_tzdb_version() -> String {
    bundled_tzdb_version().to_owned()
}

fn bundled_time_zone(name: &str) -> Result<(TimeZone, String), TemporalError> {
    let database = TimeZoneDatabase::bundled();
    let time_zone = database
        .get(name)
        .map_err(|_| TemporalError::InvalidTimeZone {
            name: name.to_owned(),
        })?;
    let canonical = time_zone
        .iana_name()
        .filter(|canonical| *canonical == name)
        .map(str::to_owned)
        .ok_or_else(|| TemporalError::InvalidTimeZone {
            name: name.to_owned(),
        })?;
    Ok((time_zone, canonical))
}

fn looks_like_rfc3339_instant(input: &str) -> bool {
    input.contains('T') && has_rfc3339_offset(input)
}

fn has_rfc3339_offset(input: &str) -> bool {
    let Some((_, time)) = input.split_once('T') else {
        return false;
    };
    time.ends_with('Z') || time.rfind(['+', '-']).is_some()
}

#[cfg(test)]
mod tests {
    use super::{
        CalendarPeriod, DateTimeValue, DateValue, DurationValue, PLACE_ALIAS_CATALOG_VERSION,
        TemporalContext, TemporalError, TimeZoneResolutionSource, bundled_tzdb_version,
        place_aliases, resolve_place,
    };

    #[test]
    fn dates_require_canonical_iso_form() {
        assert_eq!(
            DateValue::parse("2026-08-05").unwrap().display(),
            "2026-08-05"
        );
        assert!(matches!(
            DateValue::parse("2026-8-5"),
            Err(TemporalError::InvalidDate { .. })
        ));
    }

    #[test]
    fn rfc3339_timestamp_converts_with_embedded_tzdb() {
        let datetime =
            DateTimeValue::parse_rfc3339("2026-08-05T12:00:00Z", "Asia/Kolkata").unwrap();
        assert_eq!(datetime.unix_seconds(), 1_785_931_200);
        assert_eq!(
            datetime.display().unwrap(),
            "2026-08-05T17:30:00+05:30[Asia/Kolkata]"
        );
        assert_eq!(datetime.date().unwrap().display(), "2026-08-05");
        assert_eq!(datetime.rfc3339().unwrap(), "2026-08-05T12:00:00Z");
    }

    #[test]
    fn concise_datetime_display_omits_seconds_and_fractional_seconds() {
        let datetime =
            DateTimeValue::parse_rfc3339("2026-08-06T06:09:16.1031507Z", "Asia/Kolkata").unwrap();

        assert_eq!(
            datetime.human_display().unwrap(),
            "06 Aug 2026, 11:39 AM (Asia/Kolkata)"
        );
        assert_eq!(datetime.rfc3339().unwrap(), "2026-08-06T06:09:16.1031507Z");
    }

    #[test]
    fn concise_datetime_display_handles_midnight_and_noon() {
        let midnight =
            DateTimeValue::parse_rfc3339("2026-08-06T18:30:00Z", "Asia/Kolkata").unwrap();
        let noon = DateTimeValue::parse_rfc3339("2026-08-06T06:30:00Z", "Asia/Kolkata").unwrap();

        assert_eq!(
            midnight.human_display().unwrap(),
            "07 Aug 2026, 12:00 AM (Asia/Kolkata)"
        );
        assert_eq!(
            noon.human_display().unwrap(),
            "06 Aug 2026, 12:00 PM (Asia/Kolkata)"
        );
    }

    #[test]
    fn concise_datetime_display_uses_the_selected_zone_civil_date() {
        let datetime =
            DateTimeValue::parse_rfc3339("2026-01-01T00:30:00Z", "America/Los_Angeles").unwrap();

        assert_eq!(
            datetime.human_display().unwrap(),
            "31 Dec 2025, 4:30 PM (America/Los_Angeles)"
        );
    }

    #[test]
    fn local_iso_uses_documented_dst_compatibility() {
        let datetime =
            DateTimeValue::parse_local_iso("2024-03-10T02:30:00", "America/New_York").unwrap();
        assert_eq!(
            datetime.display().unwrap(),
            "2024-03-10T03:30:00-04:00[America/New_York]"
        );
    }

    #[test]
    fn fixed_duration_is_elapsed_time_across_dst() {
        let datetime =
            DateTimeValue::parse_rfc3339("2024-03-10T06:30:00Z", "America/New_York").unwrap();
        let later = datetime
            .checked_add(DurationValue::from_seconds(3_600))
            .unwrap();
        assert_eq!(
            later.display().unwrap(),
            "2024-03-10T03:30:00-04:00[America/New_York]"
        );
        assert_eq!(
            later
                .checked_sub(DurationValue::from_seconds(3_600))
                .unwrap(),
            datetime
        );
    }

    #[test]
    fn date_arithmetic_requires_whole_days_and_handles_leap_days() {
        let leap_day = DateValue::parse("2024-02-28")
            .unwrap()
            .checked_add(DurationValue::from_seconds(86_400))
            .unwrap();
        assert_eq!(leap_day.display(), "2024-02-29");
        assert_eq!(
            leap_day
                .checked_sub(DurationValue::from_seconds(86_400))
                .unwrap()
                .display(),
            "2024-02-28"
        );
        assert_eq!(
            leap_day
                .duration_since(&DateValue::parse("2024-02-28").unwrap())
                .unwrap(),
            DurationValue::from_seconds(86_400)
        );
        assert!(matches!(
            leap_day.checked_add(DurationValue::from_seconds(1)),
            Err(TemporalError::DateDurationRequiresWholeDays)
        ));
    }

    #[test]
    fn datetime_difference_is_exactly_whole_seconds() {
        let earlier = DateTimeValue::parse_rfc3339("2026-08-05T12:00:00Z", "UTC").unwrap();
        let later = earlier
            .checked_add(DurationValue::from_seconds(90))
            .unwrap();
        assert_eq!(
            later.duration_since(&earlier).unwrap(),
            DurationValue::from_seconds(90)
        );

        let fractional =
            DateTimeValue::from_unix_parts(earlier.unix_seconds(), 1, earlier.time_zone()).unwrap();
        assert!(matches!(
            fractional.duration_since(&earlier),
            Err(TemporalError::SubsecondDifference)
        ));
    }

    #[test]
    fn time_zone_names_are_exact_and_not_host_derived() {
        assert!(matches!(
            DateTimeValue::from_unix_seconds(0, "asia/kolkata"),
            Err(TemporalError::InvalidTimeZone { .. })
        ));
        assert!(matches!(
            DateTimeValue::from_unix_seconds(0, "Local"),
            Err(TemporalError::InvalidTimeZone { .. })
        ));
    }

    #[test]
    fn context_records_and_validates_bundled_rules() {
        let context = TemporalContext::from_unix_seconds(0, "UTC").unwrap();
        assert_eq!(context.tzdb_version, bundled_tzdb_version());
        context.validate_bundled_tzdb().unwrap();
    }

    #[test]
    fn temporal_values_round_trip_through_json() {
        let value = DateTimeValue::parse_rfc3339("2026-08-05T12:00:00Z", "UTC").unwrap();
        let encoded = serde_json::to_string(&value).unwrap();
        assert_eq!(
            serde_json::from_str::<DateTimeValue>(&encoded).unwrap(),
            value
        );
        assert_eq!(DurationValue::from_seconds(-60).display(), "-PT60S");
    }

    #[test]
    fn place_alias_catalog_resolves_exact_iana_and_documented_names() {
        let direct = resolve_place("Asia/Kolkata").unwrap();
        assert_eq!(direct.canonical_name(), "Asia/Kolkata");
        assert_eq!(direct.source(), TimeZoneResolutionSource::Iana);

        for (input, expected) in [
            ("Kolkata", "Asia/Kolkata"),
            (" calcutta ", "Asia/Kolkata"),
            ("NEW   YORK", "America/New_York"),
            ("NYC", "America/New_York"),
            ("London", "Europe/London"),
            ("Tokyo", "Asia/Tokyo"),
            ("Madrid", "Europe/Madrid"),
            ("India", "Asia/Kolkata"),
            ("UTC", "UTC"),
            ("GMT", "GMT"),
        ] {
            let resolved = resolve_place(input).unwrap();
            assert_eq!(resolved.canonical_name(), expected, "{input}");
            if !matches!(input, "UTC" | "GMT") {
                assert_eq!(
                    resolved.source(),
                    TimeZoneResolutionSource::Alias,
                    "{input}"
                );
            }
            assert_eq!(resolved.catalog_version(), PLACE_ALIAS_CATALOG_VERSION);
        }

        assert!(place_aliases().iter().any(
            |alias| alias.name() == "Kolkata" && alias.canonical_time_zone() == "Asia/Kolkata"
        ));
        assert!(matches!(
            resolve_place("asia/kolkata"),
            Err(TemporalError::UnknownTimeZone { .. })
        ));
    }

    #[test]
    fn resolves_unique_city_tails_from_the_embedded_tzdb_without_geocoding() {
        for (input, expected) in [
            ("Shanghai", "Asia/Shanghai"),
            ("MEXICO   CITY", "America/Mexico_City"),
        ] {
            let resolved = resolve_place(input).unwrap();
            assert_eq!(resolved.canonical_name(), expected, "{input}");
            assert_eq!(
                resolved.source(),
                TimeZoneResolutionSource::TzdbName,
                "{input}"
            );
            assert_eq!(resolved.catalog_version(), PLACE_ALIAS_CATALOG_VERSION);
        }

        // `Mumbai` is not an IANA zone identifier; resolving it would require
        // a city-to-zone data set, which this compact TZDB-tail fallback does
        // not embed or infer.
        assert!(matches!(
            resolve_place("Mumbai"),
            Err(TemporalError::UnknownTimeZone { .. })
        ));

        // More than one bundled IANA identifier has this tail. The fallback
        // deliberately reports the collision instead of choosing an alias.
        assert!(matches!(
            resolve_place("Buenos Aires"),
            Err(TemporalError::AmbiguousTimeZone { .. })
        ));
    }

    #[test]
    fn ambiguous_and_unknown_places_never_guess() {
        let TemporalError::AmbiguousTimeZone { name, candidates } =
            resolve_place("IST").unwrap_err()
        else {
            panic!("IST should be an explicit ambiguity");
        };
        assert_eq!(name, "IST");
        assert_eq!(
            candidates,
            vec![
                "Asia/Kolkata".to_owned(),
                "Asia/Jerusalem".to_owned(),
                "Europe/Dublin".to_owned(),
            ]
        );
        for place in ["CST", "Georgia", "Springfield"] {
            assert!(matches!(
                resolve_place(place),
                Err(TemporalError::AmbiguousTimeZone { .. })
            ));
        }
        assert!(matches!(
            resolve_place("Middle Earth"),
            Err(TemporalError::UnknownTimeZone { .. })
        ));
    }

    #[test]
    fn context_derives_relative_dates_and_place_times_from_one_captured_instant() {
        let now = DateTimeValue::parse_rfc3339("2026-01-01T00:30:00Z", "UTC").unwrap();
        let context = TemporalContext::new(now, "UTC").unwrap();

        assert_eq!(
            context.current_datetime().unwrap().rfc3339().unwrap(),
            "2026-01-01T00:30:00Z"
        );
        assert_eq!(context.today().unwrap().display(), "2026-01-01");
        assert_eq!(context.tomorrow().unwrap().display(), "2026-01-02");
        assert_eq!(context.yesterday().unwrap().display(), "2025-12-31");
        assert_eq!(
            context.today_in_place("New York").unwrap().display(),
            "2025-12-31"
        );
        assert_eq!(
            context.time_in_place("Kolkata").unwrap().display().unwrap(),
            "2026-01-01T06:00:00+05:30[Asia/Kolkata]"
        );
        assert_eq!(
            context.now_in_place("Tokyo"),
            context.time_in_place("Tokyo")
        );
    }

    #[test]
    fn calendar_periods_are_calendar_aware_and_fixed_durations_remain_elapsed_time() {
        let leap_day = DateValue::parse("2024-01-31")
            .unwrap()
            .checked_add_calendar_period(CalendarPeriod::months(1))
            .unwrap();
        assert_eq!(leap_day.display(), "2024-02-29");
        assert_eq!(
            leap_day
                .checked_sub_calendar_period(CalendarPeriod::months(1))
                .unwrap()
                .display(),
            "2024-01-29"
        );

        let start =
            DateTimeValue::parse_rfc3339("2024-03-10T05:00:00Z", "America/New_York").unwrap();
        let calendar_day = start.checked_add_calendar_days(1).unwrap();
        let elapsed_day = start
            .checked_add(DurationValue::from_seconds(86_400))
            .unwrap();
        assert_eq!(
            calendar_day.display().unwrap(),
            "2024-03-11T00:00:00-04:00[America/New_York]"
        );
        assert_eq!(
            elapsed_day.display().unwrap(),
            "2024-03-11T01:00:00-04:00[America/New_York]"
        );
    }

    #[test]
    fn place_projection_uses_aliases_without_loosening_advanced_iana_apis() {
        let utc = DateTimeValue::from_unix_seconds(0, "UTC").unwrap();
        assert_eq!(utc.in_place("Kolkata").unwrap().time_zone(), "Asia/Kolkata");
        assert!(matches!(
            utc.in_time_zone("Kolkata"),
            Err(TemporalError::InvalidTimeZone { .. })
        ));
    }
}
