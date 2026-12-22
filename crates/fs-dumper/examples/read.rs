//! cargo run -p fs-dumper --example read --release -- <data folder>
use std::sync::Arc;

use fs_core::console::Console;
use fs_dumper::{Dumper, MANUAL_BUDGET};

fn main() {
    let Some(root) = std::env::args().nth(1) else {
        eprintln!("usage: read <data folder>");
        std::process::exit(2);
    };
    let console = Arc::new(Console::new(None));
    let dumper = Dumper::new(&root, console.clone());
    let r = dumper.run_scan(None, MANUAL_BUDGET, "manual", None);
    for line in console.recent(200) {
        println!("{line}");
    }
    println!("{}", r.message);
    std::process::exit(if r.ok { 0 } else { 1 });
}
