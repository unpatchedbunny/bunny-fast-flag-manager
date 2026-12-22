use crate::release::{is_newer, parse_version};
use crate::roblox::*;

#[test]
fn versions() {
    assert_eq!(parse_version("v1.0.0"), Some((1, 0, 0, 1)));
    assert_eq!(parse_version("1.3.0-rc.1"), Some((1, 3, 0, 0)));
    assert_eq!(parse_version("Bunny Fast Flag Manager 1.2"), Some((1, 2, 0, 1)));
    assert_eq!(parse_version("latest"), None);
    assert!(is_newer("v1.3.0", "1.3.0-rc.1"));
    assert!(!is_newer("1.0.0", "1.3.0-rc.1"));
    assert!(!is_newer("nightly", "1.0.0"));

    assert!(valid_guid("version-c1f9d027352b4852") && !valid_guid("version-") && !valid_guid("c1f9"));
}

#[test]
fn the_published_build_matches_an_install_named_by_its_exe() {
    let latest = Production { guid: "version-aa".into(), version: Some("0.751.0.7511602".into()) };
    assert_eq!(latest.named_like(Some("0.751.0.7511602-440639b9")), "0.751.0.7511602-440639b9");
    assert_eq!(latest.named_like(Some("0.751.0.7511594-1b3f138a")), "version-aa");
    assert_eq!(latest.named_like(Some("version-aa")), "version-aa");
    assert_eq!(latest.named_like(None), "version-aa");
    let unknown = Production { version: None, ..latest };
    assert_eq!(unknown.named_like(Some("0.751.0.7511602-440639b9")), "version-aa");
}
