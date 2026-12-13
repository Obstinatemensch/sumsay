use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::Decimal;

/// Exponents of SumSay's physical base dimensions.
///
/// `data` remains a deliberate SumSay extension. New fields are defaulted so
/// typed values written by prior catalog versions remain deserializable.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Dimension {
    #[serde(default)]
    pub length: i8,
    #[serde(default)]
    pub mass: i8,
    #[serde(default)]
    pub time: i8,
    #[serde(default)]
    pub electric_current: i8,
    #[serde(default)]
    pub temperature: i8,
    #[serde(default)]
    pub amount_of_substance: i8,
    #[serde(default)]
    pub luminous_intensity: i8,
    #[serde(default)]
    pub data: i8,
}

impl Dimension {
    /// Compatibility constructor for the original five SumSay dimensions.
    #[must_use]
    pub const fn new(length: i8, mass: i8, time: i8, temperature: i8, data: i8) -> Self {
        Self::full(length, mass, time, 0, temperature, 0, 0, data)
    }

    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub const fn full(
        length: i8,
        mass: i8,
        time: i8,
        electric_current: i8,
        temperature: i8,
        amount_of_substance: i8,
        luminous_intensity: i8,
        data: i8,
    ) -> Self {
        Self {
            length,
            mass,
            time,
            electric_current,
            temperature,
            amount_of_substance,
            luminous_intensity,
            data,
        }
    }

    #[must_use]
    pub const fn dimensionless() -> Self {
        Self::full(0, 0, 0, 0, 0, 0, 0, 0)
    }

    #[must_use]
    pub fn mul(&self, rhs: &Self) -> Self {
        Self::full(
            self.length.saturating_add(rhs.length),
            self.mass.saturating_add(rhs.mass),
            self.time.saturating_add(rhs.time),
            self.electric_current.saturating_add(rhs.electric_current),
            self.temperature.saturating_add(rhs.temperature),
            self.amount_of_substance
                .saturating_add(rhs.amount_of_substance),
            self.luminous_intensity
                .saturating_add(rhs.luminous_intensity),
            self.data.saturating_add(rhs.data),
        )
    }

    #[must_use]
    pub fn div(&self, rhs: &Self) -> Self {
        Self::full(
            self.length.saturating_sub(rhs.length),
            self.mass.saturating_sub(rhs.mass),
            self.time.saturating_sub(rhs.time),
            self.electric_current.saturating_sub(rhs.electric_current),
            self.temperature.saturating_sub(rhs.temperature),
            self.amount_of_substance
                .saturating_sub(rhs.amount_of_substance),
            self.luminous_intensity
                .saturating_sub(rhs.luminous_intensity),
            self.data.saturating_sub(rhs.data),
        )
    }

    #[must_use]
    pub fn powi(&self, exponent: i32) -> Option<Self> {
        let exponent = i8::try_from(exponent).ok()?;
        Some(Self::full(
            self.length.checked_mul(exponent)?,
            self.mass.checked_mul(exponent)?,
            self.time.checked_mul(exponent)?,
            self.electric_current.checked_mul(exponent)?,
            self.temperature.checked_mul(exponent)?,
            self.amount_of_substance.checked_mul(exponent)?,
            self.luminous_intensity.checked_mul(exponent)?,
            self.data.checked_mul(exponent)?,
        ))
    }

    #[must_use]
    pub const fn is_dimensionless(&self) -> bool {
        self.length == 0
            && self.mass == 0
            && self.time == 0
            && self.electric_current == 0
            && self.temperature == 0
            && self.amount_of_substance == 0
            && self.luminous_intensity == 0
            && self.data == 0
    }
}

/// Dimension-like information retained for SI plane and solid angles.
///
/// The SI treats radians and steradians as dimensionless, but their symbols
/// convey meaning that must not be silently exchanged in a calculator.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct SemanticDimension {
    #[serde(default)]
    pub plane_angle: i8,
    #[serde(default)]
    pub solid_angle: i8,
}

impl SemanticDimension {
    #[must_use]
    pub const fn plane_angle() -> Self {
        Self {
            plane_angle: 1,
            solid_angle: 0,
        }
    }

    #[must_use]
    pub const fn solid_angle() -> Self {
        Self {
            plane_angle: 0,
            solid_angle: 1,
        }
    }

    #[must_use]
    pub fn mul(&self, rhs: &Self) -> Self {
        Self {
            plane_angle: self.plane_angle.saturating_add(rhs.plane_angle),
            solid_angle: self.solid_angle.saturating_add(rhs.solid_angle),
        }
    }

    #[must_use]
    pub fn div(&self, rhs: &Self) -> Self {
        Self {
            plane_angle: self.plane_angle.saturating_sub(rhs.plane_angle),
            solid_angle: self.solid_angle.saturating_sub(rhs.solid_angle),
        }
    }

    #[must_use]
    pub fn powi(&self, exponent: i32) -> Option<Self> {
        let exponent = i8::try_from(exponent).ok()?;
        Some(Self {
            plane_angle: self.plane_angle.checked_mul(exponent)?,
            solid_angle: self.solid_angle.checked_mul(exponent)?,
        })
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.plane_angle == 0 && self.solid_angle == 0
    }
}

/// The representation of a logarithmic-ratio value.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogarithmicScale {
    Neper,
    Bel,
    Decibel,
}

impl LogarithmicScale {
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Neper => "Np",
            // `B` is deliberately reserved for bytes in SumSay's data-first
            // policy, so the logarithmic unit always renders by its word.
            Self::Bel => "bel",
            Self::Decibel => "dB",
        }
    }

    #[must_use]
    pub const fn is_power_level(self) -> bool {
        matches!(self, Self::Bel | Self::Decibel)
    }
}

/// A unit is either a linear conversion unit or a non-linear BIPM log unit.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitKind {
    #[default]
    Linear,
    Logarithmic(LogarithmicScale),
}

/// A unit definition. `factor` and `offset` convert a display magnitude into
/// the canonical base magnitude: `(value + offset) * factor`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Unit {
    id: String,
    dimension: Dimension,
    #[serde(default)]
    semantic_dimension: SemanticDimension,
    factor: Decimal,
    offset: Decimal,
    affine: bool,
    #[serde(default)]
    prefixable: bool,
    /// The number of canonical logarithmic scale units represented by one
    /// displayed unit. This stays at one for linear units and the standard
    /// `Np`, `bel`, and `dB` entries; word-only SumSay extensions such as
    /// `megabel` carry their SI-prefix factor here.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    log_multiple: Decimal,
    #[serde(default)]
    kind: UnitKind,
}

impl Unit {
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    #[must_use]
    pub fn dimension(&self) -> &Dimension {
        &self.dimension
    }

    #[must_use]
    pub fn semantic_dimension(&self) -> &SemanticDimension {
        &self.semantic_dimension
    }

    #[must_use]
    pub fn factor(&self) -> &Decimal {
        &self.factor
    }

    #[must_use]
    pub fn offset(&self) -> &Decimal {
        &self.offset
    }

    #[must_use]
    pub fn is_affine(&self) -> bool {
        self.affine
    }

    #[must_use]
    pub fn is_linear(&self) -> bool {
        matches!(self.kind, UnitKind::Linear)
    }

    #[must_use]
    pub fn logarithmic_scale(&self) -> Option<LogarithmicScale> {
        match self.kind {
            UnitKind::Linear => None,
            UnitKind::Logarithmic(scale) => Some(scale),
        }
    }

    /// The number of base logarithmic scale units represented by this unit.
    ///
    /// This is available only for logarithmic units. For example, `dB` has a
    /// multiple of one in the decibel scale, while the SumSay compatibility
    /// unit `megabel` has a multiple of one million bels.
    #[must_use]
    pub fn logarithmic_multiple(&self) -> Option<&Decimal> {
        self.logarithmic_scale().map(|_| &self.log_multiple)
    }

    /// The canonical spelling used when this logarithmic unit is displayed.
    #[must_use]
    pub fn logarithmic_display(&self) -> Option<&str> {
        self.logarithmic_scale().map(|_| self.id())
    }

    #[must_use]
    pub(crate) fn to_base(&self, value: &Decimal) -> Decimal {
        value.add(&self.offset).mul(&self.factor)
    }

    pub(crate) fn value_from_base(&self, value: &Decimal) -> Option<Decimal> {
        value
            .div(&self.factor)
            .map(|converted| converted.sub(&self.offset))
    }

    #[must_use]
    pub fn multiply(&self, rhs: &Self) -> Option<Self> {
        if !self.is_linear() || !rhs.is_linear() || self.affine || rhs.affine {
            return None;
        }
        Some(Self::linear(
            format!("{} {}", self.id, rhs.id),
            self.dimension.mul(&rhs.dimension),
            self.semantic_dimension.mul(&rhs.semantic_dimension),
            self.factor.mul(&rhs.factor),
            Decimal::zero(),
            false,
            false,
        ))
    }

    #[must_use]
    pub fn divide(&self, rhs: &Self) -> Option<Self> {
        if !self.is_linear() || !rhs.is_linear() || self.affine || rhs.affine {
            return None;
        }
        Some(Self::linear(
            format!("{}/{}", self.id, rhs.id),
            self.dimension.div(&rhs.dimension),
            self.semantic_dimension.div(&rhs.semantic_dimension),
            self.factor.div(&rhs.factor)?,
            Decimal::zero(),
            false,
            false,
        ))
    }

