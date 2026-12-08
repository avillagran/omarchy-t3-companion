use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
pub const PLUGIN_ID: &str = "io.github.avillagran.omarchy-t3-companion";

pub fn plugin_enabled(shell: &Value) -> bool {
    let disabled = shell["disabledPlugins"]
        .as_array()
        .is_some_and(|v| v.iter().any(|id| id == PLUGIN_ID));
    !disabled
        && shell["bar"]["layout"].as_object().is_some_and(|sections| {
            sections.values().any(|rows| {
                rows.as_array()
                    .is_some_and(|rows| rows.iter().any(|row| row["id"] == PLUGIN_ID))
            })
        })
}
pub fn omarchy(config: &Value) -> bool {
    match config["presentation"].as_str().unwrap_or("tray") {
        "omarchy" => cfg!(target_os = "linux"),
        "auto" if cfg!(target_os = "linux") => {
            let path = config["omarchyConfigFile"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| {
                    std::env::var("HOME")
                        .ok()
                        .map(|h| format!("{h}/.config/omarchy/shell.json"))
                });
            path.and_then(|p| fs::read(p).ok())
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .is_some_and(|v| plugin_enabled(&v))
        }
        _ => false,
    }
}
pub fn status(snapshot: &Value, update: &Value, opened: bool, connected: bool) -> Value {
    let mut counts = json!({});
    for key in ["working", "waiting", "done", "failed"] {
        counts[key] = json!(snapshot["counts"][key].as_u64().unwrap_or(0).min(999999));
    }
    json!({"schemaVersion":1,"running":true,"connected":connected,"updatedAt":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64,"panelOpen":opened,"counts":counts,"partial":snapshot["counts"]["partial"]==true,"update":update,"serverMode":snapshot["serverMode"]})
}
pub fn publish(
    config: &Value,
    snapshot: &Value,
    update: &Value,
    opened: bool,
    connected: bool,
) -> std::io::Result<()> {
    if let Some(path) = config["barStatusFile"].as_str() {
        let target = Path::new(path);
        let next = target.with_extension("next");
        fs::write(
            &next,
            status(snapshot, update, opened, connected).to_string(),
        )?;
        fs::rename(next, target)?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_only_an_enabled_bar_plugin_and_never_exports_thread_content() {
        let mut shell = json!({"bar":{"layout":{"left":[{"id":PLUGIN_ID}]}}});
        assert!(plugin_enabled(&shell));
        shell["disabledPlugins"] = json!([PLUGIN_ID]);
        assert!(!plugin_enabled(&shell));
        let public = status(
            &json!({"threads":[{"title":"private"}],"counts":{"working":2,"done":9999999,"waiting":"<img src=x>"},"summary":"secret"}),
            &Value::Null,
            true,
            true,
        );
        assert_eq!(
            public["counts"],
            json!({"working":2,"waiting":0,"done":999999,"failed":0})
        );
        assert!(public.get("threads").is_none() && public.get("summary").is_none());
        assert_eq!(public["panelOpen"], true);
    }
}
