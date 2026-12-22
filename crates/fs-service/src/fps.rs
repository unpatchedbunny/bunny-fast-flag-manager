//! FPS Unlocker: the cap is `FramerateCap` in Roblox's GlobalBasicSettings
//! file, which Roblox reads when it starts. Roblox writes its own value back
//! (in-game Maximum Frame Rate, and on exit), so the file is checked every
//! second. Roblox's own value is kept and put back when the unlocker is off.

use fs_core::fps::UNLOCK_FPS_VALUE;
use serde_json::Value;

use crate::{settings::fps_cap, Studio};

const RESTORE_KEY: &str = "fps_restore_cap";

#[derive(Default)]
pub(crate) struct FpsFile {
    /// The value Bunny Fast Flag Manager last wrote, so it isn't taken for Roblox's own.
    last: Option<i64>,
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
