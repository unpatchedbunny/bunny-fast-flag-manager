use fs_core::flags::UserFlag;
use fs_core::names::infer_type_from_name;
use fs_core::payload;
use serde_json::{json, Value};

use crate::{Studio, UiEvent};

impl Studio {
    pub fn get_presets(&self) -> Value {
        Value::Array(self.inner.state.lock().presets.all().to_vec())
    }

    pub fn import_preset_from_config(&self, name: &str, color: Option<&str>) -> Value {
        let flags = self.portable_flags();
        if flags.is_empty() {
            return json!({"ok": false, "error": "Current configuration is empty"});
        }
        let res = self.inner.state.lock().presets.add(name, flags, color);
        match res {
            Ok(p) => {
                self.console().ok(format!("[+] Saved current configuration as preset '{name}'"));
                json!({"ok": true, "preset": p})
            }
            Err(e) => json!({"ok": false, "error": e.to_string()}),
        }
    }

    pub fn update_preset_from_config(&self, id: &str) -> Value {
        let flags = self.portable_flags();
        if flags.is_empty() {
            return json!({"ok": false, "error": "Current configuration is empty"});
        }
        let n = flags.len();
        match self.inner.state.lock().presets.update(id, None, None, Some(flags)) {
            Ok(true) => {
                self.console().ok(format!("[+] Updated preset with the current {n} flag(s)"));
                json!({"ok": true})
            }
            Ok(false) => json!({"ok": false, "error": "Preset not found"}),
            Err(e) => json!({"ok": false, "error": e.to_string()}),
        }
    }

    pub fn update_preset(&self, id: &str, name: Option<&str>, color: Option<&str>) -> bool {
        self.inner.state.lock().presets.update(id, name, color, None).unwrap_or(false)
    }

    pub fn update_preset_flags(&self, id: &str, flags: Vec<Value>) -> bool {
        self.inner.state.lock().presets.update(id, None, None, Some(flags)).unwrap_or(false)
    }

    pub fn delete_preset(&self, id: &str) -> bool {
        self.inner.state.lock().presets.delete(id).unwrap_or(false)
    }

    pub fn reorder_presets(&self, ids: &[String]) -> bool {
        self.inner.state.lock().presets.reorder(ids).is_ok()
    }

    pub fn export_preset(&self, id: &str, fmt: &str) -> Option<String> {
        let p = self.inner.state.lock().presets.find(id).cloned()?;
        match payload::export(&p, fmt) {
            Ok(s) => Some(s),
            Err(e) => {
                self.console().error(format!("[-] Preset export ({fmt}) failed: {e}"));
                None
            }
        }
    }

    /// `(payload, suggested file name)` for a Save dialog.
    pub fn export_preset_file(&self, id: &str, fmt: &str) -> Result<(String, String), String> {
        let p = self.inner.state.lock().presets.find(id).cloned().ok_or("preset not found")?;
        let text = payload::export(&p, fmt).map_err(|e| format!("format error: {e}"))?;
        let name = p.get("name").and_then(Value::as_str).unwrap_or("preset");
        let safe: String =
            name.chars().map(|c| if c.is_alphanumeric() || "-_ ".contains(c) { c } else { '_' }).collect();
        let safe = match safe.trim() {
            "" => "preset".to_string(),
            s => s.to_string(),
        };
        let file = match fmt {
            "base64" => format!("{safe}_base64.txt"),
            "json-flags-only" => format!("{safe}_flags.json"),
            "json-with-binds" => format!("{safe}.json"),
            _ => format!("{safe}.txt"),
        };
        Ok((text, file))
    }

    pub fn import_preset_text(&self, raw: &str, source: Option<&str>, from_clipboard: bool) -> Result<Value, String> {
        let (name, flags) = payload::parse(raw, source, true).map_err(|e| e.to_string())?;
        if flags.is_empty() {
            return Err("No valid flags found".into());
        }
        let name = if from_clipboard && !name.ends_with("(Imported)") { format!("{name} (Imported)") } else { name };
        let n = flags.len();
        let p = self.inner.state.lock().presets.add(&name, flags, None).map_err(|e| e.to_string())?;
        self.console().ok(format!("[+] Imported preset '{name}' ({n} flags)"));
        Ok(p)
    }

