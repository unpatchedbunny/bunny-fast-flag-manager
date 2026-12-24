//! Roblox's frame limiter. Its task scheduler keeps the time between frames
//! as an `f64`. The object is found by shape, not by a fixed address: a frame
//! time, and a list of jobs that each have a readable name. Where those sit
//! inside the object is known for current builds and worked out for others.
//! The shape is checked again on every read and write.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use fs_dumper::{image_ranges, is_user_ptr, read_any_string, u64_at};

use crate::Session;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// Offsets in the scheduler: the frame time, and the job list.
    pub delay: usize,
    pub jobs: usize,
    /// Offset of a job's name.
    pub name: usize,
}

const KNOWN: Layout = Layout { delay: 0xB0, jobs: 0xC8, name: 0x18 };
/// From the job list back to the frame time, and how far apart the two may be
/// in a layout that isn't known.
const DELAY_BACK: usize = KNOWN.jobs - KNOWN.delay;
const DELAY_NEAR: usize = 0x40;
const JOB_REF: usize = 16;
const MAX_JOBS: usize = 1024;
const MAX_ODD_SHARE: f64 = 0.1;

/// How far into an object, and into a job, an unknown layout is searched.
const OBJECT_SEARCH: usize = 0x400;
const NAME_SEARCH: std::ops::RangeInclusive<usize> = 0x10..=0x60;
/// An unknown layout's frame time must hold still this long.
const STEADY: Duration = Duration::from_millis(60);

const CHUNK: u64 = 0x1_0000;
const RETRY_EVERY: Duration = Duration::from_secs(5);

/// Frame times Roblox can hold: 1 to 10,000 FPS.
fn sane(delay: f64) -> bool {
    (1e-4..=1.0).contains(&delay)
}

/// Exactly 1/30 to 1/10,000: a cap, not one of the scheduler's measured times.
fn is_cap(delay: f64) -> bool {
    let fps = (1.0 / delay).round();
    (30.0..=10_000.0).contains(&fps) && (delay * fps - 1.0).abs() < 1e-9
}

/// Which of the values that look like a cap is the frame time: the one as far
/// from the jobs as in the known layout, else the only one near them. Any other
/// may be a constant the game needs, such as a physics step.
fn pick_delay(caps: &[usize], jobs: usize) -> Option<usize> {
    caps.iter().copied().find(|o| o + DELAY_BACK == jobs).or_else(|| {
        let mut near = caps.iter().copied().filter(|o| o.abs_diff(jobs) <= DELAY_NEAR);
        near.next().filter(|_| near.next().is_none())
    })
}

fn f64_at(b: &[u8], off: usize) -> f64 {
    f64::from_bits(u64_at(b, off))
}

/// The job list's bounds, when `b` could hold one at `off`.
fn job_list(b: &[u8], off: usize) -> Option<(u64, usize)> {
    let (begin, end, cap) = (u64_at(b, off), u64_at(b, off + 8), u64_at(b, off + 16));
    if !is_user_ptr(begin) || begin % 8 != 0 || end <= begin || cap < end {
        return None;
    }
    let len = usize::try_from(end - begin).ok()?;
    (len % JOB_REF == 0 && len / JOB_REF <= MAX_JOBS).then_some((begin, len))
}

#[derive(Default)]
pub(crate) struct Finder {
    /// Address of the global that points at the scheduler.
    found: Option<(u64, Layout)>,
    tried: Option<Instant>,
}

impl Session {
    fn in_image(&self, v: u64) -> bool {
        v.checked_sub(self.base).is_some_and(|o| o < self.image_size)
    }

    /// Whether the list holds jobs: objects of Roblox's own classes with a
    /// readable name at `name`, that also carry their own address.
    fn holds_jobs(&self, (begin, len): (u64, usize), name: usize) -> bool {
        let m = self.target.mem();
        let Some(list) = m.read(begin, len, false) else { return false };
        let may_fail = ((len / JOB_REF) as f64 * MAX_ODD_SHARE) as usize;
        let (mut odd, mut own_address) = (0, false);
        for r in list.chunks_exact(JOB_REF) {
            let at = u64_at(r, 0);
            let job = is_user_ptr(at).then(|| m.read(at, name + 0x20, false)).flatten().unwrap_or_default();
            let text = read_any_string(m, &job, name, 128).unwrap_or_default();
            if self.in_image(u64_at(&job, 0))
                && !text.is_empty()
                && text.chars().all(|c| c.is_ascii_graphic() || c == ' ')
            {
                own_address |= (8..name).step_by(8).any(|o| u64_at(&job, o) == at);
            } else {
                odd += 1;
                if odd > may_fail {
                    return false;
                }
            }
        }
        own_address
    }

