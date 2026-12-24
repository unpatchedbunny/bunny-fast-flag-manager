use fs_core::fps::{clamp_cap, UNLOCK_FPS_VALUE};
use fs_core::settings::{validate_ui_setting, Settings};
use serde_json::{json, Value};

use crate::{Studio, UiEvent};

pub(crate) fn fps_cap(s: &Settings) -> i64 {
    s.get("fps_cap")
        .and_then(|v| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()))
        .and_then(clamp_cap)
        .unwrap_or(UNLOCK_FPS_VALUE)
}

fn on_off(b: bool) -> &'static str {
    if b {
        "ON"
    } else {
        "OFF"
    }
}

const KEEP_RESET_BACKUPS: usize = 5;

impl Studio {
    pub fn get_settings(&self) -> Value {
        let st = self.inner.state.lock();
        let s = &st.settings;
        json!({
            "auto_apply": s.bool("auto_apply", false),
            "theme": s.str("theme", "dark"),
            "close_to_tray": s.bool("close_to_tray", false),
            "history_limit": s.history_limit(),
            "enforcement_mode": s.str("enforcement_mode", "turbo"),
            "sidebar_width": s.i64("sidebar_width", 270),
            "console_height": s.i64("console_height", 180),
            "sidebar_collapsed": s.bool("sidebar_collapsed", false),
            "sort_mode": s.str("sort_mode", "custom"),
            "promo_dismissed": s.bool("promo_dismissed", false),
            "extended_telemetry": s.bool("extended_telemetry", true),
            "scheduled_apply_delay": s.i64("scheduled_apply_delay", 0),
            "apply_sound_enabled": s.bool("apply_sound_enabled", false),
            "apply_sound_volume": s.i64("apply_sound_volume", 100),
            "fps_cap": fps_cap(s),
            "fps_live": s.fps_live(),
            "fps_file": s.fps_file(),
            "fps_background": s.fps_background().is_some(),
            "fps_background_cap": s.i64("fps_background_cap", 30),
            "auto_update": s.bool("auto_update", false),
            "auto_launch_enabled": s.bool("auto_launch_enabled", false),
            "reset_target": s.reset_target(),
            "auto_clear_json": s.bool("auto_clear_json", true),
            "console_collapsed": s.bool("console_collapsed", false),
            "hotkeys_focus_only": s.bool("hotkeys_focus_only", true),
            "tooltips_enabled": s.bool("tooltips_enabled", false),
            "risk_notice_accepted": s.bool("risk_notice_accepted", false),
            "wait_for_server_settings": s.bool("wait_for_server_settings", true),
            "early_write": s.bool("early_write", false),
            "shortcuts": s.shortcuts(),
        })
    }

    /// Raw setting for the window layer (size, maximized).
    pub fn setting(&self, key: &str) -> Option<Value> {
        self.inner.state.lock().settings.get(key).cloned()
    }

    /// Set keys and save; returns nothing so callers can log their own line.
    pub fn put_settings(&self, pairs: &[(&str, Value)]) {
        let mut st = self.inner.state.lock();
        for (k, v) in pairs {
            st.settings.set(k, v.clone());
        }
        self.save_settings(&st.settings);
    }

    pub fn save_setting(&self, key: &str, value: &Value) -> bool {
        let Some(v) = validate_ui_setting(key, value) else { return false };
        let msg = match key {
            "hotkeys_focus_only" => Some(format!("[+] Hotkeys only while Roblox is focused: {}", on_off(v == true))),
            "wait_for_server_settings" => {
                Some(format!("[+] Wait for Roblox's server settings before applying: {}", on_off(v == true)))
            }
            "fps_background" => Some(format!("[+] Lower FPS in the background: {}", on_off(v == true))),
            "fps_background_cap" => Some(format!("[+] FPS in the background: {v}")),
            _ => None,
        };
        let mut st = self.inner.state.lock();
        st.settings.set(key, v);
        let ok = st.settings.save().is_ok();
        drop(st);
        if let Some(m) = msg {
            self.console().ok(m);
        }
        if key.starts_with("fps_") {
            self.fps_changed();
        }
        ok
    }

