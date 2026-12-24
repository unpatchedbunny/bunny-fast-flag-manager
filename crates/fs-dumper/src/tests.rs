use std::time::{Duration, Instant};

use super::*;
use crate::scan::{find_flag_map, Ctx, Hints};

struct FakeMem(Vec<(u64, Vec<u8>)>);

impl Mem for FakeMem {
    fn read(&self, addr: u64, len: usize, partial: bool) -> Option<Vec<u8>> {
        let (start, bytes) = self.0.iter().find(|(s, b)| addr >= *s && addr < s + b.len() as u64)?;
        let off = (addr - start) as usize;
        let avail = bytes.len() - off;
        if !partial && len > avail {
            return None;
        }
        Some(bytes[off..off + len.min(avail)].to_vec())
    }
}

const BASE: u64 = 0x1_4000_0000;
const IMAGE: u64 = 0x800_0000;
const N: u64 = 600;

fn put(buf: &mut [u8], off: usize, bytes: &[u8]) {
    buf[off..off + bytes.len()].copy_from_slice(bytes);
}

/// Where things are in the client; the default is what current builds have.
#[derive(Clone, Copy)]
struct At {
    map: u64,
    to_flag: usize,
    to_value: usize,
    kind: usize,
    default: usize,
}

const TODAY: At = At { map: 0, to_flag: 0x30, to_value: 0x20, kind: 0x10, default: 0x28 };

const KINDS: [(u32, &str); 3] = [(2, "DFInt"), (1, "FInt"), (4, "SFInt")];

/// An MSVC unordered_map of N int flags; flag 7 is the BatchThumbnailMinWaitMs probe.
fn fake_client(at: At) -> FakeMem {
    let (map, sentinel, nodes, descs, names) =
        (0x2_0000_0000u64, 0x2_1000_0000u64, 0x3_0000_0000u64, 0x4_0000_0000u64, 0x5_0000_0000u64);
    let mut slot = vec![0u8; 0x1000];
    put(&mut slot, 0x100, &map.to_le_bytes());
    let mut m = vec![0u8; 0x100];
    put(&mut m, at.map as usize, &0x3F80_0000u64.to_le_bytes());
    put(&mut m, at.map as usize + 8, &sentinel.to_le_bytes());
    put(&mut m, at.map as usize + 0x10, &N.to_le_bytes());
    // Two more maps behind it: one of plain counts, then the numbered flags
    // (TestFlag00041 -> 3 makes TestFlag000413).
    let (decoy, versions) = (0x6_0000_0000u64, 0x7_0000_0000u64);
    let side_map = |m: &mut [u8], off: usize, at: u64, name: &dyn Fn(u64) -> (String, u32)| {
        put(m, off, &0x3F80_0000u64.to_le_bytes());
        put(m, off + 8, &at.to_le_bytes());
        put(m, off + 0x10, &60u64.to_le_bytes());
        let mut b = vec![0u8; 61 * 0x40];
        for i in 0..=60u64 {
            let o = (i * 0x40) as usize;
            put(&mut b, o, &(if i == 60 { at } else { at + (i + 1) * 0x40 }).to_le_bytes());
            if i > 0 {
                let (n, v) = name(i);
                put(&mut b, o + 0x10, n.as_bytes());
                put(&mut b, o + 0x20, &(n.len() as u64).to_le_bytes());
                put(&mut b, o + 0x28, &15u64.to_le_bytes());
                put(&mut b, o + 0x30, &v.to_le_bytes());
            }
        }
        b
    };
    let decoy_buf = side_map(&mut m, at.map as usize + 0x48, decoy, &|i| (format!("TestFlag{i:06}"), 1));
    let versions_buf = side_map(&mut m, at.map as usize + 0x88, versions, &|i| (format!("TestFlag000{:02}", i - 1), 3));
    let mut head = vec![0u8; 0x40];
    put(&mut head, 0, &nodes.to_le_bytes());

    let (mut node_buf, mut desc_buf) = (vec![0u8; (N * 0x100) as usize], vec![0u8; (N * 0x100) as usize]);
    let mut name_buf = vec![0u8; 0x100];
    let mut values = vec![0u8; 0x1000];
    for i in 0..N {
        let (o, node) = ((i * 0x100) as usize, nodes + i * 0x100);
        let next = if i + 1 == N { sentinel } else { node + 0x100 };
        put(&mut node_buf, o, &next.to_le_bytes());
        if i == 7 {
            let name = b"BatchThumbnailMinWaitMs";
            put(&mut name_buf, 0, name);
            put(&mut node_buf, o + 0x10, &names.to_le_bytes());
            put(&mut node_buf, o + 0x20, &(name.len() as u64).to_le_bytes());
            put(&mut node_buf, o + 0x28, &31u64.to_le_bytes());
        } else {
            let name = format!("TestFlag{i:06}");
            put(&mut node_buf, o + 0x10, name.as_bytes());
            put(&mut node_buf, o + 0x20, &(name.len() as u64).to_le_bytes());
            put(&mut node_buf, o + 0x28, &15u64.to_le_bytes());
        }
        put(&mut node_buf, o + at.to_flag, &(descs + i * 0x100).to_le_bytes());
        let value: i32 = if i == 7 { 15 } else { 1000 + i as i32 };
        let vp = BASE + 0x710_0000 + i * 4;
        put(&mut desc_buf, o + at.kind, &KINDS[(i % 3) as usize].0.to_le_bytes());
        put(&mut desc_buf, o + at.kind + 4, &3u32.to_le_bytes());
        put(&mut desc_buf, o + at.to_value, &vp.to_le_bytes());
        put(&mut desc_buf, o + at.default, &value.to_le_bytes());
        put(&mut values, (i * 4) as usize, &value.to_le_bytes());
    }
    FakeMem(vec![
        (BASE + 0x700_0000, slot),
        (BASE + 0x710_0000, values),
        (map, m),
        (sentinel, head),
        (nodes, node_buf),
        (descs, desc_buf),
        (names, name_buf),
        (decoy, decoy_buf),
        (versions, versions_buf),
    ])
}

