use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use fs_dumper::{Dumper, AUTO_BUDGET};
use fs_fetch::roblox::Production;
use fs_live::{early, Session};
use fs_roblox::{clientapp, fps, install::Install, launch, process, PLAYER_PROCESS};
use fs_service::fs_core::build::build_of;
use fs_service::fs_core::console::Console;
use fs_service::fs_core::names::{clean_flag_name, FlagType};
use fs_service::{EarlyPlan, Live, LiveFlags, LiveWrite, LockResult, RobloxPort};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};

/// How long a live session is trusted before checking Roblox still runs.
const PID_RECHECK: Duration = Duration::from_secs(1);
/// How long a failed open is remembered before trying again.
const RETRY_OPEN: Duration = Duration::from_secs(5);
const READ_WAIT: Duration = Duration::from_secs(30);
/// Share of built-in numbers a client must hold for the exe's list to be used on it.
const MIN_BUILTIN_SHARE: f64 = 0.5;

/// Client, when it was opened, and the session unless that failed.
type Bare = (u32, Instant, Option<Arc<LiveSession>>);

/// [`RobloxPort`] backed by the real machine.
pub struct SystemRoblox {
    install: Option<Install>,
    dumper: Arc<Dumper>,
    console: Arc<Console>,
    live: Mutex<Option<(Arc<LiveSession>, Instant)>>,
    failed: Mutex<Option<(u32, String, Instant)>>,
    /// The flags in the exe of a build whose running client couldn't be read.
    exe_list: Mutex<Option<(String, Option<Arc<Value>>)>>,
    /// A session without flags, for the frame limiter while there is no other.
    bare: Mutex<Option<Bare>>,
    latest: Arc<Mutex<Latest>>,
    guards: Arc<AtomicUsize>,
    list_changed: Arc<AtomicBool>,
}

#[derive(Default)]
struct Latest {
    build: Option<Production>,
    at: Option<Instant>,
    busy: bool,
}

impl SystemRoblox {
    pub fn new(data_root: &Path, console: Arc<Console>) -> Self {
        Self {
            install: Install::system(),
            dumper: Arc::new(Dumper::new(data_root, console.clone())),
            console,
            live: Mutex::new(None),
            failed: Mutex::new(None),
            exe_list: Mutex::new(None),
            bare: Mutex::new(None),
            latest: Arc::default(),
            guards: Arc::default(),
            list_changed: Arc::default(),
        }
    }

    pub fn set_latest(&self, build: Production) {
        let mut l = self.latest.lock();
        (l.build, l.at) = (Some(build), Some(Instant::now()));
    }

    /// Wait (up to `max`) for "Write flags before Roblox starts" guards to end.
    pub fn wait_guards(&self, max: Duration) {
        let t0 = Instant::now();
        while self.guards.load(Ordering::SeqCst) > 0 && t0.elapsed() < max {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// The build to start: the latest production build when it's installed,
    /// else the newest one there is.
    fn launch_dir(&self) -> Option<PathBuf> {
        let install = self.install.as_ref()?;
        let latest = self.latest.lock().build.clone().or_else(fs_fetch::roblox::latest_production);
        latest
            .map(|b| install.download_versions_root().join(b.guid))
            .filter(|d| d.join(PLAYER_PROCESS).is_file())
            .or_else(|| install.current_version_dir())
    }

    /// Set the plan in the suspended child; returns what the guard keeps.
    fn early_write(
        &self,
        child: &fs_win::Child,
        saved: &Value,
        plan: Vec<early::Entry>,
    ) -> Option<(usize, Vec<early::Entry>)> {
        const TAG: &str = "Write flags before Roblox starts";
        let p = child.process();
        let Some(base) = p.image_base() else {
            self.console.warn(format!("[!] {TAG}: skipped — couldn't find Roblox in memory"));
            return None;
        };
        let (kept, written, odd) = match early::prewrite(p, base, saved, plan) {
            early::Prewrite::NoFit => {
                self.console.warn(format!(
                    "[!] {TAG}: skipped — the saved flag list is for another Roblox version; Bunny Fast Flag Manager reads it again once Roblox runs"
                ));
                return None;
            }
            early::Prewrite::Done { kept, written, odd } => (kept, written, odd),
        };
        if written == 0 {
            self.console.info(format!("[*] {TAG}: nothing to set before it ran"));
            return None;
        }
        let names: Vec<&str> = kept.iter().take(3).map(|e| e.name.as_str()).collect();
        let more = if kept.len() > 3 { format!(", +{}", kept.len() - 3) } else { String::new() };
        self.console.ok(format!("[+] {TAG}: {written} flag(s) set before it ran ({}{more})", names.join(", ")));
        if odd > 0 {
            self.console.info(format!("    {odd} flag(s) held an unexpected value and were left to the normal apply"));
        }
        self.dumper.mark_pid_written(child.pid());
        Some((base, kept))
    }

    /// Keep the early-written values through Roblox's own settings load. Uses
    /// the creation handle: later opens get fewer rights once Roblox protects itself.
    fn guard(&self, p: fs_win::Process, base: usize, kept: Vec<early::Entry>, watch: Vec<early::Entry>) {
        const TAG: &str = "Write flags before Roblox starts";
        let (console, guards) = (self.console.clone(), self.guards.clone());
        guards.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            let end = early::guard(&p, base, &kept, &watch, early::LOAD_MAX, early::HOLD);
            if end.closed {
                console.warn(format!("[!] {TAG}: Roblox closed before it finished loading"));
            } else if end.rewritten > 0 {
                console
                    .ok(format!("[+] {TAG}: kept {} flag(s) after Roblox loaded its server settings", end.rewritten));
            }
            guards.fetch_sub(1, Ordering::SeqCst);
        });
    }

