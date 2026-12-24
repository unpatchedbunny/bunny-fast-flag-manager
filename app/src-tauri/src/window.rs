use fs_service::Studio;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

pub fn main_window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("main")
}

pub fn is_maximized(app: &AppHandle) -> bool {
    main_window(app).and_then(|w| w.is_maximized().ok()).unwrap_or(false)
}

/// Size and show the window from saved settings (it starts hidden).
pub fn restore(app: &AppHandle, studio: &Studio) {
    let Some(w) = main_window(app) else { return };
    let num = |k: &str, d: f64| studio.setting(k).and_then(|v| v.as_f64()).unwrap_or(d);
    let (width, height) = (num("window_width", 800.0).max(640.0), num("window_height", 600.0).max(480.0));
    let _ = w.set_size(tauri::LogicalSize::new(width, height));
    let _ = w.center();
    if studio.setting("window_maximized").and_then(|v| v.as_bool()).unwrap_or(false) {
        let _ = w.maximize();
    }
    let _ = w.show();
    let _ = w.set_focus();
}

pub fn save_state(app: &AppHandle, studio: &Studio) {
    let Some(w) = main_window(app) else { return };
    let max = w.is_maximized().unwrap_or(false);
    let mut pairs = vec![("window_maximized", json!(max))];
    if !max {
        if let (Ok(size), Ok(scale)) = (w.inner_size(), w.scale_factor()) {
            let logical = size.to_logical::<f64>(scale);
            pairs.push(("window_width", json!(logical.width.round() as i64)));
            pairs.push(("window_height", json!(logical.height.round() as i64)));
        }
    }
    studio.put_settings(&pairs);
}

/// WebView2 memory target: low while the window is unfocused, hidden or minimized.
pub fn set_background(app: &AppHandle, background: bool) {
    if let Some(w) = main_window(app) {
        let _ = w.with_webview(move |p| {
            fs_win::webview_memory_low(&p.controller(), background);
        });
    }
}

pub fn minimize(app: &AppHandle) {
    if let Some(w) = main_window(app) {
        let _ = w.minimize();
    }
}

pub fn toggle_maximize(app: &AppHandle) -> bool {
    let Some(w) = main_window(app) else { return false };
    let max = w.is_maximized().unwrap_or(false);
    let _ = if max { w.unmaximize() } else { w.maximize() };
    !max
}

pub fn get_rect(app: &AppHandle) -> Value {
    let Some(w) = main_window(app) else { return Value::Null };
    match (w.outer_position(), w.outer_size()) {
        (Ok(p), Ok(s)) => json!({
            "left": p.x, "top": p.y,
            "right": p.x + s.width as i32, "bottom": p.y + s.height as i32,
        }),
        _ => Value::Null,
    }
}

pub fn set_rect(app: &AppHandle, x: i32, y: i32, width: u32, height: u32) {
    if let Some(w) = main_window(app) {
        let _ = w.set_size(PhysicalSize::new(width.max(1), height.max(1)));
        let _ = w.set_position(PhysicalPosition::new(x, y));
    }
}

pub fn show(app: &AppHandle) {
    if let Some(w) = main_window(app) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Hide to the tray when Close to tray is on. False when the app should quit.
pub fn hide_to_tray(app: &AppHandle, studio: &Studio) -> bool {
    if !studio.setting("close_to_tray").and_then(|v| v.as_bool()).unwrap_or(false) || app.tray_by_id("main").is_none() {
        return false;
    }
    save_state(app, studio);
    if let Some(w) = main_window(app) {
        let _ = w.hide();
    }
    studio.console().info("[*] Application hidden to system tray");
    true
}

/// Save the window, take the background frame rate back, and clear
/// ClientAppSettings.json (when that setting is on).
pub fn shutdown(app: &AppHandle, studio: &Studio) {
    save_state(app, studio);
    studio.fps_leave();
    if studio.setting("auto_clear_json").and_then(|v| v.as_bool()).unwrap_or(true) {
        studio.clear_clientapp_json();
    }
}

pub fn quit(app: &AppHandle, studio: &Studio) {
    shutdown(app, studio);
    app.exit(0);
}
