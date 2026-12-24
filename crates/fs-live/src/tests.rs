use std::sync::Arc;

use fs_core::live::Write;
use fs_core::names::FlagType;
use fs_dumper::{u64_at, Mem};
use fs_win::Region;
use parking_lot::Mutex;
use serde_json::json;

use crate::{Session, Target};

const BASE: u64 = 0x1_4000_0000;

#[derive(Clone)]
struct Fake(Arc<Mutex<Vec<u8>>>);

impl Mem for Fake {
    fn read(&self, addr: u64, len: usize, partial: bool) -> Option<Vec<u8>> {
        let off = addr.checked_sub(BASE)? as usize;
        let m = self.0.lock();
        let end = if partial { (off + len).min(m.len()) } else { off + len };
        m.get(off..end).filter(|b| !b.is_empty()).map(<[u8]>::to_vec)
    }
}

impl Target for Fake {
    fn mem(&self) -> &dyn Mem {
        self
    }
    fn write(&self, addr: u64, data: &[u8]) -> Result<(), String> {
        let off = (addr - BASE) as usize;
        self.0.lock().get_mut(off..off + data.len()).ok_or("out of range")?.copy_from_slice(data);
        Ok(())
    }
    fn region(&self, _addr: u64) -> Option<Region> {
        None
    }
}

fn session() -> (Session, Fake) {
    let mut mem = vec![0u8; 0x200];
    mem[0x120..0x128].copy_from_slice(&15u64.to_le_bytes());
    let fake = Fake(Arc::new(Mutex::new(mem)));
    let dump = json!({
        "build": "version-test",
        "flags": {"Fps": 0x100, "On": 0x104, "Text": 0x108},
        "meta": {"Fps": ["DFInt", "60"], "On": ["FFlag", "false"], "Text": ["FString", ""]},
    });
    (Session::new(Box::new(fake.clone()), 1, BASE, 0x200, "version-test".into(), &dump), fake)
}

#[test]
fn writes_and_reads_back_each_type() {
    let (s, _) = session();
    assert_eq!(s.write("DFIntFps", FlagType::Int, "240"), Write::Done);
    assert_eq!(s.read("Fps", FlagType::Int).as_deref(), Some("240"));
    assert_eq!(s.write("FFlagOn", FlagType::Bool, "True"), Write::Done);
    assert_eq!(s.read("On", FlagType::Bool).as_deref(), Some("true"));
    assert_eq!(s.write("FStringText", FlagType::String, "hello"), Write::Done);
    assert_eq!(s.read("Text", FlagType::String).as_deref(), Some("hello"));
    assert_eq!(s.write("Missing", FlagType::Int, "1"), Write::NoAddress);
}

#[test]
fn refuses_writes_that_could_spill_or_tear() {
    let (s, fake) = session();
    assert!(matches!(s.write("FFlagOn", FlagType::String, "abc"), Write::JsonOnly(_)));
    assert!(matches!(s.write("FFlagOn", FlagType::Int, "5"), Write::JsonOnly(_)));
    assert!(matches!(s.write("FStringText", FlagType::String, "far too long for inline"), Write::JsonOnly(_)));
    fake.0.lock()[0x120..0x128].copy_from_slice(&31u64.to_le_bytes());
    assert!(matches!(s.write("FStringText", FlagType::String, "hi"), Write::JsonOnly(_)));
    assert_eq!(fake.0.lock()[0x104], 0);
}

mod early_write {
    use std::collections::HashMap;
    use std::time::Duration;

    use parking_lot::Mutex;
    use serde_json::json;

    use crate::early::*;

    struct Fake(Mutex<HashMap<usize, u8>>);

    impl Paused for Fake {
        fn read(&self, addr: usize, n: usize) -> Option<Vec<u8>> {
            let m = self.0.lock();
            (0..n).map(|i| m.get(&(addr + i)).copied()).collect()
        }
        fn write(&self, addr: usize, data: &[u8]) -> bool {
            let mut m = self.0.lock();
            for (i, b) in data.iter().enumerate() {
                m.insert(addr + i, *b);
            }
            true
        }
        fn alive(&self) -> bool {
            true
        }
    }

