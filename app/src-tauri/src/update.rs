//! Bunny Fast Flag Manager updates from GitHub releases (Settings → Updates).
//!
//! The installer must match the release's size and SHA-256 before it runs.
//! Each launched install is recorded; the next start reports whether it
//! landed, and Auto Update gives up on a version after two failed tries.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fs_fetch::release::{self, is_newer, parse_version, Release};
use fs_service::Studio;
use parking_lot::{const_mutex, Mutex};
use serde_json::{json, Value};
use tauri::AppHandle;

const RELEASE_REPO: &str = "unpatchedbunny/bunny-fast-flag-manager";
const ASSET_GUESS: &str = "Bunny.Fast.Flag.Manager_{version}_x64-setup.exe";
const MAX_AUTO_ATTEMPTS: u64 = 2;
const CHECK_EVERY: Duration = Duration::from_secs(600);
const RETRY_EVERY: Duration = Duration::from_secs(60);
/// NSIS: silent, keep the user's shortcut choices, start Bunny Fast Flag Manager when done.
const SETUP_ARGS: [&str; 3] = ["/S", "/UPDATE", "/R"];

struct Upd {
    checked_at: Option<u64>,
    check_ok: Option<bool>,
    check_error: String,
    latest: Option<String>,
    available: Option<Release>,
    progress: Option<i64>,
    error: String,
    result: Value,
}

static UPD: Mutex<Upd> = const_mutex(Upd {
    checked_at: None,
    check_ok: None,
    check_error: String::new(),
    latest: None,
    available: None,
    progress: None,
    error: String::new(),
    result: Value::Null,
});
static BUSY: AtomicBool = AtomicBool::new(false);
static NEVER: AtomicBool = AtomicBool::new(false);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn repo(studio: &Studio) -> String {
    let ok = |r: &str| {
        let mut p = r.split('/');
        let part = |s: Option<&str>| {
            s.is_some_and(|s| {
                (1..=100).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
            })
        };
        part(p.next()) && part(p.next()) && p.next().is_none()
    };
    studio
        .setting("update_repo")
        .and_then(|v| v.as_str().map(|s| s.trim().to_string()))
        .filter(|r| ok(r))
        .unwrap_or_else(|| RELEASE_REPO.to_string())
}

fn pending_path(studio: &Studio) -> PathBuf {
    studio.paths().root().join("update_pending.json")
}

fn read_pending(studio: &Studio) -> Option<Value> {
    serde_json::from_str::<Value>(&std::fs::read_to_string(pending_path(studio)).ok()?).ok().filter(Value::is_object)
}

fn auto_allowed(studio: &Studio, version: &str) -> bool {
    match read_pending(studio) {
        Some(p) if p["version"].as_str() == Some(version) => p["attempts"].as_u64().unwrap_or(0) < MAX_AUTO_ATTEMPTS,
        _ => true,
    }
}

pub fn status(studio: &Studio) -> Value {
    let u = UPD.lock();
    let avail = u.available.as_ref();
    json!({
        "current": fs_core::APP_VERSION,
        "repo": repo(studio),
        "checked_at": u.checked_at,
        "check_ok": u.check_ok,
        "check_error": u.check_error,
        "latest": u.latest,
        "available": avail.is_some(),
        "version": avail.map(|a| a.version.clone()),
        "has_installer": avail.is_some_and(|a| a.installer.is_some()),
        "notes": avail.map(|a| a.notes.clone()).unwrap_or_default(),
        "progress": u.progress,
        "error": u.error,
        "result": u.result,
        "auto_blocked": avail.is_some_and(|a| !auto_allowed(studio, &a.version)),
        "auto_update": studio.setting("auto_update").and_then(|v| v.as_bool()).unwrap_or(false),
    })
}

pub fn check(studio: &Studio) -> Value {
    let repo = repo(studio);
    match release::latest(&repo, ASSET_GUESS) {
        Err(problem) => {
            let mut u = UPD.lock();
            if u.check_error != problem {
                studio.console().warn(format!("[!] Couldn't check for updates: {problem}"));
            }
            (u.checked_at, u.check_ok, u.check_error) = (Some(now()), Some(false), problem);
        }
        Ok(rel) => {
            let mut u = UPD.lock();
            u.latest = (!rel.version.is_empty()).then(|| rel.version.clone());
            if is_newer(&rel.version, fs_core::APP_VERSION) {
                if u.available.as_ref().map(|a| a.version.as_str()) != Some(rel.version.as_str()) {
                    if rel.installer.is_some() {
                        studio.console().ok(format!(
                            "[*] Bunny Fast Flag Manager v{} is available (you have v{}): Settings > Application > Updates",
                            rel.version,
                            fs_core::APP_VERSION
                        ));
                    } else {
                        studio.console().warn(format!(
                            "[!] Bunny Fast Flag Manager v{} is out, but its release has no installer",
                            rel.version
                        ));
                    }
                }
                u.available = Some(rel);
            } else {
                u.available = None;
            }
            (u.checked_at, u.check_ok, u.check_error) = (Some(now()), Some(true), String::new());
        }
    }
    status(studio)
}

