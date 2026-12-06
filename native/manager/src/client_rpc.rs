use serde_json::{json, Value};
use std::{
    net::{TcpStream, ToSocketAddrs},
    time::Duration,
};
use tungstenite::{client::IntoClientRequest, http::HeaderValue, Message};

pub fn call(origin: &str, token: &str, payload: Value) -> Result<Value, String> {
    let mut request = format!(
        "{}/ws?orchestrationProtocol=2",
        origin.replacen("http", "ws", 1)
    )
    .into_client_request()
    .map_err(|_| "Invalid T3 client origin")?;
    request.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| "Invalid client credential")?,
    );
    if request.uri().scheme_str() != Some("ws") {
        return Err("Unsupported client transport".into());
    }
    let address = (
        request.uri().host().ok_or("Missing client host")?,
        request.uri().port_u16().unwrap_or(80),
    )
        .to_socket_addrs()
        .map_err(|_| "Cannot resolve T3")?
        .next()
        .ok_or("Missing T3 address")?;
    let stream = TcpStream::connect_timeout(&address, Duration::from_secs(5))
        .map_err(|_| "Cannot connect to T3")?;
    stream
        .set_read_timeout(Some(Duration::from_secs(12)))
        .map_err(|_| "Cannot configure T3 connection")?;
    stream
        .set_write_timeout(Some(Duration::from_secs(12)))
        .map_err(|_| "Cannot configure T3 connection")?;
    let config = tungstenite::protocol::WebSocketConfig {
        max_message_size: Some(131072),
        ..Default::default()
    };
    let (mut socket, _) = tungstenite::client::client_with_config(request, stream, Some(config))
        .map_err(|_| "T3 client authentication failed")?;
    socket.send(Message::Text(json!({"_tag":"Request","id":"reply","tag":"orchestration.dispatchCommand","payload":payload,"headers":[]}).to_string()))
        .map_err(|_| "Cannot send reply to T3")?;
    for _ in 0..32 {
        let message = socket
            .read()
            .map_err(|_| "T3 did not acknowledge reply; draft retained")?;
        if let Message::Text(text) = message {
            for frame in text
                .lines()
                .filter_map(|s| serde_json::from_str::<Value>(s).ok())
            {
                for response in frame.as_array().cloned().unwrap_or_else(|| vec![frame]) {
                    if response["_tag"] == "Exit" && response["requestId"] == "reply" {
                        let _ = socket.close(None);
                        if response["exit"]["_tag"] == "Success"
                            && response["exit"]["value"]["sequence"].is_u64()
                        {
                            return Ok(response["exit"]["value"].clone());
                        }
                        return Err("T3 rechazó el envío. Borrador conservado.".into());
                    }
                }
            }
        }
    }
    Err("T3 did not acknowledge reply; draft retained".into())
}

pub fn reply(thread: &str, text: &str, request: &str) -> Value {
    json!({"type":"message.dispatch","threadId":thread,"text":text,"commandId":request,
        "messageId":request,"attachments":[],"dispatchMode":{"type":"queue_after_active"},
        "createdBy":"user","creationSource":"web"})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn client_reply_acknowledgement_and_rejection() {
        for success in [true, false] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let origin = format!("http://{}", listener.local_addr().unwrap());
            let worker = std::thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                let mut socket = tungstenite::accept_hdr(
                    stream,
                    |request: &tungstenite::handshake::server::Request, response| {
                        assert_eq!(
                            request.headers()["authorization"],
                            "Bearer fixture-user-session"
                        );
                        Ok(response)
                    },
                )
                .unwrap();
                let request: Value =
                    serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap();
                assert_eq!(request["tag"], "orchestration.dispatchCommand");
                let payload = &request["payload"];
                assert_eq!(payload["type"], "message.dispatch");
                assert_eq!(payload["createdBy"], "user");
                assert_eq!(payload["creationSource"], "web");
                assert_eq!(payload["dispatchMode"]["type"], "queue_after_active");
                assert_eq!(payload["commandId"], payload["messageId"]);
                assert_eq!(payload["text"], "fixture reply");
                let exit = if success {
                    json!({"_tag":"Success","value":{"sequence":42}})
                } else {
                    json!({"_tag":"Failure","cause":{"_tag":"Fail","error":{"message":"fixture denial"}}})
                };
                socket
                    .send(Message::Text(
                        json!({"_tag":"Exit","requestId":"reply","exit":exit}).to_string(),
                    ))
                    .unwrap();
            });
            let value = call(
                &origin,
                "fixture-user-session",
                reply("fixture-thread", "fixture reply", "stable-id"),
            );
            worker.join().unwrap();
            if success {
                assert_eq!(value.unwrap()["sequence"], 42);
            } else {
                assert!(value.unwrap_err().contains("Borrador conservado"));
            }
        }
    }
}
