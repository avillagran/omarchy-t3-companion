use serde_json::{json, Value};
#[cfg(target_os = "macos")]
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
use tao::{
    event::{Event, StartCause},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopWindowTarget},
};
use tray_icon::{
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    Icon, MouseButton, MouseButtonState, Rect, TrayIconBuilder, TrayIconEvent,
};

use crate::tray_render::{render_icon, TrayState};

enum Input {
    Menu(MenuEvent),
    Tray(TrayIconEvent),
    Command(Value),
}

fn logical_anchor<T>(rect: Rect, target: &EventLoopWindowTarget<T>) -> Option<String> {
    if rect.size.width == 0 && rect.size.height == 0 {
        return None;
    }
    let scale = target
        .available_monitors()
        .find(|m| {
            let p = m.position();
            let s = m.size();
            let rx = rect.position.x;
            let ry = rect.position.y;
            rx >= p.x as f64
                && rx < (p.x as f64 + s.width as f64)
                && ry >= p.y as f64
                && ry < (p.y as f64 + s.height as f64)
        })
        .or_else(|| target.primary_monitor())
        .map_or(1.0, |m| m.scale_factor())
        .max(1.0);
    let x = (rect.position.x / scale).round() as i32;
    let y = (rect.position.y / scale).round() as i32;
    let w = (rect.size.width as f64 / scale).round() as i32;
    let h = (rect.size.height as f64 / scale).round() as i32;
    Some(format!("anchor:{x},{y},{w},{h}"))
}

