//! Flag names, prefixes and value types.
//!
//! The Roblox prefix (`FFlag`, `DFInt`, ...) is the only reliable source of a
//! flag's type. The tests below pin these rules.

use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

/// A flag value type as stored in `user_flags.json` (`"bool"`, `"int"`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FlagType {
    Bool,
    Int,
    Float,
    String,
}

impl FlagType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::Int => "int",
            Self::Float => "float",
            Self::String => "string",
        }
    }

    /// Parse a stored type string. `"unknown"` and anything else is `None`.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "bool" => Some(Self::Bool),
            "int" => Some(Self::Int),
            "float" => Some(Self::Float),
            "string" => Some(Self::String),
            _ => None,
        }
    }
}

impl std::fmt::Display for FlagType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Prefix → type, in the order they are checked.
pub const PREFIX_TYPES: &[(&str, FlagType)] = &[
    ("DFFlag", FlagType::Bool),
    ("SFFlag", FlagType::Bool),
    ("FFlag", FlagType::Bool),
    ("GFFlag", FlagType::Bool),
    ("DFInt", FlagType::Int),
    ("SFInt", FlagType::Int),
    ("FInt", FlagType::Int),
    ("DFLog", FlagType::Int),
    ("FLog", FlagType::Int),
    ("DFFloat", FlagType::Float),
    ("SFFloat", FlagType::Float),
    ("FFloat", FlagType::Float),
    ("DFString", FlagType::String),
    ("SFString", FlagType::String),
    ("FString", FlagType::String),
];

/// Prefixes longest first (stable for ties), so `DFString` wins over `DF...`.
fn prefixes_longest_first() -> &'static [&'static str] {
    static CELL: OnceLock<Vec<&'static str>> = OnceLock::new();
    CELL.get_or_init(|| {
        let mut v: Vec<&'static str> = PREFIX_TYPES.iter().map(|(p, _)| *p).collect();
        v.sort_by_key(|p| std::cmp::Reverse(p.len()));
        v
    })
}

/// The flag's type from its prefix, or `None` for an unprefixed name.
pub fn infer_type_from_name(name: &str) -> Option<FlagType> {
    PREFIX_TYPES.iter().find(|(p, _)| name.starts_with(p)).map(|(_, t)| *t)
}

/// The Roblox prefix of `name` (`"FInt"` for `"FIntFoo"`), or `""`.
pub fn get_flag_prefix(name: &str) -> &'static str {
    prefixes_longest_first().iter().find(|p| name.starts_with(**p)).copied().unwrap_or("")
}

/// `name` without its Roblox prefix.
pub fn clean_flag_name(name: &str) -> &str {
    let p = get_flag_prefix(name);
    &name[p.len()..]
}

/// Whether a log-level flag (`FLog`/`DFLog`): JSON only, never written live.
pub fn is_log_flag(name: &str) -> bool {
    get_flag_prefix(name).ends_with("Log")
}

/// Best guess of a type from a value (used when the name has no prefix).
/// `1`/`0` are ints, not bools, like in Roblox.
pub fn infer_type(value: &str) -> FlagType {
    let low = value.trim().to_lowercase();
    if matches!(low.as_str(), "true" | "false" | "yes" | "no") {
        return FlagType::Bool;
    }
    if low.contains('.') {
        if low.parse::<f64>().is_ok() {
            return FlagType::Float;
        }
    } else if int_like(&low) {
        return FlagType::Int;
    }
    FlagType::String
}

/// Integer text, ASCII only: sign, digits, single underscores.
fn int_like(s: &str) -> bool {
    static RX: OnceLock<Regex> = OnceLock::new();
    RX.get_or_init(|| Regex::new(r"^[+-]?[0-9](?:_?[0-9])*$").expect("static regex")).is_match(s)
}

const INT32_MIN: i64 = i32::MIN as i64;
const INT32_MAX: i64 = i32::MAX as i64;
const FLOAT32_MAX: f64 = 3.402_823_466_385_288_6e38;

/// A value that failed validation: the reason, phrased to follow
/// "value ..." in a sentence (`"must be true or false"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidValue(pub String);

