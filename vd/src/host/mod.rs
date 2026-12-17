//! The host service: one [`Host`] shared by the control socket (NEXUS Hub), the HTTPS/WSS
//! server (remote devices) and a housekeeping task.

pub mod capture;
pub mod control;
pub mod display;
pub mod input;
pub mod keys;
pub mod mdns;
pub mod mirror;
pub mod net;
pub mod pairing;
pub mod platform;
pub mod server;
pub mod store;
pub mod tls;

use crate::proto::{
    ConnectionInfo, DeviceInfo, Event, HostConfig, HostInfo, HostMsg, Layout, LayoutEntry, MdnsState, PairRequestInfo,
    PairingInfo, Placement, Status,
};
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{broadcast, mpsc};

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub fn random_bytes(buf: &mut [u8]) {
    getrandom::fill(buf).expect("the system random number generator failed");
}

/// Random id of `n` bytes as lowercase hex.
pub fn random_id(n: usize) -> String {
    let mut b = vec![0u8; n];
    random_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn system_host_name() -> String {
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| std::fs::read_to_string("/proc/sys/kernel/hostname").ok().map(|s| s.trim().to_string()))
        .unwrap_or_else(|| "linux".into())
}

/// Messages to a connected device's socket task.
pub enum Out {
    Msg(HostMsg),
    Close,
}

pub struct Conn {
    pub info: ConnectionInfo,
    pub tx: mpsc::UnboundedSender<Out>,
}

#[derive(Default)]
pub struct Listener {
    pub port: u16,
    pub task: Option<tokio::task::JoinHandle<()>>,
    pub error: Option<String>,
}

impl Listener {
    pub fn running(&self) -> bool {
        self.task.as_ref().is_some_and(|t| !t.is_finished())
    }
}

pub struct Host {
    pub data_dir: PathBuf,
    pub ca: tls::Ca,
    pub resolver: Arc<tls::Resolver>,
    pub store: Mutex<store::Store>,
    pub layouts: Mutex<store::Layouts>,
    pub pairing: Mutex<pairing::Pairing>,
    pub conns: Mutex<HashMap<u64, Conn>>,
    pub cfg: Mutex<Option<HostConfig>>,
    pub listener: Mutex<Listener>,
    pub mdns: Mutex<mdns::Mdns>,
    pub events: broadcast::Sender<Event>,
    pub mirror: mirror::Mirror,
    pub input: input::Input,
    pub started_ms: i64,
    next_conn: AtomicU64,
    cert_ips: Mutex<Vec<IpAddr>>,
    dirty: AtomicBool,
    hostname: String,
}

impl Host {
    pub fn new(data_dir: PathBuf) -> Result<Arc<Host>, String> {
        store::private_dir(&data_dir)?;
        let hostname = system_host_name();
        let ca = tls::Ca::load_or_create(&data_dir, &hostname)?;
        let store = store::Store::open(&data_dir)?;
        let layouts = store::Layouts::open(&data_dir)?;
        let ips = cert_ips();
        let first = ca.server_cert(&data_dir, &ips, &cert_names(&hostname))?;
        let (events, _) = broadcast::channel(64);
        Ok(Arc::new(Host {
            data_dir,
            resolver: Arc::new(tls::Resolver(std::sync::RwLock::new(first))),
            ca,
            store: Mutex::new(store),
            layouts: Mutex::new(layouts),
            pairing: Mutex::new(pairing::Pairing::default()),
            conns: Mutex::new(HashMap::new()),
            cfg: Mutex::new(None),
            listener: Mutex::new(Listener::default()),
            mdns: Mutex::new(mdns::Mdns::default()),
            events,
            mirror: mirror::Mirror::default(),
            input: input::Input::default(),
            started_ms: now_ms(),
            next_conn: AtomicU64::new(1),
            cert_ips: Mutex::new(ips),
            dirty: AtomicBool::new(false),
            hostname,
        }))
    }

    pub fn config(&self) -> HostConfig {
        self.cfg.lock().unwrap().clone().unwrap_or_default()
    }

    pub fn host_name(&self) -> String {
        let n = clean_name(&self.config().name);
        if n.is_empty() {
            self.hostname.clone()
        } else {
            n
        }
    }

