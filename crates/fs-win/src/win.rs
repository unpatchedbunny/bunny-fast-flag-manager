//! Windows implementation. Every `unsafe` block states the invariant it relies on.

use std::ffi::c_void;
use std::path::PathBuf;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, Process32FirstW, Process32NextW, MODULEENTRY32W,
    PROCESSENTRY32W, TH32CS_SNAPMODULE, TH32CS_SNAPMODULE32, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Memory::{
    VirtualProtectEx, VirtualQueryEx, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_READWRITE,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetForegroundWindow, GetWindowThreadProcessId};

use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Controller, ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
};
use windows_core::Interface;

use crate::{Module, ProcessInfo, Region, WinError, WinResult};

/// Lets WebView2 drop caches and GPU memory while the window is in the background.
pub fn webview_memory_low(controller: &ICoreWebView2Controller, low: bool) -> bool {
    let level =
        if low { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL };
    // SAFETY: COM calls on a live controller, made on its own UI thread (Tauri's `with_webview`).
    unsafe {
        controller
            .CoreWebView2()
            .and_then(|w| w.cast::<ICoreWebView2_19>())
            .and_then(|w| w.SetMemoryUsageTargetLevel(level))
            .is_ok()
    }
}

fn last_error(call: &'static str) -> WinError {
    // SAFETY: GetLastError has no preconditions.
    WinError::Api { call, code: unsafe { GetLastError() } }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// An owned kernel handle, closed on drop.
struct OwnedHandle(HANDLE);

impl OwnedHandle {
    fn new(h: HANDLE, call: &'static str) -> WinResult<Self> {
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            Err(last_error(call))
        } else {
            Ok(Self(h))
        }
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: self.0 is a valid handle we own (checked in `new`) and is closed once.
        unsafe { CloseHandle(self.0) };
    }
}

// SAFETY: kernel handles may be used from any thread.
unsafe impl Send for OwnedHandle {}
// SAFETY: the Win32 calls made through a shared handle are thread-safe.
unsafe impl Sync for OwnedHandle {}

/// Every running process (Toolhelp snapshot).
pub fn list_processes() -> WinResult<Vec<ProcessInfo>> {
    // SAFETY: plain call; the result is validated by OwnedHandle::new.
    let snap =
        OwnedHandle::new(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }, "CreateToolhelp32Snapshot")?;
    // SAFETY: PROCESSENTRY32W is plain data; all-zero is a valid value.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut out = Vec::new();
    // SAFETY: snap is a live snapshot handle and entry.dwSize is set.
    let mut ok = unsafe { Process32FirstW(snap.0, &mut entry) } != 0;
    while ok {
        out.push(ProcessInfo { pid: entry.th32ProcessID, exe_name: from_wide(&entry.szExeFile) });
        // SAFETY: as above.
        ok = unsafe { Process32NextW(snap.0, &mut entry) } != 0;
    }
    Ok(out)
}

/// PIDs whose image name equals `exe_name` (case-insensitive).
pub fn find_pids(exe_name: &str) -> Vec<u32> {
    list_processes()
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.exe_name.eq_ignore_ascii_case(exe_name))
        .map(|p| p.pid)
        .collect()
}

/// Full path of a process's executable.
pub fn image_path(pid: u32) -> WinResult<PathBuf> {
    let p = Process::open(pid, Access::Query)?;
    p.image_path()
}

/// PID owning the top-level window titled exactly `title`.
pub fn window_pid(title: &str) -> Option<u32> {
    let t = wide(title);
    // SAFETY: t is NUL-terminated and outlives the call; a null class matches any.
    let hwnd = unsafe { FindWindowW(std::ptr::null(), t.as_ptr()) };
    if hwnd.is_null() {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: hwnd came from FindWindowW; pid is a valid out pointer.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    (pid != 0).then_some(pid)
}

/// PID of the window the user is typing into.
pub fn foreground_pid() -> Option<u32> {
    // SAFETY: no preconditions.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: hwnd is a window handle; pid is a valid out pointer.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    (pid != 0).then_some(pid)
}

/// Whether a virtual key is held down right now.
pub fn key_down(vk: u16) -> bool {
    // SAFETY: no preconditions; any vk value is accepted.
    (unsafe { GetAsyncKeyState(i32::from(vk)) } as u16) & 0x8000 != 0
}

/// Terminate a process.
pub fn terminate(pid: u32) -> WinResult<()> {
    let p = Process::open(pid, Access::Terminate)?;
    // SAFETY: p.handle has PROCESS_TERMINATE.
    if unsafe { TerminateProcess(p.handle.0, 1) } == 0 {
        return Err(last_error("TerminateProcess"));
    }
    Ok(())
}

/// Base address of a module loaded in `pid` (Toolhelp; needs only the PID).
pub fn module_base(pid: u32, module_name: &str) -> WinResult<usize> {
    module(pid, module_name).map(|m| m.base)
}

/// Base, size and path of a module loaded in `pid`.
pub fn module(pid: u32, module_name: &str) -> WinResult<Module> {
    // SAFETY: plain call; validated by OwnedHandle::new.
    let snap = OwnedHandle::new(
        unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid) },
        "CreateToolhelp32Snapshot",
    )?;
    // SAFETY: plain data; zero is valid.
    let mut me: MODULEENTRY32W = unsafe { std::mem::zeroed() };
    me.dwSize = std::mem::size_of::<MODULEENTRY32W>() as u32;
    // SAFETY: snap is live; dwSize set.
    let mut ok = unsafe { Module32FirstW(snap.0, &mut me) } != 0;
    while ok {
        if from_wide(&me.szModule).eq_ignore_ascii_case(module_name) {
            return Ok(Module {
                base: me.modBaseAddr as usize,
                size: me.modBaseSize as usize,
                path: PathBuf::from(from_wide(&me.szExePath)),
            });
        }
        // SAFETY: as above.
        ok = unsafe { Module32NextW(snap.0, &mut me) } != 0;
    }
    Err(WinError::NoProcess(pid))
}

