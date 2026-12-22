//! How flag values look in the running client's memory.
//!
//! A bool takes 1 byte, an int or float 4 (Roblox floats are single
//! precision), a string a whole 32-byte MSVC `std::string`. String-backed
//! flags keep any type as text, spelled the way ClientAppSettings.json is.

use crate::names::{infer_type_from_name, is_truthy, FlagType};

/// What a live write did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Write {
    Done,
    /// The running client has no address for this flag.
    NoAddress,
    /// Can't be written live safely; ClientAppSettings.json carries it.
    JsonOnly(String),
    /// The address no longer holds the flag.
    Stale(String),
    Failed(String),
}

/// Bytes a write of `ty` puts at a flag's address.
pub const fn slot_bytes(ty: FlagType) -> usize {
    match ty {
        FlagType::Bool => 1,
        FlagType::Int | FlagType::Float => 4,
        FlagType::String => 32,
    }
}

/// The type of the slot a flag with this Roblox prefix (`DFInt`, ...) has.
pub fn slot_type(prefix: &str) -> Option<FlagType> {
    if prefix.is_empty() {
        return None;
    }
    infer_type_from_name(&format!("{prefix}X"))
}

/// Whether writing `ty` stays inside the flag's own slot, so no neighbouring
/// flag is overwritten. The slot type comes from the read's prefix, never from
/// the user's name or value. Same-size writes are allowed (int bits into a
/// float). With no known prefix, only a string write is refused.
pub fn fits(ty: FlagType, slot_prefix: &str) -> bool {
    match slot_type(slot_prefix) {
        Some(slot) => slot_bytes(ty) == slot_bytes(slot),
        None => ty != FlagType::String,
    }
}

fn parse_int(value: &str) -> Option<i32> {
    let t = value.trim().replace('_', "");
    let v: i128 = t.parse().ok()?;
    Some(v.clamp(i128::from(i32::MIN), i128::from(i32::MAX)) as i32)
}

fn parse_float(value: &str) -> Option<f64> {
    let t = value.trim().to_ascii_lowercase();
    match t.as_str() {
        "inf" | "+inf" | "infinity" | "+infinity" => Some(f64::INFINITY),
        "-inf" | "-infinity" => Some(f64::NEG_INFINITY),
        "nan" | "+nan" | "-nan" => Some(f64::NAN),
        _ => t.replace('_', "").parse().ok(),
    }
}

/// Bytes a bool / int / float value takes, or why it can't be written.
pub fn pack(ty: FlagType, value: &str) -> Result<Vec<u8>, String> {
    match ty {
        FlagType::Bool => Ok(vec![u8::from(is_truthy(value))]),
        FlagType::Int => {
            parse_int(value).map(|v| v.to_le_bytes().to_vec()).ok_or_else(|| format!("Invalid int: {value}"))
        }
        FlagType::Float => {
            let v = parse_float(value).ok_or_else(|| format!("Invalid float: {value}"))?;
            if v.is_finite() && v.abs() > f64::from(f32::MAX) {
                return Err(format!("Invalid float: {value}"));
            }
            Ok((v as f32).to_le_bytes().to_vec())
        }
        FlagType::String => Err("Unsupported type for memory write: string".into()),
    }
}

/// A float as text, for the values flags hold.
pub fn float_text(v: f64) -> String {
    if v.is_nan() {
        "nan".into()
    } else if v.is_infinite() {
        if v > 0.0 { "inf" } else { "-inf" }.into()
    } else if v.fract() == 0.0 && v.abs() < 1e16 {
        format!("{v:.1}")
    } else {
        format!("{v}")
    }
}

/// A value read back from a slot, as text.
pub fn unpack(ty: FlagType, bytes: &[u8]) -> Option<String> {
    match ty {
        FlagType::Bool => bytes.first().map(|&b| if b != 0 { "true" } else { "false" }.to_string()),
        FlagType::Int => Some(i32::from_le_bytes(bytes.get(..4)?.try_into().ok()?).to_string()),
        FlagType::Float => {
            let v = f64::from(f32::from_le_bytes(bytes.get(..4)?.try_into().ok()?));
            Some(float_text((v * 1e4).round() / 1e4))
        }
        FlagType::String => None,
    }
}

