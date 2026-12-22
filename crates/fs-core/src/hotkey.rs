//! Hotkey bind strings (`"Ctrl+Shift+KeyF"`, built from `KeyboardEvent.code`)
//! and the Windows virtual-key codes the hotkey loop watches.

use std::collections::BTreeMap;
use std::sync::OnceLock;

/// `KeyboardEvent.code` → virtual-key code.
pub fn vk_map() -> &'static BTreeMap<String, u16> {
    static MAP: OnceLock<BTreeMap<String, u16>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut m = BTreeMap::new();
        for i in 0..24u16 {
            m.insert(format!("F{}", i + 1), 0x70 + i);
        }
        for i in 0..10u16 {
            m.insert(format!("Numpad{i}"), 0x60 + i);
            m.insert(format!("Digit{i}"), 0x30 + i);
        }
        for (i, c) in ('A'..='Z').enumerate() {
            m.insert(format!("Key{c}"), 0x41 + i as u16);
        }
        let fixed: &[(&str, u16)] = &[
            ("NumpadMultiply", 0x6A),
            ("NumpadAdd", 0x6B),
            ("NumpadSubtract", 0x6D),
            ("NumpadDecimal", 0x6E),
            ("NumpadDivide", 0x6F),
            ("NumpadEnter", 0x0D),
            ("BracketLeft", 0xDB),
            ("BracketRight", 0xDD),
            ("Semicolon", 0xBA),
            ("Quote", 0xDE),
            ("Comma", 0xBC),
            ("Period", 0xBE),
            ("Slash", 0xBF),
            ("Backslash", 0xDC),
            ("Minus", 0xBD),
            ("Equal", 0xBB),
            ("Backquote", 0xC0),
            ("IntlBackslash", 0xE2),
            // Turkish layouts report these codes for the same physical keys.
            ("KeyĞ", 0xDB),
            ("KeyÜ", 0xDD),
            ("KeyŞ", 0xBA),
            ("Keyİ", 0xDE),
            ("KeyÖ", 0xBC),
            ("KeyÇ", 0xBE),
            ("Insert", 0x2D),
            ("Delete", 0x2E),
            ("Home", 0x24),
            ("End", 0x23),
            ("PageUp", 0x21),
            ("PageDown", 0x22),
            ("ArrowLeft", 0x25),
            ("ArrowUp", 0x26),
            ("ArrowRight", 0x27),
            ("ArrowDown", 0x28),
            ("Space", 0x20),
            ("Tab", 0x09),
            ("Enter", 0x0D),
            ("Backspace", 0x08),
            ("CapsLock", 0x14),
            ("Pause", 0x13),
            ("ScrollLock", 0x91),
            ("NumLock", 0x90),
            ("MouseRight", 0x02),
            ("MouseMiddle", 0x04),
            ("MouseX1", 0x05),
            ("MouseX2", 0x06),
        ];
        for (k, v) in fixed {
            m.insert((*k).to_string(), *v);
        }
        m
    })
}

pub const VK_CONTROL: u16 = 0x11;
pub const VK_SHIFT: u16 = 0x10;
pub const VK_MENU: u16 = 0x12;

fn modifier_vk(name: &str) -> Option<u16> {
    match name {
        "Ctrl" => Some(VK_CONTROL),
        "Shift" => Some(VK_SHIFT),
        "Alt" => Some(VK_MENU),
        _ => None,
    }
}

/// A parsed bind: modifier VKs (sorted, unique) and the main key's VK.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Bind {
    pub modifiers: Vec<u16>,
    pub key: u16,
}

/// `"Ctrl+Shift+KeyF"` → [`Bind`], or `None` when empty or unsupported.
pub fn parse_bind(bind: &str) -> Option<Bind> {
    let parts: Vec<&str> = bind.split('+').filter(|p| !p.is_empty()).collect();
    let (last, mods) = parts.split_last()?;
    let key = *vk_map().get(*last)?;
    let mut modifiers = mods.iter().map(|m| modifier_vk(m)).collect::<Option<Vec<_>>>()?;
    modifiers.sort_unstable();
    modifiers.dedup();
    Some(Bind { modifiers, key })
}

/// Every key code a bind may use, sorted (the UI rejects anything else).
pub fn supported_bind_codes() -> Vec<String> {
    vk_map().keys().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_binds() {
        assert_eq!(parse_bind("F6"), Some(Bind { modifiers: vec![], key: 0x75 }));
        assert_eq!(parse_bind("Ctrl+Shift+KeyF"), Some(Bind { modifiers: vec![VK_SHIFT, VK_CONTROL], key: 0x46 }));
        assert_eq!(parse_bind("MouseX2").map(|b| b.key), Some(0x06));
        assert_eq!(parse_bind("Win+KeyA"), None);
        assert_eq!(parse_bind("KeyAA"), None);
        assert_eq!(parse_bind(""), None);
        assert_eq!(parse_bind("Ctrl+"), None);
    }

    #[test]
    fn code_list_is_sorted_and_complete() {
        let codes = supported_bind_codes();
        assert!(codes.windows(2).all(|w| w[0] < w[1]));
        assert!(codes.contains(&"F24".to_string()));
        assert!(codes.contains(&"KeyĞ".to_string()));
    }
}
