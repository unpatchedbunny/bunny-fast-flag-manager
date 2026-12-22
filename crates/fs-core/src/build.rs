//! Which Roblox build an exe is.
//!
//! Roblox names each build's folder `version-<id>`. Some launchers keep one
//! fixed folder instead (Fishstrap's Static Directory: `WindowsPlayer`), so
//! there the build is told by the exe itself: `<file version>-<link stamp>`,
//! e.g. `0.751.0.7511602-440639b9`.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

const HEADER: u64 = 0x1000;
const MAX_RESOURCES: u32 = 32 << 20;

/// The build of a Roblox exe: its `version-...` folder, else what the exe says.
pub fn build_of(exe: &Path) -> Option<String> {
    let folder = exe.parent()?.file_name()?.to_str()?;
    if folder.to_ascii_lowercase().starts_with("version-") {
        return Some(folder.to_string());
    }
    stamped(exe)
}

type Seen = (PathBuf, SystemTime, u64, Option<String>);

/// [`read_stamp`], read again only when the file changed (this is asked every second).
fn stamped(exe: &Path) -> Option<String> {
    static LAST: Mutex<Option<Seen>> = Mutex::new(None);
    let m = exe.metadata().ok()?;
    let (at, len) = (m.modified().ok()?, m.len());
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((p, t, l, id)) = last.as_ref() {
        if p == exe && *t == at && *l == len {
            return id.clone();
        }
    }
    let id = read_stamp(exe);
    *last = Some((exe.to_path_buf(), at, len, id.clone()));
    id
}

fn read_stamp(exe: &Path) -> Option<String> {
    let mut f = File::open(exe).ok()?;
    let mut hdr = Vec::new();
    f.by_ref().take(HEADER).read_to_end(&mut hdr).ok()?;
    let u32_at = |o: usize| Some(u32::from_le_bytes(hdr.get(o..o.checked_add(4)?)?.try_into().ok()?));
    let u16_at = |o: usize| Some(usize::from(u16::from_le_bytes(hdr.get(o..o.checked_add(2)?)?.try_into().ok()?)));
    let e = u32_at(0x3C)? as usize;
    if !hdr.starts_with(b"MZ") || hdr.get(e..e.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    let table = e + 0x18 + u16_at(e + 0x14)?;
    let rsrc = (0..u16_at(e + 6)?)
        .map(|i| table + i * 40)
        .find(|&o| hdr.get(o..o + 8).is_some_and(|n| n == b".rsrc\0\0\0"))?;
    let (size, off) = (u32_at(rsrc + 16)?, u32_at(rsrc + 20)?);
    if size > MAX_RESOURCES {
        return None;
    }
    let mut res = vec![0; size as usize];
    f.seek(SeekFrom::Start(u64::from(off))).ok()?;
    f.read_exact(&mut res).ok()?;
    Some(format!("{}-{:08x}", file_version(&res)?, u32_at(e + 8)?))
}

/// The version resource's `FileVersion` text (`0, 751, 0, 7511602`), dotted.
/// Its binary twin keeps only 16 bits per part, too few for the last one.
fn file_version(res: &[u8]) -> Option<String> {
    let key: Vec<u8> = "FileVersion\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let at = res.windows(key.len()).position(|w| w == key)? + key.len();
    let text: String = res[at..]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .skip_while(|&c| c == 0)
        .take_while(|&c| c != 0)
        .take(64)
        .filter_map(|c| char::from_u32(u32::from(c)))
        .collect();
    let parts: Vec<&str> = text.split([',', '.']).map(str::trim).collect();
    let ok = parts.len() == 4 && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    ok.then(|| parts.join("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_exe(version: &str, stamp: u32) -> Vec<u8> {
        let mut b = vec![0u8; 0x400];
        b[..2].copy_from_slice(b"MZ");
        b[0x3C] = 0x80;
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        b[0x86] = 1;
        b[0x88..0x8C].copy_from_slice(&stamp.to_le_bytes());
        b[0x98..0xA0].copy_from_slice(b".rsrc\0\0\0");
        b[0xA8..0xAC].copy_from_slice(&0x200u32.to_le_bytes());
        b[0xAC..0xB0].copy_from_slice(&0x200u32.to_le_bytes());
        let text = format!("FileVersion\0\0{version}\0");
        for (i, c) in text.encode_utf16().enumerate() {
            b[0x220 + i * 2..0x222 + i * 2].copy_from_slice(&c.to_le_bytes());
        }
        b
    }

    #[test]
    fn a_version_folder_names_the_build() {
        let exe = Path::new("Versions").join("version-c1f9d027352b4852").join("RobloxPlayerBeta.exe");
        assert_eq!(build_of(&exe).as_deref(), Some("version-c1f9d027352b4852"));
    }

    #[test]
    fn a_fixed_folder_is_told_by_its_exe_and_follows_updates() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("WindowsPlayer");
        std::fs::create_dir(&folder).unwrap();
        let exe = folder.join("RobloxPlayerBeta.exe");
        assert_eq!(build_of(&exe), None);
        std::fs::write(&exe, fake_exe("0, 751, 0, 7511602", 0x4406_39B9)).unwrap();
        assert_eq!(build_of(&exe).as_deref(), Some("0.751.0.7511602-440639b9"));
        let mut newer = fake_exe("0, 752, 0, 7520001", 0x0000_00FF);
        newer.push(0);
        std::fs::write(&exe, newer).unwrap();
        assert_eq!(build_of(&exe).as_deref(), Some("0.752.0.7520001-000000ff"));
        std::fs::write(&exe, b"not a program").unwrap();
        assert_eq!(build_of(&exe), None);
    }
}
