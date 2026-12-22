//! cargo run -p fs-fetch --example release_check -- <owner/repo> <download dir>
use std::sync::atomic::AtomicBool;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let rel = fs_fetch::release::latest(&a[0], "");
    println!("{rel:?}");
    let api: serde_json::Value = serde_json::from_str(
        &fs_fetch::get_with(
            &format!("https://api.github.com/repos/{}/releases/latest", a[0]),
            &[],
            std::time::Duration::from_secs(10),
        )
        .unwrap()
        .1,
    )
    .unwrap();
    let x = api["assets"].as_array().unwrap().iter().find(|x| x["name"].as_str().unwrap().ends_with(".zip")).unwrap();
    let mut asset = fs_fetch::release::Asset {
        name: x["name"].as_str().unwrap().into(),
        url: x["browser_download_url"].as_str().unwrap().into(),
        size: x["size"].as_u64(),
        sha256: x["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_string),
    };
    println!("asset {} size {:?} sha {:?}", asset.name, asset.size, asset.sha256);
    let dest = std::path::Path::new(&a[1]).join("asset.exe");
    let never = AtomicBool::new(false);
    println!("verified: {:?}", fs_fetch::release::download_verified(&asset, &dest, &never, &mut |_| {}));
    asset.sha256 = Some("0".repeat(64));
    println!(
        "wrong sha: {:?}",
        fs_fetch::release::download_verified(&asset, &dest.with_file_name("b.exe"), &never, &mut |_| {})
    );
}
