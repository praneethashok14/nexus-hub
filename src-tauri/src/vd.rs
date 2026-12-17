//! NEXUS Virtual Desktop, Hub side. The Dashboard section talks to `nexus-vd-host` (the
//! small user service that holds the network listener, pairing and, later, capture and
//! input) over its local socket. Settings live here, in the Hub's settings store; the
//! service gets them with `configure` and keeps none of its own.

use crate::db::Db;
use crate::settings::Settings;
use nexus_vd::proto::{self, Event, HostConfig, Request, Response};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

pub type VdSvc = Arc<VdService>;

pub struct VdService {
    app: Option<AppHandle>,
    db: Db,
    /// Bumped on every apply; an older subscriber loop stops when it sees a newer one.
    generation: AtomicU64,
    last_error: Mutex<Option<String>>,
}

static REQ_ID: AtomicU64 = AtomicU64::new(1);

/// One request on a fresh connection to the host's socket.
pub async fn call(cmd: &str, args: Value, limit: Duration) -> Result<Value, String> {
    let path = proto::socket_path();
    let mut s = tokio::time::timeout(Duration::from_secs(2), UnixStream::connect(&path))
        .await
        .map_err(|_| "The Virtual Desktop service didn't answer.".to_string())?
        .map_err(|e| format!("The Virtual Desktop service isn't running ({e})."))?;
    let req = Request { id: REQ_ID.fetch_add(1, Ordering::Relaxed), cmd: cmd.into(), args };
    let mut line = serde_json::to_string(&req).map_err(|e| e.to_string())?;
    line.push('\n');
    s.write_all(line.as_bytes()).await.map_err(|e| e.to_string())?;
    let mut lines = BufReader::new(s).lines();
    let reply = tokio::time::timeout(limit, lines.next_line())
        .await
        .map_err(|_| "The Virtual Desktop service took too long to answer.".to_string())?
        .map_err(|e| e.to_string())?
        .ok_or("The Virtual Desktop service closed the connection.")?;
    let r: Response = serde_json::from_str(&reply).map_err(|e| e.to_string())?;
    if r.ok {
        Ok(r.data)
    } else {
        Err(r.error.unwrap_or_else(|| "Unknown error".into()))
    }
}

/// The host service captures the screen through the ScreenCast portal and injects input
/// with libei, so it only exists on Linux (KDE Plasma). On macOS it stays off.
pub const SUPPORTED: bool = cfg!(target_os = "linux");

/// Where the service binary is: `NEXUS_VD_HOST`, next to `nexus`, or the packaged path.
fn host_binary() -> Option<PathBuf> {
    let mut c: Vec<PathBuf> = Vec::new();
    if let Some(p) = std::env::var_os("NEXUS_VD_HOST") {
        c.push(p.into());
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            c.push(d.join("nexus-vd-host"));
        }
    }
    c.push("/usr/lib/nexus/nexus-vd-host".into());
    c.into_iter().find(|p| p.is_file())
}

fn systemd_unit_installed() -> bool {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    ["/usr/lib/systemd/user/nexus-vd.service", "/etc/systemd/user/nexus-vd.service"]
        .iter()
        .map(PathBuf::from)
        .chain([home.join(".config/systemd/user/nexus-vd.service")])
        .any(|p| p.is_file())
}

pub fn host_config(s: &Settings) -> HostConfig {
    HostConfig { port: s.vd.port, name: s.vd.name.clone(), mdns: s.vd.mdns, stream: s.vd.stream.clone() }
}

impl VdService {
    pub fn start(app: Option<AppHandle>, db: Db) -> VdSvc {
        let svc = Arc::new(VdService { app, db, generation: AtomicU64::new(0), last_error: Mutex::new(None) });
        let s = svc.clone();
        tauri::async_runtime::spawn(async move { s.apply().await });
        svc
    }

    fn settings(&self) -> Settings {
        Settings::load(&self.db)
    }

    fn emit(&self, event: &str, payload: Value) {
        if let Some(app) = &self.app {
            let _ = app.emit(event, payload);
        }
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().unwrap().clone()
    }

    fn set_error(&self, e: Option<String>) {
        if let Some(e) = &e {
            log::warn!("virtual desktop: {e}");
        }
        *self.last_error.lock().unwrap() = e;
    }

