//! Phase 3: devices control the computer (touch, mouse, keyboard).
//!
//! Wayland lets no ordinary program inject input, so the service asks the RemoteDesktop
//! portal for a session (KDE asks the user once; the choice is remembered with a restore
//! token in `remotedesktop.token`) and takes its libei connection (`ConnectToEIS`, portal
//! version 2). One connection serves every device. A device may send input only when
//! NEXUS Hub allows it ("Can control this computer", off by default) and only while it
//! shows a screen: its positions are 0–1 across that picture and are mapped here onto
//! that screen's place on the desktop, in logical pixels, which is what libei's absolute
//! pointer and touch devices take. When the last device stops, the session closes after
//! [`LINGER`].

use super::{capture, display, keys, platform, store, Host, Out};
use crate::proto::{HostMsg, InputEvent, InputStatus, Output};
use futures_util::StreamExt;
use reis::ei;
use reis::event::{DeviceCapability, EiEvent};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// How long the portal session stays open with no device controlling the computer.
const LINGER: Duration = Duration::from_secs(20);
/// Longest wait for the user to answer the system's remote control dialog.
const PORTAL_TIMEOUT: Duration = Duration::from_secs(180);
/// Most events in one message, and characters in one piece of text.
const MAX_EVENTS: usize = 256;
const MAX_TEXT: usize = 500;

/// The screen a viewer's input goes to (see [`super::mirror::Mirror::input_target`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A KScreen output by name (an extra display).
    Output(String),
    /// A mirrored real screen, at this position when the portal said.
    Monitor(Option<(i32, i32)>),
    /// Not known (an extra display whose output wasn't found).
    Unknown,
}

/// A screen's place on the desktop, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    /// A 0–1 position on the picture to desktop coordinates, kept inside the screen
    /// (libei drops positions outside its regions).
    pub fn map(&self, nx: f64, ny: f64) -> (f32, f32) {
        let nx = if nx.is_finite() { nx.clamp(0.0, 1.0) } else { 0.5 };
        let ny = if ny.is_finite() { ny.clamp(0.0, 1.0) } else { 0.5 };
        let x = (self.x + nx * self.w).min(self.x + self.w - 0.5).max(self.x);
        let y = (self.y + ny * self.h).min(self.y + self.h - 0.5).max(self.y);
        (x as f32, y as f32)
    }
}

/// A region libei gave a device: a screen in logical pixels and, when the compositor
/// sets it, an id naming it.
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub rect: Rect,
    pub mapping_id: Option<String>,
}

fn output_rect(o: &Output) -> Rect {
    let (w, h) = display::logical(o, o.scale);
    Rect { x: o.x as f64, y: o.y as f64, w: w as f64, h: h as f64 }
}

/// Where `target` is on the desktop. KScreen names the screen; libei's region for it
/// (matched by name or position) wins when there is one, since libei drops positions
/// outside its regions; KScreen's geometry otherwise.
pub fn resolve(target: &Target, outputs: &[Output], regions: &[Region]) -> Option<Rect> {
    let on = |o: &&Output| o.enabled && o.connected && o.width > 0 && o.replica_of == 0;
    let output = match target {
        Target::Output(name) => outputs.iter().filter(on).find(|o| &o.name == name),
        Target::Monitor(pos) => pos
            .and_then(|(x, y)| outputs.iter().filter(on).find(|o| o.x == x as i64 && o.y == y as i64))
            .or_else(|| outputs.iter().filter(on).find(|o| o.primary))
            .or_else(|| outputs.iter().filter(on).find(|o| o.kind == "physical")),
        Target::Unknown => return None,
    };
    let by_name = |name: &str| regions.iter().find(|r| r.mapping_id.as_deref() == Some(name));
    let at = |x: f64, y: f64| regions.iter().find(|r| r.rect.x == x && r.rect.y == y);
    if let Some(o) = output {
        let region = by_name(&o.name).or_else(|| at(o.x as f64, o.y as f64));
        return Some(region.map(|r| r.rect).unwrap_or_else(|| output_rect(o)));
    }
    match target {
        Target::Output(name) => by_name(name).map(|r| r.rect),
        Target::Monitor(pos) => pos.and_then(|(x, y)| at(x as f64, y as f64)).or(regions.first()).map(|r| r.rect),
        Target::Unknown => None,
    }
}

/// What a device holds down, so it can be let go when it stops or vanishes.
#[derive(Default)]
struct Held {
    keys: HashSet<u32>,
    buttons: HashSet<u32>,
    /// The device's touch id → the id sent to libei.
    touches: HashMap<u32, u32>,
}

