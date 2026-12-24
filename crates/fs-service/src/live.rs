//! Live writes: Apply into the running client, the loop that keeps flags
//! set, Flags off putting values back, and the Browser's one-flag edits.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fs_core::clientapp;
use fs_core::console::Rgb;
use fs_core::flags::UserFlag;
use fs_core::known::KnownFlags;
use fs_core::live::should_write;
use fs_core::names::{
    clean_flag_name, get_default_value, get_flag_prefix, infer_type, infer_type_from_name, is_fps_flag, FlagType,
};
use serde_json::{json, Value};

use crate::{Live, LiveFlags, LiveWrite, State, Studio};

use crate::server::{Loaded, SETTLE as SERVER_SETTLE};

const RELOCK_EVERY: Duration = Duration::from_secs(30);
const TURBO_TICK: Duration = Duration::from_millis(50);
/// Turbo checks flags that aren't dynamic this often: Roblox changes them
/// only when a game with its own values is joined or left.
const TURBO_FULL: Duration = Duration::from_millis(500);
const PID_CHECK: Duration = Duration::from_secs(1);
const SETTINGS_RELOAD: Duration = Duration::from_secs(3);
const ENFORCE_LOG_EVERY: Duration = Duration::from_secs(60);
const KEEP_BACK_EVERY: Duration = Duration::from_millis(500);

const MEM_OK: Rgb = [100, 255, 100];
const GREY: Rgb = [180, 180, 180];
const JSON_ONLY: Rgb = [180, 180, 255];
const NOT_APPLIED: Rgb = [255, 160, 100];

pub(crate) enum LiveApply {
    NotRunning,
    Skipped,
    Done,
}

/// A value a flag goes back to, and which one it is: "server" or "original".
pub(crate) type Back = (String, &'static str);

pub(crate) fn live_type(f: &UserFlag) -> FlagType {
    infer_type_from_name(&f.name).or_else(|| FlagType::parse(&f.ty)).unwrap_or_else(|| infer_type(&f.value))
}

fn prefix_of(name: &str, known: &KnownFlags) -> &'static str {
    match get_flag_prefix(name) {
        "" => known.prefix_of(clean_flag_name(name)).unwrap_or(""),
        p => p,
    }
}

// Log levels share their storage with another byte: ClientAppSettings.json only.
pub(crate) fn is_log(name: &str, known: &KnownFlags) -> bool {
    prefix_of(name, known).ends_with("Log")
}

fn is_dynamic(name: &str, known: &KnownFlags) -> bool {
    prefix_of(name, known).starts_with("DF")
}

/// Whether the client holds the user's value for this flag.
fn holds(c: &dyn LiveFlags, f: &UserFlag) -> bool {
    let ty = live_type(f);
    c.read(&f.name, ty).is_some_and(|v| !should_write(Some(&v), &f.value, ty))
}

/// Roblox still applies the settings it downloads and its settings file.
fn loading(c: &dyn LiveFlags) -> bool {
    c.started().and_then(|t| t.elapsed().ok()).is_some_and(|age| age < SERVER_SETTLE)
}

pub(crate) fn status_without_live(f: &UserFlag, known: &KnownFlags) -> &'static str {
    if clientapp::is_json_allowlisted(f, known) {
        "json_only"
    } else {
        "unavailable"
    }
}

#[derive(Clone, Copy)]
pub(crate) struct LoopCfg {
    interval: Duration,
    turbo: bool,
    enforce_all: bool,
    fps_on: bool,
}

impl Studio {
    pub(crate) fn live(&self, wait: bool) -> Live {
        self.inner.roblox.live(wait)
    }

    /// What a flag goes back to: its `to` value ("server" or "original"), else
    /// the other one while that isn't known, else (`guess`) the engine default
    /// for the name.
    pub(crate) fn reset_value(&self, f: &UserFlag, known: &KnownFlags, to: &str, guess: bool) -> Option<Back> {
        let text = live_type(f) == FlagType::String;
        let server = self.inner.server.lock().get(f.clean_name()).map(|v| v.0);
        let server = server.filter(|v| text || !v.is_empty()).map(|v| (v, "server"));
        let original = |v: &str| (v.to_string(), "original");
        let builtin = known.scanned_original(&f.name).filter(|v| text || !v.is_empty()).map(original);
        let kept = f.original_value.as_deref().filter(|v| !v.is_empty()).map(original);
        // Held by the game before the first write: most likely the server's.
        let before = kept.clone().filter(|_| f.original_captured);
        let found = if to == "original" { builtin.or(server) } else { server.or(before).or(builtin) };
        let default = || Some(get_default_value(&f.name)).filter(|v| guess && !v.is_empty()).map(original);
        found.or(kept).or_else(default)
    }

