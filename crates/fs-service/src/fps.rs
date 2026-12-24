//! FPS Unlocker: the cap is `FramerateCap` in Roblox's GlobalBasicSettings
//! file, which Roblox reads when it starts. Roblox writes its own value back
//! (in-game Maximum Frame Rate, and on exit), so the file is checked every
//! second. Roblox's own value is kept and put back when the unlocker is off.
//!
//! `fps_live` (off by default) also sets the cap in the running client's
//! frame limiter, which is not a flag.

use fs_core::fps::UNLOCK_FPS_VALUE;
use serde_json::Value;

use crate::{settings::fps_cap, Live, Studio};

const RESTORE_KEY: &str = "fps_restore_cap";
/// Seconds in a row Roblox may put its own frame time back, or its frame
/// limiter may stay unfound, before this client is left alone.
const LIVE_TRIES: u32 = 15;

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
        (
            st.settings.fps_unlocker_enabled(),
            fps_cap(&st.settings),
            st.settings.get(RESTORE_KEY).and_then(Value::as_i64),
        )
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

    /// Unlocker on: the cap into the file. Returns whether the file changed.
    pub(crate) fn fps_apply(&self) -> bool {
        let (on, cap, _) = self.fps_setting();
        if !on {
            return false;
        }
        self.fps_remember(self.inner.roblox.fps_file_cap(), cap);
        self.fps_write(cap).0
    }

    /// Unlocker off: Roblox's own value back, if the file still holds the cap.
    pub(crate) fn fps_restore(&self) -> bool {
        let (on, cap, restore) = self.fps_setting();
        if on || self.inner.roblox.fps_file_cap() != Some(cap) {
            return false;
        }
        self.fps_write(restore.unwrap_or(-1)).0
    }

    pub(crate) fn fps_is_live(&self) -> bool {
        let st = self.inner.state.lock();
        st.settings.fps_unlocker_enabled() && st.settings.bool("fps_live", false)
    }

    /// Every second: hold the cap in the running client, or put Roblox's own
    /// frame time back once this is turned off.
    pub(crate) fn fps_live_tick(&self) {
        let on = self.fps_is_live();
        let held = self.inner.live.lock().fps.live;
        if !on && held.is_none() {
            return;
        }
        let Live::Ready(c) = self.live(false) else {
            if self.inner.roblox.running_pid().is_none() {
                self.inner.live.lock().fps.live = None;
            }
            return;
        };
        let mut s =
            held.filter(|h| h.pid == c.pid()).unwrap_or(LiveCap { pid: c.pid(), own: None, wrote: None, failed: 0 });
        if !on {
            if let (Some(own), Some(wrote)) = (s.own, s.wrote) {
                if c.frame_delay().is_some_and(|d| same(d, wrote)) && c.set_frame_delay(own) {
                    self.console().info("[*] FPS Unlocker: put Roblox's own frame rate back in the running game");
                }
            }
            self.inner.live.lock().fps.live = None;
            return;
        }
        if s.failed >= LIVE_TRIES {
            return;
        }
        let cap = self.fps_setting().1;
        let want = 1.0 / cap as f64;
        match c.frame_delay() {
            Some(d) if same(d, want) => {
                s.failed = 0;
                s.wrote = s.wrote.map(|_| want);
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
                    self.console().warn("[!] FPS Unlocker: Roblox keeps its own frame rate in this session, so the cap applies the next time Roblox starts");
                }
            }
            None => {
                s.failed += 1;
                if s.failed >= LIVE_TRIES {
                    self.console().warn("[!] FPS Unlocker: couldn't find the frame limiter in this Roblox version, so the cap applies the next time Roblox starts");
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
            self.console().info(format!(
                "[*] FPS Unlocker: Roblox changed its frame rate setting — set {} again ({when})",
                shown(cap)
            ));
        }
    }
}
