//! Types shared by NEXUS Hub and `nexus-vd-host`.
//!
//! ## Local control API
//!
//! Unix socket at [`socket_path`] (directory 0700, socket 0600). The host serves only
//! processes of its own user (checked with `SO_PEERCRED`). One JSON object per line:
//!
//! ```text
//! → {"id":1,"cmd":"status","args":{}}
//! ← {"id":1,"ok":true,"data":{…}}
//! ← {"id":1,"ok":false,"error":"…"}
//! ```
//!
//! Commands: `configure` [`HostConfig`], `status` → [`Status`], `platform` →
//! `Vec<`[`Check`]`>`, `displays` → [`DisplaysReport`], `pair_start` → [`PairingInfo`],
//! `pair_cancel`, `pair_decide {id, accept}`, `device_rename {id, name}`,
//! `device_revoke {id}`, `device_disconnect {id}`, `device_allow_view {id, allow}`,
//! `device_allow_input {id, allow}`, `input_forget`,
//! `view_decide {id, decision}` ("once" | "always" | "decline"), `mirror_stop {conn?}`,
//! `mirror_quality {quality, session?}`, `mirror_forget_source`, `encoders` →
//! `Vec<`[`EncoderInfo`]`>`, `session_stop {id}`, `display_place {output, placement}`,
//! `device_placement {id, placement}`, `layout_save {name, entries?}` → [`Layout`],
//! `layout_apply {id}`, `layout_stop`, `layout_delete {id}`, `layout_rename {id, name}`,
//! `shutdown`, and `subscribe`, after which the connection only carries [`Event`] lines.
//!
//! ## Client protocol (remote devices)
//!
//! WSS at `/ws` on the host's port, JSON text frames tagged by `t`: see
//! [`ClientMsg`] and [`HostMsg`].
//!
//! While a device mirrors the screen, the host also sends binary frames, one H.264
//! access unit (Annex B, SPS/PPS before every keyframe) each, after a header of
//! [`FRAME_HEADER_LEN`] bytes: `[u8 type = 1][u8 flags, bit 0 = keyframe][u32 seq BE]
//! [u64 capture time in µs BE]`. [`HostMsg::MirrorStarted`] always comes right before
//! the first frame and again whenever the format changes.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

/// Default TCP port for the HTTPS/WSS server (LocalSend, used by NEXUS Drop, is 53317).
pub const DEFAULT_PORT: u16 = 53318;
/// Client protocol version.
pub const PROTO_VERSION: u32 = 1;
/// Length of the header in front of each binary video frame.
pub const FRAME_HEADER_LEN: usize = 14;
/// Binary frame type: H.264 video access unit.
pub const FRAME_VIDEO: u8 = 1;
/// mDNS service type announced by the host.
pub const MDNS_SERVICE: &str = "_nexus-vd._tcp.local.";

/// `$XDG_RUNTIME_DIR/nexus/vd.sock` (or `/run/user/<uid>/nexus/vd.sock`).
pub fn socket_path() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(|| {
        use std::os::unix::fs::MetadataExt;
        let uid = std::fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(0);
        PathBuf::from(format!("/run/user/{uid}"))
    });
    base.join("nexus").join("vd.sock")
}

// ---------- local API ----------

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Request {
    pub id: u64,
    pub cmd: String,
    #[serde(default)]
    pub args: Value,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Response {
    pub id: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub data: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Settings the Hub sends to the host. The Hub's settings store is the only place they
/// are kept; the host opens no network port before it receives them.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct HostConfig {
    pub port: u16,
    /// Name devices see. Empty = the computer's host name.
    pub name: String,
    /// Announce the host over mDNS (`_nexus-vd._tcp`).
    pub mdns: bool,
    #[serde(default)]
    pub stream: StreamConfig,
}

impl Default for HostConfig {
    fn default() -> Self {
        Self { port: DEFAULT_PORT, name: String::new(), mdns: true, stream: StreamConfig::default() }
    }
}

/// Streaming defaults, set in the Hub's Streaming tab.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct StreamConfig {
    /// Preset used when a device doesn't ask for one (see [`PRESETS`]).
    pub preset: String,
    /// "auto" (GPU encoder when one works, else CPU) | "hardware" | "software".
    pub encoder: String,
    /// Lower the bitrate when a device can't keep up, and raise it again later.
    pub adaptive: bool,
}

