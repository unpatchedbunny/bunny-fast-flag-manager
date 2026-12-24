use fs_core::flags::{json_to_text, UserFlag};
use fs_core::hotkey::parse_bind;
use fs_core::names::{
    clean_flag_name, get_default_value, get_flag_prefix, infer_type, infer_type_from_name, strip_bogus_dflag_prefix,
    validate_typed_value, FlagType,
};
use std::sync::Arc;

use fs_core::known::{KnownFlags, Renamed};
use fs_core::{clientapp, history, payload, route};
use serde_json::{json, Value};

use crate::live::Back;
use crate::{Studio, UiEvent};

fn not_found(name: &str) -> Value {
    json!({"ok": false, "error": format!("{name} not found")})
}

impl Studio {
    /// The type a value for `name` must have: its prefix, the prefix the flag
    /// list knows for it, else the stored type.
    fn expected_type(&self, name: &str, stored: Option<&str>) -> Option<FlagType> {
        infer_type_from_name(name)
            .or_else(|| {
                let clean = clean_flag_name(name);
                let p = self.known().prefix_of(clean)?;
                infer_type_from_name(&format!("{p}{clean}"))
            })
            .or_else(|| stored.and_then(FlagType::parse).filter(|t| *t != FlagType::String))
    }

    pub fn validate_flag_value(&self, name: &str, value: &str, stored: Option<&str>) -> Result<(), String> {
        let Some(t) = self.expected_type(name, stored).filter(|t| *t != FlagType::String) else {
            return Ok(());
        };
        validate_typed_value(Some(t), value).map(|_| ()).map_err(|why| {
            let an = if t == FlagType::Int { "n" } else { "" };
            format!(
                "\u{274c} {name} is a{an} {} flag \u{2014} value {}, got '{value}'",
                t.as_str().to_uppercase(),
                why.0
            )
        })
    }

    pub fn get_user_flags(&self) -> Value {
        let st = self.inner.state.lock();
        let known = &st.known;
        Value::Array(
            st.flags
                .iter()
                .map(|f| {
                    let is_known = known.contains(&f.name);
                    let prefix = known.prefix_of(&f.name).filter(|_| get_flag_prefix(&f.name).is_empty());
                    let renamed = new_name(&st.flags, known, f);
                    json!({
                        "name": f.name,
                        "display_name": f.clean_name(),
                        "value": f.value,
                        "type": f.ty,
                        "status": f.status,
                        "allowlisted": clientapp::is_json_allowlisted(f, known),
                        "is_unrecognized": !is_known,
                        "is_known": is_known,
                        "renamed_to": renamed.as_ref().map(|r| &r.name),
                        "renamed_sure": renamed.as_ref().is_some_and(|r| r.sure),
                        "enabled": f.enabled,
                        "bind": f.bind,
                        "unapply_bind": f.unapply_bind,
                        "cycle_states": f.cycle_states,
                        "prefix": prefix.unwrap_or_else(|| get_flag_prefix(&f.name)),
                    })
                })
                .collect(),
        )
    }

    pub fn get_fflag_count(&self, search: &str) -> usize {
        self.known().search(search).len()
    }

    pub fn get_available_flags(&self, search: &str, offset: usize, limit: usize) -> Value {
        let known = self.known();
        let (added, added_clean): (
            std::collections::HashMap<String, String>,
            std::collections::HashMap<String, String>,
        ) = {
            let st = self.inner.state.lock();
            (
                st.flags.iter().map(|f| (f.name.clone(), f.ty.clone())).collect(),
                st.flags.iter().map(|f| (f.clean_name().to_string(), f.ty.clone())).collect(),
            )
        };
        let hits = known.search(search);
        Value::Array(
            hits.iter()
                .skip(offset)
                .take(limit)
                .map(|&i| {
                    let name = &known.names()[i];
                    let clean = clean_flag_name(name);
                    let expected = known
                        .type_of(name)
                        .map(|t| t.as_str().to_string())
                        .or_else(|| added.get(name).cloned())
                        .or_else(|| added_clean.get(clean).cloned())
                        .unwrap_or_else(|| "unknown".into());
                    json!({
                        "name": name,
                        "added": added.contains_key(name) || added_clean.contains_key(clean),
                        "expected_type": expected,
                        "prefix": get_flag_prefix(name),
                        "original": known.default_of(name),
                        "server": null,
                    })
                })
                .collect(),
        )
    }

