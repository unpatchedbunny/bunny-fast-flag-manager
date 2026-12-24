//! Reads Roblox's FFlag map out of the running client (read-only) and saves it
//! as `local_offsets.json`. For a build that has not run yet, `exe.rs` reads
//! most of its flags from the exe on disk.
//! Technique from NtReadVirtualMemory/Roblox-FFlag-Dumper, adapted by theo.

mod exe;
pub mod export;
mod mem;
mod originals;
mod scan;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fs_core::build::build_of;
use fs_core::console::{Console, Rgb, ERROR, INFO, OK, WARN};
use fs_core::fileio::{self, Expect, WriteOpts};
use fs_core::names::clean_flag_name;
use parking_lot::Mutex;
use serde_json::{json, Map, Value};

pub use mem::{is_user_ptr, read_any_string, u64_at, LiveMem, Mem};
pub use scan::{game_flags, image_ranges, string_slots, Abort, DEFAULT_KIND_OFF, DEFAULT_TO_VALUE};

pub const DUMPER_VERSION: &str = "ffm-local-1.1";
pub const PLAYER_EXE: &str = "RobloxPlayerBeta.exe";
pub const MANUAL_BUDGET: Duration = Duration::from_secs(120);
pub const AUTO_BUDGET: Duration = Duration::from_secs(25);
const RETRY_DELAYS: [u64; 4] = [30, 60, 180, 600];
pub(crate) const DLOG: Rgb = [150, 200, 255];

#[derive(Debug, Clone, PartialEq)]
pub enum Probe {
    Int { name: String, value: i32 },
    Float { name: String, value: f64 },
}

impl Probe {
    fn int(name: &str, value: i32) -> Self {
        Self::Int { name: name.into(), value }
    }
    pub fn name(&self) -> &str {
        match self {
            Self::Int { name, .. } | Self::Float { name, .. } => name,
        }
    }
    fn value_text(&self) -> String {
        match self {
            Self::Int { value, .. } => value.to_string(),
            Self::Float { value, .. } => value.to_string(),
        }
    }

    fn from_json(v: &Value) -> Option<Self> {
        let name = clean_flag_name(v.get("name")?.as_str()?.trim()).to_string();
        if name.is_empty() {
            return None;
        }
        let ty = v.get("type").and_then(Value::as_str).unwrap_or("int").to_ascii_lowercase();
        let raw = v.get("value")?;
        let num = raw.as_f64().or_else(|| raw.as_str()?.trim().parse().ok())?;
        match ty.as_str() {
            "float" => Some(Self::Float { name, value: num }),
            "int" if !raw.is_boolean() && num.fract() == 0.0 => {
                i32::try_from(num as i64).ok().map(|value| Self::Int { name, value })
            }
            _ => None,
        }
    }
}

/// The client's compiled default, and values Roblox has published for
/// PCDesktopClient unchanged for a long time.
pub fn builtin_probes() -> Vec<Probe> {
    vec![
        Probe::int("BatchThumbnailMinWaitMs", 15),
        Probe::int("CanHideGuiGroupId", 4_358_041),
        Probe::int("VideoWinHwEncoderMinQuickSyncH264ProductVersionLower32", 101_258_265),
        Probe::int("GraphicsVulkanMinDriverVersionPVR", 4_981_305),
        Probe::int("MaxClients", 1023),
        Probe::int("SendGameServerDataMaxLen", 8092),
    ]
}

/// `probes.json` (a list, or `{"probes": [...]}`) overrides the built-in list.
pub fn load_probes(path: &Path, log: &dyn Fn(&str, Rgb)) -> (Vec<Probe>, &'static str) {
    if path.is_file() {
        match fileio::read_json(path, Expect::Any).into_value() {
            Some(raw) => {
                let items = raw.get("probes").cloned().unwrap_or(raw);
                let probes: Vec<Probe> =
                    items.as_array().map(|a| a.iter().filter_map(Probe::from_json).collect()).unwrap_or_default();
                if !probes.is_empty() {
                    return (probes, "probes.json");
                }
                log("[!] probes.json has no valid probes - using built-in list", DLOG);
            }
            None => log("[!] Could not read probes.json - using built-in list", DLOG),
        }
    }
    (builtin_probes(), "built-in")
}

#[derive(Debug, Clone, Default)]
pub struct ScanResult {
    pub ok: bool,
    pub busy: bool,
    pub message: String,
    pub dump: Option<Value>,
}

impl ScanResult {
    fn fail(message: impl Into<String>) -> Self {
        Self { message: message.into(), ..Self::default() }
    }
}

pub struct Dumper {
    root: PathBuf,
    console: Arc<Console>,
    running: AtomicBool,
    cancel: AtomicBool,
    failures: Mutex<HashMap<u32, (usize, Instant)>>,
    originals: originals::Originals,
}