pub fn run(
    actions: std::sync::mpsc::Sender<String>,
    commands: std::sync::mpsc::Receiver<serde_json::Value>,
) {
    let spanish = std::env::var_os("T3_COMPANION_LIVE").is_some();
    let wide = cfg!(target_os = "macos");

    #[cfg(target_os = "macos")]
    let mut events = EventLoopBuilder::<Input>::with_user_event().build();
    #[cfg(not(target_os = "macos"))]
    let events = EventLoopBuilder::<Input>::with_user_event().build();

    #[cfg(target_os = "macos")]
    events.set_activation_policy(ActivationPolicy::Accessory);

    let proxy = events.create_proxy();
    MenuEvent::set_event_handler(Some(move |e| {
        let _ = proxy.send_event(Input::Menu(e));
    }));
    let proxy = events.create_proxy();
    TrayIconEvent::set_event_handler(Some(move |e| {
        let _ = proxy.send_event(Input::Tray(e));
    }));
    let proxy = events.create_proxy();
    std::thread::spawn(move || {
        for value in commands {
            let _ = proxy.send_event(Input::Command(value));
        }
        let _ = proxy.send_event(Input::Command(json!({"type": "quit"})));
    });

    let emit = move |action: &str| {
        let _ = actions.send(action.into());
    };

    let t = move |es: &'static str, en: &'static str| if spanish { es } else { en };
    let menu = Menu::new();
    let status = MenuItem::new(t("T3 · Conectando…", "T3 · Connecting…"), false, None);
    let toggle_panel = MenuItem::new(
        t("Mostrar hilos recientes", "Show recent threads"),
        true,
        None,
    );
    let open = MenuItem::new(t("Abrir T3", "Open T3"), true, None);
    let refresh = MenuItem::new(t("Actualizar", "Refresh"), true, None);
    let sep1 = PredefinedMenuItem::separator();
    let panel_default = CheckMenuItem::new(
        t("Clic → hilos recientes", "Click → recent threads"),
        true,
        true,
        None,
    );
    let app_default =
        CheckMenuItem::new(t("Clic → abrir T3", "Click → open T3"), true, false, None);
    let server_mode = CheckMenuItem::new(
        t("Servidor en segundo plano", "Background server"),
        false,
        false,
        None,
    );
    let sep2 = PredefinedMenuItem::separator();
    let update_restart = MenuItem::new(
        t(
            "Reiniciar T3 para aplicar actualización",
            "Restart T3 to apply update",
        ),
        false,
        None,
    );
    let update_check = MenuItem::new(
        t("Buscar actualizaciones de T3", "Check for T3 updates"),
        true,
        None,
    );
    let update_rollback = MenuItem::new(
        t("Volver a la versión anterior", "Roll back T3"),
        false,
        None,
    );
    let sep3 = PredefinedMenuItem::separator();
    let quit = MenuItem::new(t("Salir de T3 Companion", "Quit T3 Companion"), true, None);

    menu.append_items(&[
        &status,
        &toggle_panel,
        &open,
        &refresh,
        &sep1,
        &panel_default,
        &app_default,
        &server_mode,
        &sep2,
        &update_restart,
        &update_check,
        &update_rollback,
        &sep3,
        &quit,
    ])
    .unwrap();

    let mut server_enabled = false;
    let mut tray_state = TrayState {
        default_action: "panel".into(),
        ..TrayState::default()
    };
    let mut icon = None;

    events.run(move |event, target, control| {
        *control = ControlFlow::Wait;
        match event {
            Event::NewEvents(StartCause::Init) => {
                let (rgba, w, h) = render_icon(&tray_state, wide);
                let builder = TrayIconBuilder::new()
                    .with_menu(Box::new(menu.clone()))
                    .with_menu_on_left_click(false)
                    .with_tooltip(tray_state.tooltip(spanish))
                    .with_icon(Icon::from_rgba(rgba, w, h).unwrap());
                icon = Some(builder.build().unwrap());
                emit("@ready");
            }
            Event::UserEvent(Input::Menu(e)) => {
                if e.id == open.id() {
                    emit("app");
                } else if e.id == toggle_panel.id() {
                    if let Some(rect) = icon.as_ref().and_then(|t| t.rect()) {
                        if let Some(a) = logical_anchor(rect, target) {
                            emit(&a);
                        }
                    }
                    emit("toggle");
                } else if e.id == refresh.id() {
                    emit("refresh");
                } else if e.id == app_default.id() {
                    tray_state.default_action = "app".into();
                    app_default.set_checked(true);
                    panel_default.set_checked(false);
                    emit("default-app");
                } else if e.id == panel_default.id() {
                    tray_state.default_action = "panel".into();
                    panel_default.set_checked(true);
                    app_default.set_checked(false);
                    emit("default-panel");
                } else if e.id == server_mode.id() {
                    // The check mark follows the manager's summary, not the click.
                    server_mode.set_checked(server_enabled);
                    emit(if server_enabled {
                        "server-disable"
                    } else {
                        "server-enable"
                    });
                } else if e.id == update_restart.id() {
                    emit("update-restart");
                } else if e.id == update_check.id() {
                    emit("update-check");
                } else if e.id == update_rollback.id() {
                    emit("update-rollback");
                } else if e.id == quit.id() {
                    emit("quit");
                    icon.take();
                    *control = ControlFlow::Exit;
                }
            }
            Event::UserEvent(Input::Tray(TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                rect,
                ..
            })) => {
                if let Some(a) = logical_anchor(rect, target) {
                    emit(&a);
                }
                if tray_state.default_action == "app" {
                    emit("app");
                } else {
                    emit("toggle");
                }
            }
            Event::UserEvent(Input::Tray(TrayIconEvent::Click {
                button: MouseButton::Middle,
                button_state: MouseButtonState::Up,
                rect,
                ..
            })) => {
                if let Some(a) = logical_anchor(rect, target) {
                    emit(&a);
                }
                emit("toggle");
            }
            Event::UserEvent(Input::Command(v)) => {
                if v["type"] == "quit" {
                    icon.take();
                    *control = ControlFlow::Exit;
                } else if v["type"] == "summary" {
                    let prev = tray_state.clone();
                    tray_state.apply(&v);
                    status.set_text(tray_state.status_line(spanish));
                    toggle_panel.set_text(if tray_state.panel_open {
                        t("Ocultar hilos recientes", "Hide recent threads")
                    } else {
                        t("Mostrar hilos recientes", "Show recent threads")
                    });
                    let is_app = tray_state.default_action == "app";
                    app_default.set_checked(is_app);
                    panel_default.set_checked(!is_app);
                    update_restart.set_enabled(tray_state.update.pending_restart);
                    let server = &v["serverMode"];
                    server_enabled = server["enabled"] == true;
                    server_mode.set_checked(server_enabled);
                    server_mode.set_enabled(
                        server["busy"].is_null()
                            && (server["enabled"] == true || server["available"] == true),
                    );
                    update_rollback.set_enabled(tray_state.update.has_previous);
                    if let Some(tray) = &icon {
                        let _ = tray.set_tooltip(Some(tray_state.tooltip(spanish)));
                        if prev.connected != tray_state.connected
                            || prev.counts != tray_state.counts
                            || prev.update.pending_restart != tray_state.update.pending_restart
                            || prev.update.error != tray_state.update.error
                            || prev.update.problems != tray_state.update.problems
                        {
                            let (rgba, w, h) = render_icon(&tray_state, wide);
                            if let Ok(new_icon) = Icon::from_rgba(rgba, w, h) {
                                let _ = tray.set_icon(Some(new_icon));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    });
}