    #[test]
    fn writes_only_when_the_offsets_fit() {
        let base = 0x1000;
        let saved = json!({
            "flags": {"Big": 0x10, "Shadows": 0x20, "Moved": 0x30},
            "meta": {"Big": ["FInt", "500"], "Shadows": ["FFlag", "true"], "Moved": ["DFInt", "1"]}
        });
        let mem = Fake(Mutex::new(HashMap::new()));
        mem.write(base + 0x10, &500i32.to_le_bytes());
        mem.write(base + 0x20, &[1]);
        mem.write(base + 0x30, &9i32.to_le_bytes());
        let plan = vec![
            Entry { name: "Shadows".into(), rva: 0x20, data: vec![0], builtin: vec![1] },
            Entry {
                name: "Moved".into(),
                rva: 0x30,
                data: 1i32.to_le_bytes().to_vec(),
                builtin: 1i32.to_le_bytes().to_vec(),
            },
        ];
        assert_eq!(prewrite(&mem, base + 4, &saved, plan.clone()), Prewrite::NoFit);
        let Prewrite::Done { kept, written, odd } = prewrite(&mem, base, &saved, plan) else { panic!() };
        assert_eq!((kept.len(), written, odd), (1, 1, 1));
        assert_eq!(mem.read(base + 0x20, 1), Some(vec![0]));

        mem.write(base + 0x20, &[1]);
        let end = guard(&mem, base, &kept, &[], Duration::from_millis(200), Duration::from_millis(50));
        assert!(end.seen_at.is_some() && end.rewritten == 1);
        assert_eq!(mem.read(base + 0x20, 1), Some(vec![0]));
    }
}

#[test]
fn lock_sets_the_kind_byte_of_real_descriptors_only() {
    let (_, fake) = session();
    let fps = BASE + 0x100;
    {
        let mut m = fake.0.lock();
        // A DF Int descriptor at 0x140: kind/type at +0x10, value pointer at +0x30 (ToValue) ...
        m[0x150..0x158].copy_from_slice(&[2, 0, 0, 0, 3, 0, 0, 0]);
        m[0x170..0x178].copy_from_slice(&fps.to_le_bytes());
        // ... and a stray copy of the same pointer that is no descriptor.
        m[0x1A8..0x1B0].copy_from_slice(&fps.to_le_bytes());
    }
    let heap = Region { base: BASE as usize, size: 0x10000, state: Region::MEM_COMMIT, protect: 0x04, kind: 0x2_0000 };
    let s = Session::new(
        Box::new(Heap(fake.clone(), heap)),
        1,
        BASE,
        0x200,
        "version-test".into(),
        &json!({
            "build": "version-test", "flags": {"Fps": 0x100}, "meta": {"Fps": ["DFInt", "60"]}, "to_value": 0x30
        }),
    );
    drop(s.slot("Fps"));
    let r = s.lock_flags(&["DFIntFps".into()], &|| true);
    assert_eq!((r.total, r.new, r.found), (1, 1, 2));
    assert_eq!(fake.0.lock()[0x150], 1);
    assert_eq!(fake.0.lock()[0x188], 0, "the stray pointer is no descriptor: untouched");
    fake.0.lock()[0x150] = 2;
    assert_eq!(s.relock(), 1);
    assert!(s.lock_flags(&["DFIntFps".into()], &|| true).cached);
}

#[derive(Clone)]
struct Heap(Fake, Region);

impl Target for Heap {
    fn mem(&self) -> &dyn Mem {
        &self.0
    }
    fn write(&self, addr: u64, data: &[u8]) -> Result<(), String> {
        self.0.write(addr, data)
    }
    fn region(&self, addr: u64) -> Option<Region> {
        let r = self.1;
        (addr < (r.base + r.size) as u64).then(|| Region { base: r.base.max(addr as usize), ..r })
    }
}

/// An image with two globals: a look-alike whose job has no name, and a
/// scheduler laid out by the given offsets.
fn scheduler_session(delay: usize, jobs: usize, name: usize) -> (Session, Fake) {
    let fake = Fake(Arc::new(Mutex::new(vec![0u8; 0x3000])));
    let put = |at: usize, v: u64| fake.0.lock()[at..at + 8].copy_from_slice(&v.to_le_bytes());
    let heap = BASE + 0x2000;
    fake.0.lock()[..2].copy_from_slice(b"MZ");
    put(0x3C, 0x80);
    fake.0.lock()[0x80..0x84].copy_from_slice(b"PE\0\0");
    put(0x86, 1);
    put(0x98 + 8, 0x1000 << 32 | 0x100);
    put(0x98 + 32, 0x8000_0000 << 32);
    for (global, obj, job) in [(0x1008, 0x000, 0x800), (0x1010, 0x400, 0x900)] {
        put(global, heap + obj);
        let obj = 0x2000 + obj as usize;
        put(obj + 0x08, 0.05f64.to_bits());
        put(obj + 0x10, 0.0113f64.to_bits());
        put(obj + delay, (1.0f64 / 60.0).to_bits());
        put(obj + jobs, heap + job + 0xC0);
        put(obj + jobs + 8, heap + job + 0xD0);
        put(obj + jobs + 16, heap + job + 0xD0);
        let at = 0x2000 + job as usize;
        put(at + 0xC0, heap + job);
        put(at, BASE + 0x1000);
        put(at + 8, heap + job);
        put(at + name + 0x18, 15);
    }
    fake.0.lock()[0x2900 + name..0x2906 + name].copy_from_slice(b"Render");
    put(0x2910 + name, 6);
    (Session::new(Box::new(fake.clone()), 1, BASE, 0x2000, "version-test".into(), &json!({})), fake)
}