    pub fn set_bool_setting(&self, key: &str, value: bool, label: &str) {
        self.put_settings(&[(key, json!(value))]);
        self.console().ok(format!("[+] {label}: {}", on_off(value)));
    }

    pub fn set_auto_apply(&self, value: bool) {
        self.set_bool_setting("auto_apply", value, "Auto Apply");
        if value && self.inner.roblox.running_pid().is_some() {
            self.inject(false);
        }
        let clear = self.inner.state.lock().settings.bool("auto_clear_json", true);
        if !value && clear && self.inner.roblox.running_pid().is_none() {
            self.clear_clientapp_json();
        }
    }

    pub fn set_history_limit(&self, value: i64) {
        self.put_settings(&[("history_limit", json!(value))]);
        let shown = if value <= 0 { "Off".to_string() } else { value.to_string() };
        self.console().ok(format!("[+] History limit set to: {shown}"));
    }

    pub fn set_scheduled_apply_delay(&self, seconds: i64) -> i64 {
        let v = seconds.clamp(0, 60);
        self.put_settings(&[("scheduled_apply_delay", json!(v))]);
        self.console().ok(if v > 0 {
            format!("[+] Scheduled Apply: {v}s delay after Roblox opens")
        } else {
            "[+] Scheduled Apply: off (instant)".into()
        });
        v
    }

    pub fn set_enforcement_mode(&self, value: &str) {
        let mode = if value == "turbo" { "turbo" } else { "watchdog" };
        self.put_settings(&[("enforcement_mode", json!(mode))]);
        self.console().ok(format!(
            "[+] Flag enforcement: {}",
            if mode == "turbo" { "Turbo (instant)" } else { "Watchdog (efficient)" }
        ));
    }

