//! The FPS cap, set in two independent ways, and the background limit.
//!
//! FPS Unlocker (`fps_live`) sets it in the running client's frame limiter,
//! which is not a flag, and holds it there. The background limit
//! (`fps_background`) lowers the same frame limiter while another window is in
//! front, with or without FPS Unlocker.
//!
//! The settings file way (`fps_unlocker_enabled`) sets `FramerateCap` in
//! Roblox's GlobalBasicSettings file, which Roblox reads when it starts. Roblox
//! writes its own value back (in-game Maximum Frame Rate, and on exit), so the
//! file is checked every second. Roblox's own value is kept and put back when
//! this is off.

use std::time::Duration;

use fs_core::fps::{clamp_cap, UNLOCK_FPS_VALUE};
use serde_json::Value;

use crate::{settings::fps_cap, Live, LiveFlags, Studio, UiEvent};

const RESTORE_KEY: &str = "fps_restore_cap";
/// The cap the FPS flag's key goes back to from 60 FPS.
const BACK_KEY: &str = "fps_cap_back";
/// Seconds in a row Roblox may put its own frame time back before this client
/// is left alone, and its frame limiter may stay unfound (it may still load).
const LIVE_TRIES: u32 = 15;
const FIND_TRIES: u32 = 60;
/// A client younger than this may still be loading: not slowed down.
const LOADING: Duration = Duration::from_secs(30);
const ROBLOX_DEFAULT: i64 = 60;
const ROBLOX_MAX: i64 = 240;

#[derive(Default)]
pub(crate) struct FpsFile {
    /// The value Bunny Fast Flag Manager last wrote, so it isn't taken for Roblox's own.
    last: Option<i64>,
    live: Option<LiveCap>,
}

/// The cap set in one running client.
#[derive(Clone, Copy, Default)]
struct LiveCap {
    pid: u32,
    /// Roblox's own frame time, and the one written over it.
    own: Option<f64>,
    wrote: Option<f64>,
    failed: u32,
    missing: u32,
    /// The cap and the background limit last logged: going back and forth
    /// between windows must not fill the Console.
    said: Option<i64>,
    said_low: Option<i64>,
}

fn frame_time(fps: i64) -> f64 {
    1.0 / fps as f64
}

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= b * 1e-6
}

pub(crate) fn shown(cap: i64) -> String {
    if cap >= UNLOCK_FPS_VALUE {
        "Unlimited".into()
    } else {
        format!("{cap} FPS")
    }
}

impl Studio {
    fn fps_setting(&self) -> (bool, i64, Option<i64>) {
        let st = self.inner.state.lock();
        (st.settings.fps_file(), fps_cap(&st.settings), st.settings.get(RESTORE_KEY).and_then(Value::as_i64))
    }

    fn fps_write(&self, value: i64) -> (bool, String) {
        self.inner.live.lock().fps.last = Some(value);
        self.inner.roblox.unlock_fps(value)
    }

    /// Keep Roblox's own value before the cap replaces it.
    fn fps_remember(&self, current: Option<i64>, cap: i64) {
        let Some(v) = current.filter(|v| *v != cap) else { return };
        if self.inner.live.lock().fps.last == Some(v) {
            return;
        }
        let mut st = self.inner.state.lock();
        if st.settings.get(RESTORE_KEY).and_then(Value::as_i64) != Some(v) {
            st.settings.set(RESTORE_KEY, v);
            self.save_settings(&st.settings);
        }
    }

    /// On: the cap into the file. Returns whether the file changed.
    pub(crate) fn fps_apply(&self) -> bool {
        let (on, cap, _) = self.fps_setting();
        if !on {
            return false;
        }
        self.fps_remember(self.inner.roblox.fps_file_cap(), cap);
        self.fps_write(cap).0
    }

    /// Off: Roblox's own value back, if the file still holds the cap.
    pub(crate) fn fps_restore(&self) -> bool {
        let (on, cap, restore) = self.fps_setting();
        if on || self.inner.roblox.fps_file_cap() != Some(cap) {
            return false;
        }
        self.fps_write(restore.unwrap_or(-1)).0
    }

