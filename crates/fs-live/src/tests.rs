use std::sync::Arc;

use fs_core::live::Write;
use fs_core::names::FlagType;
use fs_dumper::Mem;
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
