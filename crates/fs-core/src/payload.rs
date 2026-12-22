//! Preset import and export formats.
//!
//! Import accepts, in order: JSON (a flag list, a preset `{name, flags}`, or
//! a Bloxstrap-style `{FlagName: value}` map), base64 of zlib-compressed JSON,
//! and plain `KEY=VALUE` text. Export writes the same four formats.

use std::io::Read;

use base64::Engine as _;
use serde_json::{json, Map, Value};

use crate::flags::json_to_text;
use crate::names::{clean_flag_name, infer_type, infer_type_from_name, strip_bogus_dflag_prefix};

pub const EXPORT_FORMATS: &[&str] = &["base64", "json-flags-only", "json-with-binds", "txt"];

/// Cap on a decompressed base64 payload (zip-bomb guard).
const MAX_DECOMPRESSED: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct PayloadError(pub String);

fn err(s: impl Into<String>) -> PayloadError {
    PayloadError(s.into())
}

fn infer(name: &str, value: &str) -> &'static str {
    infer_type_from_name(name).unwrap_or_else(|| infer_type(value)).as_str()
}

/// One imported flag object → `{name, value, type, ...}`, or `None`.
/// Accepts other tools' spellings (`Name`/`Value`, `flag`, `key`).
fn normalize_entry(f: &Value) -> Option<Value> {
    let obj = f.as_object()?;
    let find = |keys: &[&str]| obj.keys().find(|k| keys.contains(&k.to_lowercase().as_str())).cloned();
    let name_key = find(&["name", "flag", "key"])?;
    let value_key = find(&["value"])?;
    let name = obj.get(&name_key)?.as_str()?.trim();
    if name.is_empty() {
        return None;
    }
    let value = match obj.get(&value_key)? {
        Value::Null | Value::Object(_) | Value::Array(_) => return None,
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    };
    let mut out: Map<String, Value> =
        obj.iter().filter(|(k, _)| **k != name_key && **k != value_key).map(|(k, v)| (k.clone(), v.clone())).collect();
    let name = strip_bogus_dflag_prefix(name).to_string();
    let ty = infer_type_from_name(&name)
        .map(|t| t.as_str().to_string())
        .or_else(|| out.get("type").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string))
        .unwrap_or_else(|| infer_type(&value).as_str().to_string());
    out.insert("name".into(), Value::String(name));
    out.insert("value".into(), Value::String(value));
    out.insert("type".into(), Value::String(ty));
    Some(Value::Object(out))
}

/// Drop later entries whose clean name repeats (first wins).
fn dedupe(flags: Vec<Value>) -> Vec<Value> {
    let mut seen = std::collections::HashSet::new();
    flags
        .into_iter()
        .filter(|f| {
            let n = f.get("name").and_then(Value::as_str).unwrap_or("");
            seen.insert(clean_flag_name(n).to_string())
        })
        .collect()
}

fn decode_base64_zlib(text: &str) -> Option<Value> {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let raw = base64::engine::general_purpose::STANDARD
        .decode(compact.as_bytes())
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(compact.trim_end_matches('=')))
        .ok()?;
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(raw.as_slice()).take(MAX_DECOMPRESSED + 1).read_to_end(&mut out).ok()?;
    if out.len() as u64 > MAX_DECOMPRESSED {
        return None;
    }
    let bytes = out.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&out);
    serde_json::from_slice(bytes).ok()
}

