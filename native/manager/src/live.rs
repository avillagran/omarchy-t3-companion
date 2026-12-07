use serde_json::{json, Value};
use std::hash::{Hash, Hasher};
use std::{
    collections::HashMap,
    fs,
    process::Command,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const PROTOCOL: &str = "2025-06-18";
struct Server {
    config: Value,
    session: Option<String>,
    next_id: u64,
}
pub struct Backend {
    servers: Vec<Server>,
    routes: HashMap<String, (usize, Option<String>, String)>,
    pending: HashMap<(String, String), String>,
    bar_counts: bool,
    assets: crate::assets::Assets,
    activity_cache: HashMap<String, (String, Value)>,
}

fn with_env(mut args: Value, env_id: Option<&str>) -> Value {
    if let Some(id) = env_id {
        args["environmentId"] = json!(id);
    }
    args
}

fn decode(raw: &str) -> Result<Value, String> {
    if let Ok(value) = serde_json::from_str(raw) {
        return Ok(value);
    }
    raw.lines()
        .filter_map(|line| line.strip_prefix("data:").map(str::trim))
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|v| v.get("id").is_some())
        .ok_or_else(|| "Invalid MCP response".into())
}
fn result(v: Value) -> Result<Value, String> {
    if let Some(error) = v.get("error") {
        return Err(error["message"]
            .as_str()
            .unwrap_or("MCP request rejected")
            .into());
    }
    let r = &v["result"];
    if r["isError"] == true {
        return Err(r["content"][0]["text"]
            .as_str()
            .unwrap_or("T3 request rejected")
            .chars()
            .take(240)
            .collect());
    }
    if let Some(data) = r.get("structuredContent") {
        return Ok(data.clone());
    }
    serde_json::from_str(
        r["content"][0]["text"]
            .as_str()
            .ok_or("Missing MCP result")?,
    )
    .map_err(|_| "Invalid MCP tool result".into())
}
impl Server {
    fn origin(&self) -> Result<String, String> {
        if let Some(path) = self.config["runtimeFile"].as_str() {
            let runtime: Value =
                serde_json::from_slice(&fs::read(path).map_err(|_| "T3 service is unavailable")?)
                    .map_err(|_| "Invalid T3 runtime file")?;
            let port = runtime["port"]
                .as_u64()
                .filter(|p| *p > 0 && *p <= 65535)
                .ok_or("Missing T3 port")?;
            Ok(format!("http://127.0.0.1:{port}"))
        } else {
            Ok(self.config["origin"]
                .as_str()
                .ok_or("Missing T3 origin")?
                .trim_end_matches('/')
                .into())
        }
    }
    fn post(
        &self,
        method: &str,
        params: Value,
        id: Option<u64>,
    ) -> Result<(Value, Option<String>), String> {
        let bytes = fs::read(
            self.config["tokenFile"]
                .as_str()
                .ok_or("Missing token file")?,
        )
        .map_err(|_| "Cannot read T3 access token")?;
        let auth: Value =
            serde_json::from_slice(&bytes).map_err(|_| "Invalid T3 access token file")?;
        let token = auth["token"].as_str().ok_or("Missing T3 access token")?;
        let mut request = ureq::post(&format!("{}/mcp", self.origin()?))
            .timeout(Duration::from_secs(12))
            .set("Authorization", &format!("Bearer {token}"))
            .set("Accept", "application/json, text/event-stream")
            .set("mcp-protocol-version", PROTOCOL);
        if let Some(sid) = &self.session {
            request = request.set("mcp-session-id", sid);
        }
        let mut body = json!({"jsonrpc":"2.0","method":method,"params":params});
        if let Some(id) = id {
            body["id"] = json!(id);
        }
        let response = request.send_json(body).map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("MCP HTTP {code}"),
            _ => "Cannot reach T3 server".into(),
        })?;
        let sid = response.header("mcp-session-id").map(str::to_owned);
        let raw = response
            .into_string()
            .map_err(|_| "Cannot read MCP response")?;
        Ok((
            if raw.trim().is_empty() {
                Value::Null
            } else {
                decode(&raw)?
            },
            sid,
        ))
    }
    fn initialize(&mut self) -> Result<(), String> {
        self.session = None;
        let (_, sid) = self.post("initialize", json!({"protocolVersion":PROTOCOL,"capabilities":{},"clientInfo":{"name":"t3-companion-live","version":"0.1"}}), Some(0))?;
        self.session = Some(sid.ok_or("T3 did not return an MCP session")?);
        self.post("notifications/initialized", json!({}), None)?;
        Ok(())
    }
    fn counts(&mut self, env_id: Option<&str>) -> Result<Value, String> {
        let mut counts = json!({"working":0,"waiting":0,"done":0,"failed":0,"partial":false});
        for (key, state) in [("done", "completed"), ("failed", "failed")] {
            let page = self.call(
                "t3_thread_list",
                with_env(
                    json!({"allProjects":true,"includeSubagents":false,"settled":false,"snoozed":false,"statuses":[state],"limit":1}),
                    env_id,
                ),
            )?;
            counts[key] = json!(page["total"].as_u64().ok_or("Missing T3 count")?);
        }
        let active = self.call(
            "t3_thread_list",
            with_env(
                json!({"allProjects":true,"includeSubagents":false,"settled":false,"snoozed":false,"statuses":["preparing","queued","starting","running","waiting"],"limit":100}),
                env_id,
            ),
        )?;
        let rows = active["threads"]
            .as_array()
            .ok_or("Missing active threads")?;
        if rows.len() > 32 || active["nextCursor"].is_number() {
            counts["partial"] = json!(true);
        }
        for row in rows.iter().take(32) {
            match self.call(
                "t3_thread_read",
                with_env(
                    json!({"threadId":row["threadId"],"limit":1,"runLimit":1,"maxCharsPerItem":1}),
                    env_id,
                ),
            ) {
                Ok(detail) => {
                    let key = if detail["thread"]["pendingRequestCount"]
                        .as_u64()
                        .unwrap_or(0)
                        > 0
                    {
                        "waiting"
                    } else {
                        "working"
                    };
                    counts[key] = json!(counts[key].as_u64().unwrap_or(0) + 1);
                }
                Err(_) => {
                    counts["partial"] = json!(true);
                    break;
                }
            }
        }
        Ok(counts)
    }
    fn call(&mut self, tool: &str, args: Value) -> Result<Value, String> {
        if self.session.is_none() {
            self.initialize()?;
        }
        self.next_id += 1;
        let params = json!({"name":tool,"arguments":args});
        let response = self.post("tools/call", params.clone(), Some(self.next_id));
        let v = match response {
            Err(ref error) if error == "MCP HTTP 404" => {
                self.initialize()?;
                self.post("tools/call", params, Some(self.next_id))?
            }
            other => other?,
        };
        result(v.0)
    }
}
impl Backend {
    pub fn new(config: &Value) -> Result<Self, String> {
        let servers = config["servers"]
            .as_array()
            .ok_or("Missing T3 servers")?
            .iter()
            .map(|c| Server {
                config: c.clone(),
                session: None,
                next_id: 0,
            })
            .collect::<Vec<_>>();
        if servers.is_empty() {
            return Err("No T3 servers configured".into());
        }
        Ok(Self {
            servers,
            routes: HashMap::new(),
            pending: HashMap::new(),
            bar_counts: config["barCounts"] == true,
            assets: crate::assets::Assets::default(),
            activity_cache: HashMap::new(),
        })
    }
    pub fn snapshot(&mut self) -> Result<Value, String> {
        let mut threads = vec![];
        let mut failures = vec![];
        let mut online = 0;
        let mut counts = json!({"working":0,"waiting":0,"done":0,"failed":0,"partial":false});
        for (index, server) in self.servers.iter_mut().enumerate() {
            let base_label = server.config["label"].as_str().unwrap_or("T3").to_owned();
            let mut targets: Vec<(Option<String>, String)> = vec![(None, base_label.clone())];
            if let Ok(links_resp) = server.call("t3_environment_links", json!({})) {
                for link in links_resp["links"].as_array().into_iter().flatten() {
                    if link["status"].as_str() == Some("reachable") {
                        if let Some(env_id) = link["environmentId"].as_str() {
                            let link_label = link["label"]
                                .as_str()
                                .filter(|s| !s.is_empty())
                                .unwrap_or(env_id)
                                .to_owned();
                            targets.push((Some(env_id.to_owned()), link_label));
                        }
                    }
                }
            }
            for (env_id, label) in targets {
                let env_ref = env_id.as_deref();
                let page = match server.call(
                    "t3_thread_list",
                    with_env(
                        json!({"allProjects":true,"includeSubagents":false,"snoozed":false,"limit":50}),
                        env_ref,
                    ),
                ) {
                    Ok(v) => {
                        online += 1;
                        v
                    }
                    Err(e) => {
                        failures.push(format!("{label}: {e}"));
                        continue;
                    }
                };
                if self.bar_counts {
                    match server.counts(env_ref) {
                        Ok(value) => {
                            for key in ["working", "waiting", "done", "failed"] {
                                counts[key] = json!(
                                    counts[key].as_u64().unwrap_or(0)
                                        + value[key].as_u64().unwrap_or(0)
                                );
                            }
                            if value["partial"] == true {
                                counts["partial"] = json!(true);
                            }
                        }
                        Err(_) => counts["partial"] = json!(true),
                    }
                }
                let read_states = if env_ref.is_none() {
                    (|| -> Option<HashMap<String, bool>> {
                        let path = server.config["clientTokenFile"]
                            .as_str()
                            .or_else(|| server.config["assetTokenFile"].as_str())?;
                        let auth: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
                        let ids = page["threads"]
                            .as_array()?
                            .iter()
                            .filter_map(|row| row["threadId"].as_str().map(str::to_owned))
                            .collect();
                        crate::read_state::fetch(
                            &server.origin().ok()?,
                            auth["token"].as_str()?,
                            &ids,
                        )
                        .ok()
                    })()
                    .unwrap_or_default()
                } else {
                    HashMap::new()
                };
                let projects = server
                    .call("t3_project_list", with_env(json!({"limit":100}), env_ref))
                    .unwrap_or(Value::Null);
                let mut names: HashMap<_, _> = projects["projects"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| Some((p["id"].as_str()?.to_owned(), p.clone())))
                    .collect();
                let mut metadata_available = true;
                for mut row in page["threads"].as_array().into_iter().flatten().cloned() {
                    let Some(id) = row["threadId"].as_str().map(str::to_owned) else {
                        continue;
                    };
                    row["unread"] = json!(read_states.get(&id).copied().unwrap_or(false));
                    let key = match env_ref {
                        Some(e) => format!("{index}:{e}:{id}"),
                        None => format!("{index}:{id}"),
                    };
                    self.routes
                        .insert(key.clone(), (index, env_id.clone(), id.clone()));
                    let revision = row["updatedAt"].as_str().unwrap_or("").to_owned();
                    if metadata_available
                        && self.activity_cache.get(&key).map(|v| &v.0) != Some(&revision)
                    {
                        match server.call(
                            "t3_thread_read",
                            with_env(
                                json!({"threadId":id,"view":"messages","beforePosition":9007199254740991_u64,"limit":1,"runLimit":1,"maxCharsPerItem":1}),
                                env_ref,
                            ),
                        ) {
                            Ok(detail) => {
                                let at = detail["items"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|item| item["updatedAt"].as_str())
                                    .max_by_key(|at| {
                                        crate::thread_metadata::timestamp(at).unwrap_or(0)
                                    })
                                    .map(|at| json!(at))
                                    .unwrap_or_else(|| row["updatedAt"].clone());
                                self.activity_cache.insert(
                                    key.clone(),
                                    (
                                        revision,
                                        json!({"at":at,"branch":detail["thread"]["branch"]}),
                                    ),
                                );
                            }
                            Err(_) => metadata_available = false,
                        }
                    }
                    if let Some((_, metadata)) = self.activity_cache.get(&key) {
                        row["activityAt"] = metadata["at"].clone();
                        row["branch"] = metadata["branch"].clone();
                    }
                    row["threadId"] = json!(key);
                    let project_id = row["projectId"].as_str().unwrap_or("");
                    if !names.contains_key(project_id) {
                        if let Ok(project) = server.call(
                            "t3_project_read",
                            with_env(json!({"projectId":project_id}), env_ref),
                        ) {
                            names.insert(project_id.to_owned(), project);
                        }
                    }
                    let project = names
                        .get(row["projectId"].as_str().unwrap_or(""))
                        .cloned()
                        .unwrap_or_else(|| json!({"title":label}));
                    crate::thread_metadata::decorate(&mut row, &project, &label);
                    if env_ref.is_none() {
                        if let (Ok(origin), Some(token_file)) =
                            (server.origin(), server.config["assetTokenFile"].as_str())
                        {
                            if let Ok(bytes) = fs::read(token_file) {
                                if let Ok(auth) = serde_json::from_slice::<Value>(&bytes) {
                                    if let Some(token) = auth["token"].as_str() {
                                        if let Some(image) =
                                            self.assets.favicon(&origin, token, &project)
                                        {
                                            let mut revision =
                                                std::collections::hash_map::DefaultHasher::new();
                                            image.hash(&mut revision);
                                            row["projectImageRevision"] = json!(revision.finish());
                                            row["projectImage"] = json!(image);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    row["inProgress"] = json!(matches!(
                        row["status"].as_str(),
                        Some("running" | "starting" | "preparing" | "queued")
                    ));
                    row["providers"] =
                        json!([row["providerInstanceId"].as_str().unwrap_or("codex")]);
                    row["ageLabel"] = json!(crate::thread_metadata::relative_age(
                        crate::thread_metadata::activity(&row),
                        SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs() as i64
                    ));
                    threads.push(row);
                }
            }
        }
        if online == 0 {
            return Err(failures.join("; "));
        }
        threads.sort_by(|a, b| {
            crate::thread_metadata::activity(b)
                .cmp(&crate::thread_metadata::activity(a))
                .then_with(|| a["threadId"].as_str().cmp(&b["threadId"].as_str()))
        });
        threads.truncate(50);
        if !failures.is_empty() {
            counts["partial"] = json!(true);
        }
        let working = threads.iter().filter(|t| t["inProgress"] == true).count();
        Ok(
            json!({"type":"snapshot","threads":threads,"counts":counts,"summary":format!("T3 · {working} trabajando · {online} servidores"),"live":true,"notice":if failures.is_empty(){"Conectado a T3".into()}else{failures.join("; ")}}),
        )
    }
    fn route(&self, key: &str) -> Result<(usize, Option<String>, String), String> {
        self.routes
            .get(key)
            .cloned()
            .ok_or_else(|| "Thread is no longer in the recent list; reopen it in T3".into())
    }
    pub fn preview(&mut self, key: &str) -> Result<Value, String> {
        let (index, env_id, id) = self.route(key)?;
        let env_ref = env_id.as_deref();
        let args = with_env(
            json!({"threadId":id,"view":"messages","limit":1,"maxCharsPerItem":1}),
            env_ref,
        );
        let tail = self.servers[index].call("t3_thread_read", args)?;
        let count = tail["thread"]["itemCount"].as_u64().unwrap_or(0);
        // One page covers the eight messages shown; full-length text (the server's maximum)
        // keeps long replies from being cut mid-word.
        let mut args = with_env(
            json!({"threadId":id,"view":"messages","limit":40,"maxCharsPerItem":20000}),
            env_ref,
        );
        if count > 40 {
            args["afterPosition"] = json!(count - 41);
        }
        let page = self.servers[index].call("t3_thread_read", args)?;
        let items = page["items"].as_array().cloned().unwrap_or_default();
        let mut messages = items
            .iter()
            .filter_map(|m| match m["type"].as_str() {
                Some("user_message") => {
                    Some(json!({"id":m["itemId"],"role":"user","text":m["text"]}))
                }
                Some("assistant_message" | "proposed_plan") => {
                    Some(json!({"id":m["itemId"],"role":"assistant","text":m["text"]}))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        if messages.len() > 8 {
            messages.drain(..messages.len() - 8);
        }
        Ok(json!({"type":"preview","threadId":key,"messages":messages}))
    }
    pub fn send(&mut self, key: &str, text: &str) -> Result<Value, String> {
        if text.trim().is_empty() || text.len() > 128000 {
            return Err("Invalid reply".into());
        }
        let (index, env_id, id) = self.route(key)?;
        if self.servers[index].config["canSend"] != true {
            return Err("Read-only connection: use Open thread to reply in T3".into());
        }
        let request = self
            .pending
            .entry((key.into(), text.into()))
            .or_insert_with(|| {
                format!(
                    "companion:{}:{}",
                    std::process::id(),
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_nanos()
                )
            })
            .clone();
        let server = &mut self.servers[index];
        let delivery = if env_id.is_none()
            && (server.config["clientTokenFile"].is_string()
                || server.config["assetTokenFile"].is_string())
        {
            let path = server.config["clientTokenFile"]
                .as_str()
                .or_else(|| server.config["assetTokenFile"].as_str())
                .unwrap();
            let auth: Value = serde_json::from_slice(
                &fs::read(path).map_err(|_| "Cannot read client credential")?,
            )
            .map_err(|_| "Invalid client credential")?;
            let token = auth["token"].as_str().ok_or("Missing client credential")?;
            crate::client_rpc::call(
                &server.origin()?,
                token,
                crate::client_rpc::reply(&id, text, &request),
            )?;
            "queued".to_owned()
        } else {
            let sent = server.call(
                "t3_thread_send",
                with_env(
                    json!({"threadId":id,"message":text,"mode":"queue","clientRequestId":request}),
                    env_id.as_deref(),
                ),
            )?;
            sent["delivery"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("T3 did not acknowledge delivery")?
                .to_owned()
        };
        self.pending.remove(&(key.into(), text.into()));
        Ok(json!({"type":"sent","threadId":key,"delivery":delivery}))
    }
    pub fn open(&mut self, config: &Value, key: Option<&str>) -> Result<(), String> {
        let mut command = Command::new(
            config["appExecutable"]
                .as_str()
                .ok_or("Missing T3 application path")?,
        );
        if let Some(key) = key {
            let (index, env_id, id) = self.route(key)?;
            let page = self.servers[index].call(
                "t3_thread_read",
                with_env(
                    json!({"threadId":id,"limit":1,"maxCharsPerItem":1}),
                    env_id.as_deref(),
                ),
            )?;
            let raw_link = page["thread"]["link"]
                .as_str()
                .ok_or("Missing T3 thread link")?;
            let link = raw_link
                .split_once("](t3-thread://v2/")
                .map(|(_, rest)| rest.trim_end_matches(')'))
                .or_else(|| raw_link.strip_prefix("t3-thread://v2/"))
                .or_else(|| raw_link.split_once("/threads/").map(|(_, tail)| tail))
                .ok_or("Unsupported T3 thread link")?;
            let tail = link;
            let parts = tail.split('/').collect::<Vec<_>>();
            if parts.len() != 2
                || parts.iter().any(|part| {
                    part.is_empty()
                        || !part
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                })
            {
                return Err("Invalid T3 thread destination".into());
            }
            command.arg(format!("t3code://threads/{tail}"));
        }
        if config["updates"].is_object() {
            // The companion installs patched builds, so the app's own updater stays out of the way.
            command.env("T3CODE_DISABLE_AUTO_UPDATE", "1");
        }
        command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map(crate::reap)
            .map_err(|_| "Cannot open T3")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn user_reply_uses_client_auth_and_retains_id_after_rejection() {
        let directory = std::env::current_dir().unwrap().join("target");
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join(format!("reply-session-{}.json", std::process::id()));
        use std::io::Write;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap()
            .write_all(br#"{"token":"fixture-client"}"#)
            .unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            let mut ids = Vec::new();
            for success in [false, true] {
                let (stream, _) = listener.accept().unwrap();
                let mut socket = tungstenite::accept(stream).unwrap();
                let request: Value =
                    serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap();
                assert_eq!(request["payload"]["threadId"], "fixture-thread");
                assert_eq!(request["payload"]["createdBy"], "user");
                ids.push(request["payload"]["commandId"].clone());
                let exit = if success {
                    json!({"_tag":"Success","value":{"sequence":1}})
                } else {
                    json!({"_tag":"Failure"})
                };
                socket
                    .send(tungstenite::Message::Text(
                        json!({"_tag":"Exit","requestId":"reply","exit":exit}).to_string(),
                    ))
                    .unwrap();
            }
            assert_eq!(ids[0], ids[1]);
        });
        let mut backend = Backend {
            servers: vec![Server {
                config: json!({"origin":origin,"assetTokenFile":path,"canSend":true}),
                session: None,
                next_id: 0,
            }],
            routes: HashMap::from([("0:t".into(), (0, None, "fixture-thread".into()))]),
            pending: HashMap::new(),
            bar_counts: false,
            assets: crate::assets::Assets::default(),
            activity_cache: HashMap::new(),
        };
        assert!(backend.send("0:t", "fixture").is_err());
        assert_eq!(backend.pending.len(), 1);
        assert_eq!(
            backend.send("0:t", "fixture").unwrap()["delivery"],
            "queued"
        );
        assert!(backend.pending.is_empty());
        worker.join().unwrap();
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn accepts_json_and_sse_and_rejects_mcp_tool_errors() {
        let payload = json!({"jsonrpc":"2.0","id":1,"result":{"structuredContent":{"threads":[]}}});
        assert_eq!(
            result(decode(&payload.to_string()).unwrap()).unwrap(),
            json!({"threads":[]})
        );
        assert_eq!(
            decode(&format!("event: message\ndata: {payload}\n\n")).unwrap(),
            payload
        );
        assert!(result(
            json!({"result":{"isError":true,"content":[{"text":"Permission denied"}]}})
        )
        .is_err());
    }
    #[test]
    fn reconnects_expired_mcp_session_without_exposing_token() {
        use std::fs::OpenOptions;
        let directory = std::env::current_dir().unwrap().join("target");
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join(format!("live-test-session-{}.json", std::process::id()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        use std::io::Write;
        file.write_all(br#"{"token":"fixture-only-not-a-credential"}"#)
            .unwrap();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", server.server_addr());
        let worker = std::thread::spawn(move || {
            for (method, code, body) in [
                (
                    "initialize",
                    200,
                    json!({"jsonrpc":"2.0","id":0,"result":{}}),
                ),
                ("notifications/initialized", 202, Value::Null),
                ("tools/call", 404, Value::Null),
                (
                    "initialize",
                    200,
                    json!({"jsonrpc":"2.0","id":0,"result":{}}),
                ),
                ("notifications/initialized", 202, Value::Null),
                (
                    "tools/call",
                    200,
                    json!({"jsonrpc":"2.0","id":1,"result":{"structuredContent":{"threads":[]}}}),
                ),
            ] {
                let mut req = server.recv().unwrap();
                assert!(req.headers().iter().any(|h| h.field.equiv("Authorization")
                    && h.value.as_str() == "Bearer fixture-only-not-a-credential"));
                let mut raw = String::new();
                req.as_reader().read_to_string(&mut raw).unwrap();
                let call: Value = serde_json::from_str(&raw).unwrap();
                assert_eq!(call["method"], method);
                let response = tiny_http::Response::from_string(if body.is_null() {
                    String::new()
                } else {
                    body.to_string()
                })
                .with_status_code(code)
                .with_header(
                    tiny_http::Header::from_bytes("mcp-session-id", "fixture-session").unwrap(),
                );
                req.respond(response).unwrap();
            }
        });
        let mut client = Server {
            config: json!({"origin":origin,"tokenFile":path}),
            session: None,
            next_id: 0,
        };
        assert_eq!(
            client.call("t3_thread_list", json!({})).unwrap(),
            json!({"threads":[]})
        );
        worker.join().unwrap();
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn short_previews_omit_negative_cursor_for_older_t3_servers() {
        use std::{fs::OpenOptions, io::Write};
        let directory = std::env::current_dir().unwrap().join("target");
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join(format!("short-preview-session-{}.json", std::process::id()));
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap()
            .write_all(br#"{"token":"fixture"}"#)
            .unwrap();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", server.server_addr());
        let worker = std::thread::spawn(move || {
            for index in 0..2 {
                let mut req = server.recv().unwrap();
                let mut body = String::new();
                req.as_reader().read_to_string(&mut body).unwrap();
                let v: Value = serde_json::from_str(&body).unwrap();
                if index == 1 {
                    assert!(
                        v["params"]["arguments"].get("afterPosition").is_none(),
                        "Older T3 rejects a negative cursor"
                    );
                }
                let data = if index == 0 {
                    json!({"thread":{"itemCount":2}})
                } else {
                    json!({"items":[{"type":"user_message","text":"Fixture prompt"},{"type":"assistant_message","text":"Fixture reply"}],"hasMore":false,"nextPosition":null})
                };
                req.respond(tiny_http::Response::from_string(
                    json!({"id":index+1,"result":{"structuredContent":data}}).to_string(),
                ))
                .unwrap();
            }
        });
        let mut backend = Backend {
            servers: vec![Server {
                config: json!({"origin":origin,"tokenFile":path}),
                session: Some("fixture-session".into()),
                next_id: 0,
            }],
            routes: HashMap::from([("0:t".into(), (0, None, "t".into()))]),
            pending: HashMap::new(),
            bar_counts: false,
            assets: crate::assets::Assets::default(),
            activity_cache: HashMap::new(),
        };
        let response = backend.preview("0:t");
        let joined = worker.join();
        fs::remove_file(path).unwrap();
        joined.unwrap();
        assert_eq!(response.unwrap()["messages"].as_array().unwrap().len(), 2);
    }
}