impl Default for StreamConfig {
    fn default() -> Self {
        Self { preset: "balanced".into(), encoder: "auto".into(), adaptive: true }
    }
}

/// A quality preset: frame height (0 = the screen's own), frames per second, bitrate.
#[derive(Serialize, Debug, Clone, Copy, PartialEq)]
pub struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    pub height: u32,
    pub fps: u32,
    pub kbps: u32,
}

pub const PRESETS: [Preset; 4] = [
    Preset { id: "battery", label: "Battery Saver", height: 720, fps: 30, kbps: 2_000 },
    Preset { id: "balanced", label: "Balanced", height: 1080, fps: 30, kbps: 6_000 },
    Preset { id: "quality", label: "High Quality", height: 0, fps: 60, kbps: 15_000 },
    Preset { id: "latency", label: "Low Latency", height: 720, fps: 60, kbps: 5_000 },
];

/// What a device asks for. `preset` is a [`PRESETS`] id, "custom" (uses the numbers)
/// or empty (the Hub's default).
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct Quality {
    pub preset: String,
    pub height: u32,
    pub fps: u32,
    pub kbps: u32,
}

/// The numbers a [`Quality`] comes to.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq)]
pub struct Target {
    /// Frame height; 0 = the screen's own.
    pub height: u32,
    pub fps: u32,
    pub kbps: u32,
}

impl Quality {
    /// The preset id this resolves to ("custom" for custom numbers).
    pub fn preset_id(&self, default: &str) -> String {
        let p = if self.preset.is_empty() { default } else { self.preset.as_str() };
        if p == "custom" || PRESETS.iter().any(|x| x.id == p) {
            p.to_string()
        } else {
            "balanced".into()
        }
    }

    /// Resolves the request to numbers, clamped to sane limits.
    pub fn target(&self, default: &str) -> Target {
        let id = self.preset_id(default);
        let t = match PRESETS.iter().find(|p| p.id == id) {
            Some(p) => Target { height: p.height, fps: p.fps, kbps: p.kbps },
            None => Target { height: self.height, fps: self.fps, kbps: self.kbps },
        };
        Target {
            height: if t.height == 0 { 0 } else { t.height.clamp(240, 2160) & !1 },
            fps: if t.fps == 0 { 30 } else { t.fps.clamp(5, 60) },
            kbps: if t.kbps == 0 { 6_000 } else { t.kbps.clamp(300, 50_000) },
        }
    }
}

