//! Bunny Fast Flag Manager domain core.
//!
//! Everything in this crate is platform independent and deterministic: it
//! reads and writes files under an injected [`paths::AppPaths`] root and never
//! touches processes, the registry or the network. That keeps every rule
//! unit-testable on any OS and lets the Tauri layer stay a thin adapter.
//!
//! Module map:
//! - [`names`]     flag prefixes, types, value validation
//! - [`fileio`]    crash-safe JSON files
//! - [`paths`]     the data folder layout
//! - [`settings`]  settings with defaults and migration
//! - [`flags`]     the user's flag list
//! - [`build`]     which Roblox build an exe is
//! - [`clientapp`] ClientAppSettings.json mapping
//! - [`allowlist`] Roblox's JSON allowlist
//! - [`history`]   undo snapshots
//! - [`presets`]   saved presets
//! - [`payload`]   import/export formats
//! - [`hotkey`]    bind strings and virtual-key codes
//! - [`known`]     the known-flag list from the last local read
//! - [`live`]      flag values as the running client stores them
//! - [`fps`]       FramerateCap text edits
//! - [`console`]   the in-app Console log buffer

pub mod allowlist;
pub mod build;
pub mod clientapp;
pub mod console;
pub mod error;
pub mod fileio;
pub mod flags;
pub mod fps;
pub mod history;
pub mod hotkey;
pub mod known;
pub mod live;
pub mod names;
pub mod paths;
pub mod payload;
pub mod presets;
pub mod route;
pub mod settings;

pub use error::{CoreError, CoreResult};

/// The app version, shared by every crate and the UI.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