    #[must_use]
    pub fn powi(&self, exponent: i32) -> Option<Self> {
        if !self.is_linear() || self.affine {
            return None;
        }
        Some(Self::linear(
            format!("{}^{exponent}", self.id),
            self.dimension.powi(exponent)?,
            self.semantic_dimension.powi(exponent)?,
            self.factor.powi(exponent)?,
            Decimal::zero(),
            false,
            false,
        ))
    }

    fn linear(
        id: impl Into<String>,
        dimension: Dimension,
        semantic_dimension: SemanticDimension,
        factor: Decimal,
        offset: Decimal,
        affine: bool,
        prefixable: bool,
    ) -> Self {
        Self {
            id: id.into(),
            dimension,
            semantic_dimension,
            factor,
            offset,
            affine,
            prefixable,
            log_multiple: one(),
            kind: UnitKind::Linear,
        }
    }

    /// Construct a request-local CSS pixel unit from an explicit pixels-per-
    /// inch setting. Dynamic screen units never enter the immutable SI catalog.
    pub(crate) fn css_pixel(ppi: &Decimal) -> Option<Self> {
        if ppi.is_zero() || ppi.is_negative() {
            return None;
        }
        Some(Self::linear(
            "px",
            Dimension::full(1, 0, 0, 0, 0, 0, 0, 0),
            SemanticDimension::default(),
            decimal("0.0254").div(ppi)?,
            Decimal::zero(),
            false,
            false,
        ))
    }

    /// Construct a request-local CSS `em` unit from explicit screen settings.
    pub(crate) fn css_em(ppi: &Decimal, em_px: &Decimal) -> Option<Self> {
        if em_px.is_zero() || em_px.is_negative() {
            return None;
        }
        let pixel = Self::css_pixel(ppi)?;
        Some(Self::linear(
            "em",
            Dimension::full(1, 0, 0, 0, 0, 0, 0, 0),
            SemanticDimension::default(),
            pixel.factor.mul(em_px),
            Decimal::zero(),
            false,
            false,
        ))
    }

    fn logarithmic(id: impl Into<String>, scale: LogarithmicScale) -> Self {
        Self::logarithmic_with_multiple(id, scale, one())
    }

    fn logarithmic_with_multiple(
        id: impl Into<String>,
        scale: LogarithmicScale,
        log_multiple: Decimal,
    ) -> Self {
        Self {
            id: id.into(),
            dimension: Dimension::dimensionless(),
            semantic_dimension: SemanticDimension::default(),
            factor: Decimal::one(),
            offset: Decimal::zero(),
            affine: false,
            prefixable: false,
            log_multiple,
            kind: UnitKind::Logarithmic(scale),
        }
    }

    fn with_prefix(&self, prefix: Prefix) -> Option<Self> {
        if !self.prefixable || !self.is_linear() {
            return None;
        }
        let multiplier = Decimal::ten_to(prefix.exponent).ok()?;
        let factor = self.factor.mul(&multiplier);
        // Prefixing an affine degree changes its interval scale but must keep
        // the same zero point in canonical kelvins.
        let offset = if self.affine {
            self.offset.div(&multiplier)?
        } else {
            self.offset.clone()
        };
        Some(Self::linear(
            format!("{}{}", prefix.symbol, self.id),
            self.dimension.clone(),
            self.semantic_dimension.clone(),
            factor,
            offset,
            self.affine,
            false,
        ))
    }

    /// Create a word-only SI-prefixed bel extension. Symbols are deliberately
    /// excluded because `B` and forms such as `MB` belong to the SumSay data
    /// compatibility policy.
    fn with_word_prefix(&self, prefix: Prefix) -> Option<Self> {
        if self.logarithmic_scale()? != LogarithmicScale::Bel || self.id != "bel" {
            return None;
        }
        let multiple = self
            .log_multiple
            .mul(&Decimal::ten_to(prefix.exponent).ok()?);
        Some(Self::logarithmic_with_multiple(
            format!("{}{}", prefix.name, self.id),
            LogarithmicScale::Bel,
            multiple,
        ))
    }
}

#[derive(Clone, Copy)]
struct Prefix {
    symbol: &'static str,
    name: &'static str,
    exponent: i32,
}

const PREFIXES: [Prefix; 24] = [
    Prefix {
        symbol: "da",
        name: "deca",
        exponent: 1,
    },
    Prefix {
        symbol: "h",
        name: "hecto",
        exponent: 2,
    },
    Prefix {
        symbol: "k",
        name: "kilo",
        exponent: 3,
    },
    Prefix {
        symbol: "M",
        name: "mega",
        exponent: 6,
    },
    Prefix {
        symbol: "G",
        name: "giga",
        exponent: 9,
    },
    Prefix {
        symbol: "T",
        name: "tera",
        exponent: 12,
    },
    Prefix {
        symbol: "P",
        name: "peta",
        exponent: 15,
    },
    Prefix {
        symbol: "E",
        name: "exa",
        exponent: 18,
    },
    Prefix {
        symbol: "Z",
        name: "zetta",
        exponent: 21,
    },
    Prefix {
        symbol: "Y",
        name: "yotta",
        exponent: 24,
    },
    Prefix {
        symbol: "R",
        name: "ronna",
        exponent: 27,
    },
    Prefix {
        symbol: "Q",
        name: "quetta",
        exponent: 30,
    },
    Prefix {
        symbol: "d",
        name: "deci",
        exponent: -1,
    },
    Prefix {
        symbol: "c",
        name: "centi",
        exponent: -2,
    },
    Prefix {
        symbol: "m",
        name: "milli",
        exponent: -3,
    },
    Prefix {
        symbol: "µ",
        name: "micro",
        exponent: -6,
    },
    Prefix {
        symbol: "n",
        name: "nano",
        exponent: -9,
    },
    Prefix {
        symbol: "p",
        name: "pico",
        exponent: -12,
    },
    Prefix {
        symbol: "f",
        name: "femto",
        exponent: -15,
    },
    Prefix {
        symbol: "a",
        name: "atto",
        exponent: -18,
    },
    Prefix {
        symbol: "z",
        name: "zepto",
        exponent: -21,
    },
    Prefix {
        symbol: "y",
        name: "yocto",
        exponent: -24,
    },
    Prefix {
        symbol: "r",
        name: "ronto",
        exponent: -27,
    },
    Prefix {
        symbol: "q",
        name: "quecto",
        exponent: -30,
    },
];

/// Everyday English spellings layered onto the formal catalog.
///
/// Keeping these aliases in one table makes the vocabulary intentional and
/// collision-checked, without attempting unsafe general English pluralization.
const PRACTICAL_WORD_ALIASES: &[(&str, &str)] = &[
    ("secs", "s"),
    ("mins", "min"),
    ("hrs", "h"),
    ("wks", "wk"),
    ("amps", "A"),
    ("degree celsius", "°C"),
    ("degrees celsius", "°C"),
    ("deg c", "°C"),
    ("degree fahrenheit", "°F"),
    ("degrees fahrenheit", "°F"),
    ("deg f", "°F"),
    ("metric ton", "t"),
    ("metric tons", "t"),
    ("metric tonne", "t"),
    ("metric tonnes", "t"),
    ("atomic mass unit", "Da"),
    ("atomic mass units", "Da"),
    ("unified atomic mass unit", "Da"),
    ("unified atomic mass units", "Da"),
    ("amu", "Da"),
    ("astronomical unit", "au"),
    ("astronomical units", "au"),
    ("nautical mile", "nautical_mile"),
    ("nautical miles", "nautical_mile"),
    ("micron", "µm"),
    ("microns", "µm"),
    ("ångström", "Å"),
    ("ångströms", "Å"),
    ("fluid oz", "fl oz"),
];

/// The immutable, explicitly versioned catalog used by the evaluator.
#[derive(Clone, Debug)]
pub struct UnitCatalog {
    version: &'static str,
    symbols: BTreeMap<String, Unit>,
    words: BTreeMap<String, Unit>,
}

impl Default for UnitCatalog {
    fn default() -> Self {
        Self::standard()
    }
}

