//! App settings (`settings.json`).
//!
//! Stored as an ordered JSON object, not a struct, on purpose: the file can
//! hold keys this version does not know, and a typed struct would drop them on
//! the first save. Typed access goes through the getters.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::fileio::{self, Expect, ReadOutcome, WriteOpts};
use crate::CoreResult;

/// Defaults, in the file's key order. `ads_enabled` and
/// `extended_telemetry` are inert here; they stay so the file round-trips.
pub fn defaults() -> Map<String, Value> {
    let v = json!({
        "auto_apply": true,
        "window_width": 800,
        "window_height": 600,
        "window_maximized": false,
        "sidebar_width": 270,
        "layout_version": 3,
        "console_height": 180,
        "sidebar_collapsed": false,
        "watchdog_interval": 5.0,
        "enforce_all_flags": true,
        "enforcement_mode": "turbo",
        "sort_mode": "custom",
        "auto_update": false,
        "auto_clear_json": true,
        "history_limit": 20,
        "extended_telemetry": true,
        "ads_enabled": true,
        "scheduled_apply_delay": 0,
        "roblox_fix_mode": "launch_only",
        "auto_launch_enabled": false,
        "apply_sound_enabled": false,
        "tooltips_enabled": false,
        "risk_notice_accepted": false,
        "apply_sound_volume": 100,
        "fps_unlocker_enabled": true,
        "fps_cap": 9999,
        "fps_live": false,
        "fps_background": false,
        "fps_background_cap": 30,
        "close_to_tray": false,
        "hotkeys_focus_only": true,
        "console_collapsed": false,
        "wait_for_server_settings": true,
        "early_write": false,
        "shortcuts": {}
    });
    match v {
        Value::Object(m) => m,
        _ => unreachable!("defaults literal is an object"),
    }
}

/// One-time layout migrations (v1 → v2 → v3).
pub fn migrate_layout(s: &mut Map<String, Value>) {
    let v = s.get("layout_version").and_then(Value::as_i64).unwrap_or(1);
    if v >= 3 {
        return;
    }
    if v < 2 && s.get("sidebar_width").and_then(Value::as_i64) == Some(240) {
        s.insert("sidebar_width".into(), json!(270));
    }
    s.insert("window_width".into(), json!(800));
    s.insert("window_height".into(), json!(600));
    s.insert("window_maximized".into(), json!(false));
    s.insert("apply_sound_enabled".into(), json!(false));
    s.insert("layout_version".into(), json!(3));
}

/// The settings document plus where it lives.
#[derive(Debug, Clone)]
pub struct Settings {
    path: PathBuf,
    map: Map<String, Value>,
}

impl Settings {
    /// Defaults merged with the file (a damaged file falls back to its backup,
    /// then to defaults), then migrated.
    pub fn load(path: &Path) -> Self {
        let mut map = defaults();
        if let Some(Value::Object(loaded)) = fileio::read_json(path, Expect::Object).into_value() {
            let mut loaded = loaded;
            migrate_layout(&mut loaded);
            for (k, v) in loaded {
                map.insert(k, v);
            }
        }
        Self { path: path.to_path_buf(), map }
    }

    /// Whether the file is missing (first run).
    pub fn is_first_run(path: &Path) -> bool {
        matches!(fileio::read_json(path, Expect::Object), ReadOutcome::Missing)
    }

    pub fn save(&self) -> CoreResult<()> {
        fileio::atomic_write_json(&self.path, &self.map, true, WriteOpts { backup: true, ..Default::default() })
    }

    pub fn as_map(&self) -> &Map<String, Value> {
        &self.map
    }
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.map.get(key)
    }
    pub fn set(&mut self, key: &str, value: impl Into<Value>) {
        self.map.insert(key.to_string(), value.into());
    }
    pub fn remove(&mut self, key: &str) {
        self.map.shift_remove(key);
    }

    /// Truthiness of a stored value (`0`, `""`, `null` are false).
    pub fn bool(&self, key: &str, default: bool) -> bool {
        match self.map.get(key) {
            None => default,
            Some(v) => truthy(v),
        }
    }
    pub fn i64(&self, key: &str, default: i64) -> i64 {
        self.map
            .get(key)
            .and_then(|v| {
                v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)).or_else(|| v.as_str()?.trim().parse().ok())
            })
            .unwrap_or(default)
    }
    pub fn str(&self, key: &str, default: &str) -> String {
        self.map.get(key).and_then(Value::as_str).unwrap_or(default).to_string()
    }

    pub fn history_limit(&self) -> i64 {
        self.i64("history_limit", 20)
    }
    pub fn auto_apply(&self) -> bool {
        self.bool("auto_apply", false)
    }
    pub fn killswitch_active(&self) -> bool {
        self.bool("killswitch_active", false)
    }
    /// The FPS cap is set in the running game.
    pub fn fps_live(&self) -> bool {
        self.bool("fps_live", false)
    }
    /// The FPS cap is set in Roblox's settings file.
    pub fn fps_file(&self) -> bool {
        self.bool("fps_unlocker_enabled", true)
    }
    /// Either way the cap is set, FPS flags are left out.
    pub fn fps_unlocker_enabled(&self) -> bool {
        self.fps_live() || self.fps_file()
    }
    /// The frame rate while another window is in front, when that is limited.
    pub fn fps_background(&self) -> Option<i64> {
        self.bool("fps_background", false).then(|| self.i64("fps_background_cap", 30).clamp(5, 60))
    }
    pub fn reset_target(&self) -> &'static str {
        if self.str("reset_target", "server") == "original" {
            "original"
        } else {
            "server"
        }
    }
    pub fn shortcuts(&self) -> Map<String, Value> {
        self.map.get("shortcuts").and_then(|v| clean_shortcuts(v).ok()).unwrap_or_default()
    }
}

