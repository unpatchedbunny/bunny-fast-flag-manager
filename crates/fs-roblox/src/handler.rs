//! Which program opens Roblox's Play links (`roblox-player:` and `roblox:`),
//! under `HKEY_CURRENT_USER\Software\Classes`.

use std::path::Path;

use fs_win::WinResult;
use serde_json::{Map, Value};

pub const HANDLER_ARG: &str = "--roblox-handler";
pub const SCHEMES: [&str; 2] = ["roblox-player", "roblox"];
const CLASSES: &str = r"Software\Classes";
const LAUNCHERS: [&str; 4] = ["bloxstrap", "fishstrap", "voidstrap", "froststrap"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    FlagStudio,
    /// Another launcher, or a program we don't know (never taken over silently).
    ThirdParty,
    /// Roblox's own player.
    Stock,
    None,
}

pub fn classify(command: Option<&str>) -> Owner {
    let Some(c) = command.filter(|c| !c.trim().is_empty()) else { return Owner::None };
    let low = c.to_lowercase();
    if low.contains(HANDLER_ARG) {
        Owner::FlagStudio
    } else if LAUNCHERS.iter().any(|n| low.contains(n)) {
        Owner::ThirdParty
    } else if low.contains("robloxplayerbeta.exe") || low.contains("robloxplayerlauncher.exe") {
        Owner::Stock
    } else {
        Owner::ThirdParty
    }
}

/// The exe a `shell\open\command` value runs.
pub fn command_exe(command: &str) -> Option<String> {
    let c = command.trim();
    let exe = match c.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => c.split(' ').next()?,
    };
    (!exe.is_empty()).then(|| exe.to_string())
}

/// The command Roblox's installer registers.
pub fn stock_command(player_exe: &Path) -> String {
    format!("\"{}\" %1", player_exe.display())
}

pub fn our_command(exe: &Path) -> String {
    format!("\"{}\" {HANDLER_ARG} \"%1\"", exe.display())
}

/// The handler keys under one registry root (`Software\Classes`; tests use another).
pub struct Handlers {
    root: String,
}

impl Handlers {
    pub fn system() -> Self {
        Self { root: CLASSES.into() }
    }

    pub fn at(root: &str) -> Self {
        Self { root: root.into() }
    }

    fn key(&self, scheme: &str) -> String {
        format!(r"{}\{scheme}", self.root)
    }

    pub fn command(&self, scheme: &str) -> Option<String> {
        fs_win::reg_get(&format!(r"{}\shell\open\command", self.key(scheme)), "")
    }

    /// Who opens `roblox-player:` links.
    pub fn owner(&self) -> Owner {
        classify(self.command(SCHEMES[0]).as_deref())
    }

    fn write(&self, scheme: &str, command: &str, icon: Option<&Path>) -> WinResult<()> {
        let k = self.key(scheme);
        fs_win::reg_set(&k, "", "URL: Roblox Protocol")?;
        fs_win::reg_set(&k, "URL Protocol", "")?;
        if let Some(icon) = icon {
            fs_win::reg_set(&format!(r"{k}\DefaultIcon"), "", &icon.to_string_lossy())?;
        }
        fs_win::reg_set(&format!(r"{k}\shell\open\command"), "", command)
    }

    /// Make `exe` open both schemes. Returns the commands it replaced
    /// (`{scheme: command or null}`), for [`Handlers::restore`].
    pub fn register(&self, exe: &Path) -> WinResult<Value> {
        let mut backup = Map::new();
        for scheme in SCHEMES {
            let prev = self.command(scheme).filter(|c| classify(Some(c)) != Owner::FlagStudio);
            backup.insert(scheme.into(), prev.map_or(Value::Null, Value::String));
            self.write(scheme, &our_command(exe), Some(exe))?;
        }
        Ok(Value::Object(backup))
    }

    /// Hand every scheme Bunny Fast Flag Manager owns back: to the backed-up command, or
    /// to `stock_exe` when there is none (or the backed-up Roblox exe is gone).
    /// A scheme someone else owns now is left alone. Returns how many changed.
    pub fn restore(&self, backup: &Value, stock_exe: Option<&Path>) -> WinResult<usize> {
        let mut changed = 0;
        for scheme in SCHEMES {
            let current = self.command(scheme);
            if current.is_some() && classify(current.as_deref()) != Owner::FlagStudio {
                continue;
            }
            let mut prev = backup.get(scheme).and_then(Value::as_str).map(str::to_string);
            if let (Some(p), Some(stock)) = (&prev, stock_exe) {
                if classify(Some(p)) == Owner::Stock && command_exe(p).is_some_and(|e| !Path::new(&e).is_file()) {
                    prev = Some(stock_command(stock));
                }
            }
            let prev = prev.or_else(|| stock_exe.map(stock_command));
            match prev {
                Some(cmd) => {
                    self.write(scheme, &cmd, None)?;
                    changed += 1;
                }
                None if current.is_some() => {
                    fs_win::reg_delete_tree(&self.key(scheme))?;
                    changed += 1;
                }
                None => {}
            }
        }
        Ok(changed)
    }

    fn backup_key(&self) -> String {
        if self.root == CLASSES {
            r"Software\FlagStudio\HandlerBackup".into()
        } else {
            format!(r"{}\FlagStudioBackup", self.root)
        }
    }

    /// Keep a copy of the replaced commands in the registry too, so it
    /// outlives a reset of Bunny Fast Flag Manager's settings.
    pub fn save_backup(&self, backup: &Value) {
        for scheme in SCHEMES {
            if let Some(c) = backup.get(scheme).and_then(Value::as_str) {
                let _ = fs_win::reg_set(&self.backup_key(), scheme, c);
            }
        }
    }

    pub fn load_backup(&self) -> Value {
        SCHEMES
            .iter()
            .map(|s| (s.to_string(), fs_win::reg_get(&self.backup_key(), s).map_or(Value::Null, Value::String)))
            .collect::<Map<_, _>>()
            .into()
    }

    /// A scheme with a command but no `URL Protocol` value is ignored by
    /// browsers (Play does nothing): add the marker, owner unchanged.
    pub fn repair(&self) -> usize {
        SCHEMES
            .iter()
            .filter(|s| {
                let k = self.key(s);
                self.command(s).is_some()
                    && fs_win::reg_get(&k, "URL Protocol").is_none()
                    && fs_win::reg_set(&k, "", "URL: Roblox Protocol")
                        .and_then(|_| fs_win::reg_set(&k, "URL Protocol", ""))
                        .is_ok()
            })
            .count()
    }
}