    fn with<T>(&self, f: impl FnOnce(&Install) -> T, none: T) -> T {
        self.install.as_ref().map_or(none, f)
    }

    /// The flags in the running exe, once reading the client itself failed.
    fn exe_fallback(&self, pid: u32, build: &str) -> Option<Arc<Value>> {
        if !self.dumper.has_failed(pid) {
            return None;
        }
        let mut held = self.exe_list.lock();
        if held.as_ref().is_none_or(|(b, _)| b != build) {
            let exe = process::running_version_dir()?.join(PLAYER_PROCESS);
            *held = Some((build.to_string(), self.dumper.read_exe(&exe, build).map(Arc::new)));
        }
        held.as_ref()?.1.clone()
    }

    fn session(&self, s: Session, partial: bool) -> LiveSession {
        LiveSession {
            s,
            partial,
            dumper: self.dumper.clone(),
            wrote: AtomicBool::new(false),
            written: Mutex::default(),
            list_changed: self.list_changed.clone(),
        }
    }

    fn open_live(&self, pid: u32, wait: bool) -> Result<Arc<LiveSession>, String> {
        let (_, build) =
            Dumper::running_build().filter(|(p, _)| *p == pid).ok_or("can't see which Roblox version is running")?;
        let mut dump = self.dumper.saved_for_build(&build);
        if dump.is_none() && wait {
            if self.dumper.is_running() {
                let t0 = Instant::now();
                while self.dumper.is_running() && t0.elapsed() < READ_WAIT {
                    std::thread::sleep(Duration::from_millis(100));
                }
            } else if self.dumper.can_retry(pid) {
                self.dumper.run_scan(Some(pid), AUTO_BUDGET, "auto, before writing", self.version_string());
            }
            dump = self.dumper.saved_for_build(&build);
        }
        let partial = dump.is_none();
        let dump = dump
            .map(Arc::new)
            .or_else(|| self.exe_fallback(pid, &build))
            .ok_or_else(|| format!("Bunny Fast Flag Manager hasn't read {build} yet"))?;
        let t0 = Instant::now();
        let s = Session::attach(pid, &dump)?;
        if partial && s.builtin_share(&dump).is_none_or(|n| n < MIN_BUILTIN_SHARE) {
            return Err(format!("the flags in the exe of {build} don't match the running game"));
        }
        self.console.ok(format!(
            "[+] Connected to Roblox (PID {pid}): found {} flags in the running game ({} of them text) in {:.2}s",
            s.len(),
            s.text_count(),
            t0.elapsed().as_secs_f64()
        ));
        if partial {
            self.console.warn("[!] Using the flag list in Roblox's exe, as reading the running game failed. Text flags and a few others are missing until that works");
        }
        let live = self.session(s, partial);
        live.merge_late();
        Ok(Arc::new(live))
    }
}

const NO_LOCALAPPDATA: &str = "LOCALAPPDATA is not set";

