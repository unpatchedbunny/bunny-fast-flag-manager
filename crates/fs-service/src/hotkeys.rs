//! Global hotkeys: the Flags on/off key, and per-flag binds (switch a flag's
//! value) and toggle binds (turn a flag off and back on), written live.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fs_core::flags::json_to_text;
use fs_core::hotkey::{parse_bind, Bind};
use fs_core::live::should_write;
use fs_core::names::{is_fps_flag, FlagType};

use crate::live::{is_log, live_type};
use crate::{Live, LiveWrite, Studio, UiEvent};

const TICK: Duration = Duration::from_millis(50);
const COOLDOWN: Duration = Duration::from_millis(200);
const AFTER_TRIGGER: Duration = Duration::from_millis(100);
/// Binds stay quiet this long after Roblox is first seen.
const ATTACH_GRACE: Duration = Duration::from_secs(5);
const HINT_EVERY: Duration = Duration::from_secs(3);
const FPS_FLAG: &str = "TaskSchedulerTargetFps";

#[derive(Default)]
struct Keys {
    down: HashMap<u16, bool>,
    ks_key: Option<u16>,
    last_trigger: Option<Instant>,
    last_idle_log: Option<Instant>,
    /// Whether Roblox was in front, for the background frame rate.
    front: Option<bool>,
    hints: HashMap<String, Instant>,
}

impl Keys {
    fn cooling(&self) -> bool {
        self.last_trigger.is_some_and(|t| t.elapsed() < COOLDOWN)
    }
}

impl Studio {
    /// While a bind picker or menu is open, keys go to the UI only.
    pub fn set_hotkeys_inhibited(&self, inhibited: bool) {
        self.inner.hotkeys_inhibited.store(inhibited, Ordering::Release);
    }

    pub fn start_hotkeys(&self) {
        if self.inner.hotkeys.swap(true, Ordering::AcqRel) {
            return;
        }
        let weak = Arc::downgrade(&self.inner);
        std::thread::spawn(move || {
            let mut keys = Keys::default();
            loop {
                std::thread::sleep(TICK);
                let Some(inner) = weak.upgrade() else { return };
                let me = Studio { inner };
                me.fps_watch_front(&mut keys.front);
                if me.hotkey_tick(&mut keys) {
                    std::thread::sleep(AFTER_TRIGGER);
                }
            }
        });
    }

    /// One poll of the keyboard; true when something fired.
    fn hotkey_tick(&self, k: &mut Keys) -> bool {
        if self.inner.hotkeys_inhibited.load(Ordering::Acquire) {
            return false;
        }
        let (ks, focus_only, binds) = {
            let st = self.inner.state.lock();
            let binds: Vec<(Option<Bind>, Option<Bind>)> =
                st.flags.iter().map(|f| (parse_bind(&f.bind), parse_bind(&f.unapply_bind))).collect();
            (parse_bind(&st.settings.str("killswitch_bind", "")), st.settings.bool("hotkeys_focus_only", true), binds)
        };
        let ks_key = ks.as_ref().map(|b| b.key);
        if ks_key != k.ks_key {
            // The press that set a new Flags on/off key must not fire it.
            if let Some(key) = ks_key {
                k.down.insert(key, true);
            }
            k.ks_key = ks_key;
        }
        let mut watch: Vec<u16> = binds.iter().flat_map(|(a, b)| [a, b]).flatten().map(|b| b.key).collect();
        watch.extend(ks_key);
        watch.sort_unstable();
        watch.dedup();
        let port = &self.inner.roblox;
        let mut pressed = Vec::new();
        for key in watch {
            let now = port.key_down(key);
            if now && !k.down.get(&key).copied().unwrap_or(false) {
                pressed.push(key);
            }
            k.down.insert(key, now);
        }
        if pressed.is_empty() {
            return false;
        }
        let fires = |b: &Option<Bind>| {
            b.as_ref().is_some_and(|b| pressed.contains(&b.key) && b.modifiers.iter().all(|&m| port.key_down(m)))
        };
        let fg = if focus_only { port.foreground_pid() } else { None };
        let rbx = port.running_pid();

        if fires(&ks) {
            if focus_only && fg != rbx && fg != Some(std::process::id()) {
                return false;
            }
            if k.cooling() {
                return false;
            }
            k.last_trigger = Some(Instant::now());
            if self.inner.state.lock().settings.killswitch_active() {
                self.restore_flags();
            } else {
                self.disable_all_flags();
            }
            return true;
        }
        let Some(rbx) = rbx else {
            if k.last_idle_log.is_none_or(|t| t.elapsed() > HINT_EVERY) {
                k.last_idle_log = Some(Instant::now());
                self.console().log("[-] Binds are only active while Roblox is running.", [255, 150, 150]);
            }
            return false;
        };
        if focus_only && fg != Some(rbx) {
            return false;
        }
        let seen = self.inner.live.lock().seen_at;
        if seen.is_none_or(|t| t.elapsed() < ATTACH_GRACE) || k.cooling() {
            return false;
        }
        let hit: Vec<(usize, bool, bool)> = binds
            .iter()
            .enumerate()
            .filter_map(|(i, (bind, toggle))| {
                let (b, t) = (fires(bind), fires(toggle));
                (b || t).then_some((i, b, t))
            })
            .collect();
        if hit.is_empty() {
            return false;
        }
        let fired = self.run_binds(&hit, k);
        if fired {
            k.last_trigger = Some(Instant::now());
        }
        fired
    }

