//! Finding Roblox builds on disk.
//!
//! Bunny Fast Flag Manager writes flag files only into the stock install
//! (`%LOCALAPPDATA%\Roblox\Versions`). Third-party launchers (Bloxstrap,
//! Fishstrap, ...) manage their own `ClientAppSettings.json`; their folders are
//! used only when there is no stock install, and then merged, never replaced.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::PLAYER_EXES;

/// Version roots of the launchers Bunny Fast Flag Manager knows, relative to LOCALAPPDATA.
pub const LAUNCHER_ROOTS: &[&[&str]] = &[
    &["Roblox", "Versions"],
    &["Bloxstrap", "Versions"],
    &["Voidstrap", "RblxVersions"],
    &["Fishstrap", "Versions"],
    &["Froststrap", "Versions"],
    &["Plexity", "Versions"],
];

type RunningProbe = fn() -> Option<PathBuf>;

/// Roblox installs under one LOCALAPPDATA root.
#[derive(Clone)]
pub struct Install {
    local_appdata: PathBuf,
    running: RunningProbe,
}

impl std::fmt::Debug for Install {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Install").field("local_appdata", &self.local_appdata).finish()
    }
}

fn has_player_exe(dir: &Path) -> bool {
    PLAYER_EXES.iter().any(|e| dir.join(e).is_file())
}

fn subdirs_with_player(root: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(root) else { return Vec::new() };
    let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir() && has_player_exe(p)).collect();
    v.sort();
    v
}

/// mtime of the player exe in `dir` (not the folder's: writing our JSON would
/// make a leftover folder look newest).
fn player_exe_mtime(dir: &Path) -> SystemTime {
    PLAYER_EXES
        .iter()
        .map(|e| dir.join(e))
        .find(|p| p.is_file())
        .and_then(|p| p.metadata().ok()?.modified().ok())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// The folder whose player exe is newest; folder name breaks ties.
pub fn pick_newest(dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter().max_by_key(|p| (player_exe_mtime(p), p.file_name().map(|n| n.to_os_string()))).cloned()
}

impl Install {
    /// The real machine: `%LOCALAPPDATA%` and the running client.
    pub fn system() -> Option<Self> {
        let local = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty())?;
        Some(Self { local_appdata: PathBuf::from(local), running: crate::process::running_version_dir })
    }

    /// A fixed root with no running client (tests, tools).
    pub fn at(local_appdata: impl Into<PathBuf>) -> Self {
        Self { local_appdata: local_appdata.into(), running: || None }
    }

    pub fn local_appdata(&self) -> &Path {
        &self.local_appdata
    }

    /// `%LOCALAPPDATA%\Roblox\Versions`.
    pub fn stock_versions_root(&self) -> PathBuf {
        self.local_appdata.join("Roblox").join("Versions")
    }

    /// The legacy global `Roblox\ClientSettings\ClientAppSettings.json`.
    /// Roblox does not read it, but other tools leave flags there.
    pub fn global_clientapp(&self) -> PathBuf {
        self.local_appdata.join("Roblox").join("ClientSettings").join("ClientAppSettings.json")
    }

    /// Stock version folders with a player exe: the only ones written to.
    pub fn writable_version_dirs(&self) -> Vec<PathBuf> {
        subdirs_with_player(&self.stock_versions_root())
    }

    /// Version folders of every known launcher, plus the running client's.
    pub fn all_version_dirs(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = LAUNCHER_ROOTS
            .iter()
            .flat_map(|parts| subdirs_with_player(&parts.iter().fold(self.local_appdata.clone(), |p, s| p.join(s))))
            .collect();
        if let Some(r) = (self.running)() {
            if !out.contains(&r) {
                out.push(r);
            }
        }
        out
    }

    pub fn running_version_dir(&self) -> Option<PathBuf> {
        (self.running)()
    }

    /// "Your Roblox": the running client's folder, else the newest stock
    /// build, else the newest build of another launcher.
    pub fn current_version_dir(&self) -> Option<PathBuf> {
        if let Some(r) = (self.running)() {
            return Some(r);
        }
        let stock = self.writable_version_dirs();
        if !stock.is_empty() {
            return pick_newest(&stock);
        }
        pick_newest(&self.all_version_dirs())
    }

    /// Where a downloaded build goes: the stock `Versions` folder when it
    /// exists (never inside another launcher's tree while it does), else the
    /// tree of the current install, else a new stock folder.
    pub fn download_versions_root(&self) -> PathBuf {
        let stock = self.stock_versions_root();
        if stock.is_dir() {
            return stock;
        }
        self.current_version_dir().and_then(|d| d.parent().map(Path::to_path_buf)).unwrap_or(stock)
    }

    /// The current build (see [`fs_core::build`]), else its folder's name.
    pub fn version_string(&self) -> Option<String> {
        let dir = self.current_version_dir()?;
        PLAYER_EXES
            .iter()
            .map(|e| dir.join(e))
            .find(|p| p.is_file())
            .and_then(|exe| fs_core::build::build_of(&exe))
            .or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()))
    }

    /// The `ClientAppSettings.json` path inside a version folder.
    pub fn clientapp_in(dir: &Path) -> PathBuf {
        dir.join("ClientSettings").join("ClientAppSettings.json")
    }

    /// `GlobalBasicSettings_13.xml` (the in-game settings, incl. FramerateCap).
    pub fn global_basic_settings(&self) -> PathBuf {
        self.local_appdata.join("Roblox").join("GlobalBasicSettings_13.xml")
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn fake_build(root: &Path, rel: &[&str], name: &str) -> PathBuf {
        let d = rel.iter().fold(root.to_path_buf(), |p, s| p.join(s)).join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("RobloxPlayerBeta.exe"), b"").unwrap();
        d
    }

    #[test]
    fn discovers_stock_and_launcher_builds() {
        let dir = tempfile::tempdir().unwrap();
        let ins = Install::at(dir.path());
        assert!(ins.current_version_dir().is_none());

        let blox = fake_build(dir.path(), &["Bloxstrap", "Versions"], "version-b");
        std::fs::create_dir_all(dir.path().join("Roblox/Versions/version-empty")).unwrap();
        assert!(ins.writable_version_dirs().is_empty());
        assert_eq!(ins.current_version_dir(), Some(blox));

        let stock = fake_build(dir.path(), &["Roblox", "Versions"], "version-a");
        assert_eq!(ins.writable_version_dirs(), vec![stock.clone()]);
        assert_eq!(ins.all_version_dirs().len(), 2);
        assert_eq!(ins.current_version_dir(), Some(stock));
        assert_eq!(ins.version_string().as_deref(), Some("version-a"));
    }
}
