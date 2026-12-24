#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autolaunch;
mod fix;
mod port;
mod router;
mod update;
mod window;

use std::sync::Arc;

use fs_core::console::Console;
use fs_core::paths::AppPaths;
use fs_service::{Studio, UiEvent};
use serde_json::{json, Value};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};

struct AppState {
    studio: Studio,
}

#[tauri::command]
async fn api(app: AppHandle, state: State<'_, AppState>, method: String, args: Vec<Value>) -> Result<Value, String> {
    let studio = state.studio.clone();
    tauri::async_runtime::spawn_blocking(move || router::dispatch(&app, &studio, &method, &args))
        .await
        .map_err(|e| e.to_string())
}

fn ui_event(app: &AppHandle, e: UiEvent) {
    let payload = match e {
        UiEvent::Refresh => json!({"kind": "refresh"}),
        UiEvent::Killswitch => json!({"kind": "killswitch"}),
        UiEvent::Settings => json!({"kind": "settings"}),
        UiEvent::ApplyDone { sound } => json!({"kind": "apply_done", "sound": sound}),
    };
    let _ = app.emit("fs-ui", payload);
}

fn studio(app: &AppHandle) -> Option<Studio> {
    app.try_state::<AppState>().map(|s| s.studio.clone())
}

fn tray(app: &AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "Show", true, None::<&str>)?;
    let exit = MenuItem::with_id(app, "exit", "Exit", true, None::<&str>)?;
    let mut b = TrayIconBuilder::with_id("main")
        .tooltip("Bunny Fast Flag Manager")
        .menu(&Menu::with_items(app, &[&show, &exit])?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id().as_ref() {
            "show" => window::show(app),
            "exit" => match studio(app) {
                Some(s) => window::quit(app, &s),
                None => app.exit(0),
            },
            _ => {}
        })
        .on_tray_icon_event(|t, e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                window::show(t.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        b = b.icon(icon.clone());
    }
    b.build(app)?;
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(link) = fs_roblox::launch::link_from_args(&args) {
        std::process::exit(autolaunch::play(&link));
    }
    let mut builder = tauri::Builder::default();
    // One copy per data folder: a copy on its own FLAG_STUDIO_HOME runs alongside.
    if std::env::var_os("FLAG_STUDIO_HOME").is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| window::show(app)));
    }
    builder
        .on_window_event(|w, e| {
            if let WindowEvent::Focused(f) = e {
                window::set_background(w.app_handle(), !f);
            }
            if let WindowEvent::CloseRequested { api, .. } = e {
                let app = w.app_handle();
                if let Some(s) = studio(app) {
                    if window::hide_to_tray(app, &s) {
                        api.prevent_close();
                    } else {
                        window::shutdown(app, &s);
                    }
                }
            }
        })
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let paths = AppPaths::from_env();
            let console = Arc::new(Console::new(Some(paths.log_file())));
            console.info(format!("[*] Bunny Fast Flag Manager v{} started", fs_core::APP_VERSION));
            let handle = app.handle().clone();
            let roblox = Arc::new(port::SystemRoblox::new(paths.root(), console.clone()));
            let studio = Studio::open(paths, console, roblox, Box::new(move |e| ui_event(&handle, e)));
            studio.start_flag_watch();
            studio.start_live_loop();
            studio.start_hotkeys();
            if let Err(e) = tray(app.handle()) {
                studio.console().warn(format!("[!] Tray icon unavailable: {e}"));
            }
            update::start_loop(app.handle(), &studio);
            let heal = studio.clone();
            std::thread::spawn(move || autolaunch::heal(&heal));
            window::restore(app.handle(), &studio);
            app.manage(AppState { studio });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![api])
        .run(tauri::generate_context!())
        .unwrap_or_else(|e| {
            eprintln!("Bunny Fast Flag Manager failed to start: {e}");
            std::process::exit(1);
        });
}
