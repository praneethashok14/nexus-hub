//! Apple AirDrop through OpenDrop + OWL.
//!
//! AirDrop only works over Apple Wireless Direct Link (AWDL). On Linux that needs OWL
//! (https://github.com/seemoo-lab/owl), which runs as root and needs a Wi-Fi card with
//! active monitor mode and frame injection, and creates the `awdl0` interface. The
//! AirDrop protocol itself (mDNS `_airdrop._tcp`, TLS, /Discover, /Ask, /Upload) comes
//! from OpenDrop (maintained fork https://github.com/Joss943/opendrop, 0.16+).
//! Both are GPL-3.0 and installed by the user; NEXUS starts
//! `nexus-airdrop-bridge.py` (GPL-3.0-or-later) and talks to it over stdin/stdout.
//!
//! NEXUS only runs this on an AWDL interface, so a transfer over normal Wi-Fi is never
//! shown as AirDrop. Known limits (shown in the app): no Bluetooth LE wake-up of Apple
//! devices, no "Contacts Only" (needs Apple-signed certificates), no cancelling a single
//! AirDrop transfer (the helper restarts), no byte progress when receiving.

use super::files::{self};
use super::{now_ms, AdPeer, Device, DropSvc, IncomingRequest, RequestFile, Transfer, TransferFile};
use crate::settings::Settings;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

#[derive(Serialize, Clone, Debug)]
pub struct CheckItem {
    pub id: String,
    pub label: String,
    /// Some(true) ok, Some(false) missing, None for information.
    pub ok: Option<bool>,
    pub detail: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Check {
    pub ready: bool,
    pub summary: String,
    pub items: Vec<CheckItem>,
    pub interface: String,
}

struct Bridge {
    stdin: tokio::process::ChildStdin,
    _child: tokio::process::Child,
    key: String,
}

#[derive(Default)]
pub struct AirDrop {
    bridge: tokio::sync::Mutex<Option<Bridge>>,
    gen: AtomicU64,
    /// OpenDrop job id → transfer id, and our ref → transfer id.
    jobs: Mutex<HashMap<String, String>>,
    /// Job events that arrived before we learned which transfer they belong to.
    orphans: Mutex<HashMap<String, Vec<Value>>>,
    /// The receive transfer in progress (AirDrop receives one at a time).
    incoming: Mutex<Option<String>>,
    staging: Mutex<Option<PathBuf>>,
    stderr: Mutex<Vec<String>>,
}

fn item(id: &str, label: &str, ok: Option<bool>, detail: impl Into<String>) -> CheckItem {
    CheckItem { id: id.into(), label: label.into(), ok, detail: detail.into() }
}

fn bridge_script() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("NEXUS_AIRDROP_BRIDGE") {
        return Some(PathBuf::from(p)).filter(|p| p.is_file());
    }
    ["/usr/share/nexus/drop/nexus-airdrop-bridge.py", "/usr/local/share/nexus/drop/nexus-airdrop-bridge.py"]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

fn find_in_path(bin: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(h) = dirs::home_dir() {
        dirs.push(h.join(".local/bin"));
    }
    dirs.into_iter().map(|d| d.join(bin)).find(|p| p.is_file())
}

/// The Python that has OpenDrop: the interpreter in the `opendrop` script's shebang
/// (pipx and venv installs), else `python3`.
fn opendrop_python(setting: &str) -> (Option<PathBuf>, PathBuf) {
    if !setting.trim().is_empty() {
        return (None, PathBuf::from(setting.trim()));
    }
    let exe = find_in_path("opendrop");
    if let Some(exe) = &exe {
        if let Ok(text) = std::fs::read_to_string(exe) {
            if let Some(line) = text.lines().next().and_then(|l| l.strip_prefix("#!")) {
                let mut parts = line.split_whitespace();
                let first = parts.next().unwrap_or("");
                let py = if first.ends_with("/env") { parts.next().unwrap_or("python3").to_string() } else { first.to_string() };
                if py.contains("python") {
                    return (Some(exe.clone()), PathBuf::from(py));
                }
            }
        }
    }
    (exe, PathBuf::from("python3"))
}

fn run(cmd: &Path, args: &[&str], timeout: Duration) -> Option<(bool, String)> {
    let mut child = std::process::Command::new(cmd)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .ok()?;
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() > timeout => {
                let _ = child.kill();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => return None,
        }
    }
    let out = child.wait_with_output().ok()?;
    let mut text = String::from_utf8_lossy(&out.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Some((out.status.success(), text))
}

/// What this computer can do for AirDrop, step by step.
pub async fn check(s: &Settings) -> Check {
    let iface = if s.drop.airdrop.interface.trim().is_empty() { "awdl0".to_string() } else { s.drop.airdrop.interface.trim().to_string() };
    let python_setting = s.drop.airdrop.python.clone();
    let iface2 = iface.clone();
    tokio::task::spawn_blocking(move || check_blocking(&iface2, &python_setting)).await.unwrap_or_else(|_| Check {
        ready: false,
        summary: "Couldn't check AirDrop support".into(),
        items: vec![],
        interface: iface,
    })
}

fn check_blocking(iface: &str, python_setting: &str) -> Check {
    let mut items = Vec::new();

    // 1. Wi-Fi hardware
    let mut cards = Vec::new();
    if let Ok(rd) = std::fs::read_dir("/sys/class/net") {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if e.path().join("wireless").exists() || e.path().join("phy80211").exists() {
                let driver = std::fs::read_link(e.path().join("device/driver"))
                    .ok()
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
                    .unwrap_or_else(|| "unknown driver".into());
                if name != iface {
                    cards.push(format!("{name} ({driver})"));
                }
            }
        }
    }
    items.push(item(
        "wifi",
        "Wi-Fi card",
        Some(!cards.is_empty()),
        if cards.is_empty() { "No Wi-Fi card found. AirDrop needs Wi-Fi.".to_string() } else { cards.join(", ") },
    ));