    pub fn add_flag(&self, name: &str, value: &str) -> Value {
        let name = strip_bogus_dflag_prefix(name).to_string();
        let clean = clean_flag_name(&name).to_string();
        if self.inner.state.lock().flags.iter().any(|f| f.clean_name() == clean) {
            self.console().warn(format!("[-] Flag already added: {name}"));
            return json!({"ok": false, "error": format!("{name} (or a variant) is already in your configuration")});
        }
        if let Err(e) = self.validate_flag_value(&name, value, None) {
            self.console().error(format!("[-] {e}"));
            return json!({"ok": false, "error": e});
        }
        let known = self.known();
        let ty = known.type_of(&name).or_else(|| infer_type_from_name(&name)).unwrap_or_else(|| infer_type(value));
        self.snapshot(&format!("Before adding {name}"));
        let mut flag = UserFlag::new(name.clone(), value, ty.as_str());
        flag.original_value =
            Some(known.scanned_original(&name).map_or_else(|| get_default_value(&name).to_string(), str::to_string));
        self.inner.state.lock().flags.push(flag);
        self.console().ok(format!("[+] Added {name} (type: {ty})"));
        self.commit();
        json!({"ok": true})
    }

    pub fn update_flag(&self, name: &str, value: &str) -> Value {
        let stored = {
            let st = self.inner.state.lock();
            match st.flags.iter().find(|f| f.name == name) {
                Some(f) => f.ty.clone(),
                None => return not_found(name),
            }
        };
        if let Err(e) = self.validate_flag_value(name, value, Some(&stored)) {
            self.console().error(format!("[-] {e}"));
            return json!({"ok": false, "error": e});
        }
        self.snapshot(&format!("Before updating {name}"));
        let old = {
            let mut st = self.inner.state.lock();
            let Some(f) = st.flags.iter_mut().find(|f| f.name == name) else { return not_found(name) };
            std::mem::replace(&mut f.value, value.to_string())
        };
        self.console().info(format!("[*] Editor: {name}  {old} -> {value}"));
        self.commit();
        json!({"ok": true})
    }

    /// Editor: move a flag Roblox renamed to its new name, keeping its value,
    /// binds and place in the list.
    pub fn use_new_name(&self, name: &str) -> Value {
        let known = self.known();
        let new = {
            let st = self.inner.state.lock();
            let Some(f) = st.flags.iter().find(|f| f.name == name) else { return not_found(name) };
            new_name(&st.flags, &known, f)
        };
        let Some(new) = new.map(|r| r.name) else {
            return json!({"ok": false, "error": format!("No new name found for {name}")});
        };
        let undo = self.snapshot(&format!("Before renaming {name}"));
        self.change_list(None, |list| {
            let Some(f) = list.iter_mut().find(|f| f.name == name) else { return };
            f.name.clone_from(&new);
            if let Some(t) = known.type_of(&new) {
                f.ty = t.as_str().into();
            }
            f.original_value = known.scanned_original(&new).map(str::to_string);
            f.original_captured = false;
            f.status = None;
            f.live = false;
        });
        self.console().ok(format!("[+] {name} is now {new}"));
        self.commit();
        json!({"ok": true, "name": new, "undo_id": undo})
    }

    /// Say which of the user's flags Roblox renamed, after a new flag list.
    pub(crate) fn log_renamed(&self) {
        let known = self.known();
        let found: Vec<String> = {
            let st = self.inner.state.lock();
            st.flags
                .iter()
                .filter_map(|f| new_name(&st.flags, &known, f).map(|r| format!("{} \u{2192} {}", f.name, r.name)))
                .collect()
        };
        if !found.is_empty() {
            self.console().warn(format!(
                "[!] {} of your flags may have a new name in this Roblox version: {}. Switch to it in the Editor.",
                found.len(),
                found.join(", ")
            ));
        }
    }

