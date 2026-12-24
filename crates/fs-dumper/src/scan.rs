use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use fs_core::console::{Rgb, WARN};
use fs_core::names::clean_flag_name;
use serde_json::{json, Map, Value};

use crate::mem::{i32_at, is_user_ptr, read_any_string, read_msvc_string, read_u64, u32_at, u64_at, Mem};
use crate::Probe;

pub const DEFAULT_TO_FLAG: u64 = 0x30;
pub const DEFAULT_TO_VALUE: u64 = 0x20;
/// An `unordered_map`'s first field: a load factor of 1.0.
const MAP_MAGIC: u32 = 0x3F80_0000;
const TO_FLAG_START: u64 = 0x20;
const TO_FLAG_STOP: u64 = 0x108;
const TO_VALUE_STOP: u64 = 0x300;
const STEP: usize = 8;

pub const RVA_MIN: u64 = 0x10_0000;
/// Image size to assume when Windows gives none.
const IMAGE_FALLBACK: u64 = 0x1000_0000;
pub const MIN_VALID_FLAGS: usize = 500;
const MIN_RESOLVED_SHARE: f64 = 0.2;
const MAX_LAYOUTS_TRIED: usize = 4;

/// Where a descriptor's kind and type (two `u32`) are in current builds.
pub const DEFAULT_KIND_OFF: u64 = 0x10;
/// How far into a descriptor they are looked for in others.
const KIND_SEARCH: usize = 0x80;
const KIND_SAMPLE: usize = 400;
/// Different prefixes a place other than the usual one must show.
const MIN_KINDS: usize = 3;
const MIN_META_SHARE: f64 = 0.9;
const MAX_DEFAULT_CHARS: usize = 300;

const STRING_SECOND_OFF: u64 = 0x20;
const MIN_STRING_VTABLE_SHARE: f64 = 0.9;

const MIN_MAP_SIZE: u64 = 500;
const MAX_MAP_SIZE: u64 = 500_000;

/// Where in the object the flag map starts its other maps are looked for.
const VERSIONS_SEARCH: usize = 0x400;
const MIN_VERSIONS: u64 = 50;
const MIN_VERSIONS_SHARE: f64 = 0.95;

/// Where the map of flags the current game sets starts, from the flag map.
/// It is mostly empty, so it can't be told by its content: it is only read
/// while the numbered flags' map is at its usual place too.
pub const GAME_MAP_OFF: u64 = 0xA8;
const VERSIONS_MAP_OFF: u64 = 0x1E8;
/// How far into the object a global points at the flag map is looked for.
const MAP_SEARCH: usize = 0x200;
const MAX_GAME_FLAGS: u64 = 20_000;

const SCAN_CHUNK: u64 = 0x10_0000;
const PAGE: u64 = 0x1000;

const DEFAULTS_SAMPLE: usize = 160;
const DEFAULTS_MIN_VOTES: u32 = 8;
const DEFAULTS_KEEP_SHARE: f64 = 0.5;

