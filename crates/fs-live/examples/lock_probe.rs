//! `lock_probe <local_offsets.json>`: attach to the running Roblox read-only
//! and report what locking would do for its compiled DF flags, and the
//! string-backed flags it registered after the read. Writes nothing.

use fs_live::Session;

fn main() {
    let path = std::env::args().nth(1).expect("usage: lock_probe <local_offsets.json>");
    let dump: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).expect("read")).expect("json");
    let pid = fs_win::find_pids(fs_dumper::PLAYER_EXE).into_iter().next().expect("Roblox is not running");
    let s = Session::attach(pid, &dump).expect("attach");
    let mut names: Vec<String> = dump["meta"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, m)| {
            m[0].as_str().is_some_and(|p| p.starts_with("DF") && (p.ends_with("Int") || p.ends_with("Flag")))
        })
        .map(|(n, m)| format!("{}{n}", m[0].as_str().unwrap()))
        .collect();
    names.sort();
    let names: Vec<String> = names.into_iter().step_by(40).take(100).collect();
    let r = s.lock_probe(&names, &|| true);
    println!(
        "PID {pid}: {} targets, {} descriptor pointers seen, {} would be set, {} already fixed, {:.1}s, aborted {:?}",
        r.total,
        r.found,
        r.new,
        r.already,
        r.elapsed.as_secs_f64(),
        r.aborted
    );
    println!("{} string-backed slots, {} not in the saved read", s.text_count(), s.take_late().len());
}
