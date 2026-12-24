use serde_json::{json, Map, Value};

use super::*;

const BASE: u64 = 0x1_4000_0000;
const RDATA: u32 = 0x1000;
const DATA: u32 = 0x10_0000;
const N: usize = 2500;
const RECORD: usize = 32;

struct Rec {
    name: String,
    kind: u32,
    typ: u32,
    value: i32,
}

fn recs() -> Vec<Rec> {
    let mut v: Vec<Rec> = (0..N)
        .map(|i| match i % 3 {
            0 => Rec { name: format!("Int{i}"), kind: 2, typ: 2, value: 1000 + i as i32 },
            1 => Rec { name: format!("Bool{i}"), kind: 1, typ: 0, value: (i % 2) as i32 },
            _ => Rec { name: format!("Text{i}"), kind: 1, typ: 3, value: 0 },
        })
        .collect();
    for p in anchors() {
        let Probe::Int { name, value } = p else { continue };
        v.push(Rec { name, kind: 2, typ: 2, value });
    }
    v
}

fn put(b: &mut [u8], off: usize, bytes: &[u8]) {
    b[off..off + bytes.len()].copy_from_slice(bytes);
}

/// A PE with one record per flag; value `i` is at `.data + i * 4`. `.data` is
/// `extra` bytes longer in memory than in the file.
fn write_exe(dir: &Path, recs: &[Rec], extra: u32) -> std::path::PathBuf {
    write_exe_as(dir, recs, extra, RECORD, [0, 16, 24])
}

/// `at`: where a record of `size` bytes has its name, value and kind.
fn write_exe_as(dir: &Path, recs: &[Rec], extra: u32, size: usize, at: [usize; 3]) -> std::path::PathBuf {
    let mut rdata = vec![0u8; recs.len() * size];
    let mut data = Vec::new();
    for (i, r) in recs.iter().enumerate() {
        let name_at = u64::from(RDATA) + rdata.len() as u64;
        rdata.extend_from_slice(r.name.as_bytes());
        let o = i * size;
        put(&mut rdata, o + at[0], &(BASE + name_at).to_le_bytes());
        put(&mut rdata, o + at[0] + 8, &(r.name.len() as u64).to_le_bytes());
        put(&mut rdata, o + at[1], &(BASE + u64::from(DATA) + i as u64 * 4).to_le_bytes());
        put(&mut rdata, o + at[2], &r.kind.to_le_bytes());
        put(&mut rdata, o + at[2] + 4, &r.typ.to_le_bytes());
        data.extend_from_slice(&r.value.to_le_bytes());
    }
    data.truncate(data.len() - extra as usize);
    let mut f = vec![0u8; HEADER];
    put(&mut f, 0, b"MZ");
    put(&mut f, 0x3C, &0x80u32.to_le_bytes());
    put(&mut f, 0x80, b"PE\0\0");
    put(&mut f, 0x86, &2u16.to_le_bytes());
    put(&mut f, 0x94, &0xF0u16.to_le_bytes());
    put(&mut f, 0x98, &0x20Bu16.to_le_bytes());
    put(&mut f, 0xB0, &BASE.to_le_bytes());
    let mut off = HEADER as u32;
    for (i, (name, va, raw, more)) in
        [(b".rdata", RDATA, &rdata, 0), (b".data\0", DATA, &data, extra)].iter().enumerate()
    {
        let o = 0x188 + i * 40;
        put(&mut f, o, *name);
        for (j, v) in [raw.len() as u32 + more, *va, raw.len() as u32, off].iter().enumerate() {
            put(&mut f, o + 8 + j * 4, &v.to_le_bytes());
        }
        off += raw.len() as u32;
    }
    f.extend(rdata);
    f.extend(data);
    let path = dir.join("RobloxPlayerBeta.exe");
    std::fs::write(&path, f).expect("write");
    path
}

fn read(path: &Path) -> Result<ExeRead, String> {
    read_checked(path, |_| Ok(())).map(|r| r.0)
}

fn read_recs(recs: &[Rec]) -> Result<ExeRead, String> {
    let dir = tempfile::tempdir().expect("tempdir");
    read(&write_exe(dir.path(), recs, 0))
}

fn earlier(shift: i32) -> Value {
    let meta: Map<String, Value> = recs()
        .iter()
        .filter(|r| r.typ == 2)
        .map(|r| (r.name.clone(), json!(["DFInt", (r.value + shift).to_string()])))
        .collect();
    json!({ "meta": meta })
}

