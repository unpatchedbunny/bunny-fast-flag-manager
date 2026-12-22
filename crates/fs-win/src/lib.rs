//! Win32 primitives for Bunny Fast Flag Manager.
//!
//! This crate is the only place in the workspace with `unsafe` code. Every
//! handle is owned by an RAII type and closed on drop; every call returns a
//! [`WinError`] instead of a sentinel. On other platforms the same API exists
//! and returns [`WinError::Unsupported`], so the rest of the workspace builds
//! and tests anywhere.

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum WinError {
    #[error("{call} failed (Win32 error {code})")]
    Api { call: &'static str, code: u32 },
    #[error("process {0} not found")]
    NoProcess(u32),
    #[error("partial {op}: {done} of {want} bytes at 0x{addr:X}")]
    Partial { op: &'static str, addr: usize, done: usize, want: usize },
    #[error("not supported on this platform")]
    Unsupported,
}

pub type WinResult<T> = Result<T, WinError>;

/// One running process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub exe_name: String,
}

/// A module loaded in a process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    pub base: usize,
    pub size: usize,
    pub path: std::path::PathBuf,
}

/// A memory region (from `VirtualQueryEx`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    pub base: usize,
    pub size: usize,
    pub state: u32,
    pub protect: u32,
    pub kind: u32,
}

impl Region {
    pub const MEM_COMMIT: u32 = 0x1000;
    pub const MEM_IMAGE: u32 = 0x100_0000;
    pub const MEM_MAPPED: u32 = 0x4_0000;
    const WRITE_BITS: u32 = 0x04 | 0x08 | 0x40 | 0x80;

    pub fn is_writable(&self) -> bool {
        self.state == Self::MEM_COMMIT && self.protect & Self::WRITE_BITS != 0
    }
}

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::*;

#[cfg(not(windows))]
mod stub;
#[cfg(not(windows))]
pub use stub::*;
