//! A read's original values are only kept when nothing was written into that
//! Roblox session first; the first such read of a build is locked for good and
//! later reads of the same build reuse it.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::SystemTime;

use chrono::Local;
use fs_core::console::{Rgb, OK, WARN};
use fs_core::fileio::{self, Expect, WriteOpts};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};

const KEEP_BUILDS: usize = 5;

pub struct Originals {
    path: PathBuf,
    session_start: SystemTime,
    written: Mutex<HashSet<u32>>,
    lock: Mutex<()>,
}

fn summary(entry: Option<&Value>) -> Value {
    match entry.and_then(|e| e.get("meta")).and_then(Value::as_object).filter(|m| !m.is_empty()) {
        Some(meta) => json!({
            "locked": true,
            "captured_at_display": entry.and_then(|e| e.get("captured_at_display")).cloned().unwrap_or(Value::Null),
            "count": meta.len(),
        }),
        None => json!({"locked": false, "captured_at_display": null, "count": 0}),
    }
}

impl Originals {
    pub fn new(path: PathBuf) -> Self {
        Self { path, session_start: SystemTime::now(), written: Mutex::default(), lock: Mutex::new(()) }
    }

    pub fn mark_written(&self, pid: u32) {
        self.written.lock().insert(pid);
    }

    fn was_written(&self, pid: u32) -> bool {
        self.written.lock().contains(&pid)
    }

    /// Nothing was written to `pid` here, and it started after this session did.
    pub fn read_is_fresh(&self, pid: u32) -> bool {
        !self.was_written(pid) && fs_win::process_start_time(pid).is_some_and(|t| t >= self.session_start)
    }

    fn load(&self) -> Map<String, Value> {
        match fileio::read_json(&self.path, Expect::Object).into_value() {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        }
    }

    fn save(&self, store: &Map<String, Value>) {
        let _ = fileio::atomic_write_json(&self.path, store, false, WriteOpts::default());
    }

    /// The meta to save for a read of `build`, and a summary of its originals.
    pub fn lock(
        &self,
        build: Option<&str>,
        pid: u32,
        flags: &Map<String, Value>,
        meta: Map<String, Value>,
        prev_meta: Option<&Map<String, Value>>,
        log: &dyn Fn(&str, Rgb),
    ) -> (Map<String, Value>, Value) {
        let Some(build) = build else { return (meta, summary(None)) };
        let now = Local::now();
        let fresh = self.read_is_fresh(pid);
        let _guard = self.lock.lock();
        let mut store = self.load();
        let entry = store.get(build).filter(|e| e.is_object()).cloned();
        let mut locked =
            entry.as_ref().and_then(|e| e.get("meta")).and_then(Value::as_object).cloned().unwrap_or_default();

        if locked.is_empty() {
            if meta.is_empty() {
                return (meta, summary(None));
            }
            if !fresh {
                log(
                    "[!] Original values not locked: Bunny Fast Flag Manager may already have changed flags in this Roblox \
                     session. They are read the next time this Roblox version starts.",
                    WARN,
                );
                let empty = Map::new();
                let prev = prev_meta.unwrap_or(&empty);
                if prev.is_empty() && !self.was_written(pid) {
                    return (meta, summary(None));
                }
                let meta = meta
                    .into_iter()
                    .map(|(n, m)| {
                        let keep = prev.get(&n).filter(|v| v.as_array().is_some_and(|a| !a.is_empty())).cloned();
                        let v = keep.unwrap_or_else(|| json!([m.get(0).cloned().unwrap_or(Value::Null), null]));
                        (n, v)
                    })
                    .collect();
                return (meta, summary(None));
            }
            let entry = json!({
                "captured_at": now.format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
                "captured_at_display": now.format("%H:%M %d/%m/%Y").to_string(),
                "meta": meta,
            });
            store.insert(build.to_string(), entry.clone());
            let excess = store.len().saturating_sub(KEEP_BUILDS);
            let old: Vec<String> = store.keys().filter(|b| *b != build).take(excess).cloned().collect();
            for b in old {
                store.shift_remove(&b);
            }
            self.save(&store);
            log(
                &format!(
                    "[+] Saved Roblox's original values for {build}: {} flags (read before any change)",
                    meta.len()
                ),
                OK,
            );
            return (meta, summary(Some(&entry)));
        }

        let mut out = Map::new();
        let mut added = 0;
        for name in flags.keys() {
            if let Some(v) = locked.get(name) {
                out.insert(name.clone(), v.clone());
            } else if let Some(m) = meta.get(name) {
                if fresh {
                    locked.insert(name.clone(), m.clone());
                    out.insert(name.clone(), m.clone());
                    added += 1;
                } else {
                    out.insert(name.clone(), json!([m.get(0).cloned().unwrap_or(Value::Null), null]));
                }
            }
        }
        let mut entry = entry.unwrap_or_else(|| json!({}));
        if added > 0 {
            entry["meta"] = Value::Object(locked.clone());
            store.insert(build.to_string(), entry.clone());
            self.save(&store);
        }
        log(
            &format!(
                "[*] Kept the original values read at {} ({} flags)",
                entry.get("captured_at_display").and_then(Value::as_str).unwrap_or("?"),
                locked.len()
            ),
            crate::DLOG,
        );
        (out, summary(Some(&entry)))
    }
}
