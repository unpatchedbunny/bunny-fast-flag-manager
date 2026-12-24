//! Editor › Check: what each flag in the user's list does right now.

use std::time::Duration;

use fs_core::flags::UserFlag;
use fs_core::live::should_write;
use fs_core::route;
use serde_json::{json, Value};

use crate::live::{is_log, live_type};
use crate::{Live, Studio};

/// Turbo sets a changed flag again within half a second, so a value that isn't
/// the user's is looked at once more after that.
const SECOND_LOOK: Duration = Duration::from_millis(700);

/// What is known about one flag besides the flag itself.
#[derive(Default)]
struct Facts<'a> {
    /// `route::route`: how a value can reach Roblox.
    route: &'a str,
    /// The value in the running game, and the one Roblox gives the flag itself.
    now: Option<&'a str>,
    own: Option<&'a str>,
    running: bool,
    readable: bool,
    /// The last apply went into this client, or one is on its way.
    applied: bool,
    pending: bool,
    auto_apply: bool,
    /// The game being played sets its own value.
    by_game: bool,
    /// How often it was set again after Roblox changed it.
    again: u32,
}

/// A state for the UI and a line that explains it.
fn verdict(f: &UserFlag, k: &Facts) -> (&'static str, String) {
    let ty = live_type(f);
    let is_mine = |v: Option<&str>| v.is_some_and(|v| !should_write(Some(v), &f.value, ty));
    let (state, note) = match k.route {
        _ if !f.enabled => ("off", "Turned off in your list"),
        "fps" => ("fps", "The FPS cap in Settings › Performance sets the frame rate instead"),
        "missing" => ("missing", "Your Roblox version doesn't have this flag"),
        _ if is_mine(k.own) && !k.by_game && (k.now.is_none() || is_mine(k.now)) => {
            ("same", "Same as Roblox's own value, so it changes nothing")
        }
        _ if is_mine(k.now) && k.again > 0 => {
            let times = if k.again == 1 { "once".into() } else { format!("{} times", k.again) };
            return ("works", format!("Roblox changed it back {times}, and it was set again"));
        }
        _ if is_mine(k.now) => ("works", "In the game now. If you see no difference, rejoin the server"),
        "ignored" => ("ignored", "Can't be changed while Roblox runs, and Roblox ignores it in its settings file"),
        "restart" if k.running => ("restart", "Roblox reads it only when it starts"),
        _ if !k.running && !k.auto_apply => ("ready", "Auto Apply is off: press Apply Flags to use it"),
        "restart" => ("ready", "Roblox reads it when it starts"),
        _ if !k.running => ("ready", "Set as soon as Roblox runs"),
        _ if k.pending => ("waiting", "Being set: check again in a few seconds"),
        _ if !k.readable => ("waiting", "The running game can't be read yet"),
        _ if k.now.is_none() => ("waiting", "Roblox hasn't loaded this flag yet"),
        _ if !k.applied => ("waiting", "Not in the game yet: press Apply Flags"),
        _ if k.by_game => ("changed", "The game you're playing sets its own value"),
        _ => ("changed", "Roblox set it to another value"),
    };
    (state, note.into())
}

