//! FPS cap text edits for Roblox's `GlobalBasicSettings_13.xml`
//! (`<int name="FramerateCap">N</int>`). File IO lives in `fs-roblox`.

use std::sync::OnceLock;

use regex::Regex;

/// "Unlimited": well above any monitor's refresh rate.
pub const UNLOCK_FPS_VALUE: i64 = 9999;
pub const MIN_FPS_CAP: i64 = 30;

/// The cap to write for a user's choice: a whole number in 30..=9999.
pub fn clamp_cap(value: f64) -> Option<i64> {
    value.is_finite().then(|| (value.trunc() as i64).clamp(MIN_FPS_CAP, UNLOCK_FPS_VALUE))
}

fn cap_rx() -> &'static Regex {
    static RX: OnceLock<Regex> = OnceLock::new();
    RX.get_or_init(|| Regex::new(r#"(<int name="FramerateCap">)-?\d+(</int>)"#).expect("static regex"))
}

/// `text` with FramerateCap set to `value`: replaces an existing entry, or
/// inserts one just inside `<Properties>`. Unchanged when there is no place.
pub fn set_framerate_cap(text: &str, value: i64) -> String {
    if cap_rx().is_match(text) {
        return cap_rx().replace_all(text, format!("${{1}}{value}${{2}}")).into_owned();
    }
    static PROPS: OnceLock<Regex> = OnceLock::new();
    let props = PROPS.get_or_init(|| Regex::new(r"<Properties>[^\n]*\n").expect("static regex"));
    match props.find(text) {
        Some(m) => {
            let insert = format!("\t\t\t<int name=\"FramerateCap\">{value}</int>\n");
            format!("{}{}{}", &text[..m.end()], insert, &text[m.end()..])
        }
        None => text.to_string(),
    }
}

/// FramerateCap's value; Roblox writes -1 for its own default.
pub fn framerate_cap(text: &str) -> Option<i64> {
    let i = text.find("<int name=\"FramerateCap\">")? + "<int name=\"FramerateCap\">".len();
    let end = text[i..].find('<')?;
    text[i..i + end].trim().parse().ok()
}

/// True if FramerateCap already holds `value`.
pub fn is_unlocked(text: &str, value: i64) -> bool {
    text.contains(&format!("<int name=\"FramerateCap\">{value}</int>"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps() {
        assert_eq!(clamp_cap(5.0), Some(30));
        assert_eq!(clamp_cap(144.9), Some(144));
        assert_eq!(clamp_cap(1e9), Some(9999));
        assert_eq!(clamp_cap(f64::NAN), None);
    }

    #[test]
    fn replaces_or_inserts() {
        let t = "<Item>\n<Properties>\n\t<int name=\"FramerateCap\">60</int>\n</Properties>";
        let out = set_framerate_cap(t, 9999);
        assert!(is_unlocked(&out, 9999));
        assert!(!out.contains(">60<"));

        let t = "<Item>\n<Properties>\n\t<bool name=\"X\">true</bool>\n</Properties>";
        let out = set_framerate_cap(t, 240);
        assert_eq!(out.lines().nth(2), Some("\t\t\t<int name=\"FramerateCap\">240</int>"));

        assert_eq!(set_framerate_cap("nothing", 1), "nothing");
        let t = "<Properties>\n\t<int name=\"FramerateCap\">-1</int>\n</Properties>";
        let out = set_framerate_cap(t, 9999);
        assert_eq!(
            (out.matches("FramerateCap").count(), framerate_cap(&out)),
            (1, Some(9999)),
            "-1 is replaced, not doubled"
        );
        assert_eq!(framerate_cap(t), Some(-1));
    }
}
