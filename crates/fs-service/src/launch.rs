//! Launch Roblox (Launch, Kill & Relaunch, and Play links when Bunny Fast Flag Manager
//! opens them), optionally writing compiled flags before it runs.

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use fs_core::clientapp;
use fs_core::flags::UserFlag;
use fs_core::live::{early_builtin, fits, pack, EarlyEntry};
use fs_core::names::{clean_flag_name, is_fps_flag, FlagType};
use serde_json::{json, Value};

use crate::live::{live_type, status_without_live};
use crate::{server, EarlyPlan, Studio, UiEvent};

/// How long a fresh Roblox gets to show it stayed open.
const START_CHECK: Duration = Duration::from_secs(3);

/// The enabled bool / int flags of `saved`'s compiled list, packed as the
/// live apply writes them.
pub(crate) fn early_plan(flags: &[UserFlag], fps_unlock: bool, saved: &Value) -> Vec<EarlyEntry> {
    let mut seen = HashSet::new();
    flags
        .iter()
        .filter(|f| f.enabled && !(fps_unlock && is_fps_flag(&f.name)))
        .filter_map(|f| {
            let clean = clean_flag_name(&f.name);
            let rva = saved["flags"].get(clean)?.as_u64()? as usize;
            let meta = saved["meta"].get(clean)?;
            let (_, builtin) = early_builtin(meta)?;
            let ty = live_type(f);
            if !fits(ty, meta.get(0)?.as_str()?) {
                return None;
            }
            let data = pack(ty, &f.value).ok().filter(|d| d.len() == builtin.len())?;
            seen.insert(clean.to_string()).then(|| EarlyEntry { name: clean.to_string(), rva, data, builtin })
        })
        .collect()
}

/// Enabled bool / int flags the exe of a build that never ran doesn't list.
pub(crate) fn not_in_exe(flags: &[UserFlag], saved: &Value) -> Vec<String> {
    if saved["source"] != "exe" {
        return Vec::new();
    }
    flags
        .iter()
        .filter(|f| f.enabled && matches!(live_type(f), FlagType::Bool | FlagType::Int))
        .filter(|f| saved["flags"].get(clean_flag_name(&f.name)).is_none())
        .map(|f| f.name.clone())
        .collect()
}

fn sentinel_entries(names: &[String], saved: &Value) -> Vec<EarlyEntry> {
    names
        .iter()
        .filter_map(|n| {
            let rva = saved["flags"].get(n)?.as_u64()? as usize;
            let (_, builtin) = early_builtin(saved["meta"].get(n)?)?;
            Some(EarlyEntry { name: n.clone(), rva, data: builtin.clone(), builtin })
        })
        .collect()
}

impl Studio {
    fn early_for_launch(&self) -> Option<EarlyPlan> {
        let st = self.inner.state.lock();
        if !st.settings.bool("early_write", false) {
            return None;
        }
        let why = if st.settings.killswitch_active() {
            "flags are paused"
        } else if st.settings.get("scheduled_apply_delay").and_then(Value::as_f64).unwrap_or(0.0) > 0.0 {
            "Scheduled Apply delays the writes"
        } else {
            ""
        };
        if !why.is_empty() {
            self.console().info(format!("[*] Write flags before Roblox starts: off for this launch ({why})"));
            return None;
        }
        let (flags, fps) = (st.flags.clone(), st.settings.fps_unlocker_enabled());
        let skip: HashSet<String> = flags.iter().map(|f| clean_flag_name(&f.name).to_string()).collect();
        let known = st.known.clone();
        drop(st);
        let watch = server::early_sentinels(&known, &mut self.inner.server.lock(), &skip);
        let me = self.clone();
        Some(Box::new(move |saved: &Value| {
            let missing = not_in_exe(&flags, saved);
            if !missing.is_empty() {
                let more = if missing.len() > 3 { format!(", +{}", missing.len() - 3) } else { String::new() };
                me.console().info(format!(
                    "[*] Write flags before Roblox starts: {} flag(s) aren't in this new version's exe and wait until Roblox runs ({}{more})",
                    missing.len(),
                    missing[..missing.len().min(3)].join(", ")
                ));
            }
            (early_plan(&flags, fps, saved), sentinel_entries(&watch, saved))
        }))
    }

    fn write_json_now(&self) -> bool {
        self.unlock_fps_if_on();
        let dict = {
            let st = self.inner.state.lock();
            clientapp::build_clientapp(&st.flags, &st.known, st.settings.fps_unlocker_enabled())
        };
        let (ok, msg) = self.inner.roblox.apply_json(&dict);
        if ok {
            self.console().ok(format!("[+] Settings file: {msg}"));
        } else {
            self.console().error(format!("[-] Settings file: {msg}"));
        }
        ok
    }

    /// Launch Roblox. An explicit launch turns the Flags switch back on.
    pub fn launch_and_apply(&self) -> Value {
        self.start_launch(false)
    }

