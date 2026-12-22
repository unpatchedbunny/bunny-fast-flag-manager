//! The user's flag list (`user_flags.json`).

use std::path::Path;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::fileio::{self, Expect, ReadOutcome, WriteOpts};
use crate::names::{clean_flag_name, strip_bogus_dflag_prefix};
use crate::CoreResult;

/// One configured flag. Field order is the order in the file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserFlag {
    pub name: String,
    #[serde(deserialize_with = "any_as_string")]
    pub value: String,
    #[serde(rename = "type", default = "default_type", deserialize_with = "any_as_string")]
    pub ty: String,
    #[serde(default, deserialize_with = "opt_any_as_string")]
    pub original_value: Option<String>,
    #[serde(default)]
    pub original_captured: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default, deserialize_with = "any_as_string")]
    pub bind: String,
    #[serde(default)]
    pub cycle_states: Vec<Value>,
    #[serde(default, deserialize_with = "any_as_string")]
    pub unapply_bind: String,
    /// Last apply result (`success`, `json_only`, `blocked`, ...). Runtime only.
    #[serde(skip)]
    pub status: Option<String>,
    /// Written into the running client by this session. Runtime only.
    #[serde(skip)]
    pub live: bool,
}

fn default_type() -> String {
    "string".into()
}
fn yes() -> bool {
    true
}

/// A JSON scalar as text; `null` → `""`.
pub fn json_to_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        other => other.to_string(),
    }
}

fn any_as_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(json_to_text(&Value::deserialize(d)?))
}

fn opt_any_as_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Null => None,
        v => Some(json_to_text(&v)),
    })
}

impl UserFlag {
    pub fn new(name: impl Into<String>, value: impl Into<String>, ty: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            ty: ty.into(),
            original_value: None,
            original_captured: false,
            enabled: true,
            bind: String::new(),
            cycle_states: Vec::new(),
            unapply_bind: String::new(),
            status: None,
            live: false,
        }
    }

    pub fn clean_name(&self) -> &str {
        clean_flag_name(&self.name)
    }

    /// The portable form used in presets and exports: no runtime or
    /// original-value fields, binds only when set or asked for.
    pub fn to_portable(&self, include_binds: bool) -> Value {
        let mut m = serde_json::Map::new();
        m.insert("name".into(), Value::String(self.name.clone()));
        m.insert("value".into(), Value::String(self.value.clone()));
        m.insert("type".into(), Value::String(self.ty.clone()));
        m.insert("enabled".into(), Value::Bool(self.enabled));
        if include_binds {
            if !self.bind.is_empty() {
                m.insert("bind".into(), Value::String(self.bind.clone()));
            }
            if !self.unapply_bind.is_empty() {
                m.insert("unapply_bind".into(), Value::String(self.unapply_bind.clone()));
            }
            if !self.cycle_states.is_empty() {
                m.insert("cycle_states".into(), Value::Array(self.cycle_states.clone()));
            }
        }
        Value::Object(m)
    }
}

/// Strip bogus `DFlag` prefixes and drop later duplicates of a clean name
/// (first one wins). Returns whether anything changed.
pub fn heal_names(flags: &mut Vec<UserFlag>) -> bool {
    let mut changed = false;
    let mut seen = std::collections::HashSet::new();
    flags.retain_mut(|f| {
        let healed = strip_bogus_dflag_prefix(&f.name);
        if healed != f.name {
            f.name = healed.to_string();
            changed = true;
        }
        if seen.insert(clean_flag_name(&f.name).to_string()) {
            true
        } else {
            changed = true;
            false
        }
    });
    changed
}

/// Result of loading the flag file.
#[derive(Debug)]
pub struct Loaded {
    pub flags: Vec<UserFlag>,
    /// Names were healed: the caller should save.
    pub healed: bool,
    /// The file was damaged and nothing usable was found.
    pub unusable: bool,
}

/// Load `user_flags.json`, keeping only entries with a name and a value.
pub fn load(path: &Path) -> Loaded {
    let outcome = fileio::read_json(path, Expect::Array);
    let unusable = matches!(outcome, ReadOutcome::Unusable);
    let mut flags: Vec<UserFlag> = match outcome.into_value() {
        Some(Value::Array(items)) => items
            .into_iter()
            .filter(|v| v.get("name").is_some() && v.get("value").is_some())
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect(),
        _ => Vec::new(),
    };
    let healed = heal_names(&mut flags);
    Loaded { flags, healed, unusable }
}

pub fn save(path: &Path, flags: &[UserFlag]) -> CoreResult<()> {
    fileio::atomic_write_json(path, flags, true, WriteOpts { backup: true, ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn loads_a_saved_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("user_flags.json");
        std::fs::write(
            &p,
            json!([
                {"name": "DFIntA", "value": 60, "type": "int", "original_value": null},
                {"name": "FFlagB", "value": true},
                {"name": "NoValue"},
                {"name": "DFlagC", "value": "1", "type": "int", "bind": "F6", "_status": "success"},
                {"name": "C", "value": "2"}
            ])
            .to_string(),
        )
        .unwrap();
        let l = load(&p);
        assert!(l.healed);
        let names: Vec<_> = l.flags.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["DFIntA", "FFlagB", "C"]);
        assert_eq!(l.flags[0].value, "60");
        assert_eq!(l.flags[1].value, "True");
        assert_eq!(l.flags[1].ty, "string");
        assert!(l.flags[1].enabled);
        assert_eq!(l.flags[2].bind, "F6");
    }

    #[test]
    fn save_keeps_field_order_and_no_runtime_fields() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("user_flags.json");
        let mut f = UserFlag::new("FFlagX", "true", "bool");
        f.status = Some("success".into());
        save(&p, &[f]).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(!text.contains("status"));
        let keys: Vec<String> =
            serde_json::from_str::<Value>(&text).unwrap()[0].as_object().unwrap().keys().cloned().collect();
        assert_eq!(
            keys,
            [
                "name",
                "value",
                "type",
                "original_value",
                "original_captured",
                "enabled",
                "bind",
                "cycle_states",
                "unapply_bind"
            ]
        );
    }

    #[test]
    fn portable_form() {
        let mut f = UserFlag::new("FIntX", "1", "int");
        f.bind = "F1".into();
        assert_eq!(f.to_portable(false), json!({"name": "FIntX", "value": "1", "type": "int", "enabled": true}));
        assert_eq!(f.to_portable(true)["bind"], "F1");
    }
}
