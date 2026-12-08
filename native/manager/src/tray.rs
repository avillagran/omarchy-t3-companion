#[cfg(not(target_os = "linux"))]
include!("tao_impl.rs");
#[cfg(target_os = "linux")]
pub fn run(
    actions: std::sync::mpsc::Sender<String>,
    commands: std::sync::mpsc::Receiver<serde_json::Value>,
) {
    use crate::tray_render::{render_icon, TrayState};
    use serde_json::{json, Value};
    use std::sync::mpsc;
    use tray_icon::{
        menu::{CheckMenuItem, Menu, MenuEvent, MenuItem},
        Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
    };
    let spanish = std::env::var_os("T3_COMPANION_LIVE").is_some();
    enum Input {
        Menu(MenuEvent),
        Tray(TrayIconEvent),
        Command(Value),
    }
    let (tx, rx) = mpsc::channel();
    let sender = tx.clone();
    MenuEvent::set_event_handler(Some(move |e| {
        let _ = sender.send(Input::Menu(e));
    }));
    let sender = tx.clone();
    TrayIconEvent::set_event_handler(Some(move |e| {
        let _ = sender.send(Input::Tray(e));
    }));
    let sender = tx.clone();
    std::thread::spawn(move || {
        for value in commands {
            let _ = sender.send(Input::Command(value));
        }
        let _ = sender.send(Input::Command(json!({"type":"quit"})));
    });
    let menu = Menu::new();
    let status = MenuItem::new("T3 · Benchmark", false, None);
    let open = MenuItem::new("Abrir T3", true, None);
    let panel = MenuItem::new("Hilos recientes", true, None);
    let app_default = MenuItem::new("Clic → abrir T3", true, None);
    let panel_default = MenuItem::new("Clic → hilos recientes", true, None);
    let server_mode = CheckMenuItem::new(
        crate::server_mode::text("Servidor en segundo plano", "Background server"),
        false,
        false,
        None,
    );
    let quit = MenuItem::new("Salir del gestor", true, None);
    menu.append_items(&[
        &status,
        &open,
        &panel,
        &app_default,
        &panel_default,
        &server_mode,
        &quit,
    ])
    .unwrap();
    let mut server_enabled = false;
    let mut tray_state = TrayState {
        default_action: "panel".into(),
        ..TrayState::default()
    };
    let (pixels, w, h) = render_icon(&tray_state, false);
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(tray_state.tooltip(spanish))
        .with_icon(Icon::from_rgba(pixels, w, h).unwrap())
        .build()
        .unwrap();
    let _ = actions.send("@ready".into());
    let emit = |action: &str| {
        let _ = actions.send(action.into());
    };
    for event in rx {
        match event {
            Input::Menu(e) => {
                if e.id == open.id() {
                    emit("app")
                } else if e.id == panel.id() {
                    emit("toggle")
                } else if e.id == app_default.id() {
                    tray_state.default_action = "app".into();
                    emit("default-app")
                } else if e.id == panel_default.id() {
                    tray_state.default_action = "panel".into();
                    emit("default-panel")
                } else if e.id == server_mode.id() {
                    server_mode.set_checked(server_enabled);
                    emit(if server_enabled {
                        "server-disable"
                    } else {
                        "server-enable"
                    })
                } else if e.id == quit.id() {
                    emit("quit");
                    break;
                }
            }
            Input::Tray(TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }) => emit(if tray_state.default_action == "app" {
                "app"
            } else {
                "toggle"
            }),
            Input::Command(v) => {
                if v["type"] == "quit" {
                    break;
                }
                if v["type"] == "summary" {
                    let prev = tray_state.clone();
                    tray_state.apply(&v);
                    status.set_text(tray_state.status_line(spanish));
                    let server = &v["serverMode"];
                    server_enabled = server["enabled"] == true;
                    server_mode.set_checked(server_enabled);
                    server_mode.set_enabled(
                        server["busy"].is_null()
                            && (server["enabled"] == true || server["available"] == true),
                    );
                    let _ = tray.set_tooltip(Some(tray_state.tooltip(spanish)));
                    if prev.connected != tray_state.connected || prev.counts != tray_state.counts {
                        let (rgba, w, h) = render_icon(&tray_state, false);
                        if let Ok(icon) = Icon::from_rgba(rgba, w, h) {
                            let _ = tray.set_icon(Some(icon));
                        }
                    }
                }
            }
            _ => {}
        }
    }
}
