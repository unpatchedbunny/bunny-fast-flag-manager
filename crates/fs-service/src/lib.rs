//! Use cases behind every UI action. The Tauri layer only decodes arguments
//! and forwards here; Roblox is reached through [`RobloxPort`] so tests use a fake.

mod check;
mod flags;
mod fps;
mod hotkeys;
mod launch;
mod live;
mod presets;
mod server;
mod settings;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::SystemTime;

use fs_core::console::Console;
use fs_core::flags::UserFlag;
use fs_core::known::KnownFlags;
use fs_core::paths::AppPaths;
use fs_core::presets::Presets;
use fs_core::settings::Settings;
use fs_core::{clientapp, history};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};

pub use fs_core;
pub use fs_core::live::Write as LiveWrite;
use fs_core::names::FlagType;

/// The running client, open for live writes.
pub trait LiveFlags: Send + Sync {
    fn pid(&self) -> u32;
    fn build(&self) -> &str;
    fn started(&self) -> Option<SystemTime>;
    fn has(&self, name: &str) -> bool;
    /// Whether writing `ty` stays inside the flag's own memory.
    fn fits(&self, name: &str, ty: FlagType) -> bool;
    fn read(&self, name: &str, ty: FlagType) -> Option<String>;
    fn write(&self, name: &str, ty: FlagType, value: &str) -> LiveWrite;
    /// Whether Bunny Fast Flag Manager wrote this flag in this client.
    fn was_written(&self, _name: &str) -> bool {
        false
    }
    /// Lock these flags against Roblox's own reloads. None: not possible.
    fn lock(&self, _names: &[String]) -> Option<LockResult> {
        None
    }
    /// Put back locks Roblox reset; the count.
    fn relock(&self) -> usize {
        0
    }
    /// Look again for string-backed flags Roblox registered late; the count.
    fn rewalk(&self) -> usize {
        0
    }
    /// Clean names of the flags the game being played sets to its own values.
    fn game_flags(&self) -> HashSet<String> {
        HashSet::new()
    }
    /// Seconds between frames Roblox aims for. None: not found.
    fn frame_delay(&self) -> Option<f64> {
        None
    }
    fn set_frame_delay(&self, _delay: f64) -> bool {
        false
    }
}

#[derive(Debug, Clone, Default)]
pub struct LockResult {
    pub total: usize,
    pub new: usize,
    pub already: usize,
    pub found: usize,
    pub secs: f64,
    pub aborted: Option<&'static str>,
    pub cached: bool,
}

pub enum Live {
    NotRunning,
    /// Roblox runs but can't be written yet; the reason.
    Unavailable(String),
    Ready(Arc<dyn LiveFlags>),
}

/// Builds the "write before Roblox starts" list from the saved read, and the
/// flags that show Roblox's server settings landed (`data` = built-in).
pub type EarlyPlan = Box<dyn FnOnce(&Value) -> (Vec<fs_core::live::EarlyEntry>, Vec<fs_core::live::EarlyEntry>) + Send>;