    pub(crate) fn sync_flag_list(&self, live: &dyn LiveFlags) {
        let have = self.known().build().map(str::to_string);
        if have.as_deref() != Some(live.build()) {
            if let Some(d) = self.inner.roblox.read_flag_list(have.as_deref()) {
                self.use_flag_list(&d);
            }
        }
    }

    // Roblox overwrites flags with the settings it downloads shortly after it
    // starts; writing earlier would be undone. False: write nothing.
    fn wait_for_server(&self, live: &dyn LiveFlags) -> bool {
        let (on, names) = {
            let st = self.inner.state.lock();
            (
                st.settings.bool("wait_for_server_settings", true),
                st.flags.iter().map(|f| f.name.clone()).collect::<Vec<_>>(),
            )
        };
        if !on {
            return true;
        }
        let shown = std::cell::Cell::new(false);
        let on_wait = |left: Duration| {
            if !shown.replace(true) {
                self.console().info(format!(
                    "[*] Waiting for Roblox to load its server settings before writing flags (at most {}s more)...",
                    left.as_secs_f64().round()
                ));
            }
        };
        match self.wait_until_loaded(live, &names, &on_wait) {
            Loaded::Closed => {
                self.console().warn("[*] Roblox closed before it finished loading. Your flags are saved to its settings file for next time.");
                false
            }
            Loaded::Paused => {
                self.console().warn("[*] Flags were turned off while waiting for Roblox to load: nothing was written.");
                false
            }
            Loaded::Yes(how, waited) => {
                if shown.get() || waited >= Duration::from_secs(1) {
                    if how == "seen" {
                        self.console().ok(format!(
                            "[+] Roblox loaded its server settings ({:.1}s): writing flags now.",
                            waited.as_secs_f64()
                        ));
                    } else {
                        self.console().ok(format!(
                            "[+] Roblox has been running {}s, so its server settings are in: writing flags now.",
                            SERVER_SETTLE.as_secs()
                        ));
                    }
                }
                true
            }
        }
    }

