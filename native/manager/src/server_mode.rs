// Background server: T3 runs as a user service, so the desktop app can quit completely (freeing
// its memory) while the server and its agents keep working. The service runs the app's own `t3`
// launcher, so it is always the same build as the app and updates with it.
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const DEFAULT_PORT: u64 = 3773;
#[cfg(target_os = "linux")]
const UNIT: &str = "t3-companion-server.service";
#[cfg(target_os = "macos")]
const LABEL: &str = "io.github.avillagran.t3-companion.server";

#[derive(Clone)]
pub struct Paths {
    pub t3_home: PathBuf,
    pub state_file: PathBuf,
    pub runtime_file: PathBuf,
    pub settings_file: PathBuf,
    pub log_file: PathBuf,
    pub app: Option<PathBuf>,
    /// The companion installs app builds itself, so the app's own updater stays off.
    pub app_updates_off: bool,
}

impl Paths {
    pub fn new(config: &Value) -> Self {
        let home = home_dir();
        let t3_home = std::env::var_os("T3CODE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".t3"));
        let state_dir = config["preferencesFile"]
            .as_str()
            .and_then(|p| Path::new(p).parent().map(Path::to_path_buf))
            .unwrap_or_else(std::env::temp_dir);
        let runtime_file = config["servers"][0]["runtimeFile"]
            .as_str()
            .map(PathBuf::from)
            .unwrap_or_else(|| t3_home.join("userdata/server-runtime.json"));
        Self {
            settings_file: t3_home.join("userdata/desktop-settings.json"),
            state_file: state_dir.join("server-mode.json"),
            log_file: state_dir.join("server.log"),
            runtime_file,
            app: config["appExecutable"].as_str().map(PathBuf::from),
            app_updates_off: config["updates"].is_object(),
            t3_home,
        }
    }

    /// The `t3` launcher the desktop app writes on every start; it runs the app's bundled server.
    pub fn launcher(&self) -> PathBuf {
        self.t3_home.join(if cfg!(windows) {
            "bin/t3.cmd"
        } else {
            "bin/t3"
        })
    }

    fn saved(&self) -> Value {
        fs::read(&self.state_file)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}))
    }

    fn save(&self, value: &Value) -> Result<(), String> {
        write_atomic(&self.state_file, &serde_json::to_vec_pretty(value).unwrap())
    }

    fn runtime(&self) -> Option<Value> {
        serde_json::from_slice(&fs::read(&self.runtime_file).ok()?).ok()
    }

    /// The live server's PID and runtime record, if one is up.
    fn live_server(&self) -> Option<(u32, Value)> {
        let runtime = self.runtime()?;
        let pid = runtime["pid"].as_u64().filter(|p| sys::alive(*p as u32))? as u32;
        Some((pid, runtime))
    }

    pub fn enabled(&self) -> bool {
        self.saved()["enabled"] == true
    }
}

pub struct ServerMode {
    pub paths: Paths,
    pub busy: Option<&'static str>,
    pub error: Option<String>,
    failures: u32,
    next_start: Option<Instant>,
}

impl ServerMode {
    pub fn new(config: &Value) -> Self {
        Self::from_paths(Paths::new(config))
    }

    pub fn from_paths(paths: Paths) -> Self {
        Self {
            paths,
            busy: None,
            error: None,
            failures: 0,
            next_start: None,
        }
    }

    pub fn summary(&self) -> Value {
        let saved = self.paths.saved();
        let enabled = saved["enabled"] == true;
        let external = !enabled
            && self
                .paths
                .live_server()
                .is_some_and(|(_, r)| r["serviceManaged"] == true);
        let available = self.paths.launcher().is_file();
        json!({
            "available": available,
            "enabled": enabled,
            "external": external,
            "welcome": available && !enabled && !external && saved["welcomeSeen"] != true,
            "busy": self.busy,
            "error": self.error,
        })
    }

    pub fn dismiss_welcome(&mut self) -> Result<(), String> {
        let mut saved = self.paths.saved();
        saved["welcomeSeen"] = json!(true);
        self.paths.save(&saved)
    }

