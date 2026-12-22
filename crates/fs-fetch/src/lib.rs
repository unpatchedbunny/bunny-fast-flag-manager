//! Downloads for Bunny Fast Flag Manager.
//!
//! - [`roblox`]: the latest production Roblox build number (check only).
//! - [`release`]: Bunny Fast Flag Manager's own updates from GitHub releases (size and
//!   SHA-256 checked).
//!
//! Everything here blocks; callers run it on their own threads.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

pub mod release;
pub mod roblox;

#[cfg(test)]
mod tests;

const USER_AGENT: &str = concat!("BunnyFastFlagManager/", env!("CARGO_PKG_VERSION"));
const CHUNK: usize = 1 << 16;

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(60))
            .user_agent(USER_AGENT)
            .build()
    })
}

/// Why a request or download stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    Cancelled,
    Http(u16),
    Other(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("cancelled"),
            Self::Http(c) => write!(f, "HTTP {c}"),
            Self::Other(s) => f.write_str(s),
        }
    }
}

impl From<ureq::Error> for FetchError {
    fn from(e: ureq::Error) -> Self {
        match e {
            ureq::Error::Status(code, _) => Self::Http(code),
            ureq::Error::Transport(t) => Self::Other(t.to_string()),
        }
    }
}

impl From<std::io::Error> for FetchError {
    fn from(e: std::io::Error) -> Self {
        Self::Other(e.to_string())
    }
}

pub type FetchResult<T> = Result<T, FetchError>;

/// GET a small text body.
pub fn get_text(url: &str, timeout: Duration) -> FetchResult<String> {
    let r = agent().get(url).timeout(timeout).call()?;
    Ok(r.into_string()?)
}

/// GET with headers; returns the final URL (after redirects), the status and the body.
pub fn get_with(url: &str, headers: &[(&str, &str)], timeout: Duration) -> FetchResult<(String, String)> {
    let mut req = agent().get(url).timeout(timeout);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let r = req.call()?;
    let final_url = r.get_url().to_string();
    Ok((final_url, r.into_string()?))
}

fn cancelled(cancel: &AtomicBool) -> FetchResult<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(FetchError::Cancelled)
    } else {
        Ok(())
    }
}

/// Stream `url` into `part`, resuming what is already there when the server
/// answers a `Range` request with 206. `on_bytes(done, total)` sees the whole
/// file's progress, resumed bytes included. `sink` sees every new chunk.
pub fn download_to(
    url: &str,
    part: &Path,
    expected: u64,
    cancel: &AtomicBool,
    on_bytes: &mut dyn FnMut(u64, u64),
    sink: &mut dyn FnMut(&[u8]),
) -> FetchResult<u64> {
    let mut have = part.metadata().map(|m| m.len()).unwrap_or(0);
    if expected > 0 && have > expected {
        let _ = std::fs::remove_file(part);
        have = 0;
    }
    if expected > 0 && have == expected {
        return Ok(have);
    }
    let mut req = agent().get(url).timeout(Duration::from_secs(600));
    if have > 0 {
        req = req.set("Range", &format!("bytes={have}-"));
    }
    let resp = match req.call() {
        Err(ureq::Error::Status(416, _)) if have > 0 => return Ok(have),
        r => r?,
    };
    let (mut file, mut done) = if resp.status() == 206 && have > 0 {
        let start = resp
            .header("Content-Range")
            .and_then(|v| v.split_whitespace().nth(1)?.split('-').next()?.parse::<u64>().ok());
        if start != Some(have) {
            let _ = std::fs::remove_file(part);
            return Err(FetchError::Other("unexpected Content-Range".into()));
        }
        (OpenOptions::new().append(true).open(part)?, have)
    } else {
        (File::create(part)?, 0)
    };
    let length: u64 = resp.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let total = if expected > 0 { expected } else { done + length };
    let mut body = resp.into_reader();
    let mut buf = vec![0u8; CHUNK];
    on_bytes(done, total);
    loop {
        cancelled(cancel)?;
        let n = body.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        sink(&buf[..n]);
        done += n as u64;
        on_bytes(done, total);
    }
    file.flush()?;
    Ok(done)
}
