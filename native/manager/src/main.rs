#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod assets;
mod client_rpc;
mod live;
mod presentation;
mod read_state;
mod server_mode;
#[path = "../../thread_metadata.rs"]
mod thread_metadata;
mod tray;
mod tray_render;
mod updates;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};
fn emit(v: Value) {
    if std::env::var_os("T3_COMPANION_LIVE").is_some() && v["event"] == "ui" {
        return;
    }
    println!("{v}");
}
struct State {
    config: Value,
    live: Option<live::Backend>,
    origin: String,
    snapshot: Value,
    drafts: HashMap<String, String>,
    action: String,
    last_ui: Value,
    helper: Option<Child>,
    helper_in: Option<ChildStdin>,
    commands: Option<mpsc::Sender<Value>>,
    popup: Option<Child>,
    popup_in: Option<ChildStdin>,
    clients: Vec<mpsc::Sender<String>>,
    connected: bool,
    update: Value,
    updates: Option<mpsc::Sender<String>>,
    server: Option<mpsc::Sender<String>>,
    server_mode: Value,
    anchor: Option<(i32, i32, i32, i32)>,
}
impl State {
    fn sync_tray(&mut self) {
        let payload = json!({
            "type": "summary",
            "summary": self.snapshot["summary"],
            "defaultAction": self.action,
            "connected": self.connected,
            "panelOpen": self.popup.is_some(),
            "counts": self.snapshot["counts"],
            "update": self.update,
            "serverMode": self.server_mode,
        });
        self.tray(payload);
    }
    fn publish(&mut self, connected: bool) {
        self.connected = connected;
        if let Err(error) = presentation::publish(
            &self.config,
            &self.snapshot,
            &self.update,
            self.popup.is_some(),
            connected,
        ) {
            eprintln!("Cannot publish bar status: {error}");
        }
        self.sync_tray();
    }
    fn republish(&mut self) {
        let connected = self.connected;
        self.publish(connected);
    }
    fn backend(&mut self, v: Value) -> Result<Value, String> {
        if let Some(live) = &mut self.live {
            return match v["type"].as_str().unwrap_or("") {
                "snapshot" => live.snapshot(),
                "preview" => live.preview(v["threadId"].as_str().unwrap_or("")),
                "send" => live.send(
                    v["threadId"].as_str().unwrap_or(""),
                    v["text"].as_str().unwrap_or(""),
                ),
                _ => Err("Unsupported live operation".into()),
            };
        }
        ureq::post(self.config["serviceOrigin"].as_str().unwrap())
            .timeout(Duration::from_secs(5))
            .send_json(v)
            .map_err(|e| e.to_string())?
            .into_json()
            .map_err(|e| e.to_string())
    }
    fn write_popup(&mut self, v: Value) {
        if let Some(w) = &mut self.popup_in {
            let _ = writeln!(w, "{v}");
        }
    }
    fn tray(&mut self, v: Value) {
        if let Some(tx) = &self.commands {
            let _ = tx.send(v.clone());
        }
        if let Some(w) = &mut self.helper_in {
            let _ = writeln!(w, "{v}");
        }
    }
    fn broadcast(&mut self, v: Value) {
        self.clients
            .retain(|tx| tx.send(format!("data: {v}\n\n")).is_ok());
        self.write_popup(v);
    }
    fn refresh(&mut self) -> Result<(), String> {
        let mut v = self.backend(json!({"type":"snapshot"}))?;
        v["defaultAction"] = json!(self.action);
        v["serverMode"] = self.server_mode.clone();
        self.snapshot = v;
        self.publish(true);
        self.broadcast(json!({"type":"snapshot"}));
        let snap = self.snapshot.clone();
        self.write_popup(snap);
        if self.live.is_some() {
            if let Some(id) = self.last_ui["expanded"].as_str().map(str::to_owned) {
                if let Ok(mut preview) = self.backend(json!({"type":"preview","threadId":id})) {
                    preview["draft"] = json!(self.drafts.get(&id).cloned().unwrap_or_default());
                    self.write_popup(preview);
                }
            }
        }
        Ok(())
    }
    fn rpc(&mut self, v: Value) -> Result<Value, String> {
        let id = v["threadId"].as_str().unwrap_or("").to_string();
        match v["type"].as_str().unwrap_or("") {
            "snapshot" => Ok(self.snapshot.clone()),
            "draft" => {
                self.drafts.insert(
                    id,
                    v["text"]
                        .as_str()
                        .unwrap_or("")
                        .chars()
                        .take(32000)
                        .collect(),
                );
                Ok(json!({"ok":true}))
            }
            "preview" => {
                let mut r = self.backend(v)?;
                r["draft"] = json!(self.drafts.get(&id).cloned().unwrap_or_default());
                Ok(r)
            }
            "send" => {
                let r = self.backend(v)?;
                self.drafts.remove(&id);
                emit(json!({"event":"send","threadId":id,"delivery":r["delivery"]}));
                Ok(r)
            }
            "open" | "app" => {
                if let Some(live) = &mut self.live {
                    live.open(&self.config, v["threadId"].as_str())?;
                }
                emit(
                    json!({"event":"open","threadId":v.get("threadId").cloned().unwrap_or(Value::Null)}),
                );
                Ok(json!({"ok":true}))
            }
            "server-mode" => {
                let action = match v["text"].as_str().unwrap_or("") {
                    "enable" => "server-enable",
                    "disable" => "server-disable",
                    "dismiss" => "server-dismiss",
                    _ => return Err("Unsupported server mode action".into()),
                };
                self.server_action(action);
                Ok(json!({"ok":true}))
            }
            "default" => {
                self.action = if v["text"] == "app" { "app" } else { "panel" }.into();
                if let Some(path) = self.config["preferencesFile"].as_str() {
                    std::fs::write(path, json!({"defaultAction":self.action}).to_string())
                        .map_err(|_| "Cannot save click preference")?;
                }
                self.refresh()?;
                Ok(json!({"ok":true}))
            }
            _ => Err("Unsupported request".into()),
        }
    }
    fn server_action(&mut self, action: &str) {
        if let Some(tx) = &self.server {
            let _ = tx.send(action.into());
        }
    }
    fn set_server_mode(&mut self, summary: Value) {
        self.server_mode = summary.clone();
        self.snapshot["serverMode"] = summary.clone();
        let mut message = summary;
        message["type"] = json!("server-mode");
        self.write_popup(message);
        self.republish();
    }
    fn close(&mut self) {
        if let Some(mut p) = self.popup.take() {
            let _ = p.kill();
            let _ = p.wait();
            self.popup_in = None;
            self.republish();
            emit(json!({"event":"panel-stopped"}));
        }
    }
    fn stop(&mut self) {
        self.close();
        self.tray(json!({"type":"quit"}));
        if let Some(mut p) = self.helper.take() {
            let _ = p.kill();
            let _ = p.wait();
        }
    }
}
fn run_updates(
    mut updater: updates::Updater,
    rx: mpsc::Receiver<String>,
    tx: mpsc::Sender<String>,
    state: Arc<Mutex<State>>,
) {
    let notify = updates::notifier(tx);
    let push = |u: &updates::Updater| {
        let mut s = state.lock().unwrap();
        s.update = u.summary();
        s.republish();
    };
    let mut last_auto_restart: Option<std::time::Instant> = None;
    loop {
        let wait = Duration::from_secs(if updater.due() { 5 } else { 60 });
        let action = match rx.recv_timeout(wait) {
            Ok(action) => action,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let working = state.lock().unwrap().snapshot["counts"]["working"]
                    .as_u64()
                    .unwrap_or(1);
                if updater.due() {
                    "update-check".into()
                } else if updater.auto_restart_allowed(working)
                    && last_auto_restart.is_none_or(|t| t.elapsed() > Duration::from_secs(3600))
                {
                    last_auto_restart = Some(std::time::Instant::now());
                    "update-restart".into()
                } else {
                    push(&updater);
                    continue;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        updater.error = None;
        updater.busy = Some(match action.as_str() {
            "update-check" => "checking",
            "update-restart" => "restarting",
            "update-rollback" => "rollingBack",
            _ => "retrying",
        });
        push(&updater);
        let result = match action.as_str() {
            "update-check" => updater.check(&notify),
            "update-restart" => updater.restart(),
            "update-rollback" => updater.rollback().and_then(|_| updater.restart()),
            "update-retry" => updater.retry(),
            _ => Ok(()),
        };
        updater.busy = None;
        if let Err(error) = result {
            eprintln!("Update {action} failed: {error}");
            if action != "update-check" {
                notify("T3 Companion", &error, false);
            }
            updater.error = Some(error);
        }
        push(&updater);
    }
}
fn run_server_mode(
    mut mode: server_mode::ServerMode,
    rx: mpsc::Receiver<String>,
    state: Arc<Mutex<State>>,
) {
    let push = |m: &server_mode::ServerMode| {
        state.lock().unwrap().set_server_mode(m.summary());
    };
    push(&mode);
    loop {
        let action = match rx.recv_timeout(Duration::from_secs(15)) {
            Ok(action) => action,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                mode.supervise();
                let summary = mode.summary();
                if state.lock().unwrap().server_mode != summary {
                    push(&mode);
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        // An unknown working count could hide a running agent, so it blocks the switch.
        let working = || {
            state.lock().unwrap().snapshot["counts"]["working"]
                .as_u64()
                .unwrap_or(1)
        };
        mode.error = None;
        let result = match action.as_str() {
            "server-enable" => mode.enable(working(), &push),
            "server-disable" => mode.disable(working(), &push),
            "server-dismiss" => mode.dismiss_welcome(),
            _ => Ok(()),
        };
        mode.busy = None;
        if let Err(error) = result {
            eprintln!("Server mode {action} failed: {error}");
            mode.error = Some(error);
        }
        push(&mode);
        let _ = state.lock().unwrap().refresh();
    }
}
fn show(shared: &Arc<Mutex<State>>) -> Result<(), String> {
    let mut s = shared.lock().unwrap();
    if s.popup.is_some() {
        return Ok(());
    }
    let root = PathBuf::from(s.config["root"].as_str().unwrap());
    let variant = s.config["variant"].as_str().unwrap().to_string();
    let mode = variant.split('-').last().unwrap();
    let bins = &s.config["binaries"];
    let mut cmd = match mode {
        "qt" => Command::new(bins["qt"].as_str().unwrap()),
        "tauri" => Command::new(bins["tauri"].as_str().unwrap()),
        "neutralino" => {
            let mut c = Command::new(bins["neutralino"].as_str().unwrap());
            c.args([
                format!("--url={}/panel", s.origin),
                "--window-width=470".into(),
                "--window-height=650".into(),
                "--enable-server=false".into(),
                "--enable-native-api=false".into(),
                "--enable-inspector=false".into(),
                "--exit-process-on-close".into(),
            ]);
            c
        }
        "nodegui" => {
            let mut c = Command::new(bins["nodegui"].as_str().unwrap());
            c.arg(root.join("dist/nodegui-panel.mjs"));
            c
        }
        "egui" => Command::new(bins["egui"].as_str().unwrap()),
        "iced" => Command::new(bins["iced"].as_str().unwrap()),
        "fltkrust" => Command::new(bins["fltkrust"].as_str().unwrap()),
        "fltkcpp" => Command::new(bins["fltkcpp"].as_str().unwrap()),
        _ => {
            let mut c = Command::new(s.config["electronBinary"].as_str().unwrap());
            c.arg(root.join("dist/electron-popup.cjs"));
            c
        }
    };
    if let Some((x, y, w, h)) = s.anchor {
        cmd.env("T3_COMPANION_ANCHOR", format!("{x},{y},{w},{h}"));
    }
    let mut p = cmd
        .env("BENCH_PANEL_URL", format!("{}/panel", s.origin))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| e.to_string())?;
    let pid = p.id();
    let out = p.stdout.take().unwrap();
    s.popup_in = p.stdin.take();
    s.popup = Some(p);
    s.republish();
    emit(json!({"event":"panel-started","pid":pid}));
    drop(s);
    let shared = shared.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                let mut s = shared.lock().unwrap();
                match v["type"].as_str().unwrap_or("") {
                    "ready" => {
                        if let Some(enabled) = v.get("animationsEnabled") {
                            emit(
                                json!({"event":"panel-capabilities","pid":pid,"animationsEnabled":enabled}),
                            );
                        }
                        let snapshot = s.snapshot.clone();
                        s.write_popup(snapshot)
                    }
                    "ui-state" => {
                        s.last_ui = v.clone();
                        let mut e = v;
                        e["event"] = json!("ui");
                        emit(e)
                    }
                    _ => {
                        let id = v["threadId"].clone();
                        let send = v["type"] == "send";
                        match s.rpc(v) {
                            Ok(r) => {
                                s.write_popup(r);
                                if send {
                                    if let Ok(p) = s.rpc(json!({"type":"preview","threadId":id})) {
                                        s.write_popup(p);
                                    }
                                }
                            }
                            Err(error) => {
                                s.write_popup(json!({"type":"error","threadId":id,"message":error}))
                            }
                        }
                    }
                }
            }
        }
        let mut s = shared.lock().unwrap();
        if s.popup.as_ref().map(|p| p.id()) == Some(pid) {
            if let Some(mut p) = s.popup.take() {
                let _ = p.wait();
            }
            s.popup_in = None;
            s.republish();
            emit(json!({"event":"panel-stopped"}));
        }
    });
    Ok(())
}
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let check = args.get(1).is_some_and(|a| a == "--check");
    let mut config: Value = serde_json::from_slice(
        &std::fs::read(
            args.get(if check { 2 } else { 1 })
                .expect("Configuration path required"),
        )
        .expect("Cannot read configuration"),
    )
    .expect("Invalid configuration");
    // Windows starts the manager from a Run key, which cannot set environment variables.
    if let Some(environment) = config["environment"].as_object() {
        for (key, value) in environment {
            if let Some(value) = value.as_str() {
                std::env::set_var(key, value);
            }
        }
    }
    let omarchy = presentation::omarchy(&config);
    if omarchy || cfg!(target_os = "macos") {
        config["barCounts"] = json!(true);
    }
    if check {
        let result = (|| -> Result<Value, String> {
            let mut backend = live::Backend::new(&config)?;
            let snapshot = backend.snapshot()?;
            let rows = snapshot["threads"].as_array().ok_or("Missing threads")?;
            let preview_messages =
                if let Some(id) = rows.first().and_then(|r| r["threadId"].as_str()) {
                    backend.preview(id)?["messages"]
                        .as_array()
                        .map_or(0, Vec::len)
                } else {
                    0
                };
            Ok(
                json!({"ok":true,"rows":rows.len(),"previewMessages":preview_messages,"notice":snapshot["notice"],
                    "projectImages":rows.iter().filter(|r|r["projectImage"].is_string()).count(),
                    "latestFirst":rows.windows(2).all(|pair|thread_metadata::activity(&pair[0])>=thread_metadata::activity(&pair[1]))}),
            )
        })();
        match result {
            Ok(v) => println!("{v}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1)
            }
        }
        return;
    }
    let live = if config["live"] == true {
        Some(live::Backend::new(&config).expect("Invalid live configuration"))
    } else {
        None
    };
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", server.server_addr());
    let fused = config["variant"].as_str().unwrap().starts_with("rs-fused-");
    let shared = Arc::new(Mutex::new(State {
        config,
        live,
        origin: origin.clone(),
        snapshot: Value::Null,
        drafts: HashMap::new(),
        action: "panel".into(),
        last_ui: Value::Null,
        helper: None,
        helper_in: None,
        commands: None,
        popup: None,
        popup_in: None,
        clients: vec![],
        connected: false,
        update: Value::Null,
        updates: None,
        server: None,
        server_mode: Value::Null,
        anchor: None,
    }));
    {
        let mut s = shared.lock().unwrap();
        if let Some(path) = s.config["preferencesFile"].as_str() {
            if let Ok(bytes) = std::fs::read(path) {
                if let Ok(prefs) = serde_json::from_slice::<Value>(&bytes) {
                    s.action = if prefs["defaultAction"] == "app" {
                        "app"
                    } else {
                        "panel"
                    }
                    .into();
                }
            }
        }
        // T3 may still be starting or restarting; the periodic refresh reconnects.
        if let Err(error) = s.refresh() {
            eprintln!("Cannot connect to configured T3 servers: {error}");
            s.publish(false);
        }
    }
    let config = shared.lock().unwrap().config.clone();
    if let Some(updater) = updates::Updater::new(&config) {
        let (tx, rx) = mpsc::channel::<String>();
        shared.lock().unwrap().updates = Some(tx.clone());
        let state = shared.clone();
        std::thread::spawn(move || run_updates(updater, rx, tx, state));
    }
    if config["live"] == true {
        let (tx, rx) = mpsc::channel::<String>();
        shared.lock().unwrap().server = Some(tx);
        let state = shared.clone();
        let mode = server_mode::ServerMode::new(&config);
        std::thread::spawn(move || run_server_mode(mode, rx, state));
    }
    let (actions, events) = mpsc::channel::<String>();
    let (commands, inputs) = mpsc::channel();
    if fused && !omarchy {
        shared.lock().unwrap().commands = Some(commands);
    } else if !omarchy {
        let mut p = Command::new(
            shared.lock().unwrap().config["binaries"]["tray"]
                .as_str()
                .unwrap(),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
        let out = p.stdout.take().unwrap();
        let mut s = shared.lock().unwrap();
        s.helper_in = p.stdin.take();
        s.helper = Some(p);
        let actions = actions.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    let a = if v["ready"] == true {
                        "@ready"
                    } else {
                        v["action"].as_str().unwrap_or("")
                    };
                    let _ = actions.send(a.into());
                }
            }
        });
    }
    let action_state = shared.clone();
    std::thread::spawn(move || {
        for action in events {
            if action == "panel" {
                let _ = show(&action_state);
            } else if action == "toggle" {
                let opened = action_state.lock().unwrap().popup.is_some();
                if opened {
                    action_state.lock().unwrap().close();
                } else {
                    let _ = show(&action_state);
                }
            } else {
                let mut s = action_state.lock().unwrap();
                match action.as_str() {
                    "@ready" => {
                        emit(
                            json!({"event":"tray-ready","pid":s.helper.as_ref().map(|p|p.id()).unwrap_or(std::process::id())}),
                        );
                        let _ = s.refresh();
                    }
                    "app" => {
                        let _ = s.rpc(json!({"type":"app"}));
                    }
                    "refresh" => {
                        if let Err(error) = s.refresh() {
                            s.publish(false);
                            s.write_popup(json!({"type":"connection-error","message":error}));
                        }
                    }
                    "quit" => {
                        s.stop();
                        std::process::exit(0)
                    }
                    a if a.starts_with("anchor:") => {
                        let parts: Vec<i32> = a[7..]
                            .split(',')
                            .filter_map(|n| n.parse::<i32>().ok())
                            .collect();
                        if parts.len() == 4 {
                            s.anchor = Some((parts[0], parts[1], parts[2], parts[3]));
                        }
                    }
                    a if a.starts_with("update-") => {
                        if let Some(tx) = &s.updates {
                            let _ = tx.send(a.into());
                        }
                    }
                    a if a.starts_with("server-") => s.server_action(a),
                    a if a.starts_with("default-") => {
                        let _ = s.rpc(json!({"type":"default","text":&a[8..]}));
                    }
                    _ => {}
                }
            }
        }
    });
    let signal_state = shared.clone();
    ctrlc::set_handler(move || {
        signal_state.lock().unwrap().stop();
        std::process::exit(0)
    })
    .unwrap();
    let tick = shared.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(15));
        let mut s = tick.lock().unwrap();
        if let Err(error) = s.refresh() {
            s.publish(false);
            s.write_popup(json!({"type":"connection-error","message":error}));
        }
    });
    let http_state = shared.clone();
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let state = http_state.clone();
            std::thread::spawn(move || {
                let url = request.url().to_string();
                let expected = state.lock().unwrap().origin.clone();
                if request
                    .headers()
                    .iter()
                    .any(|h| h.field.equiv("Origin") && h.value.as_str() != expected)
                {
                    let _ = request.respond(
                        tiny_http::Response::from_string("Forbidden").with_status_code(403),
                    );
                    return;
                }
                if url == "/events" {
                    let (tx, rx) = mpsc::channel();
                    state.lock().unwrap().clients.push(tx);
                    let mut writer = request.into_writer();
                    let _=writer.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n: connected\n\n");
                    let _ = writer.flush();
                    for data in rx {
                        if writer
                            .write_all(data.as_bytes())
                            .and_then(|_| writer.flush())
                            .is_err()
                        {
                            break;
                        }
                    }
                    return;
                }
                if url == "/panel" || url == "/web-panel.mjs" {
                    let s = state.lock().unwrap();
                    let p = PathBuf::from(s.config["root"].as_str().unwrap()).join(
                        if url == "/panel" {
                            "src/panel.html"
                        } else {
                            "dist/web-panel.mjs"
                        },
                    );
                    let r = tiny_http::Response::from_data(std::fs::read(p).unwrap()).with_header(
                        tiny_http::Header::from_bytes(
                            "Content-Type",
                            if url == "/panel" {
                                "text/html; charset=utf-8"
                            } else {
                                "application/javascript"
                            },
                        )
                        .unwrap(),
                    );
                    let _ = request.respond(r);
                    return;
                }
                let mut body = String::new();
                let _ = request.as_reader().take(65537).read_to_string(&mut body);
                let input: Value = serde_json::from_str(&body).unwrap_or(json!({}));
                let mut quit = false;
                let result = if url == "/rpc" {
                    state.lock().unwrap().rpc(input)
                } else if url == "/ui-state" {
                    let mut s = state.lock().unwrap();
                    s.last_ui = input.clone();
                    let mut e = input;
                    e["event"] = json!("ui");
                    emit(e);
                    Ok(json!({"ok":true}))
                } else if url == "/control" {
                    match input["type"].as_str().unwrap_or("") {
                        "open" => {
                            let _ = show(&state);
                        }
                        "close" => state.lock().unwrap().close(),
                        "toggle" => {
                            let opened = state.lock().unwrap().popup.is_some();
                            if opened {
                                state.lock().unwrap().close();
                            } else {
                                let _ = show(&state);
                            }
                        }
                        "refresh" => {
                            let _ = state.lock().unwrap().refresh();
                        }
                        "drive" => state.lock().unwrap().broadcast(input),
                        a if a.starts_with("server-") => state.lock().unwrap().server_action(a),
                        a if a.starts_with("update-") => {
                            if let Some(tx) = &state.lock().unwrap().updates {
                                let _ = tx.send(a.into());
                            }
                        }
                        "quit" => quit = true,
                        _ => {}
                    }
                    let s = state.lock().unwrap();
                    Ok(
                        json!({"ok":true,"lastUI":s.last_ui,"popupPid":s.popup.as_ref().map(|p|p.id()),"helperPid":s.helper.as_ref().map(|p|p.id()).unwrap_or(std::process::id())}),
                    )
                } else {
                    Err("Unknown route".into())
                };
                let (code, value) = match result {
                    Ok(v) => (200, v),
                    Err(e) => (400, json!({"error":e})),
                };
                let _ = request.respond(
                    tiny_http::Response::from_string(value.to_string())
                        .with_status_code(code)
                        .with_header(
                            tiny_http::Header::from_bytes("Content-Type", "application/json")
                                .unwrap(),
                        ),
                );
                if quit {
                    state.lock().unwrap().stop();
                    std::process::exit(0)
                }
            });
        }
    });
    if let Some(path) = shared.lock().unwrap().config["managerRuntimeFile"].as_str() {
        std::fs::write(
            path,
            json!({"pid":std::process::id(),"origin":origin}).to_string(),
        )
        .expect("Cannot write companion runtime");
    }
    emit(
        json!({"ready":true,"pid":std::process::id(),"origin":origin,"variant":shared.lock().unwrap().config["variant"],"presentation":if omarchy {"omarchy"} else {"tray"}}),
    );
    if fused && !omarchy {
        tray::run(actions, inputs);
    } else {
        loop {
            std::thread::park();
        }
    }
}
use std::io::Read;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drafts_survive_rejected_send_and_clear_only_after_queue_ack() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", server.server_addr());
        let worker = std::thread::spawn(move || {
            for (code, body) in [
                (503, "{}"),
                (200, "{\"type\":\"sent\",\"delivery\":\"queued\"}"),
            ] {
                server
                    .recv()
                    .unwrap()
                    .respond(tiny_http::Response::from_string(body).with_status_code(code))
                    .unwrap();
            }
        });
        let mut s = State {
            config: json!({"serviceOrigin":origin}),
            live: None,
            origin: String::new(),
            snapshot: Value::Null,
            drafts: HashMap::new(),
            action: "panel".into(),
            last_ui: Value::Null,
            helper: None,
            helper_in: None,
            commands: None,
            popup: None,
            popup_in: None,
            clients: vec![],
            connected: false,
            update: Value::Null,
            updates: None,
            server: None,
            server_mode: Value::Null,
            anchor: None,
        };
        s.rpc(json!({"type":"draft","threadId":"t","text":"keep me"}))
            .unwrap();
        assert!(s
            .rpc(json!({"type":"send","threadId":"t","text":"keep me"}))
            .is_err());
        assert_eq!(s.drafts["t"], "keep me");
        s.rpc(json!({"type":"send","threadId":"t","text":"keep me"}))
            .unwrap();
        assert!(!s.drafts.contains_key("t"));
        worker.join().unwrap();
    }
}

/// Waits for a detached child off-thread so it never lingers as a zombie.
pub(crate) fn reap(mut child: std::process::Child) {
    std::thread::spawn(move || {
        let _ = child.wait();
    });
}
