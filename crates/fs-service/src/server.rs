//! Server values: what Roblox's own cloud settings set each flag to.
//!
//! A live read is the server's value only for a flag that wasn't in
//! ClientAppSettings.json when this client started, isn't in the user's list,
//! that Bunny Fast Flag Manager hasn't written in this client, and that the game being
//! played doesn't set to its own value. Such reads are kept in
//! `server_values.json`, so the Browser shows them later and while Roblox is
//! closed. Nothing here touches the network.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fs_core::fileio::{self, Expect, WriteOpts};
use fs_core::known::{Kind, KnownFlags};
use fs_core::names::{clean_flag_name, infer_type_from_name, FlagType};
use serde_json::{json, Map, Value};

use crate::{LiveFlags, Studio};

/// Roblox applies its downloaded settings shortly after it starts.
pub(crate) const SETTLE: Duration = Duration::from_secs(30);
const SAVE_EVERY: Duration = Duration::from_secs(30);
const SENTINEL_MAX: usize = 40;
const SENTINEL_SHARE: f64 = 0.25;
const WAIT_POLL: Duration = Duration::from_millis(250);
const DAY: i64 = 86_400;

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub(crate) struct Server {
    path: PathBuf,
    store: Option<HashMap<String, (String, i64)>>,
    dirty: bool,
    last_save: Option<Instant>,
    version: u64,
    pid: Option<u32>,
    since: Option<SystemTime>,
    /// Clean names whose live value is not the server's in this session.
    touched: HashSet<String>,
    /// Clean names the game being played sets to its own values.
    game: HashSet<String>,
    loaded: HashMap<u32, &'static str>,
    snap_pid: Option<u32>,
    pub(crate) cover: Option<((usize, bool, bool, u64), Value)>,
}

