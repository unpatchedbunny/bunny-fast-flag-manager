use std::sync::Arc;
use std::time::Duration;

use fs_core::console::Console;
use fs_core::paths::AppPaths;
use parking_lot::Mutex;
use serde_json::{json, Map, Value};

use fs_core::names::FlagType;

use crate::{Live, LiveFlags, LiveWrite, RobloxPort, Studio, UiEvent};

#[derive(Default)]
struct FakeLive {
    mem: Mutex<std::collections::HashMap<String, String>>,
    game: Mutex<std::collections::HashSet<String>>,
    delay: Mutex<Option<f64>>,
    born: Mutex<Option<std::time::SystemTime>>,
    wrote: Mutex<std::collections::HashSet<String>>,
    /// Runs once, during the next read.
    on_read: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl LiveFlags for FakeLive {
    fn pid(&self) -> u32 {
        7
    }
    fn build(&self) -> &str {
        "version-x"
    }
    fn started(&self) -> Option<std::time::SystemTime> {
        *self.born.lock()
    }
    fn has(&self, name: &str) -> bool {
        self.mem.lock().contains_key(fs_core::names::clean_flag_name(name))
    }
    fn fits(&self, name: &str, ty: FlagType) -> bool {
        self.has(name) && ty != FlagType::String
    }
    fn read(&self, name: &str, _ty: FlagType) -> Option<String> {
        let hook = self.on_read.lock().take();
        if let Some(f) = hook {
            f();
        }
        self.mem.lock().get(fs_core::names::clean_flag_name(name)).cloned()
    }
    fn write(&self, name: &str, _ty: FlagType, value: &str) -> LiveWrite {
        let clean = fs_core::names::clean_flag_name(name);
        match self.mem.lock().get_mut(clean) {
            Some(v) => {
                *v = value.to_string();
                self.wrote.lock().insert(clean.to_string());
                LiveWrite::Done
            }
            None => LiveWrite::NoAddress,
        }
    }
    fn was_written(&self, name: &str) -> bool {
        self.wrote.lock().contains(fs_core::names::clean_flag_name(name))
    }
    fn game_flags(&self) -> std::collections::HashSet<String> {
        self.game.lock().clone()
    }
    fn frame_delay(&self) -> Option<f64> {
        *self.delay.lock()
    }
    fn set_frame_delay(&self, delay: f64) -> bool {
        self.delay.lock().replace(delay).is_some()
    }
}

#[derive(Default)]
struct FakeRoblox {
    written: Mutex<Vec<Map<String, Value>>>,
    cleared: Mutex<usize>,
    pid: Mutex<Option<u32>>,
    live: Arc<FakeLive>,
    keys: Mutex<std::collections::HashSet<u16>>,
    fg: Mutex<Option<u32>>,
    fps_file: Mutex<Option<i64>>,
    /// The running client can't be opened.
    shut: Mutex<bool>,
}

impl RobloxPort for FakeRoblox {
    fn apply_json(&self, flags: &Map<String, Value>) -> (bool, String) {
        self.written.lock().push(flags.clone());
        (true, "Synced flags to 1 Roblox version(s)".into())
    }
    fn clear_json(&self) -> (bool, String) {
        *self.cleared.lock() += 1;
        (true, "Cleared".into())
    }
    fn unlock_fps(&self, cap: i64) -> (bool, String) {
        let mut f = self.fps_file.lock();
        let changed = f.is_some() && *f != Some(cap);
        if changed {
            *f = Some(cap);
        }
        (changed, format!("cap {cap}"))
    }
    fn fps_file_cap(&self) -> Option<i64> {
        *self.fps_file.lock()
    }
    fn running_pid(&self) -> Option<u32> {
        *self.pid.lock()
    }
    fn version_string(&self) -> Option<String> {
        Some("version-x".into())
    }
    fn key_down(&self, vk: u16) -> bool {
        self.keys.lock().contains(&vk)
    }
    fn foreground_pid(&self) -> Option<u32> {
        *self.fg.lock()
    }
    fn live(&self, _wait: bool) -> Live {
        match *self.pid.lock() {
            Some(_) if *self.shut.lock() => Live::Unavailable("not read yet".into()),
            Some(_) => Live::Ready(self.live.clone()),
            None => Live::NotRunning,
        }
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    studio: Studio,
    roblox: Arc<FakeRoblox>,
    events: Arc<Mutex<Vec<UiEvent>>>,
}

fn rig(settings: Value) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("settings.json"), settings.to_string()).unwrap();
    let roblox = Arc::new(FakeRoblox::default());
    let events = Arc::new(Mutex::new(Vec::new()));
    let ev = events.clone();
    let studio = Studio::open(
        AppPaths::new(dir.path()),
        Arc::new(Console::new(None)),
        roblox.clone(),
        Box::new(move |e| ev.lock().push(e)),
    );
    Rig { _dir: dir, studio, roblox, events }
}