/// When `pid` was started.
pub fn process_start_time(pid: u32) -> Option<std::time::SystemTime> {
    // SAFETY: plain call; validated by OwnedHandle::new.
    let h = OwnedHandle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) }, "OpenProcess").ok()?;
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: h is live; all four out-pointers are valid FILETIMEs.
    if unsafe { GetProcessTimes(h.0, &mut created, &mut exited, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    // FILETIME counts 100 ns ticks since 1601-01-01.
    let unix_ticks = ticks.checked_sub(116_444_736_000_000_000)?;
    Some(std::time::UNIX_EPOCH + std::time::Duration::from_nanos(unix_ticks.saturating_mul(100)))
}

/// What a [`Process`] handle may do.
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

impl Access {
    fn rights(self) -> u32 {
        match self {
            Self::Query => PROCESS_QUERY_LIMITED_INFORMATION,
            Self::Read => PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ,
            Self::ReadWrite => {
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ | PROCESS_VM_WRITE | PROCESS_VM_OPERATION
            }
            Self::Memory => PROCESS_VM_READ | PROCESS_VM_WRITE | PROCESS_VM_OPERATION,
            Self::Terminate => PROCESS_TERMINATE,
        }
    }
}

/// An open process. Reads and writes are bounds-checked against the byte
/// count Windows reports.
pub struct Process {
    pid: u32,
    handle: OwnedHandle,
}

impl Process {
    pub fn open(pid: u32, access: Access) -> WinResult<Self> {
        // SAFETY: plain call; validated by OwnedHandle::new.
        let h = unsafe { OpenProcess(access.rights(), 0, pid) };
        Ok(Self { pid, handle: OwnedHandle::new(h, "OpenProcess")? })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn image_path(&self) -> WinResult<PathBuf> {
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: buf holds `len` u16s; len is updated to the written count.
        let ok = unsafe { QueryFullProcessImageNameW(self.handle.0, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) };
        if ok == 0 {
            return Err(last_error("QueryFullProcessImageNameW"));
        }
        Ok(PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }

    /// Fill `out` from `addr`. A short read is an error.
    pub fn read(&self, addr: usize, out: &mut [u8]) -> WinResult<()> {
        let mut done = 0usize;
        // SAFETY: out is a valid writable buffer of out.len() bytes; the remote
        // address is only dereferenced by the kernel, which validates it.
        let ok = unsafe {
            ReadProcessMemory(self.handle.0, addr as *const c_void, out.as_mut_ptr().cast(), out.len(), &mut done)
        };
        if ok == 0 && done == 0 {
            return Err(last_error("ReadProcessMemory"));
        }
        if done != out.len() {
            return Err(WinError::Partial { op: "read", addr, done, want: out.len() });
        }
        Ok(())
    }

    /// Copy as much of `out` as is readable from `addr`; returns the byte count
    /// (0 when nothing could be read). Stops at the first unreadable page.
    pub fn read_partial(&self, addr: usize, out: &mut [u8]) -> usize {
        let mut done = 0usize;
        // SAFETY: as in `read`.
        unsafe {
            ReadProcessMemory(self.handle.0, addr as *const c_void, out.as_mut_ptr().cast(), out.len(), &mut done)
        };
        done.min(out.len())
    }

    pub fn read_vec(&self, addr: usize, len: usize) -> WinResult<Vec<u8>> {
        let mut v = vec![0u8; len];
        self.read(addr, &mut v)?;
        Ok(v)
    }

    fn write_raw(&self, addr: usize, data: &[u8]) -> WinResult<()> {
        let mut done = 0usize;
        // SAFETY: data is a valid readable buffer; the kernel validates addr.
        let ok = unsafe {
            WriteProcessMemory(self.handle.0, addr as *const c_void, data.as_ptr().cast(), data.len(), &mut done)
        };
        if ok == 0 {
            return Err(last_error("WriteProcessMemory"));
        }
        if done != data.len() {
            return Err(WinError::Partial { op: "write", addr, done, want: data.len() });
        }
        Ok(())
    }

    /// Write `data` at `addr`. On a protected page, retries with the page
    /// made RW (then RWX) for the write and puts the old protection back.
    pub fn write(&self, addr: usize, data: &[u8]) -> WinResult<()> {
        let first = match self.write_raw(addr, data) {
            Ok(()) => return Ok(()),
            Err(e) => e,
        };
        for prot in [PAGE_READWRITE, PAGE_EXECUTE_READWRITE] {
            let mut old = 0u32;
            // SAFETY: plain call on our handle; old is a valid out pointer.
            if unsafe { VirtualProtectEx(self.handle.0, addr as *const c_void, data.len(), prot, &mut old) } == 0 {
                continue;
            }
            let res = self.write_raw(addr, data);
            let mut restored = 0u32;
            // SAFETY: restores the protection we just changed.
            unsafe { VirtualProtectEx(self.handle.0, addr as *const c_void, data.len(), old, &mut restored) };
            if res.is_ok() {
                return res;
            }
        }
        Err(first)
    }

    /// The memory region containing `addr`.
    pub fn query(&self, addr: usize) -> Option<Region> {
        // SAFETY: plain data; zero is valid.
        let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: mbi is a valid out buffer of the size passed.
        let n = unsafe {
            VirtualQueryEx(
                self.handle.0,
                addr as *const c_void,
                &mut mbi,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        (n != 0).then_some(Region {
            base: mbi.BaseAddress as usize,
            size: mbi.RegionSize,
            state: mbi.State,
            protect: mbi.Protect,
            kind: mbi.Type,
        })
    }
}

/// A `REG_SZ` value under `HKEY_CURRENT_USER\<subkey>` (`name` "" = default value).
pub fn reg_get(subkey: &str, name: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let (k, n) = (wide(subkey), wide(name));
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: k/n are NUL-terminated; buf holds `len` bytes; out pointers are valid.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            k.as_ptr(),
            n.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    (rc == 0).then(|| from_wide(&buf))
}

/// Create `HKEY_CURRENT_USER\<subkey>` if needed and set a `REG_SZ` value.
pub fn reg_set(subkey: &str, name: &str, value: &str) -> WinResult<()> {
    use windows_sys::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    let (k, n, v) = (wide(subkey), wide(name), wide(value));
    // SAFETY: all strings are NUL-terminated; the data length covers v including its NUL.
    let rc = unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), REG_SZ, v.as_ptr().cast(), (v.len() * 2) as u32)
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(WinError::Api { call: "RegSetKeyValueW", code: rc })
    }
}

/// Bytes free for this user on the volume holding `path` (which must exist).
pub fn free_space(path: &std::path::Path) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let p = wide(&path.to_string_lossy());
    let mut free = 0u64;
    // SAFETY: p is NUL-terminated; free is a valid out pointer; the others may be null.
    let ok = unsafe { GetDiskFreeSpaceExW(p.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

impl Process {
    /// Whether the process is still running.
    pub fn alive(&self) -> bool {
        use windows_sys::Win32::System::Threading::GetExitCodeProcess;
        let mut code = 0u32;
        // SAFETY: the handle is valid; code is a valid out pointer.
        (unsafe { GetExitCodeProcess(self.handle.0, &mut code) }) != 0 && code == 259
    }

    /// The exe's load address, from the PEB: works while the process is
    /// still suspended (its module list isn't built yet).
    pub fn image_base(&self) -> Option<usize> {
        use windows_sys::Wdk::System::Threading::NtQueryInformationProcess;
        use windows_sys::Win32::System::Threading::PROCESS_BASIC_INFORMATION;
        // SAFETY: an all-zero PROCESS_BASIC_INFORMATION is a valid value.
        let mut pbi: PROCESS_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: pbi is writable and its size is passed; class 0 = ProcessBasicInformation.
        let st = unsafe {
            NtQueryInformationProcess(
                self.handle.0,
                0,
                (&mut pbi as *mut PROCESS_BASIC_INFORMATION).cast(),
                std::mem::size_of::<PROCESS_BASIC_INFORMATION>() as u32,
                std::ptr::null_mut(),
            )
        };
        if st != 0 || pbi.PebBaseAddress.is_null() {
            return None;
        }
        let raw = self.read_vec(pbi.PebBaseAddress as usize + 0x10, 8).ok()?;
        Some(u64::from_le_bytes(raw.try_into().ok()?) as usize).filter(|b| *b != 0)
    }

    pub fn kill(&self) -> WinResult<()> {
        // SAFETY: the handle is valid.
        if unsafe { TerminateProcess(self.handle.0, 1) } == 0 {
            return Err(last_error("TerminateProcess"));
        }
        Ok(())
    }
}

/// A process this app created; its main thread is held so a suspended start
/// can be resumed.
pub struct Child {
    process: Process,
    thread: OwnedHandle,
}

impl Child {
    pub fn pid(&self) -> u32 {
        self.process.pid
    }
    pub fn process(&self) -> &Process {
        &self.process
    }
    pub fn resume(&self) -> WinResult<()> {
        use windows_sys::Win32::System::Threading::ResumeThread;
        // SAFETY: the thread handle is valid.
        if unsafe { ResumeThread(self.thread.0) } == u32::MAX {
            return Err(last_error("ResumeThread"));
        }
        Ok(())
    }
    /// Drop the thread handle and keep the process.
    pub fn into_process(self) -> Process {
        self.process
    }
}

/// Start `exe` with the full command line `cmdline`, optionally suspended.
pub fn spawn(exe: &std::path::Path, cmdline: &str, cwd: &std::path::Path, suspended: bool) -> WinResult<Child> {
    use windows_sys::Win32::System::Threading::{CreateProcessW, CREATE_SUSPENDED, PROCESS_INFORMATION, STARTUPINFOW};
    let app = wide(&exe.to_string_lossy());
    let mut cmd = wide(cmdline);
    let dir = wide(&cwd.to_string_lossy());
    // SAFETY: all-zero STARTUPINFOW / PROCESS_INFORMATION are valid values.
    let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    // SAFETY: as above.
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: app/dir are NUL-terminated; cmd is a mutable NUL-terminated buffer
    // CreateProcessW may modify; si/pi are valid.
    let ok = unsafe {
        CreateProcessW(
            app.as_ptr(),
            cmd.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            if suspended { CREATE_SUSPENDED } else { 0 },
            std::ptr::null(),
            dir.as_ptr(),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        return Err(last_error("CreateProcessW"));
    }
    Ok(Child {
        process: Process { pid: pi.dwProcessId, handle: OwnedHandle::new(pi.hProcess, "CreateProcessW")? },
        thread: OwnedHandle::new(pi.hThread, "CreateProcessW")?,
    })
}

/// A modal error box (for the window-less Play-link mode).
pub fn error_box(title: &str, text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let (t, x) = (wide(title), wide(text));
    // SAFETY: both strings are NUL-terminated; no owner window.
    unsafe { MessageBoxW(std::ptr::null_mut(), x.as_ptr(), t.as_ptr(), MB_OK | MB_ICONERROR) };
}

/// Delete `HKEY_CURRENT_USER\<subkey>` and everything under it.
pub fn reg_delete_tree(subkey: &str) -> WinResult<()> {
    use windows_sys::Win32::System::Registry::{RegDeleteTreeW, HKEY_CURRENT_USER};
    let k = wide(subkey);
    // SAFETY: k is NUL-terminated.
    let rc = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, k.as_ptr()) };
    if rc == 0 || rc == 2 {
        Ok(())
    } else {
        Err(WinError::Api { call: "RegDeleteTreeW", code: rc })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_and_reads_own_process() {
        let me = std::process::id();
        assert!(list_processes().unwrap().iter().any(|p| p.pid == me));
        let exe = image_path(me).unwrap();
        assert_eq!(exe, std::env::current_exe().unwrap());

        let value: u64 = 0x1122_3344_5566_7788;
        let p = Process::open(me, Access::ReadWrite).unwrap();
        let addr = std::ptr::addr_of!(value) as usize;
        let bytes = p.read_vec(addr, 8).unwrap();
        assert_eq!(u64::from_le_bytes(bytes.try_into().unwrap()), value);
        assert!(p.query(addr).unwrap().is_writable());
    }

    #[test]
    fn writes_own_process_memory() {
        let target = Box::new([0u8; 4]);
        let addr = target.as_ptr() as usize;
        let p = Process::open(std::process::id(), Access::ReadWrite).unwrap();
        p.write(addr, &[1, 2, 3, 4]).unwrap();
        assert_eq!(*target, [1, 2, 3, 4]);
    }

    #[test]
    fn missing_process_is_an_error() {
        assert!(Process::open(0xFFFF_FFF0, Access::Query).is_err());
    }
}