fn scan(probes: &[Probe]) -> scan::Found {
    scan_at(TODAY, probes, Hints::default())
}

fn scan_at(at: At, probes: &[Probe], hints: Hints) -> scan::Found {
    let mem = fake_client(at);
    let log = |_: &str, _: Rgb| {};
    let mut ctx = Ctx::new(&mem, BASE, IMAGE, Instant::now() + Duration::from_secs(30), None, &log);
    find_flag_map(&mut ctx, probes, &hints).ok().flatten().expect("map found")
}

#[test]
fn finds_the_map_from_a_probe() {
    let f = scan(&builtin_probes());
    assert_eq!((f.pointer, f.to_flag, f.to_value), (0x700_0100, 0x30, 0x20));
    assert_eq!(f.flags.len(), N as usize);
    assert_eq!(f.flags["TestFlag000003"], json!(0x710_0000 + 12));
    assert_eq!(f.meta["TestFlag000003"], json!(["DFInt", "1003"]));
    assert_eq!(f.probes_matched, vec!["BatchThumbnailMinWaitMs"]);
    assert_eq!(f.layout_from, "probes");
}

#[test]
fn reads_the_current_number_of_numbered_flags() {
    let f = scan(&builtin_probes());
    let hits = f.versions.iter().filter(|(k, v)| f.flags.contains_key(&format!("{k}{v}"))).count();
    assert_eq!(f.versions["TestFlag00041"], json!(3));
    assert_eq!((hits, f.versions.len()), (60, 60));
}

#[test]
fn finds_the_layout_from_compiled_defaults_without_probes() {
    let f = scan(&[]);
    assert_eq!((f.to_flag, f.to_value), (0x30, 0x20));
    assert_eq!(f.layout_from, "compiled defaults");
    assert_eq!(f.meta["TestFlag000599"], json!(["SFInt", "1599"]));
}

