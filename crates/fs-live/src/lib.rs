//! Writes flag values into the running Roblox client and reads them back.
//! Addresses come from the local read of the same build (`fs-dumper`): image
//! flags at `base + RVA`, string-backed flags found again for each session.

pub mod early;
mod lock;
mod sched;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use fs_core::live::{self, Write};
use fs_core::names::{clean_flag_name, FlagType};
use fs_dumper::{read_any_string, u64_at, Mem};
use fs_win::Region;
use parking_lot::{Mutex, RwLock};
use serde_json::Value;

const STRING_WALK_BUDGET: Duration = Duration::from_secs(10);
/// Longest text MSVC keeps inside the `std::string` itself.
const SSO_CAP: usize = 15;
const MAX_TEXT: usize = 4096;
const BUILTIN_SAMPLE: usize = 200;
const PAGE_NOACCESS: u32 = 0x01;
const REWALK_EVERY: Duration = Duration::from_secs(30);
const REWALK_MAX: u32 = 6;
/// Attached before Roblox registered its string-backed flags: look again
/// this often until they show up.
const REWALK_EARLY: Duration = Duration::from_secs(2);
const REWALK_EARLY_MAX: u32 = 90;

/// What [`Session::lock`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LockReport {
    pub total: usize,
    pub new: usize,
    pub already: usize,
    /// Descriptor pointers seen during the scan.
    pub found: usize,
    pub elapsed: Duration,
    /// `timeout` or `process_gone` when the scan stopped early.
    pub aborted: Option<&'static str>,
    /// Every target was already known locked: no scan.
    pub cached: bool,
}

impl LockReport {
    pub fn covered(&self) -> usize {
        self.new + self.already
    }
}

struct Rewalk {
    at: Instant,
    count: u32,
    early: u32,
}

/// A process the session reads and writes.
pub trait Target: Send + Sync {
    fn mem(&self) -> &dyn Mem;
    fn write(&self, addr: u64, data: &[u8]) -> Result<(), String>;
    fn region(&self, addr: u64) -> Option<Region>;
}

impl Target for fs_win::Process {
    fn mem(&self) -> &dyn Mem {
        self
    }
    fn write(&self, addr: u64, data: &[u8]) -> Result<(), String> {
        let addr = usize::try_from(addr).map_err(|e| e.to_string())?;
        fs_win::Process::write(self, addr, data).map_err(|e| e.to_string())
    }
    fn region(&self, addr: u64) -> Option<Region> {
        self.query(usize::try_from(addr).ok()?)
    }
}

/// Where one flag's value lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub addr: u64,
    /// The prefix Roblox's own descriptor gives the flag (`DFInt`, ...).
    pub prefix: String,
    /// String-backed: the value is text in a `std::string`, whatever its type.
    pub text: bool,
}

impl Slot {
    fn text_type(&self, ty: FlagType) -> FlagType {
        if self.prefix.ends_with("Log") {
            FlagType::String
        } else {
            ty
        }
    }
}

pub struct Session {
    pid: u32,
    build: String,
    started: Option<SystemTime>,
    target: Box<dyn Target>,
    base: u64,
    image_size: u64,
    /// The read's map pointer and descriptor layout, for walking it again.
    walk: Value,
    slots: RwLock<HashMap<String, Slot>>,
    text_count: AtomicUsize,
    /// String-backed names the saved read lists.
    string_names: HashSet<String>,
    /// String-backed flags found here that the saved read doesn't list.
    late: Mutex<Vec<(String, String)>>,
    rewalk_wanted: AtomicBool,
    rewalk: Mutex<Rewalk>,
    /// Kind byte address → the descriptor's value pointer, set by [`Session::lock`].
    locks: Mutex<HashMap<u64, u64>>,
    sched: Mutex<sched::Finder>,
    // Every write, and the read a text write decides on, goes through here so
    // two threads never write the same flag at once.
    lock: Mutex<()>,
}

impl Session {
    /// Open client `pid` for writes. `dump` must be the read of the build it runs.
    pub fn attach(pid: u32, dump: &Value) -> Result<Self, String> {
        let module = fs_win::module(pid, fs_dumper::PLAYER_EXE).map_err(|e| e.to_string())?;
        let build = fs_core::build::build_of(&module.path).ok_or("unknown Roblox build")?;
        let read_build = dump.get("build").and_then(Value::as_str).unwrap_or("");
        if read_build != build {
            return Err(format!("the flag read is for {read_build}, but Roblox runs {build}"));
        }
        let process = fs_win::Process::open(pid, fs_win::Access::Memory)
            .or_else(|_| fs_win::Process::open(pid, fs_win::Access::ReadWrite))
            .map_err(|e| format!("can't open Roblox for writing ({e})"))?;
        let mut s = Self::new(Box::new(process), pid, module.base as u64, module.size as u64, build, dump);
        s.started = fs_win::process_start_time(pid);
        Ok(s)
    }