/// Parse a payload into `(preset name, flags)`.
pub fn parse(
    raw: &str,
    source_name: Option<&str>,
    allow_plain_text: bool,
) -> Result<(String, Vec<Value>), PayloadError> {
    let text = raw.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Err(err("empty payload"));
    }
    let default_name = source_name
        .map(|s| s.rsplit_once('.').map_or(s, |(stem, _)| stem))
        .filter(|s| !s.is_empty())
        .unwrap_or("Imported Preset")
        .to_string();

    let mut parsed: Option<Value> = None;
    if text.starts_with('{') || text.starts_with('[') {
        parsed = serde_json::from_str(text).ok();
    }
    if parsed.is_none() {
        parsed = decode_base64_zlib(text);
    }

    let Some(parsed) = parsed else {
        if !allow_plain_text {
            return Err(err(
                "payload is not JSON or base64+zlib; plain text KEY=VALUE is not supported in this context",
            ));
        }
        let mut flags = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                return Err(err(format!("line {}: expected KEY=VALUE, got {line:?}", i + 1)));
            };
            let (k, v) = (k.trim(), v.trim());
            if k.is_empty() {
                return Err(err(format!("line {}: empty key", i + 1)));
            }
            flags.push(json!({"name": strip_bogus_dflag_prefix(k), "value": v, "type": infer(k, v)}));
        }
        if flags.is_empty() {
            return Err(err("no flags found in payload"));
        }
        return Ok((default_name, dedupe(flags)));
    };

    match parsed {
        Value::Array(items) => {
            let flags: Vec<Value> = items.iter().filter_map(normalize_entry).collect();
            if flags.is_empty() {
                return Err(err("JSON list contained no usable flag entries"));
            }
            Ok((default_name, dedupe(flags)))
        }
        Value::Object(obj) => {
            if let Some(Value::Array(items)) = obj.get("flags") {
                let name = obj.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(&default_name);
                let flags: Vec<Value> = items.iter().filter_map(normalize_entry).collect();
                if flags.is_empty() {
                    return Err(err("preset has empty 'flags' list"));
                }
                return Ok((name.to_string(), dedupe(flags)));
            }
            let flags: Vec<Value> = obj
                .iter()
                .filter(|(k, v)| !k.trim().is_empty() && !v.is_object() && !v.is_array())
                .map(|(k, v)| {
                    let value = match v {
                        Value::Bool(b) => b.to_string(),
                        other => json_to_text(other),
                    };
                    json!({"name": strip_bogus_dflag_prefix(k), "type": infer(k, &value), "value": value})
                })
                .collect();
            if flags.is_empty() {
                return Err(err("JSON object had no string keys"));
            }
            Ok((default_name, dedupe(flags)))
        }
        other => Err(err(format!("unrecognized payload shape: {}", json_kind(&other)))),
    }
}

fn json_kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

/// Copy of preset flags without `_runtime` keys, optionally without binds.
fn strip_internal(flags: &[Value], include_binds: bool) -> Vec<Value> {
    flags
        .iter()
        .filter_map(Value::as_object)
        .map(|o| {
            Value::Object(
                o.iter()
                    .filter(|(k, _)| !k.starts_with('_'))
                    .filter(|(k, _)| include_binds || !matches!(k.as_str(), "bind" | "unapply_bind" | "cycle_states"))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            )
        })
        .collect()
}

