//! Reads flags out of `RobloxPlayerBeta.exe` on disk, without Roblox running.
//!
//! Most flags with a fixed address have a 32-byte record in `.rdata`: name
//! pointer, name length, value pointer (into `.data`), kind and type. The
//! built-in value is what `.data` holds in the file. String-backed flags and
//! some others (Luau's) have no such record, so this never replaces the read
//! of the running client; it only stands in until that read exists.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde_json::{json, Map, Value};

use crate::mem::{is_flag_name, u32_at, u64_at};
use crate::Probe;

const HEADER: usize = 0x1000;
const RECORD: usize = 32;
const MAX_SECTION: u32 = 256 << 20;
const MAX_NAME: u64 = 256;

/// Fewer flags than this means the record format changed (builds have ~15,000).
const MIN_FLAGS: usize = 2000;
/// Share of records that may have an unknown kind / type, or a second address.
const MAX_ODD_SHARE: f64 = 0.02;

const MIN_COMMON: usize = 500;
const MIN_COMMON_INTS: usize = 100;
const MIN_SAME_SHARE: f64 = 0.9;
const MIN_ANCHORS: usize = 4;
/// Share of flags whose address may differ from the running client's read.
const MAX_MOVED_SHARE: f64 = 0.01;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExeFlag {
    pub rva: u64,
    pub prefix: &'static str,
    /// Built-in value as the read of the running client spells it; `None` for text.
    pub value: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct ExeRead {
    pub flags: HashMap<String, ExeFlag>,
}

/// The record's own codes; the types differ from the running client's descriptors.
fn prefix_of(kind: u32, typ: u32) -> Option<&'static str> {
    Some(match (kind, typ) {
        (1, 0) => "FFlag",
        (2, 0) => "DFFlag",
        (4, 1) => "SFFlag",
        (1, 2) => "FInt",
        (2, 2) => "DFInt",
        (4, 2) => "SFInt",
        (1, 3) => "FString",
        (2, 3) => "DFString",
        (4, 3) => "SFString",
        (1, 4) => "FLog",
        (2, 4) => "DFLog",
        (4, 4) => "SFLog",
        _ => return None,
    })
}

/// Built-in values seen unchanged in several builds, distinctive and from
/// unrelated features. Not `builtin_probes`: most of those are values
/// Roblox's servers send, which the exe doesn't hold.
pub(crate) fn anchors() -> Vec<Probe> {
    [
        ("CanHideGuiGroupId", 3_013_794),
        ("GraphicsVulkanMinDriverVersionPVR", 4_981_305),
        ("RenderMeshMaxBudget", 322_122_547),
        ("WriterInputCheckLength", 715_827_880),
        ("VideoWinHwEncoderMinAMDH264FileVersionLower32", 1_436_757_730),
        ("VideoWinHwEncoderMinQuickSyncH264ProductVersionLower32", 100_929_557),
        ("SimRuntimeContentTotalDiskBudgetRCC", 3_355_456),
        ("DebugSimPrimalCollisionPosStageMinComplianceE7", 526_316),
        ("RbxTransportRxPacketSize", 1492),
        ("RequiredMemoryInMebibytesForInExperienceFAE", 2862),
        ("UGCValidateMakeupMaxUBound", 3_710_582),
        ("UGCValidateLipsLowerBoundU", 346_289),
    ]
    .map(|(name, value)| Probe::int(name, value))
    .into()
}

struct Section {
    va: u64,
    vsize: u64,
    raw: Vec<u8>,
}

impl Section {
    fn holds(&self, rva: u64) -> bool {
        rva >= self.va && rva - self.va < self.vsize
    }
    fn at(&self, rva: u64, len: usize) -> Option<&[u8]> {
        let off = usize::try_from(rva.checked_sub(self.va)?).ok()?;
        self.raw.get(off..off.checked_add(len)?)
    }
    /// Like `at`, but bytes past the file's part of the section are zero, as
    /// Windows maps them.
    fn mapped<const N: usize>(&self, rva: u64) -> [u8; N] {
        self.at(rva, N).and_then(|b| b.try_into().ok()).unwrap_or([0; N])
    }
}

