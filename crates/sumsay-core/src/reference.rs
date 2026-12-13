//! Curated, versioned local documentation for the calculator surface.
//!
//! This intentionally describes the practical calculator grammar instead of
//! serializing every generated SI prefix or bundled TZDB identifier.  It has
//! no evaluator, clock, filesystem, database, or network dependency and is
//! safe to expose through a read-only local MCP tool.

use serde::{Deserialize, Serialize};

use crate::{
    ENGINE_VERSION, PROFILE_ID, UnitCatalog,
    parser::function_reference_descriptors,
    temporal::{PLACE_ALIAS_CATALOG_VERSION, bundled_tzdb_version, place_aliases},
};

/// Schema/version identifier for [`CalculatorReference`].
pub const CALCULATOR_REFERENCE_VERSION: &str = "sumsay-calculator-reference-v2";

/// A complete, curated calculator reference for the bundled language profile.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CalculatorReference {
    pub reference_version: String,
    pub profile_id: String,
    pub engine_version: String,
    pub catalog_version: String,
    pub place_alias_catalog_version: String,
    pub tzdb_version: String,
    pub functions: Vec<CalculatorFunctionReference>,
    pub operators: Vec<CalculatorReferenceEntry>,
    pub units: Vec<CalculatorUnitReference>,
    pub places: Vec<CalculatorPlaceReference>,
    pub place_resolution_rules: Vec<CalculatorReferenceEntry>,
}

/// One function accepted in a call position by the parser.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CalculatorFunctionReference {
    pub name: String,
    pub aliases: Vec<String>,
    pub signature: String,
    pub example: String,
    pub category: String,
}

/// One documented grammar, operator, or place-resolution rule.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CalculatorReferenceEntry {
    pub name: String,
    pub syntax: String,
    pub example: String,
    pub description: String,
}

/// A curated family of common units and aliases.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CalculatorUnitReference {
    pub name: String,
    pub symbols: Vec<String>,
    pub aliases: Vec<String>,
    pub example: String,
    pub description: String,
}

/// One human-friendly, bundled place alias and its exact IANA destination.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CalculatorPlaceReference {
    pub name: String,
    pub canonical_time_zone: String,
}