pub trait RobloxPort: Send + Sync {
    fn apply_json(&self, flags: &Map<String, Value>) -> (bool, String);
    fn clear_json(&self) -> (bool, String);
    fn unlock_fps(&self, cap: i64) -> (bool, String);
    /// `FramerateCap` in Roblox's GlobalBasicSettings file.
    fn fps_file_cap(&self) -> Option<i64> {
        None
    }
    fn running_pid(&self) -> Option<u32>;
    fn version_string(&self) -> Option<String>;
    /// The running client's flag list when it differs from `have_build`'s,
    /// reading the client first when its build has none yet.
    fn read_flag_list(&self, _have_build: Option<&str>) -> Option<Value> {
        None
    }
    /// The running client for live writes. `wait`: may read its flag list
    /// first, or wait for a read in progress.
    fn live(&self, _wait: bool) -> Live {
        Live::NotRunning
    }
    /// The running client for the frame limiter alone, which needs no flag list.
    fn live_fps(&self) -> Live {
        self.live(false)
    }
    /// Roblox's current production build, from a cache refreshed in the
    /// background (never blocks).
    fn latest_build(&self) -> Option<String> {
        None
    }
    /// Start Roblox's player (`args`: `-app`, or a join link). `early` picks
    /// the flags to set before it runs, from the saved read of the build it starts.
    fn launch(&self, _args: &str, _early: Option<EarlyPlan>) -> Result<u32, String> {
        Err("Starting Roblox isn't available here".into())
    }
    fn pid_alive(&self, _pid: u32) -> bool {
        false
    }
    /// Close every Roblox player. Returns how many.
    fn kill_roblox(&self) -> usize {
        0
    }
    /// The saved flag list once it gained flags (string-backed ones Roblox
    /// registered late), else None.
    fn flag_list_update(&self) -> Option<Value> {
        None
    }
    /// Clean names in the running client's ClientAppSettings.json: what it
    /// applied over the server's values when it started.
    fn launch_config_names(&self) -> HashSet<String> {
        HashSet::new()
    }
    /// Whether a key (virtual-key code) is held right now.
    fn key_down(&self, _vk: u16) -> bool {
        false
    }
    /// The process owning the window the user is typing into.
    fn foreground_pid(&self) -> Option<u32> {
        None
    }
}

const FLAG_WATCH_FIRST: std::time::Duration = std::time::Duration::from_secs(10);
const FLAG_WATCH_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiEvent {
    /// Re-read the flag list.
    Refresh,
    /// The Flags on/off switch changed.
    Killswitch,
    /// A setting was changed outside the Settings tab (a hotkey).
    Settings,
    /// An apply finished; `sound` = play the apply chime.
    ApplyDone { sound: bool },
}

pub type Notifier = Box<dyn Fn(UiEvent) + Send + Sync>;

struct State {
    settings: Settings,
    flags: Vec<UserFlag>,
    presets: Presets,
    known: Arc<KnownFlags>,
}

#[derive(Default)]
struct ApplyGate {
    running: bool,
    pending: bool,
    /// Scheduled Apply: memory only (the JSON would let Roblox read the
    /// flags at its next start, defeating the delay).
    skip_json: bool,
}

struct Inner {
    paths: AppPaths,
    console: Arc<Console>,
    roblox: Arc<dyn RobloxPort>,
    notify: Notifier,
    state: Mutex<State>,
    apply: Mutex<ApplyGate>,
    last_pid: Mutex<Option<u32>>,
    needs_refresh: AtomicBool,
    live: Mutex<LiveState>,
    /// Goes up with every change of the user's flags.
    edits: AtomicU32,
    /// One change of the frame limiter at a time; true once the app is closing.
    fps_gate: Mutex<bool>,
    live_loop: AtomicBool,
    hotkeys: AtomicBool,
    hotkeys_inhibited: AtomicBool,
    launching: AtomicBool,
    server: Mutex<server::Server>,
}

#[derive(Default)]
struct LiveState {
    /// The client the last apply wrote to; the loop enforces only there.
    applied_pid: Option<u32>,
    /// The last apply couldn't open the client: done again once it can be.
    owed: bool,
    /// Flags whose address can't be written (locked page): not retried.
    unwritable: HashSet<String>,
    /// How often each flag was set again after Roblox changed it.
    set_again: HashMap<String, u32>,
    seen_pid: Option<u32>,
    seen_at: Option<std::time::Instant>,
    /// Scheduled Apply: the client and when its apply is due.
    scheduled: Option<(u32, std::time::Instant)>,
    relock_at: Option<std::time::Instant>,
    fps: fps::FpsFile,
}