/// An H.264 encoder GStreamer has on this computer.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct EncoderInfo {
    /// GStreamer element name, e.g. `vah264enc`.
    pub element: String,
    pub label: String,
    pub hardware: bool,
    /// Installed and passed a short test encode.
    pub works: bool,
    pub detail: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct Status {
    pub version: String,
    pub pid: u32,
    pub started_at: i64,
    pub configured: bool,
    pub config: HostConfig,
    pub listening: bool,
    pub listen_error: Option<String>,
    pub host_id: String,
    pub host_name: String,
    /// SHA-256 of the host's CA certificate, as space-separated hex pairs (like iOS shows).
    pub ca_fingerprint: String,
    /// `https://…` addresses clients can open.
    pub urls: Vec<String>,
    pub addresses: Vec<Address>,
    pub mdns: MdnsState,
    pub devices: Vec<DeviceInfo>,
    pub connections: Vec<ConnectionInfo>,
    pub pairing: Option<PairingInfo>,
    pub requests: Vec<PairRequestInfo>,
    /// Running capture sessions: the shared mirror of a real screen, and one per
    /// device used as an extra display.
    #[serde(default)]
    pub sessions: Vec<SessionInfo>,
    /// Why the last mirroring session ended, if it failed.
    #[serde(default)]
    pub mirror_error: Option<String>,
    /// Devices waiting for permission to view the screen.
    #[serde(default)]
    pub view_requests: Vec<ViewRequestInfo>,
    /// The screen chosen in the system dialog is remembered for next time.
    #[serde(default)]
    pub source_remembered: bool,
    /// "Virtual screen" was allowed in the system dialog and is remembered.
    #[serde(default)]
    pub virtual_remembered: bool,
    /// Plasma version, when known ("6.8"): resizable virtual displays need 6.8.
    #[serde(default)]
    pub plasma: Option<String>,
    /// Remote control (input from devices).
    #[serde(default)]
    pub input: InputStatus,
    #[serde(default)]
    pub layouts: Vec<Layout>,
    /// The layout in use: its devices start by themselves when they connect.
    #[serde(default)]
    pub active_layout: Option<String>,
}

/// Remote control through the RemoteDesktop portal (libei).
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct InputStatus {
    /// "off" | "starting" | "on" | "error"
    pub state: String,
    /// Why it isn't working, when it failed.
    pub error: Option<String>,
    /// Remote control was allowed in the system dialog and is remembered.
    pub remembered: bool,
    /// What the computer gave NEXUS: "pointer", "touch", "keyboard".
    pub devices: Vec<String>,
    /// Connections controlling the computer right now.
    pub conns: Vec<u64>,
}

/// Where an extra display sits, relative to another output.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct Placement {
    /// "right" | "left" | "above" | "below"
    pub side: String,
    /// KScreen output name, or "" for the primary output.
    pub relative_to: String,
    /// KWin scale for the virtual output; 0 = the device's own pixel ratio.
    pub scale: f64,
}

impl Default for Placement {
    fn default() -> Self {
        Self { side: "right".into(), relative_to: String::new(), scale: 0.0 }
    }
}

/// A saved setup: which devices do what.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Layout {
    pub id: String,
    pub name: String,
    pub entries: Vec<LayoutEntry>,
    pub created_at: i64,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct LayoutEntry {
    pub device: String,
    /// "mirror" | "extend"
    pub mode: String,
    pub quality: Quality,
    /// For "extend".
    pub placement: Placement,
}

/// A capture + encoder. The mirror session is shared by every device that shows the
/// screen; an extend session belongs to one device and its virtual display.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct SessionInfo {
    pub id: u64,
    /// "mirror" | "extend"
    pub kind: String,
    /// For "extend": the device and the KScreen output KWin created for it.
    pub device: Option<String>,
    pub device_name: String,
    pub output: Option<String>,
    /// "starting" (waiting for the system's screen-sharing dialog) | "running" |
    /// "idle" (no viewers; stops after a short while)
    pub state: String,
    /// "portal" (a real screen) | "test" (test pattern, for development only)
    pub source_kind: String,
    pub source: String,
    pub encoder: String,
    pub hardware: bool,
    pub preset: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// What the preset asks for.
    pub target_kbps: u32,
    /// What the encoder is set to now (lower than the target after adapting).
    pub bitrate_kbps: u32,
    /// Measured over the last second.
    pub measured_kbps: f64,
    pub measured_fps: f64,
    /// Time from a captured frame entering scaling/conversion to the encoded frame, averaged.
    pub encode_ms: f64,
    pub frames: u64,
    pub viewers: u32,
    pub started_at: i64,
}

