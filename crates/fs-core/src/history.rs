//! Undo history (`fflags_history.json`): newest snapshot first, trimmed to
//! the user's limit. A limit of 0 or less turns history off.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::fileio::{self, path_lock, Expect, WriteOpts};
use crate::flags::UserFlag;
use crate::CoreResult;

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..16].to_string()
}

fn read(path: &Path) -> Vec<Value> {
    match fileio::read_json(path, Expect::Array).into_value() {
        Some(Value::Array(a)) => a.into_iter().filter(Value::is_object).collect(),
        _ => Vec::new(),
    }
}

fn write(path: &Path, history: &[Value]) -> CoreResult<()> {
    fileio::atomic_write_json(path, history, true, WriteOpts::default())
}

/// Prepend a snapshot of `flags`. Returns its id (the Undo handle), or `None`
/// when history is off.
pub fn snapshot(path: &Path, flags: &[UserFlag], action: &str, limit: i64) -> CoreResult<Option<String>> {
    if limit <= 0 {
        return Ok(None);
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let id = new_id();
    let snap = json!({
        "id": id,
        "timestamp": now.as_secs(),
        "ts_ms": now.as_millis() as u64,
        "action": action,
        "flags": flags,
    });
    let lock = path_lock(path);
    let _g = lock.lock();
    let mut history = read(path);
    history.insert(0, snap);
    history.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    write(path, &history)?;
    Ok(Some(id))
}

/// All snapshots for the UI. Entries without an id get one, persisted so it
/// stays stable between listing and restoring.
pub fn list(path: &Path) -> Vec<Value> {
    let lock = path_lock(path);
    let _g = lock.lock();
    let mut history = read(path);
    let mut changed = false;
    for h in &mut history {
        let has_id = h.get("id").and_then(Value::as_str).is_some_and(|s| !s.is_empty());
        if !has_id {
            if let Some(o) = h.as_object_mut() {
                o.insert("id".into(), Value::String(new_id()));
                changed = true;
            }
        }
    }
    if changed {
        let _ = write(path, &history);
    }
    history
}

pub fn clear(path: &Path) -> CoreResult<()> {
    let lock = path_lock(path);
    let _g = lock.lock();
    write(path, &[])
}

/// Find a snapshot by id, or by the legacy integer timestamp.
pub fn find(path: &Path, key: &str) -> Option<Value> {
    let history = list(path);
    if let Some(s) = history.iter().find(|h| h.get("id").and_then(Value::as_str) == Some(key)) {
        return Some(s.clone());
    }
    let ts = key.trim().parse::<f64>().ok()? as i64;
    history.into_iter().find(|h| h.get("timestamp").and_then(Value::as_i64) == Some(ts))
}

/// The flags a snapshot holds.
pub fn flags_of(snap: &Value) -> Vec<UserFlag> {
    snap.get("flags")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|f| f.get("name").is_some())
                .filter_map(|f| {
                    let mut f = f.clone();
                    if let Some(o) = f.as_object_mut() {
                        o.entry("value").or_insert(Value::String(String::new()));
                    }
                    serde_json::from_value(f).ok()
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_are_newest_first_and_trimmed() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("h.json");
        let flags = vec![UserFlag::new("FFlagA", "true", "bool")];
        let a = snapshot(&p, &flags, "one", 2).unwrap().unwrap();
        let b = snapshot(&p, &flags, "two", 2).unwrap().unwrap();
        snapshot(&p, &flags, "three", 2).unwrap();
        let h = list(&p);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0]["action"], "three");
        assert_ne!(a, b);
        assert!(find(&p, &a).is_none());
        let snap = find(&p, &b).unwrap();
        assert_eq!(flags_of(&snap)[0].name, "FFlagA");
    }

    #[test]
    fn limit_zero_is_off() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("h.json");
        assert_eq!(snapshot(&p, &[], "x", 0).unwrap(), None);
        assert!(!p.exists());
    }

    #[test]
    fn legacy_entries_get_ids_and_timestamps_still_resolve() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("h.json");
        std::fs::write(&p, r#"[{"timestamp": 1700000000, "action": "old", "flags": []}]"#).unwrap();
        let h = list(&p);
        let id = h[0]["id"].as_str().unwrap().to_string();
        assert_eq!(list(&p)[0]["id"], id.as_str());
        assert!(find(&p, "1700000000").is_some());
        clear(&p).unwrap();
        assert!(list(&p).is_empty());
    }
}