fn load_sections(path: &Path) -> Result<(u64, Section, Section), String> {
    let io = |e: std::io::Error| format!("can't read the file ({e})");
    let mut f = File::open(path).map_err(io)?;
    let mut hdr = Vec::with_capacity(HEADER);
    f.by_ref().take(HEADER as u64).read_to_end(&mut hdr).map_err(io)?;
    let e = u32_at(&hdr, 0x3C) as usize;
    if !hdr.starts_with(b"MZ") || hdr.get(e..e.saturating_add(4)) != Some(b"PE\0\0") {
        return Err("not a Windows program".into());
    }
    let u16_at = |off: usize| hdr.get(off..off + 2).map_or(0, |b| usize::from(u16::from_le_bytes([b[0], b[1]])));
    let opt = e + 0x18;
    if u16_at(opt) != 0x20B {
        return Err("not a 64-bit program".into());
    }
    let base = u64_at(&hdr, opt + 24);
    let table = opt + u16_at(e + 0x14);
    let mut load = |name: &[u8; 8]| -> Result<Section, String> {
        let label = String::from_utf8_lossy(name).trim_end_matches('\0').to_string();
        let h = (0..u16_at(e + 6))
            .filter_map(|i| hdr.get(table + i * 40..table + (i + 1) * 40))
            .find(|h| h.starts_with(name))
            .ok_or_else(|| format!("no {label} section"))?;
        let (vsize, va, size, off) = (u32_at(h, 8), u32_at(h, 12), u32_at(h, 16), u32_at(h, 20));
        if size > MAX_SECTION {
            return Err(format!("{label} is too large"));
        }
        let mut raw = vec![0; size as usize];
        f.seek(SeekFrom::Start(u64::from(off))).map_err(io)?;
        f.read_exact(&mut raw).map_err(io)?;
        Ok(Section { va: u64::from(va), vsize: u64::from(vsize), raw })
    };
    Ok((base, load(b".rdata\0\0")?, load(b".data\0\0\0")?))
}

fn builtin_of(data: &Section, rva: u64, prefix: &str) -> Option<String> {
    if prefix.ends_with("Flag") {
        Some(if data.mapped::<1>(rva)[0] != 0 { "True" } else { "False" }.into())
    } else if prefix.ends_with("Int") {
        Some(i32::from_le_bytes(data.mapped(rva)).to_string())
    } else if prefix.ends_with("Log") {
        Some(data.mapped::<1>(rva)[0].to_string())
    } else {
        None
    }
}

/// Every flag record of the exe, or why its records can't be trusted.
pub(crate) fn read(path: &Path) -> Result<ExeRead, String> {
    let (base, rdata, data) = load_sections(path)?;
    let mut flags: HashMap<String, ExeFlag> = HashMap::new();
    let mut twice: HashSet<String> = HashSet::new();
    let mut unknown = 0usize;
    for rec in (0..rdata.raw.len().saturating_sub(RECORD - 1)).step_by(8).map(|o| &rdata.raw[o..o + RECORD]) {
        let len = u64_at(rec, 8);
        if !(1..=MAX_NAME).contains(&len) {
            continue;
        }
        let (Some(name_rva), Some(rva)) = (u64_at(rec, 0).checked_sub(base), u64_at(rec, 16).checked_sub(base)) else {
            continue;
        };
        if !data.holds(rva) {
            continue;
        }
        let Some(name) = rdata.at(name_rva, len as usize).and_then(|b| std::str::from_utf8(b).ok()) else { continue };
        if !is_flag_name(name) {
            continue;
        }
        let Some(prefix) = prefix_of(u32_at(rec, 24), u32_at(rec, 28)) else {
            unknown += 1;
            continue;
        };
        let flag = ExeFlag { rva, prefix, value: builtin_of(&data, rva, prefix) };
        if flags.get(name).is_some_and(|f| *f != flag) {
            twice.insert(name.to_string());
        } else {
            flags.insert(name.to_string(), flag);
        }
    }
    let total = flags.len();
    flags.retain(|n, _| !twice.contains(n));
    if flags.len() < MIN_FLAGS {
        return Err(format!("only {} flags found", flags.len()));
    }
    if (unknown + twice.len()) as f64 > total as f64 * MAX_ODD_SHARE {
        return Err(format!("{unknown} records of an unknown type and {} listed twice", twice.len()));
    }
    Ok(ExeRead { flags })
}

