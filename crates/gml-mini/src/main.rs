#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod macos;
mod placement;
mod server;

#[cfg(target_os = "macos")]
use tauri::window::{Effect, EffectsBuilder};

use tauri::{
    tray::{MouseButton, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};

const USE_TASKBAR: bool = cfg!(windows);
const TRAY_ID: &str = "mini";

fn hide(window: &WebviewWindow) -> tauri::Result<()> {
    placement::remember(window);
    #[cfg(target_os = "macos")]
    macos::highlight(window, false);
    if USE_TASKBAR {
        window.minimize()
    } else {
        window.hide()
    }
}

fn reveal(app: &AppHandle, settings: bool) -> tauri::Result<()> {
    let window = if let Some(window) = app.get_webview_window("pulse") {
        if settings {
            change_server(&window)?;
        }
        window
    } else {
        let window = create_panel(app, settings)?;
        #[cfg(not(target_os = "macos"))]
        placement::restore(&window)?;
        window
    };
    #[cfg(target_os = "macos")]
    if !window.is_visible()? {
        placement::restore(&window)?;
        macos::present(window);
        return Ok(());
    }
    window.unminimize()?;
    window.show()?;
    window.set_focus()
}

fn change_server(window: &WebviewWindow) -> tauri::Result<()> {
    let mut url = server::launcher();
    url.set_query(Some("settings"));
    if window.url()? == url {
        return Ok(());
    }
    window.navigate(url)
}

fn toggle(app: &AppHandle) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window("pulse") {
        if window.is_visible()? && !window.is_minimized()? {
            return hide(&window);
        }
    }
    reveal(app, false)
}

fn report(result: tauri::Result<()>) {
    if let Err(error) = result {
        eprintln!("Could not update Mini window: {error}");
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Hide,
    Resize,
    Drag,
    Server,
}

#[tauri::command]
fn mini_window(window: WebviewWindow, action: Action) -> tauri::Result<()> {
    match action {
        Action::Hide => hide(&window),
        Action::Drag => window.start_dragging(),
        Action::Resize => placement::toggle_size(&window),
        Action::Server => change_server(&window),
    }
}

fn create_panel(app: &AppHandle, settings: bool) -> tauri::Result<WebviewWindow> {
    let handle = app.clone();
    let page = if settings {
        "index.html?settings"
    } else {
        "index.html"
    };
    let window = WebviewWindowBuilder::new(app, "pulse", WebviewUrl::App(page.into()))
        .title("TaleShift Mini")
        .inner_size(placement::WIDTH, placement::HEIGHT)
        .visible(false)
        .focused(!cfg!(target_os = "macos"))
        .visible_on_all_workspaces(cfg!(target_os = "macos"))
        .decorations(false)
        .shadow(false)
        .transparent(true)
        .resizable(true)
        .min_inner_size(placement::MIN_WIDTH, placement::MIN_HEIGHT)
        .skip_taskbar(!USE_TASKBAR)
        .disable_drag_drop_handler()
        .on_navigation(move |url| handle.state::<server::Server>().allows(url))
        .on_new_window(|url, _| {
            if matches!(url.scheme(), "https" | "http") {
                let _ = open::that_detached(url.as_str());
            }
            tauri::webview::NewWindowResponse::Deny
        })
        .build()?;
    #[cfg(target_os = "macos")]
    let _ = window.set_effects(
        EffectsBuilder::new()
            .effect(Effect::Popover)
            .state(tauri::window::EffectState::Active)
            .radius(26.)
            .build(),
    );

    let panel = window.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            report(hide(&panel));
        }
        #[cfg(target_os = "macos")]
        WindowEvent::Focused(false)
            if panel.is_visible().unwrap_or(false)
                && !panel.is_focused().unwrap_or(false)
                && !macos::pressing_icon(&panel) =>
        {
            report(hide(&panel));
        }
        WindowEvent::Moved(_) | WindowEvent::Resized(_) if USE_TASKBAR => {
            let _ = placement::track(&panel);
        }
        _ => {}
    });
    Ok(window)
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let tray = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("TaleShift Mini")
        .show_menu_on_left_click(false);
    #[cfg(target_os = "macos")]
    let tray = {
        app.set_activation_policy(tauri::ActivationPolicy::Accessory);
        macos::install_shortcuts(app)?;
        tray.icon(tauri::include_image!("menu-bar.png"))
            .icon_as_template(true)
    };
    #[cfg(not(target_os = "macos"))]
    let tray = {
        let menu = tauri::menu::MenuBuilder::new(app)
            .text("toggle", "TaleShift Mini")
            .text("server", "Server…")
            .separator()
            .text("quit", "Quit TaleShift Mini")
            .build()?;
        tray.icon(app.default_window_icon().unwrap().clone())
            .menu(&menu)
    };
    #[cfg(target_os = "macos")]
    let click = macos::MenuClick::default();
    tray.on_tray_icon_event(move |tray, event| {
        if let TrayIconEvent::Click {
            button,
            button_state,
            ..
        } = event
        {
            #[cfg(target_os = "macos")]
            let toggle_panel = matches!(button, MouseButton::Left | MouseButton::Right)
                && click.should_toggle(
                    button_state,
                    tray.app_handle()
                        .get_webview_window("pulse")
                        .is_some_and(|window| window.is_visible().unwrap_or(false)),
                );
            #[cfg(not(target_os = "macos"))]
            let toggle_panel =
                button == MouseButton::Left && button_state == tauri::tray::MouseButtonState::Up;
            if toggle_panel {
                report(toggle(tray.app_handle()));
            }
        }
    })
    .on_menu_event(|app, event| match event.id().as_ref() {
        "toggle" => report(toggle(app)),
        "server" => report(reveal(app, true)),
        "quit" => app.exit(0),
        _ => {}
    })
    .build(app)?;
    #[cfg(not(target_os = "macos"))]
    reveal(app.handle(), false)?;
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            report(toggle(app))
        }))
        .manage(server::Server::default())
        .manage(placement::History::default())
        .invoke_handler(tauri::generate_handler![
            server::connect,
            server::server_hint,
            mini_window
        ])
        .setup(setup)
        .build(tauri::generate_context!())
        .expect("TaleShift Mini")
        .run(|app, event| match event {
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => report(reveal(app, false)),
            tauri::RunEvent::ExitRequested { .. } => {
                if let Some(window) = app.get_webview_window("pulse") {
                    placement::remember(&window);
                }
            }
            _ => {}
        });
}
