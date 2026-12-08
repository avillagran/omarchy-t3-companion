#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod appearance;
mod ico;
mod project_icons;
mod provider_paths;
mod sidebar;
#[path = "../../thread_metadata.rs"]
#[allow(dead_code)]
mod thread_metadata;
use fltk::prelude::*;
use fltk_omarchy::{
    edit::Composer,
    layout::{self, FlexExt},
    popups::{PopupItem, PopupMenu},
    text::{Message, RichLabel, RichText},
    tr,
    widgets::{glyph, ActionButton, Button, Label, TextStyle, Tone},
    App, AppWindow, ListModel, State, Subscription,
};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::HashMap,
    io::{self, BufRead},
};
thread_local! {static UI:RefCell<Option<Ui>>=const{RefCell::new(None)};}
fn emit(v: Value) {
    println!("{v}");
}
fn enqueue(v: Value) {
    fltk_omarchy::task::post(move || {
        UI.with(|slot| {
            if let Some(ui) = slot.borrow_mut().as_mut() {
                ui.receive(v);
            }
        })
    });
}
struct Ui {
    win: AppWindow,
    model: ListModel<String, Value>,
    expanded: Option<String>,
    title: State<String>,
    draft: State<String>,
    busy: State<bool>,
    notice: State<String>,
    reply_notice: bool,
    selected: State<Option<usize>>,
    open_app: State<bool>,
    preview: RichText,
    preview_model: ListModel<String, Value>,
    first_preview: bool,
    detail: fltk::group::Flex,
    preview_text: String,
    settings: ActionButton,
    drafts: HashMap<String, String>,
    _subs: Vec<Subscription>,
    font_loaded: bool,
    sidebar: sidebar::Sidebar,
    server: ServerCard,
}
/// The background server card: the welcome offer, progress while it switches, and the outcome.
struct ServerCard {
    body: fltk::group::Flex,
    card: fltk::group::Flex,
    label: RichLabel,
    offer: fltk::group::Flex,
    ack: fltk::group::Flex,
    summary: Value,
    was_busy: bool,
    acked: Option<String>,
}
impl ServerCard {
    fn apply(&mut self, summary: Value) {
        let busy = summary["busy"].as_str();
        let error = summary["error"].as_str().map(str::to_owned);
        let finished = self.was_busy && busy.is_none() && error.is_none();
        self.was_busy = busy.is_some();
        let (text, offer, ack) = if let Some(step) = busy {
            let step = match step {
                "closing" => tr!("Closing T3…"),
                "starting" => tr!("Starting the background server…"),
                "pairing" => tr!(
                    "Connecting T3 to the server. When T3 asks “Add the backend…?”, click Confirm."
                ),
                "stopping" => tr!("Stopping the background server…"),
                _ => tr!("Opening T3…"),
            };
            (Some(step), false, false)
        } else if error.is_some() && self.acked != error {
            (error.clone(), false, true)
        } else if finished {
            self.acked = None;
            let done = if summary["enabled"] == true {
                tr!("Done. Quit T3 whenever you like; the server and your agents keep running.")
            } else {
                tr!("Done. T3 runs its own server again.")
            };
            (Some(done), false, true)
        } else if summary["welcome"] == true {
            (Some(tr!("Keep T3's server running in the background: quit the app completely to free memory while your agents keep working. T3 restarts once; click Confirm when it asks to add the backend.")), true, false)
        } else {
            (None, false, false)
        };
        if let Some(text) = &text {
            // Set synchronously: the label refits itself to one line, and the card size must win.
            self.label.set_markdown(text);
            self.fit(text, offer || ack);
        }
        if self.summary["error"] != summary["error"] && error.is_none() {
            self.acked = None;
        }
        self.summary = summary;
        layout::set_visible(&self.offer, offer);
        layout::set_visible(&self.ack, ack);
        layout::set_visible(&self.card, text.is_some());
    }
    /// Sizes the card to its wrapped text: the label centers vertically in whatever it is given.
    fn fit(&mut self, text: &str, buttons: bool) {
        let width = (self.body.w() - 28).max(200);
        let mut lines = 1;
        let mut line = String::new();
        for word in text.split_whitespace() {
            let next = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            // The offscreen measure runs a little narrower than the rendered font.
            let measured = fltk_omarchy::widgets::measure_offscreen(&next, 14) * 11 / 10;
            if !line.is_empty() && measured > width {
                lines += 1;
                line = word.to_owned();
            } else {
                line = next;
            }
        }
        let text_h = lines * 20;
        self.card.fixed(&*self.label, text_h);
        self.body.fixed(
            &self.card,
            16 + 18 + 6 + text_h + if buttons { 6 + 28 } else { 0 },
        );
    }
    fn acknowledge(&mut self) {
        self.acked = self.summary["error"].as_str().map(str::to_owned);
        self.was_busy = false;
        let summary = self.summary.clone();
        self.apply(summary);
        layout::set_visible(&self.card, false);
    }
}
impl Ui {
    fn report(&self) {
        emit(
            json!({"type":"ui-state","rowStyle":"t3-sidebar","fontLoaded":self.font_loaded,"sidebar":self.sidebar.diagnostics(),"previewScroll":self.preview.scroll_offset(),"previewFollowing":self.preview.is_following(),"rows":self.model.len(),"expanded":self.expanded,"draft":if self.expanded.is_some(){self.draft.get()}else{String::new()},"preview":if self.expanded.is_some(){self.preview_text.as_str()}else{""}}),
        );
    }
    fn expand(&mut self, id: String) {
        if let Some(old) = self.expanded.take() {
            self.drafts.insert(old, self.draft.get());
        }
        self.reply_notice = false;
        self.expanded = Some(id.clone());
        self.preview_model.sync_from(vec![]);
        self.preview_text.clear();
        self.first_preview = true;
        let index = (0..self.model.len()).find(|&i| {
            self.model
                .with_at(i, |t| t["threadId"] == id)
                .unwrap_or(false)
        });
        if self.selected.get() != index {
            self.selected.set(index);
        }
        let title = index
            .and_then(|i| {
                self.model
                    .with_at(i, |t| t["title"].as_str().unwrap_or("").to_owned())
            })
            .unwrap_or_default();
        self.title.set(title);
        self.draft
            .set(self.drafts.get(&id).cloned().unwrap_or_default());
        layout::set_visible(&self.detail, true);
        emit(json!({"type":"preview","threadId":id}));
    }
    fn reply(&mut self) {
        if self.busy.get() {
            return;
        }
        if let Some(id) = &self.expanded {
            let text = self.draft.get();
            if !text.trim().is_empty() {
                self.reply_notice = true;
                self.notice.set(tr!("Sending…"));
                self.busy.set(true);
                emit(json!({"type":"send","threadId":id,"text":text}));
            }
        }
    }
    fn receive(&mut self, v: Value) {
        let id = v["threadId"].as_str().unwrap_or("bench-0").to_string();
        match v["type"].as_str().unwrap_or("") {
            "snapshot" => {
                if let Some(items) = v["threads"].as_array() {
                    let mut items = items.clone();
                    items.sort_by(|a, b| {
                        thread_metadata::activity(b)
                            .cmp(&thread_metadata::activity(a))
                            .then_with(|| a["threadId"].as_str().cmp(&b["threadId"].as_str()))
                    });
                    self.sidebar.sync_snapshot(items);
                    if let Some(notice) = v["notice"].as_str().filter(|_| !self.reply_notice) {
                        self.notice.set(notice.into());
                    }
                    if v["serverMode"].is_object() && v["serverMode"] != self.server.summary {
                        self.server.apply(v["serverMode"].clone());
                    }
                    let action = v["defaultAction"] == "app";
                    if self.open_app.get() != action {
                        self.open_app.set(action);
                    }
                }
            }
            "preview" => {
                if self.expanded.as_deref() != Some(id.as_str()) {
                    return;
                }
                self.preview_text = v["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|m| {
                        format!(
                            "{}\n{}",
                            if m["role"] == "user" {
                                tr!("You")
                            } else {
                                "T3".into()
                            },
                            m["text"].as_str().unwrap_or("")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let messages = v["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .enumerate()
                    .map(|(index, message)| {
                        let mut message = message.clone();
                        if !message["id"].is_string() {
                            message["id"] = json!(format!("legacy-{index}"));
                        }
                        message
                    })
                    .collect::<Vec<_>>();
                self.preview_model.sync_from(messages);
                if self.first_preview {
                    self.preview.scroll_to_bottom();
                    self.first_preview = false;
                }
                if self.draft.get().is_empty() {
                    self.draft.set(v["draft"].as_str().unwrap_or("").into());
                }
            }
            "error" | "connection-error" => {
                self.reply_notice = true;
                self.busy.set(false);
                self.notice
                    .set(v["message"].as_str().unwrap_or("T3 request failed").into());
            }
            "sent" => {
                self.reply_notice = true;
                self.busy.set(false);
                self.notice.set(tr!("Reply queued"));
                if self.expanded.as_deref() == Some(id.as_str()) {
                    self.draft.set(String::new());
                }
                self.drafts.remove(&id);
            }
            "select" => self.expand(id),
            "collapse" => {
                if let Some(id) = self.expanded.take() {
                    self.drafts.insert(id, self.draft.get());
                }
                layout::set_visible(&self.detail, false);
            }
            "draft-changed" => {
                if let Some(id) = &self.expanded {
                    emit(json!({"type":"draft","threadId":id,"text":self.draft.get()}));
                }
            }
            "preferences" => {
                let server = &self.server.summary;
                let mut items = vec![
                    PopupItem::new(glyph::PLAY, &tr!("Click opens T3"))
                        .checked(self.open_app.get()),
                    PopupItem::new(glyph::PLAY, &tr!("Click opens recent threads"))
                        .checked(!self.open_app.get()),
                ];
                let switchable = server["busy"].is_null()
                    && (server["enabled"] == true || server["available"] == true);
                if switchable {
                    items.push(
                        PopupItem::new(glyph::PLAY, &tr!("Background server"))
                            .checked(server["enabled"] == true),
                    );
                }
                let enabled = server["enabled"] == true;
                PopupMenu::open(&*self.settings, items, move |index| match index {
                    2 => emit(
                        json!({"type":"server-mode","text":if enabled {"disable"} else {"enable"}}),
                    ),
                    _ => enqueue(json!({"type":"default-choice","app":index==0})),
                });
            }
            "server-mode" => self.server.apply(v),
            "server-enable" => emit(json!({"type":"server-mode","text":"enable"})),
            "server-dismiss" => {
                emit(json!({"type":"server-mode","text":"dismiss"}));
                layout::set_visible(&self.server.card, false);
            }
            "server-ack" => self.server.acknowledge(),
            "default-choice" => {
                let choice = v["app"].as_bool().unwrap_or(false);
                if self.open_app.get() != choice {
                    self.open_app.set(choice);
                }
            }
            "default-changed" => {
                emit(json!({"type":"default","text":if self.open_app.get(){"app"}else{"panel"}}))
            }
            "send-button" => self.reply(),
            "open-button" => {
                if let Some(id) = &self.expanded {
                    emit(json!({"type":"open","threadId":id}));
                }
            }
            "drive" => match v["action"].as_str().unwrap_or("") {
                "expand" => {
                    if self.expanded.is_none() {
                        self.expand(id);
                    }
                }
                "collapse" => self.receive(json!({"type":"collapse"})),
                "draft" => self.draft.set(v["text"].as_str().unwrap_or("").into()),
                "send" => self.reply(),
                "open" => self.receive(json!({"type":"open-button"})),
                "app" => emit(json!({"type":"app"})),
                "capture" => {
                    if let Ok(path) = std::env::var("BENCH_CAPTURE_PATH") {
                        fltk_omarchy::app::flush();
                        let _ = std::fs::write(
                            format!("{path}.tree.json"),
                            fltk_omarchy::testkit::tree_json(&*self.win),
                        );
                        let (w, h) = (self.win.w() as u32, self.win.h() as u32);
                        if let Some(pixels) = fltk_omarchy::window::read_pixels(&mut self.win) {
                            if let Err(e) = fltk_omarchy::png::write(
                                std::path::Path::new(&path),
                                w,
                                h,
                                3,
                                &pixels,
                            ) {
                                eprintln!("snapshot error: {e}");
                            }
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
        self.report();
    }
}
fn main() {
    // The T3 palette must survive desktop theme changes on every OS.
    let app = App::without_theme_watch("dev.t3.bench.omarchy.fltk");
    let appearance_error = appearance::apply().err().map(|e| e.to_string());
    fltk_omarchy::i18n::load(r#"{"es":{"Preferences":"Preferencias","Click opens recent threads":"Clic: hilos recientes","Recent threads":"Hilos recientes","Open T3":"Abrir T3","Reply":"Responder","Open thread":"Ir al chat ↗","Close preview":"Cerrar visor","Click opens T3":"Clic: abrir T3","Fixture workload — no real agents":"Carga de prueba común · sin agentes reales","Replies are queued":"Las respuestas se envían en cola.","Reply queued":"Respuesta encolada","Write a reply…":"Escribe una respuesta…","You":"Tú","Sending…":"Enviando…","Background server":"Servidor en segundo plano","Turn on":"Activar","Not now":"Ahora no","OK":"Entendido","Closing T3…":"Cerrando T3…","Starting the background server…":"Iniciando el servidor en segundo plano…","Connecting T3 to the server. When T3 asks “Add the backend…?”, click Confirm.":"Conectando T3 con el servidor. Cuando T3 pregunte «Add the backend…?», pulsa Confirm.","Stopping the background server…":"Deteniendo el servidor en segundo plano…","Opening T3…":"Abriendo T3…","Done. Quit T3 whenever you like; the server and your agents keep running.":"Listo. Cierra T3 cuando quieras: el servidor y tus agentes siguen funcionando.","Done. T3 runs its own server again.":"Listo. T3 vuelve a usar su propio servidor.","Keep T3's server running in the background: quit the app completely to free memory while your agents keep working. T3 restarts once; click Confirm when it asks to add the backend.":"Deja el servidor de T3 corriendo en segundo plano: cierra la app por completo para liberar memoria mientras tus agentes siguen trabajando. T3 se reinicia una vez: pulsa Confirm cuando pida agregar el servidor («Add the backend»)."}}"#).unwrap();
    fltk_omarchy::i18n::set_locale(if std::env::var_os("T3_COMPANION_LIVE").is_some() {
        "es"
    } else {
        "en"
    });
    let mut win = AppWindow::new(&format!("T3 · {}", tr!("Recent threads")), 420, 720);
    if std::env::var_os("T3_COMPANION_LIVE").is_some() {
        win.set_mode(fltk_omarchy::window::Mode::Floating);
    }
    let settings = win
        .header()
        .action(glyph::SETTINGS, &tr!("Preferences"), || {
            enqueue(json!({"type":"preferences"}))
        });
    win.header()
        .action("↗", &tr!("Open T3"), || emit(json!({"type":"app"})));
    let mut body = win.body();
    body.set_margins(4, 12, 4, 4);
    body.set_spacing(4);
    if let Some(error) = &appearance_error {
        body.fit(&*Label::new(error));
    }
    let mut server_card = layout::column();
    server_card.set_margins(10, 8, 10, 8);
    server_card.set_spacing(6);
    server_card.fixed(
        &*Label::styled(&tr!("Background server"), TextStyle::BodySmall).bold(),
        18,
    );
    let server_label = RichLabel::new("");
    server_card.fixed(&*server_label, 20);
    let mut offer = layout::row();
    offer.set_spacing(8);
    offer.fit(
        &*Button::new(&tr!("Turn on"))
            .primary()
            .font_size(12)
            .on_click(|| enqueue(json!({"type":"server-enable"}))),
    );
    offer.fit(
        &*Button::new(&tr!("Not now"))
            .font_size(12)
            .on_click(|| enqueue(json!({"type":"server-dismiss"}))),
    );
    offer.end();
    server_card.fixed(&offer, 28);
    let mut ack = layout::row();
    ack.fit(
        &*Button::new(&tr!("OK"))
            .font_size(12)
            .on_click(|| enqueue(json!({"type":"server-ack"}))),
    );
    ack.end();
    server_card.fixed(&ack, 28);
    server_card.end();
    body.fixed(&server_card, 150);
    layout::set_visible(&server_card, false);
    let open_app = State::new(false);
    let model = ListModel::new(|t: &Value| t["threadId"].as_str().unwrap().to_string());
    let selected = State::new(None::<usize>);
    let list = sidebar::Sidebar::new(&model, &selected, |id| {
        enqueue(json!({"type":"select","threadId":id}))
    });
    let mut detail = layout::column();
    detail.set_spacing(8);
    let title = State::new(String::new());
    let mut heading = layout::row();
    heading.set_margins(10, 0, 2, 0);
    heading.add(&*Label::styled("", TextStyle::BodySmall).bold().bind(&title));
    heading.fit(
        &*Button::new(&tr!("Open thread"))
            .font_size(12)
            .on_click(|| enqueue(json!({"type":"open-button"}))),
    );
    heading.fit(
        &*ActionButton::new("×", &tr!("Close preview"))
            .on_click(|| enqueue(json!({"type":"collapse"}))),
    );
    heading.end();
    detail.fixed(&heading, 28);
    let preview_model = ListModel::new(|v: &Value| v["id"].as_str().unwrap_or("").to_owned());
    let preview = RichText::new()
        .stick_to_bottom(true)
        .scroll_feel(fltk_omarchy::scroll::Feel::Adaptive);
    preview.bind_model(&preview_model, |message| {
        Message::markdown(&format!(
            "**{}**\n\n{}",
            if message["role"] == "user" {
                tr!("You")
            } else {
                "T3".into()
            },
            message["text"].as_str().unwrap_or("")
        ))
    });
    detail.add(&*preview);
    let draft = State::new(String::new());
    let busy = State::new(false);
    let composer = Composer::new()
        .card()
        .submit_icon("\u{f062}")
        .placeholder(&tr!("Write a reply…"))
        .bind(&draft)
        .busy(&busy)
        .clear_on_submit(false)
        .on_submit(|_| enqueue(json!({"type":"send-button"})));
    composer.area().lines(1, 3);
    composer.layout();
    // fit, not fixed: the composer refits its slot as the draft grows to three lines.
    detail.fit(&*composer);
    detail.end();
    body.fixed(&detail, 340);
    let notice = State::new(String::new());
    // Side margins keep the status clear of the window's corner resize grips.
    let mut footer = layout::row();
    footer.set_margins(18, 0, 18, 0);
    footer.add(
        &*Label::styled("", TextStyle::Caption)
            .tone(Tone::Dim)
            .center()
            .bind(&notice),
    );
    footer.end();
    body.fixed(&footer, 20);
    layout::set_visible(&detail, false);
    win.end();
    let subs = vec![
        draft.subscribe(|_| enqueue(json!({"type":"draft-changed"}))),
        open_app.subscribe(|_| enqueue(json!({"type":"default-changed"}))),
    ];
    if let Ok(raw) = std::env::var("T3_COMPANION_ANCHOR") {
        let parts: Vec<i32> = raw
            .split(',')
            .filter_map(|n| n.trim().parse::<i32>().ok())
            .collect();
        if parts.len() == 4 {
            let (ax, ay, aw, ah) = (parts[0], parts[1], parts[2], parts[3]);
            let screen = fltk::app::screen_num(ax + aw / 2, ay + ah / 2);
            let (sx, sy, sw, sh) = fltk::app::screen_work_area(screen);
            let w = win.w();
            let h = win.h().min((sh - 16).max(320));
            if h < win.h() {
                win.set_size(w, h);
            }
            let min_x = sx + 8;
            let max_x = (sx + sw - w - 8).max(min_x);
            let x = (ax + aw / 2 - w / 2).clamp(min_x, max_x);
            let min_y = sy + 6;
            let max_y = (sy + sh - h - 8).max(min_y);
            let y = (ay + ah + 6).clamp(min_y, max_y);
            win.set_pos(x, y);
        }
    }
    win.show();
    UI.with(|slot| {
        *slot.borrow_mut() = Some(Ui {
            win,
            model,
            expanded: None,
            title,
            draft,
            busy,
            notice,
            reply_notice: false,
            selected,
            open_app,
            preview,
            preview_model,
            first_preview: false,
            detail,
            preview_text: String::new(),
            settings,
            drafts: HashMap::new(),
            _subs: subs,
            font_loaded: appearance_error.is_none(),
            sidebar: list,
            server: ServerCard {
                body: body.clone(),
                card: server_card,
                label: server_label,
                offer,
                ack,
                summary: Value::Null,
                was_busy: false,
                acked: None,
            },
        })
    });
    std::thread::spawn(|| {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str(&line) {
                enqueue(v);
            }
        }
        App::quit();
    });
    emit(
        json!({"type":"ready","animationsEnabled":fltk_omarchy::anim::enabled(),"fontLoaded":appearance_error.is_none(),"rowStyle":"t3-sidebar"}),
    );
    app.run();
}