impl Dumper {
    pub fn new(root: impl Into<PathBuf>, console: Arc<Console>) -> Self {
        let root = root.into();
        let originals = originals::Originals::new(root.join("original_values.json"));
        Self {
            root,
            console,
            running: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            failures: Mutex::default(),
            originals,
        }
    }

    pub fn dump_path(&self) -> PathBuf {
        self.root.join("local_offsets.json")
    }

    fn dlog(&self, msg: &str, color: Rgb) {
        self.console.log(format!("[Dumper] {msg}"), color);
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }

    /// Add string-backed flags Roblox registered after the saved read of
    /// `build`, so the flag list shows them. Returns how many were added.
    pub fn merge_string_flags(&self, build: &str, found: &[(String, String)]) -> usize {
        if found.is_empty() || self.is_running() {
            return 0;
        }
        let Some(mut d) = self.saved_for_build(build).filter(|d| d.get("string_vtable").is_some()) else { return 0 };
        let image = d["flags"].as_object().cloned().unwrap_or_default();
        let mut strings = d.get("string_flags").and_then(Value::as_object).cloned().unwrap_or_default();
        let before = strings.len();
        for (name, prefix) in found {
            if !image.contains_key(name) && !strings.contains_key(name) {
                strings.insert(name.clone(), json!(prefix));
            }
        }
        let added = strings.len() - before;
        if added == 0 {
            return 0;
        }
        d["string_count"] = json!(strings.len());
        d["string_flags"] = Value::Object(strings);
        if fileio::atomic_write_json(&self.dump_path(), &d, false, WriteOpts::default()).is_err() {
            return 0;
        }
        self.dlog(&format!("[+] Found {added} new text flags in Roblox - added to the flag list"), DLOG);
        added
    }

    pub fn mark_pid_written(&self, pid: u32) {
        self.originals.mark_written(pid);
    }

    /// Never failed, or its retry pause is over.
    pub fn can_retry(&self, pid: u32) -> bool {
        match self.failures.lock().get(&pid) {
            None => true,
            Some(&(count, at)) => at.elapsed() >= Duration::from_secs(RETRY_DELAYS[count.min(RETRY_DELAYS.len()) - 1]),
        }
    }

    fn note_failure(&self, pid: u32) {
        let count = {
            let mut f = self.failures.lock();
            let count = f.get(&pid).map_or(0, |e| e.0) + 1;
            f.insert(pid, (count, Instant::now()));
            if f.len() > 64 {
                let mut by_age: Vec<(u32, Instant)> = f.iter().map(|(&p, &(_, t))| (p, t)).collect();
                by_age.sort_by_key(|e| e.1);
                for (p, _) in by_age.iter().take(f.len() - 64) {
                    f.remove(p);
                }
            }
            count
        };
        self.dlog(
            &format!(
                "[*] Will try reading Roblox's flag list again in {}s",
                RETRY_DELAYS[count.min(RETRY_DELAYS.len()) - 1]
            ),
            DLOG,
        );
    }

    pub fn saved(&self) -> Option<Value> {
        fileio::read_json(&self.dump_path(), Expect::Object)
            .into_value()
            .filter(|d| d.get("flags").is_some_and(Value::is_object))
    }

    pub fn saved_for_build(&self, build: &str) -> Option<Value> {
        self.saved().filter(|d| {
            d.get("build").and_then(Value::as_str) == Some(build)
                && d.get("flags").and_then(Value::as_object).is_some_and(|f| !f.is_empty())
        })
    }

    fn checked_exe(&self, exe: &Path) -> Result<(exe::ExeRead, String), String> {
        let prev = self.saved();
        exe::read_checked(exe, |r| r.vouch(prev.as_ref(), &exe::anchors()))
    }

    /// Whether the last read of this client failed.
    pub fn has_failed(&self, pid: u32) -> bool {
        self.failures.lock().contains_key(&pid)
    }

    /// The flags of a build that was never read running, from its exe on disk.
    /// Shaped like a saved read but never saved: it has no string-backed
    /// flags, and a saved one would pass for the full read. `None` (and a log
    /// line) when the exe's records don't check out.
    pub fn read_exe(&self, exe: &Path, build: &str) -> Option<Value> {
        let t0 = Instant::now();
        match self.checked_exe(exe) {
            Ok((r, why)) => {
                self.dlog(
                    &format!(
                        "[+] Read {} flags of {build} from its exe in {:.2}s ({why})",
                        r.flags.len(),
                        t0.elapsed().as_secs_f64()
                    ),
                    OK,
                );
                Some(r.to_dump(build))
            }
            Err(e) => {
                self.dlog(&format!("[!] Couldn't use the flags in the exe of {build}: {e}"), WARN);
                None
            }
        }
    }

