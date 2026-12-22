//! "Write flags before Roblox starts": set compiled bool / int flags in a
//! Roblox created suspended, before it runs one instruction.
//!
//! A compiled flag lives in the exe's `.data` at the RVA the saved read of
//! that build gives, holding its built-in value as soon as the image is
//! mapped. Nothing is written unless it checks out: a sample of compiled ints
//! must hold their built-in values (the offsets fit this exe), and each slot
//! must hold its own built-in value. About two seconds in, Roblox applies the
//! settings its servers send; [`guard`] puts the user's values back and holds
//! them for a few seconds.

use std::time::{Duration, Instant};

use fs_core::names::FlagType;
use serde_json::Value;

const CHECK_SAMPLE: usize = 64;
const CHECK_MIN_SHARE: f64 = 0.9;
pub const LOAD_MAX: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(20);
pub const HOLD: Duration = Duration::from_secs(3);

pub use fs_core::live::{early_builtin as builtin, EarlyEntry as Entry};

pub trait Paused {
    fn read(&self, addr: usize, n: usize) -> Option<Vec<u8>>;
    fn write(&self, addr: usize, data: &[u8]) -> bool;
    fn alive(&self) -> bool;
}

impl Paused for fs_win::Process {
    fn read(&self, addr: usize, n: usize) -> Option<Vec<u8>> {
        self.read_vec(addr, n).ok()
    }
    fn write(&self, addr: usize, data: &[u8]) -> bool {
        fs_win::Process::write(self, addr, data).is_ok()
    }
    fn alive(&self) -> bool {
        fs_win::Process::alive(self)
    }
}

fn rva_of(saved: &Value, name: &str) -> Option<usize> {
    saved["flags"].get(name)?.as_u64().map(|v| v as usize)
}

/// Compiled ints whose built-in value is outside -1..=1, spread over the read.
pub fn check_sample(saved: &Value) -> Vec<(usize, Vec<u8>)> {
    let Some(meta) = saved["meta"].as_object() else { return Vec::new() };
    let mut names: Vec<&String> = meta.keys().collect();
    names.sort();
    let picks: Vec<(usize, Vec<u8>)> = names
        .into_iter()
        .filter_map(|n| {
            let (ty, bytes) = builtin(&meta[n])?;
            let v = i32::from_le_bytes(bytes.clone().try_into().ok()?);
            (ty == FlagType::Int && !(-1..=1).contains(&v)).then_some(())?;
            Some((rva_of(saved, n)?, bytes))
        })
        .collect();
    let step = (picks.len() / CHECK_SAMPLE).max(1);
    picks.into_iter().step_by(step).take(CHECK_SAMPLE).collect()
}

pub fn offsets_fit(p: &dyn Paused, base: usize, saved: &Value) -> bool {
    let sample = check_sample(saved);
    if sample.is_empty() {
        return true;
    }
    let hits =
        sample.iter().filter(|(rva, want)| p.read(base + rva, want.len()).as_deref() == Some(want.as_slice())).count();
    hits as f64 >= sample.len() as f64 * CHECK_MIN_SHARE
}

#[derive(Debug, PartialEq, Eq)]
pub enum Prewrite {
    /// The saved read's offsets don't fit this exe: nothing written.
    NoFit,
    Done {
        kept: Vec<Entry>,
        written: usize,
        /// Slots not holding their built-in value (left to the normal apply).
        odd: usize,
    },
}

/// Set `plan` in the suspended process whose image starts at `base`.
pub fn prewrite(p: &dyn Paused, base: usize, saved: &Value, plan: Vec<Entry>) -> Prewrite {
    if !offsets_fit(p, base, saved) {
        return Prewrite::NoFit;
    }
    let (mut kept, mut written, mut odd) = (Vec::new(), 0, 0);
    for e in plan {
        if p.read(base + e.rva, e.builtin.len()).as_deref() != Some(e.builtin.as_slice()) {
            odd += 1;
            continue;
        }
        if e.data != e.builtin && p.write(base + e.rva, &e.data) {
            written += 1;
        }
        kept.push(e);
    }
    Prewrite::Done { kept, written, odd }
}

#[derive(Debug, PartialEq, Eq)]
pub struct GuardEnd {
    /// Roblox closed while the guard ran.
    pub closed: bool,
    /// When a planned flag first moved (Roblox's server settings landing).
    pub seen_at: Option<Duration>,
    pub rewritten: usize,
}

fn changed(p: &dyn Paused, base: usize, plan: &[Entry]) -> bool {
    plan.iter().any(|e| p.read(base + e.rva, e.data.len()).is_some_and(|cur| cur != e.data))
}

/// A quarter (at least 2) of the flags the server is known to move left
/// their built-in value.
fn server_moved(p: &dyn Paused, base: usize, sentinels: &[Entry]) -> bool {
    let reads: Vec<bool> =
        sentinels.iter().filter_map(|e| p.read(base + e.rva, e.builtin.len()).map(|cur| cur != e.builtin)).collect();
    let need = 2.max(reads.len().div_ceil(4));
    !reads.is_empty() && reads.len() >= need && reads.iter().filter(|m| **m).count() >= need
}

/// After resume: wait (up to `load_max`) for Roblox to overwrite a planned
/// flag, then keep writing the user's values back for `hold`.
pub fn guard(
    p: &dyn Paused,
    base: usize,
    plan: &[Entry],
    sentinels: &[Entry],
    load_max: Duration,
    hold: Duration,
) -> GuardEnd {
    let t0 = Instant::now();
    let mut seen_at = None;
    while t0.elapsed() < load_max {
        if !p.alive() {
            return GuardEnd { closed: true, seen_at: None, rewritten: 0 };
        }
        if changed(p, base, plan) || server_moved(p, base, sentinels) {
            seen_at = Some(t0.elapsed());
            break;
        }
        std::thread::sleep(POLL);
    }
    let end = Instant::now() + hold;
    let mut rewritten = std::collections::HashSet::new();
    loop {
        for e in plan {
            let cur = p.read(base + e.rva, e.data.len());
            if cur.is_some_and(|c| c != e.data) && p.write(base + e.rva, &e.data) {
                rewritten.insert(e.name.clone());
            }
        }
        if Instant::now() >= end || !p.alive() {
            break;
        }
        std::thread::sleep(POLL);
    }
    GuardEnd { closed: false, seen_at, rewritten: rewritten.len() }
}