#[test]
fn finds_the_frame_limiter_and_sets_only_it() {
    // Today's layout, then ones a later build could have.
    for (delay, jobs, name) in [(0xB0, 0xC8, 0x18), (0xC0, 0xD8, 0x18), (0xB8, 0x90, 0x28)] {
        let (s, fake) = scheduler_session(delay, jobs, name);
        assert_eq!(s.frame_delay(), Some(1.0 / 60.0), "{delay:x} {jobs:x}");
        assert!(s.set_frame_delay(1.0 / 240.0));
        assert_eq!(s.frame_delay(), Some(1.0 / 240.0));
        assert_eq!(u64_at(&fake.0.lock(), 0x2000 + delay), (1.0f64 / 60.0).to_bits(), "the look-alike is untouched");
        assert!(!s.set_frame_delay(0.0));
        assert!(s.set_frame_delay(0.1));
        fake.0.lock()[0x2910 + name] = 0;
        assert!(!s.set_frame_delay(1.0 / 60.0), "no longer looks like it: not written");
        fake.0.lock()[0x2910 + name] = 6;
        assert_eq!(s.frame_delay(), Some(0.1), "does again");
    }
}

#[test]
fn leaves_an_unclear_frame_limiter_alone() {
    let (s, fake) = scheduler_session(0xB8, 0x90, 0x18);
    fake.0.lock()[0x2480..0x2488].copy_from_slice(&(1.0f64 / 144.0).to_le_bytes());
    assert_eq!(s.frame_delay(), None, "two values could be the frame time");
    assert!(!s.set_frame_delay(1.0 / 240.0));
    let (s, _) = scheduler_session(0x120, 0x90, 0x18);
    assert_eq!(s.frame_delay(), None, "the only one, but far from the jobs");
}

#[test]
fn reads_the_flags_the_current_game_sets() {
    let fake = Fake(Arc::new(Mutex::new(vec![0u8; 0x800])));
    let put = |at: usize, v: u64| fake.0.lock()[at..at + 8].copy_from_slice(&v.to_le_bytes());
    put(0x10, BASE + 0x100);
    put(0x1A8, 0x3F80_0000);
    put(0x1B0, BASE + 0x300);
    put(0x1B8, 1);
    put(0x300, BASE + 0x400);
    put(0x400, BASE + 0x300);
    fake.0.lock()[0x410..0x417].copy_from_slice(b"Shadows");
    put(0x420, 7);
    put(0x428, 15);
    let s = Session::new(Box::new(fake.clone()), 1, BASE, 0x800, "version-test".into(), &json!({"pointer": 0x10}));
    assert_eq!(s.game_flags(), ["Shadows".to_string()].into());
    put(0x1A8, 0);
    assert!(s.game_flags().is_empty(), "not a map: nothing");
}

#[test]
fn an_unknown_place_of_the_kind_is_never_locked() {
    let (_, fake) = session();
    let heap = Region { base: BASE as usize, size: 0x10000, state: Region::MEM_COMMIT, protect: 0x04, kind: 0x2_0000 };
    fake.0.lock()[0x158..0x160].copy_from_slice(&[2, 0, 0, 0, 3, 0, 0, 0]);
    fake.0.lock()[0x170..0x178].copy_from_slice(&(BASE + 0x100).to_le_bytes());
    for (kind, new, byte) in [(json!(null), 0, 2), (json!(0x18), 1, 1)] {
        let dump = json!({"flags": {"Fps": 0x100}, "to_value": 0x30, "kind_off": kind});
        let s = Session::new(Box::new(Heap(fake.clone(), heap)), 1, BASE, 0x200, "version-test".into(), &dump);
        assert_eq!(s.lock_flags(&["DFIntFps".into()], &|| true).new, new);
        assert_eq!(fake.0.lock()[0x158], byte);
    }
}

#[test]
fn tells_how_many_built_in_numbers_a_client_holds() {
    let fake = Fake(Arc::new(Mutex::new(vec![0u8; 0x1000])));
    let (mut flags, mut meta) = (serde_json::Map::new(), serde_json::Map::new());
    for i in 0..100usize {
        flags.insert(format!("N{i}"), json!(i * 4));
        meta.insert(format!("N{i}"), json!(["DFInt", (i + 10).to_string()]));
        let v = if i % 4 == 0 { 7 } else { i as i32 + 10 };
        fake.0.lock()[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    let dump = json!({"flags": flags, "meta": meta});
    let s = Session::new(Box::new(fake), 1, BASE, 0x1000, "version-test".into(), &dump);
    assert_eq!(s.builtin_share(&dump), Some(0.75));
    assert_eq!(s.builtin_share(&json!({"flags": {}, "meta": {}})), None);
}