/// Input for the libei task: desktop coordinates (logical pixels) and evdev codes.
#[derive(Debug, Clone, PartialEq)]
enum Cmd {
    Motion(f32, f32),
    Button(u32, bool),
    Scroll(f32, f32),
    ScrollDiscrete(i32, i32),
    ScrollStop,
    Key(u32, bool),
    TouchDown(u32, f32, f32),
    TouchMotion(u32, f32, f32),
    TouchUp(u32),
    Close,
}

struct St {
    users: HashMap<u64, Held>,
    worker: Option<mpsc::UnboundedSender<Cmd>>,
    /// "off" | "starting" | "on" | "error"
    state: &'static str,
    error: Option<String>,
    devices: Vec<String>,
    outputs: Vec<Output>,
    regions: Vec<Region>,
    idle_since: Option<Instant>,
    next_touch: u32,
    generation: u64,
    refreshing: bool,
}

impl Default for St {
    fn default() -> Self {
        St {
            users: HashMap::new(),
            worker: None,
            state: "off",
            error: None,
            devices: vec![],
            outputs: vec![],
            regions: vec![],
            idle_since: None,
            next_touch: 1,
            generation: 0,
            refreshing: false,
        }
    }
}

#[derive(Default)]
pub struct Input {
    st: Mutex<St>,
}

fn token_path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("remotedesktop.token")
}

pub fn has_token(data_dir: &Path) -> bool {
    token_path(data_dir).exists()
}

fn send(host: &Host, conn: u64, m: HostMsg) {
    if let Some(c) = host.conns.lock().unwrap().get(&conn) {
        let _ = c.tx.send(Out::Msg(m));
    }
}

fn state_msg(state: &str, message: impl Into<String>) -> HostMsg {
    HostMsg::InputState { state: state.into(), message: message.into() }
}

/// Lets go of everything `held` holds.
fn release(held: &mut Held, out: &mut Vec<Cmd>) {
    out.extend(held.keys.drain().map(|k| Cmd::Key(k, false)));
    out.extend(held.buttons.drain().map(|b| Cmd::Button(b, false)));
    out.extend(held.touches.drain().map(|(_, t)| Cmd::TouchUp(t)));
}

/// Turns a device's events into libei commands. `rect` is the screen it shows (`None`
/// drops positioned events).
fn translate(evs: Vec<InputEvent>, rect: Option<Rect>, held: &mut Held, next_touch: &mut u32) -> Vec<Cmd> {
    let mut out = Vec::new();
    for ev in evs.into_iter().take(MAX_EVENTS) {
        match ev {
            InputEvent::Move { x, y } => {
                if let Some(r) = rect {
                    let (x, y) = r.map(x, y);
                    out.push(Cmd::Motion(x, y));
                }
            }
            InputEvent::Button { b, down } => {
                let Some(code) = keys::button(b) else { continue };
                // A press it already holds, or a release of one it doesn't, changes nothing.
                if down == held.buttons.contains(&code) {
                    continue;
                }
                if down {
                    held.buttons.insert(code);
                } else {
                    held.buttons.remove(&code);
                }
                out.push(Cmd::Button(code, down));
            }
            InputEvent::Scroll { dx, dy, discrete } => {
                if !dx.is_finite() || !dy.is_finite() {
                    continue;
                }
                if discrete {
                    let c = |v: f64| (v * 120.0).round().clamp(-1200.0, 1200.0) as i32;
                    if c(dx) != 0 || c(dy) != 0 {
                        out.push(Cmd::ScrollDiscrete(c(dx), c(dy)));
                    }
                } else {
                    let c = |v: f64| v.clamp(-2000.0, 2000.0) as f32;
                    out.push(Cmd::Scroll(c(dx), c(dy)));
                }
            }
            InputEvent::ScrollStop {} => out.push(Cmd::ScrollStop),
            InputEvent::Key { code, down } => {
                let Some(k) = keys::evdev(&code) else { continue };
                if down {
                    // Keys repeat on the computer, so a held key's repeats from the device are dropped.
                    if !held.keys.insert(k) {
                        continue;
                    }
                } else if !held.keys.remove(&k) {
                    continue;
                }
                out.push(Cmd::Key(k, down));
            }
            InputEvent::Text { s } => {
                let shift_held = held.keys.contains(&keys::LEFT_SHIFT);
                for c in s.chars().take(MAX_TEXT) {
                    let Some((k, shift)) = keys::for_char(c) else { continue };
                    let press_shift = shift && !shift_held;
                    if press_shift {
                        out.push(Cmd::Key(keys::LEFT_SHIFT, true));
                    }
                    out.push(Cmd::Key(k, true));
                    out.push(Cmd::Key(k, false));
                    if press_shift {
                        out.push(Cmd::Key(keys::LEFT_SHIFT, false));
                    }
                }
            }
            InputEvent::Touch { id, phase, x, y } => match phase.as_str() {
                "down" => {
                    let Some(r) = rect else { continue };
                    if let Some(old) = held.touches.remove(&id) {
                        out.push(Cmd::TouchUp(old));
                    }
                    if held.touches.len() >= 10 {
                        continue;
                    }
                    let t = *next_touch;
                    *next_touch = next_touch.wrapping_add(1).max(1);
                    held.touches.insert(id, t);
                    let (x, y) = r.map(x, y);
                    out.push(Cmd::TouchDown(t, x, y));
                }
                "move" => {
                    if let (Some(r), Some(t)) = (rect, held.touches.get(&id)) {
                        let (x, y) = r.map(x, y);
                        out.push(Cmd::TouchMotion(*t, x, y));
                    }
                }
                "up" | "cancel" => {
                    if let Some(t) = held.touches.remove(&id) {
                        out.push(Cmd::TouchUp(t));
                    }
                }
                _ => {}
            },
            InputEvent::Release {} => release(held, &mut out),
        }
    }
    out
}