/// Check `value` against a flag type and return its normalized text.
///
/// bool: `true`/`false` (any case). int: ASCII whole number within int32.
/// float: decimal within float32 range; `nan`/`inf` stay allowed for
/// deliberate overrides. Any other type accepts anything.
pub fn validate_typed_value(ty: Option<FlagType>, value: &str) -> Result<String, InvalidValue> {
    static INT_RX: OnceLock<Regex> = OnceLock::new();
    static FLOAT_RX: OnceLock<Regex> = OnceLock::new();
    let text = value.trim();
    match ty {
        Some(FlagType::Bool) => {
            let low = text.to_lowercase();
            if low == "true" || low == "false" {
                Ok(low)
            } else {
                Err(InvalidValue("must be true or false".into()))
            }
        }
        Some(FlagType::Int) => {
            let rx = INT_RX.get_or_init(|| Regex::new(r"^[+-]?[0-9]+$").expect("static regex"));
            if !rx.is_match(text) {
                return Err(InvalidValue("must be a whole number (e.g. 0, 60, 9999)".into()));
            }
            match text.parse::<i64>() {
                Ok(n) if (INT32_MIN..=INT32_MAX).contains(&n) => Ok(n.to_string()),
                _ => Err(InvalidValue(format!("must be between {INT32_MIN} and {INT32_MAX}"))),
            }
        }
        Some(FlagType::Float) => {
            let low = text.to_lowercase();
            if matches!(low.as_str(), "nan" | "inf" | "+inf" | "-inf" | "infinity" | "-infinity") {
                return Ok(text.to_string());
            }
            let rx = FLOAT_RX.get_or_init(|| {
                Regex::new(r"^[+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?$").expect("static regex")
            });
            if !rx.is_match(text) {
                return Err(InvalidValue("must be a number (e.g. 0.5, 2, 1e-3)".into()));
            }
            match text.parse::<f64>() {
                Ok(f) if f.abs() <= FLOAT32_MAX => Ok(text.to_string()),
                _ => Err(InvalidValue("is too large for a float flag (max ±3.4e38)".into())),
            }
        }
        Some(FlagType::String) | None => Ok(value.to_string()),
    }
}

/// Drop a leading `DFlag` that is not a real Roblox prefix (some pasted lists
/// put it on every key). `DFFlag`/`DFInt` are real prefixes and stay.
pub fn strip_bogus_dflag_prefix(name: &str) -> &str {
    if !name.starts_with("DFlag") || !get_flag_prefix(name).is_empty() {
        return name;
    }
    let rest = &name[5..];
    if rest.is_empty() {
        name
    } else {
        rest
    }
}

/// Clean names of the FPS-cap flags. Writing them fights the file-based
/// FramerateCap unlock, so they are skipped while the unlocker is on.
pub const FPS_FLAGS: &[&str] = &["TaskSchedulerTargetFps", "TaskSchedulerLimitTargetFpsTo2402"];

pub fn is_fps_flag(name: &str) -> bool {
    FPS_FLAGS.contains(&clean_flag_name(name))
}

/// Best-guess default for a flag nobody captured an original value for.
pub fn get_default_value(name: &str) -> &'static str {
    match name {
        "TaskSchedulerTargetFps" => return "60",
        "FFlagDisableAdService" | "DFFlagDisableAdService" => return "true",
        _ => {}
    }
    if ["FFlag", "DFFlag", "SFFlag"].iter().any(|p| name.starts_with(p)) {
        "false"
    } else if ["FInt", "DFInt", "SFInt", "FLog", "DFLog"].iter().any(|p| name.starts_with(p)) {
        "0"
    } else {
        ""
    }
}

