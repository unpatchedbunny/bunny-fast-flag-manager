//! `dump_export <local_offsets.json> <hpp|json|txt|all> <out file>`

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() != 4 {
        eprintln!("usage: dump_export <local_offsets.json> <{}> <out>", fs_dumper::export::FORMATS.join("|"));
        std::process::exit(2);
    }
    let d: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&a[1]).expect("read")).expect("json");
    let (body, _) = fs_dumper::export::export(&d, &a[2]).expect("unknown format");
    std::fs::write(&a[3], body).expect("write");
}