pub type Layout = (u64, u64);
type Resolved = (Layout, Map<String, Value>, HashMap<String, Vec<u8>>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Abort {
    Cancelled,
    Timeout,
}

type Step<T> = Result<T, Abort>;

fn prefix_of(kind: u32, typ: u32) -> Option<String> {
    let k = match kind {
        1 => "F",
        2 => "DF",
        4 => "SF",
        _ => return None,
    };
    let t = match typ {
        4 => "Flag",
        3 => "Int",
        2 => "String",
        1 => "Log",
        _ => return None,
    };
    Some(format!("{k}{t}"))
}

fn desc_prefix(blob: &[u8], kind: usize) -> Option<String> {
    if blob.len() < kind + 8 {
        return None;
    }
    prefix_of(u32_at(blob, kind), u32_at(blob, kind + 4))
}

fn desc_span(tv: u64) -> usize {
    (tv as usize + 8 + 0x20).max(KIND_SEARCH)
}

/// Addresses and prefixes of flags by name, from the exe on disk.
pub type Known = HashMap<String, (u64, &'static str)>;

/// Where the kind and type are: the usual place, else the first one that
/// reads as such for nearly every flag and doesn't contradict the exe.
fn kind_off(blobs: &HashMap<String, Vec<u8>>, known: &Known) -> Option<usize> {
    let step = (blobs.len() / KIND_SAMPLE).max(1);
    let sample: Vec<(&String, &Vec<u8>)> = blobs.iter().step_by(step).take(KIND_SAMPLE).collect();
    let usual = DEFAULT_KIND_OFF as usize;
    std::iter::once(usual).chain((8..KIND_SEARCH - 7).step_by(4).filter(|k| *k != usual)).find(|&k| {
        let (mut read, mut checked, mut same) = (0usize, 0usize, 0usize);
        let mut kinds = HashSet::new();
        for (name, blob) in &sample {
            let Some(p) = desc_prefix(blob, k) else { continue };
            read += 1;
            if let Some((_, want)) = known.get(*name) {
                checked += 1;
                same += usize::from(p == *want);
            }
            kinds.insert(p);
        }
        let most = |n: usize, of: usize| n as f64 >= of as f64 * MIN_META_SHARE;
        read > 0 && most(read, sample.len()) && most(same, checked) && (k == usual || kinds.len() >= MIN_KINDS)
    })
}

/// Where the built-in value is: right after the value pointer, unless another
/// place agrees far better with the values in use. `None` when nothing does.
fn default_off(ctx: &Ctx, blobs: &HashMap<String, Vec<u8>>, kind: usize, tv: usize) -> Option<usize> {
    let ints: Vec<(&Vec<u8>, i32)> = blobs
        .values()
        .filter(|b| b.len() >= kind + 8 && u32_at(b, kind + 4) == 3)
        .filter_map(|b| Some((b, i32_at(&ctx.m.read(u64_at(b, tv), 4, false)?, 0))))
        .filter(|(_, v)| !(-1..=1).contains(v))
        .take(KIND_SAMPLE)
        .collect();
    let hits = |off: usize| ints.iter().filter(|(b, v)| b.len() >= off + 4 && i32_at(b, off) == *v).count();
    let usual = tv + 8;
    if ints.len() < DEFAULTS_MIN_VOTES as usize || hits(usual) * 2 >= ints.len() {
        return Some(usual);
    }
    (8..desc_span(tv as u64) - 3).step_by(4).find(|&o| hits(o) * 2 >= ints.len())
}

pub struct Node {
    addr: u64,
    name: Option<String>,
    raw: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct Found {
    pub pointer: u64,
    pub to_flag: u64,
    pub to_value: u64,
    pub flags: Map<String, Value>,
    pub meta: Map<String, Value>,
    pub string_flags: Map<String, Value>,
    pub string_vtable: Option<u64>,
    /// Where the kind is in a descriptor; `None` when it wasn't found.
    pub kind_off: Option<usize>,
    /// Where the flag map is in the object the global points at.
    pub map_off: u64,
    /// Where the map of flags the current game sets is, from the flag map.
    pub game_off: Option<u64>,
    /// Name without its number → the number this build uses.
    pub versions: Map<String, Value>,
    pub map_entries: usize,
    pub probes_matched: Vec<String>,
    pub layout_from: &'static str,
}

pub struct Ctx<'a> {
    pub m: &'a dyn Mem,
    pub base: u64,
    pub image_size: u64,
    deadline: Instant,
    cancel: Option<&'a AtomicBool>,
    checked_maps: HashSet<u64>,
    pub rejections: Vec<String>,
    log: &'a dyn Fn(&str, Rgb),
}

impl<'a> Ctx<'a> {
    pub fn new(
        m: &'a dyn Mem,
        base: u64,
        image_size: u64,
        deadline: Instant,
        cancel: Option<&'a AtomicBool>,
        log: &'a dyn Fn(&str, Rgb),
    ) -> Self {
        let image_size = if image_size == 0 { IMAGE_FALLBACK } else { image_size };
        Self { m, base, image_size, deadline, cancel, checked_maps: HashSet::new(), rejections: Vec::new(), log }
    }

    fn tick(&self) -> Step<()> {
        if self.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(Abort::Cancelled);
        }
        if Instant::now() > self.deadline {
            return Err(Abort::Timeout);
        }
        Ok(())
    }

    fn value_ptr_ok(&self, vp: u64) -> bool {
        vp.checked_sub(self.base).is_some_and(|rva| (RVA_MIN..self.image_size).contains(&rva))
    }

    fn log(&self, msg: &str) {
        (self.log)(msg, crate::DLOG);
    }

    fn warn(&self, msg: &str) {
        (self.log)(msg, WARN);
    }

    fn desc_of(&self, node: &Node, tf: u64) -> Option<u64> {
        let tf = tf as usize;
        let d = if tf + 8 <= node.raw.len() { u64_at(&node.raw, tf) } else { read_u64(self.m, node.addr + tf as u64)? };
        (d != 0 && is_user_ptr(d)).then_some(d)
    }
}

fn map_header(m: &dyn Mem, map_ptr: u64) -> Option<(u64, u64)> {
    let b = m.read(map_ptr, 0x18, false).filter(|b| b.len() >= 0x18)?;
    if u32_at(&b, 0) != MAP_MAGIC {
        return None;
    }
    let (head, size) = (u64_at(&b, 8), u64_at(&b, 0x10));
    (is_user_ptr(head) && (MIN_MAP_SIZE..=MAX_MAP_SIZE).contains(&size)).then_some((head, size))
}

/// The map's nodes, or `None` when the first 64 show it is not keyed by names.
fn walk_nodes(ctx: &Ctx, head: u64, size: u64) -> Step<Option<Vec<Node>>> {
    let mut nodes = Vec::new();
    let Some(first) = read_u64(ctx.m, head).filter(|&p| is_user_ptr(p)) else { return Ok(Some(nodes)) };
    let (mut cur, mut bad) = (first, 0usize);
    while cur != 0 && cur != head && nodes.len() as u64 <= size + 16 {
        if nodes.len() % 512 == 0 {
            ctx.tick()?;
        }
        let Some(raw) = ctx.m.read(cur, 0x40, false).filter(|r| r.len() >= 0x30) else { break };
        let name = read_msvc_string(ctx.m, cur + 0x10, Some(&raw[0x10..0x30]));
        if name.is_none() {
            bad += 1;
        }
        if nodes.len() == 63 && bad > 8 {
            return Ok(None);
        }
        let next = u64_at(&raw, 0);
        nodes.push(Node { addr: cur, name, raw });
        if next == cur || !is_user_ptr(next) {
            break;
        }
        cur = next;
    }
    Ok(Some(nodes))
}

fn probe_matches(m: &dyn Mem, vp: u64, probe: &Probe) -> bool {
    let Some(b) = m.read(vp, 4, false).filter(|b| b.len() >= 4) else { return false };
    match *probe {
        Probe::Float { value, .. } => {
            let v = f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            (v - value).abs() <= 1e-4_f64.max(value.abs() * 1e-6)
        }
        Probe::Int { value, .. } => i32_at(&b, 0) == value,
    }
}

fn layouts_for_probe(ctx: &Ctx, node_addr: u64, probe: &Probe) -> HashSet<Layout> {
    let mut out = HashSet::new();
    let raw = ctx.m.read(node_addr, (TO_FLAG_STOP + 8) as usize, true).unwrap_or_default();
    for tf in (TO_FLAG_START..TO_FLAG_STOP).step_by(STEP) {
        if tf as usize + 8 > raw.len() {
            break;
        }
        let desc = u64_at(&raw, tf as usize);
        if !is_user_ptr(desc) {
            continue;
        }
        let Some(dblob) = ctx.m.read(desc, (TO_VALUE_STOP + 8) as usize, true) else { continue };
        for tv in (0..TO_VALUE_STOP).step_by(STEP) {
            if tv as usize + 8 > dblob.len() {
                break;
            }
            let vp = u64_at(&dblob, tv as usize);
            if ctx.value_ptr_ok(vp) && probe_matches(ctx.m, vp, probe) {
                out.insert((tf, tv));
            }
        }
    }
    out
}

fn resolve_flags(
    ctx: &Ctx,
    nodes: &[Node],
    (tf, tv): Layout,
    blobs: &mut HashMap<String, Vec<u8>>,
) -> Step<Map<String, Value>> {
    let mut flags = Map::new();
    let span = desc_span(tv);
    for (i, node) in nodes.iter().enumerate() {
        if i % 512 == 0 {
            ctx.tick()?;
        }
        let Some(name) = node.name.as_ref().filter(|n| !flags.contains_key(*n)) else { continue };
        let Some(desc) = ctx.desc_of(node, tf) else { continue };
        let blob = ctx.m.read(desc, span, true).filter(|b| b.len() >= tv as usize + 8);
        let vp = match &blob {
            Some(b) => u64_at(b, tv as usize),
            None => read_u64(ctx.m, desc + tv).unwrap_or(0),
        };
        if vp != 0 && ctx.value_ptr_ok(vp) {
            flags.insert(name.clone(), json!(vp - ctx.base));
            if let Some(b) = blob {
                blobs.insert(name.clone(), b);
            }
        }
    }
    Ok(flags)
}

fn format_default(m: &dyn Mem, typ: u32, blob: &[u8], off: usize) -> Option<String> {
    match typ {
        4 => blob.get(off).map(|&b| if b != 0 { "True" } else { "False" }.to_string()),
        3 => (blob.len() >= off + 4).then(|| i32_at(blob, off).to_string()),
        1 => blob.get(off).map(|b| b.to_string()),
        2 => read_any_string(m, blob, off, MAX_DEFAULT_CHARS),
        _ => None,
    }
}

fn read_meta(
    ctx: &Ctx,
    nodes: &[Node],
    (tf, tv): Layout,
    flags: &Map<String, Value>,
    blobs: &HashMap<String, Vec<u8>>,
    kind: Option<usize>,
) -> Step<Map<String, Value>> {
    let def_off = kind.and_then(|k| default_off(ctx, blobs, k, tv as usize));
    let span = desc_span(tv);
    let mut meta = Map::new();
    for (i, node) in nodes.iter().enumerate() {
        if i % 512 == 0 {
            ctx.tick()?;
        }
        let Some(name) = node.name.as_ref().filter(|n| flags.contains_key(*n) && !meta.contains_key(*n)) else {
            continue;
        };
        let owned;
        let blob = match blobs.get(name) {
            Some(b) => b,
            None => {
                let Some(desc) = ctx.desc_of(node, tf) else { continue };
                let Some(b) = ctx.m.read(desc, span, true) else { continue };
                owned = b;
                &owned
            }
        };
        let Some((k, prefix)) = kind.and_then(|k| Some((k, desc_prefix(blob, k)?))) else { continue };
        let default = def_off.and_then(|o| format_default(ctx.m, u32_at(blob, k + 4), blob, o));
        meta.insert(name.clone(), json!([prefix, default]));
    }
    if (meta.len() as f64) < flags.len() as f64 * MIN_META_SHARE {
        ctx.warn(&format!(
            "[!] Couldn't read flag types and original values ({}/{}) - names are shown without their type prefix",
            meta.len(),
            flags.len()
        ));
        return Ok(Map::new());
    }
    ctx.log(&format!("[+] Read the type and original value of {} flags", meta.len()));
    Ok(meta)
}

fn string_header_ok(blob: &[u8], off: usize) -> bool {
    if blob.len() < off + 0x20 {
        return false;
    }
    let (size, cap) = (u64_at(blob, off + 0x10), u64_at(blob, off + 0x18));
    if !(15..=1 << 24).contains(&cap) || size > cap {
        return false;
    }
    cap == 15 || is_user_ptr(u64_at(blob, off))
}

/// The string-backed flags (value kept as text on the heap): their shared
/// descriptor vtable RVA and `{name: prefix}`.
fn string_flags(
    ctx: &Ctx,
    nodes: &[Node],
    (tf, tv): Layout,
    flags: &Map<String, Value>,
    kind: usize,
) -> Step<(Option<u64>, Map<String, Value>)> {
    let span = ((tv + STRING_SECOND_OFF + 0x20) as usize).max(kind + 8);
    let (img_lo, img_hi) = (ctx.base, ctx.base + ctx.image_size);
    let mut cands: Vec<(&String, u64, String)> = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        if i % 512 == 0 {
            ctx.tick()?;
        }
        let Some(name) = node.name.as_ref().filter(|n| !flags.contains_key(*n)) else { continue };
        let Some(desc) = ctx.desc_of(node, tf) else { continue };
        let Some(blob) = ctx.m.read(desc, span, true).filter(|b| b.len() >= span) else { continue };
        let vt = u64_at(&blob, 0);
        let Some(prefix) = desc_prefix(&blob, kind) else { continue };
        if !(img_lo..img_hi).contains(&vt)
            || !string_header_ok(&blob, tv as usize)
            || !string_header_ok(&blob, (tv + STRING_SECOND_OFF) as usize)
        {
            continue;
        }
        cands.push((name, vt, prefix));
    }
    if cands.is_empty() {
        return Ok((None, Map::new()));
    }
    let mut counts: Vec<(u64, usize)> = Vec::new();
    for (_, vt, _) in &cands {
        match counts.iter_mut().find(|(v, _)| v == vt) {
            Some(c) => c.1 += 1,
            None => counts.push((*vt, 1)),
        }
    }
    let (vt, n) = counts.iter().fold((0, 0), |best, &(v, c)| if c > best.1 { (v, c) } else { best });
    if (n as f64) < cands.len() as f64 * MIN_STRING_VTABLE_SHARE {
        ctx.warn(&format!("[!] Couldn't read the text flags ({n}/{} matched)", cands.len()));
        return Ok((None, Map::new()));
    }
    let mut out = Map::new();
    for (name, v, prefix) in cands {
        if v == vt && !out.contains_key(name) {
            out.insert(name.clone(), json!(prefix));
        }
    }
    ctx.log(&format!("[+] {} more flags store their value as text", out.len()));
    Ok((Some(vt - ctx.base), out))
}