    /// `<hostname>-nexus.local`, announced over mDNS and included in the certificate.
    pub fn mdns_name(&self) -> String {
        mdns_label(&self.hostname)
    }

    pub fn host_info(&self) -> HostInfo {
        HostInfo { id: self.store.lock().unwrap().host_id.clone(), name: self.host_name(), ca_fingerprint: self.ca.fingerprint() }
    }

    pub fn next_conn_id(&self) -> u64 {
        self.next_conn.fetch_add(1, Ordering::Relaxed)
    }

    /// Marks the status as changed; the housekeeping task tells subscribers (at most
    /// twice a second).
    pub fn changed(&self) {
        self.dirty.store(true, Ordering::Relaxed);
    }

    fn flush_changed(&self) {
        if self.dirty.swap(false, Ordering::Relaxed) {
            let _ = self.events.send(Event::Changed);
        }
    }

    pub fn port(&self) -> u16 {
        self.listener.lock().unwrap().port
    }

    pub fn urls(&self) -> Vec<String> {
        let port = self.port();
        let mut v: Vec<String> = net::lan_addresses().iter().map(|(_, ip)| format!("https://{ip}:{port}/")).collect();
        if self.mdns.lock().unwrap().active() {
            v.push(format!("https://{}:{port}/", self.mdns_name()));
        }
        v
    }

    pub fn status(&self) -> Status {
        let cfg = self.cfg.lock().unwrap().clone();
        let (listening, listen_error) = {
            let l = self.listener.lock().unwrap();
            (l.running(), l.error.clone())
        };
        let conns: Vec<ConnectionInfo> = {
            let c = self.conns.lock().unwrap();
            let mut v: Vec<ConnectionInfo> = c.values().map(|c| c.info.clone()).collect();
            v.sort_by_key(|c| c.id);
            v
        };
        let conns: Vec<ConnectionInfo> = conns
            .into_iter()
            .map(|mut c| {
                c.mirror = self.mirror.viewer_info(c.id);
                c
            })
            .collect();
        let (host_id, devices) = {
            let s = self.store.lock().unwrap();
            let devices = s
                .devices
                .iter()
                .map(|d| DeviceInfo {
                    id: d.id.clone(),
                    name: d.name.clone(),
                    platform: d.platform.clone(),
                    form: d.form.clone(),
                    paired_at: d.paired_at,
                    last_seen: d.last_seen,
                    last_address: d.last_address.clone(),
                    caps: d.caps.clone(),
                    online: conns.iter().any(|c| c.device.as_deref() == Some(d.id.as_str()) && c.state == "authenticated"),
                    allow_view: d.allow_view,
                    allow_input: d.allow_input,
                    placement: d.placement.clone(),
                    display: self.mirror.output_of(&d.id).map(|(o, _)| o),
                })
                .collect();
            (s.host_id.clone(), devices)
        };
        let (code, requests) = {
            let p = self.pairing.lock().unwrap();
            let code = p.code.as_ref().map(|c| (c.code.clone(), c.expires_ms));
            let mut r: Vec<PairRequestInfo> = p.requests.values().map(request_info).collect();
            r.sort_by_key(|r| r.received_at);
            (code, r)
        };
        let pairing = code.map(|(c, e)| self.pairing_info(&c, e));
        let (layouts, active_layout) = {
            let l = self.layouts.lock().unwrap();
            (l.layouts.clone(), l.active.clone())
        };
        let mdns = {
            let m = self.mdns.lock().unwrap();
            MdnsState { active: m.active(), host_name: self.mdns_name(), error: m.error.clone() }
        };
        Status {
            version: env!("CARGO_PKG_VERSION").into(),
            pid: std::process::id(),
            started_at: self.started_ms,
            configured: cfg.is_some(),
            config: cfg.unwrap_or_default(),
            listening,
            listen_error,
            host_id,
            host_name: self.host_name(),
            ca_fingerprint: self.ca.fingerprint(),
            urls: if listening { self.urls() } else { vec![] },
            addresses: net::lan_addresses().into_iter().map(|(i, ip)| crate::proto::Address { interface: i, ip: ip.to_string() }).collect(),
            mdns,
            devices,
            connections: conns,
            pairing,
            requests,
            sessions: self.mirror.sessions(),
            mirror_error: self.mirror.last_error(),
            view_requests: self.mirror.requests(),
            source_remembered: capture::has_token(&self.data_dir, false),
            virtual_remembered: capture::has_token(&self.data_dir, true),
            plasma: platform::plasma_version().map(|(a, b)| format!("{a}.{b}")),
            input: self.input.status(&self.data_dir),
            layouts,
            active_layout,
        }
    }