    /// Kill & Relaunch.
    pub fn reapply_flags(&self) -> Value {
        self.start_launch(true)
    }

    fn start_launch(&self, kill_first: bool) -> Value {
        if self.inner.launching.swap(true, Ordering::SeqCst) {
            self.console().warn("[-] Busy launching Roblox, please wait...");
            return json!({"ok": false});
        }
        if self.resume_flags().is_some() {
            self.emit(UiEvent::Killswitch);
        }
        let me = self.clone();
        std::thread::spawn(move || {
            if kill_first {
                let n = me.inner.roblox.kill_roblox();
                if n > 0 {
                    me.console().info(format!("[*] Closed {n} Roblox process(es)"));
                    std::thread::sleep(Duration::from_millis(1500));
                } else {
                    me.console().info("[*] Roblox isn't running — starting it...");
                }
            }
            me.run_launch();
            me.inner.launching.store(false, Ordering::SeqCst);
            me.emit(UiEvent::Refresh);
        });
        json!({"ok": true})
    }

    fn mark_launched(&self, pid: u32) {
        let mut ls = self.inner.live.lock();
        ls.seen_pid = Some(pid);
        ls.seen_at = Some(Instant::now());
        ls.applied_pid = None;
        ls.unwritable.clear();
    }

    fn set_statuses_without_live(&self) {
        let known = self.known();
        let mut st = self.inner.state.lock();
        for f in st.flags.iter_mut().filter(|f| f.enabled) {
            f.status = Some(status_without_live(f, &known).into());
        }
    }

    fn run_launch(&self) {
        let has_flags = !self.inner.state.lock().flags.is_empty();
        if has_flags {
            self.console().info("[*] Saving your flags to Roblox's settings file...");
            self.write_json_now();
            self.console().info("[*] Starting Roblox with your flags...");
        } else {
            self.console().info("[*] Starting Roblox (you have no flags to apply)...");
        }
        let pid = match self.inner.roblox.launch("-app", self.early_for_launch()) {
            Ok(pid) => pid,
            Err(e) => {
                self.console().error(format!("[-] Launch failed — {e}"));
                if has_flags {
                    self.console()
                        .warn("    Flags are saved to JSON; start Roblox yourself to load the allowlisted ones.");
                    self.set_statuses_without_live();
                }
                return;
            }
        };
        self.mark_launched(pid);
        self.console().ok(format!("[+] Roblox launched (PID {pid})"));
        if !has_flags {
            return;
        }
        std::thread::sleep(START_CHECK);
        if !self.inner.roblox.pid_alive(pid) {
            self.console().error("[-] Roblox did not start — it closed right after launch.");
            self.console().warn(
                "    Likely: your Roblox build is out of date (Settings › Advanced › Update), the install is broken, or antivirus blocked it. Your flags are saved to JSON.",
            );
            self.set_statuses_without_live();
            return;
        }
        self.inject(false);
    }

    /// A Play link opened with Bunny Fast Flag Manager as the handler: write the startup
    /// flags (twice at most), then start the build with the link.
    pub fn launch_link(&self, link: &str) -> Result<u32, String> {
        if !self.write_json_now() && !self.write_json_now() {
            return Err(
                "Bunny Fast Flag Manager couldn't write your flags into ClientAppSettings.json, so it didn't start the game."
                    .into(),
            );
        }
        self.console().info("[*] Play: saved your flags to Roblox's settings file");
        let pid = self.inner.roblox.launch(link, self.early_for_launch())?;
        self.console().ok(format!("[+] Roblox launched (PID {pid})"));
        Ok(pid)
    }

    /// Whether the startup flags in ClientAppSettings.json hold anything.
    pub fn has_startup_flags(&self) -> bool {
        let st = self.inner.state.lock();
        !clientapp::build_clientapp(&st.flags, &st.known, st.settings.fps_unlocker_enabled()).is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_flags_an_exe_read_lacks() {
        let flags: Vec<UserFlag> = serde_json::from_value(json!([
            {"name": "DFIntHere", "value": "5", "type": "int", "enabled": true},
            {"name": "FFlagLuauThing", "value": "True", "type": "bool", "enabled": true},
            {"name": "FFlagOff", "value": "True", "type": "bool", "enabled": false},
            {"name": "FStringText", "value": "a", "type": "string", "enabled": true},
        ]))
        .expect("flags");
        let mut saved = json!({"source": "exe", "flags": {"Here": 16}, "meta": {"Here": ["DFInt", "1"]}});
        assert_eq!(not_in_exe(&flags, &saved), ["FFlagLuauThing"]);
        let plan = early_plan(&flags, false, &saved);
        assert_eq!((plan.len(), plan[0].rva), (1, 16));
        saved["source"] = Value::Null;
        assert!(not_in_exe(&flags, &saved).is_empty(), "a full read isn't reported");
    }
}