    fn run_binds(&self, hit: &[(usize, bool, bool)], k: &mut Keys) -> bool {
        let known = self.known();
        let live = match self.live(false) {
            Live::Ready(c) => Some(c),
            _ => None,
        };
        let (mut changed, mut fired, mut fps_states) = (false, false, None);
        let mut log: Vec<(String, [u8; 3])> = Vec::new();
        {
            let mut st = self.inner.state.lock();
            let (fps_on, to) = (st.settings.fps_unlocker_enabled(), st.settings.reset_target());
            for &(i, bind, toggle) in hit {
                let Some(f) = st.flags.get_mut(i) else { continue };
                let name = f.name.clone();
                let ty = live_type(f);
                // While an FPS cap is on, it sets the frame rate and not this flag.
                let for_cap = fps_on && is_fps_flag(&name);
                let writable = live.as_ref().filter(|c| !for_cap && !is_log(&name, &known) && c.fits(&name, ty));
                if toggle {
                    changed = true;
                    fired = true;
                    if f.enabled {
                        f.enabled = false;
                        log.push((format!("[HOTKEY] Toggled OFF {name}"), [255, 150, 150]));
                        if let (Some(c), Some((back, _))) = (writable, self.reset_value(f, &known, to, false)) {
                            c.write(&name, ty, &back);
                            f.live = false;
                        }
                    } else {
                        f.enabled = true;
                        log.push((format!("[HOTKEY] Toggled ON {name}"), [100, 255, 100]));
                        if let Some(c) = writable.filter(|_| ty != FlagType::String) {
                            if f.original_value.is_none() {
                                f.original_value = c.read(&name, ty);
                            }
                            f.live |= c.write(&name, ty, &f.value) == LiveWrite::Done;
                        }
                    }
                }
                if !bind || !f.enabled {
                    continue;
                }
                if for_cap {
                    fps_states = Some(f.cycle_states.iter().map(json_to_text).collect::<Vec<_>>());
                    fired = true;
                    continue;
                }
                let next = if name == FPS_FLAG {
                    if f.value == "10" { "9999" } else { "10" }.to_string()
                } else if !f.cycle_states.is_empty() {
                    let states: Vec<String> = f.cycle_states.iter().map(json_to_text).collect();
                    let at = states.iter().position(|s| *s == f.value);
                    states[at.map_or(0, |i| (i + 1) % states.len())].clone()
                } else if ty == FlagType::Bool {
                    if matches!(f.value.to_lowercase().as_str(), "true" | "1") { "false" } else { "true" }.to_string()
                } else {
                    if k.hints.get(&name).is_none_or(|t| t.elapsed() > HINT_EVERY) {
                        k.hints.insert(name.clone(), Instant::now());
                        log.push((
                            format!(
                                "[HOTKEY] {name} is a {ty} flag — add cycle values (right-click › Bind) to switch it with a key"
                            ),
                            [255, 200, 100],
                        ));
                    }
                    continue;
                };
                f.value.clone_from(&next);
                changed = true;
                fired = true;
                let Some(c) = writable else {
                    log.push((format!("[HOTKEY] {name} -> {next} (written on the next Apply)"), [100, 255, 255]));
                    continue;
                };
                if f.original_value.is_none() {
                    f.original_value = c.read(&name, ty).filter(|cur| should_write(Some(cur), &next, ty));
                }
                match c.write(&name, ty, &next) {
                    LiveWrite::Done => {
                        f.live = true;
                        log.push((format!("[HOTKEY] Toggled {name} to {next} (Success)"), [100, 255, 100]));
                    }
                    other => log.push((format!("[HOTKEY] Failed to toggle {name}: {other:?}"), [255, 100, 100])),
                }
            }
        }
        for (line, color) in log {
            self.console().log(line, color);
        }
        if let Some(states) = fps_states {
            self.switch_fps_cap(&states);
        }
        if changed {
            self.save_flags();
            self.inner.needs_refresh.store(true, Ordering::Release);
            self.emit(UiEvent::Refresh);
        }
        fired
    }
}

#[cfg(test)]
pub(crate) fn tick_for_test(s: &Studio) -> bool {
    thread_local!(static KEYS: std::cell::RefCell<Keys> = std::cell::RefCell::new(Keys::default()));
    KEYS.with(|k| {
        let mut k = k.borrow_mut();
        k.last_trigger = None;
        s.hotkey_tick(&mut k)
    })
}
