//! Writing and clearing `ClientAppSettings.json`.

use std::path::{Path, PathBuf};

use fs_core::fileio::{self, Expect, WriteOpts};
use serde_json::{Map, Value};

use crate::install::Install;

/// What a write or clear did, as a Console sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub ok: bool,
    pub message: String,
}

impl Outcome {
    fn ok(message: impl Into<String>) -> Self {
        Self { ok: true, message: message.into() }
    }
    fn fail(message: impl Into<String>) -> Self {
        Self { ok: false, message: message.into() }
    }
}

/// Atomic write; Roblox may hold the file open, so fall back to in place.
const OPTS: WriteOpts = WriteOpts { backup: false, fallback_direct: true };

fn dir_label(dir: &Path) -> String {
    dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Write `flags` into each folder. `merge` keeps keys already in the file
/// (a launcher's own flags) and overlays ours on top.
fn write_dirs(flags: &Map<String, Value>, dirs: &[PathBuf], merge: bool) -> (usize, Vec<String>) {
    let mut ok = 0;
    let mut errors = Vec::new();
    for dir in dirs {
        let file = Install::clientapp_in(dir);
        let mut payload = flags.clone();
        if merge {
            if let Some(Value::Object(existing)) = fileio::read_json(&file, Expect::Object).into_value() {
                let mut merged = existing;
                merged.extend(payload);
                payload = merged;
            }
        }
        match fileio::atomic_write_json(&file, &payload, true, OPTS) {
            Ok(()) => ok += 1,
            Err(e) => errors.push(format!("{}: {e}", dir_label(dir))),
        }
    }
    (ok, errors)
}

/// Write the flag set into every stock build. With no stock install, merge it
/// into the newest build of another launcher.
pub fn apply(install: &Install, flags: &Map<String, Value>) -> Outcome {
    let stock = install.writable_version_dirs();
    if !stock.is_empty() {
        let (ok, errors) = write_dirs(flags, &stock, false);
        return match (ok, errors.is_empty()) {
            (0, _) => Outcome::fail(format!("Failed to write to any versions: {}", errors.join(", "))),
            (n, true) => Outcome::ok(format!("Synced flags to {n} Roblox version(s)")),
            (n, false) => {
                Outcome::ok(format!("Synced flags to {n} Roblox version(s); could not write {}", errors.join(", ")))
            }
        };
    }
    let mut all = install.all_version_dirs();
    if all.is_empty() {
        return Outcome::fail("No Roblox version directories found");
    }
    all.sort_by_key(|p| std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok()));
    let target = all.swap_remove(0);
    let (ok, errors) = write_dirs(flags, std::slice::from_ref(&target), true);
    if ok > 0 {
        Outcome::ok(format!(
            "Synced flags to bootstrapper install ({}) — merged with existing settings",
            dir_label(&target)
        ))
    } else {
        Outcome::fail(format!("Failed to write bootstrapper install: {}", errors.join(", ")))
    }
}

/// Write `{}` into every stock build and into the legacy global file when it
/// already exists (never created). Launcher builds are left alone.
pub fn clear(install: &Install) -> Outcome {
    let dirs = install.writable_version_dirs();
    let empty = Map::new();
    let (mut ok, mut errors) = (0, Vec::new());
    for dir in &dirs {
        match fileio::atomic_write_json(&Install::clientapp_in(dir), &empty, false, OPTS) {
            Ok(()) => ok += 1,
            Err(e) => errors.push(format!("{}: {e}", dir_label(dir))),
        }
    }
    let global = install.global_clientapp();
    if global.is_file() {
        match fileio::atomic_write_json(&global, &empty, false, OPTS) {
            Ok(()) => ok += 1,
            Err(e) => errors.push(format!("global: {e}")),
        }
    }
    if ok > 0 {
        Outcome::ok(format!("Cleared ClientAppSettings.json in {ok} location(s)"))
    } else if dirs.is_empty() {
        Outcome::fail("No Roblox version directories found")
    } else {
        Outcome::fail(format!("Failed to clear any locations: {}", errors.join(", ")))
    }
}

/// Whether any managed file currently holds flags (cheap idle probe).
pub fn has_flags(install: &Install) -> bool {
    let global = install.global_clientapp();
    install
        .writable_version_dirs()
        .iter()
        .map(|d| Install::clientapp_in(d))
        .chain(global.is_file().then_some(global))
        .any(|p| matches!(fileio::read_json(&p, Expect::Object).into_value(), Some(Value::Object(m)) if !m.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::tests::fake_build;
    use serde_json::json;

    fn flags() -> Map<String, Value> {
        json!({"FFlagDebugSkyGray": "True"}).as_object().cloned().unwrap()
    }

    #[test]
    fn writes_every_stock_build_and_clears_them() {
        let dir = tempfile::tempdir().unwrap();
        let a = fake_build(dir.path(), &["Roblox", "Versions"], "version-a");
        let b = fake_build(dir.path(), &["Roblox", "Versions"], "version-b");
        let ins = Install::at(dir.path());
        let out = apply(&ins, &flags());
        assert!(out.ok, "{out:?}");
        assert_eq!(out.message, "Synced flags to 2 Roblox version(s)");
        for d in [&a, &b] {
            let v: Value = serde_json::from_str(&std::fs::read_to_string(Install::clientapp_in(d)).unwrap()).unwrap();
            assert_eq!(v, json!({"FFlagDebugSkyGray": "True"}));
        }
        assert!(has_flags(&ins));
        let c = clear(&ins);
        assert!(c.ok);
        assert!(!has_flags(&ins));
        // The global file is never created by a clear.
        assert!(!ins.global_clientapp().exists());
    }

    #[test]
    fn launcher_only_install_is_merged_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let fish = fake_build(dir.path(), &["Fishstrap", "Versions"], "version-f");
        let file = Install::clientapp_in(&fish);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"{"TheirFlag": "1", "FFlagDebugSkyGray": "False"}"#).unwrap();
        let ins = Install::at(dir.path());
        let out = apply(&ins, &flags());
        assert!(out.ok && out.message.contains("bootstrapper"), "{out:?}");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v, json!({"TheirFlag": "1", "FFlagDebugSkyGray": "True"}));
        // Clearing never touches a launcher's file.
        assert!(!clear(&ins).ok);
        assert!(std::fs::read_to_string(&file).unwrap().contains("TheirFlag"));
    }

    #[test]
    fn nothing_installed() {
        let dir = tempfile::tempdir().unwrap();
        let out = apply(&Install::at(dir.path()), &flags());
        assert_eq!(out, Outcome::fail("No Roblox version directories found"));
    }
}