impl RobloxPort for SystemRoblox {
    fn apply_json(&self, flags: &Map<String, Value>) -> (bool, String) {
        self.with(
            |i| {
                let o = clientapp::apply(i, flags);
                (o.ok, o.message)
            },
            (false, NO_LOCALAPPDATA.into()),
        )
    }
    fn clear_json(&self) -> (bool, String) {
        self.with(
            |i| {
                let o = clientapp::clear(i);
                (o.ok, o.message)
            },
            (false, NO_LOCALAPPDATA.into()),
        )
    }
    fn unlock_fps(&self, cap: i64) -> (bool, String) {
        self.with(|i| fps::unlock(i, cap), (false, NO_LOCALAPPDATA.into()))
    }
    fn fps_file_cap(&self) -> Option<i64> {
        self.with(fps::read_cap, None)
    }
    fn running_pid(&self) -> Option<u32> {
        process::running_pid()
    }
    fn version_string(&self) -> Option<String> {
        self.with(Install::version_string, None)
    }
    fn latest_build(&self) -> Option<String> {
        let mut l = self.latest.lock();
        let ttl = Duration::from_secs(if l.build.is_some() { 300 } else { 30 });
        if !l.busy && l.at.is_none_or(|t| t.elapsed() > ttl) {
            l.busy = true;
            let slot = self.latest.clone();
            std::thread::spawn(move || {
                let build = fs_fetch::roblox::latest_production();
                let mut l = slot.lock();
                (l.build, l.at, l.busy) = (build, Some(Instant::now()), false);
            });
        }
        let latest = l.build.clone()?;
        drop(l);
        Some(latest.named_like(self.version_string().as_deref()))
    }
    fn read_flag_list(&self, have_build: Option<&str>) -> Option<Value> {
        if let Some(r) = self.dumper.watch_once(self.version_string()).filter(|r| r.ok) {
            return r.dump;
        }
        let (_, running) = Dumper::running_build()?;
        if have_build == Some(running.as_str()) {
            return None;
        }
        self.dumper.saved_for_build(&running).or_else(|| {
            // Only for want of any list: the last build's has the text flags too.
            let pid = have_build.is_none().then(process::running_pid)??;
            self.exe_fallback(pid, &running).map(|d| (*d).clone())
        })
    }
    fn launch(&self, args: &str, early: Option<EarlyPlan>) -> Result<u32, String> {
        let dir = self.launch_dir().ok_or("Roblox isn't installed")?;
        let exe = dir.join(PLAYER_PROCESS);
        launch::pin_production_channel();
        let cmdline = format!("\"{}\" {}", exe.display(), launch::rewrite_channel(args));
        let pre = early.and_then(|make| {
            let build = build_of(&exe)?;
            let saved = self.dumper.saved_for_build(&build).or_else(|| self.dumper.read_exe(&exe, &build));
            let Some(saved) = saved else {
                self.console.info(format!(
                    "[*] Write flags before Roblox starts: skipped — Bunny Fast Flag Manager couldn't read {build} yet (it reads it once Roblox runs)"
                ));
                return None;
            };
            let (plan, watch) = make(&saved);
            (!plan.is_empty()).then_some((saved, plan, watch))
        });
        let child = fs_win::spawn(&exe, &cmdline, &dir, pre.is_some()).map_err(|e| e.to_string())?;
        let Some((saved, plan, watch)) = pre else { return Ok(child.pid()) };
        let held = self.early_write(&child, &saved, plan);
        if child.resume().is_err() && child.resume().is_err() {
            let _ = child.process().kill();
            return Err("Roblox couldn't be resumed after the early write".into());
        }
        let pid = child.pid();
        if let Some((base, kept)) = held {
            self.guard(child.into_process(), base, kept, watch);
        }
        Ok(pid)
    }
    fn pid_alive(&self, pid: u32) -> bool {
        fs_win::Process::open(pid, fs_win::Access::Query).is_ok_and(|p| p.alive())
    }
    fn kill_roblox(&self) -> usize {
        process::kill_all()
    }
    fn flag_list_update(&self) -> Option<Value> {
        self.list_changed.swap(false, Ordering::AcqRel).then(|| self.dumper.saved()).flatten()
    }
    fn launch_config_names(&self) -> HashSet<String> {
        let Some(dir) = process::running_version_dir() else { return HashSet::new() };
        std::fs::read_to_string(Install::clientapp_in(&dir))
            .ok()
            .and_then(|t| serde_json::from_str::<Map<String, Value>>(&t).ok())
            .map(|m| m.keys().map(|k| clean_flag_name(k).to_string()).collect())
            .unwrap_or_default()
    }
    fn key_down(&self, vk: u16) -> bool {
        fs_win::key_down(vk)
    }
    fn foreground_pid(&self) -> Option<u32> {
        fs_win::foreground_pid()
    }
    fn live(&self, wait: bool) -> Live {
        if let Some((s, at)) = self.live.lock().as_ref() {
            if at.elapsed() < PID_RECHECK {
                return Live::Ready(s.clone());
            }
        }
        let Some(pid) = process::running_pid() else {
            *self.live.lock() = None;
            return Live::NotRunning;
        };
        {
            let mut cur = self.live.lock();
            match cur.as_mut() {
                Some((s, at)) if s.s.pid() == pid && !(s.partial && !self.dumper.has_failed(pid)) => {
                    *at = Instant::now();
                    return Live::Ready(s.clone());
                }
                _ => *cur = None,
            }
        }
        if let Some((p, why, at)) = self.failed.lock().as_ref() {
            if *p == pid && at.elapsed() < RETRY_OPEN && !wait {
                return Live::Unavailable(why.clone());
            }
        }
        match self.open_live(pid, wait) {
            Ok(s) => {
                *self.failed.lock() = None;
                *self.live.lock() = Some((s.clone(), Instant::now()));
                Live::Ready(s)
            }
            Err(why) => {
                *self.failed.lock() = Some((pid, why.clone(), Instant::now()));
                Live::Unavailable(why)
            }
        }
    }
    fn live_fps(&self) -> Live {
        let why = match self.live(false) {
            Live::Unavailable(why) => why,
            live => {
                *self.bare.lock() = None;
                return live;
            }
        };
        let Some((pid, build)) = Dumper::running_build() else { return Live::Unavailable(why) };
        let mut bare = self.bare.lock();
        if bare.as_ref().is_none_or(|(p, at, s)| *p != pid || (s.is_none() && at.elapsed() > RETRY_OPEN)) {
            let s = Session::attach(pid, &json!({"build": build})).ok();
            *bare = Some((pid, Instant::now(), s.map(|s| Arc::new(self.session(s, true)))));
        }
        match bare.as_ref().and_then(|b| b.2.clone()) {
            Some(s) => Live::Ready(s),
            None => Live::Unavailable(why),
        }
    }
}