impl LiveState {
    /// Start over for the client that runs now.
    fn new_client(&mut self, pid: Option<u32>) {
        self.seen_pid = pid;
        self.seen_at = pid.map(|_| std::time::Instant::now());
        self.applied_pid = None;
        self.owed = false;
        self.unwritable.clear();
        self.set_again.clear();
        self.scheduled = None;
    }
}

#[derive(Clone)]
pub struct Studio {
    inner: Arc<Inner>,
}

impl Studio {
    pub fn open(paths: AppPaths, console: Arc<Console>, roblox: Arc<dyn RobloxPort>, notify: Notifier) -> Self {
        let _ = paths.ensure_dirs();
        let settings = Settings::load(&paths.settings());
        let loaded = fs_core::flags::load(&paths.user_flags());
        if loaded.unusable {
            console.error(
                "user_flags.json is unreadable and has no usable backup — a copy was kept as user_flags.json.corrupt",
            );
        }
        let (presets, presets_bad) = Presets::load(&paths.presets());
        if presets_bad {
            console
                .error("presets.json is unreadable and has no usable backup — a copy was kept as presets.json.corrupt");
        }
        let mut known = KnownFlags::load(&paths.local_offsets());
        if known.is_empty() {
            known = KnownFlags::bundled();
            console.info(format!(
                "[*] Using the built-in flag list: {} flags from {}",
                known.len(),
                known.build().unwrap_or("an older build")
            ));
        } else {
            console.ok(format!("[+] Loaded {} flags read from your Roblox", known.len()));
        }
        let studio = Self {
            inner: Arc::new(Inner {
                server: Mutex::new(server::Server::new(paths.root().join("server_values.json"))),
                paths,
                console,
                roblox,
                notify,
                state: Mutex::new(State { settings, flags: loaded.flags, presets, known: Arc::new(known) }),
                apply: Mutex::new(ApplyGate::default()),
                last_pid: Mutex::new(None),
                needs_refresh: AtomicBool::new(false),
                live: Mutex::default(),
                edits: AtomicU32::new(0),
                fps_gate: Mutex::new(false),
                live_loop: AtomicBool::new(false),
                hotkeys: AtomicBool::new(false),
                hotkeys_inhibited: AtomicBool::new(false),
                launching: AtomicBool::new(false),
            }),
        };
        if loaded.healed {
            studio.save_flags();
        }
        studio.unlock_fps_if_on();
        studio
    }

    /// Keep the flag list in step with the running client, as long as the
    /// app is open.
    pub fn start_flag_watch(&self) {
        let weak = Arc::downgrade(&self.inner);
        std::thread::spawn(move || {
            std::thread::sleep(FLAG_WATCH_FIRST);
            loop {
                let Some(inner) = weak.upgrade() else { return };
                let studio = Studio { inner };
                let have = studio.known().build().map(str::to_string);
                if let Some(dump) = studio.inner.roblox.read_flag_list(have.as_deref()) {
                    studio.use_flag_list(&dump);
                }
                drop(studio);
                std::thread::sleep(FLAG_WATCH_EVERY);
            }
        });
    }

    /// Swap in a freshly read flag list.
    pub fn use_flag_list(&self, dump: &Value) -> bool {
        let known = KnownFlags::from_dump(dump);
        if known.is_empty() {
            return false;
        }
        self.console().ok(format!(
            "[+] Flag list updated: {} flags from {}",
            known.len(),
            known.build().unwrap_or("this Roblox")
        ));
        self.inner.state.lock().known = Arc::new(known);
        self.log_renamed();
        self.emit(UiEvent::Refresh);
        true
    }

    pub fn console(&self) -> &Console {
        &self.inner.console
    }
    pub fn paths(&self) -> &AppPaths {
        &self.inner.paths
    }

    fn emit(&self, e: UiEvent) {
        (self.inner.notify)(e);
    }

    fn known(&self) -> Arc<KnownFlags> {
        self.inner.state.lock().known.clone()
    }

