//! Crash-safe JSON files.
//!
//! Writes go to a temp file in the same folder, are flushed to disk and then
//! swapped in with a rename (atomic on NTFS). Writers of the same path are
//! serialized in-process. A JSON write can keep the last good version as
//! `<name>.bak`; a read tolerates a UTF-8 BOM and falls back to that backup
//! when the main file is unreadable, keeping the bad one as `<name>.corrupt`.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use parking_lot::{Mutex, ReentrantMutex};
use serde::Serialize;
use serde_json::Value;

use crate::{CoreError, CoreResult};

/// The in-process lock that serializes writers of `path`.
pub fn path_lock(path: &Path) -> Arc<ReentrantMutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<ReentrantMutex<()>>>>> = OnceLock::new();
    let key = normalize(path);
    LOCKS.get_or_init(Default::default).lock().entry(key).or_default().clone()
}

fn normalize(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if cfg!(windows) {
        PathBuf::from(abs.to_string_lossy().to_lowercase())
    } else {
        abs
    }
}

/// Options for [`atomic_write_text`].
#[derive(Debug, Clone, Copy, Default)]
pub struct WriteOpts {
    /// Copy the current file to `<path>.bak` first, but only while it still
    /// parses as JSON, so a corrupt file never replaces a good backup.
    pub backup: bool,
    /// When the swap keeps failing (another program holds the file open, as
    /// Roblox does), write in place as a last resort instead of failing.
    pub fallback_direct: bool,
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

fn is_valid_json_file(path: &Path) -> bool {
    fs::read(path).ok().is_some_and(|b| serde_json::from_slice::<Value>(strip_bom(&b)).is_ok())
}

fn strip_bom(b: &[u8]) -> &[u8] {
    b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b)
}

fn rename_with_retry(src: &Path, dst: &Path) -> std::io::Result<()> {
    const ATTEMPTS: u32 = 8;
    let mut last = None;
    for i in 0..ATTEMPTS {
        match fs::rename(src, dst) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                last = Some(e);
                if i + 1 < ATTEMPTS {
                    std::thread::sleep(Duration::from_millis(30 * u64::from(i + 1)));
                }
            }
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("rename failed")))
}

/// Write `text` to `path` atomically.
pub fn atomic_write_text(path: &Path, text: &str, opts: WriteOpts) -> CoreResult<()> {
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(folder).map_err(|e| CoreError::io(folder, e))?;
    let lock = path_lock(path);
    let _guard = lock.lock();

    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = folder.join(format!(".{file_name}.{}.tmp", uuid::Uuid::new_v4().simple()));
    let result = (|| {
        {
            let mut f = fs::File::create(&tmp).map_err(|e| CoreError::io(&tmp, e))?;
            f.write_all(text.as_bytes()).map_err(|e| CoreError::io(&tmp, e))?;
            let _ = f.sync_all();
        }
        if opts.backup && path.is_file() && is_valid_json_file(path) {
            let _ = fs::copy(path, sibling(path, ".bak"));
        }
        match rename_with_retry(&tmp, path) {
            Ok(()) => Ok(()),
            Err(e) if opts.fallback_direct && e.kind() == std::io::ErrorKind::PermissionDenied => {
                fs::write(path, text).map_err(|e| CoreError::io(path, e))
            }
            Err(e) => Err(CoreError::io(path, e)),
        }
    })();
    if tmp.exists() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// JSON text: 4-space indent, or compact.
pub fn to_json_text<T: Serialize + ?Sized>(data: &T, indent: bool) -> CoreResult<String> {
    let mut buf = Vec::with_capacity(256);
    let res = if indent {
        let fmt = serde_json::ser::PrettyFormatter::with_indent(b"    ");
        let mut ser = serde_json::Serializer::with_formatter(&mut buf, fmt);
        data.serialize(&mut ser)
    } else {
        serde_json::to_writer(&mut buf, data)
    };
    res.map_err(|e| CoreError::invalid(format!("cannot serialize: {e}")))?;
    String::from_utf8(buf).map_err(|e| CoreError::invalid(e.to_string()))
}

/// Serialize first (so a bad value never truncates the file), then write.
pub fn atomic_write_json<T: Serialize + ?Sized>(
    path: &Path,
    data: &T,
    indent: bool,
    opts: WriteOpts,
) -> CoreResult<()> {
    let text = to_json_text(data, indent)?;
    atomic_write_text(path, &text, opts)
}

/// The JSON shape a caller requires from a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expect {
    Any,
    Array,
    Object,
}