    pub(crate) fn apply_live(&self) -> LiveApply {
        let c = match self.live(true) {
            Live::NotRunning => return LiveApply::NotRunning,
            Live::Unavailable(why) => {
                self.inner.live.lock().owed = true;
                self.console().warn(format!(
                    "[!] Not written into the running game — {why}. Saved to Roblox's settings file; writing into the game resumes once Bunny Fast Flag Manager has read this Roblox version."
                ));
                return LiveApply::Skipped;
            }
            Live::Ready(c) => c,
        };
        self.sync_flag_list(&*c);
        if !self.wait_for_server(&*c) {
            return LiveApply::Skipped;
        }
        let known = self.known();
        self.inner.live.lock().unwritable.clear();
        let (mut ok, mut fail, mut skip, mut reverted, mut json_only, mut captured) = (0, 0, 0, 0, 0, false);
        let mut log = Vec::new();
        let (total, enabled) = {
            let mut st = self.inner.state.lock();
            let (fps_on, to) = (st.settings.fps_unlocker_enabled(), st.settings.reset_target());
            let total = st.flags.len();
            let enabled = st.flags.iter().filter(|f| f.enabled).count();
            for f in st.flags.iter_mut() {
                let name = f.name.clone();
                if fps_on && is_fps_flag(&name) {
                    if f.enabled {
                        f.status = Some("success".into());
                    }
                    continue;
                }
                if is_log(&name, &known) {
                    if f.enabled {
                        let s = status_without_live(f, &known);
                        if s == "json_only" {
                            json_only += 1;
                        } else {
                            skip += 1;
                        }
                        f.status = Some(s.into());
                    }
                    continue;
                }
                let ty = live_type(f);
                let (res, value) = if f.enabled {
                    if !f.original_captured && !c.was_written(&name) && c.fits(&name, ty) {
                        if let Some(cur) = c.read(&name, ty).filter(|cur| should_write(Some(cur), &f.value, ty)) {
                            f.original_value = Some(cur);
                            f.original_captured = true;
                            captured = true;
                        }
                    }
                    (c.write(&name, ty, &f.value), f.value.clone())
                } else if f.live && c.was_written(&name) {
                    match self.reset_value(f, &known, to, false) {
                        Some((v, _)) => (c.write(&name, ty, &v), v),
                        None => (LiveWrite::NoAddress, String::new()),
                    }
                } else {
                    f.status = None;
                    continue;
                };
                match res {
                    LiveWrite::Done if f.enabled => {
                        ok += 1;
                        f.live = true;
                        f.status = Some("success".into());
                        log.push((format!("[+] Set {name} = {value} in the running game"), MEM_OK));
                    }
                    LiveWrite::Done => {
                        reverted += 1;
                        f.live = false;
                        f.status = None;
                        log.push((format!("[+] Put {name} back to {value} in the running game"), MEM_OK));
                    }
                    _ if !f.enabled => f.status = None,
                    LiveWrite::NoAddress => {
                        skip += 1;
                        f.status = Some(status_without_live(f, &known).into());
                        log.push((format!("[·] SKIP: {name} (type={ty}) — no live address found"), GREY));
                    }
                    LiveWrite::JsonOnly(why) => {
                        let s = status_without_live(f, &known);
                        f.status = Some(s.into());
                        if s == "json_only" {
                            json_only += 1;
                            log.push((format!("[·] JSON-ONLY: {name} ({ty}) — {why}"), JSON_ONLY));
                        } else {
                            fail += 1;
                            log.push((
                                format!(
                                    "[-] Not applied: {name} — it can't be changed while Roblox runs ({why}), and Roblox won't load it from its settings file"
                                ),
                                NOT_APPLIED,
                            ));
                        }
                    }
                    LiveWrite::Stale(e) | LiveWrite::Failed(e) => {
                        fail += 1;
                        f.status = Some("failed".into());
                        log.push((
                            format!("[-] Couldn't set {name} in the running game — {e}"),
                            fs_core::console::ERROR,
                        ));
                    }
                }
            }
            (total, enabled)
        };
        for (line, color) in log {
            self.console().log(line, color);
        }
        if captured {
            self.save_flags();
        }
        self.console().log(
            format!(
                "[=] Injection Result: {ok}/{enabled} flags APPLIED via memory. ({json_only} JSON-only, {reverted} reverted, {skip} skipped, {fail} failed)."
            ),
            if fail == 0 { MEM_OK } else { [200, 200, 100] },
        );
        if total > enabled {
            self.console().log(
                format!(
                    "[·] Information: {} flags in your list are currently DISABLED and were ignored.",
                    total - enabled
                ),
                [150, 150, 150],
            );
        }
        {
            let mut ls = self.inner.live.lock();
            ls.applied_pid = Some(c.pid());
            ls.owed = false;
        }
        self.lock_live(c);
        LiveApply::Done
    }

