//! Where Bunny Fast Flag Manager keeps its data.
//!
//! The data folder is `~/.FFlagManager`. `FLAG_STUDIO_HOME` points the app at another folder (tests, dev runs
//! that must not touch real data).

use std::path::{Path, PathBuf};

pub const HOME_ENV: &str = "FLAG_STUDIO_HOME";
pub const DEFAULT_DIR_NAME: &str = ".FFlagManager";

/// Every file path the app uses, derived from one root folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    root: PathBuf,
}

impl AppPaths {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// `$FLAG_STUDIO_HOME`, else `~/.FFlagManager`.
    pub fn from_env() -> Self {
        if let Some(dir) = std::env::var_os(HOME_ENV).filter(|v| !v.is_empty()) {
            return Self::new(dir);
        }
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        Self::new(home.join(DEFAULT_DIR_NAME))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.json")
    }
    pub fn user_flags(&self) -> PathBuf {
        self.root.join("user_flags.json")
    }
    pub fn presets(&self) -> PathBuf {
        self.root.join("presets.json")
    }
    pub fn history(&self) -> PathBuf {
        self.root.join("fflags_history.json")
    }
    pub fn local_offsets(&self) -> PathBuf {
        self.root.join("local_offsets.json")
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }
    pub fn log_file(&self) -> PathBuf {
        self.logs_dir().join("fflag_manager.log")
    }
    pub fn reset_backups(&self) -> PathBuf {
        self.root.join("reset_backups")
    }

    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(self.logs_dir())
    }
}