impl Server {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            store: None,
            dirty: false,
            last_save: None,
            version: 0,
            pid: None,
            since: None,
            touched: HashSet::new(),
            game: HashSet::new(),
            loaded: HashMap::new(),
            snap_pid: None,
            cover: None,
        }
    }

    fn store(&mut self) -> &mut HashMap<String, (String, i64)> {
        let path = &self.path;
        self.store.get_or_insert_with(|| {
            let v = fileio::read_json(path, Expect::Object).into_value().unwrap_or_default();
            v.get("values")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| {
                            Some((k.clone(), (v.get(0)?.as_str()?.to_string(), v.get(1)?.as_f64()? as i64)))
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
    }

    pub(crate) fn get(&mut self, clean: &str) -> Option<(String, i64)> {
        self.store().get(clean).cloned()
    }

    pub(crate) fn values(&mut self) -> HashMap<String, String> {
        self.store().iter().map(|(k, v)| (k.clone(), v.0.clone())).collect()
    }

    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    /// Keep a server value; true when it is new or changed.
    pub(crate) fn remember(&mut self, clean: &str, value: &str) -> bool {
        let t = now();
        let old = self.store().get(clean).cloned();
        match old {
            Some((v, seen)) if v == value => {
                if t - seen >= DAY {
                    self.store().insert(clean.to_string(), (v, t));
                    self.dirty = true;
                }
                false
            }
            _ => {
                self.store().insert(clean.to_string(), (value.to_string(), t));
                self.dirty = true;
                self.version += 1;
                true
            }
        }
    }

    /// The file body to write, when it changed (at most every 30 s unless `force`).
    fn take_save(&mut self, force: bool) -> Option<Value> {
        if !self.dirty || self.store.is_none() || (!force && self.last_save.is_some_and(|t| t.elapsed() < SAVE_EVERY)) {
            return None;
        }
        self.dirty = false;
        self.last_save = Some(Instant::now());
        let values: Map<String, Value> = self.store().iter().map(|(k, (v, t))| (k.clone(), json!([v, t]))).collect();
        Some(json!({"version": 1, "values": values}))
    }
}

/// Flags the server is known to move off their built-in value: (clean
/// name, type, built-in), newest first.
fn sentinels(
    known: &KnownFlags,
    store: &HashMap<String, (String, i64)>,
    skip: &HashSet<String>,
) -> Vec<(String, FlagType, String)> {
    let mut found: Vec<(i64, String, FlagType, String)> = known
        .kinds()
        .filter(|(clean, kind, _)| *kind == Kind::Number && !skip.contains(*clean))
        .filter_map(|(clean, _, prefix)| {
            let ty = if prefix.ends_with("Flag") { FlagType::Bool } else { FlagType::Int };
            let builtin = known.scanned_original(clean)?.trim().to_lowercase();
            let (v, seen) = store.get(clean)?;
            (v.trim().to_lowercase() != builtin).then(|| (*seen, clean.to_string(), ty, builtin))
        })
        .collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.into_iter().take(SENTINEL_MAX).map(|(_, n, t, b)| (n, t, b)).collect()
}

/// The early write's sentinels: the same flags, by clean name.
pub(crate) fn early_sentinels(known: &KnownFlags, server: &mut Server, skip: &HashSet<String>) -> Vec<String> {
    sentinels(known, server.store(), skip).into_iter().map(|(n, _, _)| n).collect()
}

pub(crate) enum Loaded {
    Yes(&'static str, Duration),
    Closed,
    Paused,
}

impl Studio {
    fn server_session(&self, live: &dyn LiveFlags) {
        let pid = live.pid();
        if self.inner.server.lock().pid == Some(pid) {
            return;
        }
        let touched = self.inner.roblox.launch_config_names();
        let mut s = self.inner.server.lock();
        if s.pid != Some(pid) {
            s.pid = Some(pid);
            s.since = Some(live.started().unwrap_or_else(SystemTime::now));
            s.touched = touched;
        }
    }

    fn server_age(&self) -> Duration {
        let s = self.inner.server.lock();
        s.since.and_then(|t| SystemTime::now().duration_since(t).ok()).unwrap_or_default()
    }

    /// Mark the user's flags as theirs for this session; whether the client
    /// has run long enough to hold its server values.
    pub(crate) fn server_context(&self, live: &Arc<dyn LiveFlags>, users: impl Iterator<Item = String>) -> bool {
        self.server_session(&**live);
        self.note_game_flags(&**live);
        self.inner.server.lock().touched.extend(users);
        let settled = self.server_age() >= SETTLE;
        if settled {
            self.server_snapshot(live.clone());
        }
        settled
    }

    pub(crate) fn is_server_read(&self, live: &dyn LiveFlags, clean: &str) -> bool {
        let s = self.inner.server.lock();
        !s.touched.contains(clean) && !s.game.contains(clean) && !live.was_written(clean)
    }

    /// Keep up with the flags the game being played sets, and say so when
    /// they change.
    pub(crate) fn note_game_flags(&self, live: &dyn LiveFlags) {
        let now = live.game_flags();
        {
            let mut s = self.inner.server.lock();
            if s.game == now {
                return;
            }
            s.game.clone_from(&now);
        }
        if now.is_empty() {
            self.console().info("[*] Left the game that sets its own flag values");
            return;
        }
        let mut names: Vec<&str> = now.iter().map(String::as_str).collect();
        names.sort_unstable();
        let more = names.len().saturating_sub(5);
        let more = if more > 0 { format!(", +{more}") } else { String::new() };
        let mine = self.inner.state.lock().flags.iter().filter(|f| f.enabled && now.contains(f.clean_name())).count();
        self.console().info(format!(
            "[*] This game sets its own value for {} flag(s): {}{more} ({mine} of them in your list)",
            names.len(),
            names[..names.len().min(5)].join(", ")
        ));
    }

    /// The Browser's Server column: (value, "live" | "saved", seen).
    pub(crate) fn server_cell(
        &self,
        live: Option<&dyn LiveFlags>,
        clean: &str,
        current: Option<&str>,
        settled: bool,
    ) -> (Option<String>, Option<&'static str>, Option<i64>) {
        if let (Some(live), Some(cur)) = (live, current) {
            if self.is_server_read(live, clean) {
                if settled {
                    self.inner.server.lock().remember(clean, cur);
                }
                return (Some(cur.to_string()), Some("live"), None);
            }
        }
        match self.inner.server.lock().get(clean) {
            Some((v, seen)) => (Some(v), Some("saved"), Some(seen)),
            None => (None, None, None),
        }
    }

    pub(crate) fn server_values(&self) -> (HashMap<String, String>, u64) {
        let mut s = self.inner.server.lock();
        (s.values(), s.version())
    }

    pub(crate) fn server_flush(&self, force: bool) {
        let body = self.inner.server.lock().take_save(force);
        if let Some(body) = body {
            let path = self.inner.server.lock().path.clone();
            if fileio::atomic_write_json(&path, &body, false, WriteOpts::default()).is_err() {
                self.inner.server.lock().dirty = true;
            }
        }
    }

    /// Once per session, after the server settings are in: keep the server
    /// value of every flag Bunny Fast Flag Manager hasn't set.
    fn server_snapshot(&self, live: Arc<dyn LiveFlags>) {
        {
            let mut s = self.inner.server.lock();
            if s.snap_pid == Some(live.pid()) {
                return;
            }
            s.snap_pid = Some(live.pid());
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let known = me.known();
            let mut game = live.game_flags();
            let mut read = Vec::new();
            for (i, full) in known.names().iter().enumerate() {
                if i % 500 == 0 && me.inner.roblox.running_pid() != Some(live.pid()) {
                    break;
                }
                let clean = clean_flag_name(full);
                let Some(ty) = infer_type_from_name(full) else { continue };
                if !me.is_server_read(&*live, clean) {
                    continue;
                }
                if let Some(v) = live.read(full, ty) {
                    read.push((clean, v));
                }
            }
            // A game may have been joined or left during the reads.
            game.extend(live.game_flags());
            read.retain(|(clean, _)| !game.contains(*clean));
            let seen = read.len();
            let new = read.iter().filter(|(clean, v)| me.inner.server.lock().remember(clean, v)).count();
            me.server_flush(true);
            if seen > 0 {
                me.console().log(
                    format!("[+] Saved the values Roblox's servers set for {seen} flags ({new} new or changed) — see the Browser's Server column"),
                    [150, 200, 255],
                );
            }
        });
    }

    /// Wait until the client has applied the settings it downloads, so the
    /// next write isn't undone by them: flags the server is known to move
    /// are watched until a quarter of them (at least 2) left their built-in
    /// value; else (first run of a version) the client must be 30 s old.
    pub(crate) fn wait_until_loaded(
        &self,
        live: &dyn LiveFlags,
        exclude: &[String],
        on_wait: &dyn Fn(Duration),
    ) -> Loaded {
        let pid = live.pid();
        if live.started().is_none() {
            // Unknown start time: can't tell how long it has run; don't hold writes.
            return Loaded::Yes("running", Duration::ZERO);
        }
        self.server_session(live);
        if let Some(how) = self.inner.server.lock().loaded.get(&pid) {
            return Loaded::Yes(how, Duration::ZERO);
        }
        if self.server_age() >= SETTLE {
            self.inner.server.lock().loaded.insert(pid, "running");
            return Loaded::Yes("running", Duration::ZERO);
        }
        let known = self.known();
        let watch = {
            let mut s = self.inner.server.lock();
            let mut skip: HashSet<String> = exclude.iter().map(|n| clean_flag_name(n).to_string()).collect();
            skip.extend(s.touched.iter().cloned());
            sentinels(&known, s.store(), &skip)
        };
        let t0 = Instant::now();
        let mut last_tick: Option<Instant> = None;
        let how = loop {
            if !watch.is_empty() {
                let reads: Vec<bool> = watch
                    .iter()
                    .filter_map(|(n, ty, b)| live.read(n, *ty).map(|v| v.trim().to_lowercase() != *b))
                    .collect();
                let need = 2.max((reads.len() as f64 * SENTINEL_SHARE).ceil() as usize);
                if reads.len() >= need && reads.iter().filter(|m| **m).count() >= need {
                    break "seen";
                }
            }
            let age = self.server_age();
            if age >= SETTLE {
                break "time";
            }
            if self.inner.state.lock().settings.killswitch_active() {
                return Loaded::Paused;
            }
            if self.inner.roblox.running_pid() != Some(pid) {
                return Loaded::Closed;
            }
            if last_tick.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
                last_tick = Some(Instant::now());
                on_wait(SETTLE - age);
            }
            std::thread::sleep(WAIT_POLL);
        };
        let mut s = self.inner.server.lock();
        s.loaded.retain(|p, _| *p == pid);
        s.loaded.insert(pid, how);
        Loaded::Yes(how, t0.elapsed())
    }
}