    pub fn update_flags_bulk(&self, names: &[String], value: &str) -> Value {
        let mut errors = Vec::new();
        let mut planned = Vec::new();
        let types: Vec<(String, Option<String>)> = {
            let st = self.inner.state.lock();
            names.iter().map(|n| (n.clone(), st.flags.iter().find(|f| &f.name == n).map(|f| f.ty.clone()))).collect()
        };
        for (n, ty) in types {
            match ty {
                None => errors.push(json!({"name": n, "error": "not found"})),
                Some(t) => match self.validate_flag_value(&n, value, Some(&t)) {
                    Ok(()) => planned.push(n),
                    Err(e) => errors.push(json!({"name": n, "error": e})),
                },
            }
        }
        if planned.is_empty() {
            return json!({"ok": false, "updated": 0, "errors": errors, "undo_id": null});
        }
        let undo = self.snapshot(&format!("Before setting {} flag(s) to {value}", planned.len()));
        {
            let mut st = self.inner.state.lock();
            for f in st.flags.iter_mut().filter(|f| planned.contains(&f.name)) {
                f.value = value.trim().to_string();
            }
        }
        let skipped = if errors.is_empty() { String::new() } else { format!(" ({} skipped)", errors.len()) };
        self.console().info(format!("[*] Editor: set {} flag(s) to {value}{skipped}", planned.len()));
        self.commit();
        json!({"ok": true, "updated": planned.len(), "errors": errors, "undo_id": undo})
    }

    pub fn remove_flags(&self, names: &[String]) -> Value {
        let r = self.take_out(names, None);
        json!({"ok": true, "undo_id": r.undo, "removed": r.removed})
    }

    /// Remove flags; `pick` is the value the user wants back in the running game.
    pub(crate) fn take_out(&self, names: &[String], pick: Option<&'static str>) -> TakenOut {
        let undo = self.snapshot(&format!("Before removing {} flag(s)", names.len()));
        let mut removed = 0;
        let back = self.change_list(pick, |list| {
            let before = list.len();
            list.retain(|f| !names.contains(&f.name));
            removed = before - list.len();
        });
        self.console().ok(format!("[+] Removed {removed} flag(s)"));
        self.commit();
        TakenOut { undo, removed, back }
    }

    pub fn clear_all(&self) -> Value {
        let undo = self.snapshot("Before clear all");
        self.change_list(None, Vec::clear);
        self.console().ok("[+] Cleared all flags");
        self.commit();
        json!({"ok": true, "undo_id": undo})
    }

    pub fn set_flags_enabled(&self, names: &[String], enabled: bool) -> Value {
        let changed = {
            let mut st = self.inner.state.lock();
            let mut n = 0;
            for f in st.flags.iter_mut().filter(|f| names.contains(&f.name) && f.enabled != enabled) {
                f.enabled = enabled;
                n += 1;
            }
            n
        };
        if changed > 0 {
            self.console().info(format!("[*] {} {changed} flag(s)", if enabled { "Enabled" } else { "Disabled" }));
            self.commit();
        }
        json!({"ok": true, "changed": changed})
    }

    pub fn toggle_flag_apply(&self, name: &str) -> bool {
        let now = {
            let mut st = self.inner.state.lock();
            let Some(f) = st.flags.iter_mut().find(|f| f.name == name) else { return false };
            f.enabled = !f.enabled;
            if !f.enabled {
                f.status = None;
            }
            f.enabled
        };
        self.console().info(format!("[*] {name} is now {}", if now { "ENABLED" } else { "DISABLED" }));
        self.commit();
        true
    }

    pub fn reorder_flags(&self, names: &[String]) {
        if names.is_empty() {
            return;
        }
        {
            let mut st = self.inner.state.lock();
            let mut rest = std::mem::take(&mut st.flags);
            let mut out = Vec::with_capacity(rest.len());
            for n in names {
                if let Some(i) = rest.iter().position(|f| &f.name == n) {
                    out.push(rest.remove(i));
                }
            }
            out.extend(rest);
            st.flags = out;
        }
        self.save_flags();
        self.console().ok("[+] Custom flag order updated");
    }

    pub fn set_flag_bind(&self, name: &str, key: &str) -> Value {
        if !key.is_empty() && parse_bind(key).is_none() {
            return json!({"ok": false, "error": format!("\"{key}\" can't be used as a hotkey")});
        }
        {
            let mut st = self.inner.state.lock();
            let Some(f) = st.flags.iter_mut().find(|f| f.name == name) else {
                return json!({"ok": false, "error": format!("{name} not found in configuration")});
            };
            f.bind = key.to_string();
        }
        self.console().info(if key.is_empty() {
            format!("[-] Removed bind for {name}")
        } else {
            format!("[+] Bound {name} to {key}")
        });
        self.save_flags();
        json!({"ok": true})
    }