/// Whether the value in memory (`None` when unreadable) differs from the one
/// wanted. Type-aware, so `240` equals `240.0` and float rounding is ignored.
pub fn should_write(current: Option<&str>, desired: &str, ty: FlagType) -> bool {
    let Some(c) = current else { return true };
    let (c, d) = (c.trim(), desired.trim());
    match ty {
        FlagType::Bool => is_truthy(c) != is_truthy(d),
        FlagType::Int => match (parse_float(c), parse_float(d)) {
            (Some(a), Some(b)) => a.trunc() != b.trunc(),
            _ => c != d,
        },
        FlagType::Float => match (parse_float(c), parse_float(d)) {
            (Some(a), Some(b)) => (a - b).abs() > 1e-4,
            _ => c != d,
        },
        FlagType::String => c != d,
    }
}

/// How a string-backed flag of type `ty` stores `value`, or `None` when the
/// value isn't valid for the type. Empty text means "not set".
pub fn value_text(ty: FlagType, value: &str) -> Option<String> {
    let s = value.trim();
    if s.is_empty() {
        return Some(String::new());
    }
    match ty {
        FlagType::Bool => {
            Some(if matches!(s.to_lowercase().as_str(), "true" | "1" | "yes") { "True" } else { "False" }.into())
        }
        FlagType::Int => {
            s.parse::<i128>().ok().map(|v| v.clamp(i128::from(i32::MIN), i128::from(i32::MAX)).to_string())
        }
        FlagType::Float => parse_float(s).map(float_text),
        FlagType::String => Some(value.to_string()),
    }
}

/// A string-backed flag's text, in [`unpack`]'s spelling for its type.
pub fn text_as(ty: FlagType, text: &str) -> String {
    let t = text.trim();
    match ty {
        FlagType::Bool => match t.to_lowercase().as_str() {
            "true" | "1" => "true".into(),
            "false" | "0" => "false".into(),
            _ => text.into(),
        },
        FlagType::Int => t.parse::<i64>().map_or_else(|_| text.into(), |v| v.to_string()),
        FlagType::Float => parse_float(t).map_or_else(|| text.into(), |v| float_text((v * 1e4).round() / 1e4)),
        FlagType::String => text.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_round_trip() {
        assert_eq!(pack(FlagType::Int, "99999999999").unwrap(), i32::MAX.to_le_bytes());
        assert_eq!(unpack(FlagType::Float, &pack(FlagType::Float, "0.5").unwrap()).unwrap(), "0.5");
        assert_eq!(unpack(FlagType::Float, &pack(FlagType::Float, "2").unwrap()).unwrap(), "2.0");
        assert_eq!(pack(FlagType::Bool, "on").unwrap(), [1]);
        assert!(pack(FlagType::Float, "1e39").is_err());
        assert!(!should_write(Some("240.0"), "240", FlagType::Int));
        assert!(should_write(Some("false"), "True", FlagType::Bool));
        assert_eq!(value_text(FlagType::Float, "3").as_deref(), Some("3.0"));
    }

    #[test]
    fn writes_must_fit_the_slot() {
        assert!(fits(FlagType::Int, "DFInt"));
        assert!(fits(FlagType::Float, "FInt"));
        assert!(!fits(FlagType::String, "FFlag"));
        assert!(!fits(FlagType::Int, "FFlag"));
        assert!(fits(FlagType::Bool, ""));
        assert!(!fits(FlagType::String, ""));
    }
}

/// One flag to set: offset from the image base, the user's bytes, and the
/// bytes of Roblox's built-in value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarlyEntry {
    pub name: String,
    pub rva: usize,
    pub data: Vec<u8>,
    pub builtin: Vec<u8>,
}

/// The slot type and built-in bytes of a compiled flag from the read's
/// `meta` entry (`[prefix, built-in value]`). Only bools and ints.
pub fn early_builtin(meta: &serde_json::Value) -> Option<(FlagType, Vec<u8>)> {
    let prefix = meta.get(0)?.as_str()?;
    let text = match meta.get(1)? {
        serde_json::Value::String(s) => s.trim().to_string(),
        v => v.to_string(),
    };
    if prefix.ends_with("Flag") {
        let b = match text.to_ascii_lowercase().as_str() {
            "true" => 1,
            "false" => 0,
            _ => return None,
        };
        Some((FlagType::Bool, vec![b]))
    } else if prefix.ends_with("Int") {
        Some((FlagType::Int, text.parse::<i32>().ok()?.to_le_bytes().to_vec()))
    } else {
        None
    }
}
