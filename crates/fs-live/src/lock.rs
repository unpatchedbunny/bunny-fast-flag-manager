//! Locking flags against Roblox's own reloads: a flag descriptor's kind byte
//! (where the read found it; 1 = F, 2 = DF, 4 = SF) is set to 1, so the config
//! reload treats the flag as fixed. Descriptors are found on the heap by
//! their value pointer (descriptor + ToValue). Before any write, the
//! kind/type pair must read as a real descriptor's.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use fs_dumper::u64_at;
use fs_win::Region;

use crate::{LockReport, Session};

const BUDGET: Duration = Duration::from_secs(5);
const CHUNK: usize = 2 * 1024 * 1024;
const MIN_REGION: usize = 64 * 1024;
const MAX_REGION: usize = 256 * 1024 * 1024;
const MAX_CHUNKS: usize = 32;
const MEM_PRIVATE: u32 = 0x2_0000;
const PAGE_GUARD: u32 = 0x100;
const WRITABLE: [u32; 4] = [0x04, 0x08, 0x40, 0x80];
const KINDS: [u32; 3] = [1, 2, 4];
const TYPES: [u32; 4] = [1, 2, 3, 4];

fn kind_of(pair: &[u8]) -> Option<u32> {
    if pair.len() < 8 {
        return None;
    }
    let kind = u32::from_le_bytes(pair[..4].try_into().ok()?);
    let ty = u32::from_le_bytes(pair[4..8].try_into().ok()?);
    (KINDS.contains(&kind) && TYPES.contains(&ty)).then_some(kind)
}

fn scannable(r: &Region) -> bool {
    r.state == Region::MEM_COMMIT
        && r.kind == MEM_PRIVATE
        && r.protect & PAGE_GUARD == 0
        && WRITABLE.contains(&(r.protect & 0xFF))
        && (MIN_REGION..=MAX_REGION).contains(&r.size)
}

impl Session {
    /// Distance from the kind field back from the value pointer; None when
    /// the layout makes no sense.
    fn attr_back(&self) -> Option<u64> {
        let tv = self.walk.get("to_value").and_then(serde_json::Value::as_u64).unwrap_or(fs_dumper::DEFAULT_TO_VALUE);
        let kind = self.walk.get("kind_off").map_or(Some(fs_dumper::DEFAULT_KIND_OFF), serde_json::Value::as_u64)?;
        tv.checked_sub(kind).filter(|b| *b >= 8 && b % 8 == 0)
    }

    fn set_kind_byte(&self, attr: u64) -> bool {
        let _g = self.lock.lock();
        self.target.write(attr, &[1]).is_ok()
    }

    /// Lock the compiled (not string-backed) flags among `names`. Best effort.
    pub fn lock_flags(&self, names: &[String], alive: &dyn Fn() -> bool) -> LockReport {
        self.scan_locks(names, alive, true)
    }

    /// [`Session::lock_flags`] without writing: `new` counts what it would set.
    pub fn lock_probe(&self, names: &[String], alive: &dyn Fn() -> bool) -> LockReport {
        self.scan_locks(names, alive, false)
    }

    fn scan_locks(&self, names: &[String], alive: &dyn Fn() -> bool, write: bool) -> LockReport {
        let targets: HashSet<u64> =
            names.iter().filter_map(|n| self.slot(n)).filter(|s| !s.text).map(|s| s.addr).collect();
        let mut rep = LockReport { total: targets.len(), ..Default::default() };
        let Some(back) = self.attr_back() else { return rep };
        if targets.is_empty() {
            return rep;
        }
        let known: HashSet<u64> = self.locks.lock().values().copied().collect();
        if write && targets.is_subset(&known) {
            rep.already = targets.len();
            rep.cached = true;
            return rep;
        }
        let t0 = Instant::now();
        let m = self.target.mem();
        let mut done: HashSet<u64> = HashSet::new();
        let mut cursor: u64 = 0x10000;
        'regions: while cursor < 1 << 47 && done.len() < targets.len() {
            let Some(r) = self.target.region(cursor) else { break };
            let next = (r.base + r.size.max(0x1000)) as u64;
            if !scannable(&r) {
                cursor = next;
                continue;
            }
            let mut off = 0;
            for _ in 0..MAX_CHUNKS {
                if off >= r.size || done.len() >= targets.len() {
                    break;
                }
                if t0.elapsed() > BUDGET {
                    rep.aborted = Some("timeout");
                    break 'regions;
                }
                if !alive() {
                    rep.aborted = Some("process_gone");
                    break 'regions;
                }
                let start = (r.base + off) as u64;
                let len = CHUNK.min(r.size - off);
                off += len;
                let Some(data) = m.read(start, len, true) else { continue };
                for i in (0..data.len().saturating_sub(7)).step_by(8) {
                    let ptr = u64_at(&data, i);
                    if !targets.contains(&ptr) {
                        continue;
                    }
                    rep.found += 1;
                    let attr = start + i as u64 - back;
                    if attr <= 0x10000 {
                        continue;
                    }
                    let pair = match (i as u64).checked_sub(back) {
                        Some(rel) => data[rel as usize..rel as usize + 8].to_vec(),
                        None => m.read(attr, 8, false).unwrap_or_default(),
                    };
                    match kind_of(&pair) {
                        Some(1) => {
                            if done.insert(ptr) {
                                rep.already += 1;
                            }
                        }
                        Some(_) if !write || self.set_kind_byte(attr) => {
                            if done.insert(ptr) {
                                rep.new += 1;
                            }
                        }
                        _ => continue,
                    }
                    if write {
                        self.locks.lock().insert(attr, ptr);
                    }
                }
            }
            cursor = next;
        }
        rep.elapsed = t0.elapsed();
        rep
    }

    /// Put back kind bytes Roblox reset, while each descriptor is still
    /// there (a freed and reused heap block is left alone). Returns the count.
    pub fn relock(&self) -> usize {
        let Some(back) = self.attr_back() else { return 0 };
        let locks: Vec<(u64, u64)> = self.locks.lock().iter().map(|(a, p)| (*a, *p)).collect();
        let m = self.target.mem();
        locks
            .into_iter()
            .filter(|(attr, ptr)| {
                m.read(*attr, back as usize + 8, false).is_some_and(|b| {
                    matches!(kind_of(&b[..8]), Some(2 | 4))
                        && u64_at(&b, back as usize) == *ptr
                        && self.set_kind_byte(*attr)
                })
            })
            .count()
    }
}
