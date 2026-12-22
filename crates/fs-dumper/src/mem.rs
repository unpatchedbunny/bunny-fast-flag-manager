use std::sync::atomic::{AtomicU64, Ordering};

pub const USER_PTR_MIN: u64 = 0x10000;
pub const USER_PTR_MAX: u64 = 0x7FFF_FFFF_FFFF;

/// Read access to another process. `partial` accepts a read that stopped at
/// an unreadable page; otherwise anything short of `len` is `None`.
pub trait Mem {
    fn read(&self, addr: u64, len: usize, partial: bool) -> Option<Vec<u8>>;
    fn reads(&self) -> u64 {
        0
    }
}

pub struct LiveMem {
    process: fs_win::Process,
    reads: AtomicU64,
}

impl LiveMem {
    pub fn new(process: fs_win::Process) -> Self {
        Self { process, reads: AtomicU64::new(0) }
    }
}

impl Mem for LiveMem {
    fn read(&self, addr: u64, len: usize, partial: bool) -> Option<Vec<u8>> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        Mem::read(&self.process, addr, len, partial)
    }
    fn reads(&self) -> u64 {
        self.reads.load(Ordering::Relaxed)
    }
}

impl Mem for fs_win::Process {
    fn read(&self, addr: u64, len: usize, partial: bool) -> Option<Vec<u8>> {
        if addr == 0 || len == 0 {
            return None;
        }
        let mut buf = vec![0u8; len];
        let n = self.read_partial(usize::try_from(addr).ok()?, &mut buf);
        if n == 0 || (!partial && n < len) {
            return None;
        }
        buf.truncate(n);
        Some(buf)
    }
}

pub fn u64_at(b: &[u8], off: usize) -> u64 {
    b.get(off..off + 8).and_then(|s| s.try_into().ok()).map_or(0, u64::from_le_bytes)
}

pub fn u32_at(b: &[u8], off: usize) -> u32 {
    b.get(off..off + 4).and_then(|s| s.try_into().ok()).map_or(0, u32::from_le_bytes)
}

pub fn i32_at(b: &[u8], off: usize) -> i32 {
    u32_at(b, off) as i32
}

pub fn is_user_ptr(v: u64) -> bool {
    (USER_PTR_MIN..=USER_PTR_MAX).contains(&v)
}

pub fn read_u64(m: &dyn Mem, addr: u64) -> Option<u64> {
    m.read(addr, 8, false).filter(|b| b.len() == 8).map(|b| u64_at(&b, 0))
}

pub fn is_flag_name(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && s.len() <= 256
}

/// An MSVC x64 `std::string` used as a flag name (16-byte inline buffer or
/// heap pointer, size at +0x10, capacity at +0x18).
pub fn read_msvc_string(m: &dyn Mem, addr: u64, blob: Option<&[u8]>) -> Option<String> {
    let owned;
    let blob = match blob.filter(|b| b.len() >= 0x20) {
        Some(b) => b,
        None => {
            owned = m.read(addr, 0x20, false).filter(|b| b.len() >= 0x20)?;
            &owned
        }
    };
    let size = u64_at(blob, 0x10);
    let cap = u64_at(blob, 0x18);
    if size == 0 || size > 256 || cap < size || cap > 1 << 20 {
        return None;
    }
    let size = size as usize;
    let data = if cap < 16 {
        blob[..size].to_vec()
    } else {
        let ptr = u64_at(blob, 0);
        if !is_user_ptr(ptr) {
            return None;
        }
        m.read(ptr, size, false).filter(|d| d.len() >= size)?
    };
    let s = String::from_utf8(data).ok()?;
    (s.is_ascii() && is_flag_name(&s)).then_some(s)
}

/// An MSVC `std::string` with any content (a compiled-in default value).
pub fn read_any_string(m: &dyn Mem, blob: &[u8], off: usize, max_chars: usize) -> Option<String> {
    if blob.len() < off + 0x20 {
        return None;
    }
    let size = u64_at(blob, off + 0x10);
    let cap = u64_at(blob, off + 0x18);
    if size == 0 {
        return Some(String::new());
    }
    if size > 1 << 16 || cap < size || cap > 1 << 24 {
        return None;
    }
    let data = if cap < 16 {
        blob[off..off + size as usize].to_vec()
    } else {
        let ptr = u64_at(blob, off);
        if !is_user_ptr(ptr) {
            return None;
        }
        m.read(ptr, (size as usize).min(max_chars), false)?
    };
    Some(String::from_utf8_lossy(&data).chars().take(max_chars).collect())
}
