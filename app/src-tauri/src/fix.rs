//! Settings → Roblox version: what to do when the flag list lags behind.

use fs_roblox::install::Install;
use fs_service::Studio;
use serde_json::{json, Value};

/// The "offsets lagging" probe. This build reads the flag list from Roblox
/// itself, so there is nothing to fetch: it catches up the next time Roblox runs.
pub fn start_fix(studio: &Studio) -> Value {
    let installed = Install::system().and_then(|i| i.version_string());
    let (state, message) = match installed {
        None => ("no_roblox", "No Roblox installation was detected."),
        Some(_) => (
            "refresh_failed",
            "Open Roblox: Bunny Fast Flag Manager reads this build's flag list on its own while it runs.",
        ),
    };
    studio
        .console()
        .info(format!("[*] Roblox version check: {state} (installed: {})", installed.as_deref().unwrap_or("none")));
    json!({"state": state, "message": message, "installed": installed, "upstream": null})
}
