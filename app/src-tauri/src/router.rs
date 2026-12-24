//! `studioBridge.api.<method>(...args)` from the UI arrives here as
//! `invoke("api", {method, args})`. Args are positional.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use fs_service::Studio;
use serde_json::{json, Value};
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use crate::{autolaunch, fix, update, window};

struct Args<'a>(&'a [Value]);

impl Args<'_> {
    fn get(&self, i: usize) -> &Value {
        self.0.get(i).unwrap_or(&Value::Null)
    }
    fn str(&self, i: usize) -> String {
        fs_core::flags::json_to_text(self.get(i))
    }
    fn opt_str(&self, i: usize) -> Option<String> {
        match self.get(i) {
            Value::Null => None,
            v => Some(fs_core::flags::json_to_text(v)),
        }
    }
    fn bool(&self, i: usize) -> bool {
        fs_core::settings::truthy(self.get(i))
    }
    fn f64(&self, i: usize, d: f64) -> f64 {
        let v = self.get(i);
        v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()).unwrap_or(d)
    }
    fn i64(&self, i: usize, d: i64) -> i64 {
        self.f64(i, d as f64) as i64
    }
    fn strings(&self, i: usize) -> Vec<String> {
        self.get(i)
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default()
    }
}

const MAX_IMPORT_BYTES: u64 = 50 * 1024 * 1024;

fn unknown_method(studio: &Studio, method: &str) -> Value {
    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let first = SEEN.get_or_init(Default::default).lock().map(|mut s| s.insert(method.to_string())).unwrap_or(false);
    let msg = format!("{method} isn't available");
    if first {
        studio.console().warn(format!("[!] {msg}"));
    }
    json!({"ok": false, "state": "error", "error": msg, "message": msg, "unknown_method": true})
}

fn pick_text_file(app: &AppHandle) -> Result<Option<(String, String)>, String> {
    let Some(path) = app
        .dialog()
        .file()
        .add_filter("Preset Files", &["json", "txt"])
        .add_filter("All Files", &["*"])
        .blocking_pick_file()
    else {
        return Ok(None);
    };
    let path = path.into_path().map_err(|e| e.to_string())?;
    if path.metadata().map(|m| m.len()).unwrap_or(0) > MAX_IMPORT_BYTES {
        return Err("File is too large to import (over 50 MB).".into());
    }
    let text = fs_core::fileio::read_text_lossy(&path).map_err(|e| e.to_string())?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Some((text, name)))
}

fn save_text_file(app: &AppHandle, default_name: &str, ext: &str, text: &str) -> Result<Option<String>, String> {
    let label = if ext == "json" { "JSON Files" } else { "Text Files" };
    let Some(path) = app.dialog().file().set_file_name(default_name).add_filter(label, &[ext]).blocking_save_file()
    else {
        return Ok(None);
    };
    let path = path.into_path().map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    Ok(Some(path.display().to_string()))
}

fn open_folder(app: &AppHandle, studio: &Studio, dir: std::path::PathBuf, reveal: Option<std::path::PathBuf>) -> Value {
    let _ = std::fs::create_dir_all(&dir);
    let res = match reveal.filter(|p| p.exists()) {
        Some(file) => app.opener().reveal_item_in_dir(file),
        None => app.opener().open_path(dir.display().to_string(), None::<&str>),
    };
    match res {
        Ok(()) => json!({"ok": true}),
        Err(e) => {
            studio.console().error(format!("[!] Failed to open folder: {e}"));
            json!({"ok": false, "error": e.to_string()})
        }
    }
}

