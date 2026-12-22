//! Bunny Fast Flag Manager updates from a GitHub repository's latest release.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{download_to, get_with, FetchError};

/// Below this the download is an error page or a cut-off transfer.
pub const MIN_INSTALLER_BYTES: u64 = 100_000;
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: Option<u64>,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// The tag without a leading `v`.
    pub version: String,
    pub notes: String,
    pub installer: Option<Asset>,
}

/// `v1.2.3` → (1, 2, 3, 1). A pre-release (`1.2.3-rc1`) sorts below its
/// release. None when there is no `X.Y[.Z]`, so an odd tag is never "newer".
pub fn parse_version(text: &str) -> Option<(u64, u64, u64, u8)> {
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() && (i == 0 || !b[i - 1].is_ascii_digit()) {
            let mut nums = Vec::new();
            let mut j = i;
            loop {
                let s = j;
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
                if s == j {
                    break;
                }
                nums.push(text[s..j].parse::<u64>().ok()?);
                if nums.len() == 3 || j + 1 >= b.len() || b[j] != b'.' || !b[j + 1].is_ascii_digit() {
                    break;
                }
                j += 1;
            }
            if nums.len() >= 2 {
                let pre = j + 1 < b.len() && b[j] == b'-' && b[j + 1].is_ascii_alphanumeric();
                return Some((nums[0], nums[1], nums.get(2).copied().unwrap_or(0), if pre { 0 } else { 1 }));
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    None
}

pub fn is_newer(remote: &str, local: &str) -> bool {
    matches!((parse_version(remote), parse_version(local)), (Some(r), Some(l)) if r > l)
}

fn is_installer(name: &str) -> bool {
    let n = name.to_lowercase();
    n.ends_with(".exe") && (n.contains("installer") || n.contains("setup"))
}

fn from_api(v: &Value) -> Release {
    let installer = v["assets"].as_array().into_iter().flatten().find_map(|a| {
        let name = a["name"].as_str()?;
        if !is_installer(name) {
            return None;
        }
        let digest = a["digest"].as_str().unwrap_or("");
        Some(Asset {
            name: name.to_string(),
            url: a["browser_download_url"].as_str()?.to_string(),
            size: a["size"].as_u64().filter(|s| *s > 0),
            sha256: digest.strip_prefix("sha256:").filter(|h| h.len() == 64).map(str::to_lowercase),
        })
    });
    Release {
        version: v["tag_name"].as_str().unwrap_or("").trim_start_matches(['v', 'V']).to_string(),
        notes: v["body"].as_str().unwrap_or("").chars().take(4000).collect(),
        installer,
    }
}

/// The latest release of `repo` ("owner/name"). When the API refuses (60
/// unauthenticated requests per hour), github.com's redirect gives the tag;
/// that path has no size or digest, and the asset name is guessed
/// (`{version}` in `asset_guess` becomes the tag's version).
pub fn latest(repo: &str, asset_guess: &str) -> Result<Release, String> {
    let api = get_with(
        &format!("https://api.github.com/repos/{repo}/releases/latest"),
        &[("Accept", "application/vnd.github+json")],
        TIMEOUT,
    );
    let problem = match api {
        Ok((_, body)) => match serde_json::from_str::<Value>(&body) {
            Ok(v) => return Ok(from_api(&v)),
            Err(e) => e.to_string(),
        },
        Err(FetchError::Http(404)) => "no release has been published yet (or the repository is private)".to_string(),
        Err(e) => format!("GitHub API: {e}"),
    };
    let web = format!("https://github.com/{repo}");
    match get_with(&format!("{web}/releases/latest"), &[], TIMEOUT) {
        Ok((url, _)) => {
            let Some(tag) = url.split("/releases/tag/").nth(1).map(|t| t.split(['/', '?', '#']).next().unwrap_or(t))
            else {
                return Err(problem);
            };
            let name = asset_guess.replace("{version}", tag.trim_start_matches(['v', 'V']));
            let installer = (!name.is_empty()).then(|| Asset {
                url: format!("{web}/releases/download/{tag}/{name}"),
                name,
                size: None,
                sha256: None,
            });
            Ok(Release {
                version: tag.trim_start_matches(['v', 'V']).to_string(),
                notes: format!("Release notes: {web}/releases/tag/{tag}"),
                installer,
            })
        }
        Err(FetchError::Http(404)) => Err(problem),
        Err(e) => Err(format!("{problem}; github.com: {e}")),
    }
}

/// Download `asset` to `dest`, keeping it only when it is complete and
/// matches the release's size and SHA-256 (when GitHub published them).
pub fn download_verified(
    asset: &Asset,
    dest: &Path,
    cancel: &AtomicBool,
    on_percent: &mut dyn FnMut(u8),
) -> Result<PathBuf, String> {
    let part = dest.with_extension("exe.part");
    let _ = std::fs::remove_file(&part);
    let mut sha = Sha256::new();
    let mut total_seen = 0u64;
    let got = download_to(
        &asset.url,
        &part,
        asset.size.unwrap_or(0),
        cancel,
        &mut |d, t| {
            total_seen = t;
            if let Some(p) = (d * 99).checked_div(t) {
                on_percent(p as u8);
            }
        },
        &mut |chunk| sha.update(chunk),
    );
    let fail = |m: String| {
        let _ = std::fs::remove_file(&part);
        Err(m)
    };
    let done = match got {
        Ok(n) => n,
        Err(e) => return fail(format!("Update download failed: {e}")),
    };
    let hex: String = sha.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if done < MIN_INSTALLER_BYTES {
        return fail(format!("Downloaded installer rejected: suspiciously small ({done} bytes)"));
    }
    if total_seen > 0 && done != total_seen {
        return fail(format!("Downloaded installer rejected: incomplete ({done} of {total_seen} bytes)"));
    }
    if asset.sha256.as_deref().is_some_and(|want| want != hex) {
        return fail("Downloaded installer rejected: SHA-256 does not match the release".into());
    }
    std::fs::rename(&part, dest).map_err(|e| format!("Could not keep the installer: {e}"))?;
    Ok(dest.to_path_buf())
}
