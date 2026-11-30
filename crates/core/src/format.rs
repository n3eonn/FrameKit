//! Number and unit formatting shared by the editor and the overlay.

use serde::{Deserialize, Serialize};

use crate::metrics::Unit;

pub const NA: &str = "N/A";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub enum UnitMode {
    /// The metric's own unit, scaled (bytes become MB/GB, rates become KB/s, MB/s).
    #[default]
    Auto,
    Hidden,
    Custom(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ByteScale {
    #[default]
    Auto,
    KB,
    MB,
    GB,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NumberFormat {
    /// `None` uses the unit's default precision.
    pub decimals: Option<u8>,
    pub unit: UnitMode,
    pub prefix: String,
    pub suffix: String,
    pub byte_scale: ByteScale,
    /// Show temperatures in Fahrenheit.
    pub fahrenheit: bool,
    /// Pad the integer part to at least this many digits (keeps width stable).
    pub min_digits: u8,
}

impl Default for NumberFormat {
    fn default() -> Self {
        Self {
            decimals: None,
            unit: UnitMode::Auto,
            prefix: String::new(),
            suffix: String::new(),
            byte_scale: ByteScale::Auto,
            fahrenheit: false,
            min_digits: 0,
        }
    }
}

/// A formatted value split into the number and the unit so they can be styled separately.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Formatted {
    pub number: String,
    pub unit: String,
}

const KB: f64 = 1024.0;
const MB: f64 = 1024.0 * 1024.0;
const GB: f64 = 1024.0 * 1024.0 * 1024.0;

pub fn format_value(v: Option<f64>, unit: Unit, f: &NumberFormat) -> Formatted {
    let Some(mut v) = v else {
        return Formatted {
            number: format!("{}{}", f.prefix, NA),
            unit: String::new(),
        };
    };
    let mut unit_label: String = unit.label().to_string();
    let mut default_dec = unit.default_decimals();
    match unit {
        Unit::Celsius if f.fahrenheit => {
            v = v * 9.0 / 5.0 + 32.0;
            unit_label = "°F".into();
        }
        Unit::Bytes | Unit::BytesPerSec => {
            let rate = if unit == Unit::BytesPerSec { "/s" } else { "" };
            let (div, name) = match f.byte_scale {
                ByteScale::KB => (KB, "KB"),
                ByteScale::MB => (MB, "MB"),
                ByteScale::GB => (GB, "GB"),
                ByteScale::Auto => {
                    if v.abs() >= GB {
                        (GB, "GB")
                    } else if v.abs() >= MB {
                        (MB, "MB")
                    } else {
                        (KB, "KB")
                    }
                }
            };
            v /= div;
            if name == "KB" {
                default_dec = 0;
            }
            unit_label = format!("{name}{rate}");
        }
        _ => {}
    }
    let dec = f.decimals.unwrap_or(default_dec).min(6) as usize;
    let mut number = format!("{:.*}", dec, v);
    if number == "-0" || number.starts_with("-0.") && number[1..].chars().all(|c| c == '0' || c == '.') {
        number.remove(0);
    }
    if f.min_digits > 0 {
        let neg = number.starts_with('-');
        let body = number.trim_start_matches('-');
        let int_len = body.find('.').unwrap_or(body.len());
        let pad = (f.min_digits as usize).saturating_sub(int_len);
        if pad > 0 {
            number = format!("{}{}{}", if neg { "-" } else { "" }, "0".repeat(pad), body);
        }
    }
    let unit = match &f.unit {
        UnitMode::Auto => unit_label,
        UnitMode::Hidden => String::new(),
        UnitMode::Custom(s) => s.clone(),
    };
    Formatted {
        number: format!("{}{}", f.prefix, number),
        unit: format!("{}{}", unit, f.suffix),
    }
}

/// `HH:MM:SS` for durations.
pub fn format_duration(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(v: f64, u: Unit) -> String {
        let f = format_value(Some(v), u, &NumberFormat::default());
        format!("{}{}", f.number, f.unit)
    }

    #[test]
    fn units() {
        assert_eq!(fmt(57.4, Unit::Percent), "57%");
        assert_eq!(fmt(16.666, Unit::Ms), "16.7ms");
        assert_eq!(fmt(8.0 * GB, Unit::Bytes), "8.0GB");
        assert_eq!(fmt(512.0 * MB, Unit::Bytes), "512.0MB");
        assert_eq!(fmt(2048.0, Unit::BytesPerSec), "2KB/s");
    }

    #[test]
    fn missing_is_na() {
        let f = format_value(None, Unit::Celsius, &NumberFormat::default());
        assert_eq!(f.number, "N/A");
        assert_eq!(f.unit, "");
    }

    #[test]
    fn fahrenheit_and_custom() {
        let f = NumberFormat {
            fahrenheit: true,
            decimals: Some(1),
            ..Default::default()
        };
        let r = format_value(Some(100.0), Unit::Celsius, &f);
        assert_eq!((r.number.as_str(), r.unit.as_str()), ("212.0", "°F"));
        let f = NumberFormat {
            unit: UnitMode::Custom(" fps".into()),
            prefix: "~".into(),
            min_digits: 3,
            ..Default::default()
        };
        let r = format_value(Some(60.2), Unit::Fps, &f);
        assert_eq!((r.number.as_str(), r.unit.as_str()), ("~060", " fps"));
    }

    #[test]
    fn negative_zero_is_clean() {
        assert_eq!(fmt(-0.2, Unit::Percent), "0%");
    }

    #[test]
    fn durations() {
        assert_eq!(format_duration(3725.9), "01:02:05");
    }
}