    pub fn new(target: Box<dyn Target>, pid: u32, base: u64, image_size: u64, build: String, dump: &Value) -> Self {
        let meta = dump.get("meta").and_then(Value::as_object);
        let mut slots = HashMap::new();
        if let Some(flags) = dump.get("flags").and_then(Value::as_object) {
            for (name, rva) in flags {
                let Some(rva) = rva.as_u64() else { continue };
                let prefix = meta
                    .and_then(|m| m.get(name))
                    .and_then(|m| m.get(0))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                slots.insert(name.clone(), Slot { addr: base + rva, prefix, text: false });
            }
        }
        let string_names: HashSet<String> = dump
            .get("string_flags")
            .and_then(Value::as_object)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        let walk: Value = ["pointer", "string_vtable", "to_flag", "to_value", "kind_off", "map_off", "game_off"]
            .iter()
            .filter_map(|k| dump.get(*k).map(|v| (k.to_string(), v.clone())))
            .collect::<serde_json::Map<_, _>>()
            .into();
        let s = Self {
            pid,
            build,
            started: None,
            target,
            base,
            image_size,
            walk,
            slots: RwLock::new(slots),
            text_count: AtomicUsize::new(0),
            string_names,
            late: Mutex::new(Vec::new()),
            rewalk_wanted: AtomicBool::new(false),
            rewalk: Mutex::new(Rewalk { at: Instant::now(), count: 0, early: 0 }),
            locks: Mutex::new(HashMap::new()),
            sched: Mutex::default(),
            lock: Mutex::new(()),
        };
        s.add_text_slots();
        s
    }

    /// Walk the flag map for string-backed flags and add the new ones.
    fn add_text_slots(&self) -> usize {
        let found =
            fs_dumper::string_slots(self.target.mem(), self.base, self.image_size, &self.walk, STRING_WALK_BUDGET);
        let mut slots = self.slots.write();
        let mut late = self.late.lock();
        let mut added = 0;
        for (name, (addr, prefix)) in found {
            if slots.contains_key(&name) {
                continue;
            }
            if !self.string_names.contains(&name) {
                late.push((name.clone(), prefix.clone()));
            }
            slots.insert(name, Slot { addr, prefix, text: true });
            added += 1;
        }
        self.text_count.fetch_add(added, Ordering::Relaxed);
        added
    }

    /// String-backed flags found that the saved read doesn't list (taken once).
    pub fn take_late(&self) -> Vec<(String, String)> {
        std::mem::take(&mut *self.late.lock())
    }

    /// Walk the map again when a string-backed flag of the read had no
    /// address (Roblox registers some later): every 2 s while none were
    /// found yet, then at most every 30 s, 6 times.
    pub fn rewalk(&self) -> usize {
        if !self.rewalk_wanted.load(Ordering::Acquire) {
            return 0;
        }
        {
            let mut r = self.rewalk.lock();
            let early = self.text_count() == 0;
            let (every, done) =
                if early { (REWALK_EARLY, r.early >= REWALK_EARLY_MAX) } else { (REWALK_EVERY, r.count >= REWALK_MAX) };
            if done || r.at.elapsed() < every {
                return 0;
            }
            r.at = Instant::now();
            if early {
                r.early += 1;
            } else {
                r.count += 1;
            }
            self.rewalk_wanted.store(false, Ordering::Release);
        }
        self.add_text_slots()
    }

    /// Share of `dump`'s distinctive built-in numbers this client still holds;
    /// `None` when it lists too few to tell.
    pub fn builtin_share(&self, dump: &Value) -> Option<f64> {
        let ints: Vec<(u64, i32)> = dump
            .get("meta")?
            .as_object()?
            .iter()
            .filter(|(_, m)| m[0].as_str().is_some_and(|p| p.ends_with("Int")))
            .filter_map(|(n, m)| Some((dump["flags"].get(n)?.as_u64()?, m[1].as_str()?.parse().ok()?)))
            .filter(|(_, v)| !(-1..=1).contains(v))
            .collect();
        let m = self.target.mem();
        let sample: Vec<bool> = ints
            .iter()
            .step_by((ints.len() / BUILTIN_SAMPLE).max(1))
            .take(BUILTIN_SAMPLE)
            .map(|(rva, v)| m.read(self.base + rva, 4, false).as_deref() == Some(v.to_le_bytes().as_slice()))
            .collect();
        (sample.len() >= BUILTIN_SAMPLE / 4).then(|| sample.iter().filter(|h| **h).count() as f64 / sample.len() as f64)
    }

    /// Clean names of the flags the game being played sets to its own values.
    pub fn game_flags(&self) -> HashSet<String> {
        fs_dumper::game_flags(self.target.mem(), self.base, &self.walk)
    }

