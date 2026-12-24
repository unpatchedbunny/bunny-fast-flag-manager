//! `sched_probe <local_offsets.json>`: find the running Roblox's frame limiter
//! and the flags its current game sets. Writes nothing.

use std::time::Instant;

use fs_live::Session;

fn main() {
    let path = std::env::args().nth(1).expect("usage: sched_probe <local_offsets.json>");
    let dump: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).expect("read")).expect("json");
    let pid = fs_win::find_pids(fs_dumper::PLAYER_EXE).into_iter().next().expect("Roblox is not running");
    let s = Session::attach(pid, &dump).expect("attach");
    println!("built-in numbers still held: {:?}", s.builtin_share(&dump));
    for _ in 0..2 {
        let t0 = Instant::now();
        let d = s.frame_delay();
        println!("frame time {d:?} ({:.1} FPS) in {:.2?}", d.map_or(0.0, |d| 1.0 / d), t0.elapsed());
    }
    let t0 = Instant::now();
    let [known, shape] = s.sched_probe();
    println!("known layout {known:x?}\nby shape     {shape:x?}\nsame: {} in {:.2?}", known == shape, t0.elapsed());
    let mut game: Vec<String> = s.game_flags().into_iter().collect();
    game.sort();
    println!("{} flags set by the current game: {:?}", game.len(), &game[..game.len().min(20)]);
}
