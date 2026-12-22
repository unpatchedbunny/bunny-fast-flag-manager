//! Saved presets (`presets.json`).
//!
//! Presets are kept as JSON objects rather than a struct so fields other
//! builds add round-trip untouched. Every preset has an `id`, `name`, `flags`
//! list, `color` and `added_at`.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::fileio::{self, Expect, ReadOutcome, WriteOpts};
use crate::CoreResult;

pub const DEFAULT_COLOR: &str = "#00d4aa";

#[derive(Debug, Clone)]
pub struct Presets {
    path: PathBuf,
    items: Vec<Value>,
}

fn id_of(p: &Value) -> Option<&str> {
    p.get("id").and_then(Value::as_str)
}

impl Presets {
    /// Load the file. Entries without an id or a name are dropped; a missing
    /// `flags` list becomes empty. Returns whether the file was unusable.
    pub fn load(path: &Path) -> (Self, bool) {
        let outcome = fileio::read_json(path, Expect::Array);
        let unusable = matches!(outcome, ReadOutcome::Unusable);
        let items = match outcome.into_value() {
            Some(Value::Array(a)) => a
                .into_iter()
                .filter(|p| id_of(p).is_some_and(|s| !s.is_empty()) && p.get("name").is_some())
                .map(|mut p| {
                    if !p.get("flags").is_some_and(Value::is_array) {
                        p["flags"] = json!([]);
                    }
                    p
                })
                .collect(),
            _ => Vec::new(),
        };
        (Self { path: path.to_path_buf(), items }, unusable)
    }

    pub fn save(&self) -> CoreResult<()> {
        fileio::atomic_write_json(&self.path, &self.items, true, WriteOpts { backup: true, ..Default::default() })
    }

    pub fn all(&self) -> &[Value] {
        &self.items
    }

    /// By id first (what the UI sends), then by name for older callers.
    pub fn find(&self, id_or_name: &str) -> Option<&Value> {
        self.items
            .iter()
            .find(|p| id_of(p) == Some(id_or_name))
            .or_else(|| self.items.iter().find(|p| p.get("name").and_then(Value::as_str) == Some(id_or_name)))
    }

    /// `name`, or `name (2)`, `name (3)`... when another preset uses it
    /// (case-insensitive).
    pub fn unique_name(&self, name: &str, exclude_id: Option<&str>) -> String {
        let base = match name.trim() {
            "" => "Preset",
            s => s,
        };
        let taken: std::collections::HashSet<String> = self
            .items
            .iter()
            .filter(|p| exclude_id.is_none() || id_of(p) != exclude_id)
            .filter_map(|p| p.get("name").and_then(Value::as_str))
            .map(|s| s.trim().to_lowercase())
            .collect();
        if !taken.contains(&base.to_lowercase()) {
            return base.to_string();
        }
        (2..)
            .map(|n| format!("{base} ({n})"))
            .find(|c| !taken.contains(&c.to_lowercase()))
            .unwrap_or_else(|| base.to_string())
    }

    pub fn add(&mut self, name: &str, flags: Vec<Value>, color: Option<&str>) -> CoreResult<Value> {
        let added_at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        let p = json!({
            "id": uuid::Uuid::new_v4().to_string(),
            "name": self.unique_name(name, None),
            "flags": flags,
            "color": color.unwrap_or(DEFAULT_COLOR),
            "added_at": added_at,
        });
        self.items.push(p.clone());
        self.save()?;
        Ok(p)
    }

    pub fn update(
        &mut self,
        id: &str,
        name: Option<&str>,
        color: Option<&str>,
        flags: Option<Vec<Value>>,
    ) -> CoreResult<bool> {
        let new_name = name.map(|n| self.unique_name(n, Some(id)));
        let Some(p) = self.items.iter_mut().find(|p| id_of(p) == Some(id)) else {
            return Ok(false);
        };
        if let Some(n) = new_name {
            p["name"] = Value::String(n);
        }
        if let Some(c) = color {
            p["color"] = Value::String(c.to_string());
        }
        if let Some(f) = flags {
            p["flags"] = Value::Array(f);
        }
        self.save()?;
        Ok(true)
    }

    pub fn delete(&mut self, id: &str) -> CoreResult<bool> {
        let before = self.items.len();
        self.items.retain(|p| id_of(p) != Some(id));
        if self.items.len() == before {
            return Ok(false);
        }
        self.save()?;
        Ok(true)
    }

    /// Reorder by ids; presets missing from `ids` keep their relative order
    /// at the end.
    pub fn reorder(&mut self, ids: &[String]) -> CoreResult<()> {
        let mut rest = std::mem::take(&mut self.items);
        let mut out = Vec::with_capacity(rest.len());
        for id in ids {
            if let Some(i) = rest.iter().position(|p| id_of(p) == Some(id.as_str())) {
                out.push(rest.remove(i));
            }
        }
        out.extend(rest);
        self.items = out;
        self.save()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crud_and_unique_names() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("presets.json");
        let (mut ps, unusable) = Presets::load(&p);
        assert!(!unusable);
        let a = ps.add("Fast", vec![], None).unwrap();
        let b = ps.add("fast", vec![], Some("#fff")).unwrap();
        assert_eq!(b["name"], "fast (2)");
        assert_eq!(a["color"], DEFAULT_COLOR);
        let a_id = a["id"].as_str().unwrap().to_string();
        let b_id = b["id"].as_str().unwrap().to_string();
        // Renaming to its own name is not a clash.
        assert!(ps.update(&a_id, Some("Fast"), None, None).unwrap());
        assert_eq!(ps.find(&a_id).unwrap()["name"], "Fast");
        ps.reorder(std::slice::from_ref(&b_id)).unwrap();
        assert_eq!(ps.all()[0]["id"], b_id.as_str());
        let (again, _) = Presets::load(&p);
        assert_eq!(again.all().len(), 2);
        assert!(ps.delete(&b_id).unwrap());
        assert!(!ps.delete(&b_id).unwrap());
        assert_eq!(ps.find("Fast").unwrap()["id"], a_id.as_str());
    }

    #[test]
    fn bad_entries_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("presets.json");
        std::fs::write(&p, r#"[{"id":"a","name":"A"},{"name":"no id"},{"id":"b"}]"#).unwrap();
        let (ps, _) = Presets::load(&p);
        assert_eq!(ps.all().len(), 1);
        assert_eq!(ps.all()[0]["flags"], json!([]));
    }
}