    /// Lock every enabled flag against Roblox's own reloads, in the background.
    fn lock_live(&self, c: Arc<dyn LiveFlags>) {
        let names: Vec<String> =
            self.inner.state.lock().flags.iter().filter(|f| f.enabled).map(|f| f.name.clone()).collect();
        if names.is_empty() {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let Some(r) = c.lock(&names) else { return };
            if r.total == 0 {
                return;
            }
            if r.cached {
                me.console().log(
                    format!("[+] Reset protection: all {0} flags were already protected", r.total),
                    [100, 200, 255],
                );
                return;
            }
            let covered = r.new + r.already;
            let missing = r.total - covered;
            let tag = match r.aborted {
                Some("timeout") if missing > 0 => " (ran out of time)",
                Some("process_gone") => " (Roblox closed)",
                _ if covered == 0 && r.found == 0 => " (Roblox hasn't loaded them yet)",
                _ => "",
            };
            me.console().log(
                format!(
                    "[+] Reset protection: {covered}/{} flags protected from Roblox resetting them, {:.1}s ({} new, {} already, {missing} not loaded yet){tag}",
                    r.total, r.secs, r.new, r.already
                ),
                if covered > 0 { [100, 200, 255] } else { [200, 180, 100] },
            );
        });
    }

    /// Every second: look for string-backed flags Roblox registered late
    /// (the session throttles it); every 30 s put back locks Roblox reset;
    /// pick up a flag list that gained flags.
    fn upkeep(&self) {
        if let Some(d) = self.inner.roblox.flag_list_update() {
            self.use_flag_list(&d);
        }
        let (applied, due) = {
            let mut ls = self.inner.live.lock();
            let applied = ls.applied_pid.is_some();
            let due = applied && ls.relock_at.is_none_or(|t| t.elapsed() >= RELOCK_EVERY);
            if due {
                ls.relock_at = Some(Instant::now());
            }
            (applied, due)
        };
        if !applied {
            return;
        }
        if let Live::Ready(c) = self.live(false) {
            if due {
                let n = c.relock();
                if n > 0 {
                    self.console().log(
                        format!("[+] Roblox removed the reset protection from {n} flag(s) — protected them again"),
                        [180, 200, 100],
                    );
                }
            }
            self.log_found(c.rewalk());
            self.note_game_flags(&*c);
        }
    }

    pub(crate) fn log_found(&self, found: usize) {
        if found > 0 {
            self.console()
                .ok(format!("[+] Found {found} more flags in the running game that Roblox added after it started"));
        }
    }

    /// The client couldn't be opened for the last apply: do it once it can be.
    pub(crate) fn apply_owed(&self) {
        let off = self.inner.state.lock().settings.killswitch_active();
        if off || !self.inner.live.lock().owed || self.inner.apply.lock().running {
            return;
        }
        if let Live::Ready(_) = self.live(false) {
            self.inner.live.lock().owed = false;
            self.console().info("[*] The running game can be read now: writing your flags into it...");
            self.inject_with(false, true);
        }
    }

    fn fire_scheduled(&self) {
        let due = {
            let mut ls = self.inner.live.lock();
            match ls.scheduled {
                Some((pid, at)) if Instant::now() >= at => {
                    ls.scheduled = None;
                    Some(pid)
                }
                _ => None,
            }
        };
        let Some(pid) = due else { return };
        if self.inner.roblox.running_pid() != Some(pid) {
            return;
        }
        if self.inner.state.lock().settings.killswitch_active() {
            self.console()
                .info(format!("[*] Scheduled Apply: applying now (PID {pid}) — flags were off, turning them on..."));
            self.restore_flags();
        } else {
            self.console().info(format!("[*] Scheduled Apply: applying now (PID {pid})"));
            self.inject_with(true, true);
        }
    }

    /// Flags off: put Roblox's values back in the running client and stop
    /// keeping flags set. `None` when Roblox can't be written.
    pub(crate) fn revert_all_live(&self, flags: &[UserFlag]) -> Option<usize> {
        {
            let mut ls = self.inner.live.lock();
            (ls.applied_pid, ls.owed) = (None, false);
        }
        let Live::Ready(c) = self.live(true) else { return None };
        let (done, stuck) = {
            let st = self.inner.state.lock();
            self.inner.edits.fetch_add(1, Ordering::AcqRel);
            self.put_back(&st, &*c, flags.iter(), None)
        };
        self.keep_back(c, flags.to_vec(), None);
        self.log_stuck(&stuck);
        Some(done.len())
    }

    /// Change the user's list. A flag that is no longer on in it gives the
    /// running client Roblox's value back at once: `pick` ("server" or
    /// "original"), else what the "Reset flags to" setting says.
    pub(crate) fn change_list(
        &self,
        pick: Option<&'static str>,
        change: impl FnOnce(&mut Vec<UserFlag>),
    ) -> Vec<(String, Back)> {
        let live = self.live(false);
        let mut st = self.inner.state.lock();
        let before = st.flags.clone();
        change(&mut st.flags);
        self.inner.edits.fetch_add(1, Ordering::AcqRel);
        let old: HashMap<&str, &UserFlag> = before.iter().map(|f| (f.clean_name(), f)).collect();
        for f in &mut st.flags {
            let Some(o) = old.get(f.clean_name()) else { continue };
            f.live = o.live;
            if o.original_captured {
                f.original_value.clone_from(&o.original_value);
                f.original_captured = true;
            }
        }
        let on: HashSet<&str> = st.flags.iter().filter(|f| f.enabled).map(UserFlag::clean_name).collect();
        let gone: Vec<UserFlag> =
            before.iter().filter(|f| (f.enabled || f.live) && !on.contains(f.clean_name())).cloned().collect();
        let c = match live {
            Live::Ready(c) if !gone.is_empty() => c,
            Live::Unavailable(why) if !gone.is_empty() => {
                self.console().warn(format!(
                    "[!] {} removed flag(s) may keep your value until Roblox restarts: {why}",
                    gone.len()
                ));
                return Vec::new();
            }
            _ => return Vec::new(),
        };
        let (done, stuck) = self.put_back(&st, &*c, gone.iter(), pick);
        for f in st.flags.iter_mut().filter(|f| f.live && !f.enabled) {
            f.live = !done.iter().any(|(name, _)| clean_flag_name(name) == f.clean_name());
        }
        drop(st);
        self.keep_back(c, gone, pick);
        match &done[..] {
            [] => {}
            [(name, (value, _))] => {
                self.console().ok(format!("[+] Put {name} back to {value} in the running game"));
            }
            all => {
                self.console().ok(format!("[+] Put {} flags back to Roblox's values in the running game", all.len()));
            }
        }
        self.log_stuck(&stuck);
        done
    }

    /// Give the running client Roblox's value for each of `flags` that holds
    /// the user's. Returns those, and the names it couldn't do it for.
    fn put_back<'a>(
        &self,
        st: &State,
        c: &dyn LiveFlags,
        flags: impl Iterator<Item = &'a UserFlag>,
        pick: Option<&str>,
    ) -> (Vec<(String, Back)>, Vec<String>) {
        let (fps_on, to) = (st.settings.fps_unlocker_enabled(), pick.unwrap_or(st.settings.reset_target()));
        let (mut done, mut stuck) = (Vec::new(), Vec::new());
        for f in flags.filter(|f| f.enabled || f.live) {
            let ty = live_type(f);
            if fps_on && is_fps_flag(&f.name) || is_log(&f.name, &st.known) || !c.fits(&f.name, ty) {
                continue;
            }
            // Written here, or read by Roblox from its settings file. Any
            // other value is Roblox's own: left alone unless the user picked one.
            if pick.is_none() && !c.was_written(&f.name) && !holds(c, f) {
                continue;
            }
            match self.reset_value(f, &st.known, to, true) {
                Some(back) if c.write(&f.name, ty, &back.0) == LiveWrite::Done => done.push((f.name.clone(), back)),
                _ => stuck.push(f.name.clone()),
            }
        }
        (done, stuck)
    }

    /// While Roblox loads, "Write flags before Roblox starts" and its settings
    /// file can set the user's values again: put `gone` back until it has loaded.
    fn keep_back(&self, c: Arc<dyn LiveFlags>, gone: Vec<UserFlag>, pick: Option<&'static str>) {
        if gone.is_empty() || !loading(&*c) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            while loading(&*c) {
                std::thread::sleep(KEEP_BACK_EVERY);
                let st = me.inner.state.lock();
                let on: HashSet<&str> = st.flags.iter().filter(|f| f.enabled).map(UserFlag::clean_name).collect();
                let again = gone.iter().filter(|f| !on.contains(f.clean_name()) && holds(&*c, f));
                me.put_back(&st, &*c, again, pick);
            }
        });
    }

    fn log_stuck(&self, names: &[String]) {
        if names.is_empty() {
            return;
        }
        let more = if names.len() > 3 { format!(", +{}", names.len() - 3) } else { String::new() };
        self.console().warn(format!(
            "[!] Your value stays in the running game until Roblox restarts: {}{more}",
            names[..names.len().min(3)].join(", ")
        ));
    }

    /// Watches for Roblox (Auto Apply on a new client) and keeps applied
    /// flags set while it runs. Once per app.
    pub fn start_live_loop(&self) {
        if self.inner.live_loop.swap(true, Ordering::AcqRel) {
            return;
        }
        let weak = Arc::downgrade(&self.inner);
        std::thread::spawn(move || {
            let mut cfg: Option<(LoopCfg, Instant)> = None;
            let mut pid_at: Option<Instant> = None;
            let mut last_log: Option<Instant> = None;
            let mut full_at: Option<Instant> = None;
            let mut edits = 0;
            loop {
                let pause = {
                    let Some(inner) = weak.upgrade() else { return };
                    let me = Studio { inner };
                    let c = match cfg {
                        Some((c, at)) if at.elapsed() < SETTINGS_RELOAD => c,
                        _ => {
                            let c = me.loop_cfg();
                            if cfg.is_none() {
                                let mode = if c.turbo { "Turbo (instant)" } else { "Watchdog (efficient)" };
                                me.console().log(format!("[*] Flag enforcement: {mode}"), [150, 150, 255]);
                            }
                            cfg = Some((c, Instant::now()));
                            c
                        }
                    };
                    if pid_at.is_none_or(|t| t.elapsed() >= PID_CHECK) {
                        pid_at = Some(Instant::now());
                        me.watch_pid();
                        me.apply_owed();
                        me.fire_scheduled();
                        me.fps_tick();
                        me.fps_live_tick();
                        me.upkeep();
                    }
                    let full = c.enforce_all && (!c.turbo || full_at.is_none_or(|t| t.elapsed() >= TURBO_FULL));
                    if full {
                        full_at = Some(Instant::now());
                    }
                    let n = me.enforce(c, full, &mut edits);
                    if n > 0 && last_log.is_none_or(|t| t.elapsed() >= ENFORCE_LOG_EVERY) {
                        last_log = Some(Instant::now());
                        me.console().ok(format!("[+] Roblox changed {n} of your flags back — set them again"));
                    }
                    if c.turbo {
                        TURBO_TICK
                    } else {
                        c.interval
                    }
                };
                std::thread::sleep(pause);
            }
        });
    }

    pub(crate) fn loop_cfg(&self) -> LoopCfg {
        let st = self.inner.state.lock();
        let s = &st.settings;
        let secs = s.get("watchdog_interval").and_then(Value::as_f64).unwrap_or(5.0).clamp(0.5, 600.0);
        LoopCfg {
            interval: Duration::from_secs_f64(secs),
            turbo: s.str("enforcement_mode", "turbo") == "turbo",
            enforce_all: s.bool("enforce_all_flags", true),
            fps_on: s.fps_unlocker_enabled(),
        }
    }

    pub(crate) fn watch_pid(&self) {
        let pid = self.inner.roblox.running_pid();
        {
            let mut ls = self.inner.live.lock();
            if ls.seen_pid == pid {
                return;
            }
            ls.new_client(pid);
        }
        let Some(pid) = pid else { return };
        let (auto, paused, any, delay) = {
            let st = self.inner.state.lock();
            let delay =
                st.settings.get("scheduled_apply_delay").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 60.0);
            (st.settings.auto_apply(), st.settings.killswitch_active(), !st.flags.is_empty(), delay as u64)
        };
        if !auto || !any {
            return;
        }
        if delay > 0 {
            self.inner.live.lock().scheduled = Some((pid, Instant::now() + Duration::from_secs(delay)));
            self.console().info(format!("[*] Scheduled Apply: waiting {delay}s before applying (PID {pid})..."));
            return;
        }
        if paused {
            self.console().info(format!(
                "[*] Auto Apply: Roblox started (PID {pid}) — flags were off, turning them on and applying..."
            ));
            self.restore_flags();
        } else {
            self.console().info(format!("[*] Auto Apply: Roblox started (PID {pid}) — applying your flags..."));
            self.inject(true);
        }
    }

    // Roblox puts some flags back on its own (dynamic DF flags most of all).
    // Only those are written again: Turbo looks at dynamic flags every 50 ms
    // and at the others on a `full` pass, the watchdog at all every interval.
    // `seen` is the user's last change that a pass took in: the write after a
    // new one is theirs and isn't counted.
    pub(crate) fn enforce(&self, cfg: LoopCfg, full: bool, seen: &mut u32) -> usize {
        if self.inner.apply.lock().running {
            return 0;
        }
        let edits = self.inner.edits.load(Ordering::Acquire);
        let (applied, skip) = {
            let ls = self.inner.live.lock();
            let Some(applied) = ls.applied_pid else { return 0 };
            (applied, ls.unwritable.clone())
        };
        let known = self.known();
        let list: Vec<(String, String, FlagType)> = {
            let st = self.inner.state.lock();
            if st.settings.killswitch_active() {
                return 0;
            }
            st.flags
                .iter()
                .filter(|f| {
                    f.enabled
                        && f.ty != "string"
                        && !skip.contains(&f.name)
                        && !is_log(&f.name, &known)
                        && !(cfg.fps_on && is_fps_flag(&f.name))
                        && (full || is_dynamic(&f.name, &known))
                })
                .map(|f| (f.name.clone(), f.value.clone(), live_type(f)))
                .collect()
        };
        if list.is_empty() {
            return 0;
        }
        let Live::Ready(c) = self.live(false) else { return 0 };
        if c.pid() != applied {
            return 0;
        }
        let (mut again, mut locked) = (Vec::new(), Vec::new());
        for (name, value, ty) in list {
            if !c.fits(&name, ty) {
                continue;
            }
            let now = c.read(&name, ty);
            if !should_write(now.as_deref(), &value, ty) {
                continue;
            }
            // The flag may have left the list since, with Roblox's value put
            // back: that counts `edits` up under this lock.
            let _list = self.inner.state.lock();
            if self.inner.edits.load(Ordering::Acquire) != edits {
                break;
            }
            match c.write(&name, ty, &value) {
                LiveWrite::Done if now.is_some() => again.push(name),
                LiveWrite::Done => {}
                LiveWrite::JsonOnly(_) | LiveWrite::Stale(_) | LiveWrite::NoAddress => locked.push(name),
                LiveWrite::Failed(_) => {}
            }
        }
        if *seen != edits || self.inner.edits.load(Ordering::Acquire) != edits {
            again.clear();
        }
        if full || !cfg.enforce_all {
            *seen = edits;
        }
        let n = again.len();
        if n > 0 || !locked.is_empty() {
            let mut ls = self.inner.live.lock();
            ls.unwritable.extend(locked);
            for name in again {
                *ls.set_again.entry(name).or_default() += 1;
            }
        }
        n
    }

    /// Write one flag's configured value into the running client now (Browser).
    pub fn apply_one_live(&self, name: &str) -> Value {
        let c = match self.live(true) {
            Live::NotRunning => return json!({"ok": false, "reason": "not_attached"}),
            Live::Unavailable(why) => return json!({"ok": false, "reason": "gated", "message": why}),
            Live::Ready(c) => c,
        };
        if self.inner.apply.lock().running {
            return json!({"ok": false, "reason": "busy"});
        }
        let mut st = self.inner.state.lock();
        if is_log(name, &st.known) {
            return json!({"ok": false, "reason": "json_only_type"});
        }
        // It may be gone or off by now: opening the client can take a while.
        let Some(f) = st.flags.iter_mut().find(|f| f.name == name && f.enabled) else {
            return json!({"ok": false, "reason": "not_found"});
        };
        let ty = live_type(f);
        let res = c.write(name, ty, &f.value);
        let verified = res == LiveWrite::Done && !should_write(c.read(name, ty).as_deref(), &f.value, ty);
        match &res {
            LiveWrite::Done => (f.status, f.live) = (Some("success".into()), true),
            LiveWrite::Stale(_) | LiveWrite::Failed(_) => f.status = Some("failed".into()),
            _ => {}
        }
        drop(st);
        match res {
            LiveWrite::Done => {
                self.inner.live.lock().applied_pid = Some(c.pid());
                json!({"ok": true, "reason": "written", "verified": verified})
            }
            LiveWrite::JsonOnly(_) => json!({"ok": false, "reason": "json_only_type"}),
            LiveWrite::NoAddress => json!({"ok": false, "reason": "no_address"}),
            LiveWrite::Stale(_) | LiveWrite::Failed(_) => json!({"ok": false, "reason": "write_failed"}),
        }
    }

    /// Write `value` over the flag in the running client: whether it reads back
    /// the same, or why it wasn't written.
    fn write_back(&self, f: &UserFlag, value: &str) -> Result<bool, String> {
        let (known, fps_on, off) = {
            let st = self.inner.state.lock();
            (st.known.clone(), st.settings.fps_unlocker_enabled(), st.settings.killswitch_active())
        };
        if off {
            return Err("your flags are off".into());
        }
        if fps_on && is_fps_flag(&f.name) {
            return Err("the FPS cap in Settings sets the frame rate".into());
        }
        if is_log(&f.name, &known) {
            return Err("Roblox reads log levels only when it starts".into());
        }
        let c = match self.live(true) {
            Live::Ready(c) => c,
            Live::NotRunning => return Err("Roblox isn't running".into()),
            Live::Unavailable(why) => return Err(why),
        };
        let ty = live_type(f);
        match c.write(&f.name, ty, value) {
            LiveWrite::Done => {}
            LiveWrite::NoAddress => return Err("it isn't in the running game".into()),
            LiveWrite::JsonOnly(why) | LiveWrite::Stale(why) | LiveWrite::Failed(why) => return Err(why),
        }
        if let Some(t) = self.inner.state.lock().flags.iter_mut().find(|t| t.name == f.name) {
            t.live = t.enabled;
        }
        Ok(!should_write(c.read(&f.name, ty).as_deref(), value, ty))
    }

    /// The flag a reset is for, and what it goes back to: `target`, else the
    /// "Reset flags to" setting.
    fn reset_of(&self, name: &str, target: Option<&str>) -> Option<(UserFlag, &'static str, Option<Back>)> {
        let (f, to, known) = {
            let st = self.inner.state.lock();
            let f = st.flags.iter().find(|f| f.name == name)?.clone();
            let to = match target {
                Some("server") => "server",
                Some("original") => "original",
                _ => st.settings.reset_target(),
            };
            (f, to, st.known.clone())
        };
        let back = self.reset_value(&f, &known, to, true);
        Some((f, to, back))
    }

    /// Editor › Reset to Server / Original: the flag takes that value, in the
    /// list and in the running client.
    pub fn revert_flag_to_original(&self, name: &str, target: Option<&str>) -> Value {
        let Some((f, to, back)) = self.reset_of(name, target) else {
            self.console().warn(format!("[*] {name} is not in your configuration."));
            return json!({"ok": false, "reason": "not_found"});
        };
        let Some((value, source)) = back else {
            self.console().warn(format!("[*] {name}: Roblox's own value isn't known, so it can't be reset."));
            return json!({"ok": false, "reason": "no_original"});
        };
        self.snapshot(&format!("Before resetting {name}"));
        if let Some(t) = self.inner.state.lock().flags.iter_mut().find(|t| t.name == name) {
            t.value.clone_from(&value);
        }
        self.save_flags();
        let live = self.write_back(&f, &value);
        let other = if source == to { String::new() } else { format!(" (its {to} value isn't known)") };
        let what = format!("Reset {name} to its {source} value {value}{other}");
        match &live {
            Ok(true) => self.console().ok(format!("[+] {what} — verified in the running game")),
            Ok(false) => self.console().warn(format!("[!] {what}, but Roblox may have changed it again")),
            Err(why) => self.console().info(format!("[*] {what} — only in your list: {why}")),
        }
        self.apply_if_auto();
        self.emit(crate::UiEvent::Refresh);
        json!({"ok": true, "value": value, "source": source, "written": live.is_ok(), "verified": live == Ok(true)})
    }

    /// Browser › Reset: drop the flag, and put its value back in the running
    /// client.
    pub fn browser_reset(&self, name: &str, target: Option<&str>) -> Value {
        let clean = clean_flag_name(name);
        let full = self.inner.state.lock().flags.iter().find(|f| f.clean_name() == clean).map(|f| f.name.clone());
        let Some(full) = full else {
            return json!({"ok": true, "reverted": false});
        };
        let pick = target.map(|t| if t == "original" { "original" } else { "server" });
        let back = self.take_out(&[full], pick).back.pop();
        let (value, source) = back.map(|b| b.1).unzip();
        json!({"ok": true, "reverted": value.is_some(), "value": value, "source": source})
    }

    /// The Browser's live chip, and a reader for current values.
    pub(crate) fn browser_live(&self, paused: bool) -> (Value, Option<Arc<dyn LiveFlags>>) {
        match self.live(false) {
            Live::NotRunning => (
                json!({"attached": false, "readable": false, "gated": false, "json_only": false, "reason": "", "paused": paused}),
                None,
            ),
            Live::Unavailable(why) => (
                json!({"attached": true, "readable": false, "gated": true, "json_only": false, "reason": why, "paused": paused}),
                None,
            ),
            Live::Ready(c) => (
                json!({"attached": true, "readable": true, "gated": false, "json_only": false, "reason": "", "paused": paused}),
                Some(c),
            ),
        }
    }
}