fn wait_for_apply(r: &Rig, n: usize) {
    for _ in 0..200 {
        if r.events.lock().iter().filter(|e| matches!(e, UiEvent::ApplyDone { .. })).count() >= n {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("apply did not finish");
}

fn press(r: &Rig, keys: &[u16]) -> bool {
    *r.roblox.keys.lock() = keys.iter().copied().collect();
    let fired = crate::hotkeys::tick_for_test(&r.studio);
    r.roblox.keys.lock().clear();
    crate::hotkeys::tick_for_test(&r.studio);
    fired
}

#[test]
fn add_validate_update_remove_with_undo() {
    let r = rig(json!({"auto_apply": false, "layout_version": 3}));
    let s = &r.studio;
    assert_eq!(s.add_flag("DFIntX", "abc")["ok"], false);
    assert_eq!(s.add_flag("DFIntX", "60")["ok"], true);
    assert_eq!(s.add_flag("FIntX", "1")["ok"], false, "same clean name");
    let flags = s.get_user_flags();
    assert_eq!(flags[0]["type"], "int");
    assert_eq!(flags[0]["display_name"], "X");

    let err = s.update_flag("DFIntX", "1.5")["error"].as_str().unwrap().to_string();
    assert!(err.contains("is an INT flag"), "{err}");
    assert_eq!(s.update_flag("DFIntX", "120")["ok"], true);

    let removed = s.remove_flags(&["DFIntX".into()]);
    assert_eq!(removed["removed"], 1);
    let undo = removed["undo_id"].as_str().unwrap();
    assert_eq!(s.restore_history(undo)["ok"], true);
    assert_eq!(s.get_user_flags()[0]["value"], "120");
    // Persisted to disk.
    let on_disk: Value = serde_json::from_str(&std::fs::read_to_string(s.paths().user_flags()).unwrap()).unwrap();
    assert_eq!(on_disk[0]["name"], "DFIntX");
}

#[test]
fn auto_apply_writes_clientappsettings() {
    let r = rig(json!({"auto_apply": true, "fps_unlocker_enabled": true}));
    r.studio.add_flag("FFlagDebugSkyGray", "true");
    wait_for_apply(&r, 1);
    let last = r.roblox.written.lock().last().cloned().unwrap();
    assert_eq!(Value::Object(last), json!({"FFlagDebugSkyGray": "True"}));
    assert_eq!(r.studio.get_user_flags()[0]["status"], "success");
}

#[test]
fn killswitch_round_trip() {
    let r = rig(json!({"auto_apply": false}));
    let s = &r.studio;
    s.add_flag("FFlagA", "true");
    s.add_flag("FFlagB", "true");
    s.toggle_flag_apply("FFlagB");
    s.disable_all_flags();
    assert_eq!(s.get_killswitch_state()["active"], true);
    assert!(s.get_user_flags().as_array().unwrap().iter().all(|f| f["enabled"] == false));
    s.restore_flags();
    let f = s.get_user_flags();
    assert_eq!(f[0]["enabled"], true);
    assert_eq!(f[1]["enabled"], false, "B was off before, stays off");
}

#[test]
fn presets_apply_and_merge() {
    let r = rig(json!({"auto_apply": false}));
    let s = &r.studio;
    s.add_flag("FIntA", "1");
    let p = s.import_preset_from_config("Mine", None);
    let id = p["preset"]["id"].as_str().unwrap().to_string();
    s.update_flag("FIntA", "2");
    s.add_flag("FIntB", "5");
    let a = s.merge_preset_analyze(&id);
    assert_eq!(a["conflicts"][0]["diff_fields"], json!(["value"]));
    assert_eq!(a["to_remove"], json!(["FIntB"]));
    let m = s.merge_preset_apply(&id, &json!({"FIntA": "preset"}));
    assert_eq!(m["replaced"], 1);
    assert_eq!(s.get_user_flags()[0]["value"], "1");
    assert_eq!(s.apply_preset(&id)["ok"], true);
    assert_eq!(s.get_user_flags().as_array().unwrap().len(), 1);
    assert!(*r.roblox.cleared.lock() >= 1, "auto apply off clears the old JSON");
    let (text, file) = s.export_preset_file(&id, "json-flags-only").unwrap();
    assert_eq!(file, "Mine_flags.json");
    assert!(text.contains("\"FIntA\": \"1\""));
}

#[test]
fn import_text_and_settings_allowlist() {
    let r = rig(json!({"auto_apply": false}));
    let s = &r.studio;
    let res = s.import_flags_text(r#"{"FFlagA": true, "DFIntB": 3}"#, None);
    assert_eq!(res["added"], 2);
    assert_eq!(s.import_flags_text(r#"{"FFlagA": true}"#, None)["skipped"], 1);
    assert!(s.save_setting("tooltips_enabled", &json!(true)));
    assert!(!s.save_setting("auto_apply", &json!(true)));
    assert_eq!(s.get_settings()["tooltips_enabled"], true);
    assert_eq!(s.set_fps_cap(10.0), Some(30));
}

#[test]
fn status_reports_roblox_changes_once() {
    let r = rig(json!({}));
    assert_eq!(r.studio.status()["needs_refresh"], false);
    *r.roblox.pid.lock() = Some(42);
    let st = r.studio.status();
    assert_eq!(st["attached"], true);
    assert_eq!(st["needs_refresh"], true);
    assert_eq!(r.studio.status()["needs_refresh"], false);
}

#[test]
fn a_new_read_replaces_the_flag_list() {
    let r = rig(json!({}));
    assert_eq!(r.studio.get_loading_status()["offset_source"], "builtin");
    let flags: Map<String, Value> = (0..600).map(|i| (format!("Read{i}"), json!(0x200000 + i))).collect();
    let meta: Map<String, Value> = (0..600).map(|i| (format!("Read{i}"), json!(["FInt", i.to_string()]))).collect();
    assert!(r.studio.use_flag_list(&json!({"build": "version-new", "flags": flags, "meta": meta})));
    let st = r.studio.get_loading_status();
    assert_eq!((st["count"].clone(), st["offset_source"].clone()), (json!(600), json!("local_dump")));
    assert!(r.events.lock().contains(&UiEvent::Refresh));
    assert!(!r.studio.use_flag_list(&json!({"flags": {}})));
}

#[test]
fn a_renamed_flag_moves_to_its_new_name_on_request() {
    let r = rig(json!({"auto_apply": false, "layout_version": 3}));
    let s = &r.studio;
    for (n, v) in [("FIntDev4", "7"), ("FIntBig3", "x"), ("FIntGone2", "1")] {
        s.inner.state.lock().flags.push(fs_core::flags::UserFlag::new(n, v, "int"));
    }
    s.set_flag_bind("FIntDev4", "F6");
    assert_eq!(s.get_user_flags()[0]["renamed_to"], Value::Null, "no suggestion from the built-in list");
    let mut flags: Map<String, Value> = (0..600).map(|i| (format!("Read{i}x"), json!(0x200000 + i))).collect();
    let mut meta: Map<String, Value> = (0..600).map(|i| (format!("Read{i}x"), json!(["FInt", "1"]))).collect();
    for n in ["Dev5", "Big4"] {
        flags.insert(n.into(), json!(0x300000));
        meta.insert(n.into(), json!(["DFInt", "30"]));
    }
    let versions = json!({"Dev": 5, "Big": 4});
    assert!(s.use_flag_list(&json!({"build": "version-new", "flags": flags, "meta": meta, "versions": versions})));
    let rows = s.get_user_flags();
    assert_eq!((&rows[0]["renamed_to"], &rows[0]["renamed_sure"]), (&json!("DFIntDev5"), &json!(true)));
    assert_eq!(rows[1]["renamed_to"], Value::Null, "its value doesn't fit an int");
    assert_eq!(rows[2]["renamed_to"], Value::Null);
    assert_eq!(s.use_new_name("FIntGone2")["ok"], false);

    s.inner.state.lock().flags.iter_mut().for_each(|f| f.status = Some("unavailable".into()));
    assert_eq!(s.remove_unavailable_flags()["removed"], 2, "the renamed one is kept");
    let res = s.use_new_name("FIntDev4");
    assert_eq!((&res["ok"], &res["name"]), (&json!(true), &json!("DFIntDev5")));
    let f = s.inner.state.lock().flags[0].clone();
    assert_eq!((f.name.as_str(), f.value.as_str(), f.bind.as_str()), ("DFIntDev5", "7", "F6"));
    assert_eq!((f.original_value.as_deref(), f.status), (Some("30"), None));
    s.restore_history(res["undo_id"].as_str().unwrap());
    assert_eq!(s.inner.state.lock().flags[0].name, "FIntDev4");
}

#[test]
fn apply_writes_live_and_flags_off_puts_the_original_back() {
    let r = rig(json!({"auto_apply": false, "layout_version": 3}));
    r.roblox.live.mem.lock().insert("Fps".into(), "60".into());
    *r.roblox.pid.lock() = Some(7);
    assert_eq!(r.studio.add_flag("DFIntFps", "240")["ok"], true);
    r.studio.inject_user();
    wait_for_apply(&r, 1);
    assert_eq!(r.roblox.live.read("Fps", FlagType::Int).as_deref(), Some("240"));
    let f = r.studio.inner.state.lock().flags[0].clone();
    assert_eq!((f.status.as_deref(), f.original_value.as_deref()), (Some("success"), Some("60")));

    r.studio.disable_all_flags();
    for _ in 0..200 {
        if *r.roblox.cleared.lock() > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(r.roblox.live.read("Fps", FlagType::Int).as_deref(), Some("60"));
}

/// Roblox runs and sets `Rate` to 15 from its servers; it is built in as 30.
fn rate_rig(settings: Value) -> Rig {
    let r = rig(settings);
    let mut flags: Map<String, Value> = (0..600).map(|i| (format!("Read{i}"), json!(0x200000 + i))).collect();
    let mut meta: Map<String, Value> = (0..600).map(|i| (format!("Read{i}"), json!(["FInt", "1"]))).collect();
    flags.insert("Rate".into(), json!(0x300000));
    meta.insert("Rate".into(), json!(["DFInt", "30"]));
    assert!(r.studio.use_flag_list(&json!({"build": "version-x", "flags": flags, "meta": meta})));
    r.roblox.live.mem.lock().insert("Rate".into(), "15".into());
    *r.roblox.pid.lock() = Some(7);
    r
}

#[test]
fn a_reset_goes_back_to_the_value_it_names() {
    let r = rate_rig(json!({"auto_apply": false, "layout_version": 3}));
    let s = &r.studio;
    let mem = || r.roblox.live.read("Rate", FlagType::Int).unwrap();
    let list = || s.get_user_flags()[0]["value"].clone();
    let reset = |to| {
        let v = s.revert_flag_to_original("DFIntRate", Some(to));
        (v["source"].as_str().unwrap().to_string(), v["value"].as_str().unwrap().to_string())
    };
    let is = |source: &str, value: &str| (source.to_string(), value.to_string());

    s.add_flag("DFIntRate", "99");
    s.inject_user();
    wait_for_apply(&r, 1);
    assert_eq!(reset("server"), is("original", "15"), "not known yet: what the game held before");
    s.inner.server.lock().remember("Rate", "16");
    assert_eq!((reset("original"), mem()), (is("original", "30"), "30".into()));
    assert_eq!((reset("server"), mem()), (is("server", "16"), "16".into()));

    s.update_flag("DFIntRate", "99");
    *r.roblox.pid.lock() = None;
    assert_eq!((reset("server"), list()), (is("server", "16"), json!("16")), "Roblox closed: for the next start");
    s.restore_history(s.get_history()[0]["id"].as_str().unwrap());
    assert_eq!(list(), "99", "undone");

    *r.roblox.pid.lock() = Some(7);
    s.set_reset_target("original");
    let res = s.browser_reset("DFIntRate", None);
    assert_eq!((&res["reverted"], &res["source"], mem()), (&json!(true), &json!("original"), "30".into()));
    assert_eq!(s.get_user_flags(), json!([]));
    s.restore_history(s.get_history()[0]["id"].as_str().unwrap());
    assert_eq!(list(), "99", "undone with the user's value");
}

#[test]
fn turning_flags_off_follows_the_reset_setting() {
    let r = rate_rig(json!({"auto_apply": false, "layout_version": 3, "reset_target": "original"}));
    let s = &r.studio;
    let mem = |n: &str| r.roblox.live.read(n, FlagType::Int).unwrap();
    r.roblox.live.mem.lock().insert("Read1".into(), "7".into());
    s.inner.server.lock().remember("Rate", "15");
    s.add_flag("DFIntRate", "99");
    s.add_flag("FIntRead1", "50");
    s.toggle_flag_apply("FIntRead1");
    s.inject_user();
    wait_for_apply(&r, 1);
    assert_eq!((mem("Rate"), mem("Read1")), ("99".into(), "7".into()));

    s.toggle_flag_apply("DFIntRate");
    s.inject_user();
    wait_for_apply(&r, 2);
    assert_eq!(mem("Rate"), "30", "one flag off");

    s.toggle_flag_apply("DFIntRate");
    s.set_reset_target("server");
    s.inject_user();
    wait_for_apply(&r, 3);
    let flags = s.inner.state.lock().flags.clone();
    s.revert_all_live(&flags);
    assert_eq!((mem("Rate"), mem("Read1")), ("15".into(), "7".into()), "the flag that was off is left alone");
}

#[test]
fn flags_that_leave_the_list_give_the_game_its_values_back() {
    let r = rate_rig(json!({"auto_apply": false, "layout_version": 3}));
    let s = &r.studio;
    let set = |n: &str, v: &str| r.roblox.live.mem.lock().insert(n.into(), v.into());
    let mem = |n: &str| r.roblox.live.read(n, FlagType::Int).unwrap();
    let both = || format!("{} {}", mem("Rate"), mem("Read1"));
    let undo = |applies: usize| {
        s.restore_history(s.get_history()[0]["id"].as_str().unwrap());
        s.inject_user();
        wait_for_apply(&r, applies);
        assert_eq!(both(), "99 50");
    };
    set("Read1", "7");
    s.add_flag("FIntRead1", "50");
    s.import_preset_from_config("Only Read1", None);
    s.add_flag("DFIntRate", "99");
    s.inject_user();
    wait_for_apply(&r, 1);

    s.remove_flags(&["DFIntRate".into()]);
    assert_eq!(both(), "15 50", "removed");
    undo(2);
    s.clear_all();
    assert_eq!(both(), "15 7", "cleared");
    undo(3);
    let id = s.get_presets()[0]["id"].as_str().unwrap().to_string();
    s.apply_preset(&id);
    assert_eq!(both(), "15 50", "a preset without it");
    undo(4);
    s.toggle_flag_apply("DFIntRate");
    s.clear_all();
    assert_eq!(both(), "15 7", "turned off, but not applied yet");

    set("Read2", "3");
    set("Read3", "8");
    s.add_flag("FIntRead2", "5");
    s.add_flag("FIntRead3", "8");
    s.clear_all();
    assert_eq!((mem("Read2"), mem("Read3")), ("3".into(), "1".into()), "never applied; from the settings file");
}

#[test]
fn reset_to_default_puts_flags_back_and_keeps_them_in_the_backup() {
    let r = rate_rig(json!({"auto_apply": false, "layout_version": 3}));
    let root = r._dir.path();
    std::fs::write(root.join("server_values.json"), r#"{"version":1,"values":{"Rate":["16",1]}}"#).unwrap();
    r.studio.add_flag("DFIntRate", "99");
    r.studio.inject_user();
    wait_for_apply(&r, 1);
    assert_eq!(r.studio.reset_to_defaults()["ok"], true);
    assert_eq!(r.roblox.live.read("Rate", FlagType::Int).as_deref(), Some("16"));
    let backup = std::fs::read_dir(root.join("reset_backups")).unwrap().next().unwrap().unwrap().path();
    assert!(std::fs::read_to_string(backup.join("user_flags.json")).unwrap().contains("DFIntRate"));
}

#[test]
fn a_flag_removed_while_roblox_loads_stays_out_of_the_game() {
    let r = rate_rig(json!({"auto_apply": false, "layout_version": 3}));
    let s = &r.studio;
    let mem = || r.roblox.live.read("Rate", FlagType::Int).unwrap();
    s.add_flag("DFIntRate", "99");
    s.inject_user();
    wait_for_apply(&r, 1);
    *r.roblox.live.born.lock() = Some(std::time::SystemTime::now() - Duration::from_secs(28));
    let set_again = || r.roblox.live.mem.lock().insert("Rate".into(), "99".into());

    s.remove_flags(&["DFIntRate".into()]);
    assert_eq!(mem(), "15");
    set_again();
    for _ in 0..150 {
        std::thread::sleep(Duration::from_millis(10));
        if mem() == "15" {
            break;
        }
    }
    assert_eq!(mem(), "15", "set again by the early write");
    s.add_flag("DFIntRate", "99");
    set_again();
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(mem(), "99", "the user has it again");
}

#[test]
fn a_flag_removed_during_enforcement_stays_out_of_the_game() {
    let r = rate_rig(json!({"auto_apply": false, "layout_version": 3}));
    let s = &r.studio;
    s.add_flag("DFIntRate", "99");
    s.inject_user();
    wait_for_apply(&r, 1);
    while s.inner.apply.lock().running {
        std::thread::sleep(Duration::from_millis(1));
    }
    let me = s.clone();
    *r.roblox.live.on_read.lock() = Some(Box::new(move || {
        me.remove_flags(&["DFIntRate".into()]);
    }));
    s.enforce(s.loop_cfg(), true, &mut 0);
    assert!(r.roblox.live.on_read.lock().is_none());
    assert_eq!(r.roblox.live.read("Rate", FlagType::Int).as_deref(), Some("15"));
}

#[test]
fn hotkeys_switch_toggle_and_pause_flags() {
    let r = rig(json!({"auto_apply": false, "layout_version": 3, "killswitch_bind": "F8"}));
    r.roblox.live.mem.lock().insert("Shadows".into(), "true".into());
    *r.roblox.pid.lock() = Some(7);
    *r.roblox.fg.lock() = Some(7);
    r.studio.add_flag("FFlagShadows", "true");
    {
        let mut st = r.studio.inner.state.lock();
        st.flags[0].bind = "F6".into();
        st.flags[0].unapply_bind = "Ctrl+F7".into();
    }
    r.studio.inner.live.lock().seen_at = Some(std::time::Instant::now() - Duration::from_secs(10));
    let press = |keys: &[u16]| press(&r, keys);
    let flag = || r.studio.inner.state.lock().flags[0].clone();

    assert!(press(&[0x75]), "F6 switches the bool");
    assert_eq!(
        (flag().value.as_str(), r.roblox.live.read("Shadows", FlagType::Bool).as_deref()),
        ("false", Some("false"))
    );
    assert!(!press(&[0x76]), "F7 without Ctrl does nothing");
    assert!(press(&[0x76, 0x11]));
    assert!(!flag().enabled);

    *r.roblox.fg.lock() = Some(99);
    assert!(!press(&[0x76, 0x11]), "another window is in front");
    r.studio.set_hotkeys_inhibited(false);
    *r.roblox.fg.lock() = Some(7);
    assert!(press(&[0x77]), "F8 pauses all flags");
    assert!(r.studio.inner.state.lock().settings.killswitch_active());
}

#[test]
fn scheduled_apply_waits_and_skips_the_json() {
    let r = rig(json!({"auto_apply": true, "layout_version": 3, "scheduled_apply_delay": 1}));
    r.roblox.live.mem.lock().insert("Fps".into(), "60".into());
    r.studio.add_flag("DFIntFps", "240");
    std::thread::sleep(Duration::from_millis(300));
    let json_writes = r.roblox.written.lock().len();
    *r.roblox.pid.lock() = Some(7);
    let t0 = std::time::Instant::now();
    r.studio.start_live_loop();
    while r.roblox.live.read("Fps", FlagType::Int).as_deref() != Some("240") {
        assert!(t0.elapsed() < Duration::from_secs(5), "scheduled apply never fired");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(t0.elapsed() >= Duration::from_millis(900), "fired before its delay");
    assert_eq!(r.roblox.written.lock().len(), json_writes, "memory only");
}

#[test]
fn server_values_are_kept_for_flags_nobody_set() {
    let r = rig(json!({"auto_apply": false}));
    let live: Arc<dyn LiveFlags> = r.roblox.live.clone();
    assert!(!r.studio.server_context(&live, ["mine".to_string()].into_iter()), "a new client hasn't settled");
    let cell = r.studio.server_cell(Some(&*live), "Other", Some("5"), true);
    assert_eq!((cell.0.as_deref(), cell.1), (Some("5"), Some("live")));
    let cell = r.studio.server_cell(Some(&*live), "mine", Some("9"), true);
    assert_eq!(cell.0, None, "the user's flag holds the user's value");
    r.studio.server_flush(true);
    let path = r.studio.paths().root().join("server_values.json");
    let mut again = crate::server::Server::new(path);
    assert_eq!(again.get("Other").map(|v| v.0).as_deref(), Some("5"));
    assert!(!again.remember("Other", "5") && again.remember("Other", "6"));
}

#[test]
fn fps_cap_survives_roblox_and_comes_back_off() {
    let r = rig(json!({"fps_unlocker_enabled": true, "fps_cap": 9999}));
    *r.roblox.fps_file.lock() = Some(-1);
    r.studio.fps_tick();
    assert_eq!(*r.roblox.fps_file.lock(), Some(9999));
    *r.roblox.fps_file.lock() = Some(60);
    r.studio.fps_tick();
    assert_eq!(*r.roblox.fps_file.lock(), Some(9999), "Roblox wrote its own value: put back");
    r.studio.set_fps_file(false);
    assert_eq!(*r.roblox.fps_file.lock(), Some(60), "Roblox's own value back");
    *r.roblox.fps_file.lock() = Some(9999);
    r.studio.fps_tick();
    assert_eq!(*r.roblox.fps_file.lock(), Some(60), "Roblox saved the old cap on exit: off still wins");
}

#[test]
fn turbo_also_keeps_flags_that_are_not_dynamic() {
    let r = rig(json!({"auto_apply": false, "layout_version": 3, "enforcement_mode": "turbo"}));
    r.roblox.live.mem.lock().insert("Shadows".into(), "true".into());
    *r.roblox.pid.lock() = Some(7);
    r.studio.add_flag("FFlagShadows", "false");
    r.studio.start_live_loop();
    std::thread::sleep(Duration::from_millis(100));
    r.studio.inject_user();
    wait_for_apply(&r, 1);
    r.roblox.live.write("Shadows", FlagType::Bool, "true");
    let t0 = std::time::Instant::now();
    while r.roblox.live.read("Shadows", FlagType::Bool).as_deref() != Some("false") {
        assert!(t0.elapsed() < Duration::from_secs(3), "the game's value was left in place");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_games_own_value_is_not_kept_as_the_servers() {
    let r = rig(json!({"auto_apply": false}));
    let live: Arc<dyn LiveFlags> = r.roblox.live.clone();
    let cell = |v: &str| {
        r.studio.server_context(&live, std::iter::empty());
        r.studio.server_cell(Some(&*live), "Shadows", Some(v), true)
    };
    assert_eq!(cell("5").0.as_deref(), Some("5"));
    r.roblox.live.game.lock().insert("Shadows".into());
    let c = cell("9");
    assert_eq!((c.0.as_deref(), c.1), (Some("5"), Some("saved")), "in the game: the value seen before it");
    r.roblox.live.game.lock().clear();
    assert_eq!(cell("6").0.as_deref(), Some("6"));
}

#[test]
fn live_fps_holds_the_cap_and_gives_roblox_its_own_back() {
    let r = rig(json!({"fps_unlocker_enabled": false, "fps_cap": 100}));
    let delay = || r.roblox.live.delay.lock().map(|d| (1.0 / d).round());
    *r.roblox.pid.lock() = Some(7);
    *r.roblox.live.delay.lock() = Some(1.0 / 60.0);
    r.studio.fps_live_tick();
    assert_eq!(delay(), Some(60.0), "off by default");
    r.studio.set_fps_unlocker(true);
    r.studio.fps_live_tick();
    assert_eq!(delay(), Some(100.0));
    r.studio.set_fps_cap(200.0);
    r.studio.fps_live_tick();
    assert_eq!(delay(), Some(200.0));
    *r.roblox.live.delay.lock() = Some(1.0 / 240.0);
    r.studio.fps_live_tick();
    assert_eq!(delay(), Some(200.0), "Roblox set its own: put back");
    r.studio.set_fps_unlocker(false);
    r.studio.fps_live_tick();
    assert_eq!(delay(), Some(240.0), "Roblox's latest own value");

    *r.roblox.live.delay.lock() = Some(1.0 / 200.0);
    *r.roblox.fps_file.lock() = Some(-1);
    r.studio.set_fps_unlocker(true);
    r.studio.fps_live_tick();
    r.studio.set_fps_unlocker(false);
    r.studio.fps_live_tick();
    assert_eq!(delay(), Some(60.0), "set before a restart: Roblox's default back");
    assert_eq!(*r.roblox.fps_file.lock(), Some(-1), "the file is its own switch");

    r.studio.set_fps_unlocker(true);
    for _ in 0..40 {
        r.studio.fps_live_tick();
        *r.roblox.live.delay.lock() = Some(1.0 / 240.0);
    }
    r.studio.fps_live_tick();
    assert_eq!(delay(), Some(240.0), "Roblox insists: left alone");
}

#[test]
fn an_apply_that_could_not_open_the_client_is_done_later() {
    let r = rig(json!({"auto_apply": false, "layout_version": 3}));
    let rate = || r.roblox.live.read("Rate", FlagType::Int).unwrap();
    r.roblox.live.mem.lock().insert("Rate".into(), "15".into());
    *r.roblox.pid.lock() = Some(7);
    *r.roblox.shut.lock() = true;
    r.studio.watch_pid();
    r.studio.add_flag("DFIntRate", "1");
    r.studio.inject_user();
    wait_for_apply(&r, 1);
    r.studio.apply_owed();
    assert_eq!(rate(), "15", "still can't be opened");
    *r.roblox.shut.lock() = false;
    r.studio.apply_owed();
    wait_for_apply(&r, 2);
    assert_eq!(rate(), "1");
    assert_eq!(r.roblox.written.lock().len(), 1, "the settings file was already saved");
    assert!(!r.studio.inner.live.lock().owed);
}

#[test]
fn only_changes_roblox_made_are_counted() {
    let r = rig(json!({"auto_apply": false, "layout_version": 3}));
    r.roblox.live.mem.lock().insert("Rate".into(), "15".into());
    *r.roblox.pid.lock() = Some(7);
    r.studio.add_flag("DFIntRate", "1");
    r.studio.inject_user();
    wait_for_apply(&r, 1);
    let (cfg, mut seen) = (r.studio.loop_cfg(), 0);
    let mut pass = || r.studio.enforce(cfg, true, &mut seen);
    assert_eq!(pass(), 0);
    r.roblox.live.write("Rate", FlagType::Int, "15");
    assert_eq!(pass(), 1);
    r.studio.update_flag("DFIntRate", "2");
    assert_eq!(pass(), 0, "the user's own change");
    assert_eq!(r.roblox.live.read("Rate", FlagType::Int).as_deref(), Some("2"));

    let names = ["Rate".to_string()].into_iter().chain((0..600).map(|i| format!("Pad{i}")));
    let (flags, meta): (Map<_, _>, Map<_, _>) =
        names.map(|n| ((n.clone(), json!(0x1000)), (n, json!(["DFInt", "15"])))).unzip();
    assert!(r.studio.use_flag_list(&json!({"build": "version-x", "flags": flags, "meta": meta})));
    r.studio.add_flag("DFIntGone", "1");
    let rows = r.studio.check_flags()["rows"].clone();
    assert_eq!((&rows[0]["state"], &rows[1]["state"]), (&json!("works"), &json!("missing")), "{rows}");
    assert!(rows[0]["note"].as_str().unwrap().contains("back once"), "{rows}");
}

#[test]
fn the_background_frame_rate_follows_the_window() {
    let settings = json!({"fps_unlocker_enabled": false, "fps_cap": 200, "fps_background": true});
    let r = rig(settings.clone());
    let now = |r: &Rig| r.roblox.live.delay.lock().map(|d| (1.0 / d).round()).unwrap();
    let fps = |r: &Rig, front: bool| {
        *r.roblox.fg.lock() = Some(if front { 7 } else { 99 });
        r.studio.fps_live_tick();
        now(r)
    };
    *r.roblox.pid.lock() = Some(7);
    *r.roblox.live.delay.lock() = Some(1.0 / 144.0);
    *r.roblox.live.born.lock() = Some(std::time::SystemTime::now());
    assert_eq!(fps(&r, false), 144.0, "still loading");
    *r.roblox.live.born.lock() = None;
    assert_eq!([fps(&r, true), fps(&r, false), fps(&r, true)], [144.0, 30.0, 144.0]);
    r.studio.set_fps_unlocker(true);
    assert_eq!([fps(&r, true), fps(&r, false), fps(&r, true)], [200.0, 30.0, 200.0]);
    fps(&r, false);
    r.studio.set_fps_unlocker(false);
    assert_eq!([now(&r), fps(&r, true)], [30.0, 144.0], "Roblox's own once it is in front");
    fps(&r, false);
    r.studio.save_setting("fps_background", &json!(false));
    assert_eq!(now(&r), 144.0, "off: back at once");
    r.studio.save_setting("fps_background", &json!(true));
    r.studio.save_setting("fps_background_cap", &json!(10));
    assert_eq!(now(&r), 10.0);
    r.studio.fps_leave();
    assert_eq!([now(&r), fps(&r, false)], [144.0, 144.0], "the app is closing: nothing is lowered any more");

    let r = rig(settings);
    *r.roblox.pid.lock() = Some(7);
    *r.roblox.live.delay.lock() = Some(1.0 / 30.0);
    *r.roblox.fps_file.lock() = Some(120);
    assert_eq!(fps(&r, true), 120.0, "left lowered by a copy that crashed");
}

#[test]
fn the_fps_flags_key_switches_the_cap() {
    let r = rig(
        json!({"auto_apply": false, "layout_version": 3, "fps_unlocker_enabled": false, "fps_live": true, "fps_cap": 240}),
    );
    let fps = || r.roblox.live.delay.lock().map(|d| (1.0 / d).round()).unwrap();
    r.roblox.live.mem.lock().insert("TaskSchedulerTargetFps".into(), "0".into());
    *r.roblox.pid.lock() = Some(7);
    *r.roblox.fg.lock() = Some(7);
    *r.roblox.live.delay.lock() = Some(1.0 / 60.0);
    r.studio.add_flag("DFIntTaskSchedulerTargetFps", "120");
    r.studio.inner.state.lock().flags[0].bind = "F6".into();
    r.studio.inner.live.lock().seen_at = Some(std::time::Instant::now() - Duration::from_secs(10));
    let next = || {
        assert!(press(&r, &[0x75]));
        fps()
    };
    assert_eq!([next(), next()], [60.0, 240.0], "60 FPS and back");
    r.studio.inner.state.lock().flags[0].cycle_states = vec![json!("10"), json!(144)];
    assert_eq!([next(), next(), next()], [30.0, 144.0, 30.0], "its own cycle values");
    assert_eq!(r.roblox.live.read("TaskSchedulerTargetFps", FlagType::Int).as_deref(), Some("0"), "not the flag");
    assert!(r.events.lock().contains(&UiEvent::Settings));
}
