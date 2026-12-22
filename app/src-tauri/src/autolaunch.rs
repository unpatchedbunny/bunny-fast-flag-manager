//! Auto-launch: Bunny Fast Flag Manager opens Roblox's Play links, writes the startup
//! flags, keeps Roblox on the current build, then starts it.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fs_core::console::Console;
use fs_core::paths::AppPaths;
use fs_roblox::handler::{command_exe, Handlers, Owner};
use fs_roblox::install::Install;
use fs_roblox::PLAYER_PROCESS;
use fs_service::Studio;
use serde_json::{json, Map, Value};

use crate::port;

const BACKUP: &str = "_rbx_handler_backup";
const CONFLICT: &str =
    "Another launcher is active and your Roblox version is fine — Bunny Fast Flag Manager won't take over right now.";
const WINDOW_TITLE: &str = "Bunny Fast Flag Manager";

/// The real Play-link keys, or `FLAG_STUDIO_HANDLER_ROOT` (tests).
fn handlers() -> Handlers {
    match std::env::var("FLAG_STUDIO_HANDLER_ROOT") {
        Ok(root) if !root.is_empty() => Handlers::at(&root),
        _ => Handlers::system(),
    }
}

fn stock_exe() -> Option<PathBuf> {
    Install::system()?.current_version_dir().map(|d| d.join(PLAYER_PROCESS)).filter(|p| p.is_file())
}

/// Another launcher is only replaced when it leaves Roblox out of date.
fn fixable() -> bool {
    let Some(latest) = fs_fetch::roblox::latest_production() else { return false };
    let installed = Install::system().and_then(|i| i.version_string());
    installed.as_deref() != Some(latest.named_like(installed.as_deref()).as_str())
}

fn backup(studio: &Studio, h: &Handlers) -> Value {
    let saved = studio.setting(BACKUP).filter(|b| b.as_object().is_some_and(|m| m.values().any(|v| !v.is_null())));
    saved.unwrap_or_else(|| h.load_backup())
}

fn take_over(studio: &Studio, h: &Handlers) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let replaced = h.register(&exe).map_err(|e| e.to_string())?;
    let mut keep: Map<String, Value> = backup(studio, h).as_object().cloned().unwrap_or_default();
    for (scheme, cmd) in replaced.as_object().into_iter().flatten() {
        if !cmd.is_null() {
            keep.insert(scheme.clone(), cmd.clone());
        }
    }
    let keep = Value::Object(keep);
    h.save_backup(&keep);
    studio.put_settings(&[(BACKUP, keep)]);
    Ok(())
}

fn hand_back(studio: &Studio, h: &Handlers) -> Result<usize, String> {
    h.restore(&backup(studio, h), stock_exe().as_deref()).map_err(|e| e.to_string())
}

pub fn set(studio: &Studio, enabled: bool) -> Value {
    let h = handlers();
    if !enabled {
        if h.owner() == Owner::FlagStudio {
            if let Err(e) = hand_back(studio, &h) {
                studio.console().error(format!("[-] Auto-launch: couldn't hand Play links back — {e}"));
                return json!({"enabled": true, "state": "error", "message": e});
            }
        }
        studio.put_settings(&[("auto_launch_enabled", json!(false)), ("roblox_fix_mode", json!("launch_only"))]);
        studio.console().ok("[+] Auto-launch: off — Play links open Roblox directly");
        return json!({"enabled": false, "state": "disabled", "message": "Reverted to launch-only mode."});
    }
    let message = match h.owner() {
        Owner::FlagStudio => "Bunny Fast Flag Manager is already the handler.",
        Owner::ThirdParty if !fixable() => {
            studio.console().warn(format!("[!] Auto-launch: {CONFLICT}"));
            return json!({"enabled": false, "state": "conflict_no_fix", "message": CONFLICT});
        }
        _ => {
            if let Err(e) = take_over(studio, &h) {
                studio.console().error(format!("[-] Auto-launch: couldn't register Bunny Fast Flag Manager — {e}"));
                return json!({"enabled": false, "state": "error", "message": e});
            }
            "Bunny Fast Flag Manager will now handle Roblox launches."
        }
    };
    studio.put_settings(&[("auto_launch_enabled", json!(true)), ("roblox_fix_mode", json!("bootstrapper"))]);
    studio.console().ok("[+] Auto-launch: on — Play links now start Roblox through Bunny Fast Flag Manager");
    json!({"enabled": true, "state": "enabled", "message": message})
}