    pub fn set_advanced_bind(&self, name: &str, data: &Value) -> Value {
        let Some(data) = data.as_object() else { return json!({"ok": false, "error": "Invalid bind data"}) };
        let stored = match self.inner.state.lock().flags.iter().find(|f| f.name == name) {
            Some(f) => f.ty.clone(),
            None => return not_found(name),
        };
        let unapply = data.get("unapply_bind").map(json_to_text);
        if let Some(u) = unapply.as_deref().filter(|u| !u.is_empty()) {
            if parse_bind(u).is_none() {
                return json!({"ok": false, "error": format!("\"{u}\" can't be used as a hotkey")});
            }
        }
        let mut states = None;
        if let Some(cs) = data.get("cycle_states") {
            let list = match cs {
                Value::Null => Vec::new(),
                Value::Array(a) => a.clone(),
                _ => return json!({"ok": false, "error": "Cycle values must be a list"}),
            };
            let ty = self.expected_type(name, Some(&stored));
            let mut clean = Vec::with_capacity(list.len());
            for st in &list {
                match validate_typed_value(ty, &json_to_text(st)) {
                    Ok(v) => clean.push(Value::String(v)),
                    Err(why) => {
                        return json!({"ok": false, "error": format!("Cycle value \"{}\" for {name} {}", json_to_text(st), why.0)})
                    }
                }
            }
            states = Some(clean);
        }
        {
            let mut st = self.inner.state.lock();
            let Some(f) = st.flags.iter_mut().find(|f| f.name == name) else { return not_found(name) };
            if let Some(u) = unapply {
                f.unapply_bind = u;
            }
            if let Some(s) = states {
                f.cycle_states = s;
            }
        }
        self.save_flags();
        json!({"ok": true})
    }

    pub fn get_supported_bind_keys(&self) -> Vec<String> {
        fs_core::hotkey::supported_bind_codes()
    }