/// A device's part of a mirroring session.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct ViewerInfo {
    /// "approval" (waiting for you in the Hub) | "starting" | "streaming"
    pub state: String,
    /// "mirror" | "extend"
    pub mode: String,
    pub session: Option<u64>,
    pub since: i64,
    /// Frames and kbit/s sent to this device over the last second.
    pub sent_fps: f64,
    pub sent_kbps: f64,
    /// Frames the host skipped because the device or network couldn't keep up.
    pub dropped: u64,
    /// What the device measured and reported.
    pub client: ClientStats,
}

/// Statistics a device measures while it shows the stream.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ClientStats {
    /// Frames decoded per second.
    pub fps: f64,
    /// Average time inside the decoder.
    pub decode_ms: f64,
    /// Average time from a frame arriving to it being drawn (decode included).
    pub display_ms: f64,
    pub decoded: u64,
    /// Frames the device skipped (decoder errors, falling behind).
    pub dropped: u64,
    pub kbps: f64,
    pub width: u32,
    pub height: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct ViewRequestInfo {
    pub id: String,
    /// "mirror" | "extend"
    #[serde(default)]
    pub mode: String,
    pub conn: u64,
    pub device: String,
    pub name: String,
    pub platform: String,
    pub address: String,
    pub received_at: i64,
    pub expires_at: i64,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct Address {
    pub interface: String,
    pub ip: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct MdnsState {
    pub active: bool,
    pub host_name: String,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    /// As reported by the device ("iOS", "Android", "Windows", …).
    pub platform: String,
    /// "phone" | "tablet" | "desktop" | "headset" | "unknown", as reported.
    pub form: String,
    pub paired_at: i64,
    pub last_seen: i64,
    pub last_address: String,
    /// Capabilities the device measured and reported (see [`ClientMsg::Hello`]).
    pub caps: Value,
    pub online: bool,
    /// May view the screen without asking each time.
    #[serde(default)]
    pub allow_view: bool,
    /// May control this computer (touch, mouse, keyboard) while it shows a screen.
    #[serde(default)]
    pub allow_input: bool,
    /// Where this device goes as an extra display.
    #[serde(default)]
    pub placement: Placement,
    /// The KScreen output of its extra display, while it shows one.
    #[serde(default)]
    pub display: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct ConnectionInfo {
    pub id: u64,
    /// "hello" (not identified yet) | "pairing" | "authenticated"
    pub state: String,
    pub device: Option<String>,
    pub name: String,
    pub platform: String,
    pub address: String,
    pub since: i64,
    /// Last round-trip time measured by the host (ping → pong over the WSS link).
    pub rtt_ms: Option<f64>,
    /// Smoothed round-trip time.
    pub rtt_avg_ms: Option<f64>,
    pub caps: Value,
    #[serde(default)]
    pub mirror: Option<ViewerInfo>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct PairingInfo {
    /// The code as typed (10 characters).
    pub code: String,
    /// The code grouped for reading, e.g. `ABCDE-FGHJK`.
    pub display_code: String,
    pub expires_at: i64,
    /// Links with the code in the fragment, first = best guess.
    pub urls: Vec<String>,
    /// QR code of `urls[0]` as an SVG document.
    pub qr_svg: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct PairRequestInfo {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub form: String,
    pub address: String,
    /// 6-digit number shown on both screens.
    pub check: String,
    pub caps: Value,
    pub received_at: i64,
    pub expires_at: i64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Check {
    pub id: String,
    pub label: String,
    /// "ok" | "warn" | "missing" | "info"
    pub state: String,
    pub detail: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct DisplaysReport {
    /// Where the data came from ("kscreen-doctor").
    pub source: String,
    pub error: Option<String>,
    pub outputs: Vec<Output>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct Output {
    pub id: i64,
    pub name: String,
    pub enabled: bool,
    pub connected: bool,
    pub primary: bool,
    pub x: i64,
    pub y: i64,
    /// Current mode in device pixels.
    pub width: i64,
    pub height: i64,
    pub scale: f64,
    /// KScreen rotation: 1 none, 2 left, 4 inverted, 8 right.
    pub rotation: i64,
    pub refresh: f64,
    /// "physical" or "virtual" (from the output name KWin gives virtual outputs).
    pub kind: String,
    pub modes: Vec<String>,
    /// KScreen id of the output this one copies ("Replica of"), 0 for none.
    #[serde(default)]
    pub replica_of: i64,
}

/// Lines sent on a `subscribe` connection.
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// Something in [`Status`] changed; fetch it again.
    Changed,
    /// A device asks to pair and waits for the user.
    PairRequest(PairRequestInfo),
    /// A paired device asks to view the screen.
    ViewRequest(ViewRequestInfo),
}

// ---------- client protocol ----------

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct ClientInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub form: String,
    #[serde(default)]
    pub ua: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ClientMsg {
    /// First message. `caps` are measured by the client (screen, input, decoders…).
    Hello {
        proto: u32,
        #[serde(default)]
        client: ClientInfo,
        #[serde(default)]
        caps: Value,
    },
    /// Pair with the one-time code from the Hub.
    Pair { code: String, name: String },
    /// Reconnect as a paired device.
    Auth { device: String, secret: String },
    Ping { n: u64 },
    Pong { n: u64 },
    /// Updated capabilities (battery, orientation…).
    Caps { caps: Value },
    /// Start showing the computer's screen (`mode` "mirror", the default) or become an
    /// extra display (`mode` "extend", `width`×`height` device pixels, `scale` = the
    /// device's pixel ratio).
    MirrorStart {
        #[serde(default)]
        quality: Quality,
        #[serde(default)]
        mode: String,
        #[serde(default)]
        width: u32,
        #[serde(default)]
        height: u32,
        #[serde(default)]
        scale: f64,
    },
    MirrorStop {},
    /// Change quality while mirroring.
    MirrorQuality { quality: Quality },
    /// The decoder lost track; send a keyframe soon.
    KeyframeRequest {},
    /// Measured on the device, about once a second.
    Stats { stats: ClientStats },
    /// Control the computer from this device while it shows a screen (needs "Can
    /// control this computer" in NEXUS Hub). Answered with [`HostMsg::InputState`].
    InputStart {},
    InputStop {},
    /// Input, in order. Positions are 0–1 across the picture of the screen this device
    /// shows; the host maps them onto that screen.
    Input { ev: Vec<InputEvent> },
}

/// One input event from a device (see [`ClientMsg::Input`]).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "k", rename_all = "snake_case")]
pub enum InputEvent {
    /// Pointer to a position.
    Move { x: f64, y: f64 },
    /// Mouse button as in DOM `MouseEvent.button`: 0 left, 1 middle, 2 right, 3 back, 4 forward.
    Button { b: u8, down: bool },
    /// Scrolling: `discrete` = wheel clicks (1 per notch), else logical pixels.
    Scroll {
        dx: f64,
        dy: f64,
        #[serde(default)]
        discrete: bool,
    },
    /// The end of a smooth scroll (fingers lifted).
    ScrollStop {},
    /// A key by DOM `KeyboardEvent.code` (its position, so the computer's layout applies).
    Key { code: String, down: bool },
    /// Text typed on an on-screen keyboard; sent as key presses.
    Text { s: String },
    /// A touch point: `phase` "down" | "move" | "up" | "cancel".
    Touch {
        id: u32,
        phase: String,
        #[serde(default)]
        x: f64,
        #[serde(default)]
        y: f64,
    },
    /// Let go of every key, button and touch this device holds.
    Release {},
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct HostInfo {
    pub id: String,
    pub name: String,
    pub ca_fingerprint: String,
}

/// What the host can do for clients right now.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct Features {
    pub mirror: bool,
    /// Can become an extra display.
    pub extend: bool,
    pub input: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum HostMsg {
    Hello { proto: u32, host: HostInfo, features: Features },
    /// The pairing request waits for the user on the computer.
    PairWait { check: String, expires_at: i64 },
    Paired { device: String, secret: String, name: String },
    Welcome { device: String, name: String },
    Denied { reason: String },
    Ping { n: u64 },
    Pong { n: u64 },
    Revoked {},
    Error { code: String, message: String },
    /// Mirroring waits: `stage` is "approval" (for you in NEXUS Hub) or "screen" (the
    /// system's screen-sharing dialog on the computer).
    MirrorWait { stage: String, message: String },
    /// Format of the frames that follow. Configure the decoder with `codec`.
    MirrorStarted { stream: StreamInfo },
    /// Host-side numbers, about once a second.
    MirrorStats { fps: f64, kbps: f64, encode_ms: f64, bitrate_kbps: u32, dropped: u64 },
    MirrorStopped { reason: String },
    MirrorError { code: String, message: String },
    /// NEXUS Hub asks the device to start (a layout was applied).
    Start { mode: String, quality: Quality },
    /// Control of the computer from this device: `state` "on", "off", "waiting" (the
    /// system's remote control dialog on the computer), "denied" (not allowed in NEXUS
    /// Hub) or "error". `message` says what to do, for people.
    InputState { state: String, message: String },
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct StreamInfo {
    /// WebCodecs codec string, e.g. `avc1.64002A`.
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub preset: String,
    pub encoder: String,
    pub hardware: bool,
    pub source: String,
    /// "portal" | "test"
    pub source_kind: String,
    /// "mirror" | "extend"
    #[serde(default)]
    pub mode: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_messages_round_trip() {
        let m: ClientMsg = serde_json::from_str(r#"{"t":"pair","code":"ABC","name":"iPad"}"#).unwrap();
        assert!(matches!(m, ClientMsg::Pair { ref code, .. } if code == "ABC"));
        let h: ClientMsg = serde_json::from_str(r#"{"t":"hello","proto":1}"#).unwrap();
        assert!(matches!(h, ClientMsg::Hello { proto: 1, .. }));
        let s = serde_json::to_string(&HostMsg::Revoked {}).unwrap();
        assert_eq!(s, r#"{"t":"revoked"}"#);
        let i: ClientMsg = serde_json::from_str(r#"{"t":"input","ev":[{"k":"move","x":0.5,"y":0.25},{"k":"button","b":0,"down":true},{"k":"touch","id":3,"phase":"up"},{"k":"scroll","dx":0,"dy":-2,"discrete":true}]}"#).unwrap();
        let ClientMsg::Input { ev } = i else { panic!() };
        assert_eq!(ev[0], InputEvent::Move { x: 0.5, y: 0.25 });
        assert_eq!(ev[2], InputEvent::Touch { id: 3, phase: "up".into(), x: 0.0, y: 0.0 });
        let e = serde_json::to_string(&Event::Changed).unwrap();
        assert_eq!(e, r#"{"event":"changed"}"#);
    }

    #[test]
    fn presets_resolve() {
        let q = Quality::default();
        assert_eq!(q.target("battery"), Target { height: 720, fps: 30, kbps: 2_000 });
        assert_eq!(q.target("nonsense"), Target { height: 1080, fps: 30, kbps: 6_000 });
        let c = Quality { preset: "custom".into(), height: 99_999, fps: 240, kbps: 1 };
        assert_eq!(c.target("balanced"), Target { height: 2160, fps: 60, kbps: 300 });
        let m: ClientMsg = serde_json::from_str(r#"{"t":"mirror_start"}"#).unwrap();
        assert!(matches!(m, ClientMsg::MirrorStart { .. }));
        let old: HostConfig = serde_json::from_str(r#"{"port":53318,"name":"","mdns":true}"#).unwrap();
        assert_eq!(old.stream, StreamConfig::default());
    }

    #[test]
    fn socket_under_runtime_dir() {
        assert!(socket_path().ends_with("nexus/vd.sock"));
    }
}
