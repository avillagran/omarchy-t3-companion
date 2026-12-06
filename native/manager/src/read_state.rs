use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    time::Duration,
};

fn milliseconds(value: &str) -> Option<i64> {
    let seconds = crate::thread_metadata::timestamp(value)?;
    let digits = value
        .get(19..)?
        .strip_prefix('.')
        .unwrap_or("")
        .chars()
        .take_while(char::is_ascii_digit)
        .take(3)
        .collect::<String>();
    let fraction = if digits.is_empty() {
        0
    } else {
        digits.parse::<i64>().ok()? * 10_i64.pow(3 - digits.len() as u32)
    };
    Some(seconds * 1000 + fraction)
}

pub fn unseen(shell: &Value) -> bool {
    let Some(completed) = shell["latestRunCompletedAt"]
        .as_str()
        .and_then(milliseconds)
    else {
        return false;
    };
    let Some(visited) = shell["lastVisitedAt"].as_str().filter(|s| !s.is_empty()) else {
        return false;
    };
    milliseconds(visited).map_or(true, |visited| completed > visited)
}

pub fn fetch(
    origin: &str,
    token: &str,
    ids: &HashSet<String>,
) -> Result<HashMap<String, bool>, String> {
    let response = ureq::get(&format!(
        "{origin}/api/orchestration/shell?omitIdleSubagents=1"
    ))
    .set("Authorization", &format!("Bearer {token}"))
    .set("x-t3-orchestration-protocol", "2")
    .timeout(Duration::from_secs(5))
    .call()
    .map_err(|_| "Cannot read T3 visit markers")?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(8 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read T3 visit markers")?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err("T3 shell snapshot exceeds read-state limit".into());
    }
    let shell: Value = serde_json::from_slice(&bytes).map_err(|_| "Invalid T3 visit markers")?;
    Ok(shell["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(shell["archivedThreads"].as_array().into_iter().flatten())
        .filter_map(|row| {
            let id = row["id"].as_str()?;
            ids.contains(id).then(|| (id.to_owned(), unseen(row)))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn completion_only_remains_unseen_until_the_server_visit_reaches_it() {
        let completed = "2026-11-17T10:00:00Z";
        for (visited, expected) in [
            (Value::Null, false),
            (json!("2026-11-17T09:59:59Z"), true),
            (json!(completed), false),
            (json!("2026-11-17T10:01:00Z"), false),
            (json!("invalid"), true),
        ] {
            assert_eq!(
                unseen(&json!({"latestRunCompletedAt":completed,"lastVisitedAt":visited})),
                expected
            );
        }
        assert!(!unseen(&json!({"lastVisitedAt":completed})));
    }
    #[test]
    fn preserves_t3_millisecond_comparison() {
        assert!(unseen(
            &json!({"latestRunCompletedAt":"2026-11-17T10:00:00.100Z","lastVisitedAt":"2026-11-17T10:00:00.050Z"})
        ));
        assert!(!unseen(
            &json!({"latestRunCompletedAt":"2026-11-17T10:00:00.100Z","lastVisitedAt":"2026-11-17T07:00:00.1-03:00"})
        ));
    }
    #[test]
    fn rereads_server_visits_without_relying_on_thread_updated_at() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", server.server_addr());
        let worker = std::thread::spawn(move || {
            for visited in ["2026-11-17T09:00:00Z", "2026-11-17T11:00:00Z"] {
                let request = server.recv().unwrap();
                assert_eq!(request.method(), &tiny_http::Method::Get);
                assert!(request
                    .headers()
                    .iter()
                    .any(
                        |h| h.field.equiv("x-t3-orchestration-protocol") && h.value.as_str() == "2"
                    ));
                assert!(request.headers().iter().any(
                    |h| h.field.equiv("Authorization") && h.value.as_str() == "Bearer fixture"
                ));
                request.respond(tiny_http::Response::from_string(json!({"threads":[{"id":"t","updatedAt":"unchanged","latestRunCompletedAt":"2026-11-17T10:00:00Z","lastVisitedAt":visited},{"id":"unrelated"}]}).to_string())).unwrap();
            }
        });
        let ids = HashSet::from(["t".to_owned()]);
        assert_eq!(
            fetch(&origin, "fixture", &ids).unwrap(),
            HashMap::from([("t".into(), true)])
        );
        assert_eq!(
            fetch(&origin, "fixture", &ids).unwrap(),
            HashMap::from([("t".into(), false)])
        );
        worker.join().unwrap();
    }
}
