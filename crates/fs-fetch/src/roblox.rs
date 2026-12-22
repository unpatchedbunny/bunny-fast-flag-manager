//! The latest production Roblox build, for the version check. Flag Studio
//! never downloads, installs or deletes Roblox.

use std::time::Duration;

use serde_json::Value;

use crate::get_text;

const CLIENT_VERSION_URL: &str = "https://clientsettingscdn.roblox.com/v2/client-version/WindowsPlayer";
const SETUP_VERSION_URL: &str = "https://setup.rbxcdn.com/version";

pub fn valid_guid(g: &str) -> bool {
    g.strip_prefix("version-").is_some_and(|h| !h.is_empty() && h.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Roblox's current production player build (`version-…`), or None when
/// Roblox's servers can't be reached.
pub fn latest_production() -> Option<String> {
    let t = Duration::from_secs(10);
    let from_json = get_text(CLIENT_VERSION_URL, t)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v["clientVersionUpload"].as_str().map(str::to_string));
    from_json
        .filter(|g| valid_guid(g.trim()))
        .or_else(|| get_text(SETUP_VERSION_URL, t).ok())
        .map(|g| g.trim().to_string())
        .filter(|g| valid_guid(g))
}
