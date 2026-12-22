//! Roblox integration for Bunny Fast Flag Manager.
//!
//! - [`install`]   which Roblox builds exist and which one is "yours"
//! - [`clientapp`] writing and clearing `ClientAppSettings.json`
//! - [`fps`]       the file-based FPS unlocker
//! - [`process`]   the running client
//! - [`handler`]   which program opens Roblox's Play links
//! - [`launch`]    starting a build
//!
//! Every path is derived from an [`install::Install`] built around one
//! `%LOCALAPPDATA%` root, so tests run against a temp folder.

pub mod clientapp;
pub mod fps;
pub mod handler;
pub mod install;
pub mod launch;
pub mod process;

pub const PLAYER_EXES: &[&str] = &["RobloxPlayerBeta.exe", "RobloxPlayer.exe"];
pub const PLAYER_PROCESS: &str = "RobloxPlayerBeta.exe";

#[cfg(test)]
mod handler_tests {
    use crate::handler::*;
    use crate::launch::*;

    #[test]
    fn links_and_owners() {
        assert_eq!(
            rewrite_channel("roblox-player:1+launchmode:play+channel:zbeta+x:1"),
            "roblox-player:1+launchmode:play+channel:production+x:1"
        );
        assert_eq!(rewrite_channel("a+CHANNEL:Beta_2"), "a+channel:production");
        assert_eq!(rewrite_channel("channel:"), "channel:");
        let args: Vec<String> = ["app.exe", HANDLER_ARG, "roblox:x"].map(String::from).to_vec();
        assert_eq!(link_from_args(&args).as_deref(), Some("roblox:x"));
        assert_eq!(link_from_args(&["a".into(), "roblox-player:1".into()]).as_deref(), Some("roblox-player:1"));
        assert_eq!(link_from_args(&["a".into()]), None);
        assert_eq!(classify(Some(r#""C:\R\RobloxPlayerBeta.exe" %1"#)), Owner::Stock);
        assert_eq!(classify(Some(r#""C:\B\Bloxstrap.exe" -player "%1""#)), Owner::ThirdParty);
        assert_eq!(classify(Some(&our_command(std::path::Path::new(r"C:\F\FlagStudio.exe")))), Owner::FlagStudio);
        assert_eq!(classify(None), Owner::None);
    }

    /// Real registry, under a throwaway key (never the real Play handler).
    #[cfg(windows)]
    #[test]
    fn register_and_restore() {
        let root = r"Software\FlagStudioTest\Classes";
        let _ = fs_win::reg_delete_tree(r"Software\FlagStudioTest");
        let h = Handlers::at(root);
        let tmp = tempfile::tempdir().unwrap();
        let stock = tmp.path().join("RobloxPlayerBeta.exe");
        std::fs::write(&stock, "x").unwrap();
        fs_win::reg_set(&format!(r"{root}\roblox-player\shell\open\command"), "", &stock_command(&stock)).unwrap();

        let backup = h.register(std::path::Path::new(r"C:\F\FlagStudio.exe")).unwrap();
        assert_eq!(h.owner(), Owner::FlagStudio);
        assert_eq!(fs_win::reg_get(&format!(r"{root}\roblox"), "URL Protocol").as_deref(), Some(""));
        let again = h.register(std::path::Path::new(r"C:\F\FlagStudio.exe")).unwrap();
        assert!(again["roblox-player"].is_null(), "our own command is never the backup");

        assert_eq!(h.restore(&backup, None).unwrap(), 2);
        assert_eq!(h.command("roblox-player"), Some(stock_command(&stock)));
        assert_eq!(h.command("roblox"), None, "no backup and no stock exe: our key is removed");

        fs_win::reg_set(&format!(r"{root}\roblox\shell\open\command"), "", "x.exe %1").unwrap();
        assert_eq!(h.repair(), 1);
        let _ = fs_win::reg_delete_tree(r"Software\FlagStudioTest");
    }
}