/// Return the calculator's offline, deterministic documentation model.
///
/// Function metadata comes from the parser-owned descriptor table, so every
/// documented call name and alias is accepted by the current parser.  The
/// remaining entries intentionally document only a compact practical subset
/// of the broader unit and time-zone catalogs.
#[must_use]
pub fn calculator_reference() -> CalculatorReference {
    let catalog = UnitCatalog::standard();
    CalculatorReference {
        reference_version: CALCULATOR_REFERENCE_VERSION.to_owned(),
        profile_id: PROFILE_ID.to_owned(),
        engine_version: ENGINE_VERSION.to_owned(),
        catalog_version: catalog.version().to_owned(),
        place_alias_catalog_version: PLACE_ALIAS_CATALOG_VERSION.to_owned(),
        tzdb_version: bundled_tzdb_version().to_owned(),
        functions: function_reference_descriptors()
            .iter()
            .map(|descriptor| CalculatorFunctionReference {
                name: descriptor.name.to_owned(),
                aliases: descriptor
                    .aliases
                    .iter()
                    .map(|alias| (*alias).to_owned())
                    .collect(),
                signature: descriptor.signature.to_owned(),
                example: descriptor.example.to_owned(),
                category: descriptor.category.to_owned(),
            })
            .collect(),
        operators: vec![
            entry(
                "arithmetic",
                "+, -, −, *, ×, /, ÷",
                "1,000 − 250",
                "Use standard symbols or documented English operator phrases such as `plus`, `times`, and `divided by`.",
            ),
            entry(
                "power_and_postfix",
                "^, squared, cubed, %",
                "2 m squared",
                "`squared`, `cubed`, `percent`, and `percentage` are contextual postfix spellings.",
            ),
            entry(
                "programmer",
                "0b…, 0o…, 0x…, <<, >>, &, xor, |, mod",
                "0x10 + 0b10 * 3",
                "Programmer operators require exact integers; ASCII `x` is not multiplication.",
            ),
            entry(
                "numbers",
                "1,000; 1,234.5; 1e6; 0x10",
                "max(1,000, 200)",
                "Thousands commas are accepted only in complete unspaced three-digit groups. Add whitespace after a function separator when needed.",
            ),
            entry(
                "lists",
                "[value, …]",
                "mean([1 m, 120 cm])",
                "Lists are ordered values and may be nested syntactically. Collection functions require one flat list of compatible scalar values.",
            ),
            entry(
                "integer_ranges",
                "range(start, end[, step])",
                "range(1, 5)",
                "Builds an inclusive list of exact dimensionless integers. An omitted step is +1 or -1 toward the end; an explicit nonzero step must point toward it. At most 1,024 values are permitted, and a non-dividing step stops at its last reachable value. There is no `..` range operator.",
            ),
            entry(
                "collection_statistics",
                "count, sum, mean, median, mode, variance, stddev, percentile",
                "percentile([1, 2, 3, 4], 90)",
                "Statistics use one flat list; `min` and `max` also retain scalar variadic calls. Percentile uses R-7 with a percentile from 0 through 100; variance/stddev are population forms, while `sample_variance` and `sample_stddev` require at least two values.",
            ),
            entry(
                "collection_units",
                "numeric values or compatible linear quantities",
                "stddev([1 m, 120 cm])",
                "Integers and decimals may mix. Quantity values must have compatible non-affine linear dimensions; the first quantity controls ordinary result display, while variance forms have a canonical squared dimension. Empty `sum` and `count` return 0; other statistics reject an empty list. `mode` returns a sorted list of tied repeated values, or `[]` when every value is unique.",
            ),
            entry(
                "units_and_conversion",
                "value in|to|into|as unit",
                "1 oz into mL",
                "Use compound unit expressions such as `km / h`, `m/s`, and `metres squared`.",
            ),
            entry(
                "percentages",
                "p% of|on|off value; value as a % of value",
                "5% of 80",
                "Percentage phrases are exact calculator grammar, not a broad prose parser.",
            ),
            entry(
                "bindings",
                "name = expression; name : expression",
                "speed = 50 km / h",
                "Bindings are scoped to one source evaluation or one notebook evaluation.",
            ),
            entry(
                "date_time",
                "today, now, time in place",
                "now + 20 hours",
                "Date/time expressions use the explicit runtime temporal context and bundled time-zone data.",
            ),
        ],
        units: vec![
            unit(
                "length",
                &["m", "km", "cm", "mm", "µm", "nm"],
                &["metre", "meter", "inch", "foot", "mile", "nautical mile"],
                "1 mile into km",
                "SI prefix words and symbols resolve deterministically; `in` remains the conversion keyword, so use `inch` for inches.",
            ),
            unit(
                "si_prefixes",
                &["q", "r", "m", "µ", "k", "M", "G", "R", "Q"],
                &[
                    "quecto", "ronto", "milli", "micro", "kilo", "mega", "giga", "ronna", "quetta",
                ],
                "0.0000000001 millimeter into picometre",
                "Prefixes attach to prefixable SI unit atoms, including words such as `millimeter` and `picometre`.",
            ),
            unit(
                "mass",
                &["kg", "g", "mg", "µg", "lb", "oz"],
                &[
                    "gram",
                    "kilogram",
                    "pound",
                    "ounce",
                    "grain",
                    "short ton",
                    "long ton",
                ],
                "1 pound into kg",
                "`ounce` normally means mass; a conversion target with volume can select the documented US fluid-ounce compatibility meaning.",
            ),
            unit(
                "volume",
                &["L", "mL", "dL", "cc"],
                &["litre", "liter", "gallon", "quart", "fluid oz"],
                "500 L into dL",
                "Litre symbols preserve SI case; `mL` and `ml` are accepted practical spellings.",
            ),
            unit(
                "area_and_volume",
                &["m²", "km²", "m³", "km³", "ha"],
                &["hectare", "acre", "metres squared", "metres cubed"],
                "1 hectare into metres squared",
                "Use superscripts, `squared`/`cubed`, or ASCII suffixes such as `m2` and `m3`.",
            ),
            unit(
                "time_and_speed",
                &["s", "min", "h", "d", "wk", "m/s", "km/h", "mph", "kn"],
                &["second", "hour", "day", "week", "kilometres per hour"],
                "50 km / h into m/s",
                "Calendar periods and fixed durations are distinct in date/time arithmetic.",
            ),
            unit(
                "temperature",
                &["K", "°C", "°F"],
                &["celsius", "fahrenheit", "deg C", "deg F"],
                "25 °C to °F",
                "Affine temperatures can be converted; arithmetic has dedicated safety rules.",
            ),
            unit(
                "electric_and_data",
                &["A", "V", "Ω", "W", "Wh", "B", "b", "KB", "KiB"],
                &["ampere", "volt", "ohm", "watt", "byte", "bit"],
                "1 kWh into Wh",
                "Data shorthand is deliberately case-sensitive: `b` is bit and `B` is byte.",
            ),
            unit(
                "pressure_energy_and_force",
                &["Pa", "atm", "psi", "J", "cal", "Btu", "N", "lbf", "hp"],
                &["pascal", "torr", "calorie", "newton", "horsepower"],
                "1 atm into kPa",
                "Everyday customary units use pinned deterministic conversion factors.",
            ),
            unit(
                "angles_and_rotation",
                &["rad", "deg", "°", "turn", "rpm"],
                &["radian", "degree", "revolution", "arcsec"],
                "sin(90 deg)",
                "Plane angles carry semantic information so they cannot silently convert to solid angles.",
            ),
        ],
        places: place_aliases()
            .iter()
            .map(|place| CalculatorPlaceReference {
                name: place.name().to_owned(),
                // Exact bundled IANA names take precedence over a friendly
                // alias of the same spelling (for example `Singapore`).
                // Publish the effective resolver result, rather than the
                // alias-table fallback, so the guide never promises a target
                // different from the calculator's actual behavior.
                canonical_time_zone: crate::resolve_place(place.name())
                    .map(|resolved| resolved.canonical_name().to_owned())
                    .unwrap_or_else(|_| place.canonical_time_zone().to_owned()),
            })
            .collect(),
        place_resolution_rules: vec![
            entry(
                "exact_iana",
                "time in Area/City",
                "time in Asia/Kolkata",
                "Exact canonical IANA time-zone identifiers resolve from the bundled TZDB and remain case-sensitive.",
            ),
            entry(
                "bundled_aliases",
                "time in place",
                "time in Kolkata",
                "Documented local aliases are case-insensitive and whitespace-normalized; no network geocoder is used.",
            ),
            entry(
                "unique_city_tail",
                "time in unique-city-name",
                "time in Shanghai",
                "A final IANA city component resolves only when it has one bundled match; ambiguous names return candidates instead of guessing.",
            ),
        ],
    }
}

