//! Explicit, serializable calculation settings.
//!
//! Settings are supplied by a caller or retained in a notebook document. They
//! are deliberately separate from the pure engine's static catalog so an
//! evaluation remains reproducible when screen or temporal defaults differ.

use serde::{Deserialize, Serialize};

use crate::Decimal;

/// CSS/screen conversion inputs used by the dynamic `px` and `em` units.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CssSettings {
    /// Physical pixels per inch. Must be positive when used for conversion.
    #[serde(default = "default_ppi")]
    pub ppi: Decimal,
    /// Number of pixels represented by one `em`. Must be positive when used
    /// for conversion.
    #[serde(default = "default_em_px")]
    pub em_px: Decimal,
}

impl Default for CssSettings {
    fn default() -> Self {
        Self {
            ppi: default_ppi(),
            em_px: default_em_px(),
        }
    }
}

/// Caller-selected temporal display defaults. The runtime resolves any clock
/// value once and supplies it separately through `TemporalContext`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TemporalSettings {
    /// An exact IANA name such as `UTC` or `Asia/Kolkata`.
    #[serde(default = "default_time_zone")]
    pub default_time_zone: String,
}

impl Default for TemporalSettings {
    fn default() -> Self {
        Self {
            default_time_zone: default_time_zone(),
        }
    }
}

/// The durable/request-local settings shared by CSS and temporal expressions.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct EvaluationSettings {
    #[serde(default)]
    pub css: CssSettings,
    #[serde(default)]
    pub temporal: TemporalSettings,
}

fn default_ppi() -> Decimal {
    Decimal::from(96_u64)
}

fn default_em_px() -> Decimal {
    Decimal::from(16_u64)
}

fn default_time_zone() -> String {
    "UTC".to_owned()
}

#[cfg(test)]
mod tests {
    use super::EvaluationSettings;

    #[test]
    fn defaults_are_explicit_and_serializable() {
        let settings = EvaluationSettings::default();
        assert_eq!(settings.css.ppi.canonical(), "96");
        assert_eq!(settings.css.em_px.canonical(), "16");
        assert_eq!(settings.temporal.default_time_zone, "UTC");
        assert_eq!(
            serde_json::from_str::<EvaluationSettings>("{}").unwrap(),
            settings
        );
    }
}