    /// Roblox's own frame time by its settings file, for when the cap was
    /// already in place (set before this app was restarted).
    fn fps_own_guess(&self) -> f64 {
        let cap = self.inner.roblox.fps_file_cap().filter(|c| *c > 0).unwrap_or(ROBLOX_DEFAULT);
        frame_time(cap.min(ROBLOX_MAX))
    }

    /// Every second, and right after a change.
    pub(crate) fn fps_live_tick(&self) {
        self.fps_hold(false);
    }

    /// Right after the user changed a setting: also for a client that was given
    /// up on.
    pub(crate) fn fps_changed(&self) {
        {
            let _gate = self.inner.fps_gate.lock();
            if let Some(l) = self.inner.live.lock().fps.live.as_mut() {
                (l.failed, l.missing) = (0, 0);
            }
        }
        self.fps_live_tick();
    }

    /// The app is closing: the game must not stay at its background frame rate.
    pub fn fps_leave(&self) {
        self.fps_hold(true);
    }

    /// Hold the wanted cap in the running client, or put Roblox's own frame
    /// time back once none is wanted.
    fn fps_hold(&self, leaving: bool) {
        let mut closing = self.inner.fps_gate.lock();
        if *closing {
            return;
        }
        *closing = leaving;
        let (on, file, cap, low) = {
            let st = self.inner.state.lock();
            let s = &st.settings;
            (s.fps_live(), s.fps_file(), fps_cap(s), s.fps_background())
        };
        let held = self.inner.live.lock().fps.live;
        if !on && low.is_none() && held.is_none() {
            return;
        }
        let c = match self.inner.roblox.live_fps() {
            Live::Ready(c) => c,
            Live::Unavailable(_) => return,
            Live::NotRunning => {
                self.inner.live.lock().fps.live = None;
                return;
            }
        };
        let seen = held.filter(|h| h.pid == c.pid());
        let mut s = seen.unwrap_or(LiveCap { pid: c.pid(), ..LiveCap::default() });
        (s.said, s.said_low) = (s.said.filter(|_| on), s.said_low.filter(|_| low.is_some()));
        let loading = c.started().and_then(|t| t.elapsed().ok()).is_some_and(|t| t < LOADING);
        let behind = !leaving && !loading && self.inner.roblox.foreground_pid() != Some(c.pid());
        let limit = low.filter(|_| behind).map(|n| if on || file { n.min(cap) } else { n });
        let want = limit.or(on.then_some(cap));
        let lost = s.missing >= FIND_TRIES;
        match want {
            Some(_) if lost || s.failed >= LIVE_TRIES => return,
            None if lost || (seen.is_some() && s.wrote.is_none()) => {
                s.wrote = None;
                self.inner.live.lock().fps.live = low.map(|_| s);
                return;
            }
            _ => {}
        }
        let now = c.frame_delay();
        s.missing = if now.is_some() { 0 } else { s.missing + 1 };
        match seen {
            // Left in the game by a copy of this app that didn't close properly.
            None => s.wrote = now.filter(|d| low.is_some_and(|n| same(*d, frame_time(n)))),
            Some(h) if h.wrote.is_none() && h.missing == 0 => s.own = now.or(s.own),
            _ => {}
        }
        match want {
            Some(fps) => self.fps_set(&*c, &mut s, now, fps, (on, file, limit.is_some())),
            None => {
                let ours = s.wrote.zip(now).is_some_and(|(w, d)| same(d, w));
                let own = s.own.unwrap_or_else(|| self.fps_own_guess());
                let back = ours && c.set_frame_delay(own);
                if back && low.is_none() {
                    self.console().info("[*] FPS: Roblox's own frame rate is back in the running game");
                }
                if now.is_some() && back == ours {
                    s.wrote = None;
                }
            }
        }
        let done = want.is_none() && low.is_none() && s.wrote.is_none();
        self.inner.live.lock().fps.live = (!done).then_some(s);
    }

