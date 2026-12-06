#[cfg(not(target_os = "linux"))]
include!("tao_impl.rs");
#[cfg(target_os = "linux")]
pub fn run(
    actions: std::sync::mpsc::Sender<String>,
    commands: std::sync::mpsc::Receiver<serde_json::Value>,
) {
    use serde_json::{json, Value};
    use std::sync::mpsc;
    use tray_icon::{
        menu::{Menu, MenuEvent, MenuItem},
        MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
    };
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
    let quit = MenuItem::new("Salir del gestor", true, None);
    menu.append_items(&[&status, &open, &panel, &app_default, &panel_default, &quit])
        .unwrap();
    let mut pixels = vec![0u8; 32 * 32 * 4];
    for y in 4..28 {
        for x in 4..28 {
            let p = (y * 32 + x) * 4;
            pixels[p] = 100;
            pixels[p + 1] = 150;
            pixels[p + 2] = 245;
            pixels[p + 3] = 255;
        }
    }
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("T3 companion benchmark")
        .with_icon(tray_icon::Icon::from_rgba(pixels, 32, 32).unwrap())
        .build()
        .unwrap();
    let mut default_action = "panel".to_string();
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
                    emit("panel")
                } else if e.id == app_default.id() {
                    default_action = "app".into();
                    emit("default-app")
                } else if e.id == panel_default.id() {
                    default_action = "panel".into();
                    emit("default-panel")
                } else if e.id == quit.id() {
                    emit("quit");
                    break;
                }
            }
            Input::Tray(TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }) => emit(&default_action),
            Input::Command(v) => {
                if v["type"] == "quit" {
                    break;
                }
                if v["type"] == "summary" {
                    if let Some(text) = v["summary"].as_str() {
                        status.set_text(text);
                        let _ = tray.set_tooltip(Some(text));
                    }
                    if let Some(action) = v["defaultAction"].as_str() {
                        default_action = action.into();
                    }
                }
            }
            _ => {}
        }
    }
}
