#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod server;

use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{
    menu::MenuBuilder,
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    window::{Effect, EffectsBuilder},
    AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

const WIDTH: f64 = 372.;
const HEIGHT: f64 = 690.;
#[cfg(any(windows, target_os = "macos"))]
const CORNER_RADIUS: f64 = 26.;

#[derive(Default)]
struct Expanded(AtomicBool);

fn bounds(
    origin: PhysicalPosition<i32>,
    work: PhysicalSize<u32>,
    scale: f64,
    wide: bool,
    top: bool,
) -> (PhysicalSize<u32>, PhysicalPosition<i32>) {
    let pixels = |n: f64| (n * scale).round() as u32;
    let margin = pixels(12.).min(work.width / 4).min(work.height / 4);
    let width = pixels(if wide { 840. } else { WIDTH }).min(work.width - 2 * margin);
    let height = pixels(if wide { 860. } else { HEIGHT }).min(work.height - 2 * margin);
    let x = origin.x + (work.width - margin - width) as i32;
    let y = origin.y
        + if top {
            margin
        } else {
            work.height - margin - height
        } as i32;
    (
        PhysicalSize::new(width, height),
        PhysicalPosition::new(x, y),
    )
}

#[cfg(windows)]
fn clip_backdrop(window: &WebviewWindow, size: PhysicalSize<u32>, scale: f64) {
    use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, DeleteObject, SetWindowRgn};

    let Ok(hwnd) = window.hwnd() else { return };
    let diameter = (2. * CORNER_RADIUS * scale).round() as i32;
    unsafe {
        let region = CreateRoundRectRgn(
            0,
            0,
            size.width as i32 + 1,
            size.height as i32 + 1,
            diameter,
            diameter,
        );
        if !region.is_invalid() && SetWindowRgn(hwnd, Some(region), true) == 0 {
            let _ = DeleteObject(region.into());
        }
    }
}

fn position(window: &WebviewWindow, wide: bool, cursor: bool) -> tauri::Result<()> {
    let monitor = if cursor {
        let p = window.cursor_position()?;
        window.monitor_from_point(p.x, p.y)?
    } else {
        window.current_monitor()?
    };
    if let Some(monitor) = monitor.or(window.primary_monitor()?) {
        let work = monitor.work_area();
        let (size, pos) = bounds(
            work.position,
            work.size,
            monitor.scale_factor(),
            wide,
            cfg!(target_os = "macos"),
        );
        window.set_size(size)?;
        window.set_position(pos)?;
        #[cfg(windows)]
        clip_backdrop(window, size, monitor.scale_factor());
    }
    Ok(())
}

fn reveal(window: &WebviewWindow) -> tauri::Result<()> {
    let wide = window.state::<Expanded>().0.load(Ordering::Relaxed);
    position(window, wide, true)?;
    window.unminimize()?;
    window.show()?;
    window.set_focus()
}

fn toggle(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("pulse") {
        if window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false) {
            let _ = window.hide();
        } else {
            let _ = reveal(&window);
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Hide,
    Resize,
    Drag,
}

#[tauri::command]
fn mini_window(window: WebviewWindow, action: Action) -> tauri::Result<()> {
    match action {
        Action::Hide => window.hide(),
        Action::Drag => window.start_dragging(),
        Action::Resize => {
            let state = window.state::<Expanded>();
            let wide = !state.0.load(Ordering::Relaxed);
            position(&window, wide, false)?;
            state.0.store(wide, Ordering::Relaxed);
            Ok(())
        }
    }
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    app.set_activation_policy(tauri::ActivationPolicy::Accessory);

    let handle = app.handle().clone();
    let window = WebviewWindowBuilder::new(app, "pulse", WebviewUrl::App("index.html".into()))
        .title("TaleShift Mini")
        .inner_size(WIDTH, HEIGHT)
        .visible(false)
        .decorations(false)
        .shadow(false)
        .transparent(true)
        .resizable(false)
        .skip_taskbar(true)
        .disable_drag_drop_handler()
        .on_navigation(move |url| handle.state::<server::Server>().allows(url))
        .on_new_window(|url, _| {
            if matches!(url.scheme(), "https" | "http") {
                let _ = open::that_detached(url.as_str());
            }
            tauri::webview::NewWindowResponse::Deny
        })
        .build()?;
    #[cfg(target_os = "windows")]
    let _ = window.set_effects(EffectsBuilder::new().effect(Effect::Acrylic).build());
    #[cfg(target_os = "macos")]
    let _ = window.set_effects(
        EffectsBuilder::new()
            .effect(Effect::Popover)
            .state(tauri::window::EffectState::Active)
            .radius(CORNER_RADIUS)
            .build(),
    );

    let panel = window.clone();
    window.on_window_event(move |event| {
        #[cfg(windows)]
        if let WindowEvent::ScaleFactorChanged {
            scale_factor,
            new_inner_size,
            ..
        } = event
        {
            clip_backdrop(&panel, *new_inner_size, *scale_factor);
        }
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let _ = panel.hide();
        }
    });

    let menu = MenuBuilder::new(app)
        .text("toggle", "TaleShift Mini")
        .text("server", "Server…")
        .separator()
        .text("quit", "Quit TaleShift Mini")
        .build()?;
    TrayIconBuilder::new()
        .icon(app.default_window_icon().unwrap().clone())
        .tooltip("TaleShift Mini")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                toggle(tray.app_handle());
            }
        })
        .on_menu_event(|app, event| match event.id().as_ref() {
            "toggle" => toggle(app),
            "server" => {
                if let Some(panel) = app.get_webview_window("pulse") {
                    let mut url = server::launcher();
                    url.set_query(Some("settings"));
                    let _ = panel.navigate(url);
                    let _ = reveal(&panel);
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    reveal(&window)?;
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| toggle(app)))
        .manage(server::Server::default())
        .manage(Expanded::default())
        .invoke_handler(tauri::generate_handler![
            server::connect,
            server::server_hint,
            mini_window
        ])
        .setup(setup)
        .run(tauri::generate_context!())
        .expect("TaleShift Mini");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchored_to_the_work_area_at_native_dpi() {
        let origin = PhysicalPosition::new(-1440, 40);
        let work = PhysicalSize::new(1440, 920);
        let (size, pos) = bounds(origin, work, 1.25, false, false);
        assert_eq!(size, PhysicalSize::new(465, 863));
        assert_eq!(pos, PhysicalPosition::new(-480, 82));
        let (size, pos) = bounds(origin, work, 2., true, true);
        assert_eq!(size, PhysicalSize::new(1392, 872));
        assert_eq!(pos, PhysicalPosition::new(-1416, 64));
    }
}