    /// Set `fps` over the frame time held `now`.
    fn fps_set(
        &self,
        c: &dyn LiveFlags,
        s: &mut LiveCap,
        now: Option<f64>,
        fps: i64,
        (on, file, limited): (bool, bool, bool),
    ) {
        let tag = if on { "FPS Unlocker" } else { "Lower FPS in the background" };
        let instead = match (on, file) {
            (true, true) => "the cap applies the next time Roblox starts",
            (true, false) => "turn on \"Set the cap in Roblox's settings file\" instead",
            (false, _) => "it has no effect until Roblox starts again",
        };
        let want = frame_time(fps);
        match now {
            Some(d) if same(d, want) => {
                s.failed = 0;
                s.wrote = Some(want);
            }
            Some(d) => {
                if !s.wrote.is_some_and(|w| same(d, w)) {
                    s.failed += u32::from(s.wrote.is_some());
                    s.own = Some(d);
                }
                if !c.set_frame_delay(want) {
                    s.failed += 1;
                } else {
                    s.wrote = Some(want);
                    let said = if limited { &mut s.said_low } else { &mut s.said };
                    if s.failed == 0 && said.replace(fps) != Some(fps) {
                        self.console().ok(if limited {
                            format!("[+] FPS: {} while Roblox is in the background", shown(fps))
                        } else {
                            format!("[+] FPS Unlocker: {} set in the running game", shown(fps))
                        });
                    }
                }
                if s.failed >= LIVE_TRIES {
                    self.console()
                        .warn(format!("[!] {tag}: Roblox keeps its own frame rate in this session — {instead}"));
                }
            }
            None if s.missing >= FIND_TRIES => self
                .console()
                .warn(format!("[!] {tag}: couldn't find the frame limiter in this Roblox version — {instead}")),
            None => {}
        }
    }

    /// Roblox went behind another window or came back: change its frame rate
    /// now, not within the next second.
    pub(crate) fn fps_watch_front(&self, was: &mut Option<bool>) {
        let low = self.inner.state.lock().settings.fps_background().is_some();
        let pid = self.inner.live.lock().seen_pid.filter(|_| low);
        let front = pid.map(|p| self.inner.roblox.foreground_pid() == Some(p));
        let before = std::mem::replace(was, front);
        if before.is_some() && front.is_some() && before != front {
            self.fps_live_tick();
        }
    }

    /// The FPS flag's key while a cap is on: the next of its cycle values, or
    /// 60 FPS and back.
    pub(crate) fn switch_fps_cap(&self, states: &[String]) {
        let (next, live) = {
            let mut st = self.inner.state.lock();
            let cap = fps_cap(&st.settings);
            let mut states: Vec<i64> = states.iter().filter_map(|s| clamp_cap(s.trim().parse().ok()?)).collect();
            states.dedup();
            let next = match states.iter().position(|s| *s == cap) {
                Some(i) => states[(i + 1) % states.len()],
                None if !states.is_empty() => states[0],
                None if cap == ROBLOX_DEFAULT => {
                    st.settings.get(BACK_KEY).and_then(Value::as_i64).unwrap_or(UNLOCK_FPS_VALUE)
                }
                None => {
                    st.settings.set(BACK_KEY, cap);
                    ROBLOX_DEFAULT
                }
            };
            (next, st.settings.fps_live())
        };
        self.set_fps_cap(next as f64);
        if !live {
            self.console()
                .info("[HOTKEY] Turn on FPS Unlocker in Settings \u{203a} Performance to change the running game");
        }
        self.emit(UiEvent::Settings);
    }

    /// Every second: Roblox may have written its own value back.
    pub(crate) fn fps_tick(&self) {
        let (on, cap, _) = self.fps_setting();
        if !on {
            self.fps_restore();
            return;
        }
        if self.inner.roblox.fps_file_cap() == Some(cap) {
            return;
        }
        if self.fps_apply() {
            let when = if self.inner.roblox.running_pid().is_some() {
                "applies the next time Roblox starts"
            } else {
                "ready for the next Roblox start"
            };
            self.console()
                .info(format!("[*] FPS cap: Roblox changed its settings file — set {} again ({when})", shown(cap)));
        }
    }
}