/// Before a reset to defaults: give Play links back while the backup is known.
pub fn release(studio: &Studio) {
    let h = handlers();
    if h.owner() == Owner::FlagStudio {
        let _ = hand_back(studio, &h);
    }
}

/// At startup: fix a broken scheme, and make the handler match the setting
/// (re-pointing it when this exe moved).
pub fn heal(studio: &Studio) {
    let h = handlers();
    let fixed = h.repair();
    if fixed > 0 {
        studio.console().info(format!("[*] Repaired {fixed} Roblox link handler(s) missing their protocol marker"));
    }
    let enabled = studio.setting("auto_launch_enabled").and_then(|v| v.as_bool()).unwrap_or(false);
    let owner = h.owner();
    if enabled {
        let moved = owner == Owner::FlagStudio
            && h.command("roblox-player").and_then(|c| command_exe(&c)).map(PathBuf::from)
                != std::env::current_exe().ok();
        let seize = match owner {
            Owner::FlagStudio => moved,
            Owner::ThirdParty => fixable(),
            Owner::Stock | Owner::None => true,
        };
        if seize {
            match take_over(studio, &h) {
                Ok(()) => studio.console().info("[*] Auto-launch: Play links point at Bunny Fast Flag Manager again"),
                Err(e) => {
                    studio.console().warn(format!("[!] Auto-launch: couldn't register Bunny Fast Flag Manager — {e}"))
                }
            }
        }
    } else if owner == Owner::FlagStudio {
        let b = backup(studio, &h);
        let has_backup = b.as_object().is_some_and(|m| m.values().any(|v| !v.is_null()));
        if has_backup || stock_exe().is_some() {
            let _ = hand_back(studio, &h);
        }
    }
}

fn record_error(paths: &AppPaths, msg: &str) {
    use std::io::Write;
    let line = format!("{} {msg}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
    if let Ok(mut f) =
        std::fs::OpenOptions::new().create(true).append(true).open(paths.root().join("bootstrapper_error.log"))
    {
        let _ = f.write_all(line.as_bytes());
    }
}

/// Play-link mode: no window. Returns the exit code.
pub fn play(link: &str) -> i32 {
    let paths = AppPaths::from_env();
    let console = Arc::new(Console::new(Some(paths.log_file())));
    let roblox = Arc::new(port::SystemRoblox::new(paths.root(), console.clone()));
    let studio = Studio::open(paths.clone(), console.clone(), roblox.clone(), Box::new(|_| {}));
    console.info("[*] Play link opened — starting Roblox through Bunny Fast Flag Manager");
    if let Some(build) = fs_fetch::roblox::latest_production() {
        roblox.set_latest(build);
    }
    let pid = match studio.launch_link(link) {
        Ok(pid) => pid,
        Err(e) => {
            console.error(format!("[-] Play: {e}"));
            record_error(&paths, &e);
            if cfg!(not(debug_assertions)) {
                fs_win::error_box("Bunny Fast Flag Manager", &e);
            }
            return 1;
        }
    };
    if fs_win::window_pid(WINDOW_TITLE).is_none() {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(500));
            if t0.elapsed() >= Duration::from_secs(10) && fs_roblox::process::is_running() {
                break;
            }
        }
        let clear = studio.setting("auto_clear_json").and_then(|v| v.as_bool()).unwrap_or(true);
        if clear && fs_win::window_pid(WINDOW_TITLE).is_none() {
            studio.clear_clientapp_json();
        }
    }
    roblox.wait_guards(Duration::from_secs(25));
    console.info(format!("[*] Play: done (Roblox PID {pid})"));
    0
}