    pub fn apply_preset(&self, id: &str) -> Value {
        let Some(target) = self.inner.state.lock().presets.find(id).cloned() else {
            return json!({"ok": false, "error": "Preset not found"});
        };
        let pname = target.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        let undo = self.snapshot(&format!("Before applying preset '{pname}'"));
        let new_flags: Vec<UserFlag> = target
            .get("flags")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|f| {
                f.get("name").and_then(Value::as_str).is_some_and(|n| !n.is_empty()) && f.get("value").is_some()
            })
            .filter_map(|f| {
                let mut f: UserFlag = serde_json::from_value(f.clone()).ok()?;
                if let Some(t) = infer_type_from_name(&f.name) {
                    f.ty = t.as_str().into();
                }
                Some(f)
            })
            .collect();
        let n = new_flags.len();
        let auto = {
            let mut st = self.inner.state.lock();
            st.flags = new_flags;
            st.settings.auto_apply()
        };
        self.save_flags();
        self.console().ok(format!("[+] Applied preset '{pname}' ({n} flags)"));
        if auto {
            self.inject(false);
        } else {
            self.clear_clientapp_json();
        }
        self.emit(UiEvent::Refresh);
        json!({"ok": true, "undo_id": undo})
    }

    fn preset_flags(target: &Value) -> Vec<UserFlag> {
        target
            .get("flags")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|f| f.get("name").is_some())
            .filter_map(|f| {
                let mut f = f.clone();
                if let Some(o) = f.as_object_mut() {
                    o.entry("value").or_insert(json!(""));
                }
                serde_json::from_value(f).ok()
            })
            .collect()
    }

    pub fn merge_preset_analyze(&self, id: &str) -> Value {
        let Some(target) = self.inner.state.lock().presets.find(id).cloned() else {
            return json!({"ok": false, "error": "Preset not found"});
        };
        let incoming = Self::preset_flags(&target);
        let current: Vec<UserFlag> = self.inner.state.lock().flags.clone();
        let (mut to_add, mut identical, mut conflicts) = (Vec::new(), Vec::new(), Vec::new());
        for f in &incoming {
            match current.iter().find(|c| c.name == f.name) {
                None => to_add.push(f.to_portable(true)),
                Some(c) => {
                    let diff = merge_diff(c, f);
                    if diff.is_empty() {
                        identical.push(json!(f.name));
                    } else {
                        conflicts.push(json!({"name": f.name, "current": compare_form(c), "preset": compare_form(f), "diff_fields": diff}));
                    }
                }
            }
        }
        let to_remove: Vec<&str> =
            current.iter().filter(|c| !incoming.iter().any(|f| f.name == c.name)).map(|c| c.name.as_str()).collect();
        json!({
            "ok": true,
            "preset_name": target.get("name").and_then(Value::as_str).unwrap_or(""),
            "to_add": to_add,
            "identical": identical,
            "conflicts": conflicts,
            "to_remove": to_remove,
        })
    }

    /// `decisions[name] == "preset"` takes the preset's fields for a conflict.
    pub fn merge_preset_apply(&self, id: &str, decisions: &Value) -> Value {
        let Some(target) = self.inner.state.lock().presets.find(id).cloned() else {
            return json!({"ok": false, "error": "Preset not found"});
        };
        let pname = target.get("name").and_then(Value::as_str).unwrap_or("?").to_string();
        self.snapshot(&format!("Before merge of '{pname}'"));
        let (mut added, mut replaced, mut kept, mut identical) = (0, 0, 0, 0);
        {
            let mut st = self.inner.state.lock();
            for mut f in Self::preset_flags(&target) {
                match st.flags.iter_mut().find(|c| c.name == f.name) {
                    None => {
                        f.original_value = Some(fs_core::names::get_default_value(&f.name).into());
                        st.flags.push(f);
                        added += 1;
                    }
                    Some(c) if merge_diff(c, &f).is_empty() => identical += 1,
                    Some(c) if decisions.get(&f.name).and_then(Value::as_str) == Some("preset") => {
                        c.value = f.value;
                        c.ty = f.ty;
                        c.enabled = f.enabled;
                        c.bind = f.bind;
                        c.unapply_bind = f.unapply_bind;
                        c.cycle_states = f.cycle_states;
                        replaced += 1;
                    }
                    Some(_) => kept += 1,
                }
            }
        }
        self.save_flags();
        self.console().ok(format!(
            "[+] Merged '{pname}': {added} added, {replaced} replaced, {kept} kept, {identical} unchanged"
        ));
        if added + replaced > 0 && self.inner.state.lock().settings.auto_apply() {
            self.inject(false);
        }
        self.emit(UiEvent::Refresh);
        json!({"ok": true, "added": added, "replaced": replaced, "kept": kept, "identical": identical})
    }
}

const MERGE_FIELDS: &[&str] = &["value", "type", "enabled", "bind", "unapply_bind", "cycle_states"];

fn compare_form(f: &UserFlag) -> Value {
    json!({"value": f.value, "type": f.ty, "enabled": f.enabled, "bind": f.bind,
           "unapply_bind": f.unapply_bind, "cycle_states": f.cycle_states})
}

fn merge_diff(a: &UserFlag, b: &UserFlag) -> Vec<&'static str> {
    let (na, nb) = (compare_form(a), compare_form(b));
    MERGE_FIELDS.iter().copied().filter(|k| na[*k] != nb[*k]).collect()
}