    /// Moves the server out of the desktop app. `report` is called after each step.
    pub fn enable(&mut self, working: u64, report: &dyn Fn(&ServerMode)) -> Result<(), String> {
        let launcher = self.paths.launcher();
        if !launcher.is_file() {
            return Err(text(
                "Abre T3 una vez para que instale su comando t3, y vuelve a intentarlo",
                "Open T3 once so it installs its t3 command, then try again",
            ));
        }
        if working > 0 {
            return Err(busy_threads());
        }
        let mut saved = self.paths.saved();
        let desktop = read_json(&self.paths.settings_file)?;
        let previous = self.paths.live_server();
        if let Some((_, runtime)) = &previous {
            if runtime["serviceManaged"] == true {
                return Err(text(
                    "El servicio en segundo plano de T3 (t3 service) ya está activo",
                    "T3's own background service (t3 service) is already running",
                ));
            }
        }
        let port = previous
            .as_ref()
            .and_then(|(_, r)| r["port"].as_u64())
            .filter(|p| *p > 0 && *p <= 65535)
            .unwrap_or(DEFAULT_PORT);
        let args = serve_args(port, &desktop);
        self.step("closing", report);
        let app_was_open = close_desktop(&self.paths)?;
        if let Some((pid, _)) = self.paths.live_server() {
            return Err(format!(
                "{} (PID {pid})",
                text(
                    "Otro servidor T3 sigue usando esta carpeta de T3",
                    "Another T3 server is still using this T3 home"
                )
            ));
        }
        let had_local = desktop.get("localEnvironmentEnabled").cloned();
        saved["enabled"] = json!(true);
        saved["welcomeSeen"] = json!(true);
        saved["port"] = json!(port);
        saved["args"] = json!(args);
        saved["desktopLocalEnvironment"] = had_local.clone().unwrap_or(Value::Null);
        self.step("starting", report);
        let result = (|| {
            set_local_environment(&self.paths.settings_file, Some(false))?;
            self.paths.save(&saved)?;
            install_service(&self.paths, &args)?;
            wait_for_server(&self.paths, port, Duration::from_secs(120))?;
            self.step("pairing", report);
            let pair = pairing_url(&self.paths, port)?;
            open_app(&self.paths, Some(&pair_link(&pair)))
        })();
        if let Err(error) = result {
            let _ = uninstall_service(&self.paths);
            let _ = set_local_environment(
                &self.paths.settings_file,
                had_local.and_then(|v| v.as_bool()),
            );
            saved["enabled"] = json!(false);
            let _ = self.paths.save(&saved);
            if app_was_open {
                let _ = open_app(&self.paths, None);
            }
            return Err(error);
        }
        self.failures = 0;
        Ok(())
    }

    /// Gives the server back to the desktop app.
    pub fn disable(&mut self, working: u64, report: &dyn Fn(&ServerMode)) -> Result<(), String> {
        if working > 0 {
            return Err(busy_threads());
        }
        let mut saved = self.paths.saved();
        self.step("closing", report);
        let app_was_open = close_desktop(&self.paths)?;
        self.step("stopping", report);
        uninstall_service(&self.paths)?;
        wait_until(Duration::from_secs(60), || {
            self.paths.live_server().is_none()
        })
        .map_err(|_| text("El servidor no se detuvo", "The server did not stop"))?;
        set_local_environment(
            &self.paths.settings_file,
            saved["desktopLocalEnvironment"].as_bool(),
        )?;
        saved["enabled"] = json!(false);
        self.paths.save(&saved)?;
        if app_was_open {
            self.step("reopening", report);
            open_app(&self.paths, None)?;
        }
        Ok(())
    }

    /// Restarts the server so it runs a freshly installed app build. Returns whether the app was open.
    pub fn restart_for_update(&mut self) -> Result<bool, String> {
        let app_was_open = close_desktop(&self.paths)?;
        let port = self.paths.saved()["port"].as_u64().unwrap_or(DEFAULT_PORT);
        restart_service(&self.paths)?;
        wait_for_server(&self.paths, port, Duration::from_secs(120))?;
        Ok(app_was_open)
    }

