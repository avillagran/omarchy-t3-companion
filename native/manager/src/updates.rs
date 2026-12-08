// Keeps the desktop AppImage on the newest patched build released by a fork.
// The running app keeps its mounted image, so a swap only takes effect on restart.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub fn asset_name() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "T3-Code-Nightly-arm64.AppImage"
    } else {
        "T3-Code-Nightly-x86_64.AppImage"
    }
}

/// `v0.1.12-nightly.20261124.51782` → (0, 1, 12, 20261124, 51782).
pub fn version_key(tag: &str) -> Option<(u64, u64, u64, u64, u64)> {
    let (core, pre) = tag.strip_prefix('v')?.split_once("-nightly.")?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let (a, b, c) = (parts.next()??, parts.next()??, parts.next()??);
    let (date, run) = pre.split_once('.')?;
    if parts.next().is_some() || date.len() != 8 {
        return None;
    }
    Some((a, b, c, date.parse().ok()?, run.parse().ok()?))
}

fn newer(candidate: &str, installed: Option<&str>) -> bool {
    match (version_key(candidate), installed.and_then(version_key)) {
        (Some(c), Some(i)) => c > i,
        (Some(_), None) => true,
        _ => false,
    }
}

/// Patched releases newest first, each with the asset for this machine.
pub fn builds(releases: &Value) -> Vec<Value> {
    let mut out: Vec<Value> = releases
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["draft"] != true)
        .filter_map(|r| {
            let tag = r["tag_name"].as_str()?;
            version_key(tag)?;
            let assets = r["assets"].as_array()?;
            let find = |name: &str| assets.iter().find(|a| a["name"] == name);
            let app = find(asset_name())?;
            let digest = app["digest"].as_str()?.strip_prefix("sha256:")?;
            Some(json!({"tag":tag,"page":r["html_url"],"url":app["browser_download_url"],"sha256":digest,
                "report":find("patch-report.json").map(|a| a["browser_download_url"].clone())}))
        })
        .collect();
    out.sort_by_key(|b| std::cmp::Reverse(version_key(b["tag"].as_str().unwrap_or(""))));
    out
}

fn hash_file(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", hasher.finalize()))
}

fn get(url: &str) -> ureq::Request {
    ureq::get(url)
        .set("User-Agent", "t3-companion")
        .set("Accept", "application/vnd.github+json")
}