    /// Add parsed import entries; existing names are skipped.
    fn import_entries(&self, entries: &[Value]) -> (usize, usize) {
        let (mut added, mut skipped) = (0, 0);
        let mut st = self.inner.state.lock();
        for item in entries {
            let Some(name) = item.get("name").and_then(Value::as_str).map(strip_bogus_dflag_prefix) else { continue };
            let Some(val) = item.get("value").filter(|v| !v.is_null()).map(json_to_text) else { continue };
            if name.is_empty() {
                continue;
            }
            if st.flags.iter().any(|f| f.name == name) {
                skipped += 1;
                continue;
            }
            let ty = item
                .get("type")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| infer_type_from_name(name).unwrap_or_else(|| infer_type(&val)).as_str().into());
            let mut f = UserFlag::new(name, val, ty);
            f.enabled = item.get("enabled").is_none_or(fs_core::settings::truthy);
            f.original_value = Some(get_default_value(name).to_string());
            if let Some(b) = item.get("bind") {
                f.bind = json_to_text(b);
            }
            if let Some(b) = item.get("unapply_bind") {
                f.unapply_bind = json_to_text(b);
            }
            if let Some(Value::Array(c)) = item.get("cycle_states") {
                f.cycle_states = c.clone();
            }
            st.flags.push(f);
            added += 1;
        }
        fs_core::flags::heal_names(&mut st.flags);
        (added, skipped)
    }

    pub fn import_flags_text(&self, text: &str, source: Option<&str>) -> Value {
        let entries = match payload::parse(text, source, false) {
            Ok((_, e)) => e,
            Err(e) => {
                self.console().error(format!("[-] Import error: {e}"));
                let msg = match source {
                    Some(s) => format!("Could not read {s}: {e}"),
                    None => e.to_string(),
                };
                return json!({"ok": false, "error": msg});
            }
        };
        self.snapshot("Before import");
        let (added, skipped) = self.import_entries(&entries);
        self.console().ok(format!("[+] Imported {added} flags ({skipped} duplicates skipped)"));
        self.save_flags();
        if added > 0 && self.inner.state.lock().settings.auto_apply() {
            self.inject(false);
        }
        json!({"ok": true, "added": added, "skipped": skipped})
    }

    pub fn flags_export_json(&self) -> Option<String> {
        let st = self.inner.state.lock();
        if st.flags.is_empty() {
            return None;
        }
        let list: Vec<Value> = st.flags.iter().map(|f| f.to_portable(true)).collect();
        fs_core::fileio::to_json_text(&list, true).ok()
    }

    pub(crate) fn portable_flags(&self) -> Vec<Value> {
        self.inner.state.lock().flags.iter().map(|f| f.to_portable(true)).collect()
    }

    /// Editor: empty the Unavailable list. Flags with a new name aren't in it.
    pub fn remove_unavailable_flags(&self) -> Value {
        let names: Vec<String> = {
            let st = self.inner.state.lock();
            st.flags
                .iter()
                .filter(|f| f.status.as_deref() == Some("unavailable") && new_name(&st.flags, &st.known, f).is_none())
                .map(|f| f.name.clone())
                .collect()
        };
        if names.is_empty() {
            return json!({"ok": true, "removed": 0});
        }
        self.remove_flags(&names)
    }

    pub fn browser_query(
        &self,
        search: &str,
        offset: usize,
        limit: usize,
        added_only: bool,
        hide_server_only: bool,
    ) -> Value {
        let known = self.known();
        let (users, killswitch, how) = {
            let st = self.inner.state.lock();
            let m: std::collections::HashMap<String, UserFlag> =
                st.flags.iter().map(|f| (f.clean_name().to_string(), f.clone())).collect();
            let how = route::How {
                early_write: st.settings.bool("early_write", false),
                fps_unlock: st.settings.fps_unlocker_enabled(),
            };
            (m, st.settings.killswitch_active(), how)
        };
        let mut hits = known.search(search.trim());
        if added_only {
            hits.retain(|&i| users.contains_key(clean_flag_name(&known.names()[i])));
        }
        if hide_server_only {
            hits.retain(|&i| {
                let full = &known.names()[i];
                let clean = clean_flag_name(full);
                users.contains_key(clean) || !server_only(&known, full, clean)
            });
        }
        let limit = limit.clamp(1, 200);
        let (live, reader) = self.browser_live(killswitch);
        if let Some(r) = &reader {
            self.log_found(r.rewalk());
        }
        // The user's flags hold the user's values, not the server's.
        let settled = reader.as_ref().is_some_and(|r| self.server_context(r, users.keys().cloned()));
        let read = !known.is_bundled();
        let rows: Vec<Value> = hits
            .iter()
            .skip(offset)
            .take(limit)
            .map(|&i| {
                let full = &known.names()[i];
                let clean = clean_flag_name(full);
                let prefix = get_flag_prefix(full);
                let u = users.get(clean);
                let ty = infer_type_from_name(full)
                    .map(|t| t.as_str().to_string())
                    .or_else(|| u.map(|u| u.ty.clone()))
                    .unwrap_or_else(|| "unknown".into());
                let original = known.default_of(full);
                let current = reader.as_ref().zip(infer_type_from_name(full)).and_then(|(r, t)| r.read(full, t));
                let (server, server_src, server_seen) =
                    self.server_cell(reader.as_deref(), clean, current.as_deref(), settled);
                let base = server.as_deref().or(original);
                let changed = match (&current, base, infer_type_from_name(full)) {
                    (Some(c), Some(o), Some(t)) => fs_core::live::should_write(Some(o), c, t),
                    _ => false,
                };
                let held = [original, server.as_deref(), current.as_deref()];
                let back = |to: &str| u.and_then(|u| self.reset_value(u, &known, to, true)).map(|b| b.0);
                json!({
                    "name": full, "prefix": prefix, "bare": clean, "type": ty,
                    "log": prefix.ends_with("Log"),
                    "original": original,
                    "runtime": server_only(&known, full, clean),
                    "server": server, "server_src": server_src, "server_seen": server_seen,
                    "current": current, "changed": changed,
                    "reset_server": back("server"), "reset_original": back("original"),
                    "added": u.is_some(),
                    "user_name": u.map(|u| &u.name),
                    "value": u.map(|u| &u.value),
                    "enabled": u.is_some_and(|u| u.enabled),
                    "status": u.and_then(|u| u.status.clone()),
                    "allowlisted": fs_core::allowlist::is_allowlisted(full),
                    "route": read.then(|| route::route(&known, full, u.map(|u| u.value.as_str()), &held, &how)),
                    "text": read && route::text_note(&known, full),
                })
            })
            .collect();
        self.server_flush(false);
        let coverage = read.then(|| self.coverage(&known, &users, &how));
        json!({"total": hits.len(), "rows": rows, "all": known.len(), "coverage": coverage, "live": live})
    }

    /// The Browser's coverage line: routes over every flag of the read, and
    /// over the user's flags that are on.
    fn coverage(
        &self,
        known: &Arc<KnownFlags>,
        users: &std::collections::HashMap<String, UserFlag>,
        how: &route::How,
    ) -> Value {
        let (servers, version) = self.server_values();
        let key = (Arc::as_ptr(known) as usize, how.early_write, how.fps_unlock, version);
        let cached = self.inner.server.lock().cover.as_ref().filter(|(k, _)| *k == key).map(|(_, v)| v.clone());
        let mut out = cached.unwrap_or_else(|| {
            let v = route::coverage(known, &servers, how);
            self.inner.server.lock().cover = Some((key, v.clone()));
            v
        });
        let mut mine: serde_json::Map<String, Value> =
            route::ROUTES.iter().map(|r| (r.to_string(), json!(0))).collect();
        for f in users.values().filter(|f| f.enabled) {
            let clean = f.clean_name();
            let held = [route::original(known, clean), servers.get(clean).map(String::as_str)];
            let r = route::route(known, &f.name, Some(&f.value), &held, how);
            mine[r] = json!(mine[r].as_u64().unwrap_or(0) + 1);
        }
        out["mine"] = Value::Object(mine);
        out["early_write"] = json!(how.early_write);
        out
    }

    pub fn browser_set(&self, name: &str, value: &str) -> Value {
        let value = value.trim();
        if value.is_empty() {
            return json!({"ok": false, "error": "Enter a value first."});
        }
        let clean = clean_flag_name(name).to_string();
        let existing = self.inner.state.lock().flags.iter().find(|f| f.clean_name() == clean).map(|f| f.name.clone());
        let target = existing.clone().unwrap_or_else(|| strip_bogus_dflag_prefix(name).to_string());
        let res = if existing.is_some() { self.update_flag(&target, value) } else { self.add_flag(&target, value) };
        if res["ok"] != true {
            return res;
        }
        let changed = {
            let mut st = self.inner.state.lock();
            st.flags.iter_mut().find(|f| f.name == target && !f.enabled).map(|f| f.enabled = true).is_some()
        };
        if changed {
            self.save_flags();
        }
        let (auto, paused) = {
            let st = self.inner.state.lock();
            (st.settings.auto_apply(), st.settings.killswitch_active())
        };
        let live = if auto {
            json!({"ok": true, "reason": "auto_apply"})
        } else if paused {
            json!({"ok": false, "reason": "paused"})
        } else {
            self.apply_one_live(&target)
        };
        if live["reason"] == "written" {
            let how = if live["verified"] == true { "live, verified" } else { "live" };
            self.console().ok(format!("[+] Browser: {target} = {value} ({how})"));
        }
        let known = self.known();
        let allowlisted = self
            .inner
            .state
            .lock()
            .flags
            .iter()
            .find(|f| f.name == target)
            .is_some_and(|f| fs_core::clientapp::is_json_allowlisted(f, &known));
        json!({"ok": true, "name": target, "live": live, "allowlisted": allowlisted})
    }

    pub fn get_history(&self) -> Vec<Value> {
        history::list(&self.inner.paths.history())
    }

    pub fn clear_history(&self) -> bool {
        history::clear(&self.inner.paths.history()).is_ok()
    }

    pub fn restore_history(&self, key: &str) -> Value {
        let Some(snap) = history::find(&self.inner.paths.history(), key) else {
            return json!({"ok": false, "undo_id": null, "error": "Snapshot not found"});
        };
        let action = snap.get("action").and_then(Value::as_str).unwrap_or("snapshot").to_string();
        let undo = self.snapshot(&format!("Before restoring \"{action}\""));
        self.change_list(None, |list| *list = history::flags_of(&snap));
        self.console().ok(format!("[+] Restored history snapshot: {action}"));
        self.commit();
        self.emit(UiEvent::Refresh);
        json!({"ok": true, "undo_id": undo})
    }
}

pub(crate) struct TakenOut {
    undo: Option<String>,
    removed: usize,
    /// The flags put back in the running game, and to what.
    pub(crate) back: Vec<(String, Back)>,
}

/// The flag's name in this Roblox version when Roblox renamed it, unless the
/// user has that one too or their value doesn't fit it.
fn new_name(flags: &[UserFlag], known: &KnownFlags, f: &UserFlag) -> Option<Renamed> {
    let r = known.renamed(&f.name)?;
    let clean = clean_flag_name(&r.name);
    let taken = flags.iter().any(|o| o.clean_name() == clean);
    (!taken && validate_typed_value(known.type_of(&r.name), &f.value).is_ok()).then_some(r)
}

/// No built-in value: Roblox only gets it from the server.
fn server_only(known: &KnownFlags, full: &str, clean: &str) -> bool {
    known.default_of(full).is_none() && known.kind_of(clean) == Some(fs_core::known::Kind::Text)
}