    /// Lets a device view the screen without asking (or not).
    pub fn device_allow_view(&self, id: &str, allow: bool) -> Result<(), String> {
        {
            let mut s = self.store.lock().unwrap();
            let d = s.get_mut(id).ok_or("No such device.")?;
            d.allow_view = allow;
            s.save()?;
        }
        self.changed();
        Ok(())
    }

    /// Lets a device control this computer (or not). Turning it off stops it at once.
    pub fn device_allow_input(&self, id: &str, allow: bool) -> Result<(), String> {
        {
            let mut s = self.store.lock().unwrap();
            let d = s.get_mut(id).ok_or("No such device.")?;
            d.allow_input = allow;
            s.save()?;
        }
        if !allow {
            self.input.revoke_device(self, id, "Control of this computer was turned off in NEXUS Hub.");
        }
        self.changed();
        Ok(())
    }

    /// Where a device's extra display goes. Moves it at once if it is showing.
    pub async fn device_placement(&self, id: &str, p: Placement) -> Result<(), String> {
        let p = clean_placement(p)?;
        {
            let mut s = self.store.lock().unwrap();
            let d = s.get_mut(id).ok_or("No such device.")?;
            d.placement = p.clone();
            s.save()?;
        }
        if let Some((out, scale)) = self.mirror.output_of(id) {
            tokio::task::spawn_blocking(move || display::place(&out, &p, scale)).await.map_err(|e| e.to_string())??;
        }
        self.changed();
        Ok(())
    }

    /// Moves an extra display NEXUS made (by its output name) and remembers the place
    /// for its device.
    pub async fn display_place(&self, output: &str, p: Placement) -> Result<(), String> {
        let (device, _) = self.mirror.device_of_output(output).ok_or("That display isn't one NEXUS made.")?;
        self.device_placement(&device, p).await
    }

    // ----- layouts -----

    /// Saves a layout. Without entries, saves what runs now.
    pub fn layout_save(&self, name: &str, entries: Option<Vec<LayoutEntry>>) -> Result<Layout, String> {
        let name = clean_name(name);
        if name.is_empty() {
            return Err("Give the layout a name.".into());
        }
        let entries = match entries {
            Some(e) => e,
            None => {
                let s = self.store.lock().unwrap();
                self.mirror
                    .device_modes()
                    .into_iter()
                    .map(|(device, mode, quality)| LayoutEntry {
                        placement: s.get(&device).map(|d| d.placement.clone()).unwrap_or_default(),
                        device,
                        mode,
                        quality,
                    })
                    .collect()
            }
        };
        let mut seen = std::collections::HashSet::new();
        let mut clean = Vec::new();
        {
            let s = self.store.lock().unwrap();
            for mut e in entries {
                if s.get(&e.device).is_none() || !seen.insert(e.device.clone()) {
                    continue;
                }
                if e.mode != "extend" {
                    e.mode = "mirror".into();
                }
                e.placement = clean_placement(e.placement)?;
                clean.push(e);
            }
        }
        if clean.is_empty() {
            return Err("A layout needs at least one paired device. Start a device first, or pick devices.".into());
        }
        let layout = Layout { id: random_id(6), name, entries: clean, created_at: now_ms() };
        {
            let mut l = self.layouts.lock().unwrap();
            l.layouts.push(layout.clone());
            l.save()?;
        }
        self.changed();
        Ok(layout)
    }

    pub fn layout_rename(&self, id: &str, name: &str) -> Result<(), String> {
        let name = clean_name(name);
        if name.is_empty() {
            return Err("Give the layout a name.".into());
        }
        let mut l = self.layouts.lock().unwrap();
        l.layouts.iter_mut().find(|x| x.id == id).ok_or("No such layout.")?.name = name;
        l.save()?;
        drop(l);
        self.changed();
        Ok(())
    }