fn entry(name: &str, syntax: &str, example: &str, description: &str) -> CalculatorReferenceEntry {
    CalculatorReferenceEntry {
        name: name.to_owned(),
        syntax: syntax.to_owned(),
        example: example.to_owned(),
        description: description.to_owned(),
    }
}

fn unit(
    name: &str,
    symbols: &[&str],
    aliases: &[&str],
    example: &str,
    description: &str,
) -> CalculatorUnitReference {
    CalculatorUnitReference {
        name: name.to_owned(),
        symbols: symbols.iter().map(|value| (*value).to_owned()).collect(),
        aliases: aliases.iter().map(|value| (*value).to_owned()).collect(),
        example: example.to_owned(),
        description: description.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use crate::{Engine, EvaluationContext, TemporalContext, resolve_place};

    use super::{CALCULATOR_REFERENCE_VERSION, calculator_reference};

    #[test]
    fn reference_is_versioned_and_documents_parseable_function_examples() {
        let reference = calculator_reference();
        assert_eq!(reference.reference_version, CALCULATOR_REFERENCE_VERSION);
        assert!(!reference.catalog_version.is_empty());
        assert!(!reference.place_alias_catalog_version.is_empty());
        assert!(!reference.tzdb_version.is_empty());

        let engine = Engine::default();
        let context = evaluation_context();
        for function in &reference.functions {
            let result = engine.evaluate(&function.example, &context);
            assert!(result.is_ok(), "{}: {}", function.name, function.example);
        }
    }

    #[test]
    fn reference_places_match_the_offline_resolver() {
        let reference = calculator_reference();
        assert!(!reference.places.is_empty());
        for place in &reference.places {
            let resolved = resolve_place(&place.name).unwrap();
            assert_eq!(
                resolved.canonical_name(),
                place.canonical_time_zone.as_str()
            );
        }
    }

    #[test]
    fn reference_examples_evaluate_with_an_explicit_deterministic_context() {
        let reference = calculator_reference();
        let engine = Engine::default();
        let context = evaluation_context();
        for operator in &reference.operators {
            assert!(
                engine.evaluate(&operator.example, &context).is_ok(),
                "{}: {}",
                operator.name,
                operator.example
            );
        }
        for unit in &reference.units {
            assert!(
                engine.evaluate(&unit.example, &context).is_ok(),
                "{}: {}",
                unit.name,
                unit.example
            );
        }
    }

    #[test]
    fn reference_has_a_stable_serializable_shape() {
        let value = serde_json::to_value(calculator_reference()).unwrap();
        assert_eq!(value["reference_version"], CALCULATOR_REFERENCE_VERSION);
        assert!(value["functions"].is_array());
        assert!(value["operators"].is_array());
        assert!(value["units"].is_array());
        assert!(value["places"].is_array());
    }

    #[test]
    fn reference_documents_the_collection_surface() {
        let reference = calculator_reference();
        for expected in [
            "count",
            "sum",
            "mean",
            "median",
            "mode",
            "variance",
            "stddev",
            "sample_variance",
            "sample_stddev",
            "percentile",
            "range",
        ] {
            assert!(
                reference
                    .functions
                    .iter()
                    .any(|function| function.name == expected),
                "missing documented collection function: {expected}"
            );
        }
        for expected in [
            "lists",
            "integer_ranges",
            "collection_statistics",
            "collection_units",
        ] {
            assert!(
                reference
                    .operators
                    .iter()
                    .any(|operator| operator.name == expected),
                "missing documented collection rule: {expected}"
            );
        }
    }

    fn evaluation_context() -> EvaluationContext {
        EvaluationContext::default().with_temporal_context(
            TemporalContext::from_unix_seconds(0, "UTC").expect("fixed UTC context"),
        )
    }
}