impl Input {
    pub fn status(&self, data_dir: &Path) -> InputStatus {
        let st = self.st.lock().unwrap();
        let mut conns: Vec<u64> = st.users.keys().copied().collect();
        conns.sort_unstable();
        InputStatus {
            state: st.state.into(),
            error: st.error.clone(),
            remembered: has_token(data_dir),
            devices: st.devices.clone(),
            conns,
        }
    }

    pub fn active(&self) -> bool {
        self.st.lock().unwrap().worker.is_some()
    }

    pub fn controlling(&self, conn: u64) -> bool {
        self.st.lock().unwrap().users.contains_key(&conn)
    }

    /// A device (already checked: allowed and showing a screen) starts controlling the
    /// computer. Opens the portal session if there is none.
    pub fn start(&self, host: &Arc<Host>, conn: u64) {
        let reply = {
            let mut st = self.st.lock().unwrap();
            st.users.entry(conn).or_default();
            st.idle_since = None;
            match st.state {
                "on" => state_msg("on", "You can use this computer from here."),
                "starting" => waiting_msg(&host.data_dir),
                _ => {
                    st.generation += 1;
                    st.state = "starting";
                    st.error = None;
                    let (tx, rx) = mpsc::unbounded_channel();
                    st.worker = Some(tx);
                    let gen = st.generation;
                    let h = host.clone();
                    // libei's event stream isn't Send: it gets a thread and runtime of its own.
                    let spawned = std::thread::Builder::new().name("nexus-vd-input".into()).spawn(move || {
                        match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                            Ok(rt) => rt.block_on(run(h, rx, gen)),
                            Err(e) => h.input.finished(&h, gen, Err(format!("Couldn't start remote control: {e}"))),
                        }
                    });
                    if let Err(e) = spawned {
                        st.worker = None;
                        st.state = "error";
                        st.error = Some(format!("Couldn't start remote control: {e}"));
                    }
                    waiting_msg(&host.data_dir)
                }
            }
        };
        send(host, conn, reply);
        self.refresh_outputs(host);
        host.changed();
    }

    /// A device stops controlling the computer (or went away): everything it held is let go.
    pub fn stop(&self, host: &Host, conn: u64) -> bool {
        let mut st = self.st.lock().unwrap();
        let Some(mut held) = st.users.remove(&conn) else { return false };
        let mut cmds = Vec::new();
        release(&mut held, &mut cmds);
        if let Some(w) = &st.worker {
            for c in cmds {
                let _ = w.send(c);
            }
        }
        if st.users.is_empty() {
            st.idle_since = Some(Instant::now());
        }
        drop(st);
        host.changed();
        true
    }

    /// Input from a device. Ignored unless it controls the computer and the session is on.
    pub fn handle(&self, host: &Host, conn: u64, evs: Vec<InputEvent>) {
        let target = host.mirror.input_target(conn);
        let mut st = self.st.lock().unwrap();
        if st.state != "on" || !st.users.contains_key(&conn) {
            return;
        }
        let rect = target.and_then(|t| resolve(&t, &st.outputs, &st.regions));
        let St { users, next_touch, .. } = &mut *st;
        let held = users.get_mut(&conn).unwrap();
        let cmds = translate(evs, rect, held, next_touch);
        if let Some(w) = &st.worker {
            for c in cmds {
                let _ = w.send(c);
            }
        }
    }

    /// Stops every connection of a device that may no longer control the computer.
    pub fn revoke_device(&self, host: &Host, device: &str, message: &str) {
        let conns: Vec<u64> = {
            let c = host.conns.lock().unwrap();
            c.iter().filter(|(_, c)| c.info.device.as_deref() == Some(device)).map(|(id, _)| *id).collect()
        };
        for id in conns {
            if self.stop(host, id) {
                send(host, id, state_msg("denied", message));
            }
        }
    }

    /// Ends the portal session now (and forgets the remembered choice if `forget`).
    pub fn close(&self, host: &Host, forget: bool) {
        let users: Vec<u64> = {
            let mut st = self.st.lock().unwrap();
            if let Some(w) = st.worker.take() {
                let _ = w.send(Cmd::Close);
            }
            st.generation += 1;
            st.state = "off";
            st.devices.clear();
            st.regions.clear();
            st.users.drain().map(|(k, _)| k).collect()
        };
        for id in users {
            send(host, id, state_msg("off", "Control was turned off on the computer."));
        }
        if forget {
            let _ = std::fs::remove_file(token_path(&host.data_dir));
        }
        host.changed();
    }

    /// Every second from housekeeping: keeps the screen positions fresh while devices
    /// control the computer, and closes the session once nobody has for [`LINGER`].
    pub fn tick(&self, host: &Arc<Host>) {
        let (idle, busy) = {
            let st = self.st.lock().unwrap();
            (st.worker.is_some() && st.users.is_empty() && st.idle_since.is_some_and(|t| t.elapsed() >= LINGER), !st.users.is_empty())
        };
        if idle {
            log::info!("nobody controls the computer any more; closing the remote control session");
            self.close(host, false);
            return;
        }
        if busy {
            self.refresh_outputs(host);
        }
    }

    fn refresh_outputs(&self, host: &Arc<Host>) {
        {
            let mut st = self.st.lock().unwrap();
            if st.refreshing {
                return;
            }
            st.refreshing = true;
        }
        let h = host.clone();
        tokio::spawn(async move {
            let r = tokio::task::spawn_blocking(platform::displays).await;
            let mut st = h.input.st.lock().unwrap();
            st.refreshing = false;
            if let Ok(r) = r {
                if r.error.is_none() {
                    st.outputs = r.outputs;
                }
            }
        });
    }

    fn finished(&self, host: &Host, gen: u64, result: Result<(), String>) {
        let users: Vec<u64> = {
            let mut st = self.st.lock().unwrap();
            if st.generation != gen {
                return;
            }
            st.worker = None;
            st.devices.clear();
            st.regions.clear();
            match &result {
                Ok(()) => {
                    st.state = "off";
                    st.error = None;
                }
                Err(e) => {
                    st.state = "error";
                    st.error = Some(e.clone());
                }
            }
            st.users.drain().map(|(k, _)| k).collect()
        };
        let msg = match result {
            Ok(()) => state_msg("off", "Remote control ended on the computer."),
            Err(e) => {
                log::warn!("remote control: {e}");
                state_msg("error", e)
            }
        };
        for id in users {
            send(host, id, msg.clone());
        }
        host.changed();
    }

    fn ready(&self, host: &Host, gen: u64, devices: Vec<String>) {
        let users: Vec<u64> = {
            let mut st = self.st.lock().unwrap();
            if st.generation != gen {
                return;
            }
            st.state = "on";
            st.devices = devices;
            st.users.keys().copied().collect()
        };
        for id in users {
            send(host, id, state_msg("on", "You can use this computer from here."));
        }
        host.changed();
    }

    fn set_devices(&self, host: &Host, gen: u64, devices: Vec<String>) {
        {
            let mut st = self.st.lock().unwrap();
            if st.generation != gen || st.devices == devices {
                return;
            }
            st.devices = devices;
        }
        host.changed();
    }

    fn set_regions(&self, gen: u64, regions: Vec<Region>) {
        let mut st = self.st.lock().unwrap();
        if st.generation == gen {
            st.regions = regions;
        }
    }
}