    pub fn layout_delete(&self, id: &str) -> Result<(), String> {
        let mut l = self.layouts.lock().unwrap();
        let n = l.layouts.len();
        l.layouts.retain(|x| x.id != id);
        if n == l.layouts.len() {
            return Err("No such layout.".into());
        }
        if l.active.as_deref() == Some(id) {
            l.active = None;
        }
        l.save()?;
        drop(l);
        self.changed();
        Ok(())
    }

    /// Makes a layout the active one: devices outside it stop, devices in it start now
    /// (if connected) or as soon as they connect. Returns how many started now.
    pub async fn layout_apply(&self, id: &str) -> Result<usize, String> {
        let layout = {
            let mut l = self.layouts.lock().unwrap();
            let layout = l.get(id).cloned().ok_or("No such layout.")?;
            l.active = Some(id.to_string());
            l.save()?;
            layout
        };
        {
            let mut s = self.store.lock().unwrap();
            for e in layout.entries.iter().filter(|e| e.mode == "extend") {
                if let Some(d) = s.get_mut(&e.device) {
                    d.placement = e.placement.clone();
                }
            }
            s.save()?;
        }
        let reason = format!("Layout \"{}\" was applied on the computer.", layout.name);
        for (device, mode, _) in self.mirror.device_modes() {
            let keep = layout.entries.iter().any(|e| e.device == device && e.mode == mode);
            if !keep {
                self.mirror.stop_device(&device, &reason).await;
            }
        }
        let mut started = 0;
        for e in &layout.entries {
            if self.start_device(&e.device, e) {
                started += 1;
            }
        }
        log::info!("layout {} applied ({started} device(s) online)", layout.name);
        self.changed();
        Ok(started)
    }

    /// Stops the active layout and what it started.
    pub async fn layout_stop(&self) -> Result<(), String> {
        let layout = {
            let mut l = self.layouts.lock().unwrap();
            let Some(id) = l.active.take() else { return Ok(()) };
            l.save()?;
            l.get(&id).cloned()
        };
        if let Some(layout) = layout {
            let reason = format!("Layout \"{}\" was stopped on the computer.", layout.name);
            for e in &layout.entries {
                self.mirror.stop_device(&e.device, &reason).await;
            }
        }
        self.changed();
        Ok(())
    }

    /// Asks a connected device to start as the layout says. False if it isn't online.
    pub fn start_device(&self, device: &str, e: &LayoutEntry) -> bool {
        let conns = self.conns.lock().unwrap();
        let mut sent = false;
        for c in conns.values() {
            if c.info.device.as_deref() == Some(device) && c.info.state == "authenticated" {
                let _ = c.tx.send(Out::Msg(HostMsg::Start { mode: e.mode.clone(), quality: e.quality.clone() }));
                sent = true;
            }
        }
        sent
    }

    fn pairing_info(&self, code: &str, expires_ms: i64) -> PairingInfo {
        let urls: Vec<String> = self.urls().into_iter().map(|u| format!("{u}#pair={code}")).collect();
        let qr_svg = urls.first().map(|u| qr_svg(u)).unwrap_or_default();
        PairingInfo { code: code.into(), display_code: pairing::display_code(code), expires_at: expires_ms, urls, qr_svg }
    }

    /// Applies settings from the Hub: (re)starts the server and mDNS as needed.
    pub async fn configure(self: &Arc<Self>, cfg: HostConfig) -> Result<(), String> {
        if cfg.port < 1024 {
            return Err("Use a port from 1024 to 65535.".into());
        }
        let restart = {
            let l = self.listener.lock().unwrap();
            l.port != cfg.port || !l.running()
        };
        *self.cfg.lock().unwrap() = Some(cfg.clone());
        if restart {
            server::restart(self.clone(), cfg.port).await;
        }
        self.apply_mdns();
        self.changed();
        Ok(())
    }

    pub fn apply_mdns(&self) {
        let cfg = self.config();
        let (listening, port) = {
            let l = self.listener.lock().unwrap();
            (l.running(), l.port)
        };
        let id = self.store.lock().unwrap().host_id.clone();
        let mut m = self.mdns.lock().unwrap();
        if cfg.mdns && listening {
            m.announce(&self.host_name(), &self.mdns_name(), port, &id);
        } else {
            m.stop();
        }
    }