#[test]
fn reads_address_prefix_and_built_in_value() {
    let r = read_recs(&recs()).expect("read");
    assert_eq!(r.flags.len(), N + anchors().len());
    assert_eq!(r.flags["Int3"], ExeFlag { rva: u64::from(DATA) + 12, prefix: "DFInt", value: Some("1003".into()) });
    assert_eq!(r.flags["Bool1"].value.as_deref(), Some("True"));
    assert_eq!(r.flags["Bool4"].value.as_deref(), Some("False"));
    assert_eq!((r.flags["Text2"].prefix, r.flags["Text2"].value.as_deref()), ("FString", None));
}

#[test]
fn a_value_past_the_file_part_of_data_is_zero() {
    let dir = tempfile::tempdir().expect("tempdir");
    let r = read(&write_exe(dir.path(), &recs(), 4)).expect("read");
    assert_eq!(r.flags["UGCValidateLipsLowerBoundU"].value.as_deref(), Some("0"));
}

#[test]
fn works_out_records_arranged_differently() {
    let want = read_recs(&recs()).expect("read").flags;
    let dir = tempfile::tempdir().expect("tempdir");
    for (size, at) in [(32, [8, 0, 24]), (48, [0, 32, 16]), (40, [0, 24, 32])] {
        let path = write_exe_as(dir.path(), &recs(), 0, size, at);
        let (r, _) = read_checked(&path, |r| r.vouch(Some(&earlier(0)), &[])).expect("read");
        assert_eq!(r.flags, want, "{size} {at:?}");
        assert!(read_checked(&path, |r| r.vouch(Some(&earlier(1)), &[])).is_err());
    }
}

#[test]
fn a_changed_format_is_refused() {
    assert!(read_recs(&recs()[..500]).is_err(), "too few flags");
    let mut new_code = recs();
    new_code.iter_mut().filter(|r| r.typ == 3).take(200).for_each(|r| r.typ = 9);
    assert!(read_recs(&new_code).is_err(), "unknown types");
    let dir = tempfile::tempdir().expect("tempdir");
    let junk = dir.path().join("junk.exe");
    for body in [&b""[..], b"MZ", &[0xFF; 5000]] {
        std::fs::write(&junk, body).expect("write");
        assert!(read(&junk).is_err());
    }
}

#[test]
fn a_name_with_two_addresses_is_dropped() {
    let mut r = recs();
    r.push(Rec { name: "Int3".into(), kind: 2, typ: 2, value: 5 });
    assert!(!read_recs(&r).expect("read").flags.contains_key("Int3"));
}

#[test]
fn names_are_checked_against_another_source() {
    let r = read_recs(&recs()).expect("read");
    assert!(r.vouch(Some(&earlier(0)), &[]).is_ok());
    assert!(r.vouch(Some(&earlier(1)), &anchors()).is_err(), "a failed check isn't saved by the anchors");
    assert!(r.vouch(None, &anchors()).is_ok());
    assert!(r.vouch(None, &[]).is_err(), "nothing to check against");
}

#[test]
fn fills_built_in_values_only_where_both_reads_agree() {
    let r = read_recs(&recs()).expect("read");
    let mut live: Map<String, Value> = r.flags.iter().map(|(n, f)| (n.clone(), json!(f.rva))).collect();
    live["Int0"] = json!(1);
    let fresh = json!({
        "Int0": ["DFInt", null], "Int3": ["DFInt", null], "Int6": ["DFInt", "7"],
        "Int9": ["FInt", null], "Text2": ["FString", null],
    });
    assert_eq!(r.compare(&live), Ok((live.len(), 1)));

    let mut meta = fresh.as_object().cloned().expect("object");
    assert_eq!(r.fill(&live, &mut meta, true), 1);
    assert_eq!((&meta["Int3"], &meta["Int6"]), (&json!(["DFInt", "1003"]), &json!(["DFInt", "7"])));
    assert_eq!(r.fill(&live, &mut meta, false), 1);
    assert_eq!(meta["Int6"], json!(["DFInt", "1006"]));
    for n in ["Int0", "Int9", "Text2"] {
        assert!(meta[n][1].is_null(), "{n}");
    }

    live.values_mut().for_each(|v| *v = json!(1));
    assert!(r.compare(&live).is_err());
}

/// `ROBLOX_EXE=<RobloxPlayerBeta.exe> cargo test -p fs-dumper --release real_ -- --ignored`
#[test]
#[ignore = "needs a real Roblox"]
fn real_exe_shape_is_worked_out() {
    let path = std::env::var("ROBLOX_EXE").expect("ROBLOX_EXE");
    let (base, rdata, data) = load_sections(Path::new(&path)).expect("sections");
    let found = shapes(base, &rdata, &data);
    println!("{found:?}");
    assert!(found.contains(&USUAL));
}