    // 2. Monitor mode (OWL needs active monitor mode with frame injection)
    let monitor = find_in_path("iw").and_then(|iw| run(&iw, &["list"], Duration::from_secs(5))).map(|(_, out)| {
        let mut in_modes = false;
        let mut found = false;
        for l in out.lines() {
            let t = l.trim();
            if t.starts_with("Supported interface modes") {
                in_modes = true;
                continue;
            }
            if in_modes {
                if let Some(m) = t.strip_prefix("* ") {
                    if m.trim() == "monitor" {
                        found = true;
                    }
                } else {
                    in_modes = false;
                }
            }
        }
        found
    });
    items.push(match monitor {
        Some(true) => item("monitor", "Monitor mode", Some(true), "The card reports monitor mode. OWL also needs frame injection with ACKs (\"active monitor\"); many laptop cards (most Intel) don't do that well. The Atheros AR9280 is the known-good chip."),
        Some(false) => item("monitor", "Monitor mode", Some(false), "The Wi-Fi card doesn't support monitor mode, so it can't run AWDL. A USB adapter with an Atheros AR9271/AR9280 chip can."),
        None => item("monitor", "Monitor mode", None, "Couldn't check (install the `iw` package to see what the card supports)."),
    });

    // 3. OWL
    let owl = find_in_path("owl");
    items.push(item(
        "owl",
        "OWL (AWDL for Linux)",
        Some(owl.is_some()),
        match &owl {
            Some(p) => format!("Installed: {}", p.display()),
            None => "Not installed. Build it from github.com/seemoo-lab/owl (GPL-3.0).".into(),
        },
    ));

