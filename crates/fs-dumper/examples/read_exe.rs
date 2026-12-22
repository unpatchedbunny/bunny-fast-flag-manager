//! cargo run -p fs-dumper --example read_exe --release -- <data folder> <RobloxPlayerBeta.exe>
//! Reads the exe's flags and, when the data folder holds a read of the same
//! build, compares the two. Changes nothing.
use std::path::Path;
use std::sync::Arc;

use fs_core::build::build_of;
use fs_core::console::Console;
use fs_dumper::Dumper;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() != 3 {
        eprintln!("usage: read_exe <data folder> <RobloxPlayerBeta.exe>");
        std::process::exit(2);
    }
    let console = Arc::new(Console::new(None));
    let dumper = Dumper::new(&a[1], console.clone());
    let exe = Path::new(&a[2]);
    let build = build_of(exe).unwrap_or_else(|| "unknown".into());
    let read = dumper.read_exe(exe, &build);
    for line in console.recent(20) {
        println!("{line}");
    }
    let Some(read) = read else { std::process::exit(1) };
    let Some(live) = dumper.saved_for_build(&build) else { return println!("no saved read of {build} to compare") };
    let (mut common, mut rva, mut prefix, mut values, mut same) = (0, 0, 0, 0, 0);
    for (name, at) in read["flags"].as_object().into_iter().flatten() {
        let Some(l) = live["flags"].get(name) else { continue };
        let (e, m) = (&read["meta"][name], &live["meta"][name]);
        common += 1;
        rva += usize::from(l == at);
        prefix += usize::from(e[0] == m[0]);
        if !e[1].is_null() && !m[1].is_null() {
            values += 1;
            same += usize::from(e[1] == m[1]);
        }
    }
    println!("same build: {common} flags in both; address {rva}, prefix {prefix}, built-in value {same}/{values}");
}
