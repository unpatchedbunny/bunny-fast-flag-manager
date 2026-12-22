//! The latest production Roblox build, for the version check. Bunny Fast Flag Manager
//! never downloads, installs or deletes Roblox.

use std::time::Duration;

use serde_json::Value;

use crate::get_text;

const CLIENT_VERSION_URL: &str = "https://clientsettingscdn.roblox.com/v2/client-version/WindowsPlayer";
const SETUP_VERSION_URL: &str = "https://setup.rbxcdn.com/version";

pub fn valid_guid(g: &str) -> bool {
    g.strip_prefix("version-").is_some_and(|h| !h.is_empty() && h.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Roblox's published player build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Production {
    /// `version-…`
    pub guid: String,
    /// Its file version (`0.751.0.7511602`), when the server said.
    pub version: Option<String>,
}

impl Production {
    /// This build by the name the installed one goes by: an install outside a
    /// `version-…` folder is known as `<file version>-<stamp>`, not by its GUID.
    pub fn named_like(&self, installed: Option<&str>) -> String {
        match (installed, self.version.as_deref()) {
            (Some(i), Some(v)) if i.rsplit_once('-').is_some_and(|(have, _)| have == v) => i.to_string(),
            _ => self.guid.clone(),
        }
    }
}

/// Roblox's current production player build, or None when Roblox's servers
/// can't be reached.
pub fn latest_production() -> Option<Production> {
    let t = Duration::from_secs(10);
    let json = get_text(CLIENT_VERSION_URL, t).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok());
    let text = |k: &str| json.as_ref().and_then(|v| v[k].as_str()).map(|s| s.trim().to_string());
    if let Some(guid) = text("clientVersionUpload").filter(|g| valid_guid(g)) {
        return Some(Production { guid, version: text("version") });
    }
    let guid = get_text(SETUP_VERSION_URL, t).ok()?.trim().to_string();
    valid_guid(&guid).then_some(Production { guid, version: None })
}
