//! The saved read in the formats other tools use.

use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::DUMPER_VERSION;

pub const FORMATS: [&str; 4] = ["hpp", "json", "txt", "all"];

fn num(d: &Value, k: &str) -> u64 {
    d.get(k).and_then(Value::as_u64).unwrap_or(0)
}

fn flags(d: &Value) -> Vec<(&String, u64)> {
    let mut v: Vec<(&String, u64)> = d
        .get("flags")
        .and_then(Value::as_object)
        .map(|m| m.iter().filter_map(|(n, r)| Some((n, r.as_u64()?))).collect())
        .unwrap_or_default();
    v.sort_by_key(|(n, _)| n.to_lowercase());
    v
}

fn s<'a>(d: &'a Value, k: &str) -> &'a str {
    d.get(k).and_then(Value::as_str).unwrap_or("")
}

fn ran(d: &Value) -> &str {
    Some(s(d, "ran_at_display")).filter(|v| !v.is_empty()).unwrap_or_else(|| s(d, "ran_at"))
}

fn ident(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    if s.is_empty() || s.starts_with(|c: char| c.is_ascii_digit()) {
        format!("_{s}")
    } else {
        s
    }
}

fn meta(d: &Value, name: &str) -> Option<(String, Value)> {
    let m = d.get("meta")?.get(name)?.as_array()?;
    Some((m.first()?.as_str().unwrap_or("").to_string(), m.get(1).cloned().unwrap_or(Value::Null)))
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        v => v.to_string(),
    }
}

fn list(d: &Value) -> Value {
    json!({
        "Pointer": format!("0x{:x}", num(d, "pointer")),
        "ToFlag": format!("0x{:x}", num(d, "to_flag")),
        "ToValue": format!("0x{:x}", num(d, "to_value")),
    })
}

pub fn to_hpp(d: &Value) -> String {
    let build = Some(s(d, "build")).filter(|b| !b.is_empty()).unwrap_or("unknown");
    let fl = flags(d);
    let mut lines = vec![
        "#pragma once".to_string(),
        "/* =============================================================".into(),
        "/*                   Flag Studio Local Dumper                   ".into(),
        "/*     For educational purposes only. Technique from            ".into(),
        "/*     NtReadVirtualMemory/Roblox-FFlag-Dumper,                 ".into(),
        "/*     adapted by theo (https://imtheo.lol/)                    ".into(),
        "/* -------------------------------------------------------------".into(),
        format!("/*  Roblox Version  : {build}"),
        format!("/*  Dumper Version  : {DUMPER_VERSION}"),
        format!("/*  Dumped At       : {}", ran(d)),
        format!("/*  Total Offsets   : {}", fl.len()),
        "/* =============================================================".into(),
        "*/".into(),
        String::new(),
        "#include <cstdint>".into(),
        "#include <string>".into(),
        "namespace FFlagOffsets {".into(),
        format!("    inline std::string ClientVersion = \"{build}\";"),
        String::new(),
        "    namespace FFlagList {".into(),
        format!("         inline constexpr uintptr_t Pointer = 0x{:x};", num(d, "pointer")),
        format!("         inline constexpr uintptr_t ToFlag = 0x{:x};", num(d, "to_flag")),
        format!("         inline constexpr uintptr_t ToValue = 0x{:x};", num(d, "to_value")),
        "    }".into(),
        String::new(),
        "    namespace FFlags {".into(),
    ];
    for (n, rva) in fl {
        lines.push(format!("         inline constexpr uintptr_t {} = 0x{rva:x};", ident(n)));
    }
    lines.extend(["    }".into(), String::new(), "}".into(), String::new()]);
    lines.join("\n")
}