    pub fn pair_start(&self) -> Result<PairingInfo, String> {
        if !self.listener.lock().unwrap().running() {
            return Err("Virtual Desktop isn't listening on the network yet.".into());
        }
        if net::lan_addresses().is_empty() {
            return Err("This computer has no local network address. Connect to Wi-Fi or Ethernet first.".into());
        }
        let (code, exp) = {
            let mut p = self.pairing.lock().unwrap();
            let c = p.start();
            (c.code.clone(), c.expires_ms)
        };
        log::info!("pairing code opened for 2 minutes");
        self.changed();
        Ok(self.pairing_info(&code, exp))
    }

    pub fn pair_cancel(&self) {
        self.pairing.lock().unwrap().cancel();
        self.changed();
    }

    /// The user's answer to a pairing request.
    pub fn pair_decide(&self, id: &str, accept: bool) -> Result<(), String> {
        let req = self.pairing.lock().unwrap().take_request(id).ok_or("That request has expired.")?;
        self.changed();
        let tx = self.conns.lock().unwrap().get(&req.conn).map(|c| c.tx.clone());
        let Some(tx) = tx else {
            return Err("The device has disconnected.".into());
        };
        if !accept {
            log::info!("pairing with {} ({}) declined", req.name, req.address);
            let _ = tx.send(Out::Msg(HostMsg::Denied { reason: "Declined on the computer.".into() }));
            return Ok(());
        }
        let device = random_id(8);
        let secret = random_id(32);
        {
            let mut s = self.store.lock().unwrap();
            s.devices.push(store::Device {
                id: device.clone(),
                name: req.name.clone(),
                platform: req.platform.clone(),
                form: req.form.clone(),
                secret_hash: store::hash_secret(&secret),
                paired_at: now_ms(),
                last_seen: now_ms(),
                last_address: req.address.to_string(),
                caps: req.caps.clone(),
                allow_view: false,
                allow_input: false,
                placement: Placement::default(),
            });
            s.save()?;
        }
        if let Some(c) = self.conns.lock().unwrap().get_mut(&req.conn) {
            c.info.state = "authenticated".into();
            c.info.device = Some(device.clone());
            c.info.name = req.name.clone();
        }
        log::info!("paired {} ({}) as {device}", req.name, req.address);
        let _ = tx.send(Out::Msg(HostMsg::Paired { device, secret, name: req.name }));
        Ok(())
    }

    pub fn device_rename(&self, id: &str, name: &str) -> Result<(), String> {
        let name = clean_name(name);
        if name.is_empty() {
            return Err("Give the device a name.".into());
        }
        {
            let mut s = self.store.lock().unwrap();
            s.get_mut(id).ok_or("No such device.")?.name = name.clone();
            s.save()?;
        }
        for c in self.conns.lock().unwrap().values_mut() {
            if c.info.device.as_deref() == Some(id) {
                c.info.name = name.clone();
            }
        }
        self.changed();
        Ok(())
    }

    /// Forgets a device and cuts its connections at once.
    pub fn device_revoke(&self, id: &str) -> Result<(), String> {
        {
            let mut s = self.store.lock().unwrap();
            if !s.remove(id) {
                return Err("No such device.".into());
            }
            s.save()?;
        }
        for c in self.conns.lock().unwrap().values() {
            if c.info.device.as_deref() == Some(id) {
                let _ = c.tx.send(Out::Msg(HostMsg::Revoked {}));
                let _ = c.tx.send(Out::Close);
            }
        }
        self.mirror.forget_device(id);
        log::info!("revoked device {id}");
        self.changed();
        Ok(())
    }

    /// Closes the connections of a device (by device id) or one connection (by its id).
    pub fn disconnect(&self, id: &str) -> usize {
        let mut n = 0;
        for c in self.conns.lock().unwrap().values() {
            if c.info.device.as_deref() == Some(id) || c.info.id.to_string() == id {
                let _ = c.tx.send(Out::Close);
                n += 1;
            }
        }
        n
    }

