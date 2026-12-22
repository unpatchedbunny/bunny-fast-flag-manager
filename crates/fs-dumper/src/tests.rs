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

/// An MSVC unordered_map of N DFInt flags, laid out like the real client
/// (ToFlag 0x30, ToValue 0x20); flag 7 is the BatchThumbnailMinWaitMs probe.
fn fake_client() -> FakeMem {
    let (map, sentinel, nodes, descs, names) =
        (0x2_0000_0000u64, 0x2_1000_0000u64, 0x3_0000_0000u64, 0x4_0000_0000u64, 0x5_0000_0000u64);
    let mut slot = vec![0u8; 0x1000];
    put(&mut slot, 0x100, &map.to_le_bytes());
    let mut m = vec![0u8; 0x100];
    put(&mut m, 0, &0x3F80_0000u64.to_le_bytes());
    put(&mut m, 8, &sentinel.to_le_bytes());
    put(&mut m, 0x10, &N.to_le_bytes());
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
    let decoy_buf = side_map(&mut m, 0x48, decoy, &|i| (format!("TestFlag{i:06}"), 1));
    let versions_buf = side_map(&mut m, 0x88, versions, &|i| (format!("TestFlag000{:02}", i - 1), 3));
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
        put(&mut node_buf, o + 0x30, &(descs + i * 0x100).to_le_bytes());
        let value: i32 = if i == 7 { 15 } else { 1000 + i as i32 };
        let vp = BASE + 0x710_0000 + i * 4;
        put(&mut desc_buf, o + 0x10, &2u32.to_le_bytes());
        put(&mut desc_buf, o + 0x14, &3u32.to_le_bytes());
        put(&mut desc_buf, o + 0x20, &vp.to_le_bytes());
        put(&mut desc_buf, o + 0x28, &value.to_le_bytes());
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
    let mem = fake_client();
    let log = |_: &str, _: Rgb| {};
    let mut ctx = Ctx::new(&mem, BASE, IMAGE, Instant::now() + Duration::from_secs(30), None, &log);
    let hints = Hints { pointer: None, layout: None };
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
    assert_eq!(f.meta["TestFlag000599"], json!(["DFInt", "1599"]));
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
