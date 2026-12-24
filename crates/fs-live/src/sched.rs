//! Roblox's frame limiter. Its task scheduler keeps the time between frames
//! as an `f64`. The object is found by shape, not by a fixed address: a frame
//! time, then a list of jobs that each have a readable name. The shape is
//! checked again on every read and write.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use fs_dumper::{image_ranges, is_user_ptr, read_any_string, u64_at};

use crate::Session;

const DELAY_OFF: usize = 0xB0;
const JOBS_OFF: usize = 0xC8;
const OBJECT: usize = 0xE0;
const JOB_SELF_OFF: usize = 0x08;
const JOB_NAME_OFF: usize = 0x18;
const JOB: usize = 0x38;
const JOB_REF: usize = 16;
const MAX_JOBS: usize = 1024;
const MIN_NAMED_SHARE: f64 = 0.9;
const CHUNK: u64 = 0x1_0000;
const RETRY_EVERY: Duration = Duration::from_secs(5);

/// Frame times Roblox can hold: 1 to 10,000 FPS.
fn sane(delay: f64) -> bool {
    (1e-4..=1.0).contains(&delay)
}

#[derive(Default)]
pub(crate) struct Finder {
    /// Address of the global that points at the scheduler.
    global: Option<u64>,
    tried: Option<Instant>,
}

impl Session {
    fn in_image(&self, v: u64) -> bool {
        v.checked_sub(self.base).is_some_and(|o| o < self.image_size)
    }

    /// The frame time held at `obj`, when `obj` looks like the scheduler.
    fn scheduler_at(&self, obj: u64) -> Option<f64> {
        let m = self.target.mem();
        let b = m.read(obj, OBJECT, false)?;
        let delay = f64::from_bits(u64_at(&b, DELAY_OFF));
        let (begin, end, cap) = (u64_at(&b, JOBS_OFF), u64_at(&b, JOBS_OFF + 8), u64_at(&b, JOBS_OFF + 16));
        if !sane(delay) || !is_user_ptr(begin) || begin % 8 != 0 || end <= begin || cap < end {
            return None;
        }
        let len = usize::try_from(end - begin).ok()?;
        if len % JOB_REF != 0 || len / JOB_REF > MAX_JOBS {
            return None;
        }
        let jobs = m.read(begin, len, false)?;
        let (mut named, mut own_address) = (0, false);
        for r in jobs.chunks_exact(JOB_REF) {
            let at = u64_at(r, 0);
            let Some(job) = is_user_ptr(at).then(|| m.read(at, JOB, false)).flatten() else { continue };
            let name = read_any_string(m, &job, JOB_NAME_OFF, 128).unwrap_or_default();
            if self.in_image(u64_at(&job, 0))
                && !name.is_empty()
                && name.chars().all(|c| c.is_ascii_graphic() || c == ' ')
            {
                named += 1;
                own_address |= u64_at(&job, JOB_SELF_OFF) == at;
            }
        }
        (own_address && f64::from(named) >= (len / JOB_REF) as f64 * MIN_NAMED_SHARE).then_some(delay)
    }

    /// The one global whose target looks like the scheduler; `None` when
    /// there is none, or more than one.
    fn find_scheduler(&self) -> Option<u64> {
        let m = self.target.mem();
        let (mut seen, mut found) = (HashSet::new(), None);
        for (start, end) in image_ranges(m, self.base, self.image_size) {
            let mut rva = start;
            while rva < end {
                let data = m.read(self.base + rva, CHUNK.min(end - rva) as usize, true).unwrap_or_default();
                for (i, w) in data.chunks_exact(8).enumerate() {
                    let v = u64_at(w, 0);
                    if !is_user_ptr(v) || v % 8 != 0 || self.in_image(v) || !seen.insert(v) {
                        continue;
                    }
                    if self.scheduler_at(v).is_some() && found.replace(self.base + rva + i as u64 * 8).is_some() {
                        return None;
                    }
                }
                rva += CHUNK;
            }
        }
        found
    }

    fn scheduler(&self) -> Option<(u64, f64)> {
        let mut f = self.sched.lock();
        if f.global.is_none() {
            if f.tried.is_some_and(|t| t.elapsed() < RETRY_EVERY) {
                return None;
            }
            f.global = self.find_scheduler();
            f.tried = Some(Instant::now());
        }
        let obj = u64_at(&self.target.mem().read(f.global?, 8, false)?, 0);
        Some((obj, self.scheduler_at(obj)?))
    }

    /// Seconds between frames the running client aims for.
    pub fn frame_delay(&self) -> Option<f64> {
        self.scheduler().map(|(_, d)| d)
    }

    pub fn set_frame_delay(&self, delay: f64) -> bool {
        if !sane(delay) {
            return false;
        }
        let Some((obj, _)) = self.scheduler() else { return false };
        let _g = self.lock.lock();
        self.target.write(obj + DELAY_OFF as u64, &delay.to_le_bytes()).is_ok()
    }
}