    fn save_settings(&self, s: &Settings) {
        if let Err(e) = s.save() {
            self.console().error(format!("[-] Could not save settings: {e}"));
        }
    }

    fn save_flags(&self) {
        self.inner.edits.fetch_add(1, Ordering::AcqRel);
        let flags = self.inner.state.lock().flags.clone();
        if let Err(e) = fs_core::flags::save(&self.inner.paths.user_flags(), &flags) {
            self.console().error(format!("[-] Failed to save flags: {e}"));
        }
    }

    /// Snapshot the current flags into history; returns the Undo id.
    fn snapshot(&self, action: &str) -> Option<String> {
        let (flags, limit) = {
            let st = self.inner.state.lock();
            (st.flags.clone(), st.settings.history_limit())
        };
        match history::snapshot(&self.inner.paths.history(), &flags, action, limit) {
            Ok(id) => id,
            Err(e) => {
                self.console().error(format!("Failed to save history snapshot: {e}"));
                None
            }
        }
    }

    /// Save, then re-apply when Auto Apply is on.
    fn commit(&self) {
        self.save_flags();
        self.apply_if_auto();
    }

    fn apply_if_auto(&self) {
        if self.inner.state.lock().settings.auto_apply() {
            self.inject(false);
        }
    }

    fn unlock_fps_if_on(&self) {
        if self.fps_apply() {
            let cap = settings::fps_cap(&self.inner.state.lock().settings);
            self.console().info(format!("[*] FPS cap: {} saved to Roblox's settings file", fps::shown(cap)));
        }
    }

    pub fn inject(&self, play_sound: bool) {
        self.inject_with(play_sound, false);
    }

    fn inject_with(&self, play_sound: bool, skip_json: bool) {
        if self.inner.state.lock().settings.killswitch_active() {
            self.console().warn("[*] Flags are off, so nothing was applied. Turn flags on first.");
            return;
        }
        {
            let mut g = self.inner.apply.lock();
            g.skip_json = skip_json;
            if g.running {
                g.pending = true;
                return;
            }
            g.running = true;
        }
        let me = self.clone();
        std::thread::spawn(move || me.run_apply(play_sound));
    }

    fn run_apply(&self, play_sound: bool) {
        loop {
            let skip_json = std::mem::take(&mut self.inner.apply.lock().skip_json);
            let applied = self.apply_once(skip_json);
            self.emit(UiEvent::ApplyDone { sound: play_sound && applied > 0 });
            let mut g = self.inner.apply.lock();
            if g.pending {
                g.pending = false;
                continue;
            }
            g.running = false;
            break;
        }
    }

    fn apply_once(&self, skip_json: bool) -> usize {
        let (flags, known, fps_on) = {
            let st = self.inner.state.lock();
            (st.flags.clone(), st.known.clone(), st.settings.fps_unlocker_enabled())
        };
        if flags.is_empty() {
            self.console().warn("[-] No flags to apply");
        } else if !skip_json {
            self.console().info(format!("[*] Saving {} flags to Roblox's settings file...", flags.len()));
        }
        self.unlock_fps_if_on();
        let ok = skip_json || {
            let dict = clientapp::build_clientapp(&flags, &known, fps_on);
            let (ok, msg) = self.inner.roblox.apply_json(&dict);
            if ok {
                self.console().ok(format!("[+] Settings file: {msg}"));
            } else {
                self.console().error(format!("[-] Settings file: {msg}"));
            }
            ok
        };
        {
            let mut st = self.inner.state.lock();
            for f in st.flags.iter_mut() {
                f.status = if !f.enabled {
                    None
                } else if !ok {
                    Some("failed".into())
                } else {
                    Some(clientapp::status_after_json(f, &known, fps_on).into())
                };
            }
        }
        if flags.is_empty() {
            return 0;
        }
        match self.apply_live() {
            live::LiveApply::Done => {}
            live::LiveApply::NotRunning => {
                self.console()
                    .info("[*] Roblox isn't running — flags saved to its settings file; they apply the next time Roblox starts.");
                let blocked =
                    self.inner.state.lock().flags.iter().filter(|f| f.status.as_deref() == Some("blocked")).count();
                if blocked > 0 {
                    self.console().warn(format!(
                        "[!] Roblox won't load {blocked} of your flag(s) from its settings file — they work only when Bunny Fast Flag Manager writes them into the running game (Apply while Roblox runs, or turn on Auto Apply)."
                    ));
                }
            }
            live::LiveApply::Skipped => {
                let mut st = self.inner.state.lock();
                for f in st.flags.iter_mut().filter(|f| f.enabled && ok) {
                    f.status = Some(live::status_without_live(f, &known).into());
                }
            }
        }
        self.inner.state.lock().flags.iter().filter(|f| f.status.as_deref() == Some("success")).count()
    }