    // 4. awdl0 (OWL running)
    let up = Path::new("/sys/class/net").join(iface).exists();
    items.push(item(
        "awdl",
        &format!("AWDL interface ({iface})"),
        Some(up),
        if up {
            "OWL is running.".to_string()
        } else {
            format!("Not present. Start OWL as root, e.g. `sudo owl -i <wifi-interface> -D`. OWL takes over that Wi-Fi card while it runs (use a second USB Wi-Fi adapter to stay online).")
        },
    ));

    // 5. OpenDrop
    let (exe, python) = opendrop_python(python_setting);
    let probe = run(&python, &["-c", "import opendrop, opendrop.engine; print(opendrop.__version__)"], Duration::from_secs(15));
    let od_ok = matches!(&probe, Some((true, _)));
    items.push(item(
        "opendrop",
        "OpenDrop 0.16+",
        Some(od_ok),
        match &probe {
            Some((true, v)) => format!("Version {} ({})", v.trim(), python.display()),
            _ if exe.is_some() => "An older OpenDrop is installed. NEXUS needs the maintained fork 0.16+: `pipx install git+https://github.com/Joss943/opendrop.git`".into(),
            _ => "Not installed: `pipx install git+https://github.com/Joss943/opendrop.git` (GPL-3.0)".into(),
        },
    ));

    // 6. Bridge script (installed with NEXUS)
    let script = bridge_script();
    items.push(item(
        "bridge",
        "NEXUS AirDrop helper",
        Some(script.is_some()),
        script.map(|p| p.display().to_string()).unwrap_or_else(|| "nexus-airdrop-bridge.py is missing; reinstall nexus-hub.".into()),
    ));

    // Limits that no setup can change
    items.push(item("ble", "Bluetooth wake-up", None, "Not supported. Apple devices only turn AirDrop on after a Bluetooth signal, so keep the iPhone/Mac awake with the Share sheet (or Finder's AirDrop window) open."));
    items.push(item("contacts", "Contacts Only", None, "Not supported (it needs Apple-signed certificates). On the Apple device set AirDrop to \"Everyone for 10 Minutes\"."));

    let needed = ["wifi", "owl", "awdl", "opendrop", "bridge"];
    let ready = items.iter().filter(|i| needed.contains(&i.id.as_str())).all(|i| i.ok == Some(true)) && monitor != Some(false);
    let summary = if ready {
        "Ready: AirDrop over AWDL".to_string()
    } else {
        items
            .iter()
            .find(|i| needed.contains(&i.id.as_str()) && i.ok == Some(false) || (i.id == "monitor" && i.ok == Some(false)))
            .map(|i| format!("{}: {}", i.label, i.detail))
            .unwrap_or_else(|| "Not available".into())
    };
    Check { ready, summary, items, interface: iface.to_string() }
}

fn run_key(s: &Settings) -> String {
    format!("{}|{}|{}|{}", super::device_name(s), s.drop.receive, s.drop.airdrop.interface, s.drop.airdrop.python)
}

/// This AirDrop goes through OWL and OpenDrop on Linux. A Mac has the real AirDrop in
/// Finder's Share menu, and OWL can't share the Wi-Fi card with it, so it stays off there.
const SUPPORTED: bool = cfg!(target_os = "linux");

/// Start, restart or stop the helper to match the settings.
pub async fn apply(svc: &DropSvc, s: &Settings) {
    if !s.drop.enabled || !s.drop.airdrop.enabled || !SUPPORTED {
        stop(svc, "cancelled", None).await;
        svc.set_status("airdrop", "off", "");
        return;
    }
    let key = run_key(s);
    {
        let g = svc.ad.bridge.lock().await;
        if g.as_ref().is_some_and(|b| b.key == key) {
            return;
        }
    }
    stop(svc, "cancelled", None).await;
    let c = check(s).await;
    if !c.ready {
        svc.set_status("airdrop", "unavailable", c.summary);
        return;
    }
    if let Err(e) = start(svc, s, key).await {
        svc.set_status("airdrop", "error", e);
    }
}

