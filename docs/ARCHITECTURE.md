# Architecture

```
ui/ (HTML/CSS/JS + js/bridge.js)
   │  studioBridge.api.X(...args)  →  invoke("api", {method, args})
   ▼
app/src-tauri   router.rs: one `api` command, positional args
   │            window.rs: frameless window ops      port.rs: RobloxPort → fs-roblox
   ▼
crates/fs-service   use cases (add flag, apply, live writes, hotkeys, launch, server values, presets, history, flags on/off, settings)
   │                talks to Roblox only through the RobloxPort trait (fake in tests)
   ▼
crates/fs-core      pure domain: names/types/validation, settings, flag file, presets,
                    history, ClientAppSettings mapping, import/export, console, hotkeys
crates/fs-roblox    install discovery, ClientAppSettings.json write/clear, FPS unlocker, process, Play-link handler
crates/fs-dumper    reads the FFlag map from the running client (read-only) → local_offsets.json (+ hpp/json/txt exports)
crates/fs-live      writes/reads flag values in the running client at the read's addresses; early write into a suspended start
crates/fs-fetch     checks the latest Roblox version number; downloads Flag Studio updates from GitHub releases
crates/fs-win       the only `unsafe`: Toolhelp, OpenProcess, Read/WriteProcessMemory, VirtualQueryEx, HKCU registry, free disk space
```

Dependency rule: arrows point down only. `fs-core` has no OS calls beyond files;
`fs-service` does not know Tauri or Win32; `fs-win` knows nothing about Roblox.

## Decisions

- **One `api` command.** The UI calls `studioBridge.api.X(...)` with positional
  args, and a single router holds the whole contract in one `match`
  (`router.rs`). Unknown methods return `{ok:false, unknown_method:true}` and
  log once, so they never break the page.
- **Data folder and formats.** `~/.FFlagManager` (override with
  `FLAG_STUDIO_HOME`), JSON with 4-space indent and stable key order
  (`serde_json/preserve_order`). Settings stay an ordered map so unknown keys
  survive a save.
- **Crash-safe files.** temp file + fsync + rename, `.bak` only from a file
  that still parses, `.corrupt` kept on a bad read (`fs-core::fileio`).
- **Backend → UI pushes are events, not `evaluate_js`.** The service emits
  `UiEvent`; the app forwards `fs-ui` events; `bridge.js` calls the matching
  JS functions (`refreshConfig`, `refreshKillswitchUI`,
  `playApplySound`).
- **No ads or telemetry.** `ads_enabled`/`extended_telemetry` stay in the
  defaults only so settings files round-trip.
- **Concurrency.** One `parking_lot::Mutex` around the app state; file writes
  are short. Apply runs on its own thread with a run/pending gate so a change
  made mid-apply is applied right after.
  Every `api` call runs on a blocking worker, never the UI thread.

## Build profile

Release: `lto = "fat"`, `codegen-units = 1`, symbols stripped. Dev builds
optimise dependencies (`opt-level = 2`) so the app is usable while iterating.