/// Roblox's own list of numbered flags: `EnableSystrayDev` → 5 when this
/// build's flag is `EnableSystrayDev5`. It is one of the maps kept right after
/// the flag map; the one whose names and numbers form real flags is it.
fn versions(ctx: &Ctx, map_ptr: u64, names: &HashMap<&str, u64>) -> Step<(Map<String, Value>, Option<u64>)> {
    let blob = ctx.m.read(map_ptr, VERSIONS_SEARCH, true).unwrap_or_default();
    for off in (0x40..blob.len().saturating_sub(0x17)).step_by(STEP) {
        let (head, size) = (u64_at(&blob, off + 8), u64_at(&blob, off + 0x10));
        if u32_at(&blob, off) != MAP_MAGIC || !is_user_ptr(head) || !(MIN_VERSIONS..=MAX_MAP_SIZE).contains(&size) {
            continue;
        }
        ctx.tick()?;
        let mut out = Map::new();
        let (mut cur, mut seen, mut real) = (read_u64(ctx.m, head).unwrap_or(0), 0u64, 0u64);
        while cur != head && is_user_ptr(cur) && seen < size {
            let Some(raw) = ctx.m.read(cur, 0x38, false).filter(|r| r.len() >= 0x38) else { break };
            seen += 1;
            if let Some(name) = read_msvc_string(ctx.m, cur + 0x10, Some(&raw[0x10..0x30])) {
                let n = u32_at(&raw, 0x30);
                if names.contains_key(format!("{name}{n}").as_str()) {
                    real += 1;
                    out.insert(name, json!(n));
                }
            }
            cur = u64_at(&raw, 0);
        }
        if seen == size && real as f64 >= size as f64 * MIN_VERSIONS_SHARE {
            ctx.log(&format!("[+] Read the current number of {real} numbered flags"));
            return Ok((out, Some(off as u64)));
        }
    }
    Ok((Map::new(), None))
}