/// A live session that tells the reader once this client holds written
/// values, so a later read of it isn't taken as its original values.
struct LiveSession {
    s: Session,
    /// Without the running client's own flag list: replaced once that is read.
    partial: bool,
    dumper: Arc<Dumper>,
    wrote: AtomicBool,
    written: Mutex<HashSet<String>>,
    list_changed: Arc<AtomicBool>,
}

impl LiveSession {
    fn merge_late(&self) {
        let late = self.s.take_late();
        if self.dumper.merge_string_flags(self.s.build(), &late) > 0 {
            self.list_changed.store(true, Ordering::Release);
        }
    }
}

impl LiveFlags for LiveSession {
    fn pid(&self) -> u32 {
        self.s.pid()
    }
    fn build(&self) -> &str {
        self.s.build()
    }
    fn started(&self) -> Option<SystemTime> {
        self.s.started()
    }
    fn has(&self, name: &str) -> bool {
        self.s.slot(name).is_some()
    }
    fn fits(&self, name: &str, ty: FlagType) -> bool {
        self.s.fits(name, ty)
    }
    fn read(&self, name: &str, ty: FlagType) -> Option<String> {
        self.s.read(name, ty)
    }
    fn write(&self, name: &str, ty: FlagType, value: &str) -> LiveWrite {
        let r = self.s.write(name, ty, value);
        if r == LiveWrite::Done {
            self.written.lock().insert(clean_flag_name(name).to_string());
            if !self.wrote.swap(true, Ordering::AcqRel) {
                self.dumper.mark_pid_written(self.s.pid());
            }
        }
        r
    }
    fn was_written(&self, name: &str) -> bool {
        self.written.lock().contains(clean_flag_name(name))
    }
    fn lock(&self, names: &[String]) -> Option<LockResult> {
        let pid = self.s.pid();
        let alive = || fs_win::Process::open(pid, fs_win::Access::Query).is_ok_and(|p| p.alive());
        let r = self.s.lock_flags(names, &alive);
        Some(LockResult {
            total: r.total,
            new: r.new,
            already: r.already,
            found: r.found,
            secs: r.elapsed.as_secs_f64(),
            aborted: r.aborted,
            cached: r.cached,
        })
    }
    fn relock(&self) -> usize {
        self.s.relock()
    }
    fn rewalk(&self) -> usize {
        let n = self.s.rewalk();
        if n > 0 {
            self.merge_late();
        }
        n
    }
    fn game_flags(&self) -> HashSet<String> {
        self.s.game_flags()
    }
    fn frame_delay(&self) -> Option<f64> {
        self.s.frame_delay()
    }
    fn set_frame_delay(&self, delay: f64) -> bool {
        self.s.set_frame_delay(delay)
    }
}