    pub fn inject_user(&self) -> Value {
        if self.inner.state.lock().settings.killswitch_active() {
            self.console().info("[*] Flags were off — turning them on and applying...");
            return self.restore_flags();
        }
        self.inject(true);
        Value::Null
    }

    pub fn clear_clientapp_json(&self) -> bool {
        let (ok, msg) = self.inner.roblox.clear_json();
        if ok {
            self.console().ok(format!("[+] {msg}"));
        } else {
            self.console().warn(format!("[!] Couldn't remove flags from Roblox's settings file: {msg}"));
        }
        ok
    }

    pub fn disable_all_flags(&self) -> Value {
        let before = {
            let mut st = self.inner.state.lock();
            if st.settings.killswitch_active() {
                return json!({"ok": true, "already": true});
            }
            let before = st.flags.clone();
            let prev: Vec<Value> = st.flags.iter().filter(|f| f.enabled).map(|f| json!(f.name)).collect();
            st.settings.set("killswitch_prev_enabled", prev);
            st.settings.set("killswitch_active", true);
            for f in st.flags.iter_mut() {
                f.enabled = false;
                f.status = None;
                f.live = false;
            }
            self.save_settings(&st.settings);
            before
        };
        self.save_flags();
        let me = self.clone();
        std::thread::spawn(move || {
            if let Some(n) = me.revert_all_live(&before) {
                me.console().ok(format!("[+] Flags OFF — {n} flag(s) put back in the running game"));
            }
            let (_, msg) = me.inner.roblox.clear_json();
            me.console().warn(format!("[+] Flags OFF — {msg}"));
            me.emit(UiEvent::Refresh);
            me.emit(UiEvent::Killswitch);
        });
        json!({"ok": true})
    }

    pub fn restore_flags(&self) -> Value {
        if self.resume_flags().is_none() {
            return json!({"ok": true, "already": true});
        }
        self.inject(false);
        self.emit(UiEvent::Killswitch);
        json!({"ok": true})
    }

    /// Turn the Flags switch back on (no apply). None when it was on.
    fn resume_flags(&self) -> Option<usize> {
        let restored = {
            let mut st = self.inner.state.lock();
            if !st.settings.killswitch_active() {
                return None;
            }
            let prev: Vec<String> = st
                .settings
                .get("killswitch_prev_enabled")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            st.settings.set("killswitch_active", false);
            self.save_settings(&st.settings);
            let mut n = 0;
            for f in st.flags.iter_mut().filter(|f| prev.contains(&f.name)) {
                f.enabled = true;
                n += 1;
            }
            n
        };
        self.save_flags();
        self.console().ok(format!("[+] Flags ON — re-enabling {restored} flag(s)..."));
        Some(restored)
    }

    pub fn get_killswitch_state(&self) -> Value {
        let st = self.inner.state.lock();
        json!({"active": st.settings.killswitch_active(), "bind": st.settings.str("killswitch_bind", "")})
    }