/// Truthiness of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// In-app actions whose keyboard shortcut a user may rebind.
pub const SHORTCUT_ACTIONS: &[&str] = &["search", "apply", "select_all", "remove", "edit_value"];

/// Keep only known actions with a well-formed bind (`Ctrl+Shift+Alt+<code>`,
/// or empty to turn a shortcut off).
pub fn clean_shortcuts(value: &Value) -> Result<Map<String, Value>, String> {
    use std::sync::OnceLock;
    static RX: OnceLock<regex::Regex> = OnceLock::new();
    let rx =
        RX.get_or_init(|| regex::Regex::new(r"^(Ctrl\+)?(Shift\+)?(Alt\+)?[A-Za-z0-9]{1,24}$").expect("static regex"));
    let obj = value.as_object().ok_or("shortcuts must be an object")?;
    let mut out = Map::new();
    for action in SHORTCUT_ACTIONS {
        let Some(bind) = obj.get(*action) else { continue };
        if bind.is_null() {
            continue;
        }
        let bind = match bind {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        if !bind.is_empty() && !rx.is_match(&bind) {
            return Err(format!("bad shortcut for {action}"));
        }
        out.insert((*action).to_string(), Value::String(bind));
    }
    Ok(out)
}

/// The allowlist behind `save_setting`: the UI may write only these keys, and
/// each value is coerced at this boundary. `None` = unknown key or bad value.
pub fn validate_ui_setting(key: &str, value: &Value) -> Option<Value> {
    match key {
        "apply_sound_enabled"
        | "hotkeys_focus_only"
        | "tooltips_enabled"
        | "risk_notice_accepted"
        | "console_collapsed"
        | "wait_for_server_settings"
        | "fps_background"
        | "early_write" => Some(Value::Bool(truthy(value))),
        "apply_sound_volume" | "fps_background_cap" => {
            let n = value
                .as_i64()
                .or_else(|| value.as_f64().map(|f| f as i64))
                .or_else(|| value.as_str()?.trim().parse().ok())?;
            let (lo, hi) = if key == "apply_sound_volume" { (0, 100) } else { (5, 60) };
            Some(json!(n.clamp(lo, hi)))
        }
        "shortcuts" => clean_shortcuts(value).ok().map(Value::Object),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_run_gets_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        assert!(Settings::is_first_run(&p));
        let s = Settings::load(&p);
        assert_eq!(s.i64("window_width", 0), 800);
        assert!(!s.bool("tooltips_enabled", true));
        assert!(!s.bool("risk_notice_accepted", true));
        assert_eq!(s.as_map().keys().next().map(String::as_str), Some("auto_apply"));
    }

    #[test]
    fn unknown_keys_survive_a_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"layout_version":3,"_integrity":"abc","killswitch_prev_enabled":["A"]}"#).unwrap();
        let mut s = Settings::load(&p);
        s.set("auto_apply", false);
        s.save().unwrap();
        let again = Settings::load(&p);
        assert_eq!(again.get("_integrity"), Some(&json!("abc")));
        assert_eq!(again.get("killswitch_prev_enabled"), Some(&json!(["A"])));
        assert!(!again.auto_apply());
    }

    #[test]
    fn migrates_old_layouts_once() {
        let mut s = json!({"window_width": 1380, "window_height": 780, "sidebar_width": 240,
                           "window_maximized": true, "apply_sound_enabled": true})
        .as_object()
        .cloned()
        .unwrap();
        migrate_layout(&mut s);
        assert_eq!(s["window_width"], 800);
        assert_eq!(s["sidebar_width"], 270);
        assert_eq!(s["window_maximized"], false);
        assert_eq!(s["apply_sound_enabled"], false);
        assert_eq!(s["layout_version"], 3);

        let mut user = json!({"layout_version": 3, "window_width": 1000}).as_object().cloned().unwrap();
        migrate_layout(&mut user);
        assert_eq!(user["window_width"], 1000);
    }

    #[test]
    fn ui_setting_allowlist() {
        assert_eq!(validate_ui_setting("tooltips_enabled", &json!(1)), Some(json!(true)));
        assert_eq!(validate_ui_setting("apply_sound_volume", &json!(250)), Some(json!(100)));
        assert_eq!(validate_ui_setting("fps_background_cap", &json!(1)), Some(json!(5)));
        assert_eq!(validate_ui_setting("apply_sound_volume", &json!("x")), None);
        assert_eq!(validate_ui_setting("auto_apply", &json!(true)), None);
        assert_eq!(
            validate_ui_setting("shortcuts", &json!({"apply": "Ctrl+KeyS", "bogus": "x", "search": ""})),
            Some(json!({"search": "", "apply": "Ctrl+KeyS"}))
        );
        assert_eq!(validate_ui_setting("shortcuts", &json!({"apply": "Ctrl+Key S"})), None);
    }
}