    /// Take built-in values from the exe where this session may have changed
    /// them (`locked`: only the missing ones), after checking that both reads
    /// agree on the addresses. Types too, when the running client's couldn't be read.
    fn fill_from_exe(
        &self,
        path: &Path,
        early: Option<exe::ExeRead>,
        live: &Map<String, Value>,
        meta: &mut Map<String, Value>,
        locked: bool,
    ) {
        let differs = |(common, moved): (usize, usize)| {
            format!("it disagrees on {moved} of {common} flag addresses - using the running client's")
        };
        let read = match early.and_then(|r| r.compare(live).ok().map(|(common, _)| (r, common))) {
            Some(r) => Ok(r),
            None => exe::read_checked(path, |r| r.compare(live).map(|(common, _)| common).map_err(differs)),
        };
        match read {
            Ok((read, common)) => {
                if meta.is_empty() {
                    *meta = read.meta_for(live);
                    return self.dlog(&format!("[*] Took the type of {} flags from the exe", meta.len()), DLOG);
                }
                let n = read.fill(live, meta, locked);
                self.dlog(&format!("[*] The exe agrees on {common} flags; took {n} built-in values from it"), DLOG);
            }
            Err(e) => self.dlog(&format!("[*] No built-in values from the exe: {e}"), DLOG),
        }
    }

    /// The running client and the build it runs.
    pub fn running_build() -> Option<(u32, String)> {
        let pid = fs_win::find_pids(PLAYER_EXE).into_iter().next()?;
        let build = fs_win::module(pid, PLAYER_EXE).ok().and_then(|m| build_of(&m.path))?;
        Some((pid, build))
    }

    /// One pass of the background watch: read the running client when its
    /// build has no complete read yet and its retry pause is over.
    pub fn watch_once(&self, installed_build: Option<String>) -> Option<ScanResult> {
        if self.is_running() {
            return None;
        }
        let pid = fs_win::find_pids(PLAYER_EXE).into_iter().next()?;
        if !self.can_retry(pid) {
            return None;
        }
        let build = fs_win::module(pid, PLAYER_EXE).ok().and_then(|m| build_of(&m.path)).or(installed_build.clone())?;
        let saved = self.saved_for_build(&build);
        if saved.as_ref().is_some_and(|s| ["meta", "string_flags", "versions"].iter().all(|k| s.get(*k).is_some())) {
            return None;
        }
        let reason = if saved.is_none() { "auto, new version" } else { "auto, older read" };
        Some(self.run_scan(Some(pid), AUTO_BUDGET, reason, installed_build))
    }

