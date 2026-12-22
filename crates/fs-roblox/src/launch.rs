//! Starting a Roblox build.

const CHANNEL_KEY: &str = r"SOFTWARE\ROBLOX Corporation\Environments\RobloxPlayer\Channel";

/// `channel:<name>` in a join link → `channel:production`.
pub fn rewrite_channel(args: &str) -> String {
    let low = args.to_ascii_lowercase();
    let mut out = String::with_capacity(args.len());
    let mut i = 0;
    while let Some(at) = low[i..].find("channel:").map(|p| p + i) {
        let start = at + "channel:".len();
        let end = args[start..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            .map_or(args.len(), |p| p + start);
        if end == start {
            out.push_str(&args[i..start]);
        } else {
            out.push_str(&args[i..at]);
            out.push_str("channel:production");
        }
        i = end;
    }
    out.push_str(&args[i..]);
    out
}

/// Put the player on Roblox's production channel (what Roblox's own installer
/// writes), so it doesn't update itself to a test channel's build.
pub fn pin_production_channel() -> bool {
    fs_win::reg_set(CHANNEL_KEY, "www.roblox.com", "").is_ok()
}

/// Roblox's production channel as the registry has it now (None: no value).
pub fn channel() -> Option<String> {
    fs_win::reg_get(CHANNEL_KEY, "www.roblox.com")
}

/// A join link from the command line: after `--roblox-handler`, or bare.
pub fn link_from_args(args: &[String]) -> Option<String> {
    if let Some(i) = args.iter().position(|a| a == crate::handler::HANDLER_ARG) {
        return Some(args.get(i + 1).cloned().unwrap_or_default());
    }
    args.iter()
        .find(|a| {
            let l = a.to_ascii_lowercase();
            l.starts_with("roblox-player:") || l.starts_with("roblox:")
        })
        .cloned()
}