    pub fn set_reset_target(&self, value: &str) -> &'static str {
        let t = if value == "original" { "original" } else { "server" };
        self.put_settings(&[("reset_target", json!(t))]);
        self.console()
            .ok(format!("[+] Reset flags to: {}", if t == "original" { "Original value" } else { "Server value" }));
        t
    }

    pub fn set_sort_mode(&self, mode: &str) {
        self.put_settings(&[("sort_mode", json!(mode))]);
        self.console().ok(format!("[+] Sort Mode: {mode}"));
    }

    pub fn set_theme(&self, theme: &str) {
        self.put_settings(&[("theme", json!(theme))]);
    }

    pub fn set_fps_cap(&self, value: f64) -> Option<i64> {
        let cap = clamp_cap(value)?;
        let when = {
            let mut st = self.inner.state.lock();
            st.settings.set("fps_cap", cap);
            self.save_settings(&st.settings);
            match (st.settings.fps_live(), st.settings.fps_file()) {
                (true, true) => "in the running game, and when Roblox starts",
                (true, false) => "in the running game",
                (false, true) => "applies when Roblox starts",
                (false, false) => "FPS Unlocker is off",
            }
        };
        self.fps_apply();
        self.console().log(format!("[*] FPS cap set to {} ({when})", crate::fps::shown(cap)), [150, 180, 150]);
        self.fps_changed();
        Some(cap)
    }

    fn set_fps_way(&self, key: &str, enabled: bool) -> i64 {
        let mut st = self.inner.state.lock();
        st.settings.set(key, enabled);
        self.save_settings(&st.settings);
        fps_cap(&st.settings)
    }

    /// The cap in the running game.
    pub fn set_fps_unlocker(&self, enabled: bool) -> bool {
        let cap = crate::fps::shown(self.set_fps_way("fps_live", enabled));
        let msg =
            if enabled { format!("{cap} while Roblox runs") } else { "Roblox's own frame rate comes back".into() };
        self.console().log(format!("[*] FPS Unlocker {} ({msg})", on_off(enabled)), [150, 180, 150]);
        self.fps_changed();
        self.emit(UiEvent::Refresh);
        enabled
    }

    /// The cap in Roblox's settings file.
    pub fn set_fps_file(&self, enabled: bool) -> bool {
        let cap = crate::fps::shown(self.set_fps_way("fps_unlocker_enabled", enabled));
        let msg = if enabled {
            self.fps_apply();
            format!("{cap} from the next Roblox start")
        } else {
            self.fps_restore();
            "Roblox's own setting comes back from the next Roblox start".into()
        };
        self.console()
            .log(format!("[*] FPS cap in Roblox's settings file {} ({msg})", on_off(enabled)), [150, 180, 150]);
        self.emit(UiEvent::Refresh);
        enabled
    }

    pub fn save_ui_layout(&self, layout: &Value) {
        let mut pairs = vec![
            ("sidebar_width", layout.get("sidebarWidth").cloned().unwrap_or(json!(270))),
            ("console_height", layout.get("consoleHeight").cloned().unwrap_or(json!(180))),
            ("sidebar_collapsed", layout.get("isSidebarCollapsed").cloned().unwrap_or(json!(false))),
        ];
        if let Some(c) = layout.get("isConsoleCollapsed") {
            pairs.push(("console_collapsed", json!(fs_core::settings::truthy(c))));
        }
        self.put_settings(&pairs);
    }

    /// Back the data folder up into `reset_backups/<time>/`, wipe it and
    /// reload defaults. Returns the backup folder.
    pub fn reset_to_defaults(&self) -> Value {
        self.console().info("[*] Reset to default: backing up and clearing Bunny Fast Flag Manager's data...");
        self.clear_clientapp_json();
        // Read now: the flags go back to these after their file is gone.
        self.inner.server.lock().get("");
        let root = self.inner.paths.root().to_path_buf();
        let backups = self.inner.paths.reset_backups();
        let dest = backups.join(chrono_stamp());
        let keep = ["reset_backups", "logs"];
        let res = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(&dest)?;
            for e in std::fs::read_dir(&root)?.flatten() {
                let name = e.file_name();
                if keep.iter().any(|k| name == *k) {
                    continue;
                }
                let p = e.path();
                if p.is_dir() {
                    copy_dir(&p, &dest.join(&name))?;
                    std::fs::remove_dir_all(&p)?;
                } else {
                    std::fs::copy(&p, dest.join(&name))?;
                    std::fs::remove_file(&p)?;
                }
            }
            prune_backups(&backups);
            Ok(())
        })();
        if let Err(e) = res {
            self.console().error(format!("[-] Reset failed: {e}"));
            return json!({"ok": false, "error": e.to_string()});
        }
        self.change_list(None, Vec::clear);
        {
            let mut st = self.inner.state.lock();
            st.settings = Settings::load(&self.inner.paths.settings());
            st.presets = fs_core::presets::Presets::load(&self.inner.paths.presets()).0;
            st.known = std::sync::Arc::new(fs_core::known::KnownFlags::default());
        }
        self.fps_leave();
        self.console().ok(format!("[+] Reset done. Backup: {}", dest.display()));
        self.emit(UiEvent::Refresh);
        json!({"ok": true, "backup_dir": backups.display().to_string()})
    }
}

fn chrono_stamp() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    format!("reset_{secs}")
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()))?;
        } else {
            std::fs::copy(&p, to.join(e.file_name()))?;
        }
    }
    Ok(())
}

fn prune_backups(dir: &std::path::Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut all: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    all.sort();
    let extra = all.len().saturating_sub(KEEP_RESET_BACKUPS);
    for p in all.into_iter().take(extra) {
        let _ = std::fs::remove_dir_all(p);
    }
}