/// Layout votes from the flags' own compiled defaults: under the real layout
/// most int flags still hold the default stored right after their value pointer.
fn layouts_from_defaults(ctx: &Ctx, nodes: &[Node]) -> Step<HashMap<Layout, u32>> {
    let named: Vec<&Node> = nodes.iter().filter(|n| n.name.is_some()).collect();
    let step = (named.len() / DEFAULTS_SAMPLE.max(1)).max(1);
    let mut votes = HashMap::new();
    for node in named.iter().step_by(step).take(DEFAULTS_SAMPLE) {
        ctx.tick()?;
        let wide;
        let raw = if node.raw.len() < (TO_FLAG_STOP + 8) as usize {
            wide = ctx.m.read(node.addr, (TO_FLAG_STOP + 8) as usize, true);
            wide.as_deref().unwrap_or(&node.raw)
        } else {
            &node.raw
        };
        for tf in (TO_FLAG_START..TO_FLAG_STOP).step_by(STEP) {
            if tf as usize + 8 > raw.len() {
                break;
            }
            let desc = u64_at(raw, tf as usize);
            if !is_user_ptr(desc) {
                continue;
            }
            let Some(dblob) = ctx.m.read(desc, (TO_VALUE_STOP + 12) as usize, true) else { continue };
            for tv in (0..TO_VALUE_STOP).step_by(STEP) {
                let t = tv as usize;
                if t + 12 > dblob.len() {
                    break;
                }
                let vp = u64_at(&dblob, t);
                if !ctx.value_ptr_ok(vp) {
                    continue;
                }
                let default = i32_at(&dblob, t + 8);
                if (-1..=1).contains(&default) {
                    continue;
                }
                if ctx.m.read(vp, 4, false).is_some_and(|c| c.len() == 4 && i32_at(&c, 0) == default) {
                    *votes.entry((tf, tv)).or_insert(0) += 1;
                }
            }
        }
    }
    Ok(votes)
}