impl Expect {
    fn matches(self, v: &Value) -> bool {
        match self {
            Self::Any => true,
            Self::Array => v.is_array(),
            Self::Object => v.is_object(),
        }
    }
}

/// Outcome of [`read_json`], so callers can tell "first run" from "damaged".
#[derive(Debug, Clone, PartialEq)]
pub enum ReadOutcome {
    /// The file does not exist.
    Missing,
    /// Parsed from the file itself.
    Ok(Value),
    /// The file was bad; this came from `<name>.bak`.
    FromBackup(Value),
    /// Neither the file nor its backup was usable. A copy was kept as `.corrupt`.
    Unusable,
}

impl ReadOutcome {
    pub fn into_value(self) -> Option<Value> {
        match self {
            Self::Ok(v) | Self::FromBackup(v) => Some(v),
            Self::Missing | Self::Unusable => None,
        }
    }
}

/// Load JSON from `path` (BOM tolerated), falling back to `<path>.bak`.
pub fn read_json(path: &Path, expect: Expect) -> ReadOutcome {
    if !path.is_file() {
        return ReadOutcome::Missing;
    }
    let parse = |p: &Path| -> Option<Value> {
        let bytes = fs::read(p).ok()?;
        let v: Value = serde_json::from_slice(strip_bom(&bytes)).ok()?;
        expect.matches(&v).then_some(v)
    };
    if let Some(v) = parse(path) {
        return ReadOutcome::Ok(v);
    }
    let _ = fs::copy(path, sibling(path, ".corrupt"));
    let bak = sibling(path, ".bak");
    if bak.is_file() {
        if let Some(v) = parse(&bak) {
            return ReadOutcome::FromBackup(v);
        }
    }
    ReadOutcome::Unusable
}

/// Read a text file, dropping a UTF-8 BOM and replacing invalid UTF-8.
pub fn read_text_lossy(path: &Path) -> CoreResult<String> {
    let bytes = fs::read(path).map_err(|e| CoreError::io(path, e))?;
    Ok(String::from_utf8_lossy(strip_bom(&bytes)).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn write_then_read_keeps_the_layout() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.json");
        atomic_write_json(&p, &json!({"b": 1, "a": [1, 2]}), true, WriteOpts::default()).unwrap();
        let text = fs::read_to_string(&p).unwrap();
        assert!(text.starts_with("{\n    \"b\": 1"), "{text}");
        assert_eq!(read_json(&p, Expect::Object), ReadOutcome::Ok(json!({"b": 1, "a": [1, 2]})));
        // No temp files left behind.
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn missing_file() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_json(&dir.path().join("x.json"), Expect::Any), ReadOutcome::Missing);
    }

    #[test]
    fn bom_is_tolerated() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("bom.json");
        fs::write(&p, b"\xEF\xBB\xBF[1]").unwrap();
        assert_eq!(read_json(&p, Expect::Array), ReadOutcome::Ok(json!([1])));
    }

    #[test]
    fn corrupt_file_falls_back_to_backup_and_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f.json");
        let opts = WriteOpts { backup: true, ..Default::default() };
        atomic_write_json(&p, &json!([1]), true, opts).unwrap();
        atomic_write_json(&p, &json!([2]), true, opts).unwrap(); // .bak = [1]
        fs::write(&p, "{ broken").unwrap();
        assert_eq!(read_json(&p, Expect::Array), ReadOutcome::FromBackup(json!([1])));
        assert_eq!(fs::read_to_string(sibling(&p, ".corrupt")).unwrap(), "{ broken");
    }

    #[test]
    fn wrong_shape_counts_as_bad() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f.json");
        fs::write(&p, "{}").unwrap();
        assert_eq!(read_json(&p, Expect::Array), ReadOutcome::Unusable);
    }

    #[test]
    fn backup_never_copies_a_corrupt_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f.json");
        let opts = WriteOpts { backup: true, ..Default::default() };
        atomic_write_json(&p, &json!([1]), true, opts).unwrap();
        atomic_write_json(&p, &json!([2]), true, opts).unwrap();
        fs::write(&p, "nope").unwrap();
        atomic_write_json(&p, &json!([3]), true, opts).unwrap();
        // The good [1] backup survived the write over the corrupt file.
        assert_eq!(read_json(&sibling(&p, ".bak"), Expect::Array), ReadOutcome::Ok(json!([1])));
    }
}
