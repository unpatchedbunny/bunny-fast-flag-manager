//! Reads flags out of `RobloxPlayerBeta.exe` on disk, without Roblox running.
//!
//! Most flags with a fixed address have a 32-byte record in `.rdata`: name
//! pointer, name length, value pointer (into `.data`), kind and type. When a
//! build arranges the rest of the record differently, that is worked out. The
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
/// How far around a record's name its other fields are looked for.
const NEAR: isize = 0x40;
const MAX_SHAPES: usize = 8;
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

/// Where a record's value pointer and its kind / type pair are, from its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shape {
    value: isize,
    kind: isize,
}

const USUAL: Shape = Shape { value: 16, kind: 24 };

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

/// The names in `.rdata` that could be a record's, with where they are.
fn names(base: u64, rdata: &Section) -> impl Iterator<Item = (usize, &str)> {
    (0..rdata.raw.len().saturating_sub(15)).step_by(8).filter_map(move |o| {
        let len = u64_at(&rdata.raw, o + 8);
        if !(1..=MAX_NAME).contains(&len) {
            return None;
        }
        let name = rdata.at(u64_at(&rdata.raw, o).checked_sub(base)?, len as usize)?;
        std::str::from_utf8(name).ok().filter(|n| is_flag_name(n)).map(|n| (o, n))
    })
}

/// Record shapes that fit about as many names as the best one does. The next
/// record's fields fit too, so what comes out still needs checking.
fn shapes(base: u64, rdata: &Section, data: &Section) -> Vec<Shape> {
    let raw = &rdata.raw;
    let (mut values, mut kinds) = (HashMap::<isize, usize>::new(), HashMap::<isize, usize>::new());
    for (o, _) in names(base, rdata) {
        for d in (-NEAR..=NEAR).step_by(4).filter(|d| !(-7..16).contains(d)) {
            let Some(at) = o.checked_add_signed(d).filter(|a| a + 8 <= raw.len()) else { continue };
            if d % 8 == 0 && u64_at(raw, at).checked_sub(base).is_some_and(|rva| data.holds(rva)) {
                *values.entry(d).or_default() += 1;
            }
            if prefix_of(u32_at(raw, at), u32_at(raw, at + 4)).is_some() {
                *kinds.entry(d).or_default() += 1;
            }
        }
    }
    let likely = |votes: HashMap<isize, usize>| {
        let best = votes.values().copied().max().unwrap_or(0);
        let mut v: Vec<isize> =
            votes.into_iter().filter(|(_, n)| *n >= MIN_FLAGS && n * 10 >= best * 9).map(|(d, _)| d).collect();
        v.sort_unstable_by_key(|d| (d.abs(), *d));
        v
    };
    let (values, kinds) = (likely(values), likely(kinds));
    let mut out: Vec<Shape> =
        values.iter().flat_map(|&value| kinds.iter().map(move |&kind| Shape { value, kind })).collect();
    out.sort_by_key(|s| s.value.abs().max(s.kind.abs()));
    out.truncate(MAX_SHAPES);
    out
}

/// The exe's flag records, once `check` accepts them.
pub(crate) fn read_checked<T>(
    path: &Path,
    check: impl Fn(&ExeRead) -> Result<T, String>,
) -> Result<(ExeRead, T), String> {
    let (base, rdata, data) = load_sections(path)?;
    let attempt = |s: Shape| {
        let r = parse(base, &rdata, &data, s)?;
        let v = check(&r)?;
        Ok((r, v))
    };
    attempt(USUAL).or_else(|why: String| {
        shapes(base, &rdata, &data).into_iter().filter(|s| *s != USUAL).find_map(|s| attempt(s).ok()).ok_or(why)
    })
}

/// Every flag record of that shape, or why the records can't be trusted.
fn parse(base: u64, rdata: &Section, data: &Section, shape: Shape) -> Result<ExeRead, String> {
    let mut flags: HashMap<String, ExeFlag> = HashMap::new();
    let mut twice: HashSet<String> = HashSet::new();
    let mut unknown = 0usize;
    let raw = &rdata.raw;
    for (o, name) in names(base, rdata) {
        let near = |d: isize| o.checked_add_signed(d).filter(|a| a + 8 <= raw.len());
        let (Some(value), Some(kind)) = (near(shape.value), near(shape.kind)) else { continue };
        let Some(rva) = u64_at(raw, value).checked_sub(base).filter(|rva| data.holds(*rva)) else { continue };
        let Some(prefix) = prefix_of(u32_at(raw, kind), u32_at(raw, kind + 4)) else {
            unknown += 1;
            continue;
        };
        let flag = ExeFlag { rva, prefix, value: builtin_of(data, rva, prefix) };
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

    /// Addresses and prefixes, for finding the running client's layout.
    pub fn known(&self) -> HashMap<String, (u64, &'static str)> {
        self.flags.iter().map(|(n, f)| (n.clone(), (f.rva, f.prefix))).collect()
    }

    /// Type and built-in value of the flags both reads agree on.
    pub fn meta_for(&self, live: &Map<String, Value>) -> Map<String, Value> {
        live.iter()
            .filter_map(|(n, rva)| Some((n, self.flags.get(n).filter(|f| rva.as_u64() == Some(f.rva))?)))
            .map(|(n, f)| (n.clone(), json!([f.prefix, f.value])))
            .collect()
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