pub fn to_json(d: &Value) -> String {
    let fl = flags(d);
    let mut info: Vec<(String, Value)> = d
        .get("meta")
        .and_then(Value::as_object)
        .map(|m| {
            m.keys()
                .filter_map(|n| meta(d, n).map(|(p, o)| (n.clone(), json!({"Prefix": p, "OriginalValue": o}))))
                .collect()
        })
        .unwrap_or_default();
    info.sort_by_key(|(n, _)| n.to_lowercase());
    let out = json!({
        "ClientVersion": d.get("build"),
        "DumperVersion": DUMPER_VERSION,
        "DumpedAt": d.get("ran_at"),
        "FFlagList": list(d),
        "FFlags": fl.iter().map(|(n, r)| ((*n).clone(), json!(format!("0x{r:x}")))).collect::<Map<_, _>>(),
        "FFlagInfo": info.into_iter().collect::<Map<_, _>>(),
    });
    serde_json::to_string_pretty(&out).unwrap_or_default()
}

pub fn to_txt(d: &Value) -> String {
    let fl = flags(d);
    let mut lines = vec![
        format!("Roblox Version: {}", text(d.get("build").unwrap_or(&Value::Null))),
        format!("Dumped At: {}", ran(d)),
        format!("Pointer = 0x{:x}", num(d, "pointer")),
        format!("ToFlag = 0x{:x}", num(d, "to_flag")),
        format!("ToValue = 0x{:x}", num(d, "to_value")),
        format!("Flags: {}", fl.len()),
        String::new(),
    ];
    for (n, rva) in fl {
        lines.push(match meta(d, n) {
            Some((p, o)) => format!("{p}{n} = 0x{rva:x}    original: {}", text(&o)),
            None => format!("{n} = 0x{rva:x}"),
        });
    }
    lines.join("\n") + "\n"
}

fn type_of(prefix: &str) -> Option<&'static str> {
    [("Flag", "bool"), ("Int", "int"), ("String", "string"), ("Log", "log")]
        .into_iter()
        .find(|(suf, _)| prefix.ends_with(suf))
        .map(|(_, t)| t)
}

/// Every flag of the read by full name: fixed offsets (offset, type, built-in
/// value) and the string-backed ones (no fixed offset).
pub fn to_all(d: &Value) -> String {
    let fl = flags(d);
    let mut entries: Vec<(String, Value)> = Vec::new();
    for (n, rva) in &fl {
        let (prefix, orig) = meta(d, n).unwrap_or_default();
        let mut e = Map::new();
        e.insert("Offset".into(), json!(format!("0x{rva:x}")));
        if let Some(t) = type_of(&prefix) {
            e.insert("Type".into(), json!(t));
        }
        if !orig.is_null() {
            e.insert("Original".into(), orig);
        }
        entries.push((format!("{prefix}{n}"), Value::Object(e)));
    }
    let with_offset = entries.len();
    if let Some(strings) = d.get("string_flags").and_then(Value::as_object) {
        for (n, p) in strings {
            if fl.iter().any(|(f, _)| *f == n) {
                continue;
            }
            let p = p.as_str().unwrap_or("");
            let mut e = Map::new();
            e.insert("StringBacked".into(), json!(true));
            if let Some(t) = type_of(p) {
                e.insert("Type".into(), json!(t));
            }
            entries.push((format!("{p}{n}"), Value::Object(e)));
        }
    }
    entries.sort_by_key(|(n, _)| n.to_lowercase());
    let out = json!({
        "ClientVersion": d.get("build"),
        "DumperVersion": DUMPER_VERSION,
        "DumpedAt": d.get("ran_at"),
        "Counts": {"Total": entries.len(), "WithOffset": with_offset, "StringBacked": entries.len() - with_offset},
        "FFlagList": list(d),
        "Flags": entries.into_iter().collect::<Map<_, _>>(),
    });
    let mut buf = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, serde_json::ser::PrettyFormatter::with_indent(b" "));
    let _ = out.serialize(&mut ser);
    String::from_utf8(buf).unwrap_or_default()
}

/// `(body, file extension)` of the read in `format` (see [`FORMATS`]).
pub fn export(d: &Value, format: &str) -> Option<(String, &'static str)> {
    Some(match format {
        "hpp" => (to_hpp(d), "hpp"),
        "json" => (to_json(d), "json"),
        "txt" => (to_txt(d), "txt"),
        "all" => (to_all(d), "json"),
        _ => return None,
    })
}
