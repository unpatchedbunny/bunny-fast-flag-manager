//! Non-Windows stand-ins: same API, every call reports `Unsupported`.

use std::path::PathBuf;

use crate::{Module, ProcessInfo, Region, WinError, WinResult};

pub fn list_processes() -> WinResult<Vec<ProcessInfo>> {
    Err(WinError::Unsupported)
}
pub fn find_pids(_exe_name: &str) -> Vec<u32> {
    Vec::new()
}
pub fn image_path(_pid: u32) -> WinResult<PathBuf> {
    Err(WinError::Unsupported)
}
pub fn window_pid(_title: &str) -> Option<u32> {
    None
}
pub fn foreground_pid() -> Option<u32> {
    None
}
pub fn key_down(_vk: u16) -> bool {
    false
}
pub fn terminate(_pid: u32) -> WinResult<()> {
    Err(WinError::Unsupported)
}
pub fn module(_pid: u32, _module_name: &str) -> WinResult<Module> {
    Err(WinError::Unsupported)
}
pub fn process_start_time(_pid: u32) -> Option<std::time::SystemTime> {
    None
}
pub fn module_base(_pid: u32, _module_name: &str) -> WinResult<usize> {
    Err(WinError::Unsupported)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Query,
    Read,
    ReadWrite,
    /// Memory read/write without query rights: the mask Roblox's anti-tamper
    /// lets through when it refuses the others.
    Memory,
    Terminate,
}

pub struct Process;

impl Process {
    pub fn open(_pid: u32, _access: Access) -> WinResult<Self> {
        Err(WinError::Unsupported)
    }
    pub fn pid(&self) -> u32 {
        0
    }
    pub fn image_path(&self) -> WinResult<PathBuf> {
        Err(WinError::Unsupported)
    }
    pub fn read(&self, _addr: usize, _out: &mut [u8]) -> WinResult<()> {
        Err(WinError::Unsupported)
    }
    pub fn read_partial(&self, _addr: usize, _out: &mut [u8]) -> usize {
        0
    }
    pub fn read_vec(&self, _addr: usize, _len: usize) -> WinResult<Vec<u8>> {
        Err(WinError::Unsupported)
    }
    pub fn write(&self, _addr: usize, _data: &[u8]) -> WinResult<()> {
        Err(WinError::Unsupported)
    }
    pub fn query(&self, _addr: usize) -> Option<Region> {
        None
    }
    pub fn alive(&self) -> bool {
        false
    }
    pub fn image_base(&self) -> Option<usize> {
        None
    }
    pub fn kill(&self) -> WinResult<()> {
        Err(WinError::Unsupported)
    }
}

pub struct Child(Process);

impl Child {
    pub fn pid(&self) -> u32 {
        0
    }
    pub fn process(&self) -> &Process {
        &self.0
    }
    pub fn resume(&self) -> WinResult<()> {
        Err(WinError::Unsupported)
    }
    pub fn into_process(self) -> Process {
        self.0
    }
}

pub fn spawn(_exe: &std::path::Path, _cmdline: &str, _cwd: &std::path::Path, _suspended: bool) -> WinResult<Child> {
    Err(WinError::Unsupported)
}

pub fn error_box(_title: &str, _text: &str) {}

pub fn reg_delete_tree(_subkey: &str) -> WinResult<()> {
    Err(WinError::Unsupported)
}

pub fn reg_get(_subkey: &str, _name: &str) -> Option<String> {
    None
}
pub fn reg_set(_subkey: &str, _name: &str, _value: &str) -> WinResult<()> {
    Err(WinError::Unsupported)
}
pub fn free_space(_path: &std::path::Path) -> Option<u64> {
    None
}
