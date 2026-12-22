//! When a flag's value reaches Roblox (the Browser's badges and coverage line).
//!
//! - `start`   compiled bool/int, with *Write flags before Roblox starts* on:
//!   set before Roblox runs and written live while it runs
//! - `live`    written into the running game right away
//! - `restart` can't be written live; Roblox reads it from
//!   ClientAppSettings.json at start (allowlisted)
//! - `ignored` can't be written live and Roblox ignores it in the JSON
//! - `missing` not in this Roblox version
//! - `fps`     left to the FPS unlocker
//!
//! Text is written live up to 15 bytes, and only over a value Roblox keeps
//! inline: a flag known to have held longer text (`held`) lives on the heap.

use std::collections::{BTreeMap, HashMap};

use serde_json::{json, Value};

use crate::allowlist::is_allowlisted;
use crate::known::{Kind, KnownFlags};
use crate::live::{pack, value_text};
use crate::names::{clean_flag_name, is_fps_flag, FlagType};

pub const TEXT_LIVE_MAX: usize = 15;
pub const ROUTES: [&str; 6] = ["start", "live", "restart", "ignored", "missing", "fps"];

fn slot_type(prefix: &str) -> FlagType {
    if prefix.ends_with("Flag") {
        FlagType::Bool
    } else if prefix.ends_with("Int") {
        FlagType::Int
    } else {
        FlagType::String
    }
}

fn fits_live(kind: Kind, prefix: &str, value: Option<&str>) -> bool {
    let Some(value) = value else { return true };
    let text = match kind {
        Kind::Number => return pack(slot_type(prefix), value).is_ok(),
        Kind::Text => value_text(slot_type(prefix), value),
        _ => Some(value.to_string()),
    };
    text.is_some_and(|t| t.len() <= TEXT_LIVE_MAX)
}

fn on_heap(held: &[Option<&str>]) -> bool {
    held.iter().flatten().any(|v| v.len() > TEXT_LIVE_MAX)
}

pub struct How {
    pub early_write: bool,
    pub fps_unlock: bool,
}

/// The route of `name` holding `value` (None: the kind decides).
pub fn route(known: &KnownFlags, name: &str, value: Option<&str>, held: &[Option<&str>], how: &How) -> &'static str {
    let clean = clean_flag_name(name);
    let Some(kind) = known.kind_of_clean(clean) else { return "missing" };
    let prefix = known.prefix_of(clean).unwrap_or("");
    if how.fps_unlock && is_fps_flag(name) {
        return "fps";
    }
    if kind != Kind::Log
        && fits_live(kind, prefix, value)
        && !(matches!(kind, Kind::Text | Kind::String) && on_heap(held))
    {
        return if kind == Kind::Number && how.early_write { "start" } else { "live" };
    }
    if is_allowlisted(&format!("{prefix}{clean}")) {
        "restart"
    } else {
        "ignored"
    }
}

/// The built-in value the read gives `clean`.
pub fn original<'a>(known: &'a KnownFlags, clean: &str) -> Option<&'a str> {
    known.scanned_original(clean)
}

/// `{routes, kinds, log_allowed, total}` over every flag of the read.
pub fn coverage(known: &KnownFlags, servers: &HashMap<String, String>, how: &How) -> Value {
    let mut routes: BTreeMap<&str, usize> = ROUTES.iter().map(|r| (*r, 0)).collect();
    let mut kinds: BTreeMap<&str, usize> = ["number", "text", "string", "log"].iter().map(|k| (*k, 0)).collect();
    let mut log_allowed = 0;
    for (clean, kind, prefix) in known.kinds() {
        *kinds.entry(kind.as_str()).or_default() += 1;
        let held = if matches!(kind, Kind::Text | Kind::String) {
            vec![original(known, clean), servers.get(clean).map(String::as_str)]
        } else {
            Vec::new()
        };
        let r = route(known, &format!("{prefix}{clean}"), None, &held, how);
        *routes.entry(r).or_default() += 1;
        if kind == Kind::Log && r == "restart" {
            log_allowed += 1;
        }
    }
    let total: usize = kinds.values().sum();
    json!({"routes": routes, "kinds": kinds, "log_allowed": log_allowed, "total": total})
}

/// Whether the flag holds text (long values need a restart).
pub fn text_note(known: &KnownFlags, name: &str) -> bool {
    matches!(known.kind_of(name), Some(Kind::Text | Kind::String))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_and_coverage() {
        let mut flags = serde_json::Map::new();
        let mut meta = serde_json::Map::new();
        for i in 0..600 {
            flags.insert(format!("Pad{i}"), json!(i * 8));
            meta.insert(format!("Pad{i}"), json!(["FInt", "1"]));
        }
        meta.insert("Shadows".into(), json!(["FFlag", "true"]));
        meta.insert("Level".into(), json!(["FLog", "0"]));
        meta.insert("Url".into(), json!(["FString", "https://a.very.long.example/path"]));
        for n in ["Shadows", "Level", "Url"] {
            flags.insert(n.into(), json!(1));
        }
        let d = json!({"flags": flags, "meta": meta, "string_flags": {"Note": "FString"}});
        let k = KnownFlags::from_dump(&d);
        let how = How { early_write: true, fps_unlock: true };
        assert_eq!(route(&k, "FFlagShadows", Some("false"), &[], &how), "start");
        assert_eq!(route(&k, "FLogLevel", None, &[], &how), "ignored");
        assert_eq!(route(&k, "FStringNote", Some("short"), &[], &how), "live");
        assert_eq!(route(&k, "FStringNote", Some("much longer than fifteen"), &[], &how), "ignored");
        assert_eq!(route(&k, "FStringUrl", Some("short"), &[original(&k, "Url")], &how), "ignored", "held on the heap");
        assert_eq!(route(&k, "FIntNope", None, &[], &how), "missing");
        assert!(text_note(&k, "Note") && !text_note(&k, "Shadows"));
        let c = coverage(&k, &HashMap::new(), &How { early_write: false, fps_unlock: true });
        assert_eq!(c["total"], 604);
        assert_eq!(c["kinds"]["text"], 1);
        assert_eq!(c["routes"]["live"], 602, "600 ints, a bool and the short text");
    }
}