    fn missing(&self, name: &str) {
        if self.string_names.contains(clean_flag_name(name)) {
            self.rewalk_wanted.store(true, Ordering::Release);
        }
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }
    pub fn build(&self) -> &str {
        &self.build
    }
    pub fn started(&self) -> Option<SystemTime> {
        self.started
    }
    pub fn len(&self) -> usize {
        self.slots.read().len()
    }
    pub fn is_empty(&self) -> bool {
        self.slots.read().is_empty()
    }
    pub fn text_count(&self) -> usize {
        self.text_count.load(Ordering::Relaxed)
    }

    /// The slot of a full or bare flag name.
    pub fn slot(&self, name: &str) -> Option<Slot> {
        let slots = self.slots.read();
        let s = slots.get(clean_flag_name(name)).or_else(|| slots.get(name)).cloned();
        if s.is_none() {
            self.missing(name);
        }
        s
    }

    /// Whether writing `ty` to this flag stays inside its slot.
    pub fn fits(&self, name: &str, ty: FlagType) -> bool {
        self.slot(name).is_some_and(|s| s.text || live::fits(ty, &s.prefix))
    }

    pub fn read(&self, name: &str, ty: FlagType) -> Option<String> {
        let slot = self.slot(name)?;
        let m = self.target.mem();
        if slot.text || ty == FlagType::String {
            let blob = m.read(slot.addr, 0x20, false)?;
            let text = read_any_string(m, &blob, 0, MAX_TEXT)?;
            return Some(if slot.text { live::text_as(slot.text_type(ty), &text) } else { text });
        }
        let bytes = m.read(slot.addr, live::slot_bytes(ty), false)?;
        live::unpack(ty, &bytes)
    }

    pub fn write(&self, name: &str, ty: FlagType, value: &str) -> Write {
        let slot = self.slot(name).or_else(|| (self.rewalk() > 0).then(|| self.slot(name)).flatten());
        let Some(slot) = slot else { return Write::NoAddress };
        if slot.text {
            let Some(text) = live::value_text(slot.text_type(ty), value) else {
                return Write::Failed(format!("Invalid {ty}: {value}"));
            };
            return self.write_text(slot.addr, &text, true);
        }
        if slot.prefix.ends_with("Log") {
            return Write::JsonOnly("log levels are read when Roblox starts".into());
        }
        if !live::fits(ty, &slot.prefix) {
            return Write::JsonOnly("value type doesn't fit the flag's slot".into());
        }
        if ty == FlagType::String {
            return self.write_text(slot.addr, value, false);
        }
        match live::pack(ty, value) {
            Ok(bytes) => {
                let _g = self.lock.lock();
                self.write_bytes(slot.addr, &bytes)
            }
            Err(e) => Write::Failed(e),
        }
    }

    // Text replaces text only while both stay inside the std::string (15
    // bytes or less). A value held on the heap is left to the JSON: writing
    // over its pointer would let a torn read see our bytes as an address, and
    // a heap buffer we made would later be freed by Roblox's allocator.
    fn write_text(&self, addr: u64, text: &str, stale_if_unreadable: bool) -> Write {
        let _g = self.lock.lock();
        let Some(cur) = self.target.mem().read(addr, 0x20, false) else {
            let msg = format!("string flag unreadable (0x{addr:X})");
            return if stale_if_unreadable { Write::Stale(msg) } else { Write::Failed(msg) };
        };
        if u64_at(&cur, 0x18) > SSO_CAP as u64 {
            return Write::JsonOnly("its current value is held outside the flag".into());
        }
        let raw = text.as_bytes();
        if raw.len() > SSO_CAP {
            return Write::JsonOnly(format!("text longer than {SSO_CAP} bytes"));
        }
        let mut obj = [0u8; 0x20];
        obj[..raw.len()].copy_from_slice(raw);
        obj[0x10..0x18].copy_from_slice(&(raw.len() as u64).to_le_bytes());
        obj[0x18..].copy_from_slice(&(SSO_CAP as u64).to_le_bytes());
        self.write_bytes(addr, &obj)
    }

    fn write_bytes(&self, addr: u64, data: &[u8]) -> Write {
        let Err(e) = self.target.write(addr, data) else { return Write::Done };
        match self.target.region(addr) {
            Some(r) if r.state != Region::MEM_COMMIT || r.protect == PAGE_NOACCESS => {
                Write::Stale(format!("page not mapped (0x{addr:X})"))
            }
            Some(r) if !r.is_writable() => Write::JsonOnly(format!(
                "{} page (0x{addr:X})",
                match r.kind {
                    Region::MEM_IMAGE => "read-only image",
                    Region::MEM_MAPPED => "locked mapped",
                    _ => "read-only",
                }
            )),
            _ => Write::Failed(e),
        }
    }
}

#[cfg(test)]
mod tests;