/// Every 20 s while AirDrop is on but not running: OWL may have started since.
pub async fn housekeeping(svc: &DropSvc) {
    let s = svc.settings();
    if !s.drop.enabled || !s.drop.airdrop.enabled || !SUPPORTED {
        return;
    }
    if svc.ad.bridge.lock().await.is_none() {
        apply(svc, &s).await;
    }
}

pub async fn refresh(svc: &DropSvc) {
    let s = svc.settings();
    if s.drop.enabled && s.drop.airdrop.enabled && SUPPORTED {
        if svc.ad.bridge.lock().await.is_none() {
            apply(svc, &s).await;
        } else {
            let _ = write(svc, serde_json::json!({ "cmd": "start_discovery" })).await;
        }
    }
}

async fn start(svc: &DropSvc, s: &Settings, key: String) -> Result<(), String> {
    let script = bridge_script().ok_or("The AirDrop helper is missing")?;
    let (_, python) = opendrop_python(&s.drop.airdrop.python);
    let staging = files::staging_dir(&format!("airdrop-{}", uuid::Uuid::new_v4())).map_err(|e| e.to_string())?;
    let config_dir = files::staging_root().join("airdrop-config");
    let _ = std::fs::create_dir_all(&config_dir);
    let iface = if s.drop.airdrop.interface.trim().is_empty() { "awdl0".to_string() } else { s.drop.airdrop.interface.trim().to_string() };
    let mut child = tokio::process::Command::new(&python)
        .arg(&script)
        .arg("--interface")
        .arg(&iface)
        .arg("--name")
        .arg(super::device_name(s))
        .arg("--receive-dir")
        .arg(&staging)
        .arg("--config-dir")
        .arg(&config_dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Couldn't start the AirDrop helper: {e}"))?;
    let stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let stderr = child.stderr.take();
    let gen = svc.ad.gen.fetch_add(1, Ordering::SeqCst) + 1;
    *svc.ad.staging.lock().unwrap() = Some(staging);
    svc.ad.stderr.lock().unwrap().clear();
    *svc.ad.bridge.lock().await = Some(Bridge { stdin, _child: child, key });
    svc.set_status("airdrop", "starting", "Starting AirDrop…");

    if let Some(err) = stderr {
        let svc2 = svc.clone();
        tauri::async_runtime::spawn(async move {
            let mut lines = tokio::io::BufReader::new(err).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                log::debug!("airdrop helper: {l}");
                let mut g = svc2.ad.stderr.lock().unwrap();
                g.push(l);
                let n = g.len();
                if n > 30 {
                    g.drain(..n - 30);
                }
            }
        });
    }
    let svc2 = svc.clone();
    tauri::async_runtime::spawn(async move {
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
            if svc2.ad.gen.load(Ordering::SeqCst) != gen {
                break;
            }
            on_event(&svc2, v["event"].as_str().unwrap_or(""), &v["data"]).await;
        }
        // The helper ended.
        if svc2.ad.gen.load(Ordering::SeqCst) == gen {
            let tail = svc2.ad.stderr.lock().unwrap().iter().rev().find(|l| !l.trim().is_empty()).cloned().unwrap_or_default();
            *svc2.ad.bridge.lock().await = None;
            fail_all(&svc2, "failed", Some("The AirDrop helper stopped".into()));
            svc2.clear_ad_peers();
            let st = svc2.status("airdrop");
            if st.state != "error" {
                svc2.set_status("airdrop", "error", if tail.is_empty() { "The AirDrop helper stopped".to_string() } else { format!("The AirDrop helper stopped: {tail}") });
            }
        }
    });
    Ok(())
}