    /// Brings the service in line with the settings: started and configured when
    /// Virtual Desktop is on, stopped when it's off.
    pub async fn apply(self: &Arc<Self>) {
        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let s = self.settings();
        if !s.vd.enabled || !SUPPORTED {
            let _ = call("shutdown", Value::Null, Duration::from_secs(2)).await;
            self.set_error(None);
            self.emit("vd-changed", Value::Null);
            return;
        }
        match self.ensure_running().await {
            Ok(()) => match call("configure", serde_json::to_value(host_config(&s)).unwrap(), Duration::from_secs(10)).await {
                Ok(_) => self.set_error(None),
                Err(e) => self.set_error(Some(e)),
            },
            Err(e) => self.set_error(Some(e)),
        }
        self.emit("vd-changed", Value::Null);
        let me = self.clone();
        tauri::async_runtime::spawn(async move { me.subscribe(gen).await });
    }

    async fn ensure_running(&self) -> Result<(), String> {
        if call("ping", Value::Null, Duration::from_secs(2)).await.is_ok() {
            return Ok(());
        }
        if let Some(dir) = proto::socket_path().parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if systemd_unit_installed() {
            let ok = tokio::process::Command::new("systemctl")
                .args(["--user", "start", "nexus-vd.service"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .await
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                for _ in 0..30 {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    if call("ping", Value::Null, Duration::from_secs(1)).await.is_ok() {
                        log::info!("virtual desktop service started (systemd)");
                        return Ok(());
                    }
                }
                log::warn!("nexus-vd.service didn't come up; starting the service directly");
                let _ = tokio::process::Command::new("systemctl").args(["--user", "stop", "nexus-vd.service"]).status().await;
            }
        }
        {
            let bin = host_binary().ok_or("nexus-vd-host isn't installed. Reinstall nexus-hub.")?;
            let log = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("nexus");
            let _ = std::fs::create_dir_all(&log);
            let out = std::fs::File::create(log.join("vd-host.log")).map_err(|e| e.to_string())?;
            let err = out.try_clone().map_err(|e| e.to_string())?;
            use std::os::unix::process::CommandExt;
            let mut child = std::process::Command::new(&bin)
                .stdin(std::process::Stdio::null())
                .stdout(out)
                .stderr(err)
                .process_group(0)
                .spawn()
                .map_err(|e| format!("Couldn't start {}: {e}", bin.display()))?;
            // reap it when it exits, so no zombie is left behind
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if call("ping", Value::Null, Duration::from_secs(1)).await.is_ok() {
                log::info!("virtual desktop service started");
                return Ok(());
            }
        }
        Err("The Virtual Desktop service didn't start. See `journalctl --user -u nexus-vd` or ~/.cache/nexus/vd-host.log.".into())
    }

    /// Follows the service's events while this generation is current. If the service goes
    /// away while Virtual Desktop is on, it is started again.
    async fn subscribe(self: Arc<Self>, gen: u64) {
        let mut failures = 0u32;
        while self.generation.load(Ordering::SeqCst) == gen && self.settings().vd.enabled {
            if let Ok(mut s) = UnixStream::connect(proto::socket_path()).await {
                let req = format!("{}\n", json!({"id": 0, "cmd": "subscribe"}));
                if s.write_all(req.as_bytes()).await.is_ok() {
                    failures = 0;
                    let mut lines = BufReader::new(s).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        if self.generation.load(Ordering::SeqCst) != gen {
                            return;
                        }
                        match serde_json::from_str::<Event>(&line) {
                            Ok(Event::Changed) => self.emit("vd-changed", Value::Null),
                            Ok(Event::PairRequest(r)) => self.on_pair_request(r),
                            Ok(Event::ViewRequest(r)) => self.on_view_request(r),
                            Err(_) => {} // the reply to `subscribe`
                        }
                    }
                }
            }
            if self.generation.load(Ordering::SeqCst) != gen || !self.settings().vd.enabled {
                return;
            }
            self.emit("vd-changed", Value::Null);
            failures += 1;
            tokio::time::sleep(Duration::from_secs(2u64.pow(failures.min(4)))).await;
            if let Err(e) = self.ensure_running().await {
                self.set_error(Some(e));
                continue;
            }
            let cfg = serde_json::to_value(host_config(&self.settings())).unwrap();
            if let Err(e) = call("configure", cfg, Duration::from_secs(10)).await {
                self.set_error(Some(e));
            } else {
                self.set_error(None);
            }
        }
    }

