//! The running Roblox client.

use std::path::PathBuf;
use std::sync::Mutex;

use crate::PLAYER_PROCESS;

/// PIDs of running `RobloxPlayerBeta.exe` processes.
pub fn player_pids() -> Vec<u32> {
    fs_win::find_pids(PLAYER_PROCESS)
}

/// The first running client's PID: the process list first (it exists before
/// the game window is up), then the window titled "Roblox".
pub fn running_pid() -> Option<u32> {
    // The client found last, while it lives: a process snapshot costs ~3 ms and
    // this is asked several times a second.
    static LAST: Mutex<Option<fs_win::Process>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = last.as_ref().filter(|p| p.alive()) {
        return Some(p.pid());
    }
    *last = None;
    match player_pids().into_iter().next() {
        Some(pid) => {
            *last = fs_win::Process::open(pid, fs_win::Access::Query).ok();
            Some(pid)
        }
        None => fs_win::window_pid("Roblox"),
    }
}

pub fn is_running() -> bool {
    running_pid().is_some()
}

/// Version folder of the running client (its exe's parent folder).
pub fn running_version_dir() -> Option<PathBuf> {
    let pids = player_pids();
    let candidates = pids.into_iter().chain(fs_win::window_pid("Roblox"));
    for pid in candidates {
        if let Ok(exe) = fs_win::image_path(pid) {
            if let Some(dir) = exe.parent().filter(|d| d.is_dir()) {
                return Some(dir.to_path_buf());
            }
        }
    }
    None
}

/// Terminate every running client. Returns how many were stopped.
pub fn kill_all() -> usize {
    player_pids().into_iter().filter(|pid| fs_win::terminate(*pid).is_ok()).count()
}
