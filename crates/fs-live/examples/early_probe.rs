//! Start a Roblox exe suspended, check the saved read fits it and run a
//! no-op early write (every value = its built-in value), then kill it before
//! it runs. Usage: early_probe <RobloxPlayerBeta.exe> <local_offsets.json>

use fs_core::live::{early_builtin, EarlyEntry};
use fs_live::early;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let exe = std::path::Path::new(&a[1]);
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&a[2]).unwrap()).unwrap();
    let plan: Vec<EarlyEntry> = saved["meta"]
        .as_object()
        .unwrap()
        .iter()
        .filter_map(|(n, m)| {
            let (_, builtin) = early_builtin(m)?;
            let rva = saved["flags"].get(n)?.as_u64()? as usize;
            Some(EarlyEntry { name: n.clone(), rva, data: builtin.clone(), builtin })
        })
        .take(200)
        .collect();
    let child = fs_win::spawn(exe, &format!("\"{}\" -app", exe.display()), exe.parent().unwrap(), true).unwrap();
    let p = child.process();
    let base = p.image_base();
    println!("pid {} suspended, image base {:x?}", child.pid(), base);
    if let Some(base) = base {
        println!(
            "check sample {} ints, offsets fit: {}",
            early::check_sample(&saved).len(),
            early::offsets_fit(p, base, &saved)
        );
        match early::prewrite(p, base, &saved, plan) {
            early::Prewrite::Done { kept, written, odd } => {
                println!("plan ok: {} slots hold built-ins, {odd} odd, {written} written", kept.len())
            }
            early::Prewrite::NoFit => println!("no fit"),
        }
    }
    p.kill().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    println!("killed before resume, alive now: {}", p.alive());
}