fn alive(pid: u64) -> bool {
    #[cfg(target_os = "linux")]
    {
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
}

fn parent(pid: u64) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

/// True for the main process of a mounted T3 AppImage. `/proc/<pid>/environ` is useless here:
/// Chromium overwrites it when it sets the process title.
fn is_t3_appimage(pid: u64) -> bool {
    fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|exe| {
        exe.file_name().is_some_and(|n| n == "t3code")
            && exe
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|d| d.to_string_lossy().starts_with(".mount_T3-"))
    })
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn local_hour() -> Option<u32> {
    let out = Command::new("date").arg("+%H").output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

pub struct Updater {
    repository: String,
    app: PathBuf,
    runtime: PathBuf,
    state_file: PathBuf,
    check_every: Duration,
    window: (u32, u32),
    state: Value,
    last_check: Option<Instant>,
    pub error: Option<String>,
    pub busy: Option<&'static str>,
    server: crate::server_mode::Paths,
}

impl Updater {
    pub fn new(config: &Value) -> Option<Self> {
        let c = &config["updates"];
        let repository = c["repository"].as_str()?.to_owned();
        let app = PathBuf::from(
            c["appImage"]
                .as_str()
                .or(config["appExecutable"].as_str())?,
        );
        let state_file = PathBuf::from(c["stateFile"].as_str()?);
        let runtime = PathBuf::from(
            c["runtimeFile"]
                .as_str()
                .or(config["servers"][0]["runtimeFile"].as_str())?,
        );
        let window = (
            c["restartWindow"][0].as_u64().unwrap_or(3) as u32,
            c["restartWindow"][1].as_u64().unwrap_or(7) as u32,
        );
        let state = fs::read(&state_file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_else(|| json!({}));
        Some(Self {
            repository,
            app,
            runtime,
            state_file,
            check_every: Duration::from_secs(c["checkMinutes"].as_u64().unwrap_or(30).max(5) * 60),
            window,
            state,
            last_check: None,
            error: None,
            busy: None,
            server: crate::server_mode::Paths::new(config),
        })
    }

    fn prev(&self) -> PathBuf {
        self.app.with_extension("AppImage.prev")
    }

    fn save(&self) -> Result<(), String> {
        let next = self.state_file.with_extension("next");
        fs::write(&next, serde_json::to_vec_pretty(&self.state).unwrap())
            .and_then(|_| fs::rename(&next, &self.state_file))
            .map_err(|e| e.to_string())
    }

    fn installed(&self) -> Option<&str> {
        self.state["installedTag"].as_str()
    }

    /// PID of the desktop main process that runs this AppImage, if it is up.
    fn desktop_pid(&self) -> Option<(u64, String)> {
        let runtime: Value = serde_json::from_slice(&fs::read(&self.runtime).ok()?).ok()?;
        let server = runtime["pid"].as_u64().filter(|p| alive(*p))?;
        let main = parent(server)?;
        is_t3_appimage(main).then(|| {
            (
                main,
                runtime["serverVersion"].as_str().unwrap_or("").to_owned(),
            )
        })
    }

    /// Version of the running server: the app's own, or the background server's in server mode.
    fn running_version(&self) -> Option<(u64, String)> {
        if !self.server.enabled() {
            return self.desktop_pid();
        }
        let runtime: Value = serde_json::from_slice(&fs::read(&self.runtime).ok()?).ok()?;
        let pid = runtime["pid"].as_u64().filter(|p| alive(*p))?;
        Some((
            pid,
            runtime["serverVersion"].as_str().unwrap_or("").to_owned(),
        ))
    }

    pub fn pending_restart(&self) -> bool {
        match (
            self.installed().filter(|t| version_key(t).is_some()),
            self.running_version(),
        ) {
            (Some(tag), Some((_, running))) => tag.trim_start_matches('v') != running,
            _ => false,
        }
    }

    pub fn summary(&self) -> Value {
        let report = &self.state["report"];
        let patches = report["patches"].as_array().cloned().unwrap_or_default();
        let ok = patches.iter().filter(|p| p["status"] == "ok").count();
        let problems: Vec<Value> = patches
            .iter()
            .filter(|p| p["status"] != "ok")
            .map(|p| json!({"name":p["name"],"status":p["status"]}))
            .collect();
        json!({"installed":self.installed(),"latest":self.state["latestTag"],"pendingRestart":self.pending_restart(),
            "hasPrevious":self.prev().exists(),"patchesOk":ok,"patchesTotal":patches.len(),"problems":problems,
            "reportTag":report["tag"],"checkedAt":self.state["checkedAt"],"busy":self.busy,"error":self.error})
    }

    pub fn due(&self) -> bool {
        self.last_check
            .is_none_or(|t| t.elapsed() >= self.check_every)
    }

    /// Tags from another channel do not compare with this one's (the fork adds a digit to the run
    /// number), so after a switch the image is identified by its hash again.
    fn follow_channel(&mut self) {
        let switched = self.state["repository"]
            .as_str()
            .is_some_and(|r| r != self.repository);
        if let (true, Some(state)) = (switched, self.state.as_object_mut()) {
            for key in [
                "installedTag",
                "previousTag",
                "heldTag",
                "report",
                "conflictNotified",
            ] {
                state.remove(key);
            }
        }
        self.state["repository"] = json!(self.repository);
    }

    /// Looks for a newer build and installs it beside the running app.
    pub fn check(&mut self, notify: &dyn Fn(&str, &str, bool)) -> Result<(), String> {
        self.last_check = Some(Instant::now());
        let url = format!(
            "https://api.github.com/repos/{}/releases?per_page=20",
            self.repository
        );
        let releases: Value = get(&url)
            .timeout(Duration::from_secs(30))
            .call()
            .map_err(|e| format!("GitHub: {e}"))?
            .into_json()
            .map_err(|e| e.to_string())?;
        let builds = builds(&releases);
        let latest = builds.first().ok_or("No build for this machine")?.clone();
        let tag = latest["tag"].as_str().unwrap().to_owned();
        self.follow_channel();
        if self.installed().is_none() && self.app.exists() {
            // An image that matches no patched build (an official one) is replaced by the latest.
            let current = hash_file(&self.app)?;
            self.state["installedTag"] = builds
                .iter()
                .find(|b| b["sha256"] == current.as_str())
                .map_or(json!("unmatched"), |known| known["tag"].clone());
        }
        if let Some(report_url) = latest["report"].as_str() {
            if let Ok(report) = get(report_url)
                .timeout(Duration::from_secs(30))
                .call()
                .map_err(|e| e.to_string())
                .and_then(|r| r.into_json::<Value>().map_err(|e| e.to_string()))
            {
                let problems: Vec<String> = report["patches"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|p| p["status"] != "ok")
                    .filter_map(|p| p["name"].as_str().map(str::to_owned))
                    .collect();
                if !problems.is_empty() && self.state["conflictNotified"] != tag.as_str() {
                    notify(
                        "Parches fuera de la última build",
                        &format!(
                            "{} no entraron en {tag}. El resolver de conflictos ya está trabajando.",
                            problems.join(", ")
                        ),
                        false,
                    );
                    self.state["conflictNotified"] = json!(tag);
                }
                self.state["report"] = report;
            }
        }
        self.state["latestTag"] = json!(tag);
        self.state["checkedAt"] = json!(now_ms());
        let held = self.state["heldTag"].as_str() == Some(tag.as_str());
        if newer(&tag, self.installed()) && !held {
            self.install(&latest)?;
            let running = self.desktop_pid().is_some();
            notify(
                &format!("T3 actualizado a {tag}"),
                &format!(
                    "{}{}",
                    match self.summary()["patchesTotal"].as_u64() {
                        Some(total) if total > 0 =>
                            format!("{}/{total} parches dentro. ", self.summary()["patchesOk"]),
                        _ => String::new(),
                    },
                    if running {
                        "Se aplica al reiniciar T3."
                    } else {
                        "Se usará la próxima vez que abras T3."
                    }
                ),
                running,
            );
        }
        self.save()
    }

    fn install(&mut self, build: &Value) -> Result<(), String> {
        self.busy = Some("downloading");
        let result = (|| {
            let download = self.app.with_extension("AppImage.download");
            let response = get(build["url"].as_str().ok_or("Missing download URL")?)
                .set("Accept", "application/octet-stream")
                .timeout(Duration::from_secs(1800))
                .call()
                .map_err(|e| format!("Download: {e}"))?;
            let mut reader = response.into_reader();
            let mut file = fs::File::create(&download).map_err(|e| e.to_string())?;
            let mut hasher = Sha256::new();
            let mut buffer = vec![0u8; 1 << 16];
            loop {
                let n = reader.read(&mut buffer).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                hasher.update(&buffer[..n]);
                file.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
            }
            file.sync_all().map_err(|e| e.to_string())?;
            drop(file);
            if format!("{:x}", hasher.finalize()) != build["sha256"].as_str().unwrap_or("") {
                let _ = fs::remove_file(&download);
                return Err("Downloaded build failed its checksum".to_string());
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&download, fs::Permissions::from_mode(0o755))
                    .map_err(|e| e.to_string())?;
            }
            if self.app.exists() {
                fs::rename(&self.app, self.prev()).map_err(|e| e.to_string())?;
            }
            fs::rename(&download, &self.app).map_err(|e| e.to_string())?;
            self.state["previousTag"] = self.state["installedTag"].clone();
            self.state["installedTag"] = build["tag"].clone();
            self.state["installedAt"] = json!(now_ms());
            Ok(())
        })();
        self.busy = None;
        result
    }

    /// Swaps the current and previous images and keeps the rejected build from coming back.
    pub fn rollback(&mut self) -> Result<(), String> {
        let prev = self.prev();
        if !prev.exists() {
            return Err("There is no previous version".into());
        }
        let swap = self.app.with_extension("AppImage.swap");
        fs::rename(&self.app, &swap)
            .and_then(|_| fs::rename(&prev, &self.app))
            .and_then(|_| fs::rename(&swap, &prev))
            .map_err(|e| e.to_string())?;
        let rejected = self.state["installedTag"].clone();
        self.state["installedTag"] = self.state["previousTag"].clone();
        self.state["previousTag"] = rejected.clone();
        self.state["heldTag"] = rejected;
        self.save()
    }

    pub fn auto_restart_allowed(&self, working: u64) -> bool {
        let (from, to) = self.window;
        working == 0
            && self.pending_restart()
            && local_hour().is_some_and(|h| {
                if from <= to {
                    h >= from && h < to
                } else {
                    h >= from || h < to
                }
            })
    }

    /// Quits the desktop app gracefully and starts the installed image again.
    pub fn restart(&mut self) -> Result<(), String> {
        if self.server.enabled() {
            self.busy = Some("restarting");
            let mut mode = crate::server_mode::ServerMode::from_paths(self.server.clone());
            let result = mode.restart_for_update();
            self.busy = None;
            return match result? {
                true => launch(&self.app),
                false => Ok(()),
            };
        }
        if let Some((pid, _)) = self.desktop_pid() {
            self.busy = Some("restarting");
            let status = Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .status()
                .map_err(|e| e.to_string())?;
            if !status.success() {
                self.busy = None;
                return Err("Cannot stop T3".into());
            }
            let deadline = Instant::now() + Duration::from_secs(120);
            while alive(pid) {
                if Instant::now() > deadline {
                    self.busy = None;
                    return Err("T3 did not close within two minutes".into());
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
        self.busy = None;
        launch(&self.app)
    }

    /// Asks the fork to rebuild now, for when the conflict resolver has already pushed fixes.
    pub fn retry(&self) -> Result<(), String> {
        let status = Command::new("gh")
            .args([
                "workflow",
                "run",
                "o3-nightly.yml",
                "-R",
                &self.repository,
                "-f",
                "force=true",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|_| "GitHub CLI is not installed")?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| "GitHub CLI could not start the build".into())
    }
}

/// Starts T3 in its own scope so it outlives this manager, with its built-in updater off.
pub fn launch(app: &Path) -> Result<(), String> {
    launch_with(app, None, true)
}

/// Starts T3, optionally handing it a `t3code://` link.
pub fn launch_with(app: &Path, link: Option<&str>, updates_off: bool) -> Result<(), String> {
    let mut command = if Path::new("/usr/bin/systemd-run").exists() {
        let mut c = Command::new("systemd-run");
        c.args([
            "--user",
            "--scope",
            "--quiet",
            "--collect",
            "--slice=app.slice",
            "--",
        ]);
        c.arg(app);
        c
    } else {
        Command::new(app)
    };
    if let Some(link) = link {
        command.arg(link);
    }
    if updates_off {
        command.env("T3CODE_DISABLE_AUTO_UPDATE", "1");
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(crate::reap)
        .map_err(|_| "Cannot start T3".into())
}

/// Desktop notification; with `restart`, offers a button that sends `update-restart`.
pub fn notifier(commands: mpsc::Sender<String>) -> impl Fn(&str, &str, bool) {
    move |title: &str, body: &str, restart: bool| {
        let (title, body, commands) = (title.to_owned(), body.to_owned(), commands.clone());
        std::thread::spawn(move || {
            #[cfg(target_os = "macos")]
            {
                let _ = (restart, commands);
                let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
                let script = format!(
                    "display notification \"{}\" with title \"{}\"",
                    esc(&body),
                    esc(&title)
                );
                let _ = Command::new("osascript").args(["-e", &script]).status();
            }
            #[cfg(not(target_os = "macos"))]
            {
                let mut c = Command::new("notify-send");
                c.args(["--app-name", "T3 Companion"]);
                if restart {
                    c.arg("--action=restart=Reiniciar T3 ahora");
                }
                if let Ok(out) = c.arg(&title).arg(&body).output() {
                    if String::from_utf8_lossy(&out.stdout).trim() == "restart" {
                        let _ = commands.send("update-restart".into());
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_patched_builds_and_ignores_other_releases() {
        assert!(newer(
            "v0.1.12-nightly.20261124.51782",
            Some("v0.1.12-nightly.20261124.51781")
        ));
        assert!(newer(
            "v0.1.12-nightly.20261125.51801",
            Some("v0.1.12-nightly.20261124.51782")
        ));
        assert!(!newer(
            "v0.1.12-nightly.20261124.51781",
            Some("v0.1.12-nightly.20261124.51782")
        ));
        assert!(newer("v0.1.12-nightly.20261124.51782", None));
        assert!(!newer("sidebar-review-evidence-20261116", None));
        let asset = |name: &str| json!({"name":name,"digest":"sha256:ab","browser_download_url":format!("https://x/{name}")});
        let releases = json!([
            {"tag_name":"sidebar-review-evidence-20261116","assets":[asset(asset_name())]},
            {"tag_name":"v0.1.12-nightly.20261124.51781","assets":[asset("patch-report.json")]},
            {"tag_name":"v0.1.12-nightly.20261124.51782","assets":[asset(asset_name()),asset("patch-report.json")]},
            {"tag_name":"v0.1.12-nightly.20261125.51801","draft":true,"assets":[asset(asset_name())]}
        ]);
        let found = builds(&releases);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["tag"], "v0.1.12-nightly.20261124.51782");
        assert_eq!(found[0]["sha256"], "ab");
        assert_eq!(found[0]["report"], "https://x/patch-report.json");
    }

    #[test]
    fn switching_channels_forgets_the_old_channel_tags() {
        let config = |repo: &str| {
            json!({"appExecutable":"/nonexistent/T3-Code.AppImage",
            "servers":[{"runtimeFile":"/nonexistent/runtime.json"}],
            "updates":{"repository":repo,"stateFile":"/nonexistent/state.json"}})
        };
        let mut u = Updater::new(&config("pingdotgg/t3code")).unwrap();
        u.state = json!({"installedTag":"v0.1.15-nightly.20261206.57991","heldTag":"x"});
        u.follow_channel();
        assert_eq!(u.installed(), Some("v0.1.15-nightly.20261206.57991"));
        assert_eq!(u.state["repository"], "pingdotgg/t3code");
        u.state["repository"] = json!("avillagran/t3code");
        u.follow_channel();
        assert_eq!(u.installed(), None);
        assert!(u.state["heldTag"].is_null());
        assert_eq!(u.state["repository"], "pingdotgg/t3code");
    }

    #[test]
    fn rollback_swaps_images_and_holds_the_rejected_build() {
        let dir = std::env::temp_dir().join(format!("t3-updates-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let app = dir.join("T3-Code.AppImage");
        fs::write(&app, "new").unwrap();
        fs::write(dir.join("T3-Code.AppImage.prev"), "old").unwrap();
        let config = json!({"appExecutable":app,"servers":[{"runtimeFile":dir.join("runtime.json")}],
            "updates":{"repository":"o/r","stateFile":dir.join("state.json")}});
        let mut u = Updater::new(&config).unwrap();
        u.state = json!({"installedTag":"v0.1.12-nightly.20261124.51782","previousTag":"v0.1.12-nightly.20261124.51781"});
        u.rollback().unwrap();
        assert_eq!(fs::read_to_string(&app).unwrap(), "old");
        assert_eq!(
            fs::read_to_string(dir.join("T3-Code.AppImage.prev")).unwrap(),
            "new"
        );
        assert_eq!(u.state["installedTag"], "v0.1.12-nightly.20261124.51781");
        assert_eq!(u.state["heldTag"], "v0.1.12-nightly.20261124.51782");
        fs::remove_file(&app).unwrap();
        fs::remove_file(dir.join("T3-Code.AppImage.prev")).unwrap();
        fs::remove_file(dir.join("state.json")).unwrap();
        fs::remove_dir(&dir).unwrap();
    }
}