impl UnitCatalog {
    #[must_use]
    pub fn standard() -> Self {
        let mut catalog = Self {
            version: "si-bipm-2026-v5",
            symbols: BTreeMap::new(),
            words: BTreeMap::new(),
        };

        let length = Dimension::full(1, 0, 0, 0, 0, 0, 0, 0);
        let mass = Dimension::full(0, 1, 0, 0, 0, 0, 0, 0);
        let time = Dimension::full(0, 0, 1, 0, 0, 0, 0, 0);
        let current = Dimension::full(0, 0, 0, 1, 0, 0, 0, 0);
        let temperature = Dimension::full(0, 0, 0, 0, 1, 0, 0, 0);
        let amount = Dimension::full(0, 0, 0, 0, 0, 1, 0, 0);
        let luminous = Dimension::full(0, 0, 0, 0, 0, 0, 1, 0);
        let data = Dimension::full(0, 0, 0, 0, 0, 0, 0, 1);
        let empty = SemanticDimension::default();

        // Seven SI base units. Gram is a prefixable mass atom whose base is kg.
        catalog.add_linear(
            "m",
            &["m"],
            &["meter", "meters", "metre", "metres"],
            length.clone(),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "kg",
            &["kg"],
            &["kilogram", "kilograms"],
            mass.clone(),
            empty.clone(),
            one(),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "g",
            &["g"],
            &["gram", "grams"],
            mass.clone(),
            empty.clone(),
            decimal("1e-3"),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "s",
            &["s"],
            &["sec", "second", "seconds"],
            time.clone(),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "A",
            &["A"],
            &["ampere", "amperes", "amp"],
            current.clone(),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "K",
            &["K"],
            &["kelvin", "kelvins"],
            temperature.clone(),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "mol",
            &["mol"],
            &["mole", "moles"],
            amount.clone(),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "cd",
            &["cd"],
            &["candela", "candelas"],
            luminous.clone(),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );

        // The 22 named SI derived units.
        catalog.add_linear(
            "rad",
            &["rad"],
            &["radian", "radians"],
            Dimension::dimensionless(),
            SemanticDimension::plane_angle(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "sr",
            &["sr"],
            &["steradian", "steradians"],
            Dimension::dimensionless(),
            SemanticDimension::solid_angle(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "Hz",
            &["Hz"],
            &["hertz"],
            time.powi(-1).expect("static dimension"),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "N",
            &["N"],
            &["newton", "newtons"],
            Dimension::full(1, 1, -2, 0, 0, 0, 0, 0),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "Pa",
            &["Pa"],
            &["pascal", "pascals"],
            Dimension::full(-1, 1, -2, 0, 0, 0, 0, 0),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "J",
            &["J"],
            &["joule", "joules"],
            Dimension::full(2, 1, -2, 0, 0, 0, 0, 0),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "W",
            &["W"],
            &["watt", "watts"],
            Dimension::full(2, 1, -3, 0, 0, 0, 0, 0),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "C",
            &["C"],
            &["coulomb", "coulombs"],
            Dimension::full(0, 0, 1, 1, 0, 0, 0, 0),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "V",
            &["V"],
            &["volt", "volts"],
            Dimension::full(2, 1, -3, -1, 0, 0, 0, 0),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "F",
            &["F"],
            &["farad", "farads"],
            Dimension::full(-2, -1, 4, 2, 0, 0, 0, 0),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "Ω",
            &["Ω"],
            &["ohm", "ohms"],
            Dimension::full(2, 1, -3, -2, 0, 0, 0, 0),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "S",
            &["S"],
            &["siemens"],
            Dimension::full(-2, -1, 3, 2, 0, 0, 0, 0),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "Wb",
            &["Wb"],
            &["weber", "webers"],
            Dimension::full(2, 1, -2, -1, 0, 0, 0, 0),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "T",
            &["T"],
            &["tesla", "teslas"],
            Dimension::full(0, 1, -2, -1, 0, 0, 0, 0),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "H",
            &["H"],
            &["henry", "henries"],
            Dimension::full(2, 1, -2, -2, 0, 0, 0, 0),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "°C",
            &["°C"],
            &["celsius", "degc", "degree_celsius"],
            temperature.clone(),
            empty.clone(),
            one(),
            decimal("273.15"),
            true,
            true,
        );
        catalog.add_linear(
            "lm",
            &["lm"],
            &["lumen", "lumens"],
            luminous.clone(),
            SemanticDimension::solid_angle(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "lx",
            &["lx"],
            &["lux"],
            Dimension::full(-2, 0, 0, 0, 0, 0, 1, 0),
            SemanticDimension::solid_angle(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "Bq",
            &["Bq"],
            &["becquerel", "becquerels"],
            time.powi(-1).expect("static dimension"),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "Gy",
            &["Gy"],
            &["gray", "grays"],
            Dimension::full(2, 0, -2, 0, 0, 0, 0, 0),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "Sv",
            &["Sv"],
            &["sievert", "sieverts"],
            Dimension::full(2, 0, -2, 0, 0, 0, 0, 0),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "kat",
            &["kat"],
            &["katal", "katals"],
            Dimension::full(0, 0, -1, 0, 0, 1, 0, 0),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );

        // Existing useful imperial units and non-SI temperatures.
        catalog.add_linear(
            "in",
            &[],
            &["inch", "inches"],
            length.clone(),
            empty.clone(),
            decimal("0.0254"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "ft",
            &["ft"],
            &["foot", "feet"],
            length.clone(),
            empty.clone(),
            decimal("0.3048"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "yd",
            &["yd"],
            &["yard", "yards"],
            length.clone(),
            empty.clone(),
            decimal("0.9144"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "mi",
            &["mi"],
            &["mile", "miles"],
            length.clone(),
            empty.clone(),
            decimal("1609.344"),
            zero(),
            false,
            false,
        );
        // Everyday customary length units. Factors are exact definitions
        // expressed in metres so they remain deterministic Decimal values.
        catalog.add_linear(
            "mil",
            &["mil"],
            &["mil", "mils"],
            length.clone(),
            empty.clone(),
            decimal("0.0000254"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "pt",
            &["pt", "pts"],
            &["point", "points"],
            length.clone(),
            empty.clone(),
            decimal("0.0003527777777777777777777777777777778"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "line",
            &[],
            &["line", "lines"],
            length.clone(),
            empty.clone(),
            decimal("0.002116666666666666666666666666666667"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "hand",
            &[],
            &["hand", "hands"],
            length.clone(),
            empty.clone(),
            decimal("0.1016"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "rod",
            &[],
            &["rod", "rods"],
            length.clone(),
            empty.clone(),
            decimal("5.0292"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "chain",
            &[],
            &["chain", "chains"],
            length.clone(),
            empty.clone(),
            decimal("20.1168"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "furlong",
            &[],
            &["furlong", "furlongs"],
            length.clone(),
            empty.clone(),
            decimal("201.168"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "cable",
            &[],
            &["cable", "cables"],
            length.clone(),
            empty.clone(),
            decimal("185.2"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "league",
            &[],
            &["league", "leagues"],
            length.clone(),
            empty.clone(),
            decimal("4828.032"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "lb",
            &["lb"],
            &["lbs", "pound", "pounds"],
            mass.clone(),
            empty.clone(),
            decimal("0.45359237"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "oz",
            &["oz"],
            &["ounce", "ounces"],
            mass.clone(),
            empty.clone(),
            decimal("0.028349523125"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "stone",
            &[],
            &["stone", "stones"],
            mass.clone(),
            empty.clone(),
            decimal("6.35029318"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "carat",
            &[],
            &["carat", "carats"],
            mass.clone(),
            empty.clone(),
            decimal("0.0002"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "centner",
            &[],
            &["centner", "centners"],
            mass.clone(),
            empty.clone(),
            decimal("100"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "°F",
            &["°F"],
            &["fahrenheit", "degf", "degree_fahrenheit"],
            temperature.clone(),
            empty.clone(),
            decimal("0.5555555555555555555555555555555556"),
            decimal("459.67"),
            true,
            false,
        );

        // BIPM Table 8: time, angle, historic decimal units, and specialized units.
        catalog.add_linear(
            "min",
            &["min"],
            &["minute", "minutes"],
            time.clone(),
            empty.clone(),
            decimal("60"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "h",
            &["h"],
            &["hr", "hour", "hours"],
            time.clone(),
            empty.clone(),
            decimal("3600"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "d",
            &["d"],
            &["day", "days"],
            time.clone(),
            empty.clone(),
            decimal("86400"),
            zero(),
            false,
            false,
        );
        // Calendar-style durations follow Numi's fixed conversion convention:
        // one year is 365 days and one month is one twelfth of that year.
        // Date arithmetic itself remains an explicit temporal operation.
        catalog.add_linear(
            "wk",
            &["wk"],
            &["week", "weeks"],
            time.clone(),
            empty.clone(),
            decimal("604800"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "month",
            &[],
            &["month", "months"],
            time.clone(),
            empty.clone(),
            decimal("2628000"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "year",
            &[],
            &["year", "years"],
            time.clone(),
            empty.clone(),
            decimal("31536000"),
            zero(),
            false,
            false,
        );
        let pi = Decimal::pi().expect("deterministic pi");
        catalog.add_linear(
            "°",
            &["°"],
            &["degree", "degrees", "deg"],
            Dimension::dimensionless(),
            SemanticDimension::plane_angle(),
            pi.div(&decimal("180")).expect("static degree"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "′",
            &["′"],
            &["arcmin", "arcminute", "arcminutes"],
            Dimension::dimensionless(),
            SemanticDimension::plane_angle(),
            pi.div(&decimal("10800")).expect("static arcminute"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "″",
            &["″"],
            &["arcsec", "arcsecond", "arcseconds"],
            Dimension::dimensionless(),
            SemanticDimension::plane_angle(),
            pi.div(&decimal("648000")).expect("static arcsecond"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "a",
            &["a"],
            &["are", "ares"],
            Dimension::full(2, 0, 0, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("100"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "ha",
            &["ha"],
            &["hectare", "hectares"],
            Dimension::full(2, 0, 0, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("10000"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "acre",
            &[],
            &["acre", "acres"],
            Dimension::full(2, 0, 0, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("4046.8564224"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "barn",
            &[],
            &["barn", "barns"],
            Dimension::full(2, 0, 0, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("1e-28"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "L",
            &["l", "L"],
            &["liter", "liters", "litre", "litres"],
            Dimension::full(3, 0, 0, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("1e-3"),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "mL",
            &["mL", "ml", "cc"],
            &["milliliter", "milliliters", "millilitre", "millilitres"],
            Dimension::full(3, 0, 0, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("1e-6"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "t",
            &["t"],
            &["tonne", "tonnes", "metric_ton", "metric_tons"],
            mass.clone(),
            empty.clone(),
            decimal("1000"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "Å",
            &["Å"],
            &["angstrom", "angstroms"],
            length.clone(),
            empty.clone(),
            decimal("1e-10"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "Gal",
            &["Gal"],
            &["galileo", "galileos"],
            Dimension::full(1, 0, -2, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("1e-2"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "bar",
            &["bar"],
            &["bars"],
            Dimension::full(-1, 1, -2, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("1e5"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "Da",
            &["Da", "u", "amu"],
            &["dalton", "daltons", "atomic_mass_unit"],
            mass.clone(),
            empty.clone(),
            decimal("1.66053906892e-27"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "au",
            &["au", "AU"],
            &["astronomical_unit", "astronomicalunit"],
            length.clone(),
            empty.clone(),
            decimal("149597870700"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "nautical_mile",
            &["nmi"],
            &["nautical_mile", "nauticalmile"],
            length.clone(),
            empty.clone(),
            decimal("1852"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "knot",
            &["kn"],
            &["knot", "knots"],
            Dimension::full(1, 0, -1, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("0.5144444444444444444444444444444444"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "eV",
            &["eV"],
            &["electronvolt", "electronvolts"],
            Dimension::full(2, 1, -2, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("1.602176634e-19"),
            zero(),
            false,
            false,
        );
        catalog.add_logarithmic("Np", &["Np"], &["neper", "nepers"], LogarithmicScale::Neper);
        catalog.add_logarithmic("bel", &[], &["bel", "bels"], LogarithmicScale::Bel);
        catalog.add_logarithmic(
            "dB",
            &["dB"],
            &["decibel", "decibels"],
            LogarithmicScale::Decibel,
        );
        catalog.add_linear(
            "var",
            &["var"],
            &["vars", "volt_ampere_reactive"],
            Dimension::full(2, 1, -3, 0, 0, 0, 0, 0),
            empty.clone(),
            one(),
            zero(),
            false,
            false,
        );

        // Existing calculator speed aliases are convenient names; slash forms
        // now parse through UnitExpr rather than living in the atomic catalog.
        catalog.add_linear(
            "mps",
            &["mps"],
            &[],
            Dimension::full(1, 0, -1, 0, 0, 0, 0, 0),
            empty.clone(),
            one(),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "kph",
            &["kph", "kmh", "kmph"],
            &[],
            Dimension::full(1, 0, -1, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("0.2777777777777777777777777777777778"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "mph",
            &["mph"],
            &[],
            Dimension::full(1, 0, -1, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("0.44704"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "gal",
            &["gal", "gals"],
            &["gallon", "gallons"],
            Dimension::full(3, 0, 0, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("0.003785411784"),
            zero(),
            false,
            false,
        );
        // The unqualified US customary fluid ounce is a volume unit. It has
        // its own explicit spellings because bare `oz` stays the familiar
        // avoirdupois mass ounce outside conversion-specific resolution.
        // One US fluid ounce is exactly one 128th of the US liquid gallon.
        catalog.add_linear(
            "fl oz",
            &[],
            &[
                "floz",
                "fl oz",
                "fluid ounce",
                "fluid ounces",
                "us floz",
                "us fl oz",
                "us fluid ounce",
                "us fluid ounces",
            ],
            Dimension::full(3, 0, 0, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("0.0000295735295625"),
            zero(),
            false,
            false,
        );
        // Imperial fluid ounces are deliberately explicit. The runtime must
        // never infer this regional unit from a bare `oz` or `fl oz`.
        catalog.add_linear(
            "imp fl oz",
            &[],
            &[
                "imp floz",
                "imp fl oz",
                "imperial floz",
                "imperial fl oz",
                "imperial fluid ounce",
                "imperial fluid ounces",
            ],
            Dimension::full(3, 0, 0, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("0.0000284130625"),
            zero(),
            false,
            false,
        );
        // US customary liquid-volume units, defined from the existing US
        // gallon. They intentionally use explicit decimal factors rather
        // than a regional locale heuristic.
        catalog.add_linear(
            "qt",
            &["qt", "qts"],
            &["quart", "quarts"],
            Dimension::full(3, 0, 0, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("0.000946352946"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "pint",
            &[],
            &["pint", "pints"],
            Dimension::full(3, 0, 0, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("0.000473176473"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "cup",
            &[],
            &["cup", "cups"],
            Dimension::full(3, 0, 0, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("0.000236588236"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "tbsp",
            &["tbsp", "tbsps"],
            &["tablespoon", "tablespoons"],
            Dimension::full(3, 0, 0, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("0.00001478676478125"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "tsp",
            &["tsp", "tsps"],
            &["teaspoon", "teaspoons"],
            Dimension::full(3, 0, 0, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("0.00000492892159375"),
            zero(),
            false,
            false,
        );

        // Everyday conventional units. Their factors are pinned Decimal
        // values or deterministic expressions over the existing Decimal pi;
        // no binary floating-point conversion enters the catalog.
        catalog.add_linear(
            "gr",
            &["gr"],
            &["grain", "grains"],
            mass.clone(),
            empty.clone(),
            decimal("0.00006479891"),
            zero(),
            false,
            false,
        );
        // Do not register bare `ton`: it is regionally ambiguous. The short
        // and long tons remain explicit alongside the BIPM metric tonne.
        catalog.add_linear(
            "short_ton",
            &[],
            &["short ton", "short tons", "us ton", "us tons"],
            mass.clone(),
            empty.clone(),
            decimal("907.18474"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "long_ton",
            &[],
            &["long ton", "long tons", "imperial ton", "imperial tons"],
            mass.clone(),
            empty.clone(),
            decimal("1016.0469088"),
            zero(),
            false,
            false,
        );

        let pressure = Dimension::full(-1, 1, -2, 0, 0, 0, 0, 0);
        catalog.add_linear(
            "atm",
            &["atm"],
            &["atmosphere", "atmospheres"],
            pressure.clone(),
            empty.clone(),
            decimal("101325"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "psi",
            &["psi"],
            &[],
            pressure.clone(),
            empty.clone(),
            decimal("6894.757293168"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "Torr",
            &["Torr"],
            &["torr"],
            pressure.clone(),
            empty.clone(),
            decimal("101325")
                .div(&decimal("760"))
                .expect("static Torr factor"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "mmHg",
            &["mmHg"],
            &[],
            pressure,
            empty.clone(),
            decimal("133.322387415"),
            zero(),
            false,
            false,
        );

        let energy = Dimension::full(2, 1, -2, 0, 0, 0, 0, 0);
        catalog.add_linear(
            "Wh",
            &["Wh"],
            &["watt hour", "watt hours"],
            energy.clone(),
            empty.clone(),
            decimal("3600"),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "cal",
            &["cal"],
            &[
                "calorie",
                "calories",
                "thermochemical calorie",
                "thermochemical calories",
            ],
            energy.clone(),
            empty.clone(),
            decimal("4.184"),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "Cal",
            &["Cal"],
            &["food calorie", "food calories"],
            energy.clone(),
            empty.clone(),
            decimal("4184"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "Btu_IT",
            &["Btu", "BTU"],
            &[
                "btu",
                "btus",
                "btu it",
                "btu its",
                "international table btu",
                "international table btus",
            ],
            energy.clone(),
            empty.clone(),
            decimal("1055.05585262"),
            zero(),
            false,
            false,
        );

        let force = Dimension::full(1, 1, -2, 0, 0, 0, 0, 0);
        catalog.add_linear(
            "lbf",
            &["lbf"],
            &["pound force", "pound forces"],
            force,
            empty.clone(),
            decimal("4.4482216152605"),
            zero(),
            false,
            false,
        );
        let power = Dimension::full(2, 1, -3, 0, 0, 0, 0, 0);
        catalog.add_linear(
            "hp",
            &["hp"],
            &[
                "horsepower",
                "horsepowers",
                "mechanical horsepower",
                "mechanical horsepowers",
            ],
            power,
            empty.clone(),
            decimal("745.69987158227022"),
            zero(),
            false,
            false,
        );

        catalog.add_linear(
            "turn",
            &["turn"],
            &["turns", "revolution", "revolutions"],
            Dimension::dimensionless(),
            SemanticDimension::plane_angle(),
            pi.mul(&decimal("2")),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "gon",
            &["gon"],
            &["gons", "grad", "grads", "gradian", "gradians"],
            Dimension::dimensionless(),
            SemanticDimension::plane_angle(),
            pi.div(&decimal("200")).expect("static gon factor"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "rpm",
            &["rpm"],
            &[],
            time.powi(-1).expect("static dimension"),
            SemanticDimension::plane_angle(),
            pi.div(&decimal("30")).expect("static rpm factor"),
            zero(),
            false,
            false,
        );

        let acceleration = Dimension::full(1, 0, -2, 0, 0, 0, 0, 0);
        catalog.add_linear(
            "g0",
            &["g0"],
            &["standard gravity", "gee", "gees"],
            acceleration,
            empty.clone(),
            decimal("9.80665"),
            zero(),
            false,
            false,
        );
        catalog.add_linear(
            "fps",
            &["fps"],
            &[],
            Dimension::full(1, 0, -1, 0, 0, 0, 0, 0),
            empty.clone(),
            decimal("0.3048"),
            zero(),
            false,
            false,
        );

        catalog.add_practical_word_aliases();

        // Data-first extension. The canonical data base is a bit; bytes are
        // eight bits. Prefix expansion supplies kb, Mb, GB, TB, and beyond.
        catalog.add_linear(
            "b",
            &["b"],
            &["bit", "bits"],
            data.clone(),
            empty.clone(),
            one(),
            zero(),
            false,
            true,
        );
        catalog.add_linear(
            "B",
            &["B"],
            &["byte", "bytes"],
            data.clone(),
            empty.clone(),
            decimal("8"),
            zero(),
            false,
            true,
        );
        let kilobyte = catalog.resolve_owned("kB").expect("generated kilobyte");
        catalog.add_symbol_alias("KB", kilobyte);
        let gigabit = catalog.resolve_owned("Gb").expect("generated gigabit");
        catalog.add_symbol_alias("gb", gigabit);
        for (symbol, singular, plural, exponent) in [
            ("KiB", "kibibyte", "kibibytes", 10),
            ("MiB", "mebibyte", "mebibytes", 20),
            ("GiB", "gibibyte", "gibibytes", 30),
            ("TiB", "tebibyte", "tebibytes", 40),
            ("PiB", "pebibyte", "pebibytes", 50),
            ("EiB", "exbibyte", "exbibytes", 60),
            ("ZiB", "zebibyte", "zebibytes", 70),
            ("YiB", "yobibyte", "yobibytes", 80),
            ("RiB", "robibyte", "robibytes", 90),
            ("QiB", "quebibyte", "quebibytes", 100),
        ] {
            // The canonical SumSay data unit is a bit, while the IEC names
            // and symbols here denote binary bytes.
            let factor = Decimal::from(8_i64).mul(
                &Decimal::from(2_i64)
                    .powi(exponent)
                    .expect("binary data factor"),
            );
            catalog.add_linear(
                symbol,
                &[symbol],
                &[singular, plural],
                data.clone(),
                empty.clone(),
                factor,
                zero(),
                false,
                false,
            );
        }

        catalog
    }

    #[must_use]
    pub fn version(&self) -> &'static str {
        self.version
    }

    /// Resolve a registered static symbol or word alias. Dynamic prefixed
    /// units intentionally require [`Self::resolve_owned`].
    #[must_use]
    pub fn resolve(&self, spelling: &str) -> Option<&Unit> {
        self.symbols.get(spelling).or_else(|| {
            is_word_alias(spelling)
                .then(|| normalize_word(spelling))
                .and_then(|word| self.words.get(&word))
        })
    }

    #[must_use]
    pub fn resolve_owned(&self, spelling: &str) -> Option<Unit> {
        self.resolve(spelling)
            .cloned()
            .or_else(|| self.resolve_dynamic(spelling))
    }

    #[must_use]
    pub fn can_resolve_atom(&self, spelling: &str) -> bool {
        self.resolve_owned(spelling).is_some()
    }

    /// Resolve only an SI-prefixed dynamic atom, never a registered alias.
    #[must_use]
    pub fn resolve_dynamic(&self, spelling: &str) -> Option<Unit> {
        self.resolve_prefixed_symbol(spelling)
            .or_else(|| self.resolve_prefixed_word(spelling))
    }

    fn resolve_prefixed_symbol(&self, spelling: &str) -> Option<Unit> {
        let normalized_micro = spelling.strip_prefix('μ').map(|rest| format!("µ{rest}"));
        let spelling = normalized_micro.as_deref().unwrap_or(spelling);
        let ascii_micro = spelling.strip_prefix('u').map(|rest| format!("µ{rest}"));
        let spelling = ascii_micro.as_deref().unwrap_or(spelling);
        PREFIXES.iter().find_map(|prefix| {
            spelling
                .strip_prefix(prefix.symbol)
                .and_then(|base_symbol| {
                    (!base_symbol.is_empty())
                        .then(|| self.symbols.get(base_symbol))
                        .flatten()
                        .and_then(|base| base.with_prefix(*prefix))
                })
        })
    }

    fn resolve_prefixed_word(&self, spelling: &str) -> Option<Unit> {
        let word = normalize_word(spelling);
        PREFIXES.iter().find_map(|prefix| {
            word.strip_prefix(prefix.name).and_then(|base_word| {
                (!base_word.is_empty())
                    .then(|| self.words.get(base_word))
                    .flatten()
                    .and_then(|base| {
                        base.with_prefix(*prefix)
                            .or_else(|| base.with_word_prefix(*prefix))
                    })
            })
        })
    }

    fn add_practical_word_aliases(&mut self) {
        for (alias, target) in PRACTICAL_WORD_ALIASES {
            let unit = self
                .resolve_owned(target)
                .unwrap_or_else(|| panic!("missing practical-alias target `{target}`"));
            self.add_word_alias(alias, unit);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn add_linear(
        &mut self,
        id: &str,
        symbols: &[&str],
        words: &[&str],
        dimension: Dimension,
        semantic_dimension: SemanticDimension,
        factor: Decimal,
        offset: Decimal,
        affine: bool,
        prefixable: bool,
    ) {
        let unit = Unit::linear(
            id,
            dimension,
            semantic_dimension,
            factor,
            offset,
            affine,
            prefixable,
        );
        self.add_aliases(symbols, words, unit);
    }

    fn add_logarithmic(
        &mut self,
        id: &str,
        symbols: &[&str],
        words: &[&str],
        scale: LogarithmicScale,
    ) {
        self.add_aliases(symbols, words, Unit::logarithmic(id, scale));
    }

    fn add_aliases(&mut self, symbols: &[&str], words: &[&str], unit: Unit) {
        for symbol in symbols {
            self.add_symbol_alias(symbol, unit.clone());
        }
        for word in words {
            self.add_word_alias(word, unit.clone());
        }
    }

    fn add_symbol_alias(&mut self, symbol: &str, unit: Unit) {
        let existing = self.symbols.insert(symbol.to_owned(), unit);
        assert!(existing.is_none(), "duplicate unit symbol alias `{symbol}`");
    }

    fn add_word_alias(&mut self, word: &str, unit: Unit) {
        let word = normalize_word(word);
        let existing = self.words.insert(word.clone(), unit);
        assert!(existing.is_none(), "duplicate unit word alias `{word}`");
    }
}

fn is_word_alias(spelling: &str) -> bool {
    spelling.chars().count() > 1
        && spelling
            .chars()
            .all(|character| character.is_alphabetic() || character == '_' || character == ' ')
}

fn normalize_word(word: &str) -> String {
    word.to_lowercase()
}

fn decimal(value: &str) -> Decimal {
    Decimal::parse(value).expect("static decimal")
}

fn one() -> Decimal {
    Decimal::one()
}

fn is_one(value: &Decimal) -> bool {
    value == &Decimal::one()
}

fn zero() -> Decimal {
    Decimal::zero()
}

#[cfg(test)]
mod tests {
    use super::{Dimension, LogarithmicScale, SemanticDimension, Unit, UnitCatalog};
    use crate::Decimal;

    #[allow(clippy::too_many_arguments)]
    fn dimension(
        length: i8,
        mass: i8,
        time: i8,
        electric_current: i8,
        temperature: i8,
        amount_of_substance: i8,
        luminous_intensity: i8,
        data: i8,
    ) -> Dimension {
        Dimension::full(
            length,
            mass,
            time,
            electric_current,
            temperature,
            amount_of_substance,
            luminous_intensity,
            data,
        )
    }

    fn assert_linear(
        catalog: &UnitCatalog,
        spelling: &str,
        expected_id: &str,
        expected_dimension: Dimension,
        expected_semantic_dimension: SemanticDimension,
        expected_factor: &str,
    ) {
        let unit = catalog
            .resolve_owned(spelling)
            .unwrap_or_else(|| panic!("missing unit `{spelling}`"));
        assert!(unit.is_linear(), "`{spelling}` must be a linear unit");
        assert_eq!(unit.id(), expected_id, "unexpected id for `{spelling}`");
        assert_eq!(
            unit.dimension(),
            &expected_dimension,
            "unexpected physical dimension for `{spelling}`"
        );
        assert_eq!(
            unit.semantic_dimension(),
            &expected_semantic_dimension,
            "unexpected semantic dimension for `{spelling}`"
        );
        assert_eq!(
            unit.factor(),
            &Decimal::parse(expected_factor).unwrap(),
            "unexpected conversion factor for `{spelling}`"
        );
    }

    #[test]
    fn resolves_case_sensitive_symbols_and_friendly_names() {
        let catalog = UnitCatalog::standard();
        assert_eq!(catalog.resolve_owned("Pa").unwrap().id(), "Pa");
        assert!(catalog.resolve_owned("pa").is_none());
        assert_eq!(catalog.resolve_owned("PASCAL").unwrap().id(), "Pa");
        assert_eq!(catalog.resolve_owned("Ω").unwrap().id(), "Ω");
        assert_eq!(catalog.resolve_owned("ohm").unwrap().id(), "Ω");
        assert_eq!(catalog.resolve_owned("°F").unwrap().id(), "°F");
    }

    #[test]
    fn generates_the_full_si_prefix_range() {
        let catalog = UnitCatalog::standard();
        for (symbol, exponent) in [
            ("dam", 1),
            ("hm", 2),
            ("km", 3),
            ("Mm", 6),
            ("Gm", 9),
            ("Tm", 12),
            ("Pm", 15),
            ("Em", 18),
            ("Zm", 21),
            ("Ym", 24),
            ("Rm", 27),
            ("Qm", 30),
            ("dm", -1),
            ("cm", -2),
            ("mm", -3),
            ("µm", -6),
            ("nm", -9),
            ("pm", -12),
            ("fm", -15),
            ("am", -18),
            ("zm", -21),
            ("ym", -24),
            ("rm", -27),
            ("qm", -30),
        ] {
            assert_eq!(
                catalog.resolve_owned(symbol).unwrap().factor(),
                &Decimal::ten_to(exponent).unwrap(),
                "unexpected factor for `{symbol}`"
            );
        }
        assert_eq!(
            catalog.resolve_owned("µg").unwrap().factor(),
            &Decimal::parse("1e-9").unwrap()
        );
        assert_eq!(
            catalog.resolve_owned("Mg").unwrap().factor().canonical(),
            "1000"
        );
        assert!(catalog.resolve_owned("µkg").is_none());
    }

    #[test]
    fn resolves_prefixed_litres_and_word_only_prefixed_bels() {
        let catalog = UnitCatalog::standard();
        let empty = SemanticDimension::default();
        let volume = dimension(3, 0, 0, 0, 0, 0, 0, 0);

        assert_eq!(catalog.version(), "si-bipm-2026-v5");
        for spelling in ["dL", "decilitre", "decilitres"] {
            assert_linear(
                &catalog,
                spelling,
                "dL",
                volume.clone(),
                empty.clone(),
                "1e-4",
            );
        }

        for (spelling, expected_id, expected_multiple) in [
            ("kilobel", "kilobel", "1000"),
            ("kilobels", "kilobel", "1000"),
            ("megabel", "megabel", "1000000"),
            ("megabels", "megabel", "1000000"),
        ] {
            let unit = catalog.resolve_owned(spelling).unwrap();
            let expected_multiple = Decimal::parse(expected_multiple).unwrap();
            assert_eq!(unit.id(), expected_id);
            assert_eq!(unit.logarithmic_scale(), Some(LogarithmicScale::Bel));
            assert_eq!(unit.logarithmic_multiple(), Some(&expected_multiple));
        }

        assert!(catalog.can_resolve_atom("megabel"));
        assert!(catalog.resolve_owned("Mbel").is_none());
        assert!(catalog.resolve_owned("megadB").is_none());
        assert_eq!(catalog.resolve_owned("MB").unwrap().id(), "MB");
        assert_eq!(LogarithmicScale::Bel.symbol(), "bel");
    }

    #[test]
    fn resolves_everyday_customary_length_area_and_volume_units() {
        let catalog = UnitCatalog::standard();
        let empty = SemanticDimension::default();
        let length = dimension(1, 0, 0, 0, 0, 0, 0, 0);
        let area = dimension(2, 0, 0, 0, 0, 0, 0, 0);
        let volume = dimension(3, 0, 0, 0, 0, 0, 0, 0);

        for (spelling, expected_id, factor) in [
            ("mil", "mil", "0.0000254"),
            ("point", "pt", "0.0003527777777777777777777777777777778"),
            ("line", "line", "0.002116666666666666666666666666666667"),
            ("hand", "hand", "0.1016"),
            ("rod", "rod", "5.0292"),
            ("chain", "chain", "20.1168"),
            ("furlong", "furlong", "201.168"),
            ("cable", "cable", "185.2"),
            ("league", "league", "4828.032"),
        ] {
            assert_linear(
                &catalog,
                spelling,
                expected_id,
                length.clone(),
                empty.clone(),
                factor,
            );
        }
        assert_linear(
            &catalog,
            "acre",
            "acre",
            area,
            empty.clone(),
            "4046.8564224",
        );
        for (spelling, expected_id, factor) in [
            ("quart", "qt", "0.000946352946"),
            ("pint", "pint", "0.000473176473"),
            ("cup", "cup", "0.000236588236"),
            ("tablespoon", "tbsp", "0.00001478676478125"),
            ("teaspoon", "tsp", "0.00000492892159375"),
        ] {
            assert_linear(
                &catalog,
                spelling,
                expected_id,
                volume.clone(),
                empty.clone(),
                factor,
            );
        }
    }

    #[test]
    fn resolves_explicit_us_and_imperial_fluid_ounce_spellings() {
        let catalog = UnitCatalog::standard();
        let empty = SemanticDimension::default();
        let volume = dimension(3, 0, 0, 0, 0, 0, 0, 0);

        for spelling in [
            "floz",
            "fl oz",
            "FL OZ",
            "fluid ounce",
            "fluid ounces",
            "US fl oz",
            "us fluid ounces",
        ] {
            assert_linear(
                &catalog,
                spelling,
                "fl oz",
                volume.clone(),
                empty.clone(),
                "0.0000295735295625",
            );
        }

        for spelling in [
            "imp floz",
            "imp fl oz",
            "IMP FL OZ",
            "imperial floz",
            "imperial fl oz",
            "imperial fluid ounce",
            "imperial fluid ounces",
        ] {
            assert_linear(
                &catalog,
                spelling,
                "imp fl oz",
                volume.clone(),
                empty.clone(),
                "0.0000284130625",
            );
        }

        let millilitres = catalog.resolve_owned("mL").unwrap();
        for (spelling, expected_millilitres) in
            [("fl oz", "29.5735295625"), ("imp fl oz", "28.4130625")]
        {
            let ounce = catalog.resolve_owned(spelling).unwrap();
            let base = ounce.to_base(&Decimal::one());
            assert_eq!(
                millilitres.value_from_base(&base).unwrap().canonical(),
                expected_millilitres,
                "unexpected millilitre conversion for `{spelling}`"
            );
        }
    }

    #[test]
    fn preserves_the_interchangeable_millilitre_aliases() {
        let catalog = UnitCatalog::standard();
        let ml = catalog.resolve_owned("ml").expect("lowercase mL alias");
        let canonical = catalog.resolve_owned("mL").expect("canonical mL symbol");

        assert_eq!(ml.id(), "mL");
        assert_eq!(canonical.id(), "mL");
        assert_eq!(ml.factor(), canonical.factor());
        assert_eq!(ml.factor(), &Decimal::parse("1e-6").unwrap());
    }

    #[test]
    fn resolves_practical_vocabulary_aliases_without_unsafe_pluralization() {
        let catalog = UnitCatalog::standard();
        let empty = SemanticDimension::default();
        let length = dimension(1, 0, 0, 0, 0, 0, 0, 0);
        let mass = dimension(0, 1, 0, 0, 0, 0, 0, 0);
        let time = dimension(0, 0, 1, 0, 0, 0, 0, 0);
        let current = dimension(0, 0, 0, 1, 0, 0, 0, 0);
        let temperature = dimension(0, 0, 0, 0, 1, 0, 0, 0);
        let volume = dimension(3, 0, 0, 0, 0, 0, 0, 0);

        for (spelling, expected_id, expected_dimension, factor) in [
            ("secs", "s", time.clone(), "1"),
            ("mins", "min", time.clone(), "60"),
            ("hrs", "h", time.clone(), "3600"),
            ("wks", "wk", time.clone(), "604800"),
            ("amps", "A", current, "1"),
            ("degree Celsius", "°C", temperature.clone(), "1"),
            (
                "degrees Fahrenheit",
                "°F",
                temperature,
                "0.5555555555555555555555555555555556",
            ),
            ("metric tonne", "t", mass.clone(), "1000"),
            ("atomic mass unit", "Da", mass.clone(), "1.66053906892e-27"),
            (
                "unified atomic mass unit",
                "Da",
                mass.clone(),
                "1.66053906892e-27",
            ),
            ("amu", "Da", mass.clone(), "1.66053906892e-27"),
            ("astronomical unit", "au", length.clone(), "149597870700"),
            ("nautical mile", "nautical_mile", length.clone(), "1852"),
            ("microns", "µm", length.clone(), "1e-6"),
            ("ångströms", "Å", length, "1e-10"),
            ("fluid oz", "fl oz", volume.clone(), "0.0000295735295625"),
            ("cc", "mL", volume.clone(), "1e-6"),
            (
                "pts",
                "pt",
                dimension(1, 0, 0, 0, 0, 0, 0, 0),
                "0.0003527777777777777777777777777777778",
            ),
            ("qts", "qt", volume.clone(), "0.000946352946"),
            ("gals", "gal", volume.clone(), "0.003785411784"),
            ("tbsps", "tbsp", volume.clone(), "0.00001478676478125"),
            ("tsps", "tsp", volume, "0.00000492892159375"),
        ] {
            assert_linear(
                &catalog,
                spelling,
                expected_id,
                expected_dimension,
                empty.clone(),
                factor,
            );
        }

        assert_eq!(catalog.resolve_owned("AU").unwrap().id(), "au");
        assert_eq!(catalog.resolve_owned("nmi").unwrap().id(), "nautical_mile");
        assert_eq!(catalog.resolve_owned("kn").unwrap().id(), "knot");
        assert_eq!(catalog.resolve_owned("kmph").unwrap().id(), "kph");
        assert_eq!(catalog.resolve_owned("deg C").unwrap().id(), "°C");
        assert_eq!(catalog.resolve_owned("deg F").unwrap().id(), "°F");

        assert!(catalog.resolve_owned("ton").is_none());
        assert!(catalog.resolve_owned("kgs").is_none());
        assert!(catalog.resolve_owned("in").is_none());
    }

    #[test]
    fn contains_the_selected_everyday_conventional_units() {
        let catalog = UnitCatalog::standard();
        let empty = SemanticDimension::default();
        let mass = dimension(0, 1, 0, 0, 0, 0, 0, 0);
        let pressure = dimension(-1, 1, -2, 0, 0, 0, 0, 0);
        let energy = dimension(2, 1, -2, 0, 0, 0, 0, 0);
        let force = dimension(1, 1, -2, 0, 0, 0, 0, 0);
        let power = dimension(2, 1, -3, 0, 0, 0, 0, 0);
        let acceleration = dimension(1, 0, -2, 0, 0, 0, 0, 0);
        let speed = dimension(1, 0, -1, 0, 0, 0, 0, 0);

        for (spelling, expected_id, expected_dimension, factor) in [
            ("grain", "gr", mass.clone(), "0.00006479891"),
            ("US ton", "short_ton", mass.clone(), "907.18474"),
            ("short tons", "short_ton", mass.clone(), "907.18474"),
            ("Imperial ton", "long_ton", mass.clone(), "1016.0469088"),
            ("long tons", "long_ton", mass.clone(), "1016.0469088"),
            ("atm", "atm", pressure.clone(), "101325"),
            ("psi", "psi", pressure.clone(), "6894.757293168"),
            ("mmHg", "mmHg", pressure.clone(), "133.322387415"),
            ("Wh", "Wh", energy.clone(), "3600"),
            ("kWh", "kWh", energy.clone(), "3600000"),
            ("cal", "cal", energy.clone(), "4.184"),
            ("kcal", "kcal", energy.clone(), "4184"),
            ("Cal", "Cal", energy.clone(), "4184"),
            ("BTU", "Btu_IT", energy.clone(), "1055.05585262"),
            ("lbf", "lbf", force, "4.4482216152605"),
            ("hp", "hp", power, "745.69987158227022"),
            ("standard gravity", "g0", acceleration, "9.80665"),
            ("fps", "fps", speed, "0.3048"),
        ] {
            assert_linear(
                &catalog,
                spelling,
                expected_id,
                expected_dimension,
                empty.clone(),
                factor,
            );
        }

        let torr = catalog.resolve_owned("Torr").unwrap();
        assert_eq!(torr.id(), "Torr");
        assert_eq!(torr.dimension(), &pressure);
        assert_eq!(
            torr.factor(),
            &Decimal::parse("101325")
                .unwrap()
                .div(&Decimal::parse("760").unwrap())
                .unwrap()
        );
        assert_ne!(
            torr.factor(),
            catalog.resolve_owned("mmHg").unwrap().factor()
        );

        let plane_angle = SemanticDimension::plane_angle();
        let turn = catalog.resolve_owned("revolution").unwrap();
        assert_eq!(turn.id(), "turn");
        assert_eq!(turn.dimension(), &Dimension::dimensionless());
        assert_eq!(turn.semantic_dimension(), &plane_angle);
        assert_eq!(
            turn.factor(),
            &Decimal::pi().unwrap().mul(&Decimal::from(2_i64))
        );

        let gon = catalog.resolve_owned("grad").unwrap();
        assert_eq!(gon.id(), "gon");
        assert_eq!(gon.dimension(), &Dimension::dimensionless());
        assert_eq!(gon.semantic_dimension(), &plane_angle);
        assert_eq!(
            gon.factor(),
            &Decimal::pi().unwrap().div(&Decimal::from(200_i64)).unwrap()
        );

        let rpm = catalog.resolve_owned("rpm").unwrap();
        assert_eq!(rpm.dimension(), &dimension(0, 0, -1, 0, 0, 0, 0, 0));
        assert_eq!(rpm.semantic_dimension(), &plane_angle);
        assert_eq!(
            rpm.factor(),
            &Decimal::pi().unwrap().div(&Decimal::from(30_i64)).unwrap()
        );
        assert_ne!(
            rpm.semantic_dimension(),
            catalog.resolve_owned("Hz").unwrap().semantic_dimension()
        );
    }

    #[test]
    fn constructs_dynamic_css_units_from_explicit_settings() {
        let pixel = Unit::css_pixel(&Decimal::from(96_u64)).unwrap();
        let em = Unit::css_em(&Decimal::from(96_u64), &Decimal::from(20_u64)).unwrap();
        assert_eq!(pixel.id(), "px");
        assert_eq!(
            pixel.factor().canonical(),
            "0.0002645833333333333333333333333333333"
        );
        assert_eq!(em.id(), "em");
        assert_eq!(
            em.factor().canonical(),
            "0.005291666666666666666666666666666666"
        );
        assert!(Unit::css_pixel(&Decimal::zero()).is_none());
        assert!(Unit::css_em(&Decimal::from(96_u64), &Decimal::zero()).is_none());
    }

    #[test]
    fn contains_all_seven_si_base_units() {
        let catalog = UnitCatalog::standard();
        let empty = SemanticDimension::default();
        for (symbol, expected_id, expected_dimension, factor) in [
            ("m", "m", dimension(1, 0, 0, 0, 0, 0, 0, 0), "1"),
            ("kg", "kg", dimension(0, 1, 0, 0, 0, 0, 0, 0), "1"),
            ("s", "s", dimension(0, 0, 1, 0, 0, 0, 0, 0), "1"),
            ("A", "A", dimension(0, 0, 0, 1, 0, 0, 0, 0), "1"),
            ("K", "K", dimension(0, 0, 0, 0, 1, 0, 0, 0), "1"),
            ("mol", "mol", dimension(0, 0, 0, 0, 0, 1, 0, 0), "1"),
            ("cd", "cd", dimension(0, 0, 0, 0, 0, 0, 1, 0), "1"),
        ] {
            assert_linear(
                &catalog,
                symbol,
                expected_id,
                expected_dimension,
                empty.clone(),
                factor,
            );
        }
    }

    #[test]
    fn contains_all_twenty_two_named_si_units() {
        let catalog = UnitCatalog::standard();
        let empty = SemanticDimension::default();
        let plane_angle = SemanticDimension::plane_angle();
        let solid_angle = SemanticDimension::solid_angle();
        for (symbol, expected_dimension, expected_semantic_dimension) in [
            ("rad", Dimension::dimensionless(), plane_angle.clone()),
            ("sr", Dimension::dimensionless(), solid_angle.clone()),
            ("Hz", dimension(0, 0, -1, 0, 0, 0, 0, 0), empty.clone()),
            ("N", dimension(1, 1, -2, 0, 0, 0, 0, 0), empty.clone()),
            ("Pa", dimension(-1, 1, -2, 0, 0, 0, 0, 0), empty.clone()),
            ("J", dimension(2, 1, -2, 0, 0, 0, 0, 0), empty.clone()),
            ("W", dimension(2, 1, -3, 0, 0, 0, 0, 0), empty.clone()),
            ("C", dimension(0, 0, 1, 1, 0, 0, 0, 0), empty.clone()),
            ("V", dimension(2, 1, -3, -1, 0, 0, 0, 0), empty.clone()),
            ("F", dimension(-2, -1, 4, 2, 0, 0, 0, 0), empty.clone()),
            ("Ω", dimension(2, 1, -3, -2, 0, 0, 0, 0), empty.clone()),
            ("S", dimension(-2, -1, 3, 2, 0, 0, 0, 0), empty.clone()),
            ("Wb", dimension(2, 1, -2, -1, 0, 0, 0, 0), empty.clone()),
            ("T", dimension(0, 1, -2, -1, 0, 0, 0, 0), empty.clone()),
            ("H", dimension(2, 1, -2, -2, 0, 0, 0, 0), empty.clone()),
            ("°C", dimension(0, 0, 0, 0, 1, 0, 0, 0), empty.clone()),
            ("lm", dimension(0, 0, 0, 0, 0, 0, 1, 0), solid_angle.clone()),
            (
                "lx",
                dimension(-2, 0, 0, 0, 0, 0, 1, 0),
                solid_angle.clone(),
            ),
            ("Bq", dimension(0, 0, -1, 0, 0, 0, 0, 0), empty.clone()),
            ("Gy", dimension(2, 0, -2, 0, 0, 0, 0, 0), empty.clone()),
            ("Sv", dimension(2, 0, -2, 0, 0, 0, 0, 0), empty.clone()),
            ("kat", dimension(0, 0, -1, 0, 0, 1, 0, 0), empty.clone()),
        ] {
            assert_linear(
                &catalog,
                symbol,
                symbol,
                expected_dimension,
                expected_semantic_dimension,
                "1",
            );
        }
        assert!(catalog.resolve_owned("°C").unwrap().is_affine());
    }

    #[test]
    fn contains_every_bipm_table_eight_linear_entry() {
        let catalog = UnitCatalog::standard();
        let empty = SemanticDimension::default();
        let plane_angle = SemanticDimension::plane_angle();

        for (spelling, expected_id, expected_dimension, expected_semantic_dimension, factor) in [
            (
                "min",
                "min",
                dimension(0, 0, 1, 0, 0, 0, 0, 0),
                empty.clone(),
                "60",
            ),
            (
                "h",
                "h",
                dimension(0, 0, 1, 0, 0, 0, 0, 0),
                empty.clone(),
                "3600",
            ),
            (
                "d",
                "d",
                dimension(0, 0, 1, 0, 0, 0, 0, 0),
                empty.clone(),
                "86400",
            ),
            (
                "a",
                "a",
                dimension(2, 0, 0, 0, 0, 0, 0, 0),
                empty.clone(),
                "100",
            ),
            (
                "ha",
                "ha",
                dimension(2, 0, 0, 0, 0, 0, 0, 0),
                empty.clone(),
                "10000",
            ),
            (
                "barn",
                "barn",
                dimension(2, 0, 0, 0, 0, 0, 0, 0),
                empty.clone(),
                "1e-28",
            ),
            (
                "l",
                "L",
                dimension(3, 0, 0, 0, 0, 0, 0, 0),
                empty.clone(),
                "1e-3",
            ),
            (
                "L",
                "L",
                dimension(3, 0, 0, 0, 0, 0, 0, 0),
                empty.clone(),
                "1e-3",
            ),
            (
                "t",
                "t",
                dimension(0, 1, 0, 0, 0, 0, 0, 0),
                empty.clone(),
                "1000",
            ),
            (
                "Å",
                "Å",
                dimension(1, 0, 0, 0, 0, 0, 0, 0),
                empty.clone(),
                "1e-10",
            ),
            (
                "Gal",
                "Gal",
                dimension(1, 0, -2, 0, 0, 0, 0, 0),
                empty.clone(),
                "1e-2",
            ),
            (
                "bar",
                "bar",
                dimension(-1, 1, -2, 0, 0, 0, 0, 0),
                empty.clone(),
                "1e5",
            ),
            (
                "Da",
                "Da",
                dimension(0, 1, 0, 0, 0, 0, 0, 0),
                empty.clone(),
                "1.66053906892e-27",
            ),
            (
                "u",
                "Da",
                dimension(0, 1, 0, 0, 0, 0, 0, 0),
                empty.clone(),
                "1.66053906892e-27",
            ),
            (
                "au",
                "au",
                dimension(1, 0, 0, 0, 0, 0, 0, 0),
                empty.clone(),
                "149597870700",
            ),
            (
                "nautical_mile",
                "nautical_mile",
                dimension(1, 0, 0, 0, 0, 0, 0, 0),
                empty.clone(),
                "1852",
            ),
            (
                "knot",
                "knot",
                dimension(1, 0, -1, 0, 0, 0, 0, 0),
                empty.clone(),
                "0.5144444444444444444444444444444444",
            ),
            (
                "eV",
                "eV",
                dimension(2, 1, -2, 0, 0, 0, 0, 0),
                empty.clone(),
                "1.602176634e-19",
            ),
            (
                "var",
                "var",
                dimension(2, 1, -3, 0, 0, 0, 0, 0),
                empty.clone(),
                "1",
            ),
        ] {
            assert_linear(
                &catalog,
                spelling,
                expected_id,
                expected_dimension,
                expected_semantic_dimension,
                factor,
            );
        }

        for (spelling, denominator) in [("°", 180_i64), ("′", 10_800), ("″", 648_000)] {
            let unit = catalog.resolve_owned(spelling).unwrap();
            assert_eq!(unit.id(), spelling);
            assert_eq!(unit.dimension(), &Dimension::dimensionless());
            assert_eq!(unit.semantic_dimension(), &plane_angle);
            assert_eq!(
                unit.factor(),
                &Decimal::pi()
                    .unwrap()
                    .div(&Decimal::from(denominator))
                    .unwrap()
            );
        }
    }

    #[test]
    fn retains_table_eight_logarithmic_units_without_reclaiming_data_symbols() {
        let catalog = UnitCatalog::standard();
        assert_eq!(
            catalog.resolve_owned("Np").unwrap().logarithmic_scale(),
            Some(LogarithmicScale::Neper)
        );
        assert_eq!(
            catalog.resolve_owned("bel").unwrap().logarithmic_scale(),
            Some(LogarithmicScale::Bel)
        );
        assert_eq!(
            catalog.resolve_owned("dB").unwrap().logarithmic_scale(),
            Some(LogarithmicScale::Decibel)
        );
        assert_eq!(catalog.resolve_owned("b").unwrap().id(), "b");
        assert_eq!(catalog.resolve_owned("B").unwrap().id(), "B");
    }

    #[test]
    fn data_aliases_cover_decimal_and_binary_case_policy() {
        let catalog = UnitCatalog::standard();
        let data = dimension(0, 0, 0, 0, 0, 0, 0, 1);
        let empty = SemanticDimension::default();
        for (spelling, expected_id, factor) in [
            ("b", "b", "1"),
            ("B", "B", "8"),
            ("mb", "mb", "1e-3"),
            ("kb", "kb", "1e3"),
            ("kB", "kB", "8e3"),
            ("KB", "kB", "8e3"),
            ("Mb", "Mb", "1e6"),
            ("MB", "MB", "8e6"),
            ("gb", "Gb", "1e9"),
            ("Gb", "Gb", "1e9"),
            ("GB", "GB", "8e9"),
            ("TB", "TB", "8e12"),
            ("QB", "QB", "8e30"),
            ("KiB", "KiB", "8192"),
            ("MiB", "MiB", "8388608"),
            ("QiB", "QiB", "10141204801825835211973625643008"),
        ] {
            assert_linear(
                &catalog,
                spelling,
                expected_id,
                data.clone(),
                empty.clone(),
                factor,
            );
        }

        for (symbol, exponent) in [
            ("KiB", 10),
            ("MiB", 20),
            ("GiB", 30),
            ("TiB", 40),
            ("PiB", 50),
            ("EiB", 60),
            ("ZiB", 70),
            ("YiB", 80),
            ("RiB", 90),
            ("QiB", 100),
        ] {
            let expected_factor = Decimal::from(8_i64).mul(
                &Decimal::from(2_i64)
                    .powi(exponent)
                    .expect("static binary exponent"),
            );
            assert_eq!(
                catalog.resolve_owned(symbol).unwrap().factor(),
                &expected_factor,
                "`{symbol}` must retain its exact binary-byte factor"
            );
        }

        let kibibyte = catalog.resolve_owned("KiB").unwrap();
        let byte = catalog.resolve_owned("B").unwrap();
        let bits = kibibyte.to_base(&Decimal::one());
        assert_eq!(bits, Decimal::from(8192_i64));
        assert_eq!(
            byte.value_from_base(&bits).unwrap(),
            Decimal::from(1024_i64)
        );
    }

    #[test]
    fn data_aliases_follow_the_selected_case_policy() {
        let catalog = UnitCatalog::standard();
        assert_eq!(catalog.resolve_owned("b").unwrap().id(), "b");
        assert_eq!(catalog.resolve_owned("B").unwrap().id(), "B");
        assert_eq!(catalog.resolve_owned("kb").unwrap().id(), "kb");
        assert_eq!(catalog.resolve_owned("kB").unwrap().id(), "kB");
        assert_eq!(catalog.resolve_owned("KB").unwrap().id(), "kB");
        assert_eq!(catalog.resolve_owned("gb").unwrap().id(), "Gb");
        assert_eq!(catalog.resolve_owned("KiB").unwrap().id(), "KiB");
    }

    #[test]
    fn treats_logarithmic_units_as_non_linear() {
        let catalog = UnitCatalog::standard();
        assert_eq!(
            catalog.resolve_owned("dB").unwrap().logarithmic_scale(),
            Some(LogarithmicScale::Decibel)
        );
        assert_eq!(
            catalog.resolve_owned("bel").unwrap().logarithmic_scale(),
            Some(LogarithmicScale::Bel)
        );
        assert!(
            catalog
                .resolve_owned("dB")
                .unwrap()
                .multiply(&catalog.resolve_owned("m").unwrap())
                .is_none()
        );
    }

    #[test]
    fn retains_old_serialized_dimensions() {
        let old = r#"{"length":1,"mass":0,"time":0,"temperature":0,"data":0}"#;
        let dimension: super::Dimension = serde_json::from_str(old).unwrap();
        assert_eq!(dimension.length, 1);
        assert_eq!(dimension.electric_current, 0);
    }

    #[test]
    fn converts_length_without_binary_float() {
        let catalog = UnitCatalog::standard();
        let centimeters = catalog.resolve_owned("cm").unwrap();
        let inches = catalog.resolve_owned("inch").unwrap();
        let base = centimeters.to_base(&Decimal::from(254));
        assert_eq!(inches.value_from_base(&base).unwrap().canonical(), "100");
    }
}