    fn on_pair_request(&self, r: proto::PairRequestInfo) {
        let s = self.settings();
        if let Some(app) = &self.app {
            if s.vd.show_on_request {
                crate::show_main(app);
                let _ = app.emit_to("main", "cli", json!({ "kind": "section", "value": "vd" }));
            }
        }
        self.emit("vd-changed", Value::Null);
        if self.app.is_some() {
            let body = format!(
                "{} ({}, {}) wants to connect. Check number {} {}. Open NEXUS → Virtual Desktop to allow or decline.",
                r.name,
                if r.platform.is_empty() { "unknown device" } else { &r.platform },
                r.address,
                &r.check[..3.min(r.check.len())],
                &r.check[3.min(r.check.len())..]
            );
            tauri::async_runtime::spawn(async move {
                let _ = crate::desktop::notify("Device wants to connect", &body).await;
            });
        }
    }
}

impl VdService {
    fn on_view_request(&self, r: proto::ViewRequestInfo) {
        if let Some(app) = &self.app {
            if self.settings().vd.show_on_request {
                crate::show_main(app);
                let _ = app.emit_to("main", "cli", json!({ "kind": "section", "value": "vd" }));
            }
            let extend = r.mode == "extend";
            let body = format!(
                "{} ({}) wants to {}. Open NEXUS → Virtual Desktop to allow or decline.",
                r.name,
                if r.platform.is_empty() { "unknown device" } else { &r.platform },
                if extend { "be an extra display" } else { "see your screen" }
            );
            let title = if extend { "Device wants to be an extra display" } else { "Device wants to see your screen" };
            tauri::async_runtime::spawn(async move {
                let _ = crate::desktop::notify(title, &body).await;
            });
        }
        self.emit("vd-changed", Value::Null);
    }
}

/// Called when NEXUS quits: the service stops with it, so no port stays open without
/// the Hub there to approve devices.
pub fn stop_blocking() {
    use std::io::{BufRead, Write};
    let Ok(mut s) = std::os::unix::net::UnixStream::connect(proto::socket_path()) else { return };
    let _ = s.set_read_timeout(Some(Duration::from_millis(800)));
    let _ = s.write_all(b"{\"id\":1,\"cmd\":\"shutdown\"}\n");
    let mut line = String::new();
    let _ = std::io::BufReader::new(s).read_line(&mut line);
}

pub mod commands {
    use super::*;
    use tauri::State;
    type R<T> = Result<T, String>;

    const QUICK: Duration = Duration::from_secs(5);

    /// `{enabled, running, error, status}`; `status` is the service's [`proto::Status`].
    #[tauri::command]
    pub async fn vd_status(svc: State<'_, VdSvc>) -> R<Value> {
        let enabled = svc.settings().vd.enabled;
        if !enabled {
            return Ok(json!({ "enabled": false, "running": false, "error": null, "status": null }));
        }
        match call("status", Value::Null, QUICK).await {
            Ok(st) => Ok(json!({ "enabled": true, "running": true, "error": svc.last_error(), "status": st })),
            Err(e) => Ok(json!({ "enabled": true, "running": false, "error": svc.last_error().unwrap_or(e), "status": null })),
        }
    }

    #[tauri::command]
    pub async fn vd_platform() -> R<Value> {
        call("platform", Value::Null, Duration::from_secs(20)).await
    }

    #[tauri::command]
    pub async fn vd_displays() -> R<Value> {
        call("displays", Value::Null, Duration::from_secs(10)).await
    }

    #[tauri::command]
    pub async fn vd_pair_start() -> R<Value> {
        call("pair_start", Value::Null, QUICK).await
    }

    #[tauri::command]
    pub async fn vd_pair_cancel() -> R<()> {
        call("pair_cancel", Value::Null, QUICK).await.map(|_| ())
    }

    #[tauri::command]
    pub async fn vd_pair_decide(id: String, accept: bool) -> R<()> {
        call("pair_decide", json!({ "id": id, "accept": accept }), QUICK).await.map(|_| ())
    }

    #[tauri::command]
    pub async fn vd_device_rename(id: String, name: String) -> R<()> {
        call("device_rename", json!({ "id": id, "name": name }), QUICK).await.map(|_| ())
    }

    #[tauri::command]
    pub async fn vd_device_revoke(id: String) -> R<()> {
        call("device_revoke", json!({ "id": id }), QUICK).await.map(|_| ())
    }

