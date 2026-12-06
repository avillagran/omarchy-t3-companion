use base64::Engine;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::Read,
    net::{TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};
use tungstenite::{client::IntoClientRequest, http::HeaderValue, Message};

#[derive(Default)]
pub struct Assets {
    cache: HashMap<String, (Instant, Option<String>)>,
}
impl Assets {
    pub fn favicon(&mut self, origin: &str, token: &str, project: &Value) -> Option<String> {
        if project["projectIcon"].is_object() {
            return None;
        }
        let cwd = project["workspaceRoot"].as_str()?;
        let key = format!(
            "{origin}|{cwd}|{}|{}",
            project["faviconPath"], project["updatedAt"]
        );
        if let Some((created, value)) = self.cache.get(&key) {
            if created.elapsed() < Duration::from_secs(if value.is_some() { 300 } else { 60 }) {
                return value.clone();
            }
        }
        let value = self.fetch(origin, token, cwd, project["faviconPath"].as_str());
        self.cache
            .retain(|_, (created, _)| created.elapsed() < Duration::from_secs(900));
        if self.cache.len() >= 128 {
            if let Some(oldest) = self
                .cache
                .iter()
                .min_by_key(|(_, (created, _))| *created)
                .map(|(key, _)| key.clone())
            {
                self.cache.remove(&oldest);
            }
        }
        self.cache.insert(key, (Instant::now(), value.clone()));
        value
    }
    fn fetch(&self, origin: &str, token: &str, cwd: &str, path: Option<&str>) -> Option<String> {
        let ws = origin.replacen("http", "ws", 1);
        let mut request = format!("{ws}/ws?orchestrationProtocol=2")
            .into_client_request()
            .ok()?;
        request.headers_mut().insert(
            "Authorization",
            HeaderValue::from_str(&format!("Bearer {token}")).ok()?,
        );
        if request.uri().scheme_str() != Some("ws") {
            return None;
        }
        let host = request.uri().host()?;
        let port = request.uri().port_u16().unwrap_or(80);
        let address = (host, port).to_socket_addrs().ok()?.next()?;
        let stream = TcpStream::connect_timeout(&address, Duration::from_secs(3)).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
        stream
            .set_write_timeout(Some(Duration::from_secs(3)))
            .ok()?;
        let config = tungstenite::protocol::WebSocketConfig {
            max_message_size: Some(131072),
            ..Default::default()
        };
        let (mut socket, _) =
            tungstenite::client::client_with_config(request, stream, Some(config)).ok()?;
        let mut resource = json!({"_tag":"project-favicon","cwd":cwd});
        if let Some(path) = path {
            resource["path"] = json!(path);
        }
        let body = json!({"_tag":"Request","id":"icon","tag":"assets.createUrl","payload":{"resource":resource},"headers":[]});
        socket.send(Message::Text(body.to_string())).ok()?;
        let mut relative = None;
        for _ in 0..12 {
            let message = socket.read().ok()?;
            let Message::Text(text) = message else {
                continue;
            };
            if text.len() > 131072 {
                break;
            }
            let mut finished = false;
            for frame in text
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            {
                let responses = frame.as_array().cloned().unwrap_or_else(|| vec![frame]);
                for response in responses {
                    if response["_tag"] == "Exit" && response["requestId"] == "icon" {
                        finished = true;
                        relative = response["exit"]["value"]["relativeUrl"]
                            .as_str()
                            .map(str::to_owned);
                        break;
                    }
                }
            }
            if finished {
                break;
            }
        }
        let _ = socket.close(None);
        let relative = relative?;
        if !relative.starts_with('/')
            || relative.starts_with("//")
            || relative.contains("project-favicon-missing")
        {
            return None;
        }
        let response = ureq::get(&format!("{origin}{relative}"))
            .timeout(Duration::from_secs(3))
            .call()
            .ok()?;
        let mime = response
            .header("Content-Type")
            .unwrap_or("")
            .split(';')
            .next()?
            .to_owned();
        if !matches!(
            mime.as_str(),
            "image/png"
                | "image/jpeg"
                | "image/webp"
                | "image/svg+xml"
                | "image/x-icon"
                | "image/vnd.microsoft.icon"
        ) {
            return None;
        }
        let mut bytes = Vec::new();
        response
            .into_reader()
            .take(262145)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() > 262144 {
            return None;
        }
        Some(format!(
            "data:{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    #[test]
    fn project_favicon_uses_authenticated_rpc_and_caches_the_result() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut socket = tungstenite::accept_hdr(
                stream,
                |request: &tungstenite::handshake::server::Request, response| {
                    assert_eq!(request.headers()["Authorization"], "Bearer fixture");
                    assert!(request
                        .uri()
                        .query()
                        .unwrap()
                        .contains("orchestrationProtocol=2"));
                    Ok(response)
                },
            )
            .unwrap();
            let request: Value =
                serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap();
            assert_eq!(request["tag"], "assets.createUrl");
            assert_eq!(request["payload"]["resource"]["cwd"], "/fixture");
            socket.send(Message::Text(json!({"_tag":"Exit","requestId":"icon","exit":{"_tag":"Success","value":{"relativeUrl":"/api/assets/fixture"}}}).to_string())).unwrap();
            drop(socket);
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = [0; 4096];
            let read = stream.read(&mut request).unwrap();
            assert!(std::str::from_utf8(&request[..read])
                .unwrap()
                .starts_with("GET /api/assets/fixture "));
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 3\r\nConnection: close\r\n\r\npng").unwrap();
        });
        let mut assets = Assets::default();
        let project = json!({"title":"Fixture","workspaceRoot":"/fixture"});
        assert_eq!(
            assets.favicon(&origin, "fixture", &project),
            Some("data:image/png;base64,cG5n".into())
        );
        assert_eq!(
            assets.favicon(&origin, "fixture", &project),
            Some("data:image/png;base64,cG5n".into())
        );
        worker.join().unwrap();
    }
}
