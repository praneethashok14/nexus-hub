//! NEXUS Drop: send and receive files with nearby devices.
//!
//! Two protocol backends behind one interface:
//! - `localsend`: the LocalSend protocol v2.2 (HTTPS with mutual TLS, UDP multicast
//!   discovery), implemented natively. Works with the LocalSend apps on Android, iOS,
//!   Windows, macOS and Linux over the normal network.
//! - `airdrop`: Apple AirDrop through OpenDrop + OWL (both GPL-3.0, installed by the
//!   user). Only ever runs over AWDL (`awdl0`); NEXUS never calls a Wi-Fi transfer
//!   "AirDrop".
//!
//! This file holds what both share: the device list, incoming requests (nothing is
//! ever accepted without the user), transfers with progress, and history.

pub mod airdrop;
pub mod files;
pub mod localsend;

use crate::db::Db;
use crate::settings::Settings;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::oneshot;

/// How long an incoming request waits for Accept/Decline before it is declined.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// One way to reach a device.
#[derive(Serialize, Clone, Debug)]
pub struct Route {
    /// "localsend" | "airdrop"
    pub protocol: String,
    /// Backend's own id (LocalSend fingerprint, OpenDrop peer id).
    pub id: String,
    pub address: String,
    pub port: u16,
    pub last_seen: i64,
    /// e.g. "HTTPS", "HTTP (unencrypted)", "AWDL"
    pub detail: String,
}

/// A device in the unified list. Routes from both backends are merged when the
/// device's name matches.
#[derive(Serialize, Clone, Debug)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// "phone" | "tablet" | "laptop" | "desktop" | "web" | "server" | "headless" | "apple" | "unknown"
    pub kind: String,
    pub model: Option<String>,
    pub routes: Vec<Route>,
    /// The protocol NEXUS will use: LocalSend when it can, AirDrop otherwise.
    pub preferred: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct RequestFile {
    pub name: String,
    pub size: u64,
    pub mime: String,
}

/// Someone wants to send us something. Waits for the user.
#[derive(Serialize, Clone, Debug)]
pub struct IncomingRequest {
    pub id: String,
    pub protocol: String,
    pub sender: String,
    pub sender_kind: String,
    pub sender_model: Option<String>,
    pub address: String,
    /// LocalSend fingerprint shortened, for "is this really them?"
    pub fingerprint: Option<String>,
    pub files: Vec<RequestFile>,
    pub total: u64,
    /// A LocalSend text message (nothing is written to disk for it).
    pub message: Option<String>,
    /// Links (AirDrop can send URLs).
    pub urls: Vec<String>,
    pub preview: Option<String>,
    pub dest: String,
    pub free_space: Option<u64>,
    pub received_at: i64,
    pub expires_at: i64,
}