/// Export a preset object in one of [`EXPORT_FORMATS`].
pub fn export(preset: &Value, fmt: &str) -> Result<String, PayloadError> {
    let empty = Vec::new();
    let flags = preset.get("flags").and_then(Value::as_array).unwrap_or(&empty);
    let name = preset.get("name").and_then(Value::as_str).unwrap_or("Preset");
    let pretty = |v: &Value| crate::fileio::to_json_text(v, true).map_err(|e| err(e.to_string()));
    match fmt {
        "base64" => {
            let j = serde_json::to_vec(preset).map_err(|e| err(e.to_string()))?;
            let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            std::io::Write::write_all(&mut enc, &j).map_err(|e| err(e.to_string()))?;
            let z = enc.finish().map_err(|e| err(e.to_string()))?;
            Ok(base64::engine::general_purpose::STANDARD.encode(z))
        }
        "json-with-binds" => pretty(&json!({"name": name, "flags": strip_internal(flags, true)})),
        "json-flags-only" => {
            let mut out = Map::new();
            for f in flags {
                if let Some(n) = f.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()) {
                    out.insert(n.to_string(), Value::String(f.get("value").map(json_to_text).unwrap_or_default()));
                }
            }
            pretty(&Value::Object(out))
        }
        "txt" => {
            let mut lines = vec![
                format!("# Preset: {name}"),
                format!(
                    "# Exported {} flags. KEY=VALUE per line. Lines starting with # and blank lines are ignored.",
                    flags.len()
                ),
            ];
            for f in flags {
                if let Some(n) = f.get("name").and_then(Value::as_str) {
                    lines.push(format!("{n}={}", f.get("value").map(json_to_text).unwrap_or_default()));
                }
            }
            Ok(lines.join("\n") + "\n")
        }
        other => Err(err(format!("unknown format: {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_list_with_other_spellings() {
        let (name, flags) = parse(
            r#"[{"Name":"FIntA","Value":5},{"flag":"FFlagB","value":true},{"name":"x"}]"#,
            Some("my.json"),
            false,
        )
        .unwrap();
        assert_eq!(name, "my");
        assert_eq!(flags[0], json!({"name": "FIntA", "value": "5", "type": "int"}));
        assert_eq!(flags[1]["value"], "true");
        assert_eq!(flags.len(), 2);
    }

    #[test]
    fn bloxstrap_map_and_preset() {
        let (_, f) = parse(r#"{"DFlagFoo": "1", "FFlagBar": false, "Nested": {}}"#, None, true).unwrap();
        assert_eq!(f[0]["name"], "Foo");
        assert_eq!(f[0]["type"], "int");
        assert_eq!(f[1]["value"], "false");
        assert_eq!(f.len(), 2);
        let (n, f) =
            parse(r#"{"name":"Comp","flags":[{"name":"FIntA","value":"1","bind":"F1"}]}"#, None, true).unwrap();
        assert_eq!(n, "Comp");
        assert_eq!(f[0]["bind"], "F1");
    }

    #[test]
    fn plain_text_only_when_allowed() {
        let txt = "# c\nFIntA=1\n\nFFlagB = true\n";
        assert_eq!(parse(txt, None, true).unwrap().1.len(), 2);
        assert!(parse(txt, None, false).is_err());
        assert_eq!(parse("novalue", None, true).unwrap_err().0, "line 1: expected KEY=VALUE, got \"novalue\"");
    }

    #[test]
    fn every_format_round_trips() {
        let preset = json!({"id": "1", "name": "P", "flags": [
            {"name": "FIntA", "value": "1", "type": "int", "bind": "F1", "_status": "x"},
            {"name": "FFlagB", "value": "true", "type": "bool"}
        ]});
        for fmt in EXPORT_FORMATS {
            let text = export(&preset, fmt).unwrap();
            let (_, flags) = parse(&text, Some("P.txt"), true).unwrap();
            assert_eq!(flags.len(), 2, "{fmt}");
            assert_eq!(flags[0]["name"], "FIntA", "{fmt}");
            assert_eq!(flags[1]["value"], "true", "{fmt}");
        }
        assert!(!export(&preset, "json-with-binds").unwrap().contains("_status"));
        assert!(export(&preset, "nope").is_err());
    }

    #[test]
    fn base64_zlib_is_readable() {
        // base64(zlib(JSON)).
        let text = "eJw9jU0LwjAQRP9KWK9FtOglZyl4E9qbiKzNpha3aciHKKX/XTYHj495M7PAaEAr+EClwOFEAi1OnkldAkVKEljGIYJW1+XvnJqzSx3GV9s/yWSm0GEYKDU+SuONnItXH3bC6esLjq4MksMHkzynkGm9VQr6mecgysZaKw4aQ+aOCbTab4/rD0O9M1w=";
        let (name, flags) = parse(text, None, false).unwrap();
        assert_eq!(name, "Sample Preset");
        assert_eq!(flags[0]["name"], "DFIntTaskSchedulerTargetFps");
        assert_eq!(flags[0]["value"], "240");
        assert_eq!(flags[0]["enabled"], true);
    }
}
