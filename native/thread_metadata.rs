use serde_json::{json, Value};
use unicode_normalization::UnicodeNormalization;

pub const PROJECT_COLORS: [&str; 18] = [
    "gray", "red", "orange", "amber", "yellow", "lime", "green", "emerald", "teal", "cyan", "sky",
    "blue", "indigo", "violet", "purple", "fuchsia", "pink", "rose",
];

pub fn project_identity(project: &Value) -> (String, String) {
    let normalized = project["title"]
        .as_str()
        .unwrap_or("")
        .nfkc()
        .collect::<String>();
    let name = normalized.trim();
    let words: Vec<_> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let monogram = if let Some(first) = words.first() {
        let a = first.chars().next().unwrap();
        let b = first
            .chars()
            .skip(1)
            .find(|c| c.is_numeric())
            .or_else(|| {
                if words.len() > 1 {
                    words.last().unwrap().chars().next()
                } else {
                    first.chars().last()
                }
            })
            .unwrap_or(a);
        format!("{a}{b}")
            .to_uppercase()
            .chars()
            .take(2)
            .collect::<String>()
    } else {
        "PR".into()
    };
    let seed = if name.is_empty() { "project" } else { name };
    let index = seed
        .to_lowercase()
        .chars()
        .fold(0usize, |n, c| (n * 31 + c as usize) % PROJECT_COLORS.len());
    let icon = &project["projectIcon"];
    (
        if icon["kind"] == "monogram" {
            icon["text"].as_str().unwrap_or(&monogram).to_owned()
        } else {
            monogram
        },
        icon["color"]
            .as_str()
            .filter(|c| PROJECT_COLORS.contains(c))
            .unwrap_or(PROJECT_COLORS[index])
            .to_owned(),
    )
}

pub fn timestamp(value: &str) -> Option<i64> {
    let number = |a, b| value.get(a..b)?.parse::<i64>().ok();
    let (mut year, month, day, hour, minute, second) = (
        number(0, 4)?,
        number(5, 7)?,
        number(8, 10)?,
        number(11, 13)?,
        number(14, 16)?,
        number(17, 19)?,
    );
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    year -= i64::from(month <= 2);
    let era = year.div_euclid(400);
    let y = year - era * 400;
    let m = month + if month > 2 { -3 } else { 9 };
    let days = era * 146097 + y * 365 + y / 4 - y / 100 + (153 * m + 2) / 5 + day - 1 - 719468;
    let zone = value
        .get(19..)?
        .trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = if zone == "Z" {
        0
    } else if zone.len() == 6 && matches!(zone.as_bytes()[0], b'+' | b'-') {
        let h: i64 = zone[1..3].parse().ok()?;
        let m: i64 = zone[4..6].parse().ok()?;
        if h > 23 || m > 59 {
            return None;
        }
        (h * 3600 + m * 60) * if zone.starts_with('-') { -1 } else { 1 }
    } else {
        return None;
    };
    Some(days * 86400 + hour * 3600 + minute * 60 + second - offset)
}

pub fn activity(row: &Value) -> i64 {
    if let Some(at) = row["activityAt"].as_str().and_then(timestamp) {
        return at;
    }
    [
        "latestUserMessageAt",
        "latestAssistantMessageAt",
        "lastMessageAt",
        "updatedAt",
        "createdAt",
    ]
    .iter()
    .filter_map(|k| row[*k].as_str().and_then(timestamp))
    .max()
    .unwrap_or(0)
}

pub fn relative_age(at: i64, now: i64) -> String {
    let seconds = (now - at).max(0);
    if at <= 0 {
        String::new()
    } else if seconds < 60 {
        "ahora".into()
    } else if seconds < 3600 {
        format!("{}m", seconds / 60)
    } else if seconds < 86400 {
        format!("{}h", seconds / 3600)
    } else {
        format!("{}d", seconds / 86400)
    }
}

pub fn status_label(row: &Value) -> Option<(&'static str, &'static str)> {
    match row["status"].as_str().unwrap_or("") {
        "waiting" => Some(("Waiting", "waiting")),
        "failed" => Some(("Failed", "failed")),
        "completed" if row["unread"] == true => Some(("✓ Done", "done")),
        "preparing" | "starting" | "queued" | "running" => Some(("Working", "working")),
        _ if row["unread"] == true => Some(("✓ Done", "done")),
        _ => None,
    }
}

pub fn decorate(row: &mut Value, project: &Value, label: &str) {
    let (monogram, color) = project_identity(project);
    row["project"] = json!(project["title"].as_str().unwrap_or(label));
    row["environmentLabel"] = json!(label);
    row["monogram"] = json!(monogram);
    row["projectColor"] = json!(color);
    row["projectIcon"] = project["projectIcon"].clone();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thread_states_are_visible_without_an_unread_flag() {
        for (state, label) in [
            ("running", "Working"),
            ("queued", "Working"),
            ("waiting", "Waiting"),
            ("failed", "Failed"),
        ] {
            assert_eq!(status_label(&json!({"status":state})).unwrap().0, label);
        }
        assert!(status_label(&json!({"status":"completed","unread":false})).is_none());
        assert!(status_label(&json!({"status":"completed"})).is_none());
        assert_eq!(
            status_label(&json!({"status":"completed","unread":true}))
                .unwrap()
                .0,
            "✓ Done"
        );
        assert!(status_label(&json!({"status":"idle"})).is_none());
    }
    #[test]
    fn identity_matches_t3_examples_and_overrides() {
        for (name, text) in [
            ("gallery", "GY"),
            ("files", "FS"),
            ("home-server", "HS"),
            ("PhotoAlbum", "PM"),
            ("t3code", "T3"),
            ("omarchy", "OY"),
        ] {
            assert_eq!(project_identity(&json!({"title":name})).0, text);
        }
        assert_eq!(
            project_identity(
                &json!({"title":"files","projectIcon":{"kind":"monogram","text":"XX","color":"red"}})
            ),
            ("XX".into(), "red".into())
        );
        assert_ne!(
            project_identity(&json!({"title":"files"})).1,
            project_identity(&json!({"title":"gallery"})).1
        );
    }
    #[test]
    fn order_uses_newest_send_or_response_and_normalizes_timezones() {
        assert_eq!(timestamp("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(
            timestamp("2026-11-16T10:00:00-03:00"),
            timestamp("2026-11-16T13:00:00Z")
        );
        let old = json!({"updatedAt":"2026-11-16T10:00:00Z"});
        for field in ["latestUserMessageAt", "latestAssistantMessageAt"] {
            let mut new = old.clone();
            new[field] = json!("2026-11-16T11:00:00Z");
            assert!(activity(&new) > activity(&old));
        }
        assert_eq!(relative_age(100, 3700), "1h");
        assert_eq!(relative_age(100, 220), "2m");
    }
}
