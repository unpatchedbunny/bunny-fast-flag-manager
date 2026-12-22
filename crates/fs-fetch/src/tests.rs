use crate::release::{is_newer, parse_version};
use crate::roblox::*;

#[test]
fn versions() {
    assert_eq!(parse_version("v1.0.0"), Some((1, 0, 0, 1)));
    assert_eq!(parse_version("1.3.0-rc.1"), Some((1, 3, 0, 0)));
    assert_eq!(parse_version("Flag Studio 1.2"), Some((1, 2, 0, 1)));
    assert_eq!(parse_version("latest"), None);
    assert!(is_newer("v1.3.0", "1.3.0-rc.1"));
    assert!(!is_newer("1.0.0", "1.3.0-rc.1"));
    assert!(!is_newer("nightly", "1.0.0"));

    assert!(valid_guid("version-c1f9d027352b4852") && !valid_guid("version-") && !valid_guid("c1f9"));
}