pub fn dispatch(app: &AppHandle, studio: &Studio, method: &str, args: &[Value]) -> Value {
    let a = Args(args);
    match method {
        // Status, logs
        "get_status" => {
            let mut m = studio.status();
            m.insert("maximized".into(), json!(window::is_maximized(app)));
            Value::Object(m)
        }
        "get_loading_status" => studio.get_loading_status(),
        "get_logs" => studio.get_logs(a.i64(0, 0).max(0) as u64, a.i64(1, 0).max(0) as u64),
        "ui_log" => json!(studio.ui_log(&a.str(0), &a.opt_str(1).unwrap_or_else(|| "info".into()))),
        "get_content_filter" => json!(false),

        // Settings
        "get_settings" => studio.get_settings(),
        "save_setting" => json!(studio.save_setting(&a.str(0), a.get(1))),
        "set_auto_apply" => {
            studio.set_auto_apply(a.bool(0));
            Value::Null
        }
        "set_auto_clear_json" => {
            studio.set_bool_setting("auto_clear_json", a.bool(0), "Auto-clear ClientAppSettings");
            Value::Null
        }
        "set_close_to_tray" => {
            studio.set_bool_setting("close_to_tray", a.bool(0), "Close to tray");
            Value::Null
        }
        "set_auto_update" => {
            studio.put_settings(&[("auto_update", json!(a.bool(0)))]);
            json!(a.bool(0))
        }
        "set_history_limit" => {
            studio.set_history_limit(a.i64(0, 20));
            Value::Null
        }
        "set_scheduled_apply_delay" => json!(studio.set_scheduled_apply_delay(a.i64(0, 0))),
        "set_enforcement_mode" => {
            studio.set_enforcement_mode(&a.str(0));
            Value::Null
        }
        "set_reset_target" => json!(studio.set_reset_target(&a.str(0))),
        "set_sort_mode" => {
            studio.set_sort_mode(&a.str(0));
            Value::Null
        }
        "set_theme" => {
            studio.set_theme(&a.str(0));
            Value::Null
        }
        "set_fps_cap" => json!(studio.set_fps_cap(a.f64(0, f64::NAN))),
        "set_fps_unlocker" => json!(studio.set_fps_unlocker(a.bool(0))),
        "set_fps_file" => json!(studio.set_fps_file(a.bool(0))),
        "save_ui_layout" => {
            studio.save_ui_layout(a.get(0));
            Value::Null
        }
        "reset_to_defaults" => {
            autolaunch::release(studio);
            let r = studio.reset_to_defaults();
            if r["ok"] == true {
                let app = app.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(600));
                    app.restart();
                });
            }
            r
        }
        "get_supported_bind_keys" => json!(studio.get_supported_bind_keys()),
        "set_hotkeys_inhibited" => {
            studio.set_hotkeys_inhibited(a.bool(0));
            Value::Null
        }

        // Flags
        "get_user_flags" => studio.get_user_flags(),
        "check_flags" => studio.check_flags(),
        "get_fflag_count" => json!(studio.get_fflag_count(&a.str(0))),
        "get_available_flags" => {
            studio.get_available_flags(&a.str(0), a.i64(1, 0).max(0) as usize, a.i64(2, 300).max(0) as usize)
        }
        "add_flag" => studio.add_flag(&a.str(0), &a.str(1)),
        "update_flag" => studio.update_flag(&a.str(0), &a.str(1)),
        "use_new_name" => studio.use_new_name(&a.str(0)),
        "update_flags_bulk" => studio.update_flags_bulk(&a.strings(0), &a.str(1)),
        "remove_flags" => studio.remove_flags(&a.strings(0)),
        "remove_unavailable_flags" => studio.remove_unavailable_flags(),
        "clear_all" => studio.clear_all(),
        "set_flags_enabled" => studio.set_flags_enabled(&a.strings(0), a.bool(1)),
        "toggle_flag_apply" => json!(studio.toggle_flag_apply(&a.str(0))),
        "reorder_flags" => {
            studio.reorder_flags(&a.strings(0));
            Value::Null
        }
        "set_flag_bind" => studio.set_flag_bind(&a.str(0), &a.opt_str(1).unwrap_or_default()),
        "set_advanced_bind" => studio.set_advanced_bind(&a.str(0), a.get(1)),
        "import_flags_from_text" => studio.import_flags_text(&a.str(0), None),
        "import_flags" => match pick_text_file(app) {
            Ok(None) => json!({"ok": false, "cancelled": true}),
            Ok(Some((text, name))) => studio.import_flags_text(&text, Some(&name)),
            Err(e) => json!({"ok": false, "error": e}),
        },
        "export_flags" => match studio.flags_export_json() {
            None => {
                studio.console().error("[-] No flags to export");
                json!(false)
            }
            Some(text) => match save_text_file(app, "flags.json", "json", &text) {
                Ok(Some(p)) => {
                    studio.console().ok(format!("[+] Exported flags to {p}"));
                    json!(true)
                }
                Ok(None) => json!(false),
                Err(e) => {
                    studio.console().error(format!("[-] Export error: {e}"));
                    json!(false)
                }
            },
        },

        // Apply, flags on/off
        "inject_user" => studio.inject_user(),
        "disable_all_flags" => studio.disable_all_flags(),
        "restore_flags" => studio.restore_flags(),
        "get_killswitch_state" => studio.get_killswitch_state(),
        "set_killswitch_bind" => studio.set_killswitch_bind(&a.opt_str(0).unwrap_or_default()),

        // History
        "get_history" => json!(studio.get_history()),
        "clear_history" => json!(studio.clear_history()),
        "restore_history" => studio.restore_history(&a.str(0)),

        // Presets
        "get_presets" => studio.get_presets(),
        "apply_preset" => studio.apply_preset(&a.str(0)),
        "update_preset" => json!(studio.update_preset(&a.str(0), a.opt_str(1).as_deref(), a.opt_str(2).as_deref())),
        "update_preset_flags" => {
            json!(studio.update_preset_flags(&a.str(0), a.get(1).as_array().cloned().unwrap_or_default()))
        }
        "update_preset_from_config" => studio.update_preset_from_config(&a.str(0)),
        "import_preset_from_config" => studio.import_preset_from_config(&a.str(0), a.opt_str(1).as_deref()),
        "delete_preset" => json!(studio.delete_preset(&a.str(0))),
        "reorder_presets" => json!(studio.reorder_presets(&a.strings(0))),
        "merge_preset_analyze" => studio.merge_preset_analyze(&a.str(0)),
        "merge_preset_apply" => studio.merge_preset_apply(&a.str(0), a.get(1)),
        "export_preset" => {
            json!(studio.export_preset(&a.str(0), &a.opt_str(1).unwrap_or_else(|| "json-with-binds".into())))
        }
        "export_preset_to_file" => {
            let fmt = a.opt_str(1).unwrap_or_else(|| "json-with-binds".into());
            match studio.export_preset_file(&a.str(0), &fmt) {
                Err(e) => json!({"ok": false, "error": e}),
                Ok((text, suggested)) => {
                    let name = a.opt_str(2).unwrap_or(suggested);
                    let ext = if fmt.starts_with("json") { "json" } else { "txt" };
                    match save_text_file(app, &name, ext, &text) {
                        Ok(Some(p)) => {
                            studio.console().ok(format!("[+] Exported preset as {fmt} to {p}"));
                            json!({"ok": true, "path": p})
                        }
                        Ok(None) => json!({"ok": false, "error": "cancelled"}),
                        Err(e) => json!({"ok": false, "error": e}),
                    }
                }
            }
        }
        "import_preset_clipboard" => match studio.import_preset_text(&a.str(0), Some("Imported Preset"), true) {
            Ok(p) => json!([true, p]),
            Err(e) => json!([false, e]),
        },
        "import_preset_from_file" => match pick_text_file(app) {
            Ok(None) => json!({"ok": false, "error": "Cancelled"}),
            Ok(Some((text, name))) => match studio.import_preset_text(&text, Some(&name), false) {
                Ok(p) => json!({"ok": true, "preset": p}),
                Err(e) => json!({"ok": false, "error": e}),
            },
            Err(e) => json!({"ok": false, "error": e}),
        },

        // Browser tab
        "browser_query" => studio.browser_query(
            &a.str(0),
            a.i64(1, 0).max(0) as usize,
            a.i64(2, 60).max(1) as usize,
            a.bool(3),
            a.bool(4),
        ),
        "browser_set" => studio.browser_set(&a.str(0), &a.str(1)),
        "browser_reset" => studio.browser_reset(&a.str(0), a.opt_str(1).as_deref()),
        "revert_flag_to_original" => studio.revert_flag_to_original(&a.str(0), a.opt_str(1).as_deref()),

        // Folders, links
        "open_url" => {
            let url = a.str(0);
            if url.starts_with("https://") || url.starts_with("http://") {
                let _ = app.opener().open_url(&url, None::<&str>);
                studio.console().info(format!("[*] Opening URL: {url}"));
            }
            Value::Null
        }
        "open_logs_folder" => open_folder(app, studio, studio.paths().logs_dir(), None),
        "open_presets_folder" => {
            open_folder(app, studio, studio.paths().root().to_path_buf(), Some(studio.paths().presets()))
        }

        // Window
        "minimize_window" => {
            window::minimize(app);
            Value::Null
        }
        "toggle_maximize" => json!(window::toggle_maximize(app)),
        "get_window_rect" => window::get_rect(app),
        "set_window_rect" => {
            window::set_rect(
                app,
                a.i64(0, 0) as i32,
                a.i64(1, 0) as i32,
                a.i64(2, 800).max(1) as u32,
                a.i64(3, 600).max(1) as u32,
            );
            Value::Null
        }
        "close_window" => {
            if !window::hide_to_tray(app, studio) {
                window::quit(app, studio);
            }
            Value::Null
        }
        "exit_app" => {
            window::quit(app, studio);
            Value::Null
        }

        // Updates, Roblox version
        "get_update_status" => update::status(studio),
        "check_updates_now" => update::check(studio),
        "install_update_now" => json!(update::start_install(app, studio)),
        "start_roblox_fix" => fix::start_fix(studio),

        "launch_and_apply" => studio.launch_and_apply(),
        "reapply_flags" => studio.reapply_flags(),
        "set_auto_launch" => autolaunch::set(studio, a.bool(0)),
        _ => unknown_method(studio, method),
    }
}