/// Of the well-supported layouts, the smallest offsets: larger ones are the
/// same fields of the next object on the heap.
fn defaults_layout(ctx: &Ctx, nodes: &[Node], hint: Option<Layout>) -> Step<Option<Layout>> {
    let votes = layouts_from_defaults(ctx, nodes)?;
    let Some(&best) = votes.values().max() else { return Ok(None) };
    let floor = f64::from(DEFAULTS_MIN_VOTES).max(f64::from(best) * DEFAULTS_KEEP_SHARE);
    let mut keep: Vec<Layout> = votes.iter().filter(|(_, &n)| f64::from(n) >= floor).map(|(&l, _)| l).collect();
    keep.sort_unstable();
    let Some(&first) = keep.first() else {
        ctx.log(&format!("    compiled defaults: best layout got only {best} votes"));
        return Ok(None);
    };
    let layout = hint.filter(|h| keep.contains(h)).unwrap_or(first);
    ctx.log(&format!(
        "    compiled defaults: ToFlag=0x{:X} ToValue=0x{:X} ({} votes; {} layout(s) well supported)",
        layout.0,
        layout.1,
        votes[&layout],
        keep.len()
    ));
    Ok(Some(layout))
}

/// The layout under which flags point at the very addresses the exe gives.
fn layout_from_exe(ctx: &Ctx, nodes: &[Node], known: &Known, hint: Option<Layout>) -> Step<Option<Layout>> {
    let named: Vec<(&Node, u64)> =
        nodes.iter().filter_map(|n| Some((n, ctx.base + known.get(n.name.as_ref()?)?.0))).collect();
    let step = (named.len() / DEFAULTS_SAMPLE).max(1);
    let mut votes: HashMap<Layout, u32> = HashMap::new();
    let mut tried = 0u32;
    for &(node, want) in named.iter().step_by(step).take(DEFAULTS_SAMPLE) {
        ctx.tick()?;
        tried += 1;
        let Some(raw) = ctx.m.read(node.addr, (TO_FLAG_STOP + 8) as usize, true) else { continue };
        for tf in (TO_FLAG_START as usize..raw.len().saturating_sub(7)).step_by(STEP) {
            let desc = u64_at(&raw, tf);
            if !is_user_ptr(desc) {
                continue;
            }
            let Some(d) = ctx.m.read(desc, (TO_VALUE_STOP + 8) as usize, true) else { continue };
            for tv in (0..d.len().saturating_sub(7)).step_by(STEP).filter(|tv| u64_at(&d, *tv) == want) {
                *votes.entry((tf as u64, tv as u64)).or_insert(0) += 1;
            }
        }
    }
    let best = votes.values().copied().max().unwrap_or(0);
    if best < DEFAULTS_MIN_VOTES || f64::from(best) < f64::from(tried) * DEFAULTS_KEEP_SHARE {
        return Ok(None);
    }
    let tied = |l: &Layout| votes.get(l) == Some(&best);
    let first = votes.keys().copied().filter(tied).min();
    Ok(hint.filter(tied).or(first))
}