/// Bool truthiness shared by apply, enforcement and the JSON writer.
/// `"on"` counts, or enforcement would see a mismatch forever.
pub fn is_truthy(s: &str) -> bool {
    matches!(s.trim().to_lowercase().as_str(), "true" | "1" | "yes" | "on")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_and_types() {
        assert_eq!(infer_type_from_name("DFIntTaskSchedulerTargetFps"), Some(FlagType::Int));
        assert_eq!(infer_type_from_name("FFlagDebugSkyGray"), Some(FlagType::Bool));
        assert_eq!(infer_type_from_name("FLogNetwork"), Some(FlagType::Int));
        assert_eq!(infer_type_from_name("DFStringX"), Some(FlagType::String));
        assert_eq!(infer_type_from_name("SFFloatX"), Some(FlagType::Float));
        assert_eq!(infer_type_from_name("TaskSchedulerTargetFps"), None);
        assert_eq!(get_flag_prefix("DFStringFoo"), "DFString");
        assert_eq!(get_flag_prefix("Foo"), "");
        assert_eq!(clean_flag_name("DFIntFoo"), "Foo");
        assert_eq!(clean_flag_name("Foo"), "Foo");
        assert!(is_log_flag("DFLogX"));
        assert!(!is_log_flag("DFIntX"));
    }

    #[test]
    fn infer_type_from_values() {
        assert_eq!(infer_type("true"), FlagType::Bool);
        assert_eq!(infer_type("No"), FlagType::Bool);
        assert_eq!(infer_type("1"), FlagType::Int);
        assert_eq!(infer_type("-60"), FlagType::Int);
        assert_eq!(infer_type("1_000"), FlagType::Int);
        assert_eq!(infer_type("0.5"), FlagType::Float);
        assert_eq!(infer_type("1e5"), FlagType::String);
        assert_eq!(infer_type("abc"), FlagType::String);
        assert_eq!(infer_type("1.2.3"), FlagType::String);
    }

    #[test]
    fn validate_bool() {
        assert_eq!(validate_typed_value(Some(FlagType::Bool), " TRUE ").as_deref(), Ok("true"));
        assert!(validate_typed_value(Some(FlagType::Bool), "1").is_err());
    }

    #[test]
    fn validate_int() {
        let t = Some(FlagType::Int);
        assert_eq!(validate_typed_value(t, "+007").as_deref(), Ok("7"));
        assert_eq!(validate_typed_value(t, "-2147483648").as_deref(), Ok("-2147483648"));
        assert_eq!(
            validate_typed_value(t, "2147483648"),
            Err(InvalidValue("must be between -2147483648 and 2147483647".into()))
        );
        assert_eq!(
            validate_typed_value(t, "99999999999999999999999").unwrap_err().0,
            "must be between -2147483648 and 2147483647"
        );
        assert!(validate_typed_value(t, "1_000").is_err());
        assert!(validate_typed_value(t, "1.0").is_err());
        assert!(validate_typed_value(t, "").is_err());
    }

    #[test]
    fn validate_float() {
        let t = Some(FlagType::Float);
        for ok in ["0.5", "2", "1e-3", ".5", "5.", "-inf", "NaN", "Infinity"] {
            assert!(validate_typed_value(t, ok).is_ok(), "{ok}");
        }
        assert!(validate_typed_value(t, "abc").is_err());
        assert!(validate_typed_value(t, ".").is_err());
        assert_eq!(validate_typed_value(t, "1e39").unwrap_err().0, "is too large for a float flag (max ±3.4e38)");
    }

    #[test]
    fn validate_string_accepts_anything() {
        assert_eq!(validate_typed_value(Some(FlagType::String), " x ").as_deref(), Ok(" x "));
        assert_eq!(validate_typed_value(None, "anything").as_deref(), Ok("anything"));
    }

    #[test]
    fn bogus_dflag_prefix() {
        assert_eq!(strip_bogus_dflag_prefix("DFlagEnablePerFrameSampling"), "EnablePerFrameSampling");
        assert_eq!(strip_bogus_dflag_prefix("DFFlagX"), "DFFlagX");
        assert_eq!(strip_bogus_dflag_prefix("DFIntX"), "DFIntX");
        assert_eq!(strip_bogus_dflag_prefix("DFlag"), "DFlag");
        assert_eq!(strip_bogus_dflag_prefix("Plain"), "Plain");
    }

    #[test]
    fn defaults_and_fps() {
        assert_eq!(get_default_value("FFlagX"), "false");
        assert_eq!(get_default_value("DFIntX"), "0");
        assert_eq!(get_default_value("FLogX"), "0");
        assert_eq!(get_default_value("FStringX"), "");
        assert_eq!(get_default_value("TaskSchedulerTargetFps"), "60");
        assert!(is_fps_flag("DFIntTaskSchedulerTargetFps"));
        assert!(is_fps_flag("FFlagTaskSchedulerLimitTargetFpsTo2402"));
        assert!(!is_fps_flag("DFIntOther"));
        assert!(is_truthy(" On "));
        assert!(!is_truthy("off"));
    }
}