fn fail(studio: &Studio, message: String) {
    studio.console().error(format!("[-] {message}"));
    let mut u = UPD.lock();
    (u.error, u.progress) = (message, Some(-1));
}

/// Download, verify and start the update, then quit so Setup can replace
/// the app. Returns false (and keeps running) when anything fails.
fn install(app: &AppHandle, studio: &Studio, silent: bool) -> bool {
    if BUSY.swap(true, Ordering::SeqCst) {
        studio.console().info("[*] An update is already downloading");
        return false;
    }
    let ok = install_inner(app, studio, silent);
    BUSY.store(false, Ordering::SeqCst);
    ok
}

fn install_inner(app: &AppHandle, studio: &Studio, silent: bool) -> bool {
    let picked = UPD.lock().available.as_ref().and_then(|a| Some((a.version.clone(), a.installer.clone()?)));
    let Some((version, asset)) = picked else {
        fail(studio, "No update installer to download - check for updates first".into());
        return false;
    };
    {
        let mut u = UPD.lock();
        (u.error, u.progress) = (String::new(), Some(0));
    }
    studio.console().info(format!(
        "[*] {}ownloading Bunny Fast Flag Manager v{version}...",
        if silent { "Auto Update: d" } else { "D" }
    ));
    let dest = std::env::temp_dir().join(format!("BunnyFastFlagManager_Setup_{version}.exe"));
    let setup =
        match release::download_verified(&asset, &dest, &NEVER, &mut |p| UPD.lock().progress = Some(i64::from(p))) {
            Ok(p) => p,
            Err(m) => {
                fail(studio, m);
                return false;
            }
        };
    studio.console().ok("[+] Installer downloaded and verified");
    let attempts = match read_pending(studio) {
        Some(p) if p["version"].as_str() == Some(version.as_str()) => p["attempts"].as_u64().unwrap_or(0) + 1,
        _ => 1,
    };
    let record = json!({"version": version, "from": fs_core::APP_VERSION, "attempts": attempts,
                        "setup": setup.to_string_lossy(), "ts": now()});
    if let Err(e) = std::fs::write(pending_path(studio), record.to_string()) {
        studio.console().warn(format!("[!] Could not record the pending update: {e}"));
    }
    if let Err(e) = Command::new(&setup).args(SETUP_ARGS).spawn() {
        fail(studio, format!("The installer could not be started: {e}"));
        return false;
    }
    UPD.lock().progress = Some(100);
    studio.console().ok("[*] Installing the update - Bunny Fast Flag Manager restarts when it is done");
    crate::window::shutdown(app, studio);
    std::process::exit(0);
}

/// Update Now. False when there is nothing to install or a download is running.
pub fn start_install(app: &AppHandle, studio: &Studio) -> bool {
    let ready = UPD.lock().available.as_ref().is_some_and(|a| a.installer.is_some());
    if !ready || BUSY.load(Ordering::SeqCst) {
        return false;
    }
    {
        let mut u = UPD.lock();
        (u.error, u.progress) = (String::new(), Some(0));
    }
    let (app, studio) = (app.clone(), studio.clone());
    std::thread::spawn(move || install(&app, &studio, false));
    true
}

/// At startup: report how the last launched installer went.
fn reconcile(studio: &Studio) {
    let Some(p) = read_pending(studio) else { return };
    let target = p["version"].as_str().unwrap_or("").to_string();
    let landed = matches!((parse_version(fs_core::APP_VERSION), parse_version(&target)), (Some(c), Some(t)) if c >= t);
    if landed {
        studio.console().ok(format!("[+] Updated to v{}", fs_core::APP_VERSION));
        UPD.lock().result = json!({"state": "installed", "version": fs_core::APP_VERSION});
        let _ = std::fs::remove_file(pending_path(studio));
        if let Some(s) = p["setup"].as_str() {
            let _ = std::fs::remove_file(s);
        }
        return;
    }
    let attempts = p["attempts"].as_u64().unwrap_or(1);
    let reason = "Setup did not finish (cancelled, or blocked by antivirus?)";
    studio.console().error(format!("[-] Update to v{target} did not install (attempt {attempts}): {reason}"));
    UPD.lock().result = json!({"state": "failed", "version": target, "attempts": attempts, "reason": reason});
}

/// Check now and every 10 minutes (1 minute after a failed check). With Auto
/// Update on, a new version installs while Roblox is closed.
pub fn start_loop(app: &AppHandle, studio: &Studio) {
    let (app, studio) = (app.clone(), studio.clone());
    std::thread::spawn(move || {
        reconcile(&studio);
        loop {
            let st = check(&studio);
            let wanted = st["auto_update"].as_bool() == Some(true) && !fs_roblox::process::is_running();
            if wanted && st["has_installer"] == true && st["auto_blocked"] == false {
                install(&app, &studio, true);
            }
            std::thread::sleep(if st["check_ok"] == true { CHECK_EVERY } else { RETRY_EVERY });
        }
    });
}