async fn stop(svc: &DropSvc, state: &str, error: Option<String>) {
    svc.ad.gen.fetch_add(1, Ordering::SeqCst);
    let b = svc.ad.bridge.lock().await.take();
    if let Some(mut b) = b {
        let _ = b.stdin.write_all(b"{\"cmd\":\"quit\"}\n").await;
        let _ = b.stdin.flush().await;
        // kill_on_drop ends it if it doesn't quit in time.
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    fail_all(svc, state, error);
    svc.clear_ad_peers();
    if let Some(st) = svc.ad.staging.lock().unwrap().take() {
        let _ = std::fs::remove_dir_all(st);
    }
    let reqs: Vec<String> = svc.snapshot().requests.into_iter().filter(|r| r.protocol == "airdrop").map(|r| r.id).collect();
    for r in reqs {
        svc.close_request(&r);
    }
}

fn fail_all(svc: &DropSvc, state: &str, error: Option<String>) {
    for t in svc.transfers_where(|t| t.protocol == "airdrop" && !t.finished_state()) {
        svc.finish(&t.id, state, error.clone());
    }
    svc.ad.jobs.lock().unwrap().clear();
    svc.ad.orphans.lock().unwrap().clear();
    *svc.ad.incoming.lock().unwrap() = None;
}

async fn write(svc: &DropSvc, v: Value) -> Result<(), String> {
    let mut g = svc.ad.bridge.lock().await;
    let b = g.as_mut().ok_or("AirDrop isn't running")?;
    let mut line = v.to_string();
    line.push('\n');
    b.stdin.write_all(line.as_bytes()).await.map_err(|e| e.to_string())?;
    b.stdin.flush().await.map_err(|e| e.to_string())
}

fn str_of(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

async fn on_event(svc: &DropSvc, event: &str, d: &Value) {
    match event {
        "ready" => {
            let s = svc.settings();
            let _ = write(svc, serde_json::json!({ "cmd": "start_discovery" })).await;
            if s.drop.receive {
                let _ = write(svc, serde_json::json!({ "cmd": "start_receiving" })).await;
            }
            svc.set_status(
                "airdrop",
                "ready",
                if s.drop.receive { "AirDrop over AWDL. Apple devices see this computer when their AirDrop is set to Everyone." } else { "AirDrop over AWDL (receiving is off)" },
            );
        }
        "fatal" => svc.set_status("airdrop", "error", str_of(d, "message")),
        "peer" => {
            let id = str_of(d, "id");
            if id.is_empty() {
                return;
            }
            svc.upsert_ad_peer(AdPeer {
                name: Some(str_of(d, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| "Apple device".into()),
                address: str_of(d, "address"),
                port: d["port"].as_u64().unwrap_or(8771) as u16,
                last_seen: now_ms(),
                id,
            });
        }
        "peer_removed" => svc.remove_ad_peer(&str_of(d, "id")),
        "request" => {
            let s = svc.settings();
            let dest = files::receive_dir(&s.drop.receive_dir);
            let names: Vec<String> = d["files"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            let urls: Vec<String> = d["urls"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            let sender = Some(str_of(d, "sender")).filter(|n| !n.is_empty()).unwrap_or_else(|| "An Apple device".into());
            let preview = d["preview"].as_str().filter(|p| p.starts_with("data:image/jpeg;base64,")).map(String::from);
            svc.push_request(IncomingRequest {
                id: str_of(d, "id"),
                protocol: "airdrop".into(),
                sender_kind: super::ad_kind(&sender),
                sender: sender.chars().take(64).collect(),
                sender_model: Some(str_of(d, "model")).filter(|m| !m.is_empty()),
                address: str_of(d, "address"),
                fingerprint: None,
                files: names.iter().map(|n| RequestFile { name: n.chars().take(255).collect(), size: 0, mime: files::mime_for(n).into() }).collect(),
                total: 0,
                message: None,
                urls,
                preview,
                dest: dest.to_string_lossy().into(),
                free_space: super::free_space(&dest),
                received_at: now_ms(),
                // OpenDrop declines after 60 s.
                expires_at: now_ms() + 60_000,
            });
        }
        "request_closed" => {
            let id = str_of(d, "id");
            let req = svc.request(&id);
            svc.close_request(&id);
            let Some(req) = req else { return };
            let accepted = d["accepted"].as_bool().unwrap_or(false);
            let files: Vec<TransferFile> = req.files.iter().map(|f| TransferFile { name: f.name.clone(), size: 0, done: 0, state: "queued".into(), path: None, error: None }).collect();
            let mut t = Transfer::new("receive", "airdrop", &req.sender, &req.sender_kind, files);
            t.measurable = false;
            if !req.urls.is_empty() {
                t.message = Some(req.urls.join("\n"));
            }
            if !accepted {
                let tid = svc.add_transfer(t);
                svc.finish(&tid, "declined", None);
                return;
            }
            t.state = "waiting".into();
            t.location = Some(req.dest.clone());
            let link_only = !req.urls.is_empty() && req.files.is_empty();
            let tid = svc.add_transfer(t);
            if link_only {
                svc.finish(&tid, "done", None);
            } else {
                *svc.ad.incoming.lock().unwrap() = Some(tid);
            }
        }
        "incoming" => {
            if let Some(tid) = svc.ad.incoming.lock().unwrap().clone() {
                svc.update(&tid, |t| t.state = "transferring".into());
            }
        }
        "incoming_failed" => {
            if let Some(tid) = svc.ad.incoming.lock().unwrap().take() {
                svc.finish(&tid, "failed", Some(str_of(d, "error")));
            }
        }
        "received" => {
            let paths: Vec<String> = d["paths"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            let size = d["size"].as_u64().unwrap_or(0);
            let tid = svc.ad.incoming.lock().unwrap().take();
            let staging = svc.ad.staging.lock().unwrap().clone();
            let dest = files::receive_dir(&svc.settings().drop.receive_dir);
            let placed = tokio::task::spawn_blocking(move || move_received(&paths, staging.as_deref(), &dest)).await.unwrap_or_default();
            if let Some(tid) = tid {
                let n = placed.len();
                svc.update(&tid, |t| {
                    t.files = placed
                        .iter()
                        .map(|(name, r)| TransferFile {
                            name: name.clone(),
                            size: 0,
                            done: 0,
                            state: if r.is_ok() { "done".into() } else { "failed".into() },
                            path: r.as_ref().ok().cloned(),
                            error: r.as_ref().err().cloned(),
                        })
                        .collect();
                    t.total = size;
                    t.done = size;
                });
                let failed = placed.iter().filter(|(_, r)| r.is_err()).count();
                if n > 0 && failed == n {
                    svc.finish(&tid, "failed", placed[0].1.clone().err());
                } else {
                    svc.finish(&tid, "done", if failed > 0 { Some(format!("{failed} of {n} items couldn't be saved")) } else { None });
                }
            }
        }
        "send_started" => {
            let (r, job) = (str_of(d, "ref"), str_of(d, "job"));
            if !r.is_empty() && !job.is_empty() {
                svc.ad.jobs.lock().unwrap().insert(job.clone(), r);
                let early = svc.ad.orphans.lock().unwrap().remove(&job).unwrap_or_default();
                for ev in early {
                    Box::pin(on_event(svc, "job", &ev)).await;
                }
            }
        }
        "job" => {
            let job = str_of(d, "id");
            let Some(tid) = svc.ad.jobs.lock().unwrap().get(&job).cloned() else {
                let mut o = svc.ad.orphans.lock().unwrap();
                if o.len() < 100 {
                    o.entry(job).or_default().push(d.clone());
                }
                return;
            };
            let progress = d["progress"].as_f64().unwrap_or(0.0).clamp(0.0, 1.0);
            match d["state"].as_str().unwrap_or("") {
                "asking" => svc.update(&tid, |t| t.state = "waiting".into()),
                "sending" => svc.update(&tid, |t| {
                    t.state = "transferring".into();
                    t.done = (t.total as f64 * progress) as u64;
                }),
                "done" => {
                    svc.update(&tid, |t| t.done = t.total);
                    svc.finish(&tid, "done", None);
                }
                "declined" => svc.finish(&tid, "declined", None),
                "failed" => svc.finish(&tid, "failed", Some(str_of(d, "error"))),
                _ => {}
            }
        }
        "error" => {
            let r = d["ref"].as_str().unwrap_or("").to_string();
            let msg = str_of(d, "message");
            if !r.is_empty() {
                svc.finish(&r, "failed", Some(msg));
            } else if !msg.is_empty() {
                log::warn!("AirDrop: {} {msg}", str_of(d, "component"));
                let st = svc.status("airdrop");
                if st.state == "ready" || st.state == "starting" {
                    svc.set_status("airdrop", "error", msg);
                }
            }
        }
        _ => {}
    }
}

/// Move what OpenDrop extracted (top-level files and folders, all inside staging) to the
/// download folder without replacing anything. Returns (name, Ok(path) | Err(message)).
fn move_received(paths: &[String], staging: Option<&Path>, dest: &Path) -> Vec<(String, Result<String, String>)> {
    let Some(staging) = staging.and_then(|s| s.canonicalize().ok()) else { return vec![] };
    let _ = std::fs::create_dir_all(dest);
    paths
        .iter()
        .map(|p| {
            let path = PathBuf::from(p);
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let r = (|| -> Result<String, String> {
                let meta = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
                let canon = path.canonicalize().map_err(|e| e.to_string())?;
                if !canon.starts_with(&staging) || meta.file_type().is_symlink() {
                    return Err("Refused a file outside the AirDrop staging folder".into());
                }
                let parts = files::sanitize_rel_path(&name)?;
                let clean = parts.last().cloned().unwrap_or_default();
                let placed = if meta.is_dir() { files::place_dir(&canon, dest, &clean) } else { files::place_file(&canon, dest, &clean) };
                placed.map(|p| p.to_string_lossy().to_string()).map_err(|e| e.to_string())
            })();
            (name, r)
        })
        .collect()
}

pub async fn send(svc: &DropSvc, peer_id: &str, device: &Device, paths: Vec<String>) -> Result<String, String> {
    if svc.ad.bridge.lock().await.is_none() {
        return Err("AirDrop isn't running.".into());
    }
    let peer = svc.ad_peer(peer_id).ok_or("That device isn't nearby any more.")?;
    let p2 = paths.clone();
    let items = tokio::task::spawn_blocking(move || files::collect(&p2)).await.map_err(|e| e.to_string())??;
    let tfiles = items.iter().map(|o| TransferFile { name: o.name.clone(), size: o.size, done: 0, state: "queued".into(), path: None, error: None }).collect();
    let mut t = Transfer::new("send", "airdrop", &peer.name, &device.kind, tfiles);
    t.state = "waiting".into();
    let tid = svc.add_transfer(t);
    if let Err(e) = write(svc, serde_json::json!({ "cmd": "send", "peer": peer_id, "paths": paths, "ref": tid })).await {
        svc.finish(&tid, "failed", Some(e));
    }
    Ok(tid)
}

pub async fn decide(svc: &DropSvc, id: &str, accept: bool) -> Result<(), String> {
    write(svc, serde_json::json!({ "cmd": "decide", "id": id, "accept": accept })).await
}

/// OpenDrop can't stop one transfer, so cancelling restarts the AirDrop helper (any
/// other AirDrop transfer stops too; the UI says so).
pub async fn cancel(svc: &DropSvc, id: &str) -> Result<(), String> {
    svc.cancel(id);
    stop(svc, "cancelled", None).await;
    let s = svc.settings();
    apply(svc, &s).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The helper protocol end to end, with a stand-in `opendrop` package:
    /// `FAKE_OPENDROP=/path/with/opendrop-stub cargo test airdrop_bridge -- --ignored`
    #[test]
    #[ignore]
    fn airdrop_bridge_flow() {
        let Ok(stub) = std::env::var("FAKE_OPENDROP") else { return };
        let tmp = std::env::temp_dir().join(format!("nexus-adflow-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        std::env::set_var("XDG_CACHE_HOME", tmp.join("cache"));
        std::env::set_var("NEXUS_AIRDROP_BRIDGE", concat!(env!("CARGO_MANIFEST_DIR"), "/../data/drop/nexus-airdrop-bridge.py"));
        std::env::set_var("PYTHONPATH", &stub);
        let db = crate::db::Db::open(tmp.join("n.db")).unwrap();
        let mut s = Settings::default();
        s.drop.localsend.enabled = false;
        s.drop.receive_dir = tmp.join("recv").to_string_lossy().into();
        s.drop.show_on_request = false;
        s.drop.airdrop.python = "python3".into();
        let s = s.save(&db).unwrap();
        std::fs::create_dir_all(tmp.join("recv")).unwrap();
        std::fs::write(tmp.join("recv/IMG_1.jpg"), "old").unwrap();
        let svc = tauri::async_runtime::block_on(async { super::super::DropService::start_with(None, db.clone()) });
        tauri::async_runtime::block_on(start(&svc, &s, "k".into())).unwrap();
        let wait = |f: &dyn Fn() -> bool| (0..100).any(|_| { std::thread::sleep(Duration::from_millis(50)); f() });
        assert!(wait(&|| svc.status("airdrop").state == "ready"));
        assert!(wait(&|| !svc.snapshot().requests.is_empty()));
        let r = svc.snapshot().requests[0].clone();
        assert_eq!((r.protocol.as_str(), r.sender_kind.as_str()), ("airdrop", "phone"));
        tauri::async_runtime::block_on(decide(&svc, &r.id, true)).unwrap();
        assert!(wait(&|| svc.snapshot().transfers.iter().any(|t| t.direction == "receive" && t.state == "done")));
        assert_eq!(std::fs::read_to_string(tmp.join("recv/IMG_1 (1).jpg")).unwrap(), "jpg");
        assert_eq!(std::fs::read_to_string(tmp.join("recv/IMG_1.jpg")).unwrap(), "old");
        let dev = svc.snapshot().devices.into_iter().find(|d| d.preferred == "airdrop").unwrap();
        let tid = tauri::async_runtime::block_on(send(&svc, "abc", &dev, vec!["/etc/hostname".into()])).unwrap();
        assert!(wait(&|| svc.transfer(&tid).is_some_and(|t| t.state == "done")), "{:?}", svc.transfer(&tid));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn received_files_stay_inside_staging() {
        let root = std::env::temp_dir().join(format!("nexus-ad-{}", uuid::Uuid::new_v4()));
        let staging = root.join("staging");
        let dest = root.join("dest");
        std::fs::create_dir_all(staging.join("Album")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(staging.join("a.jpg"), "1").unwrap();
        std::fs::write(staging.join("Album/b.jpg"), "2").unwrap();
        std::fs::write(dest.join("a.jpg"), "old").unwrap();
        std::fs::write(root.join("outside.txt"), "x").unwrap();
        let out = move_received(
            &[staging.join("a.jpg").to_string_lossy().into(), staging.join("Album").to_string_lossy().into(), root.join("outside.txt").to_string_lossy().into()],
            Some(&staging),
            &dest,
        );
        assert!(out[0].1.as_ref().unwrap().ends_with("a (1).jpg"));
        assert!(out[1].1.as_ref().unwrap().ends_with("Album"));
        assert!(out[2].1.is_err());
        assert_eq!(std::fs::read_to_string(dest.join("a.jpg")).unwrap(), "old");
        assert!(root.join("outside.txt").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