    /// The frame time held at `obj`, when `obj` looks like the scheduler.
    fn scheduler_at(&self, obj: u64, l: Layout) -> Option<f64> {
        let b = self.target.mem().read(obj, l.delay.max(l.jobs + 0x10) + 8, false)?;
        let delay = f64_at(&b, l.delay);
        (sane(delay) && self.holds_jobs(job_list(&b, l.jobs)?, l.name)).then_some(delay)
    }

    /// Where the frame time and the jobs are in `obj`, for a build that moved
    /// them. `None` when it isn't clear which value is the frame time.
    fn layout_of(&self, obj: u64) -> Option<Layout> {
        let b = self.target.mem().read(obj, OBJECT_SEARCH, true)?;
        let caps: Vec<usize> = (8..b.len().saturating_sub(7)).step_by(8).filter(|o| is_cap(f64_at(&b, *o))).collect();
        if caps.is_empty() {
            return None;
        }
        let (jobs, name) = (0x20..b.len().saturating_sub(0x17)).step_by(8).find_map(|jobs| {
            let list = job_list(&b, jobs)?;
            NAME_SEARCH.step_by(8).find(|n| self.holds_jobs(list, *n)).map(|n| (jobs, n))
        })?;
        Some(Layout { delay: pick_delay(&caps, jobs)?, jobs, name })
    }

    /// The one global whose target `check` accepts; `None` when there is
    /// none, or more than one.
    fn only_global(&self, check: impl Fn(u64) -> Option<Layout>) -> Option<(u64, Layout)> {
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
                    let Some(l) = check(v) else { continue };
                    if found.replace((self.base + rva + i as u64 * 8, l)).is_some() {
                        return None;
                    }
                }
                rva += CHUNK;
            }
        }
        found
    }

    fn find_known(&self) -> Option<(u64, Layout)> {
        self.only_global(|v| self.scheduler_at(v, KNOWN).map(|_| KNOWN))
    }

    /// Without any fixed offset. Slower, so only when the known layout fails.
    fn find_by_shape(&self) -> Option<(u64, Layout)> {
        let (global, l) = self.only_global(|v| self.layout_of(v))?;
        let first = self.scheduler_from(global, l)?.1;
        std::thread::sleep(STEADY);
        (self.scheduler_from(global, l)?.1.to_bits() == first.to_bits()).then_some((global, l))
    }

    fn scheduler_from(&self, global: u64, l: Layout) -> Option<(u64, f64)> {
        let obj = u64_at(&self.target.mem().read(global, 8, false)?, 0);
        Some((obj, self.scheduler_at(obj, l)?))
    }

    /// The scheduler's address, layout and frame time.
    fn scheduler(&self) -> Option<(u64, Layout, f64)> {
        let mut f = self.sched.lock();
        if let Some((global, l)) = f.found {
            if let Some((obj, d)) = self.scheduler_from(global, l) {
                return Some((obj, l, d));
            }
        }
        if f.tried.is_some_and(|t| t.elapsed() < RETRY_EVERY) {
            return None;
        }
        // The last find stays: it may only be unreadable right now, and a frame
        // time under 30 FPS can't be found by shape.
        f.found = self.find_known().or_else(|| self.find_by_shape()).or(f.found);
        f.tried = Some(Instant::now());
        let (global, l) = f.found?;
        self.scheduler_from(global, l).map(|(obj, d)| (obj, l, d))
    }

    /// Seconds between frames the running client aims for.
    pub fn frame_delay(&self) -> Option<f64> {
        self.scheduler().map(|(_, _, d)| d)
    }

    pub fn set_frame_delay(&self, delay: f64) -> bool {
        if !sane(delay) {
            return false;
        }
        let Some((obj, l, _)) = self.scheduler() else { return false };
        let _g = self.lock.lock();
        self.target.write(obj + l.delay as u64, &delay.to_le_bytes()).is_ok()
    }

    /// Both ways of finding the scheduler, for `examples/sched_probe`.
    pub fn sched_probe(&self) -> [Option<(u64, Layout)>; 2] {
        [self.find_known(), self.find_by_shape()].map(|f| f.map(|(g, l)| (g - self.base, l)))
    }
}
