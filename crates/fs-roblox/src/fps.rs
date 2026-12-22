//! The FPS unlocker: sets `FramerateCap` in `GlobalBasicSettings_13.xml`.
//!
//! The file's read-only state is left as the user had it: a file they locked
//! is unlocked only for the write and locked again. Never fails loudly.

use fs_core::fps::{framerate_cap, is_unlocked, set_framerate_cap};

use crate::install::Install;

/// `FramerateCap` in the file now.
pub fn read_cap(install: &Install) -> Option<i64> {
    std::fs::read_to_string(install.global_basic_settings()).ok().and_then(|t| framerate_cap(&t))
}

/// Set the cap. Returns `(changed, message)`.
pub fn unlock(install: &Install, cap: i64) -> (bool, String) {
    let path = install.global_basic_settings();
    if !path.is_file() {
        return (false, "Roblox's settings file wasn't found".into());
    }
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => return (false, e.to_string()),
    };
    if is_unlocked(&text, cap) {
        return (false, "already set".into());
    }
    let new_text = set_framerate_cap(&text, cap);
    if new_text == text {
        return (false, "Roblox's settings file has no frame rate entry".into());
    }
    let mut perms = match path.metadata() {
        Ok(m) => m.permissions(),
        Err(e) => return (false, e.to_string()),
    };
    let was_readonly = perms.readonly();
    if was_readonly {
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        let _ = std::fs::set_permissions(&path, perms.clone());
    }
    let result = std::fs::write(&path, new_text);
    if was_readonly {
        perms.set_readonly(true);
        let _ = std::fs::set_permissions(&path, perms);
    }
    match result {
        Ok(()) => (true, "saved to Roblox's settings file".into()),
        Err(e) => (false, e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_the_cap_and_keeps_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let ins = Install::at(dir.path());
        assert!(!unlock(&ins, 9999).0);
        let p = ins.global_basic_settings();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "<Properties>\n<int name=\"FramerateCap\">60</int>\n</Properties>").unwrap();
        let mut perms = p.metadata().unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&p, perms).unwrap();

        assert_eq!(unlock(&ins, 240), (true, "saved to Roblox's settings file".into()));
        assert!(std::fs::read_to_string(&p).unwrap().contains(">240<"));
        assert!(p.metadata().unwrap().permissions().readonly());
        assert_eq!(unlock(&ins, 240), (false, "already set".into()));

        let mut perms = p.metadata().unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        std::fs::set_permissions(&p, perms).unwrap();
    }
}