fn waiting_msg(data_dir: &Path) -> HostMsg {
    if has_token(data_dir) {
        state_msg("waiting", "Starting remote control…")
    } else {
        state_msg("waiting", "On the computer, allow remote control in the dialog that opened (once; it is remembered).")
    }
}

// ---------- the libei connection ----------

/// Microseconds on the monotonic clock, as libei's frames want.
fn now_us() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: clock_gettime only writes the timespec it is given.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts.tv_sec as u64 * 1_000_000 + ts.tv_nsec as u64 / 1000
}

fn rd_error(e: ashpd::Error) -> String {
    use ashpd::desktop::ResponseError;
    match e {
        ashpd::Error::Response(ResponseError::Cancelled) => "Remote control was declined on the computer.".into(),
        ashpd::Error::PortalNotFound(_) => {
            "The remote control portal isn't available. Install xdg-desktop-portal and xdg-desktop-portal-kde, then log in again.".into()
        }
        other => format!("Remote control portal: {other}"),
    }
}

struct Session {
    _proxy: ashpd::desktop::remote_desktop::RemoteDesktop,
    session: ashpd::desktop::Session<ashpd::desktop::remote_desktop::RemoteDesktop>,
    fd: std::os::fd::OwnedFd,
}

/// Opens a RemoteDesktop session (the system dialog the first time) and its libei socket.
async fn open_portal(data_dir: &Path) -> Result<Session, String> {
    use ashpd::desktop::remote_desktop::{DeviceType, RemoteDesktop, SelectDevicesOptions};
    use ashpd::desktop::PersistMode;

    let conn = ashpd::zbus::Connection::session()
        .await
        .map_err(|e| format!("Couldn't reach the session bus ({e}). Is the service running inside your desktop session?"))?;
    if let Ok(id) = ashpd::AppID::try_from(capture::APP_ID) {
        if let Err(e) = ashpd::register_host_app_with_connection(conn.clone(), id).await {
            log::debug!("portal host registry: {e}");
        }
    }
    let proxy = RemoteDesktop::with_connection(conn).await.map_err(rd_error)?;
    if proxy.version() < 2 {
        return Err(format!(
            "The remote control portal on this computer is version {}; NEXUS needs version 2 (libei, ConnectToEIS). Update xdg-desktop-portal and xdg-desktop-portal-kde.",
            proxy.version()
        ));
    }
    let available = proxy.available_device_types().await.map_err(rd_error)?;
    let want = (DeviceType::KEYBOARD | DeviceType::POINTER | DeviceType::TOUCHSCREEN) & available;
    if want.is_empty() {
        return Err("The remote control portal offers no pointer, keyboard or touch devices.".into());
    }
    let token = std::fs::read_to_string(token_path(data_dir)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let session = proxy.create_session(Default::default()).await.map_err(rd_error)?;
    proxy
        .select_devices(
            &session,
            SelectDevicesOptions::default()
                .set_devices(want)
                .set_restore_token(token.as_deref())
                .set_persist_mode(PersistMode::ExplicitlyRevoked),
        )
        .await
        .map_err(rd_error)?
        .response()
        .map_err(rd_error)?;
    let started = proxy.start(&session, None, Default::default()).await.map_err(rd_error)?.response().map_err(rd_error)?;
    if let Some(t) = started.restore_token() {
        if let Err(e) = store::write_private(&token_path(data_dir), t.as_bytes()) {
            log::warn!("couldn't save the remote control token: {e}");
        }
    }
    log::info!("remote control allowed: {:?}", started.devices());
    let fd = match proxy.connect_to_eis(&session, Default::default()).await {
        Ok(fd) => fd,
        Err(e) => {
            let _ = session.close().await;
            return Err(rd_error(e));
        }
    };
    Ok(Session { _proxy: proxy, session, fd })
}

struct Dev {
    d: reis::event::Device,
    resumed: bool,
}

/// The libei devices the compositor gave, and sending to them.
struct Devices {
    list: Vec<Dev>,
    sequence: u32,
}

impl Devices {
    /// A resumed device with interface `T`, preferring one that also has `U`.
    fn pick<T: ei::Interface, U: ei::Interface>(&self) -> Option<(&reis::event::Device, T)> {
        let ok = self.list.iter().filter(|d| d.resumed);
        let best = ok.clone().find(|d| d.d.interface::<T>().is_some() && d.d.interface::<U>().is_some());
        best.or_else(|| ok.clone().find(|d| d.d.interface::<T>().is_some())).and_then(|d| d.d.interface::<T>().map(|t| (&d.d, t)))
    }

    fn kinds(&self) -> Vec<String> {
        let mut k = Vec::new();
        let has = |c: DeviceCapability| self.list.iter().any(|d| d.d.has_capability(c));
        if has(DeviceCapability::PointerAbsolute) {
            k.push("pointer".to_string());
        }
        if has(DeviceCapability::Touch) {
            k.push("touch".to_string());
        }
        if has(DeviceCapability::Keyboard) {
            k.push("keyboard".to_string());
        }
        k
    }

    fn regions(&self) -> Vec<Region> {
        let mut out: Vec<Region> = Vec::new();
        for d in &self.list {
            for r in d.d.regions() {
                let reg = Region {
                    rect: Rect { x: r.x as f64, y: r.y as f64, w: r.width as f64, h: r.height as f64 },
                    mapping_id: r.mapping_id.clone(),
                };
                if !out.contains(&reg) {
                    out.push(reg);
                }
            }
        }
        out
    }

    /// Sends one command. Returns false when no device can take it.
    fn send(&self, conn: &reis::event::Connection, cmd: &Cmd) -> bool {
        let serial = conn.serial();
        let dev = match cmd {
            Cmd::Motion(x, y) => self.pick::<ei::PointerAbsolute, ei::Button>().map(|(d, p)| {
                p.motion_absolute(*x, *y);
                d
            }),
            Cmd::Button(b, down) => self.pick::<ei::Button, ei::PointerAbsolute>().map(|(d, p)| {
                p.button(*b, if *down { ei::button::ButtonState::Press } else { ei::button::ButtonState::Released });
                d
            }),
            Cmd::Scroll(x, y) => self.pick::<ei::Scroll, ei::PointerAbsolute>().map(|(d, s)| {
                s.scroll(*x, *y);
                d
            }),
            Cmd::ScrollDiscrete(x, y) => self.pick::<ei::Scroll, ei::PointerAbsolute>().map(|(d, s)| {
                s.scroll_discrete(*x, *y);
                d
            }),
            Cmd::ScrollStop => self.pick::<ei::Scroll, ei::PointerAbsolute>().map(|(d, s)| {
                s.scroll_stop(1, 1, 0);
                d
            }),
            Cmd::Key(k, down) => self.pick::<ei::Keyboard, ei::Keyboard>().map(|(d, kb)| {
                kb.key(*k, if *down { ei::keyboard::KeyState::Press } else { ei::keyboard::KeyState::Released });
                d
            }),
            Cmd::TouchDown(id, x, y) => self.pick::<ei::Touchscreen, ei::Touchscreen>().map(|(d, t)| {
                t.down(*id, *x, *y);
                d
            }),
            Cmd::TouchMotion(id, x, y) => self.pick::<ei::Touchscreen, ei::Touchscreen>().map(|(d, t)| {
                t.motion(*id, *x, *y);
                d
            }),
            Cmd::TouchUp(id) => self.pick::<ei::Touchscreen, ei::Touchscreen>().map(|(d, t)| {
                t.up(*id);
                d
            }),
            Cmd::Close => None,
        };
        match dev {
            Some(d) => {
                d.device().frame(serial, now_us());
                true
            }
            None => false,
        }
    }
}

async fn run(host: Arc<Host>, mut rx: mpsc::UnboundedReceiver<Cmd>, gen: u64) {
    let r = connect_and_serve(&host, &mut rx, gen).await;
    host.input.finished(&host, gen, r);
}

async fn connect_and_serve(host: &Arc<Host>, rx: &mut mpsc::UnboundedReceiver<Cmd>, gen: u64) -> Result<(), String> {
    // Tests: talk to an EIS server on this socket instead of asking the portal.
    if let Some(path) = std::env::var_os("NEXUS_VD_TEST_EIS").filter(|p| !p.is_empty()) {
        log::warn!("NEXUS_VD_TEST_EIS is set: sending input to {path:?}, not to the desktop");
        let s = std::os::unix::net::UnixStream::connect(&path).map_err(|e| format!("test EIS socket: {e}"))?;
        return serve(host, rx, gen, std::os::fd::OwnedFd::from(s)).await;
    }
    let portal = tokio::time::timeout(PORTAL_TIMEOUT, open_portal(&host.data_dir))
        .await
        .map_err(|_| "Nobody answered the remote control dialog on the computer in time.".to_string())??;
    let fd = portal.fd.try_clone().map_err(|e| e.to_string())?;
    let result = serve(host, rx, gen, fd).await;
    let _ = portal.session.close().await;
    result
}

async fn serve(host: &Arc<Host>, rx: &mut mpsc::UnboundedReceiver<Cmd>, gen: u64, fd: std::os::fd::OwnedFd) -> Result<(), String> {
    let context = ei::Context::new(std::os::unix::net::UnixStream::from(fd)).map_err(|e| format!("libei: {e}"))?;
    let (conn, mut events) = tokio::time::timeout(Duration::from_secs(10), context.handshake_tokio("NEXUS Virtual Desktop", ei::handshake::ContextType::Sender))
        .await
        .map_err(|_| "The compositor didn't answer on the libei connection.".to_string())?
        .map_err(|e| format!("libei handshake failed: {e}"))?;
    let mut devs = Devices { list: Vec::new(), sequence: 0 };
    let mut announced = false;
    let mut dropped: u64 = 0;
    // Devices come shortly after the handshake; say "on" when the first one is resumed.
    loop {
        tokio::select! {
            ev = events.next() => {
                let ev = match ev {
                    None => return Err("The compositor closed the remote control connection.".into()),
                    Some(Err(e)) => return Err(format!("libei: {e}")),
                    Some(Ok(ev)) => ev,
                };
                match ev {
                    EiEvent::SeatAdded(s) => {
                        s.seat.bind_capabilities(
                            DeviceCapability::Pointer
                                | DeviceCapability::PointerAbsolute
                                | DeviceCapability::Keyboard
                                | DeviceCapability::Touch
                                | DeviceCapability::Scroll
                                | DeviceCapability::Button,
                        );
                    }
                    EiEvent::DeviceAdded(d) => {
                        log::info!("libei device {:?}: {:?}, regions {:?}", d.device.name(), d.device.device_type(), d.device.regions());
                        devs.list.push(Dev { d: d.device, resumed: false });
                        host.input.set_regions(gen, devs.regions());
                        if announced { host.input.set_devices(host, gen, devs.kinds()); }
                    }
                    EiEvent::DeviceRemoved(d) => {
                        devs.list.retain(|x| x.d != d.device);
                        host.input.set_regions(gen, devs.regions());
                        if announced { host.input.set_devices(host, gen, devs.kinds()); }
                    }
                    EiEvent::DeviceResumed(d) => {
                        if let Some(x) = devs.list.iter_mut().find(|x| x.d == d.device) {
                            x.resumed = true;
                            x.d.device().start_emulating(d.serial, devs.sequence);
                            devs.sequence = devs.sequence.wrapping_add(1);
                        }
                        if !announced {
                            announced = true;
                            host.input.ready(host, gen, devs.kinds());
                        }
                    }
                    EiEvent::DevicePaused(d) => {
                        if let Some(x) = devs.list.iter_mut().find(|x| x.d == d.device) {
                            x.resumed = false;
                        }
                    }
                    EiEvent::Disconnected(d) => {
                        return Err(format!("The compositor ended remote control ({:?}{}).", d.reason, d.explanation.map(|e| format!(": {e}")).unwrap_or_default()));
                    }
                    _ => {}
                }
                let _ = conn.flush();
            }
            cmd = rx.recv() => {
                let Some(cmd) = cmd else { return Ok(()) };
                if cmd == Cmd::Close {
                    return Ok(());
                }
                if !devs.send(&conn, &cmd) {
                    dropped += 1;
                    if dropped == 1 || dropped.is_multiple_of(500) {
                        log::info!("no libei device takes {cmd:?} ({dropped} dropped so far)");
                    }
                }
                // Send what is queued together.
                while let Ok(more) = rx.try_recv() {
                    if more == Cmd::Close {
                        let _ = conn.flush();
                        return Ok(());
                    }
                    devs.send(&conn, &more);
                }
                if let Err(e) = conn.flush() {
                    return Err(format!("libei: {e}"));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(name: &str, x: i64, y: i64, w: i64, h: i64, scale: f64, primary: bool) -> Output {
        Output {
            name: name.into(),
            enabled: true,
            connected: true,
            primary,
            x,
            y,
            width: w,
            height: h,
            scale,
            rotation: 1,
            kind: if name.starts_with("Virtual") { "virtual" } else { "physical" }.into(),
            ..Default::default()
        }
    }

    #[test]
    fn maps_onto_the_extra_display() {
        let o = vec![out("eDP-1", 0, 0, 2560, 1600, 1.25, true), out("Virtual-x", 2048, 0, 2388, 1668, 2.0, false)];
        let r = resolve(&Target::Output("Virtual-x".into()), &o, &[]).unwrap();
        assert_eq!(r, Rect { x: 2048.0, y: 0.0, w: 1194.0, h: 834.0 });
        assert_eq!(r.map(0.0, 0.0), (2048.0, 0.0));
        assert_eq!(r.map(0.5, 0.5), (2645.0, 417.0));
        // kept inside the screen
        assert_eq!(r.map(1.0, 1.0), (3241.5, 833.5));
        assert_eq!(r.map(-3.0, f64::NAN), (2048.0, 417.0));
    }

    #[test]
    fn mirrored_screen_by_position_then_primary() {
        let o = vec![out("eDP-1", 0, 0, 1920, 1080, 1.0, true), out("HDMI-A-1", 1920, 0, 2560, 1440, 1.0, false)];
        assert_eq!(resolve(&Target::Monitor(Some((1920, 0))), &o, &[]).unwrap().x, 1920.0);
        assert_eq!(resolve(&Target::Monitor(None), &o, &[]).unwrap().w, 1920.0);
        assert_eq!(resolve(&Target::Monitor(Some((5, 5))), &o, &[]).unwrap().x, 0.0);
        assert_eq!(resolve(&Target::Unknown, &o, &[]), None);
    }

    #[test]
    fn prefers_the_libei_region_of_that_screen() {
        let o = vec![out("eDP-1", 0, 0, 1920, 1080, 1.35, true), out("Virtual-x", 1423, 0, 2360, 1640, 2.0, false)];
        let regions = vec![
            Region { rect: Rect { x: 0.0, y: 0.0, w: 1422.0, h: 800.0 }, mapping_id: None },
            Region { rect: Rect { x: 1423.0, y: 0.0, w: 1180.0, h: 820.0 }, mapping_id: None },
        ];
        assert_eq!(resolve(&Target::Monitor(None), &o, &regions).unwrap().w, 1422.0);
        assert_eq!(resolve(&Target::Output("Virtual-x".into()), &o, &regions).unwrap().x, 1423.0);
    }

    #[test]
    fn falls_back_to_libei_regions() {
        let regions = vec![Region { rect: Rect { x: 1536.0, y: 0.0, w: 1180.0, h: 820.0 }, mapping_id: Some("Virtual-x".into()) }];
        assert_eq!(resolve(&Target::Output("Virtual-x".into()), &[], &regions).unwrap().x, 1536.0);
        assert_eq!(resolve(&Target::Monitor(None), &[], &regions).unwrap().w, 1180.0);
        assert_eq!(resolve(&Target::Output("other".into()), &[], &regions), None);
    }

    #[test]
    fn translates_and_lets_go() {
        let r = Some(Rect { x: 100.0, y: 0.0, w: 1000.0, h: 500.0 });
        let mut held = Held::default();
        let mut next = 1;
        let ev = |j: &str| -> Vec<InputEvent> { serde_json::from_str(j).unwrap() };
        let c = translate(
            ev(r#"[{"k":"move","x":0.5,"y":0.5},{"k":"button","b":0,"down":true},{"k":"button","b":0,"down":true},{"k":"key","code":"KeyA","down":true},{"k":"key","code":"KeyA","down":true},{"k":"touch","id":7,"phase":"down","x":0,"y":0}]"#),
            r,
            &mut held,
            &mut next,
        );
        assert_eq!(c, vec![Cmd::Motion(600.0, 250.0), Cmd::Button(0x110, true), Cmd::Key(30, true), Cmd::TouchDown(1, 100.0, 0.0)]);
        let mut c = translate(ev(r#"[{"k":"release"}]"#), r, &mut held, &mut next);
        c.sort_by_key(|c| format!("{c:?}"));
        assert_eq!(c, vec![Cmd::Button(0x110, false), Cmd::Key(30, false), Cmd::TouchUp(1)]);
        // nothing left to let go of; ups for things not held are dropped
        assert!(translate(ev(r#"[{"k":"release"},{"k":"button","b":0,"down":false},{"k":"touch","id":7,"phase":"up"}]"#), r, &mut held, &mut next).is_empty());
    }

    #[test]
    fn text_and_scrolling() {
        let mut held = Held::default();
        let mut next = 1;
        let c = translate(vec![InputEvent::Text { s: "Hi!é".into() }], None, &mut held, &mut next);
        assert_eq!(
            c,
            vec![
                Cmd::Key(42, true),
                Cmd::Key(35, true),
                Cmd::Key(35, false),
                Cmd::Key(42, false),
                Cmd::Key(23, true),
                Cmd::Key(23, false),
                Cmd::Key(42, true),
                Cmd::Key(2, true),
                Cmd::Key(2, false),
                Cmd::Key(42, false),
            ]
        );
        let c = translate(
            vec![InputEvent::Scroll { dx: 0.0, dy: 1.0, discrete: true }, InputEvent::Scroll { dx: 3.5, dy: -9e9, discrete: false }, InputEvent::Move { x: 0.5, y: 0.5 }],
            None,
            &mut held,
            &mut next,
        );
        assert_eq!(c, vec![Cmd::ScrollDiscrete(0, 120), Cmd::Scroll(3.5, -2000.0)]);
    }
}