impl ExeRead {
    /// Check the names against values that did not come from this exe: the
    /// built-in values of an earlier read (they rarely change between builds),
    /// else [`anchors`]. The check before the early write can't do
    /// this, as Roblox maps the very bytes read here.
    pub fn vouch(&self, prev: Option<&Value>, anchors: &[Probe]) -> Result<String, String> {
        let (mut common, mut same_type, mut ints, mut same_int) = (0usize, 0usize, 0usize, 0usize);
        for (name, m) in prev.and_then(|d| d.get("meta")).and_then(Value::as_object).into_iter().flatten() {
            let (Some(f), Some(prefix)) = (self.flags.get(name), m.get(0).and_then(Value::as_str)) else { continue };
            common += 1;
            same_type += usize::from(f.prefix == prefix);
            let old = m.get(1).and_then(Value::as_str).filter(|_| prefix.ends_with("Int"));
            // 0 and 1 are everywhere, so they'd match at a wrong address too.
            if let Some(old) = old.and_then(|v| v.parse::<i32>().ok()).filter(|v| !(-1..=1).contains(v)) {
                ints += 1;
                same_int += usize::from(f.value.as_deref() == Some(old.to_string().as_str()));
            }
        }
        if common >= MIN_COMMON && ints >= MIN_COMMON_INTS {
            let enough = |same: usize, of: usize| same as f64 >= of as f64 * MIN_SAME_SHARE;
            let what = format!("{same_type}/{common} types and {same_int}/{ints} values match the last read");
            return if enough(same_type, common) && enough(same_int, ints) { Ok(what) } else { Err(what) };
        }
        let (mut known, mut hits) = (0usize, 0usize);
        for p in anchors {
            let (Probe::Int { name, value }, true) = (p, self.flags.contains_key(p.name())) else { continue };
            known += 1;
            hits += usize::from(self.flags[name].value.as_deref() == Some(value.to_string().as_str()));
        }
        let what = format!("{hits}/{known} known values match");
        if hits >= MIN_ANCHORS && hits * 2 > known {
            Ok(what)
        } else {
            Err(what)
        }
    }

    /// In the shape of a saved read, without the parts only the running client has.
    pub fn to_dump(&self, build: &str) -> Value {
        let mut names: Vec<&String> = self.flags.keys().collect();
        names.sort_unstable();
        let (mut flags, mut meta) = (Map::new(), Map::new());
        for n in names {
            let f = &self.flags[n];
            flags.insert(n.clone(), json!(f.rva));
            meta.insert(n.clone(), json!([f.prefix, f.value]));
        }
        json!({"build": build, "source": "exe", "count": flags.len(), "flags": flags, "meta": meta})
    }

    /// Flags the running client's read has too, and how many of them it has
    /// at another address. `Err` when those are too many to be chance.
    pub fn compare(&self, live: &Map<String, Value>) -> Result<(usize, usize), (usize, usize)> {
        let (mut common, mut moved) = (0, 0);
        for (name, rva) in live {
            let Some(f) = self.flags.get(name) else { continue };
            common += 1;
            moved += usize::from(rva.as_u64() != Some(f.rva));
        }
        if common < MIN_COMMON || moved as f64 > common as f64 * MAX_MOVED_SHARE {
            Err((common, moved))
        } else {
            Ok((common, moved))
        }
    }

    /// Put the exe's built-in values into the running client's `meta` where
    /// both agree on the flag; all of them, or only the missing ones. Returns
    /// how many changed.
    pub fn fill(&self, live: &Map<String, Value>, meta: &mut Map<String, Value>, only_missing: bool) -> usize {
        let mut n = 0;
        for (name, m) in meta.iter_mut() {
            let Some(f) = self.flags.get(name).filter(|f| live.get(name).and_then(Value::as_u64) == Some(f.rva)) else {
                continue;
            };
            let Some(value) = f.value.as_ref().filter(|_| m.get(0).and_then(Value::as_str) == Some(f.prefix)) else {
                continue;
            };
            let old = m.get(1).and_then(Value::as_str);
            if old != Some(value) && (old.is_none() || !only_missing) {
                *m = json!([f.prefix, value]);
                n += 1;
            }
        }
        n
    }
}

#[cfg(test)]
#[path = "exe_tests.rs"]
mod tests;