    #[tauri::command]
    pub async fn vd_device_disconnect(id: String) -> R<u64> {
        call("device_disconnect", json!({ "id": id }), QUICK).await.map(|v| v.as_u64().unwrap_or(0))
    }

    /// `decision`: "once" | "always" | "decline".
    #[tauri::command]
    pub async fn vd_view_decide(id: String, decision: String) -> R<()> {
        call("view_decide", json!({ "id": id, "decision": decision }), QUICK).await.map(|_| ())
    }

    #[tauri::command]
    pub async fn vd_device_allow_view(id: String, allow: bool) -> R<()> {
        call("device_allow_view", json!({ "id": id, "allow": allow }), QUICK).await.map(|_| ())
    }

    #[tauri::command]
    pub async fn vd_device_allow_input(id: String, allow: bool) -> R<()> {
        call("device_allow_input", json!({ "id": id, "allow": allow }), QUICK).await.map(|_| ())
    }

    /// Ends remote control and forgets that it was allowed in the system dialog.
    #[tauri::command]
    pub async fn vd_input_forget() -> R<()> {
        call("input_forget", Value::Null, QUICK).await.map(|_| ())
    }

    /// Stops one device's view (`conn`), or all screen sharing.
    #[tauri::command]
    pub async fn vd_mirror_stop(conn: Option<u64>) -> R<()> {
        call("mirror_stop", json!({ "conn": conn }), QUICK).await.map(|_| ())
    }

    /// Quality of one session (`session`), or of the shared mirror.
    #[tauri::command]
    pub async fn vd_mirror_quality(quality: Value, session: Option<u64>) -> R<()> {
        call("mirror_quality", json!({ "quality": quality, "session": session }), QUICK).await.map(|_| ())
    }

    #[tauri::command]
    pub async fn vd_mirror_forget_source(virtual_screen: Option<bool>) -> R<()> {
        call("mirror_forget_source", json!({ "virtual": virtual_screen.unwrap_or(false) }), QUICK).await.map(|_| ())
    }

    #[tauri::command]
    pub async fn vd_session_stop(id: u64) -> R<()> {
        call("session_stop", json!({ "id": id }), QUICK).await.map(|_| ())
    }

    /// Where a device's extra display goes (`placement`: {side, relative_to, scale}).
    #[tauri::command]
    pub async fn vd_device_placement(id: String, placement: Value) -> R<()> {
        call("device_placement", json!({ "id": id, "placement": placement }), Duration::from_secs(15)).await.map(|_| ())
    }

    #[tauri::command]
    pub async fn vd_display_place(output: String, placement: Value) -> R<()> {
        call("display_place", json!({ "output": output, "placement": placement }), Duration::from_secs(15)).await.map(|_| ())
    }

    /// Saves a layout; without `entries`, what runs now.
    #[tauri::command]
    pub async fn vd_layout_save(name: String, entries: Option<Value>) -> R<Value> {
        call("layout_save", json!({ "name": name, "entries": entries }), QUICK).await
    }

    #[tauri::command]
    pub async fn vd_layout_apply(id: String) -> R<u64> {
        call("layout_apply", json!({ "id": id }), Duration::from_secs(20)).await.map(|v| v.as_u64().unwrap_or(0))
    }

    #[tauri::command]
    pub async fn vd_layout_stop() -> R<()> {
        call("layout_stop", Value::Null, Duration::from_secs(20)).await.map(|_| ())
    }

    #[tauri::command]
    pub async fn vd_layout_delete(id: String) -> R<()> {
        call("layout_delete", json!({ "id": id }), QUICK).await.map(|_| ())
    }

    #[tauri::command]
    pub async fn vd_layout_rename(id: String, name: String) -> R<()> {
        call("layout_rename", json!({ "id": id, "name": name }), QUICK).await.map(|_| ())
    }

    #[tauri::command]
    pub async fn vd_encoders(fresh: bool) -> R<Value> {
        call("encoders", json!({ "fresh": fresh }), Duration::from_secs(60)).await
    }

    /// Stops the service and starts it again with the current settings.
    #[tauri::command]
    pub async fn vd_restart(svc: State<'_, VdSvc>) -> R<()> {
        let _ = call("shutdown", Value::Null, Duration::from_secs(2)).await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        svc.inner().apply().await;
        match svc.last_error() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}