    /// Windows has no user service manager the server can use without a console window, so the
    /// companion starts it itself and starts it again if it stops.
    pub fn supervise(&mut self) {
        if !cfg!(windows) || self.busy.is_some() || !self.paths.enabled() {
            return;
        }
        if self.paths.live_server().is_some() {
            self.failures = 0;
            return;
        }
        if self.next_start.is_some_and(|t| Instant::now() < t) {
            return;
        }
        let args = self.paths.saved()["args"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let args: Vec<String> = args
            .iter()
            .filter_map(|a| a.as_str().map(str::to_owned))
            .collect();
        if let Err(error) = install_service(&self.paths, &args) {
            self.error = Some(error);
        }
        self.failures += 1;
        // A fresh server takes a while to write its runtime file; never start a second one meanwhile.
        self.next_start =
            Some(Instant::now() + Duration::from_secs(60 * u64::from(self.failures.min(10))));
    }

    fn step(&mut self, step: &'static str, report: &dyn Fn(&ServerMode)) {
        self.busy = Some(step);
        report(self);
    }
}

fn busy_threads() -> String {
    text(
        "Hay hilos trabajando; vuelve a intentarlo cuando terminen",
        "Threads are still working; try again when they finish",
    )
}

pub fn text(es: &str, en: &str) -> String {
    if std::env::var_os("T3_COMPANION_LIVE").is_some() {
        es
    } else {
        en
    }
    .to_owned()
}

fn home_dir() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let next = path.with_extension("companion-next");
    fs::write(&next, bytes)
        .and_then(|_| fs::rename(&next, path))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// A missing file is an empty object; an unreadable one is an error, so it is never overwritten.
fn read_json(path: &Path) -> Result<Value, String> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
            .ok()
            .filter(Value::is_object)
            .ok_or_else(|| {
                format!(
                    "{}: {}",
                    path.display(),
                    text("JSON no válido", "invalid JSON")
                )
            }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Sets the desktop app's "Local environment" switch, keeping every other setting. `None` restores
/// the default by removing the key.
fn set_local_environment(path: &Path, enabled: Option<bool>) -> Result<(), String> {
    let mut settings = read_json(path)?;
    let map = settings.as_object_mut().unwrap();
    match enabled {
        Some(value) => map.insert("localEnvironmentEnabled".into(), json!(value)),
        None => map.remove("localEnvironmentEnabled"),
    };
    write_atomic(path, &serde_json::to_vec_pretty(&settings).unwrap())
}

/// Carries the desktop app's network exposure over, so phones and other machines keep reaching it.
fn serve_args(port: u64, desktop: &Value) -> Vec<String> {
    let mut args = vec![
        "serve".into(),
        "--port".into(),
        port.to_string(),
        "--no-browser".into(),
    ];
    if desktop["serverExposureMode"] == "network-accessible" {
        args.push("--lan".into());
    }
    if desktop["tailscaleServeEnabled"] == true {
        args.push("--tailscale-serve".into());
        if let Some(p) = desktop["tailscaleServePort"].as_u64() {
            args.push("--tailscale-serve-port".into());
            args.push(p.to_string());
        }
    }
    args
}

fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) -> Result<(), ()> {
    let deadline = Instant::now() + limit;
    while !done() {
        if Instant::now() > deadline {
            return Err(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Ok(())
}

fn wait_for_server(paths: &Paths, port: u64, limit: Duration) -> Result<(), String> {
    wait_until(limit, || {
        paths
            .live_server()
            .is_some_and(|(_, r)| r["port"].as_u64() == Some(port))
    })
    .map_err(|_| {
        format!(
            "{} {}",
            text(
                "El servidor no arrancó; revisa",
                "The server did not start; see"
            ),
            paths.log_file.display()
        )
    })
}

/// Quits every desktop app window process gracefully. Returns whether one was running.
fn close_desktop(paths: &Paths) -> Result<bool, String> {
    // Outside server mode the live server is the app's own, and it exits right after the app.
    let own_server = (!paths.enabled())
        .then(|| paths.live_server())
        .flatten()
        .filter(|(_, r)| r["serviceManaged"] != true)
        .map(|(pid, _)| pid);
    let pids = sys::desktop_pids();
    for pid in &pids {
        sys::quit(*pid);
    }
    let limit = Duration::from_secs(120);
    wait_until(limit, || {
        pids.iter().all(|p| !sys::alive(*p)) && own_server.is_none_or(|p| !sys::alive(p))
    })
    .map_err(|_| {
        text(
            "T3 no se cerró en dos minutos",
            "T3 did not close within two minutes",
        )
    })?;
    Ok(!pids.is_empty())
}

/// Runs the app's `t3` launcher with `args` and returns its standard output.
fn run_t3(paths: &Paths, args: &[&str]) -> Result<String, String> {
    let mut command = sys::t3_command(paths)?;
    let out = command
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "t3 {}: {}",
            args.first().copied().unwrap_or(""),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn pairing_url(paths: &Paths, port: u64) -> Result<String, String> {
    let base = format!("http://127.0.0.1:{port}");
    let out = run_t3(
        paths,
        &["auth", "pairing", "create", "--base-url", &base, "--json"],
    )?;
    let issued: Value = serde_json::from_str(out.trim()).map_err(|_| "Invalid pairing output")?;
    issued["pairUrl"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "Missing pairing URL".into())
}

fn pair_link(pair_url: &str) -> String {
    let encoded: String = pair_url
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    format!("t3code://pair?pairingUrl={encoded}")
}

fn open_app(paths: &Paths, link: Option<&str>) -> Result<(), String> {
    let app = paths.app.clone().or_else(|| sys::app_from_launcher(paths));
    let Some(app) = app.filter(|a| a.exists()) else {
        return Ok(());
    };
    crate::updates::launch_with(&app, link, paths.app_updates_off)
}

fn install_service(paths: &Paths, args: &[String]) -> Result<(), String> {
    sys::install_service(paths, args)
}
fn uninstall_service(paths: &Paths) -> Result<(), String> {
    sys::uninstall_service(paths)
}
fn restart_service(paths: &Paths) -> Result<(), String> {
    sys::restart_service(paths)
}

#[cfg(unix)]
fn checked(command: &mut Command, what: &str) -> Result<(), String> {
    let out = command
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{what}: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{what}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

#[cfg(unix)]
mod sys {
    use super::*;

    pub fn alive(pid: u32) -> bool {
        // Signal 0 only probes; EPERM still means alive.
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    pub fn quit(pid: u32) {
        let _ = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status();
    }

    /// A process: PID, parent PID, executable path and command line.
    pub type Row = (u32, u32, String, String);

    /// Every process, identified by its real executable rather than its arguments, which may
    /// mention any path.
    #[cfg(target_os = "linux")]
    fn processes() -> Vec<Row> {
        let Ok(dir) = fs::read_dir("/proc") else {
            return vec![];
        };
        dir.filter_map(Result::ok)
            .filter_map(|entry| {
                let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
                let exe = fs::read_link(entry.path().join("exe")).ok()?;
                let stat = fs::read_to_string(entry.path().join("stat")).ok()?;
                let ppid = stat
                    .rsplit_once(')')?
                    .1
                    .split_whitespace()
                    .nth(1)?
                    .parse()
                    .ok()?;
                let args = fs::read(entry.path().join("cmdline")).ok()?;
                let args = String::from_utf8_lossy(&args).replace('\0', " ");
                Some((pid, ppid, exe.to_string_lossy().into_owned(), args))
            })
            .collect()
    }

    #[cfg(target_os = "macos")]
    fn processes() -> Vec<Row> {
        let table = |column: &str| -> std::collections::HashMap<u32, (u32, String)> {
            let Ok(out) = Command::new("ps")
                .args(["-axww", "-o", &format!("pid=,ppid=,{column}=")])
                .output()
            else {
                return Default::default();
            };
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .filter_map(|line| {
                    let line = line.trim_start();
                    let (pid, rest) = line.split_once(char::is_whitespace)?;
                    let rest = rest.trim_start();
                    let (ppid, value) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                    Some((
                        pid.parse().ok()?,
                        (ppid.parse().ok()?, value.trim().to_owned()),
                    ))
                })
                .collect()
        };
        let args = table("args");
        table("comm")
            .into_iter()
            .map(|(pid, (ppid, exe))| {
                let args = args.get(&pid).map(|(_, a)| a.clone()).unwrap_or_default();
                (pid, ppid, exe, args)
            })
            .collect()
    }

    /// Main processes of the desktop app. Every Chromium helper and Node child runs the same
    /// executable under the main process, so the main one is the app process whose parent is not.
    pub fn desktop_pids() -> Vec<u32> {
        main_pids(&processes())
            .into_iter()
            .filter(|pid| *pid != std::process::id())
            .collect()
    }

    pub fn main_pids(rows: &[Row]) -> Vec<u32> {
        let is_app = |exe: &str| {
            let name = Path::new(exe)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("");
            name == "t3code"
                || (exe.contains(".app/Contents/MacOS/T3 Code") && !name.contains("Helper"))
        };
        let app: std::collections::HashSet<u32> = rows
            .iter()
            .filter(|(_, _, exe, _)| is_app(exe))
            .map(|(pid, ..)| *pid)
            .collect();
        rows.iter()
            .filter(|(pid, ppid, _, args)| {
                app.contains(pid) && !app.contains(ppid) && !args.contains("bin.mjs")
            })
            .map(|(pid, ..)| *pid)
            .collect()
    }

    pub fn t3_command(paths: &Paths) -> Result<Command, String> {
        let mut c = Command::new(paths.launcher());
        c.env("T3CODE_HOME", &paths.t3_home);
        Ok(c)
    }

    pub fn app_from_launcher(_paths: &Paths) -> Option<PathBuf> {
        None
    }

    #[cfg(target_os = "linux")]
    fn unit_path() -> PathBuf {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().join(".config"))
            .join("systemd/user")
            .join(UNIT)
    }

    #[cfg(target_os = "linux")]
    pub fn unit(paths: &Paths, args: &[String]) -> String {
        let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
        let exec = std::iter::once(paths.launcher().to_string_lossy().into_owned())
            .chain(args.iter().cloned())
            .map(|a| quote(&a))
            .collect::<Vec<_>>()
            .join(" ");
        format!(
            "[Unit]\nDescription=T3 Code server (T3 Companion)\n\n[Service]\nEnvironment={}\nExecStart={exec}\nRestart=on-failure\nRestartSec=5\n# The server stops provider sessions before it exits.\nTimeoutStopSec=30\nStandardOutput=append:{log}\nStandardError=append:{log}\n\n[Install]\nWantedBy=default.target\n",
            quote(&format!("T3CODE_HOME={}", paths.t3_home.display())),
            log = paths.log_file.display(),
        )
    }

    #[cfg(target_os = "linux")]
    fn systemctl(args: &[&str]) -> Result<(), String> {
        checked(
            Command::new("systemctl").arg("--user").args(args),
            "systemctl",
        )
    }

    #[cfg(target_os = "linux")]
    pub fn install_service(paths: &Paths, args: &[String]) -> Result<(), String> {
        super::write_atomic(&unit_path(), unit(paths, args).as_bytes())?;
        systemctl(&["daemon-reload"])?;
        systemctl(&["enable", "--now", UNIT])
    }

    #[cfg(target_os = "linux")]
    pub fn uninstall_service(_paths: &Paths) -> Result<(), String> {
        let path = unit_path();
        if !path.exists() {
            return Ok(());
        }
        systemctl(&["disable", "--now", UNIT])?;
        fs::remove_file(&path).map_err(|e| e.to_string())?;
        systemctl(&["daemon-reload"])
    }

    #[cfg(target_os = "linux")]
    pub fn restart_service(_paths: &Paths) -> Result<(), String> {
        systemctl(&["restart", UNIT])
    }

    #[cfg(target_os = "macos")]
    fn plist_path() -> PathBuf {
        home_dir()
            .join("Library/LaunchAgents")
            .join(format!("{LABEL}.plist"))
    }

    #[cfg(target_os = "macos")]
    fn domain() -> String {
        let uid = Command::new("id")
            .arg("-u")
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default();
        format!("gui/{uid}")
    }

    #[cfg(target_os = "macos")]
    pub fn plist(paths: &Paths, args: &[String]) -> String {
        let esc = |s: &str| {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };
        let program = std::iter::once(paths.launcher().to_string_lossy().into_owned())
            .chain(args.iter().cloned())
            .map(|a| format!("    <string>{}</string>\n", esc(&a)))
            .collect::<String>();
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
{program}  </array>
  <key>EnvironmentVariables</key>
  <dict>
    <key>T3CODE_HOME</key>
    <string>{home}</string>
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>ExitTimeOut</key>
  <integer>30</integer>
  <key>StandardOutPath</key>
  <string>{log}</string>
  <key>StandardErrorPath</key>
  <string>{log}</string>
</dict>
</plist>
"#,
            home = esc(&paths.t3_home.to_string_lossy()),
            log = esc(&paths.log_file.to_string_lossy()),
        )
    }

    #[cfg(target_os = "macos")]
    pub fn install_service(paths: &Paths, args: &[String]) -> Result<(), String> {
        let _ = Command::new("launchctl")
            .args(["bootout", &format!("{}/{LABEL}", domain())])
            .stderr(Stdio::null())
            .status();
        super::write_atomic(&plist_path(), plist(paths, args).as_bytes())?;
        checked(
            Command::new("launchctl")
                .args(["bootstrap", &domain()])
                .arg(plist_path()),
            "launchctl",
        )
    }

    #[cfg(target_os = "macos")]
    pub fn uninstall_service(_paths: &Paths) -> Result<(), String> {
        let path = plist_path();
        if !path.exists() {
            return Ok(());
        }
        let _ = Command::new("launchctl")
            .args(["bootout", &format!("{}/{LABEL}", domain())])
            .stderr(Stdio::null())
            .status();
        fs::remove_file(&path).map_err(|e| e.to_string())
    }

    #[cfg(target_os = "macos")]
    pub fn restart_service(_paths: &Paths) -> Result<(), String> {
        checked(
            Command::new("launchctl").args(["kickstart", "-k", &format!("{}/{LABEL}", domain())]),
            "launchctl",
        )
    }
}

#[cfg(windows)]
mod sys {
    use super::*;
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

    fn powershell(script: &str) -> Option<String> {
        let out = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    pub fn alive(pid: u32) -> bool {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, STILL_ACTIVE},
            System::Threading::{
                GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        };
        // SAFETY: the handle is checked before use and closed exactly once.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(handle, &mut code) != 0;
            CloseHandle(handle);
            ok && code == STILL_ACTIVE as u32
        }
    }

    /// Asks the app's windows to close; with no windows left the app quits and stops its server.
    pub fn quit(pid: u32) {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    pub fn desktop_pids() -> Vec<u32> {
        powershell(
            "$p = @(Get-CimInstance Win32_Process -Filter \"Name LIKE 'T3 Code%'\"); $ids = $p.ProcessId; $p | Where-Object { $ids -notcontains $_.ParentProcessId -and $_.CommandLine -notmatch 'bin\\.mjs' } | ForEach-Object { $_.ProcessId }",
        )
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().parse().ok())
        .collect()
    }

    /// The executable and server entry from the launcher's run line: `"<exe>" "<entry>" %*`.
    fn launcher_target(paths: &Paths) -> Result<(PathBuf, PathBuf), String> {
        let script = fs::read_to_string(paths.launcher()).map_err(|e| e.to_string())?;
        let line = script
            .lines()
            .find(|l| l.trim_end().ends_with("%*") && l.starts_with('"'))
            .ok_or("Unsupported t3 launcher")?;
        let parts: Vec<&str> = line.split('"').collect();
        if parts.len() < 4 {
            return Err("Unsupported t3 launcher".into());
        }
        let unescape = |s: &str| s.replace("%%", "%");
        Ok((
            PathBuf::from(unescape(parts[1])),
            PathBuf::from(unescape(parts[3])),
        ))
    }

    pub fn app_from_launcher(paths: &Paths) -> Option<PathBuf> {
        launcher_target(paths).ok().map(|(exe, _)| exe)
    }

    /// Runs the server entry with the app's executable directly: unlike the `.cmd` launcher, this
    /// opens no console window.
    pub fn t3_command(paths: &Paths) -> Result<Command, String> {
        let (exe, entry) = launcher_target(paths)?;
        let mut c = Command::new(exe);
        c.arg(entry)
            .env("ELECTRON_RUN_AS_NODE", "1")
            .env("T3CODE_HOME", &paths.t3_home)
            .env("T3CODE_CLI_PATH", paths.launcher())
            .creation_flags(CREATE_NO_WINDOW);
        Ok(c)
    }

    pub fn install_service(paths: &Paths, args: &[String]) -> Result<(), String> {
        let log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&paths.log_file)
            .map_err(|e| e.to_string())?;
        let spawn = |flags: u32| {
            let mut c = t3_command(paths)?;
            c.args(args)
                .creation_flags(flags)
                .stdin(Stdio::null())
                .stdout(log.try_clone().map_err(|e| e.to_string())?)
                .stderr(log.try_clone().map_err(|e| e.to_string())?);
            c.spawn().map_err(|e| e.to_string())
        };
        let base = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW;
        // Breaking away keeps the server alive when the companion's job ends; not every job allows it.
        let child = spawn(base | CREATE_BREAKAWAY_FROM_JOB).or_else(|_| spawn(base))?;
        crate::reap(child);
        Ok(())
    }

    pub fn uninstall_service(paths: &Paths) -> Result<(), String> {
        if let Some((pid, runtime)) = paths.live_server() {
            if runtime["serviceManaged"] != true {
                let _ = Command::new("taskkill")
                    .args(["/PID", &pid.to_string(), "/T", "/F"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
        Ok(())
    }

    pub fn restart_service(paths: &Paths) -> Result<(), String> {
        uninstall_service(paths)?;
        let _ = wait_until(Duration::from_secs(30), || paths.live_server().is_none());
        let args = paths.saved()["args"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let args: Vec<String> = args
            .iter()
            .filter_map(|a| a.as_str().map(str::to_owned))
            .collect();
        install_service(paths, &args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("t3-companion-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn local_environment_switch_keeps_other_settings_and_restores_default() {
        let dir = temp("settings");
        let path = dir.join("desktop-settings.json");
        fs::write(
            &path,
            r#"{"serverExposureMode":"network-accessible","wslOnly":false}"#,
        )
        .unwrap();
        set_local_environment(&path, Some(false)).unwrap();
        let v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["localEnvironmentEnabled"], false);
        assert_eq!(v["serverExposureMode"], "network-accessible");
        set_local_environment(&path, None).unwrap();
        let v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(v.get("localEnvironmentEnabled").is_none());
        assert_eq!(v["wslOnly"], false);
        fs::write(&path, "not json").unwrap();
        assert!(set_local_environment(&path, Some(false)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "not json");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn serve_args_follow_desktop_exposure() {
        assert_eq!(
            serve_args(3773, &json!({})),
            ["serve", "--port", "3773", "--no-browser"]
        );
        assert_eq!(
            serve_args(
                4000,
                &json!({"serverExposureMode":"network-accessible","tailscaleServeEnabled":true,"tailscaleServePort":8443})
            ),
            [
                "serve",
                "--port",
                "4000",
                "--no-browser",
                "--lan",
                "--tailscale-serve",
                "--tailscale-serve-port",
                "8443"
            ]
        );
    }

    #[test]
    fn pair_link_encodes_the_pairing_url() {
        assert_eq!(
            pair_link("http://127.0.0.1:3773/pair#token=a+b/c"),
            "t3code://pair?pairingUrl=http%3A%2F%2F127.0.0.1%3A3773%2Fpair%23token%3Da%2Bb%2Fc"
        );
    }

    #[test]
    fn welcome_shows_until_dismissed_and_only_with_a_launcher() {
        let dir = temp("welcome");
        let home = dir.join("t3");
        let config = json!({"preferencesFile": dir.join("preferences.json"),
            "servers":[{"runtimeFile": home.join("userdata/server-runtime.json")}]});
        std::env::set_var("T3CODE_HOME", &home);
        let mut mode = ServerMode::new(&config);
        assert_eq!(mode.summary()["welcome"], false);
        fs::create_dir_all(home.join("bin")).unwrap();
        fs::write(mode.paths.launcher(), "#!/bin/sh\n").unwrap();
        assert_eq!(mode.summary()["welcome"], true);
        mode.dismiss_welcome().unwrap();
        assert_eq!(mode.summary()["welcome"], false);
        assert_eq!(mode.summary()["enabled"], false);
        std::env::remove_var("T3CODE_HOME");
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn desktop_main_process_is_the_app_process_without_an_app_parent() {
        let m = "/home/me/.tmp/.mount_T3-CodfFhggL";
        let t3 = format!("{m}/t3code");
        let mac = "/Applications/T3 Code.app/Contents/MacOS/T3 Code";
        let row = |pid, ppid, exe: &str, args: String| (pid, ppid, exe.to_owned(), args);
        let rows = vec![
            row(10, 1, "/usr/bin/T3-Code.AppImage", String::new()),
            row(11, 10, &t3, t3.clone()),
            row(12, 11, &t3, format!("{t3} --type=zygote --no-zygote-sandbox")),
            row(13, 11, &t3, format!("{t3} --max-semi-space-size=8 --require x.cjs")),
            row(14, 13, &t3, format!("{t3} --input-type=module -e /** proxy */")),
            row(20, 19, &t3, format!("{t3} {m}/resources/app.asar/apps/server/dist/bin.mjs serve")),
            row(21, 20, &t3, format!("{t3} --input-type=module -e /** proxy */")),
            row(30, 1, mac, mac.into()),
            row(31, 30, "/Applications/T3 Code.app/Contents/Frameworks/T3 Code Helper (Renderer).app/Contents/MacOS/T3 Code Helper (Renderer)", "--type=renderer".into()),
            // Arguments that merely mention the app's paths are not the app.
            row(40, 1, "/usr/bin/bwrap", "bwrap --tmpfs /home/me/.local/share/t3code --tmpfs /x".into()),
            row(41, 1, "/usr/bin/ls", format!("ls {t3}")),
        ];
        assert_eq!(sys::main_pids(&rows), vec![11, 30]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn unit_runs_the_launcher_with_the_home_and_logs() {
        let paths = Paths {
            t3_home: "/home/me/.t3".into(),
            state_file: "/s/server-mode.json".into(),
            runtime_file: "/home/me/.t3/userdata/server-runtime.json".into(),
            settings_file: "/home/me/.t3/userdata/desktop-settings.json".into(),
            log_file: "/s/server.log".into(),
            app: None,
            app_updates_off: false,
        };
        let unit = sys::unit(&paths, &serve_args(3773, &json!({})));
        assert!(unit
            .contains(r#"ExecStart="/home/me/.t3/bin/t3" "serve" "--port" "3773" "--no-browser""#));
        assert!(unit.contains(r#"Environment="T3CODE_HOME=/home/me/.t3""#));
        assert!(unit.contains("StandardOutput=append:/s/server.log"));
    }
}
