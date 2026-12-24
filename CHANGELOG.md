# Changelog

## 1.2.0

- **FPS Unlocker** changes the frame rate in the game you have open, right away. It is off until you turn it on: it changes Roblox's frame limiter, not a flag, so the risk to your account may be higher.
- **Set the cap in Roblox's settings file** is its own switch, for the next time Roblox starts. It stays on or off as you had it.
- **Lower FPS in the background** (Settings › Performance, off by default): Roblox runs at 10, 15, 30 or 60 FPS while you use another window, and goes back up when you return.
- **Check** in the Editor tells you what each of your flags does right now: working, overwritten, needs a Roblox restart, no effect, or can't work.
- **Keeps working after more Roblox updates.** When Roblox moves its flags around in memory, Bunny Fast Flag Manager works out the new places by itself. If the running game can't be read at all, it uses the flag list in Roblox's exe, after checking it against the game.
- **Turbo keeps every flag you set**, also when a game sets its own value for it as you join.
- **Removed flags leave the running game too.** Remove, Clear All, switching presets, restoring from History and Reset to default put Roblox's value back right away.
- Fixed **Reset to Server**, which put back the original value instead, and the **Reset flags to** setting, which did nothing. The setting also decides what flags go back to when you turn them off.
- Reset in the Editor also works while Roblox is closed, and History can undo every reset.
- Fixed Auto Apply missing the new game when Roblox was closed and opened again within about a second.
- If the running game can't be read when your flags are applied, they are applied as soon as it can be.
- The Browser's **Server** column no longer takes a game's own value for the server's, and the Console says when a game sets its own flags.
- A key bound to an FPS flag switches the FPS cap while a cap is on.
- Shorter descriptions in Settings, dialogs and Export.

Changing a running game may break Roblox's Terms of Use. Use it at your own risk. The installer isn't code-signed, so Windows SmartScreen may show a warning.

## 1.1.1

- New name, **Bunny Fast Flag Manager**, and a new icon. Your flags, presets and settings stay as they are.
- Updating replaces the installed app and keeps its shortcuts.

Changing a running game may break Roblox's Terms of Use. Use it at your own risk. The installer isn't code-signed, so Windows SmartScreen may show a warning.

## 1.1.0

- **Write flags before Roblox starts** now works on the first launch after a Roblox update: Bunny Fast Flag Manager reads the new version's flags from its exe file when it hasn't seen that version run yet. Text flags and a few others still wait until Roblox runs.
- **Renamed flags**: when Roblox only changes the number at the end of a flag's name (`FFlagName4` to `FFlagName5`), the Editor offers to switch your flag to the new name and keeps its value and binds. It never switches by itself.
- Works with launchers that keep Roblox in one fixed folder, like Fishstrap's Static Directory: Bunny Fast Flag Manager now tells the Roblox version from the exe there.
- Built-in values stay correct when flags were written before Bunny Fast Flag Manager first read a Roblox version.

Changing a running game may break Roblox's Terms of Use. Use it at your own risk. The installer isn't code-signed, so Windows SmartScreen may show a warning.

## 1.0.0

First release.

- **Editor**: flag list with on/off per flag, key binds, values to cycle through, undo, and one Flags on/off switch.
- **Browser**: every flag in your Roblox version with its built-in, server and current value. Flags that only the server sets are hidden by default.
- **Presets**, import and export.
- **FPS Unlocker**: sets the frame rate cap in Roblox's settings file and restores Roblox's own value when turned off.
- **Launch & Apply**, and optional launch when you press Play on the website.
- **Roblox version check**: check only. Bunny Fast Flag Manager never downloads, installs or deletes Roblox.
- **Updates** from GitHub releases, checked by size and SHA-256.

Bunny Fast Flag Manager is a fork of [Roblox FastFlag Manager](https://github.com/4anti/Roblox-Fastflag-Manager) by 4nti. Noncommercial use only.

Changing a running game may break Roblox's Terms of Use. Use it at your own risk. The installer isn't code-signed, so Windows SmartScreen may show a warning.