#[derive(Serialize, Clone, Debug)]
pub struct TransferFile {
    pub name: String,
    pub size: u64,
    pub done: u64,
    /// "queued" | "sending" | "done" | "skipped" | "failed"
    pub state: String,
    pub path: Option<String>,
    pub error: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Transfer {
    pub id: String,
    /// "send" | "receive"
    pub direction: String,
    pub protocol: String,
    pub peer: String,
    pub peer_kind: String,
    pub files: Vec<TransferFile>,
    pub total: u64,
    pub done: u64,
    /// "preparing" | "waiting" (for the other side to accept) | "pin" | "transferring"
    /// | "done" | "declined" | "failed" | "cancelled"
    pub state: String,
    pub error: Option<String>,
    pub started: i64,
    pub finished: Option<i64>,
    /// bytes per second, smoothed
    pub speed: f64,
    /// false when the backend can't report byte progress (AirDrop receive)
    pub measurable: bool,
    /// Where received files went.
    pub location: Option<String>,
    pub message: Option<String>,
    #[serde(skip)]
    pub cancel: Arc<AtomicBool>,
    #[serde(skip)]
    pub pin: Option<Arc<Mutex<Option<oneshot::Sender<Option<String>>>>>>,
    #[serde(skip)]
    last_sample: Option<(Instant, u64)>,
}

impl Transfer {
    pub fn new(direction: &str, protocol: &str, peer: &str, peer_kind: &str, files: Vec<TransferFile>) -> Self {
        let total = files.iter().map(|f| f.size).sum();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            direction: direction.into(),
            protocol: protocol.into(),
            peer: peer.into(),
            peer_kind: peer_kind.into(),
            files,
            total,
            done: 0,
            state: "preparing".into(),
            error: None,
            started: now_ms(),
            finished: None,
            speed: 0.0,
            measurable: true,
            location: None,
            message: None,
            cancel: Arc::new(AtomicBool::new(false)),
            pin: None,
            last_sample: None,
        }
    }
    pub fn finished_state(&self) -> bool {
        matches!(self.state.as_str(), "done" | "declined" | "failed" | "cancelled")
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct HistoryEntry {
    pub id: String,
    pub direction: String,
    pub protocol: String,
    pub peer: String,
    pub peer_kind: String,
    pub items: Vec<String>,
    pub count: i64,
    pub bytes: i64,
    pub status: String,
    pub error: Option<String>,
    pub location: Option<String>,
    pub message: Option<String>,
    pub started: i64,
    pub finished: i64,
}

/// Status of one backend, for the UI.
#[derive(Serialize, Clone, Debug, Default)]
pub struct BackendStatus {
    /// "off" | "starting" | "ready" | "unavailable" | "error"
    pub state: String,
    pub message: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Snapshot {
    pub name: String,
    pub receiving: bool,
    pub fingerprint: String,
    pub port: u16,
    pub localsend: BackendStatus,
    pub airdrop: BackendStatus,
    pub devices: Vec<Device>,
    pub requests: Vec<IncomingRequest>,
    pub transfers: Vec<Transfer>,
}

#[derive(Clone, Debug)]
pub struct LsPeer {
    pub fingerprint: String,
    pub alias: String,
    pub model: Option<String>,
    pub device_type: Option<String>,
    pub ip: std::net::IpAddr,
    pub port: u16,
    pub https: bool,
    pub last_seen: i64,
}

#[derive(Clone, Debug)]
pub struct AdPeer {
    pub id: String,
    pub name: String,
    pub address: String,
    pub port: u16,
    pub last_seen: i64,
}

#[derive(Default)]
struct Inner {
    ls_peers: HashMap<String, LsPeer>,
    ad_peers: HashMap<String, AdPeer>,
    requests: Vec<IncomingRequest>,
    decisions: HashMap<String, oneshot::Sender<bool>>,
    transfers: Vec<Transfer>,
    localsend: BackendStatus,
    airdrop: BackendStatus,
}

pub struct DropService {
    /// None in tests (no windows).
    pub app: Option<AppHandle>,
    pub db: Db,
    inner: Mutex<Inner>,
    dirty: AtomicBool,
    pub ls: localsend::LocalSend,
    pub ad: airdrop::AirDrop,
    /// Bumped when history changes, so the UI reloads it.
    history_rev: AtomicU64,
}

pub type DropSvc = Arc<DropService>;

impl DropService {
    pub fn start(app: AppHandle, db: Db) -> DropSvc {
        Self::start_with(Some(app), db)
    }

    pub fn start_with(app: Option<AppHandle>, db: Db) -> DropSvc {
        files::clean_stale_staging();
        let svc = Arc::new(DropService {
            app,
            db: db.clone(),
            inner: Mutex::new(Inner::default()),
            dirty: AtomicBool::new(true),
            ls: localsend::LocalSend::new(),
            ad: airdrop::AirDrop::default(),
            history_rev: AtomicU64::new(0),
        });
        let s = svc.clone();
        tauri::async_runtime::spawn(async move {
            s.apply_settings().await;
            s.ticker().await;
        });
        svc
    }

    pub fn settings(&self) -> Settings {
        Settings::load(&self.db)
    }

    /// Start, stop or restart backends after a settings change.
    pub async fn apply_settings(self: &Arc<Self>) {
        let s = self.settings();
        localsend::apply(self, &s).await;
        airdrop::apply(self, &s).await;
        self.mark();
    }

    fn emit<S: Serialize + Clone>(&self, event: &str, payload: S) {
        if let Some(app) = &self.app {
            let _ = app.emit(event, payload);
        }
    }

    pub fn mark(&self) {
        self.dirty.store(true, Ordering::Relaxed);
    }

    /// Emits the state to the windows a few times a second while something changes,
    /// and computes transfer speeds.
    async fn ticker(self: Arc<Self>) {
        let mut n: u64 = 0;
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            n += 1;
            let active = {
                let mut g = self.inner.lock().unwrap();
                let now = Instant::now();
                let mut any = false;
                for t in g.transfers.iter_mut().filter(|t| !t.finished_state()) {
                    any = true;
                    match t.last_sample {
                        Some((at, bytes)) if now.duration_since(at) >= Duration::from_millis(900) => {
                            let inst = (t.done.saturating_sub(bytes)) as f64 / now.duration_since(at).as_secs_f64();
                            t.speed = if t.speed == 0.0 { inst } else { t.speed * 0.5 + inst * 0.5 };
                            t.last_sample = Some((now, t.done));
                        }
                        None => t.last_sample = Some((now, t.done)),
                        _ => {}
                    }
                }
                // Forget devices not heard from in 10 minutes.
                let cutoff = now_ms() - 600_000;
                let before = g.ls_peers.len() + g.ad_peers.len();
                g.ls_peers.retain(|_, p| p.last_seen > cutoff);
                g.ad_peers.retain(|_, p| p.last_seen > cutoff);
                if before != g.ls_peers.len() + g.ad_peers.len() {
                    any = true;
                }
                any
            };
            if active {
                self.mark();
            }
            if n % 4 == 0 {
                localsend::housekeeping(&self).await;
            }
            if n % 80 == 0 {
                airdrop::housekeeping(&self).await;
            }
            if self.dirty.swap(false, Ordering::Relaxed) {
                self.emit("drop-changed", self.snapshot());
            }
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        let s = self.settings();
        let g = self.inner.lock().unwrap();
        let mut transfers: Vec<Transfer> = g.transfers.clone();
        transfers.sort_by_key(|t| std::cmp::Reverse(t.started));
        Snapshot {
            name: device_name(&s),
            receiving: s.drop.enabled && s.drop.receive,
            fingerprint: self.ls.fingerprint(),
            port: self.ls.port(),
            localsend: g.localsend.clone(),
            airdrop: g.airdrop.clone(),
            devices: merge_devices(&g.ls_peers, &g.ad_peers),
            requests: g.requests.clone(),
            transfers,
        }
    }

    pub fn history_rev(&self) -> u64 {
        self.history_rev.load(Ordering::Relaxed)
    }

    // ----- backend status -----

    pub fn set_status(&self, protocol: &str, state: &str, message: impl Into<String>) {
        let mut g = self.inner.lock().unwrap();
        let st = BackendStatus { state: state.into(), message: message.into() };
        if protocol == "localsend" {
            g.localsend = st;
        } else {
            g.airdrop = st;
        }
        drop(g);
        self.mark();
    }

    pub fn status(&self, protocol: &str) -> BackendStatus {
        let g = self.inner.lock().unwrap();
        if protocol == "localsend" { g.localsend.clone() } else { g.airdrop.clone() }
    }

    // ----- devices -----

    pub fn upsert_ls_peer(&self, p: LsPeer) {
        let mut g = self.inner.lock().unwrap();
        g.ls_peers.insert(p.fingerprint.clone(), p);
        drop(g);
        self.mark();
    }

    pub fn ls_peer(&self, fingerprint: &str) -> Option<LsPeer> {
        self.inner.lock().unwrap().ls_peers.get(fingerprint).cloned()
    }

    pub fn upsert_ad_peer(&self, p: AdPeer) {
        self.inner.lock().unwrap().ad_peers.insert(p.id.clone(), p);
        self.mark();
    }

    pub fn remove_ad_peer(&self, id: &str) {
        self.inner.lock().unwrap().ad_peers.remove(id);
        self.mark();
    }

    pub fn clear_ad_peers(&self) {
        self.inner.lock().unwrap().ad_peers.clear();
        self.mark();
    }

    pub fn clear_ls_peers(&self) {
        self.inner.lock().unwrap().ls_peers.clear();
        self.mark();
    }

    pub fn ad_peer(&self, id: &str) -> Option<AdPeer> {
        self.inner.lock().unwrap().ad_peers.get(id).cloned()
    }

    pub fn find_device(&self, id: &str) -> Option<Device> {
        let g = self.inner.lock().unwrap();
        merge_devices(&g.ls_peers, &g.ad_peers).into_iter().find(|d| d.id == id)
    }

    // ----- incoming requests -----

    /// Show a request and wait for the user's answer (false on timeout or shutdown).
    pub async fn ask(&self, req: IncomingRequest) -> bool {
        let (tx, rx) = oneshot::channel();
        let id = req.id.clone();
        let summary = request_summary(&req);
        {
            let mut g = self.inner.lock().unwrap();
            g.decisions.insert(id.clone(), tx);
            g.requests.push(req);
        }
        self.mark();
        self.on_request(&summary);
        let answer = matches!(tokio::time::timeout(REQUEST_TIMEOUT, rx).await, Ok(Ok(true)));
        self.close_request(&id);
        answer
    }

    /// Remove a request (answered, timed out or withdrawn by the sender).
    pub fn close_request(&self, id: &str) {
        let mut g = self.inner.lock().unwrap();
        g.requests.retain(|r| r.id != id);
        g.decisions.remove(id);
        drop(g);
        self.mark();
    }

    /// For backends whose consent is answered elsewhere (AirDrop bridge).
    pub fn push_request(&self, req: IncomingRequest) {
        let summary = request_summary(&req);
        self.inner.lock().unwrap().requests.push(req);
        self.mark();
        self.on_request(&summary);
    }

    pub fn request(&self, id: &str) -> Option<IncomingRequest> {
        self.inner.lock().unwrap().requests.iter().find(|r| r.id == id).cloned()
    }

    pub fn decide(&self, id: &str, accept: bool) -> bool {
        let tx = self.inner.lock().unwrap().decisions.remove(id);
        match tx {
            Some(tx) => {
                let _ = tx.send(accept);
                true
            }
            None => false,
        }
    }

    fn on_request(&self, summary: &str) {
        let s = self.settings();
        if s.drop.show_on_request {
            if let Some(app) = &self.app {
                crate::show_main(app);
                let _ = app.emit_to("main", "cli", serde_json::json!({ "kind": "section", "value": "drop" }));
            }
        }
        self.emit("drop-request", summary);
        if self.app.is_none() {
            return;
        }
        let text = summary.to_string();
        tauri::async_runtime::spawn(async move {
            notify("Incoming file request", &format!("{text}\nOpen NEXUS Drop to accept or decline.")).await;
        });
    }

    // ----- transfers -----

    pub fn add_transfer(&self, t: Transfer) -> String {
        let id = t.id.clone();
        let mut g = self.inner.lock().unwrap();
        g.transfers.push(t);
        // Keep the 30 most recent finished transfers on screen; history has the rest.
        let finished: Vec<String> = {
            let mut f: Vec<&Transfer> = g.transfers.iter().filter(|t| t.finished_state()).collect();
            f.sort_by_key(|t| std::cmp::Reverse(t.finished.unwrap_or(0)));
            f.into_iter().skip(30).map(|t| t.id.clone()).collect()
        };
        g.transfers.retain(|t| !finished.contains(&t.id));
        drop(g);
        self.mark();
        id
    }

    pub fn update<F: FnOnce(&mut Transfer)>(&self, id: &str, f: F) {
        let mut g = self.inner.lock().unwrap();
        if let Some(t) = g.transfers.iter_mut().find(|t| t.id == id) {
            f(t);
        }
        drop(g);
        self.mark();
    }

    /// Progress without marking dirty on every chunk (the ticker sends it).
    pub fn add_progress(&self, id: &str, file: usize, bytes: u64) {
        let mut g = self.inner.lock().unwrap();
        if let Some(t) = g.transfers.iter_mut().find(|t| t.id == id) {
            t.done += bytes;
            if let Some(f) = t.files.get_mut(file) {
                f.done += bytes;
            }
        }
    }

    pub fn transfer(&self, id: &str) -> Option<Transfer> {
        self.inner.lock().unwrap().transfers.iter().find(|t| t.id == id).cloned()
    }

    pub fn transfers_where<F: Fn(&Transfer) -> bool>(&self, f: F) -> Vec<Transfer> {
        self.inner.lock().unwrap().transfers.iter().filter(|t| f(t)).cloned().collect()
    }

    /// Final state: record history, tell the user if it was a receive.
    pub fn finish(&self, id: &str, state: &str, error: Option<String>) {
        let t = {
            let mut g = self.inner.lock().unwrap();
            let Some(t) = g.transfers.iter_mut().find(|t| t.id == id) else { return };
            if t.finished_state() {
                return;
            }
            t.state = state.into();
            t.error = error;
            t.finished = Some(now_ms());
            t.speed = 0.0;
            for f in t.files.iter_mut() {
                if f.state == "queued" || f.state == "sending" {
                    f.state = if state == "done" { "done".into() } else { "skipped".into() };
                }
            }
            t.clone()
        };
        self.mark();
        self.record_history(&t);
        if t.direction == "receive" && state == "done" {
            let n = t.files.iter().filter(|f| f.state == "done").count();
            let body = match &t.message {
                Some(m) => m.chars().take(200).collect(),
                None => format!("{n} item{} from {} saved to {}", if n == 1 { "" } else { "s" }, t.peer, t.location.clone().unwrap_or_default()),
            };
            if self.app.is_some() {
                tauri::async_runtime::spawn(async move {
                    notify("NEXUS Drop", &body).await;
                });
            }
        }
    }

    pub fn cancel(&self, id: &str) -> bool {
        let t = self.transfer(id);
        match t {
            Some(t) if !t.finished_state() => {
                t.cancel.store(true, Ordering::SeqCst);
                if let Some(pin) = &t.pin {
                    if let Some(tx) = pin.lock().unwrap().take() {
                        let _ = tx.send(None);
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn record_history(&self, t: &Transfer) {
        let items: Vec<String> = top_level_items(t);
        let ok_files = t.files.iter().filter(|f| f.state == "done").count() as i64;
        let entry = HistoryEntry {
            id: t.id.clone(),
            direction: t.direction.clone(),
            protocol: t.protocol.clone(),
            peer: t.peer.clone(),
            peer_kind: t.peer_kind.clone(),
            items,
            count: if t.state == "done" { ok_files } else { t.files.len() as i64 },
            bytes: if t.state == "done" { t.total as i64 } else { t.done as i64 },
            status: t.state.clone(),
            error: t.error.clone(),
            location: t.location.clone(),
            message: t.message.clone(),
            started: t.started,
            finished: t.finished.unwrap_or_else(now_ms),
        };
        if let Err(e) = history_add(&self.db, &entry) {
            log::warn!("drop history: {e}");
        }
        self.history_rev.fetch_add(1, Ordering::Relaxed);
        self.emit("drop-history", ());
    }
}

/// "Report.pdf", "Photos" (a folder) and so on, at most 50.
fn top_level_items(t: &Transfer) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for f in &t.files {
        let top = f.name.split('/').next().unwrap_or(&f.name).to_string();
        let item = if f.name.contains('/') { format!("{top}/") } else { top };
        if !out.contains(&item) {
            out.push(item);
        }
        if out.len() >= 50 {
            break;
        }
    }
    out
}

fn request_summary(r: &IncomingRequest) -> String {
    if r.message.is_some() {
        return format!("{} sent a message", r.sender);
    }
    let n = r.files.len() + r.urls.len();
    let first = r.files.first().map(|f| f.name.clone()).or_else(|| r.urls.first().cloned()).unwrap_or_default();
    if n <= 1 {
        format!("{} wants to send {}", r.sender, first)
    } else {
        format!("{} wants to send {} and {} more", r.sender, first, n - 1)
    }
}

pub fn device_name(s: &Settings) -> String {
    let n = s.drop.device_name.trim();
    if !n.is_empty() {
        return n.chars().take(64).collect();
    }
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "NEXUS".into())
}

/// Normalise a device name for matching across protocols ("Jane’s iPhone" == "jane's iphone").
fn name_key(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

pub(crate) fn ls_kind(p: &LsPeer) -> String {
    let model = p.model.clone().unwrap_or_default().to_lowercase();
    match p.device_type.as_deref().unwrap_or("desktop") {
        "mobile" if model.contains("ipad") || model.contains("tablet") => "tablet".into(),
        "mobile" => "phone".into(),
        "web" => "web".into(),
        "headless" => "headless".into(),
        "server" => "server".into(),
        _ if model.contains("macbook") || model.contains("laptop") => "laptop".into(),
        _ => "desktop".into(),
    }
}

/// AirDrop only gives a name. Apple's default names tell the type.
pub(crate) fn ad_kind(name: &str) -> String {
    let n = name.to_lowercase();
    if n.contains("iphone") {
        "phone".into()
    } else if n.contains("ipad") {
        "tablet".into()
    } else if n.contains("macbook") {
        "laptop".into()
    } else if n.contains("imac") || n.contains("mac mini") || n.contains("mac studio") || n.contains("mac pro") {
        "desktop".into()
    } else {
        "apple".into()
    }
}

fn merge_devices(ls: &HashMap<String, LsPeer>, ad: &HashMap<String, AdPeer>) -> Vec<Device> {
    let mut out: Vec<Device> = Vec::new();
    for p in ls.values() {
        out.push(Device {
            id: format!("ls:{}", p.fingerprint),
            name: p.alias.clone(),
            kind: ls_kind(p),
            model: p.model.clone(),
            routes: vec![Route {
                protocol: "localsend".into(),
                id: p.fingerprint.clone(),
                address: p.ip.to_string(),
                port: p.port,
                last_seen: p.last_seen,
                detail: if p.https { "HTTPS".into() } else { "HTTP (unencrypted)".into() },
            }],
            preferred: "localsend".into(),
        });
    }
    for p in ad.values() {
        let route = Route {
            protocol: "airdrop".into(),
            id: p.id.clone(),
            address: p.address.clone(),
            port: p.port,
            last_seen: p.last_seen,
            detail: "AWDL".into(),
        };
        let key = name_key(&p.name);
        if let Some(d) = out.iter_mut().find(|d| !key.is_empty() && name_key(&d.name) == key && d.routes.iter().all(|r| r.protocol != "airdrop")) {
            d.routes.push(route);
            if d.kind == "desktop" || d.kind == "unknown" {
                let k = ad_kind(&p.name);
                if k != "apple" {
                    d.kind = k;
                }
            }
        } else {
            out.push(Device {
                id: format!("ad:{}", p.id),
                name: p.name.clone(),
                kind: ad_kind(&p.name),
                model: None,
                routes: vec![route],
                preferred: "airdrop".into(),
            });
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

// ---------- history (SQLite) ----------

pub fn history_add(db: &Db, e: &HistoryEntry) -> rusqlite::Result<()> {
    let c = db.conn();
    c.execute(
        "INSERT OR REPLACE INTO drop_history (id, direction, protocol, peer, peer_kind, items, count, bytes, status, error, location, message, started, finished)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        rusqlite::params![
            e.id, e.direction, e.protocol, e.peer, e.peer_kind,
            serde_json::to_string(&e.items).unwrap_or_else(|_| "[]".into()),
            e.count, e.bytes, e.status, e.error, e.location, e.message, e.started, e.finished
        ],
    )?;
    // Keep the newest 500.
    c.execute("DELETE FROM drop_history WHERE id NOT IN (SELECT id FROM drop_history ORDER BY finished DESC LIMIT 500)", [])?;
    Ok(())
}

pub fn history_list(db: &Db, limit: u32) -> rusqlite::Result<Vec<HistoryEntry>> {
    let c = db.conn();
    let mut st = c.prepare(
        "SELECT id, direction, protocol, peer, peer_kind, items, count, bytes, status, error, location, message, started, finished
         FROM drop_history ORDER BY finished DESC LIMIT ?1",
    )?;
    let rows = st.query_map([limit], |r| {
        let items: String = r.get(5)?;
        Ok(HistoryEntry {
            id: r.get(0)?,
            direction: r.get(1)?,
            protocol: r.get(2)?,
            peer: r.get(3)?,
            peer_kind: r.get(4)?,
            items: serde_json::from_str(&items).unwrap_or_default(),
            count: r.get(6)?,
            bytes: r.get(7)?,
            status: r.get(8)?,
            error: r.get(9)?,
            location: r.get(10)?,
            message: r.get(11)?,
            started: r.get(12)?,
            finished: r.get(13)?,
        })
    })?;
    rows.collect()
}

/// A desktop notification through org.freedesktop.Notifications (Plasma shows it).
async fn notify(summary: &str, body: &str) {
    let Ok(conn) = zbus::Connection::session().await else { return };
    let hints: HashMap<&str, zbus::zvariant::Value> = HashMap::from([("desktop-entry", zbus::zvariant::Value::from("io.github.praneethashok14.nexus"))]);
    let _ = conn
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &("NEXUS", 0u32, "nexus", summary, body, Vec::<&str>::new(), hints, 8000i32),
        )
        .await;
}

/// Free bytes on the file system holding `path` (or its nearest existing parent).
pub fn free_space(path: &std::path::Path) -> Option<u64> {
    let mut p = path.to_path_buf();
    while !p.exists() {
        if !p.pop() {
            return None;
        }
    }
    let c = std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: c is a valid NUL-terminated path and st is a plain C struct.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    Some(st.f_bavail as u64 * st.f_frsize as u64)
}

// ---------- Tauri commands ----------

pub mod commands {
    use super::*;
    use crate::commands::AppState;
    use tauri::State;

    type R<T> = Result<T, String>;

    fn svc(app: &AppHandle) -> R<DropSvc> {
        app.try_state::<DropSvc>().map(|s| s.inner().clone()).ok_or_else(|| "NEXUS Drop isn't running".to_string())
    }

    #[tauri::command]
    pub fn drop_state(app: AppHandle) -> R<Snapshot> {
        Ok(svc(&app)?.snapshot())
    }

    #[tauri::command]
    pub fn drop_history(state: State<AppState>, limit: Option<u32>) -> R<Vec<HistoryEntry>> {
        history_list(&state.db, limit.unwrap_or(200).min(500)).map_err(|e| e.to_string())
    }

    #[tauri::command]
    pub fn drop_history_clear(app: AppHandle, state: State<AppState>) -> R<()> {
        state.db.conn().execute("DELETE FROM drop_history", []).map_err(|e| e.to_string())?;
        let _ = app.emit("drop-history", ());
        Ok(())
    }

    /// Look for devices again: LocalSend announcement (and optionally a scan of the
    /// local network for devices whose multicast is blocked).
    #[tauri::command]
    pub async fn drop_refresh(app: AppHandle, scan: Option<bool>) -> R<()> {
        let s = svc(&app)?;
        localsend::refresh(&s, scan.unwrap_or(false)).await;
        airdrop::refresh(&s).await;
        Ok(())
    }

    /// Send files/folders (or a text message, LocalSend only) to a device. `protocol`
    /// picks a route; empty means the device's preferred one.
    #[tauri::command]
    pub async fn drop_send(app: AppHandle, device: String, paths: Vec<String>, text: Option<String>, protocol: Option<String>) -> R<String> {
        let s = svc(&app)?;
        let d = s.find_device(&device).ok_or("That device isn't nearby any more.")?;
        let proto = protocol.filter(|p| !p.is_empty()).unwrap_or_else(|| d.preferred.clone());
        let route = d.routes.iter().find(|r| r.protocol == proto).ok_or("That device can't be reached that way.")?.clone();
        match proto.as_str() {
            "localsend" => localsend::send(&s, &route.id, paths, text).await,
            "airdrop" => {
                if text.is_some() {
                    return Err("AirDrop in NEXUS sends files, not text messages.".into());
                }
                airdrop::send(&s, &route.id, &d, paths).await
            }
            _ => Err("Unknown protocol".into()),
        }
    }

    #[tauri::command]
    pub async fn drop_decide(app: AppHandle, id: String, accept: bool) -> R<()> {
        let s = svc(&app)?;
        let req = s.request(&id).ok_or("This request has expired.")?;
        if req.protocol == "airdrop" {
            airdrop::decide(&s, &id, accept).await
        } else if s.decide(&id, accept) {
            Ok(())
        } else {
            Err("This request has expired.".into())
        }
    }

    #[tauri::command]
    pub async fn drop_cancel(app: AppHandle, id: String) -> R<()> {
        let s = svc(&app)?;
        let t = s.transfer(&id).ok_or("No such transfer")?;
        if t.protocol == "airdrop" {
            return airdrop::cancel(&s, &id).await;
        }
        s.cancel(&id);
        Ok(())
    }

    /// Answer a PIN prompt (the receiver asked for one). None gives up.
    #[tauri::command]
    pub fn drop_send_pin(app: AppHandle, id: String, pin: Option<String>) -> R<()> {
        let s = svc(&app)?;
        let t = s.transfer(&id).ok_or("No such transfer")?;
        let slot = t.pin.ok_or("This transfer isn't waiting for a PIN")?;
        let tx = slot.lock().unwrap().take().ok_or("This transfer isn't waiting for a PIN")?;
        let _ = tx.send(pin);
        Ok(())
    }

    #[tauri::command]
    pub fn drop_dismiss(app: AppHandle, id: Option<String>) -> R<()> {
        let s = svc(&app)?;
        let mut g = s.inner.lock().unwrap();
        g.transfers.retain(|t| !t.finished_state() || id.as_ref().is_some_and(|i| *i != t.id));
        drop(g);
        s.mark();
        Ok(())
    }

    #[tauri::command]
    pub async fn drop_airdrop_check(app: AppHandle) -> R<airdrop::Check> {
        let s = svc(&app)?;
        Ok(airdrop::check(&s.settings()).await)
    }

    #[tauri::command]
    pub fn drop_network_check(app: AppHandle) -> R<localsend::NetCheck> {
        let s = svc(&app)?;
        Ok(localsend::net_check(&s))
    }

    /// Paths to send, handed to the Dashboard (from Search, the Shelf or `nexus --drop`).
    #[tauri::command]
    pub fn drop_stage(app: AppHandle, paths: Vec<String>) -> R<()> {
        crate::show_main(&app);
        let _ = app.emit_to("main", "cli", serde_json::json!({ "kind": "drop", "value": serde_json::to_string(&paths).unwrap_or_default() }));
        Ok(())
    }

    #[tauri::command]
    pub fn drop_reveal(path: String) -> R<()> {
        crate::notch::commands::shelf_reveal(path)
    }

    /// Paths that exist (used to show what was dropped on the window before sending).
    #[tauri::command]
    pub fn drop_describe(paths: Vec<String>) -> R<Vec<serde_json::Value>> {
        Ok(paths
            .into_iter()
            .filter_map(|p| {
                let m = std::fs::metadata(&p).ok()?;
                let name = std::path::Path::new(&p).file_name()?.to_string_lossy().to_string();
                Some(serde_json::json!({ "path": p, "name": name, "is_dir": m.is_dir(), "size": if m.is_dir() { 0 } else { m.len() } }))
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_same_device_across_protocols() {
        let mut ls = HashMap::new();
        ls.insert(
            "F1".to_string(),
            LsPeer { fingerprint: "F1".into(), alias: "Jane’s iPhone".into(), model: Some("iPhone".into()), device_type: Some("mobile".into()), ip: "192.168.1.5".parse().unwrap(), port: 53317, https: true, last_seen: 1 },
        );
        let mut ad = HashMap::new();
        ad.insert("abc".to_string(), AdPeer { id: "abc".into(), name: "Jane's iPhone".into(), address: "fe80::1".into(), port: 8771, last_seen: 1 });
        ad.insert("def".to_string(), AdPeer { id: "def".into(), name: "Jane's MacBook Pro".into(), address: "fe80::2".into(), port: 8771, last_seen: 1 });
        let d = merge_devices(&ls, &ad);
        assert_eq!(d.len(), 2);
        let phone = d.iter().find(|x| x.name.contains("iPhone")).unwrap();
        assert_eq!(phone.routes.len(), 2);
        assert_eq!(phone.preferred, "localsend");
        assert_eq!(phone.kind, "phone");
        let mac = d.iter().find(|x| x.name.contains("MacBook")).unwrap();
        assert_eq!(mac.preferred, "airdrop");
        assert_eq!(mac.kind, "laptop");
    }
}

/// End-to-end check against the official LocalSend implementation (its Rust CLI from
/// github.com/localsend/localsend). Run with:
/// `LOCALSEND_CLI=/path/to/localsend-cli cargo test interop -- --ignored --nocapture`
#[cfg(test)]
mod interop {
    use super::*;
    use std::path::Path;
    use std::process::{Command, Stdio};

    fn wait<F: FnMut() -> bool>(secs: u64, mut f: F) -> bool {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }

    fn cli(bin: &str, tmp: &Path, args: &[&str]) -> std::process::Child {
        Command::new(bin)
            .args(["--alias", "Tester", "--port", "53500", "--destination"])
            .arg(tmp.join("clirecv"))
            .args(args)
            .current_dir(tmp.join("src"))
            .env("XDG_CONFIG_HOME", tmp.join("clicfg"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    fn accept_next(svc: &DropSvc, accept: bool) -> IncomingRequest {
        let mut got = None;
        assert!(wait(40, || {
            got = svc.snapshot().requests.first().cloned();
            got.is_some()
        }), "no request arrived");
        let r = got.unwrap();
        assert!(svc.decide(&r.id, accept));
        r
    }

    #[test]
    #[ignore]
    fn interop_official_localsend_cli() {
        let Ok(bin) = std::env::var("LOCALSEND_CLI") else { return };
        let tmp = std::env::temp_dir().join(format!("nexus-interop-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(tmp.join("src/Album/sub")).unwrap();
        std::fs::create_dir_all(tmp.join("clirecv")).unwrap();
        std::env::set_var("NEXUS_DATA_DIR", tmp.join("data"));
        std::env::set_var("XDG_CACHE_HOME", tmp.join("cache"));
        let big: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
        std::fs::write(tmp.join("src/Album/a.txt"), "hello").unwrap();
        std::fs::write(tmp.join("src/Album/sub/b.bin"), &big).unwrap();
        std::fs::write(tmp.join("src/c.txt"), "see").unwrap();
        let db = Db::open(tmp.join("nexus.db")).unwrap();
        let mut s = Settings::default();
        s.drop.receive_dir = tmp.join("recv").to_string_lossy().into();
        s.drop.device_name = "NEXUS Test".into();
        s.drop.show_on_request = false;
        s.save(&db).unwrap();

        let svc = tauri::async_runtime::block_on(async { DropService::start_with(None, db.clone()) });
        assert!(wait(60, || svc.status("localsend").state == "ready"), "LocalSend didn't start: {:?}", svc.status("localsend"));
        println!("NEXUS ready: {} port {}", svc.ls.fingerprint(), svc.ls.port());

        // 1. Official CLI sends a folder and a file to NEXUS.
        let child = cli(&bin, &tmp, &["send", "--to", "127.0.0.1", "Album", "c.txt"]);
        let r = accept_next(&svc, true);
        println!("request: {} from {} ({:?})", r.files.iter().map(|f| f.name.clone()).collect::<Vec<_>>().join(", "), r.sender, r.fingerprint);
        assert_eq!(r.sender, "Tester");
        assert!(r.files.iter().any(|f| f.name == "Album/sub/b.bin" && f.size == 3_000_000));
        let out = child.wait_with_output().unwrap();
        println!("cli: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success());
        assert!(wait(10, || svc.snapshot().transfers.iter().any(|t| t.direction == "receive" && t.state == "done")));
        let recv = tmp.join("recv");
        assert_eq!(std::fs::read(recv.join("Album/sub/b.bin")).unwrap(), big);
        assert_eq!(std::fs::read_to_string(recv.join("Album/a.txt")).unwrap(), "hello");
        assert_eq!(std::fs::read_to_string(recv.join("c.txt")).unwrap(), "see");

        // 2. The same again: nothing is overwritten.
        let child = cli(&bin, &tmp, &["send", "--to", "127.0.0.1", "Album", "c.txt"]);
        accept_next(&svc, true);
        assert!(child.wait_with_output().unwrap().status.success());
        assert!(wait(10, || recv.join("Album (1)/sub/b.bin").exists() && recv.join("c (1).txt").exists()));

        // 3. Declined.
        let child = cli(&bin, &tmp, &["send", "--to", "127.0.0.1", "c.txt"]);
        accept_next(&svc, false);
        let out = child.wait_with_output().unwrap();
        println!("declined -> cli exit {:?}: {}", out.status.code(), String::from_utf8_lossy(&out.stdout).lines().last().unwrap_or(""));
        assert!(!out.status.success());

        // 4. A text message.
        let child = cli(&bin, &tmp, &["send", "--to", "127.0.0.1", "--text", "hi from LocalSend"]);
        let r = accept_next(&svc, true);
        assert_eq!(r.message.as_deref(), Some("hi from LocalSend"));
        assert!(child.wait_with_output().unwrap().status.success());

        // 5. NEXUS sends to the official CLI (interactive mode in a pseudo-terminal, Y pressed).
        let mut rx = Command::new("script")
            .args(["-qfec", &format!("{bin} --alias Tester --port 53500 --destination {}", tmp.join("clirecv").display()), "/dev/null"])
            .env("XDG_CONFIG_HOME", tmp.join("clicfg"))
            .env("TERM", "xterm")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        svc.clear_ls_peers();
        let mut fp = None;
        assert!(wait(40, || {
            tauri::async_runtime::block_on(localsend::refresh(&svc, false));
            fp = svc.snapshot().devices.iter().find(|d| d.name == "Tester").map(|d| d.routes[0].id.clone());
            fp.is_some()
        }), "NEXUS didn't discover the CLI");
        let paths = vec![tmp.join("src/Album").to_string_lossy().to_string(), tmp.join("src/c.txt").to_string_lossy().to_string()];
        let tid = tauri::async_runtime::block_on(localsend::send(&svc, fp.as_deref().unwrap(), paths, None)).unwrap();
        let stdin = rx.stdin.as_mut().unwrap();
        use std::io::Write;
        let ok = wait(60, || {
            let _ = stdin.write_all(b"y");
            let _ = stdin.flush();
            svc.transfer(&tid).is_some_and(|t| t.finished_state())
        });
        let t = svc.transfer(&tid).unwrap();
        println!("NEXUS -> CLI: {} {:?} {}/{} bytes", t.state, t.error, t.done, t.total);
        let _ = rx.kill();
        assert!(ok && t.state == "done");
        // The CLI saves every file flat in its folder (the LocalSend app recreates folders).
        assert!(wait(5, || ["clirecv/Album/sub/b.bin", "clirecv/b.bin"].iter().any(|p| std::fs::read(tmp.join(p)).map(|b| b == big).unwrap_or(false))));

        let _ = std::fs::remove_dir_all(&tmp);
        println!("interop OK");
    }
}