    /// Twice a second: expire codes and requests, publish changes. Every 30 s: check
    /// whether the network addresses changed (new certificate, mDNS update).
    pub async fn housekeeping(self: Arc<Self>) {
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(500));
        let mut n: u64 = 0;
        loop {
            tick.tick().await;
            n += 1;
            let (code_gone, expired) = {
                let mut p = self.pairing.lock().unwrap();
                let had_code = p.code.is_some();
                p.expire_code();
                (had_code && p.code.is_none(), p.expire_requests())
            };
            if code_gone {
                self.changed();
            }
            for r in expired {
                // the device is told and the Hub's prompt disappears
                log::info!("pairing request from {} got no answer in time", r.name);
                if let Some(c) = self.conns.lock().unwrap().get(&r.conn) {
                    let _ = c.tx.send(Out::Msg(HostMsg::Denied { reason: "Nobody answered on the computer in time.".into() }));
                }
                self.changed();
            }
            if n.is_multiple_of(60) {
                self.refresh_addresses();
            }
            if n.is_multiple_of(2) && self.input.active() {
                self.input.tick(&self);
            }
            if n.is_multiple_of(2) && self.mirror.active() {
                self.mirror.tick(&self, self.config().stream.adaptive).await;
            }
            self.flush_changed();
        }
    }

    pub fn refresh_addresses(&self) {
        let ips = cert_ips();
        if *self.cert_ips.lock().unwrap() == ips {
            return;
        }
        match self.ca.server_cert(&self.data_dir, &ips, &cert_names(&self.hostname)) {
            Ok(ck) => {
                *self.resolver.0.write().unwrap() = ck;
                *self.cert_ips.lock().unwrap() = ips;
                log::info!("network addresses changed");
                self.apply_mdns();
                self.changed();
            }
            Err(e) => log::warn!("couldn't issue a server certificate: {e}"),
        }
    }
}

fn request_info(r: &pairing::Request) -> PairRequestInfo {
    PairRequestInfo {
        id: r.id.clone(),
        name: r.name.clone(),
        platform: r.platform.clone(),
        form: r.form.clone(),
        address: r.address.to_string(),
        check: r.check.clone(),
        caps: r.caps.clone(),
        received_at: r.received_ms,
        expires_at: r.expires_ms,
    }
}

pub fn request_event(r: &pairing::Request) -> crate::proto::Event {
    crate::proto::Event::PairRequest(request_info(r))
}

fn cert_ips() -> Vec<IpAddr> {
    let mut v: Vec<IpAddr> = net::lan_addresses().into_iter().map(|(_, ip)| ip).collect();
    v.push(IpAddr::from([127, 0, 0, 1]));
    v.sort();
    v.dedup();
    v
}

fn cert_names(hostname: &str) -> Vec<String> {
    vec![mdns_label(hostname), "localhost".into()]
}

pub fn mdns_label(hostname: &str) -> String {
    let lower = hostname.to_ascii_lowercase();
    let mapped: String = lower.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let mut s: String = mapped.trim_matches('-').chars().take(40).collect();
    if s.is_empty() {
        s = "linux".into();
    }
    format!("{s}-nexus.local")
}

fn clean_placement(mut p: Placement) -> Result<Placement, String> {
    if !["right", "left", "above", "below"].contains(&p.side.as_str()) {
        return Err("Place it right, left, above or below.".into());
    }
    p.relative_to = p.relative_to.chars().filter(|c| c.is_ascii_graphic()).take(64).collect();
    if !(p.scale == 0.0 || (0.5..=4.0).contains(&p.scale)) {
        return Err("Use a scale from 50% to 400%.".into());
    }
    Ok(p)
}

/// Trims a name a device or the user gave: no control characters, at most 60 chars.
pub fn clean_name(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(60).collect()
}

pub fn qr_svg(text: &str) -> String {
    use qrcode::render::svg;
    match qrcode::QrCode::with_error_correction_level(text.as_bytes(), qrcode::EcLevel::M) {
        Ok(code) => code
            .render::<svg::Color>()
            .min_dimensions(256, 256)
            .quiet_zone(true)
            .dark_color(svg::Color("#000000"))
            .light_color(svg::Color("#ffffff"))
            .build(),
        Err(_) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_names() {
        assert_eq!(mdns_label("Praneeth's CachyOS"), "praneeth-s-cachyos-nexus.local");
        assert_eq!(clean_name("  iPad\u{0007} Pro  "), "iPad Pro");
        assert!(qr_svg("https://192.168.1.2:53318/#pair=ABCDEFGHJK").contains("<svg"));
    }
}