    /// Read the flag map from the running client and save it. Never panics on
    /// a bad read; a failed read waits out a retry pause.
    pub fn run_scan(
        &self,
        pid: Option<u32>,
        budget: Duration,
        reason: &str,
        installed_build: Option<String>,
    ) -> ScanResult {
        if self.running.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return ScanResult { busy: true, ..ScanResult::fail("A scan is already running.") };
        }
        self.cancel.store(false, Ordering::Release);
        let pid = pid.or_else(|| fs_win::find_pids(PLAYER_EXE).into_iter().next());
        let result = self.scan(pid, budget, reason, installed_build);
        if !result.ok {
            if let Some(pid) = pid {
                self.note_failure(pid);
            }
        }
        self.running.store(false, Ordering::Release);
        result
    }

    fn scan(&self, pid: Option<u32>, budget: Duration, reason: &str, installed_build: Option<String>) -> ScanResult {
        let t0 = Instant::now();
        self.dlog(&format!("[*] Reading Roblox's flag list ({reason})..."), INFO);
        let fail = |msg: &str, color: Rgb| {
            self.dlog(&format!("[!] {msg}"), color);
            ScanResult::fail(msg)
        };
        let Some(pid) = pid else { return fail("Roblox is not running. Open Roblox first.", WARN) };
        let module = match fs_win::module(pid, PLAYER_EXE) {
            Ok(m) if m.base != 0 => m,
            _ => return fail("Could not locate RobloxPlayerBeta.exe in the process (blocked?).", ERROR),
        };
        let (base, image_size) = (module.base as u64, module.size as u64);
        let build = build_of(&module.path).or(installed_build);
        self.dlog(
            &format!(
                "[*] PID {pid}, base 0x{base:X}, image 0x{image_size:X}, build {}",
                build.as_deref().unwrap_or("unknown")
            ),
            DLOG,
        );
        let Ok(process) = fs_win::Process::open(pid, fs_win::Access::Read) else {
            return fail("OpenProcess was refused - the read is blocked.", ERROR);
        };
        let mem = LiveMem::new(process);
        if mem.read(base, 2, false).is_none() {
            return fail("Memory read was refused - the read is blocked.", ERROR);
        }

        let log = |m: &str, c: Rgb| self.dlog(m, c);
        let (probes, probe_src) = load_probes(&self.root.join("probes.json"), &log);
        self.dlog(&format!("[*] Probes: {} from {probe_src}", probes.len()), DLOG);
        let prev = self.saved();
        let num = |k: &str| prev.as_ref().and_then(|d| d.get(k)).and_then(Value::as_u64);
        let exe = match self.checked_exe(&module.path) {
            Ok((r, _)) => Some(r),
            Err(e) => {
                self.dlog(&format!("[*] Reading without the exe's help: {e}"), DLOG);
                None
            }
        };
        let hints = scan::Hints {
            known: exe.as_ref().map(exe::ExeRead::known).unwrap_or_default(),
            pointer: num("pointer").filter(|&p| p != 0),
            layout: num("pointer")
                .filter(|&p| p != 0)
                .map(|_| (num("to_flag").unwrap_or(0), num("to_value").unwrap_or(0))),
        };
        let mut ctx = scan::Ctx::new(&mem, base, image_size, Instant::now() + budget, Some(&self.cancel), &log);
        let found = match scan::find_flag_map(&mut ctx, &probes, &hints) {
            Ok(Some(f)) => f,
            Ok(None) => {
                let msg = match ctx.rejections.last() {
                    Some(r) => format!("FFlag map found but rejected ({r})."),
                    None => "No FFlag map found in the writable image.".to_string(),
                };
                return fail(&msg, WARN);
            }
            Err(Abort::Cancelled) => return fail("Scan cancelled.", WARN),
            Err(Abort::Timeout) => return fail(&format!("Gave up after {}s.", budget.as_secs()), WARN),
        };

        let now = chrono::Local::now();
        let prev_meta = prev
            .as_ref()
            .filter(|d| build.is_some() && d.get("build").and_then(Value::as_str) == build.as_deref())
            .and_then(|d| d.get("meta"))
            .and_then(Value::as_object);
        let (mut meta, originals) =
            self.originals.lock(build.as_deref(), pid, &found.flags, found.meta, prev_meta, &log);
        self.fill_from_exe(&module.path, exe, &found.flags, &mut meta, originals["locked"] == true);
        let count = found.flags.len();
        let string_count = found.string_flags.len();
        let mut dump = Map::new();
        for (k, v) in [
            ("build", json!(build)),
            ("pointer", json!(found.pointer)),
            ("to_flag", json!(found.to_flag)),
            ("to_value", json!(found.to_value)),
            ("kind_off", json!(found.kind_off)),
            ("map_off", json!(found.map_off)),
            ("game_off", json!(found.game_off)),
            ("flags", Value::Object(found.flags)),
            ("count", json!(count)),
            ("map_entries", json!(found.map_entries)),
            ("probes_matched", json!(found.probes_matched)),
            ("layout_from", json!(found.layout_from)),
            ("meta", Value::Object(meta)),
            ("string_flags", Value::Object(found.string_flags)),
            ("string_vtable", json!(found.string_vtable)),
            ("string_count", json!(string_count)),
            ("versions", Value::Object(found.versions)),
            ("originals", originals),
            ("probe_source", json!(probe_src)),
            ("ran_at", json!(now.format("%Y-%m-%dT%H:%M:%S%:z").to_string())),
            ("ran_at_display", json!(now.format("%H:%M %d/%m/%Y").to_string())),
            ("duration_sec", json!((t0.elapsed().as_secs_f64() * 100.0).round() / 100.0)),
            ("reads", json!(mem.reads())),
            ("dumper_version", json!(DUMPER_VERSION)),
        ] {
            dump.insert(k.to_string(), v);
        }
        let dump = Value::Object(dump);
        if let Err(e) = fileio::atomic_write_json(&self.dump_path(), &dump, false, WriteOpts::default()) {
            return fail(&format!("Could not save local_offsets.json: {e}"), ERROR);
        }
        self.failures.lock().remove(&pid);
        let extra = if string_count > 0 { format!(" + {string_count} string-backed") } else { String::new() };
        self.dlog(
            &format!(
                "[+] Resolved {count} flags{extra}  Pointer=0x{:X} ToFlag=0x{:X} ToValue=0x{:X} in {:.2}s",
                found.pointer,
                found.to_flag,
                found.to_value,
                t0.elapsed().as_secs_f64()
            ),
            OK,
        );
        ScanResult {
            ok: true,
            busy: false,
            message: format!("Resolved {} flags.", count + string_count),
            dump: Some(dump),
        }
    }
}

#[cfg(test)]
mod tests;
