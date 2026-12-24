//! The FPS cap, set in two independent ways.
//!
//! FPS Unlocker (`fps_live`) sets it in the running client's frame limiter,
//! which is not a flag, and holds it there.
//!
//! The settings file way (`fps_unlocker_enabled`) sets `FramerateCap` in
//! Roblox's GlobalBasicSettings file, which Roblox reads when it starts. Roblox writes its own value back
//! (in-game Maximum Frame Rate, and on exit), so the file is checked every
//! second. Roblox's own value is kept and put back when this is off.

use fs_core::fps::UNLOCK_FPS_VALUE;
use serde_json::Value;

use crate::{settings::fps_cap, Live, Studio};

const RESTORE_KEY: &str = "fps_restore_cap";
/// Seconds in a row Roblox may put its own frame time back before this client
/// is left alone, and its frame limiter may stay unfound (it may still load).
const LIVE_TRIES: u32 = 15;
const FIND_TRIES: u32 = 60;
const ROBLOX_DEFAULT: i64 = 60;
const ROBLOX_MAX: i64 = 240;

#[derive(Default)]
pub(crate) struct FpsFile {
    /// The value Bunny Fast Flag Manager last wrote, so it isn't taken for Roblox's own.
    last: Option<i64>,
    live: Option<LiveCap>,
}

/// The cap set in one running client.
#[derive(Clone, Copy)]
struct LiveCap {
    pid: u32,
    /// Roblox's own frame time, and the one written over it.
    own: Option<f64>,
    wrote: Option<f64>,
    failed: u32,
    missing: u32,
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
        1.0 / cap.min(ROBLOX_MAX) as f64
    }

    /// Every second: hold the cap in the running client, or put Roblox's own
    /// frame time back once this is turned off.
    pub(crate) fn fps_live_tick(&self) {
        let (on, file) = {
            let st = self.inner.state.lock();
            (st.settings.fps_live(), st.settings.fps_file())
        };
        let held = self.inner.live.lock().fps.live;
        if !on && held.is_none() {
            return;
        }
        let Live::Ready(c) = self.inner.roblox.live_fps() else {
            if self.inner.roblox.running_pid().is_none() {
                self.inner.live.lock().fps.live = None;
            }
            return;
        };
        let mut s = held.filter(|h| h.pid == c.pid()).unwrap_or(LiveCap {
            pid: c.pid(),
            own: None,
            wrote: None,
            failed: 0,
            missing: 0,
        });
        if !on {
            if let Some(wrote) = s.wrote {
                let own = s.own.unwrap_or_else(|| self.fps_own_guess());
                if c.frame_delay().is_some_and(|d| same(d, wrote)) && c.set_frame_delay(own) {
                    self.console().info("[*] FPS Unlocker: put Roblox's own frame rate back in the running game");
                }
            }
            self.inner.live.lock().fps.live = None;
            return;
        }
        if s.failed >= LIVE_TRIES || s.missing >= FIND_TRIES {
            return;
        }
        let instead = if file {
            "the cap applies the next time Roblox starts"
        } else {
            "turn on \"Set the cap in Roblox's settings file\" instead"
        };
        let cap = self.fps_setting().1;
        let want = 1.0 / cap as f64;
        let now = c.frame_delay();
        s.missing = if now.is_some() { 0 } else { s.missing + 1 };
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
                if c.set_frame_delay(want) {
                    if s.failed == 0 {
                        self.console().ok(format!("[+] FPS Unlocker: {} set in the running game", shown(cap)));
                    }
                    s.wrote = Some(want);
                } else {
                    s.failed += 1;
                }
                if s.failed >= LIVE_TRIES {
                    self.console()
                        .warn(format!("[!] FPS Unlocker: Roblox keeps its own frame rate in this session — {instead}"));
                }
            }
            None => {
                if s.missing >= FIND_TRIES {
                    self.console().warn(format!(
                        "[!] FPS Unlocker: couldn't find the frame limiter in this Roblox version — {instead}"
                    ));
                }
            }
        }
        self.inner.live.lock().fps.live = Some(s);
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
