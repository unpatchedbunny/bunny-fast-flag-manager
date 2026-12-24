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
crates/fs-roblox    install discovery, ClientAppSettings.json write/clear, FPS cap file, process, Play-link handler
crates/fs-dumper    reads the FFlag map from the running client (read-only) → local_offsets.json (+ hpp/json/txt exports)
crates/fs-live      writes/reads flag values in the running client at the read's addresses; early write into a suspended start
crates/fs-fetch     checks the latest Roblox version number; downloads Bunny Fast Flag Manager updates from GitHub releases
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
- **Two flag readers, one saved list.** The read of the running client is the
  complete one and the only one saved. For a build that has not run yet,
  `fs-dumper/src/exe.rs` reads about 95% of the fixed-address flags from the
  exe on disk, just so "Write flags before Roblox starts" works on the first
  launch after an update. It is used only when its names and built-in values
  match an earlier read (or fixed anchor values); otherwise the early write is
  skipped. The next read of the running client takes built-in values from the
  exe where both agree on the address, since that session was already written to.
- **Moved offsets.** `fs-dumper::scan` takes no offset for granted. The place of
  the flag map, a flag's descriptor, value, kind and built-in value are each
  worked out: first from the addresses in the exe, then from known values, then
  from built-in values still in use. What can't be told is left out (no
  locking without a known kind) rather than guessed. When the client can't be read
  at all, `port.rs` uses the exe's list if at least half of its built-in
  numbers are what the running client holds.
- **Build names.** A build is its `version-…` folder; an install in any other
  folder is `<file version>-<link stamp>` read from the exe (`fs-core::build`).
  Roblox's published build is compared by file version there
  (`fs-fetch::roblox::Production::named_like`).
- **Renamed flags.** Roblox keeps a map of numbered flags (`Name` → 5 for
  `Name5`) right after the flag map; the read saves it as `versions`.
  `KnownFlags::renamed` uses it, else guesses a higher number of the same
  type (shown with a `?`). Only the user switches a flag: a new number can
  mean a new meaning.
- **A game's own values.** Roblox changes some flags when certain games are
  joined and undoes it when they are left. It lists them in a map next to the
  flag map (`fs-dumper::game_flags`); those are never saved as server values.
- **What a flag goes back to.** `Studio::reset_value` decides it for every
  reset, for Flags off, for one flag turned off and for flags that leave the
  list. *Server* is the saved server value, else what the game held before the
  first write, else the built-in one. *Original* is the built-in value, else the
  server's. The *Reset flags to* setting picks one where the user didn't.
- **Flags that leave the list.** Only `Studio::change_list` takes flags out. It
  puts Roblox's values back in the running client under the lock the list
  changes under, and the enforcement loop checks for a change under that lock
  before each write, so a removed flag can't come back. In a client that is
  still loading (its first 30 s) they are put back again if they return.
- **FPS Unlocker.** `fs-live/src/sched.rs` finds Roblox's task scheduler by its
  shape among the image's globals. It tries the layout of current builds first,
  then works the layout out; when that is unclear it writes nothing. The shape
  is checked again before each write. Off by default. The cap in Roblox's
  settings file (`fs-roblox::fps`) is a separate switch, kept under the older
  `fps_unlocker_enabled` setting.
- **Lower FPS in the background** (`fps_background`) uses the same frame
  limiter. The hotkey thread watches the window in front, so it reacts within
  50 ms. A client in its first 30 s is left alone, as it may still be loading.
  Closing the app puts the frame rate back (`Studio::fps_leave`).
- **Check.** `fs-service/src/check.rs` compares each flag with the running
  client, `route::route` and Roblox's own value. "Changed back" counts come from
  the enforcement loop, which leaves out the user's own edits.
- **No ads or telemetry.** `ads_enabled`/`extended_telemetry` stay in the
  defaults only so settings files round-trip.
- **Concurrency.** One `parking_lot::Mutex` around the app state; file writes
  are short. Apply runs on its own thread with a run/pending gate so a change
  made mid-apply is applied right after. An apply that can't open the client
  is owed: the live loop does it once the client can be read. `RobloxPort::live`
  asks which client runs on every call, so nothing goes to one that just closed.
  `fps_gate` lets one thread at a time change the frame limiter.
  Every `api` call runs on a blocking worker, never the UI thread.

## Build profile

Release: `lto = "fat"`, `codegen-units = 1`, symbols stripped. Dev builds
optimise dependencies (`opt-level = 2`) so the app is usable while iterating.
