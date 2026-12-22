//! Mapping the user's flags to `ClientAppSettings.json`.
//!
//! Roblox's file holds every value as a string (Bloxstrap style): bool flags
//! as `"True"`/`"False"`, everything else as its text. Keys are full prefixed
//! names; a bare name takes the prefix the known-flag list has for it.

use serde_json::{Map, Value};

use crate::allowlist::is_allowlisted;
use crate::flags::UserFlag;
use crate::known::KnownFlags;
use crate::names::{clean_flag_name, get_flag_prefix, is_fps_flag, is_truthy, FlagType};

/// The JSON key a flag is written under.
pub fn json_key(name: &str, ty: &str, known: &KnownFlags) -> String {
    if !get_flag_prefix(name).is_empty() {
        return name.to_string();
    }
    let clean = clean_flag_name(name);
    match known.prefix_of(name).or_else(|| known.prefix_of(clean)) {
        Some(p) => format!("{p}{clean}"),
        None if ty == "bool" => format!("FFlag{clean}"),
        None => name.to_string(),
    }
}

/// Whether Roblox reads this flag from the JSON file.
pub fn is_json_allowlisted(flag: &UserFlag, known: &KnownFlags) -> bool {
    is_allowlisted(&json_key(&flag.name, &flag.ty, known))
}

/// A typed value for one flag, before it is turned into text.
fn typed_value(flag: &UserFlag) -> Value {
    let text = flag.value.as_str();
    match FlagType::parse(&flag.ty) {
        Some(FlagType::Bool) => Value::Bool(is_truthy(text)),
        Some(FlagType::Int) => {
            let t = text.trim();
            let n = t
                .parse::<i64>()
                .ok()
                .or_else(|| t.parse::<f64>().ok().filter(|f| f.is_finite()).map(|f| f.trunc() as i64));
            Value::from(n.unwrap_or(0))
        }
        Some(FlagType::Float) => {
            let f = text.trim().parse::<f64>().unwrap_or(0.0);
            serde_json::Number::from_f64(f).map_or(Value::String(text.trim().to_string()), Value::Number)
        }
        _ => Value::String(text.to_string()),
    }
}

/// A typed value as text, for the file.
fn value_text(v: &Value) -> String {
    match v {
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) if n.is_f64() => {
            let f = n.as_f64().unwrap_or(0.0);
            if f.fract() == 0.0 && f.abs() < 1e16 {
                format!("{f:.1}")
            } else {
                format!("{f}")
            }
        }
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The file's string for a value under `key`: bool-prefixed keys normalize
/// bool-like text to `True`/`False`; ints keep `"1"`/`"0"` (Roblox ignored
/// int flags written as `"True"`).
pub fn file_value(key: &str, v: &Value) -> String {
    if let Value::Bool(b) = v {
        return if *b { "True" } else { "False" }.into();
    }
    if v.is_null() {
        return String::new();
    }
    let text = value_text(v);
    if ["FFlag", "DFFlag", "SFFlag"].iter().any(|p| key.starts_with(p)) {
        match text.trim().to_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => return "True".into(),
            "false" | "0" | "no" | "off" => return "False".into(),
            _ => {}
        }
    }
    text
}

/// Enabled flags as the `ClientAppSettings.json` object (all values strings).
/// FPS-cap flags are left out while the FPS unlocker handles the cap.
pub fn build_clientapp(flags: &[UserFlag], known: &KnownFlags, fps_unlocker_on: bool) -> Map<String, Value> {
    let mut out = Map::new();
    for f in flags.iter().filter(|f| f.enabled) {
        if fps_unlocker_on && is_fps_flag(&f.name) {
            continue;
        }
        let key = json_key(&f.name, &f.ty, known);
        let text = file_value(&key, &typed_value(f));
        out.insert(key, Value::String(text));
    }
    out
}

/// Status of an enabled flag once the JSON is written: `success` only when
/// Roblox will read it from the file.
pub fn status_after_json(flag: &UserFlag, known: &KnownFlags, fps_unlocker_on: bool) -> &'static str {
    if fps_unlocker_on && is_fps_flag(&flag.name) {
        return "success";
    }
    if is_json_allowlisted(flag, known) {
        "success"
    } else {
        "blocked"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn f(name: &str, value: &str, ty: &str) -> UserFlag {
        UserFlag::new(name, value, ty)
    }

    #[test]
    fn keys_take_known_prefixes() {
        let k = KnownFlags::default();
        assert_eq!(json_key("DFIntX", "int", &k), "DFIntX");
        assert_eq!(json_key("X", "bool", &k), "FFlagX");
        assert_eq!(json_key("X", "int", &k), "X");
    }

    #[test]
    fn values_are_written_as_strings() {
        let k = KnownFlags::default();
        let mut off = f("FFlagOff", "true", "bool");
        off.enabled = false;
        let flags = vec![
            f("FFlagA", "on", "bool"),
            f("FFlagB", "0", "bool"),
            f("FIntDebugForceMSAASamples", "1", "int"),
            f("DFIntC", "60.0", "int"),
            f("DFIntD", "junk", "int"),
            f("FFloatE", "0.5", "float"),
            f("FFloatF", "2", "float"),
            f("FStringG", "yes", "string"),
            f("DFIntTaskSchedulerTargetFps", "240", "int"),
            off,
        ];
        let m = build_clientapp(&flags, &k, true);
        assert_eq!(
            Value::Object(m),
            json!({
                "FFlagA": "True", "FFlagB": "False", "FIntDebugForceMSAASamples": "1",
                "DFIntC": "60", "DFIntD": "0", "FFloatE": "0.5", "FFloatF": "2.0", "FStringG": "yes"
            })
        );
        let with_fps = build_clientapp(&flags, &k, false);
        assert_eq!(with_fps["DFIntTaskSchedulerTargetFps"], "240");
    }

    #[test]
    fn status_follows_the_allowlist() {
        let k = KnownFlags::default();
        assert_eq!(status_after_json(&f("FFlagDebugSkyGray", "true", "bool"), &k, true), "success");
        assert_eq!(status_after_json(&f("FFlagSomethingElse", "true", "bool"), &k, true), "blocked");
        assert_eq!(status_after_json(&f("DFIntTaskSchedulerTargetFps", "1", "int"), &k, true), "success");
    }

    #[test]
    fn file_value_rules() {
        assert_eq!(file_value("FIntX", &json!(1)), "1");
        assert_eq!(file_value("FFlagX", &json!("1")), "True");
        assert_eq!(file_value("FStringX", &json!("yes")), "yes");
        assert_eq!(file_value("FStringX", &Value::Null), "");
    }
}
