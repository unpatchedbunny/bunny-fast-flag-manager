//! `same_value <local_offsets.json>`: open the running Roblox for writes and
//! write a few flags of each kind back with the value they already hold, then
//! read them again. Changes nothing in the game; shows the write path works.

use fs_core::live::Write;
use fs_core::names::{infer_type_from_name, FlagType};
use fs_live::Session;

fn main() {
    let path = std::env::args().nth(1).expect("usage: same_value <local_offsets.json>");
    let dump: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).expect("read")).expect("json");
    let pid = fs_win::find_pids(fs_dumper::PLAYER_EXE).into_iter().next().expect("Roblox is not running");
    let t0 = std::time::Instant::now();
    let s = Session::attach(pid, &dump).expect("attach");
    println!(
        "PID {pid} {}: {} slots, {} string-backed, {:.2}s",
        s.build(),
        s.len(),
        s.text_count(),
        t0.elapsed().as_secs_f64()
    );

    let mut names: Vec<(String, String, bool)> = Vec::new();
    for (name, m) in dump["meta"].as_object().expect("meta") {
        names.push((name.clone(), m[0].as_str().unwrap_or("").to_string(), false));
    }
    for (name, p) in dump["string_flags"].as_object().expect("string_flags") {
        names.push((name.clone(), p.as_str().unwrap_or("").to_string(), true));
    }
    names.sort();
    let mut tried: std::collections::HashMap<(String, bool), usize> = Default::default();
    for (name, prefix, text) in names {
        let Some(ty) = infer_type_from_name(&format!("{prefix}X")) else { continue };
        let n = tried.entry((prefix.clone(), text)).or_default();
        if prefix.ends_with("Log") || *n >= 2 {
            continue;
        }
        let Some(before) = s.read(&name, ty) else {
            println!("{prefix}{name}: unreadable");
            continue;
        };
        if (ty == FlagType::String || text) && before.len() > 15 {
            continue;
        }
        *n += 1;
        let res = s.write(&name, ty, &before);
        let after = s.read(&name, ty);
        println!(
            "{prefix}{name} [{}] {before:?} -> {res:?} -> {after:?} {}",
            if text { "text" } else { "image" },
            if res == Write::Done && after.as_deref() == Some(before.as_str()) { "OK" } else { "" }
        );
    }
}