/// What the exe says about every flag.
fn from_exe() -> scan::Known {
    (0..N)
        .filter(|i| *i != 7)
        .map(|i| (format!("TestFlag{i:06}"), (0x710_0000 + i * 4, KINDS[(i % 3) as usize].1)))
        .collect()
}

#[test]
fn follows_a_build_that_moved_everything() {
    let moved = At { map: 0x18, to_flag: 0x48, to_value: 0x38, kind: 0x20, default: 0x4C };
    let nearer = At { default: 0x40, ..moved };
    for (at, hints, way) in [
        (moved, Hints { known: from_exe(), ..Hints::default() }, "exe"),
        (moved, Hints { known: from_exe(), pointer: Some(0x700_0000), layout: Some((0x30, 0x20)) }, "exe"),
        (moved, Hints::default(), "probes"),
        (nearer, Hints::default(), "compiled defaults"),
    ] {
        let probes = if way == "probes" { builtin_probes() } else { Vec::new() };
        let f = scan_at(at, &probes, hints);
        assert_eq!((f.pointer, f.map_off, f.to_flag, f.to_value), (0x700_0100, 0x18, 0x48, 0x38), "{way}");
        assert_eq!((f.layout_from, f.kind_off, f.game_off), (way, Some(0x20), None));
        assert_eq!(f.meta["TestFlag000004"], json!(["FInt", "1004"]));
        assert_eq!(f.flags["TestFlag000004"], json!(0x710_0000 + 16));
    }
}

#[test]
fn a_kind_the_exe_contradicts_is_not_used() {
    let mut known = from_exe();
    known.values_mut().for_each(|v| v.1 = "FFlag");
    let f = scan_at(TODAY, &[], Hints { known, ..Hints::default() });
    assert_eq!((f.flags.len(), f.meta.len(), f.kind_off), (N as usize, 0, None));
}

#[test]
fn probes_file_overrides_the_built_in_list() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("probes.json");
    std::fs::write(&path, r#"{"probes":[{"name":"DFIntFoo","value":5},{"name":"Bad","value":true},{"name":"Speed","type":"float","value":"1.5"}]}"#)
        .expect("write");
    let (p, src) = load_probes(&path, &|_, _| {});
    assert_eq!(src, "probes.json");
    assert_eq!(p, vec![Probe::int("Foo", 5), Probe::Float { name: "Speed".into(), value: 1.5 }]);
}

/// Every way to the layout, on its own, in the running client. Writes nothing.
#[test]
#[ignore = "needs a running Roblox"]
fn real_client_every_way_agrees() {
    let pid = fs_win::find_pids(PLAYER_EXE).into_iter().next().expect("Roblox is not running");
    let module = fs_win::module(pid, PLAYER_EXE).expect("module");
    let mem = LiveMem::new(fs_win::Process::open(pid, fs_win::Access::Read).expect("open"));
    let exe = exe::read_checked(&module.path, |r| r.vouch(None, &exe::anchors())).expect("exe").0;
    let log = |_: &str, _: Rgb| {};
    let mut all = Vec::new();
    for (way, probes, known) in [
        ("exe", Vec::new(), exe.known()),
        ("probes", builtin_probes(), scan::Known::new()),
        ("compiled defaults", Vec::new(), scan::Known::new()),
    ] {
        let t0 = Instant::now();
        let end = t0 + Duration::from_secs(30);
        let mut ctx = Ctx::new(&mem, module.base as u64, module.size as u64, end, None, &log);
        let f = find_flag_map(&mut ctx, &probes, &Hints { known, ..Hints::default() }).ok().flatten().expect(way);
        println!("{way}: {} flags in {:.2?}", f.flags.len(), t0.elapsed());
        assert_eq!(f.layout_from, way);
        all.push((f.pointer, f.to_flag, f.to_value, f.kind_off, f.game_off, f.flags.len()));
    }
    assert!(all.windows(2).all(|w| w[0] == w[1]), "{all:x?}");
}