    pub fn set_killswitch_bind(&self, key: &str) -> Value {
        let mut st = self.inner.state.lock();
        st.settings.set("killswitch_bind", key);
        self.save_settings(&st.settings);
        drop(st);
        self.console().ok(format!("[+] Toggle-flags hotkey: {}", if key.is_empty() { "cleared" } else { key }));
        json!({"ok": true})
    }

    /// Core of `get_status`; the window layer adds `maximized`.
    pub fn status(&self) -> Map<String, Value> {
        let pid = self.inner.roblox.running_pid();
        let mut needs = self.inner.needs_refresh.swap(false, Ordering::Relaxed);
        {
            let mut last = self.inner.last_pid.lock();
            if *last != pid {
                if last.is_some() != pid.is_some() {
                    let msg = match pid {
                        Some(p) => format!("[*] Roblox detected (PID {p})"),
                        None => "[*] Roblox closed".into(),
                    };
                    self.console().info(msg);
                }
                *last = pid;
                needs = true;
            }
        }
        let count = self.inner.state.lock().flags.len();
        let mut m = Map::new();
        m.insert("attached".into(), json!(pid.is_some()));
        m.insert("pid".into(), json!(pid.unwrap_or(0)));
        m.insert("flag_count".into(), json!(count));
        m.insert("needs_refresh".into(), json!(needs));
        m.insert("integrity_failed".into(), json!(false));
        m
    }

    pub fn get_loading_status(&self) -> Value {
        let known = self.known();
        let roblox_version = self.inner.roblox.version_string();
        let offsets_version = known.build().map(str::to_string);
        let latest = self.inner.roblox.latest_build();
        let mismatch = matches!((&roblox_version, &offsets_version), (Some(a), Some(b)) if a != b);
        let card = match (&roblox_version, &offsets_version, &latest) {
            (None, ..) => "no_roblox",
            (_, None, _) => "offsets_pending",
            (Some(a), Some(b), Some(l)) if a == l => {
                if a == b {
                    "aligned"
                } else {
                    "offsets_lagging"
                }
            }
            (Some(a), Some(b), Some(_)) => {
                if a == b {
                    "aligned_update_available"
                } else {
                    "needs_roblox_update"
                }
            }
            (Some(a), Some(b), None) => {
                if a == b {
                    "aligned"
                } else {
                    "mismatch_offline"
                }
            }
        };
        let source = (!known.is_empty()).then_some(if known.is_bundled() { "builtin" } else { "local_dump" });
        json!({
            "ready": true,
            "loading": false,
            "count": known.len(),
            "error": null,
            "version": fs_core::APP_VERSION,
            "offset_source": source,
            "version_mismatch": mismatch,
            "roblox_version": roblox_version,
            "offsets_version": offsets_version,
            "offsets_ready": offsets_version.is_some(),
            "roblox_is_latest": latest.is_some() && latest == roblox_version,
            "offsets_current": latest.is_some() && latest == offsets_version,
            "latest_production": latest,
            "source_healthy": source.is_some(),
            "version_card": card,
        })
    }

    pub fn get_logs(&self, since: u64, tail_epoch: u64) -> Value {
        serde_json::to_value(self.console().since(since, tail_epoch)).unwrap_or(Value::Null)
    }

    pub fn ui_log(&self, message: &str, level: &str) -> bool {
        let text: String = message.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(500).collect();
        if text.is_empty() {
            return false;
        }
        let (prefix, color) = match level.to_lowercase().as_str() {
            "success" => ("[+]", [100, 230, 150]),
            "warn" => ("[!]", [255, 200, 100]),
            "error" => ("[-]", [255, 100, 100]),
            _ => ("[*]", [100, 200, 255]),
        };
        let core = fs_core::console::core_text(&text);
        if self.console().recent(6).iter().any(|l| !core.is_empty() && fs_core::console::core_text(l) == core) {
            return false;
        }
        self.console().log(format!("{prefix} {text}"), color);
        true
    }
}

#[cfg(test)]
mod tests;
