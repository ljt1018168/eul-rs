// Prevents an extra console window on Windows in release; harmless on macOS.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod battery;
mod smc;
mod stats;
mod sys_extra;
mod tray_text;

use serde_json::Value;
use std::sync::{Arc, Mutex};
use tauri::{
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent}, AppHandle, Manager,
    PhysicalPosition,
};

pub type Shared = Arc<Mutex<Value>>;

#[tauri::command]
fn get_stats(state: tauri::State<Shared>) -> Value {
    state.inner().lock().unwrap().clone()
}

#[tauri::command]
fn kill_process(pid: u32) -> Result<(), String> {
    sys_extra::kill_pid(pid)
}

fn toggle_panel(app: &AppHandle, pos: &PhysicalPosition<f64>) {
    let Some(w) = app.get_webview_window("main") else { return };
    if w.is_visible().unwrap_or(false) {
        let _ = w.hide();
        return;
    }
    let scale = w.scale_factor().unwrap_or(2.0).max(1.0);
    let (mw, mh) = (360.0, 860.0);
    let mut x = pos.x / scale - mw / 2.0;
    let mut y = pos.y / scale + 10.0;
    if let Ok(Some(mon)) = w.current_monitor() {
        let mon_pos = mon.position();
        let mon_size = mon.size();
        let sw = mon_size.width as f64 / scale;
        let sh = mon_size.height as f64 / scale;
        let ox = mon_pos.x as f64 / scale;
        let oy = mon_pos.y as f64 / scale;
        // If the tray event reported Cocoa bottom-left coords, flip to top-left.
        if y > oy + sh / 2.0 {
            y = oy + sh - y + 10.0;
        }
        x = x.clamp(ox + 4.0, (ox + sw - mw - 4.0).max(ox + 4.0));
        y = y.clamp(oy + 28.0, (oy + sh - mh - 4.0).max(oy + 28.0));
    }
    let _ = w.set_position(tauri::LogicalPosition::new(x, y));
    let _ = w.show();
    let _ = w.set_focus();
}

fn main() {
    // CLI self-check: `eul-rs --dump` prints one stats snapshot as JSON and exits.
    if std::env::args().any(|a| a == "--dump") {
        stats::dump_once();
        return;
    }
    // Diagnostics: render menu-bar text samples to /tmp PNGs.
    let mut args = std::env::args().skip(1);
    if let Some(arg) = args.next() {
        if arg == "--tray-test" {
            tray_text::tray_test();
            return;
        }
        if arg == "--smc-keys" {
            let prefix = args.next().unwrap_or_default();
            if let Some(mut conn) = smc::connect() {
                for k in conn.list_all_keys() {
                    if k.starts_with(&prefix) {
                        let v = conn.read_f64(&k);
                        println!("{:6} = {:?}", k, v);
                    }
                }
            } else {
                eprintln!("SMC unavailable");
            }
            return;
        }
    }

    let shared: Shared = Arc::new(Mutex::new(Value::Null));

    tauri::Builder::default()
        .manage(shared.clone())
        .invoke_handler(tauri::generate_handler![get_stats, kill_process])
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            stats::spawn_collector(shared.clone());
            tray_text::spawn_title_updater(app.handle().clone(), shared.clone());

            let quit =
                tauri::menu::MenuItem::with_id(app, "quit", "退出 eul-rs", true, None::<&str>)?;
            let menu = tauri::menu::Menu::with_items(app, &[&quit])?;

            TrayIconBuilder::with_id("main")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| {
                    if event.id().as_ref() == "quit" {
                        app.exit(0);
                    }
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        position,
                        ..
                    } = event
                    {
                        toggle_panel(tray.app_handle(), &position);
                    }
                })
                .build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Focused(false) = event {
                if window.label() == "main" {
                    let _ = window.hide();
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running eul-rs");
}