impl Studio {
    pub fn check_flags(&self) -> Value {
        let (reader, why) = match self.live(false) {
            Live::Ready(c) => {
                self.sync_flag_list(&*c);
                (Some(c), String::new())
            }
            Live::Unavailable(why) => (None, why),
            Live::NotRunning => (None, String::new()),
        };
        let known = self.known();
        if known.is_bundled() || known.is_empty() {
            return json!({
                "ok": false,
                "error": "Bunny Fast Flag Manager hasn't read your Roblox version yet. Start Roblox, wait a few seconds, then check again."
            });
        }
        let running = self.inner.roblox.running_pid().is_some();
        let (flags, auto_apply, paused, how) = {
            let st = self.inner.state.lock();
            let how = route::How {
                early_write: st.settings.bool("early_write", false),
                fps_unlock: st.settings.fps_unlocker_enabled(),
            };
            (st.flags.clone(), st.settings.auto_apply(), st.settings.killswitch_active(), how)
        };
        let applying = self.inner.apply.lock().running;
        let (applied, pending, set_again) = {
            let ls = self.inner.live.lock();
            let applied = reader.as_ref().is_some_and(|c| ls.applied_pid == Some(c.pid()));
            (applied, applying || ls.owed || ls.scheduled.is_some(), ls.set_again.clone())
        };
        let by_game = reader.as_ref().map(|c| c.game_flags()).unwrap_or_default();
        let read = |f: &UserFlag| {
            let c = reader.as_ref().filter(|_| f.enabled && !is_log(&f.name, &known))?;
            c.read(&f.name, live_type(f))
        };
        let mut now: Vec<Option<String>> = flags.iter().map(read).collect();
        let other = |f: &UserFlag, v: &Option<String>| {
            v.as_deref().is_some_and(|v| should_write(Some(v), &f.value, live_type(f)))
        };
        if applied && flags.iter().zip(&now).any(|(f, v)| other(f, v)) {
            std::thread::sleep(SECOND_LOOK);
            for (f, v) in flags.iter().zip(now.iter_mut()).filter(|(f, v)| other(f, v)) {
                *v = read(f);
            }
        }
        let rows: Vec<Value> = flags
            .iter()
            .zip(&now)
            .map(|(f, now)| {
                let clean = f.clean_name();
                let server = self.inner.server.lock().get(clean).map(|v| v.0);
                let before = f.original_value.clone().filter(|_| f.original_captured);
                let own = server.or(before).or_else(|| known.scanned_original(&f.name).map(str::to_string));
                let held = [own.as_deref(), now.as_deref()];
                let facts = Facts {
                    route: route::route(&known, &f.name, Some(&f.value), &held, &how),
                    now: now.as_deref(),
                    own: own.as_deref(),
                    running,
                    readable: reader.is_some(),
                    applied,
                    pending,
                    auto_apply,
                    by_game: by_game.contains(clean),
                    again: set_again.get(&f.name).copied().unwrap_or(0),
                };
                let (state, mut note) = verdict(f, &facts);
                if let Some(r) = known.renamed(&f.name).filter(|_| state == "missing") {
                    note += &format!(". {} {}", if r.sure { "Its new name is" } else { "The closest one is" }, r.name);
                }
                json!({"name": f.name, "value": f.value, "state": state, "note": note, "now": now})
            })
            .collect();
        json!({"ok": true, "running": running, "paused": paused, "why": why, "rows": rows})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_what_a_flag_does() {
        let mut f = UserFlag::new("DFIntRate", "10", "int");
        let state = |f: &UserFlag, k: Facts| verdict(f, &k).0;
        let live = |now, own| Facts {
            route: "live",
            now,
            own,
            running: true,
            readable: true,
            applied: true,
            ..Facts::default()
        };
        assert_eq!(state(&f, live(Some("10"), Some("15"))), "works");
        assert_eq!(state(&f, live(Some("10"), Some("10"))), "same");
        assert_eq!(state(&f, Facts { by_game: true, ..live(Some("10"), Some("10")) }), "works", "kept over the game's");
        assert_eq!(state(&f, live(Some("15"), Some("15"))), "changed");
        assert_eq!(state(&f, live(Some("15"), Some("10"))), "changed", "Roblox's own value isn't in use");
        assert_eq!(state(&f, Facts { applied: false, ..live(Some("15"), None) }), "waiting");
        assert!(verdict(&f, &Facts { again: 3, ..live(Some("10"), None) }).1.contains("3 times"));

        assert_eq!(state(&f, Facts { route: "restart", ..live(Some("15"), None) }), "restart");
        assert_eq!(state(&f, Facts { route: "restart", ..live(Some("10"), None) }), "works", "read at the last start");
        assert_eq!(state(&f, Facts { route: "ignored", ..Facts::default() }), "ignored");
        assert_eq!(state(&f, Facts { route: "missing", ..Facts::default() }), "missing");
        assert_eq!(state(&f, Facts { route: "live", ..Facts::default() }), "ready", "Roblox is closed");
        f.enabled = false;
        assert_eq!(state(&f, live(Some("10"), None)), "off");
    }
}