/// The layouts most probes agree on, likeliest first.
fn by_votes(votes: &HashMap<Layout, u32>, hint: Option<Layout>) -> Vec<Layout> {
    let best = votes.values().copied().max().unwrap_or(0);
    let mut tied: Vec<Layout> = votes.iter().filter(|(_, &n)| n == best).map(|(&l, _)| l).collect();
    tied.sort_unstable();
    tied.sort_by_key(|l| (Some(*l) != hint, *l != (DEFAULT_TO_FLAG, DEFAULT_TO_VALUE)));
    tied.truncate(MAX_LAYOUTS_TRIED);
    tied
}

fn try_map(ctx: &mut Ctx, map_ptr: u64, probes: &[Probe], hints: &Hints) -> Step<Option<Found>> {
    let hint = hints.layout;
    if !ctx.checked_maps.insert(map_ptr) {
        return Ok(None);
    }
    let Some((head, size)) = map_header(ctx.m, map_ptr) else { return Ok(None) };
    let Some(nodes) = walk_nodes(ctx, head, size)? else { return Ok(None) };
    let bad = nodes.iter().filter(|n| n.name.is_none()).count();
    if (nodes.len() as u64) < MIN_MAP_SIZE || bad > nodes.len() / 4 {
        return Ok(None);
    }
    ctx.log(&format!("[*] Candidate map at 0x{map_ptr:X}: {} entries (header says {size})", nodes.len()));

    let mut by_name: HashMap<&str, u64> = HashMap::new();
    for n in &nodes {
        if let Some(name) = &n.name {
            by_name.entry(name.as_str()).or_insert(n.addr);
        }
    }
    let mut votes: HashMap<Layout, u32> = HashMap::new();
    let mut matched = Vec::new();
    for p in probes {
        let Some(&addr) = by_name.get(p.name()) else {
            ctx.log(&format!("    probe {}: not in this map", p.name()));
            continue;
        };
        let layouts = layouts_for_probe(ctx, addr, p);
        if layouts.is_empty() {
            ctx.log(&format!("    probe {}: present, value differs from {}", p.name(), p.value_text()));
        } else {
            matched.push(p.name().to_string());
            for l in layouts {
                *votes.entry(l).or_insert(0) += 1;
            }
            ctx.log(&format!("    probe {} = {}: matched", p.name(), p.value_text()));
        }
    }

    // Three independent ways to the layout; the first that resolves wins.
    let named = nodes.iter().filter(|n| n.name.is_some()).count();
    let mut good: Option<(Resolved, &'static str)> = None;
    for way in ["exe", "probes", "compiled defaults"] {
        let order = match way {
            "exe" => layout_from_exe(ctx, &nodes, &hints.known, hint)?.into_iter().collect(),
            "probes" => by_votes(&votes, hint),
            _ => {
                ctx.log("[*] Finding the layout from compiled defaults");
                defaults_layout(ctx, &nodes, hint)?.into_iter().collect()
            }
        };
        let mut best: Option<Resolved> = None;
        for &layout in &order {
            let mut blobs = HashMap::new();
            let flags = resolve_flags(ctx, &nodes, layout, &mut blobs)?;
            if order.len() > 1 {
                ctx.log(&format!("    layout ToFlag=0x{:X} ToValue=0x{:X}: {} flags", layout.0, layout.1, flags.len()));
            }
            if best.as_ref().is_none_or(|b| flags.len() > b.1.len()) {
                best = Some((layout, flags, blobs));
            }
        }
        let Some(found) = best else { continue };
        let ((tf, tv), n) = (found.0, found.1.len());
        if n >= MIN_VALID_FLAGS && n as f64 >= named as f64 * MIN_RESOLVED_SHARE {
            ctx.log(&format!("[+] Layout ToFlag=0x{tf:X} ToValue=0x{tv:X} resolved {n}/{named} flags (from {way})"));
            good = Some((found, way));
            break;
        }
        let why = format!("layout ToFlag=0x{tf:X} ToValue=0x{tv:X} from {way} resolved only {n}/{named} flags");
        ctx.warn(&format!("[!] {why} - rejected"));
        ctx.rejections.push(format!("map at 0x{map_ptr:X}: {why}"));
    }
    let Some((((tf, tv), flags, blobs), layout_from)) = good else {
        if ctx.rejections.is_empty() {
            ctx.rejections.push(format!("map at 0x{map_ptr:X}: no way of finding the layout worked"));
        }
        ctx.warn("[!] No layout found in this map - skipping it");
        return Ok(None);
    };

    let kind = kind_off(&blobs, &hints.known);
    let meta = read_meta(ctx, &nodes, (tf, tv), &flags, &blobs, kind)?;
    if layout_from == "compiled defaults" && meta.is_empty() {
        ctx.rejections.push(format!("map at 0x{map_ptr:X}: layout from compiled defaults failed the descriptor check"));
        ctx.warn("[!] Layout from compiled defaults failed the descriptor check - rejected");
        return Ok(None);
    }
    let kind = kind.filter(|_| !meta.is_empty());
    let (string_vtable, string_flags) = match kind {
        None => (None, Map::new()),
        Some(k) => match string_flags(ctx, &nodes, (tf, tv), &flags, k) {
            Ok(r) => r,
            Err(Abort::Timeout) => {
                ctx.warn("[!] Ran out of time before the text flags were read");
                (None, Map::new())
            }
            Err(e) => return Err(e),
        },
    };
    let (versions, versions_at) = match versions(ctx, map_ptr, &by_name) {
        Err(Abort::Timeout) => (Map::new(), None),
        r => r?,
    };
    Ok(Some(Found {
        pointer: 0,
        to_flag: tf,
        to_value: tv,
        flags,
        meta,
        string_flags,
        string_vtable,
        versions,
        map_entries: nodes.len(),
        probes_matched: matched,
        layout_from,
        kind_off: kind,
        map_off: 0,
        game_off: (versions_at == Some(VERSIONS_MAP_OFF)).then_some(GAME_MAP_OFF),
    }))
}

/// Writable section ranges (RVA start, RVA end) from the PE header.
pub fn image_ranges(m: &dyn Mem, base: u64, image_size: u64) -> Vec<(u64, u64)> {
    if let Some(hdr) = m.read(base, PAGE as usize, false).filter(|h| h.len() >= 0x200 && h.starts_with(b"MZ")) {
        let e = u32_at(&hdr, 0x3C) as usize;
        if e + 0x18 < hdr.len() && hdr.get(e..e + 4) == Some(b"PE\0\0") {
            let nsec = u32::from(u16::from_le_bytes([hdr[e + 6], hdr[e + 7]]));
            let opt = u16::from_le_bytes([hdr[e + 0x14], hdr[e + 0x15]]) as usize;
            let sec = e + 0x18 + opt;
            let mut out = Vec::new();
            for i in 0..nsec.min(96) as usize {
                let o = sec + i * 40;
                if o + 40 > hdr.len() {
                    break;
                }
                let (vsize, va, chars) = (u32_at(&hdr, o + 8), u32_at(&hdr, o + 12), u32_at(&hdr, o + 36));
                if chars & 0x8000_0000 != 0 && vsize != 0 {
                    out.push((u64::from(va), u64::from(va) + u64::from(vsize)));
                }
            }
            if !out.is_empty() {
                return out;
            }
        }
    }
    vec![(PAGE, if image_size > PAGE { image_size } else { IMAGE_FALLBACK })]
}

#[derive(Default)]
pub struct Hints {
    pub pointer: Option<u64>,
    pub layout: Option<Layout>,
    pub known: Known,
}

/// Find the FFlag map and resolve every flag.
pub fn find_flag_map(ctx: &mut Ctx, probes: &[Probe], hints: &Hints) -> Step<Option<Found>> {
    let (m, base) = (ctx.m, ctx.base);
    if let Some(hp) = hints.pointer {
        if let Some(mp) = read_u64(m, base + hp).filter(|&p| is_user_ptr(p)) {
            if let Some(mut f) = try_map(ctx, mp, probes, hints)? {
                f.pointer = hp;
                ctx.log(&format!("[+] Map found at the hinted Pointer 0x{hp:X}"));
                return Ok(Some(f));
            }
        }
    }

    let mut ranges = image_ranges(m, base, ctx.image_size);
    if let Some(hp) = hints.pointer {
        ranges.sort_by_key(|&(s, e)| !(s <= hp && hp < e));
    }
    let total: u64 = ranges.iter().map(|(s, e)| e - s).sum();
    ctx.log(&format!("[*] Scanning {} writable region(s), {:.1} MB", ranges.len(), total as f64 / 1_048_576.0));
    if let Some(f) = scan_globals(ctx, &ranges, probes, hints, false)? {
        return Ok(Some(f));
    }
    ctx.log("[*] No global points at the flag map itself - looking inside the objects they point at");
    scan_globals(ctx, &ranges, probes, hints, true)
}

/// Try every map a global of `ranges` points at; `inside`: also maps further
/// into the object.
fn scan_globals(
    ctx: &mut Ctx,
    ranges: &[(u64, u64)],
    probes: &[Probe],
    hints: &Hints,
    inside: bool,
) -> Step<Option<Found>> {
    let (m, base) = (ctx.m, ctx.base);
    let (img_lo, img_hi) = (base, base + ctx.image_size);
    let mut seen: HashSet<u64> = HashSet::new();
    let mut scanned = 0u64;
    for &(start, end) in ranges {
        let (mut addr, stop) = (base + start, base + end);
        while addr < stop {
            let want = SCAN_CHUNK.min(stop - addr);
            let Some(data) = m.read(addr, want as usize, true) else {
                addr = (addr + PAGE) & !(PAGE - 1);
                continue;
            };
            let usable = data.len() - data.len() % 8;
            if usable > 0 {
                ctx.tick()?;
                scanned += usable as u64;
                for i in 0..usable / 8 {
                    let v = u64_at(&data, i * 8);
                    if v & 0x7 != 0 || !is_user_ptr(v) || (img_lo..img_hi).contains(&v) || !seen.insert(v) {
                        continue;
                    }
                    let Some(head) = m.read(v, if inside { MAP_SEARCH } else { 8 }, inside) else { continue };
                    let skip = if inside { 8 } else { 0 };
                    for off in (skip..head.len().saturating_sub(7)).step_by(8) {
                        if u32_at(&head, off) != MAP_MAGIC {
                            continue;
                        }
                        if let Some(mut f) = try_map(ctx, v + off as u64, probes, hints)? {
                            f.pointer = addr + (i as u64) * 8 - base;
                            f.map_off = off as u64;
                            return Ok(Some(f));
                        }
                    }
                }
            }
            addr += (data.len() as u64).max(8);
            if (data.len() as u64) < want {
                addr = (addr + PAGE) & !(PAGE - 1);
            }
        }
        ctx.log(&format!("    region 0x{start:X}-0x{end:X} done ({:.1} MB read)", scanned as f64 / 1_048_576.0));
    }
    Ok(None)
}

/// The flag map of a saved read, in the running client.
fn saved_map(m: &dyn Mem, base: u64, dump: &Value) -> Option<u64> {
    let off = dump.get("map_off").and_then(Value::as_u64).unwrap_or(0);
    let obj = read_u64(m, base + dump.get("pointer")?.as_u64()?)?;
    is_user_ptr(obj).then_some(obj + off)
}

/// `{name: (address of the std::string in use, prefix)}` of the running
/// client's string-backed flags. Their descriptors live on the heap, so this
/// walks the map again for every Roblox session; entries are recognised by the
/// descriptor vtable of the saved read. Empty when that read has none.
pub fn string_slots(
    m: &dyn Mem,
    base: u64,
    image_size: u64,
    dump: &Value,
    budget: std::time::Duration,
) -> HashMap<String, (u64, String)> {
    let num = |k: &str| dump.get(k).and_then(Value::as_u64);
    let Some(vt) = num("string_vtable") else { return HashMap::new() };
    let kind = num("kind_off").unwrap_or(DEFAULT_KIND_OFF) as usize;
    let tf = num("to_flag").unwrap_or(DEFAULT_TO_FLAG);
    let tv = num("to_value").unwrap_or(DEFAULT_TO_VALUE);
    let vt = base + vt;
    let Some((head, size)) = saved_map(m, base, dump).and_then(|p| map_header(m, p)) else { return HashMap::new() };
    let quiet = |_: &str, _: Rgb| {};
    let ctx = Ctx::new(m, base, image_size, Instant::now() + budget, None, &quiet);
    let Ok(Some(nodes)) = walk_nodes(&ctx, head, size) else { return HashMap::new() };
    let mut out = HashMap::new();
    for node in &nodes {
        let Some(name) = node.name.as_ref().filter(|n| !out.contains_key(*n)) else { continue };
        let Some(desc) = ctx.desc_of(node, tf) else { continue };
        let Some(head) = m.read(desc, kind + 8, false) else { continue };
        if u64_at(&head, 0) != vt {
            continue;
        }
        if let Some(prefix) = desc_prefix(&head, kind) {
            out.insert(name.clone(), (desc + tv, prefix));
        }
    }
    out
}

/// Clean names of the flags the game being played sets to its own values
/// (`..._PlaceFilter` and the like). Roblox lists them next to the flag map
/// until the game is left. Empty when there are none or the list can't be read.
pub fn game_flags(m: &dyn Mem, base: u64, dump: &Value) -> HashSet<String> {
    let read = || {
        let off = dump.get("game_off").map_or(Some(GAME_MAP_OFF), Value::as_u64)?;
        let b = m.read(saved_map(m, base, dump)? + off, 0x18, false)?;
        let (head, size) = (u64_at(&b, 8), u64_at(&b, 0x10));
        if u32_at(&b, 0) != MAP_MAGIC || !is_user_ptr(head) || size > MAX_GAME_FLAGS {
            return None;
        }
        let mut out = HashSet::new();
        let mut cur = read_u64(m, head)?;
        for _ in 0..size {
            if cur == head || !is_user_ptr(cur) {
                break;
            }
            let raw = m.read(cur, 0x30, false)?;
            out.insert(clean_flag_name(&read_msvc_string(m, cur + 0x10, Some(&raw[0x10..]))?).to_string());
            cur = u64_at(&raw, 0);
        }
        Some(out)
    };
    read().unwrap_or_default()
}
