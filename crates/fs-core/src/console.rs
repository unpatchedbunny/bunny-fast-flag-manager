//! The in-app Console: a 1000-line ring buffer the UI polls, mirrored to
//! `logs/fflag_manager.log`.
//!
//! Back-to-back duplicates collapse into one line with an `xN` counter that
//! updates in place. `total` counts appends only (the UI's cursor) and
//! `tail_epoch` counts in-place updates, so a poll never re-sends lines.

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use parking_lot::Mutex;
use serde::Serialize;

pub type Rgb = [u8; 3];

pub const WHITE: Rgb = [255, 255, 255];
pub const OK: Rgb = [100, 255, 100];
pub const INFO: Rgb = [100, 255, 255];
pub const WARN: Rgb = [255, 200, 100];
pub const ERROR: Rgb = [255, 100, 100];
pub const MUTED: Rgb = [180, 180, 180];

const CAPACITY: usize = 1000;
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Entry {
    pub msg: String,
    pub color: Option<Rgb>,
    pub replace: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Page {
    pub logs: Vec<Entry>,
    pub total: u64,
    pub tail_epoch: u64,
}

#[derive(Default)]
struct Inner {
    buf: VecDeque<Entry>,
    total: u64,
    tail_epoch: u64,
    last_core: Option<String>,
    repeat: u32,
}

pub struct Console {
    inner: Mutex<Inner>,
    file: Option<PathBuf>,
    file_lock: Mutex<()>,
}

impl Console {
    /// A console that also appends to `file` (folders are created).
    pub fn new(file: Option<PathBuf>) -> Self {
        if let Some(dir) = file.as_ref().and_then(|f| f.parent()) {
            let _ = fs::create_dir_all(dir);
        }
        Self { inner: Mutex::new(Inner::default()), file, file_lock: Mutex::new(()) }
    }

    pub fn log(&self, message: impl Into<String>, color: Rgb) {
        let message = message.into();
        self.write_file(&message);
        log::info!("{message}");
        let ts = chrono::Local::now().format("%H:%M:%S");
        let mut g = self.inner.lock();
        if g.last_core.as_deref() == Some(message.as_str()) && !g.buf.is_empty() {
            g.repeat += 1;
            let msg = format!("[{ts}] {message} x{}", g.repeat);
            if let Some(last) = g.buf.back_mut() {
                *last = Entry { msg, color: Some(color), replace: true };
            }
            g.tail_epoch += 1;
        } else {
            g.last_core = Some(message.clone());
            g.repeat = 1;
            if g.buf.len() == CAPACITY {
                g.buf.pop_front();
            }
            g.buf.push_back(Entry { msg: format!("[{ts}] {message}"), color: Some(color), replace: false });
            g.total += 1;
        }
    }

    pub fn ok(&self, m: impl Into<String>) {
        self.log(m, OK);
    }
    pub fn info(&self, m: impl Into<String>) {
        self.log(m, INFO);
    }
    pub fn warn(&self, m: impl Into<String>) {
        self.log(m, WARN);
    }
    pub fn error(&self, m: impl Into<String>) {
        self.log(m, ERROR);
    }

    /// Lines appended since `since_seq`; or, when nothing was appended but the
    /// last line changed since `since_tail_epoch`, that line with `replace`.
    pub fn since(&self, since_seq: u64, since_tail_epoch: u64) -> Page {
        let g = self.inner.lock();
        let start = g.total - g.buf.len() as u64;
        let offset = since_seq.saturating_sub(start) as usize;
        let mut logs: Vec<Entry> = g.buf.iter().skip(offset).cloned().collect();
        if logs.is_empty() && g.tail_epoch > since_tail_epoch {
            if let Some(last) = g.buf.back() {
                logs.push(Entry { replace: true, ..last.clone() });
            }
        }
        Page { logs, total: g.total, tail_epoch: g.tail_epoch }
    }

    /// The last `n` message texts (with their time prefix).
    pub fn recent(&self, n: usize) -> Vec<String> {
        let g = self.inner.lock();
        g.buf.iter().rev().take(n).rev().map(|e| e.msg.clone()).collect()
    }

    pub fn clear(&self) {
        let mut g = self.inner.lock();
        g.buf.clear();
        g.last_core = None;
        g.repeat = 1;
    }

    fn write_file(&self, message: &str) {
        let Some(path) = &self.file else { return };
        let _g = self.file_lock.lock();
        if fs::metadata(path).is_ok_and(|m| m.len() > MAX_LOG_BYTES) {
            let mut old = path.clone().into_os_string();
            old.push(".1");
            let _ = fs::rename(path, old);
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
            let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S,%3f");
            let _ = writeln!(f, "{now} - INFO - {message}");
        }
    }
}

/// The text of a Console line without its time, marker and `xN` counter,
/// lowercased, for "did we just say this?" checks.
pub fn core_text(line: &str) -> String {
    use std::sync::OnceLock;
    static TS: OnceLock<regex::Regex> = OnceLock::new();
    static MARK: OnceLock<regex::Regex> = OnceLock::new();
    static REP: OnceLock<regex::Regex> = OnceLock::new();
    let ts = TS.get_or_init(|| regex::Regex::new(r"^\[\d{2}:\d{2}:\d{2}\]\s*").expect("static regex"));
    let mark = MARK.get_or_init(|| regex::Regex::new(r"^\[[+*!\-]\]\s*").expect("static regex"));
    let rep = REP.get_or_init(|| regex::Regex::new(r"\s+x\d+$").expect("static regex"));
    let t = ts.replace(line, "");
    let t = mark.replace(&t, "");
    let t = rep.replace(&t, "");
    t.trim().trim_end_matches(['.', '!']).to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicates_collapse_in_place() {
        let c = Console::new(None);
        c.info("a");
        c.info("a");
        c.info("a");
        let p = c.since(0, 0);
        assert_eq!(p.total, 1);
        assert_eq!(p.logs.len(), 1);
        assert!(p.logs[0].msg.ends_with("a x3"));
        // Nothing new appended, but the tail changed since epoch 1.
        let p2 = c.since(1, 1);
        assert_eq!(p2.logs.len(), 1);
        assert!(p2.logs[0].replace);
        // Caught up: nothing.
        assert!(c.since(1, p2.tail_epoch).logs.is_empty());
    }

    #[test]
    fn cursor_survives_the_ring_buffer_dropping_lines() {
        let c = Console::new(None);
        for i in 0..1005 {
            c.info(format!("line {i}"));
        }
        let p = c.since(1003, 0);
        assert_eq!(p.total, 1005);
        assert_eq!(p.logs.len(), 2);
        assert!(p.logs[1].msg.ends_with("line 1004"));
        // A client far behind resyncs from the oldest kept line.
        assert_eq!(c.since(0, 0).logs.len(), 1000);
    }

    #[test]
    fn writes_the_log_file() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("logs").join("x.log");
        let c = Console::new(Some(f.clone()));
        c.ok("hello");
        assert!(fs::read_to_string(f).unwrap().contains("INFO - hello"));
    }

    #[test]
    fn core_text_strips_decoration() {
        assert_eq!(core_text("[12:00:01] [+] Saved preset. x3"), "saved preset");
    }
}
