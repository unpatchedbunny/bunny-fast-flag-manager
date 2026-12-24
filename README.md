# Bunny Fast Flag Manager

A Windows app for managing Roblox Fast Flags: search every flag in your Roblox
version, set values, save presets, and apply them to the game.

> **Fork notice.** Bunny Fast Flag Manager is a fork of
> [Roblox FastFlag Manager](https://github.com/4anti/Roblox-Fastflag-Manager)
> by 4nti. Credit for the original app goes to 4nti.

> **Account safety.** Bunny Fast Flag Manager writes flags to Roblox's
> `ClientAppSettings.json` and, while Roblox runs, into the running game's
> memory. Changing a running game this way may break Roblox's Terms of Use,
> and Roblox can block flags or act on accounts. Use it at your own risk.
> Bunny Fast Flag Manager is not affiliated with Roblox Corporation.

## Features

- **Editor**: your flag list, with on/off per flag, key binds, values to cycle
  through, and one *Flags on/off* switch (with a hotkey) that puts every flag
  back at once. *Check* tells you what each flag does right now, and why one
  has no effect.
- **Browser**: every flag in your Roblox version, with its built-in value, the
  value Roblox's servers set, the value in use, and whether a change applies
  live, at restart, or is ignored. Flags that only the server sets are hidden
  until you turn off *Hide server-only*.
- **Presets**: save, import and export flag sets.
- **Console**: everything Bunny Fast Flag Manager does, in one log.
- **FPS Unlocker**: sets the frame rate cap in the running game, right away, and
  puts Roblox's own value back when you turn it off. The cap can also be set in
  Roblox's settings file instead, for the next time Roblox starts. *Lower FPS in
  the background* slows Roblox down while you use another window.
- **Launch & Apply**: starts Roblox with your flags, and can optionally open
  when you press Play on the website.
- **Version check**: tells you when your Roblox is behind. Bunny Fast Flag Manager never
  downloads, installs or deletes Roblox.
- **Updates**: checks this repository's releases, and can update itself while
  Roblox is closed.
- **Reset to default**: back to a fresh install, after saving a backup.

### Limits

- Since September 2025, Roblox only reads flags on its own allowlist from
  `ClientAppSettings.json`. Bunny Fast Flag Manager writes other flags into the running
  game instead.
- Some flags are read once, when Roblox starts. Changing them later has no
  visible effect.

## Install

Needs Windows 10 or 11 (64-bit) and the Microsoft Edge WebView2 Runtime, which
current Windows versions include.

Download the setup file from the [latest release](../../releases/latest) and run
it. You can also [build it from source](#build-from-source).

The installer isn't code-signed, so Windows SmartScreen may show a warning.

## Where your data lives

Settings, flags, presets, history and logs are in `%USERPROFILE%\.FFlagManager`.

## Build from source

Needs [Rust](https://rustup.rs) stable, Node.js 20 or newer, and WebView2.

```powershell
npm install
npm run build
```

The installer lands in `target\release\bundle\nsis\`.

To run it while developing, with a scratch data folder instead of your real one:

```powershell
$env:FLAG_STUDIO_HOME = "$env:TEMP\bunny-fast-flag-manager-dev"; npm run dev
```

Tests:

```powershell
cargo test --workspace
```

Releases are built by the `Release` GitHub Actions workflow when a version tag
such as `v1.0.0` is pushed. Notes come from [CHANGELOG.md](CHANGELOG.md).

## Code layout

| Path | What |
|---|---|
| `crates/fs-core` | Domain rules and files (no OS calls) |
| `crates/fs-service` | What each UI action does |
| `crates/fs-roblox` | Roblox install, `ClientAppSettings.json`, FPS unlocker, Play-link handler |
| `crates/fs-dumper` | Reads every flag's name, prefix and original value from the running Roblox (read-only) |
| `crates/fs-live` | Writes flag values into the running Roblox (or before it starts) and reads them back |
| `crates/fs-fetch` | Checks the latest Roblox version number and downloads Bunny Fast Flag Manager updates |
| `crates/fs-win` | Win32 calls |
| `app/src-tauri` | The Tauri app: one `api` command router, window, events |
| `ui/` | The interface (HTML, CSS, JavaScript) |

More in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Reporting problems

Open an issue with what you did, what happened, and the newest log file from
`%USERPROFILE%\.FFlagManager\logs`. Logs can contain your Windows user name in
file paths, so check before you post one.

## License

[PolyForm Noncommercial License 1.0.0](LICENSE), the license of the original
project. Noncommercial use only.

Required Notice: Copyright (c) 2026 4nti
