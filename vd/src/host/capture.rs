//! Screen capture and H.264 encoding.
//!
//! A real screen comes from the ScreenCast portal (xdg-desktop-portal-kde on Plasma):
//! the portal shows its own "share your screen" dialog on the computer the first time,
//! hands over a PipeWire stream, and gives a restore token so later sessions reuse the
//! same screen without asking again. The stream goes through GStreamer:
//!
//! ```text
//! pipewiresrc → videoscale → videoconvert → videorate → caps → queue → <H.264 encoder>
//!   → h264parse (SPS/PPS before every keyframe) → appsink
//! ```
//!
//! For development only, `NEXUS_VD_TEST_SOURCE=1` replaces the screen with GStreamer's
//! test pattern. It is labelled as such everywhere it shows up.

use crate::proto::{EncoderInfo, Target};
use gst::prelude::*;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// App ID the portal shows in its dialog (NEXUS Hub's desktop file).
pub const APP_ID: &str = "io.github.praneethashok14.nexus";

pub fn init() -> Result<(), String> {
    static INIT: OnceLock<Result<(), String>> = OnceLock::new();
    INIT.get_or_init(|| gst::init().map_err(|e| format!("GStreamer couldn't start: {e}"))).clone()
}

pub fn test_source() -> bool {
    std::env::var("NEXUS_VD_TEST_SOURCE").is_ok_and(|v| !v.is_empty() && v != "0")
}

// ---------- encoders ----------

struct Candidate {
    element: &'static str,
    label: &'static str,
    hardware: bool,
}

const CANDIDATES: [Candidate; 7] = [
    Candidate { element: "vah264enc", label: "VA-API (Intel/AMD GPU)", hardware: true },
    Candidate { element: "vah264lpenc", label: "VA-API low power (Intel GPU)", hardware: true },
    Candidate { element: "nvh264enc", label: "NVENC (NVIDIA GPU)", hardware: true },
    Candidate { element: "vaapih264enc", label: "VA-API, older plugin (Intel/AMD GPU)", hardware: true },
    Candidate { element: "x264enc", label: "x264 (CPU)", hardware: false },
    Candidate { element: "openh264enc", label: "OpenH264 (CPU)", hardware: false },
    Candidate { element: "v4l2h264enc", label: "V4L2 (ARM boards)", hardware: true },
];

fn probe_cache() -> &'static Mutex<Option<Vec<EncoderInfo>>> {
    static C: OnceLock<Mutex<Option<Vec<EncoderInfo>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(None))
}

/// Lists H.264 encoders and checks each installed one with a short test encode. The
/// result is cached; `fresh` probes again. Blocking (up to a few seconds).
pub fn encoders(fresh: bool) -> Result<Vec<EncoderInfo>, String> {
    init()?;
    if !fresh {
        if let Some(v) = probe_cache().lock().unwrap().clone() {
            return Ok(v);
        }
    }
    let mut out = Vec::new();
    for c in &CANDIDATES {
        let installed = gst::ElementFactory::find(c.element).is_some();
        if !installed {
            if c.element == "v4l2h264enc" || c.element == "vah264lpenc" {
                continue;
            }
            out.push(EncoderInfo {
                element: c.element.into(),
                label: c.label.into(),
                hardware: c.hardware,
                works: false,
                detail: format!("Not installed ({})", package_hint(c.element)),
            });
            continue;
        }
        let (works, detail) = match test_encode(c) {
            Ok(()) => (true, "Works".to_string()),
            Err(e) => (false, e),
        };
        out.push(EncoderInfo { element: c.element.into(), label: c.label.into(), hardware: c.hardware, works, detail });
    }
    *probe_cache().lock().unwrap() = Some(out.clone());
    Ok(out)
}

fn package_hint(element: &str) -> &'static str {
    match element {
        "x264enc" => "gst-plugins-ugly",
        "openh264enc" => "gst-plugins-bad + openh264",
        "vah264enc" | "vah264lpenc" | "nvh264enc" => "gst-plugins-bad",
        "vaapih264enc" => "gstreamer-vaapi",
        _ => "GStreamer plugin",
    }
}

fn test_encode(c: &Candidate) -> Result<(), String> {
    let fmt = if c.hardware { "NV12" } else { "I420" };
    let desc = format!(
        "videotestsrc num-buffers=10 ! video/x-raw,width=640,height=360,framerate=30/1 ! videoconvert ! video/x-raw,format={fmt} ! {} name=enc ! h264parse ! fakesink",
        c.element
    );
    let p = gst::parse::launch(&desc).map_err(|e| e.to_string())?;
    let p = p.downcast::<gst::Pipeline>().map_err(|_| "not a pipeline".to_string())?;
    if let Some(enc) = p.by_name("enc") {
        configure_encoder(&enc, c.element, 30, 1_000);
    }
    let res = run_to_eos(&p, Duration::from_secs(6));
    let _ = p.set_state(gst::State::Null);
    res
}

fn run_to_eos(p: &gst::Pipeline, timeout: Duration) -> Result<(), String> {
    p.set_state(gst::State::Playing).map_err(|_| "couldn't start".to_string())?;
    let bus = p.bus().ok_or("no bus")?;
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err("timed out".into());
        }
        let Some(msg) = bus.timed_pop(gst::ClockTime::from_mseconds(left.as_millis() as u64)) else { continue };
        match msg.view() {
            gst::MessageView::Eos(_) => return Ok(()),
            gst::MessageView::Error(e) => return Err(short_error(&e.error().to_string())),
            _ => {}
        }
    }
}

fn short_error(s: &str) -> String {
    let s = s.lines().next().unwrap_or(s);
    s.chars().take(160).collect()
}

/// Picks the encoder for `preference` ("auto" | "hardware" | "software").
pub fn pick_encoder(preference: &str) -> Result<EncoderInfo, String> {
    let all = encoders(false)?;
    let working = |hw: bool| all.iter().find(|e| e.works && e.hardware == hw).cloned();
    match preference {
        "hardware" => working(true).ok_or_else(|| {
            "No working GPU video encoder was found. Install gst-plugins-bad (VA-API/NVENC) or set Encoder to Automatic in NEXUS Hub → Virtual Desktop → Streaming.".into()
        }),
        "software" => working(false).ok_or_else(|| "No CPU H.264 encoder was found. Install gst-plugins-ugly (x264).".into()),
        _ => working(true).or_else(|| working(false)).ok_or_else(|| {
            "No H.264 encoder was found. Install gst-plugins-ugly (x264), or gst-plugins-bad for GPU encoding.".into()
        }),
    }
}

/// Sets a property if the element has it and the value fits; returns whether it did.
pub fn set(e: &gst::Element, name: &str, value: &str) -> bool {
    let Some(p) = e.find_property(name) else { return false };
    let Ok(v) = <gst::glib::Value as gst::prelude::GstValueExt>::deserialize(value, p.value_type()) else { return false };
    if !in_range(&p, &v) {
        return false;
    }
    e.set_property_from_value(name, &v);
    true
}

fn in_range(p: &gst::glib::ParamSpec, v: &gst::glib::Value) -> bool {
    use gst::glib::{ParamSpecInt, ParamSpecInt64, ParamSpecUInt, ParamSpecUInt64};
    if let Some(r) = p.downcast_ref::<ParamSpecUInt>() {
        return v.get::<u32>().is_ok_and(|x| x >= r.minimum() && x <= r.maximum());
    }
    if let Some(r) = p.downcast_ref::<ParamSpecInt>() {
        return v.get::<i32>().is_ok_and(|x| x >= r.minimum() && x <= r.maximum());
    }
    if let Some(r) = p.downcast_ref::<ParamSpecUInt64>() {
        return v.get::<u64>().is_ok_and(|x| x >= r.minimum() && x <= r.maximum());
    }
    if let Some(r) = p.downcast_ref::<ParamSpecInt64>() {
        return v.get::<i64>().is_ok_and(|x| x >= r.minimum() && x <= r.maximum());
    }
    true
}

/// Low-latency settings for each encoder. Bitrate in kbit/s.
pub fn configure_encoder(e: &gst::Element, element: &str, fps: u32, kbps: u32) {
    let gop = (fps * 2).to_string();
    match element {
        "x264enc" => {
            set(e, "tune", "zerolatency");
            set(e, "speed-preset", "ultrafast");
            set(e, "bframes", "0");
            set(e, "key-int-max", &gop);
            set(e, "b-adapt", "false");
            set(e, "vbv-buf-capacity", "200");
            set(e, "threads", "4");
        }
        "openh264enc" => {
            set(e, "rate-control", "bitrate");
            set(e, "complexity", "low");
            set(e, "gop-size", &gop);
            set(e, "usage-type", "screen");
        }
        "vah264enc" | "vah264lpenc" => {
            set(e, "rate-control", "cbr");
            set(e, "b-frames", "0");
            set(e, "key-int-max", &gop);
            set(e, "target-usage", "7");
        }
        "vaapih264enc" => {
            set(e, "rate-control", "cbr");
            set(e, "keyframe-period", &gop);
            set(e, "max-bframes", "0");
            set(e, "tune", "low-power");
        }
        "nvh264enc" => {
            set(e, "rc-mode", "cbr");
            set(e, "bframes", "0");
            set(e, "gop-size", &gop);
            set(e, "zerolatency", "true");
            set(e, "preset", "low-latency-hq");
        }
        _ => {}
    }
    set_bitrate(e, element, kbps);
}

pub fn set_bitrate(e: &gst::Element, element: &str, kbps: u32) {
    if element == "openh264enc" {
        set(e, "bitrate", &(kbps * 1000).to_string());
    } else {
        set(e, "bitrate", &kbps.to_string());
    }
}

// ---------- sources ----------

/// A screen shared through the portal. Dropping it closes the portal session.
pub struct PortalSource {
    proxy: ashpd::desktop::screencast::Screencast,
    session: ashpd::desktop::Session<ashpd::desktop::screencast::Screencast>,
    fd: OwnedFd,
    node: u32,
    serial: Option<u64>,
    pub size: Option<(u32, u32)>,
    /// Where the screen is on the desktop (logical pixels), when the portal says.
    pub position: Option<(i32, i32)>,
    pub label: String,
}

impl PortalSource {
    pub async fn close(self) {
        let _ = self.session.close().await;
        drop(self.proxy);
    }
}

pub enum Source {
    Portal(PortalSource),
    /// GStreamer's test pattern at this size (development only).
    Test((u32, u32)),
}

impl Source {
    pub fn label(&self) -> String {
        match self {
            Source::Portal(p) => p.label.clone(),
            Source::Test(_) => "Test pattern (NEXUS_VD_TEST_SOURCE is set)".into(),
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Source::Portal(_) => "portal",
            Source::Test(_) => "test",
        }
    }

    pub fn position(&self) -> Option<(i32, i32)> {
        match self {
            Source::Portal(p) => p.position,
            Source::Test(_) => None,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        match self {
            Source::Portal(p) => p.size.unwrap_or((1920, 1080)),
            Source::Test(s) => *s,
        }
    }
}

fn token_path(data_dir: &Path, virt: bool) -> std::path::PathBuf {
    data_dir.join(if virt { "screencast-virtual.token" } else { "screencast.token" })
}

pub fn has_token(data_dir: &Path, virt: bool) -> bool {
    token_path(data_dir, virt).exists()
}

pub fn forget_token(data_dir: &Path, virt: bool) {
    let _ = std::fs::remove_file(token_path(data_dir, virt));
}

/// Asks the ScreenCast portal for a screen (`virt` = false) or a new virtual screen
/// (`virt` = true: KWin creates an output that exists while the stream runs). The
/// first time this shows the system's screen-sharing dialog on the computer; with a
/// saved token it doesn't.
pub async fn open_portal(data_dir: &Path, virt: bool) -> Result<PortalSource, String> {
    use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
    use ashpd::desktop::PersistMode;

    let conn = ashpd::zbus::Connection::session()
        .await
        .map_err(|e| format!("Couldn't reach the session bus ({e}). Is the service running inside your desktop session?"))?;
    if let Ok(id) = ashpd::AppID::try_from(APP_ID) {
        if let Err(e) = ashpd::register_host_app_with_connection(conn.clone(), id).await {
            log::debug!("portal host registry: {e}");
        }
    }
    let proxy = Screencast::with_connection(conn).await.map_err(portal_error)?;
    let types = proxy.available_source_types().await.map_err(portal_error)?;
    let want = if virt { SourceType::VIRTUAL } else { SourceType::MONITOR };
    if !types.contains(want) {
        return Err(if virt {
            "The screen-sharing portal on this computer can't create virtual screens. It needs xdg-desktop-portal-kde from Plasma 6.".into()
        } else {
            "The screen-sharing portal on this computer can't share screens.".into()
        });
    }
    let cursors = proxy.available_cursor_modes().await.unwrap_or(CursorMode::empty());
    let cursor = if cursors.contains(CursorMode::EMBEDDED) { CursorMode::EMBEDDED } else { CursorMode::HIDDEN };
    let token = std::fs::read_to_string(token_path(data_dir, virt)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());

    let session = proxy.create_session(Default::default()).await.map_err(portal_error)?;
    proxy
        .select_sources(
            &session,
            SelectSourcesOptions::default()
                .set_cursor_mode(cursor)
                .set_sources(want)
                .set_multiple(false)
                .set_restore_token(token.as_deref())
                .set_persist_mode(PersistMode::ExplicitlyRevoked),
        )
        .await
        .map_err(portal_error)?
        .response()
        .map_err(portal_error)?;
    let streams = proxy.start(&session, None, Default::default()).await.map_err(portal_error)?.response().map_err(portal_error)?;
    if let Some(t) = streams.restore_token() {
        if let Err(e) = super::store::write_private(&token_path(data_dir, virt), t.as_bytes()) {
            log::warn!("couldn't save the screen-sharing token: {e}");
        }
    }
    let Some(stream) = streams.streams().first().cloned() else {
        let _ = session.close().await;
        return Err("No screen was chosen on the computer.".into());
    };
    let fd = proxy.open_pipe_wire_remote(&session, Default::default()).await.map_err(portal_error)?;
    let size = stream.size().filter(|(w, h)| *w > 0 && *h > 0).map(|(w, h)| (w as u32, h as u32));
    let what = if virt { "Virtual screen" } else { "Screen" };
    let label = match size {
        Some((w, h)) => format!("{what} {w}×{h}"),
        None => what.to_string(),
    };
    log::info!("portal stream: node {} serial {:?} size {:?}", stream.pipe_wire_node_id(), stream.pipewire_serial(), size);
    let position = stream.position();
    Ok(PortalSource { node: stream.pipe_wire_node_id(), serial: stream.pipewire_serial(), size, position, label, fd, proxy, session })
}

pub fn portal_error(e: ashpd::Error) -> String {
    use ashpd::desktop::ResponseError;
    match e {
        ashpd::Error::Response(ResponseError::Cancelled) => "Screen sharing was cancelled on the computer.".into(),
        ashpd::Error::PortalNotFound(_) => {
            "The screen-sharing portal isn't available. Install xdg-desktop-portal and xdg-desktop-portal-kde, then log in again.".into()
        }
        other => format!("Screen-sharing portal: {other}"),
    }
}

// ---------- pipeline ----------

pub struct Pipeline {
    pub pipeline: gst::Pipeline,
    pub encoder: gst::Element,
    pub encoder_name: String,
    pub caps: gst::Element,
    pub rate: gst::Element,
    pub sink: gst_app::AppSink,
}

/// Output size for a source size and target height: keeps the aspect ratio, never
/// upscales, even numbers.
pub fn output_size(src: (u32, u32), height: u32) -> (u32, u32) {
    let (sw, sh) = (src.0.max(2), src.1.max(2));
    let h = if height == 0 || height >= sh { sh } else { height };
    let w = ((sw as u64 * h as u64 + sh as u64 / 2) / sh as u64) as u32;
    (w.max(2) & !1, h.max(2) & !1)
}

fn make(name: &str) -> Result<gst::Element, String> {
    gst::ElementFactory::make(name).build().map_err(|_| format!("The GStreamer element {name} is missing."))
}

pub fn raw_caps(w: u32, h: u32, hardware: bool) -> gst::Caps {
    gst::Caps::builder("video/x-raw")
        .field("format", if hardware { "NV12" } else { "I420" })
        .field("width", w as i32)
        .field("height", h as i32)
        .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
        .build()
}

/// `ask_size`: for a virtual screen on Plasma 6.8+, the size to negotiate with KWin
/// (KWin resizes the virtual output to it).
pub fn build(source: &Source, enc: &EncoderInfo, size: (u32, u32), t: Target, ask_size: Option<(u32, u32)>) -> Result<Pipeline, String> {
    init()?;
    let pipeline = gst::Pipeline::with_name("nexus-vd-mirror");
    let src = match source {
        Source::Portal(p) => {
            let fd = unsafe { libc::fcntl(p.fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3) };
            if fd < 0 {
                return Err("Couldn't open the screen's PipeWire stream.".into());
            }
            let s = make("pipewiresrc")?;
            s.set_property("fd", fd);
            match p.serial {
                Some(serial) if s.find_property("target-object").is_some() => set(&s, "target-object", &serial.to_string()),
                _ => set(&s, "path", &p.node.to_string()),
            };
            set(&s, "do-timestamp", "true");
            // Static screens send no frames; resend the last one every second so new
            // viewers get a picture and keyframes keep coming.
            set(&s, "keepalive-time", "1000");
            set(&s, "always-copy", "true");
            s
        }
        Source::Test(_) => {
            let s = make("videotestsrc")?;
            set(&s, "is-live", "true");
            set(&s, "pattern", "smpte");
            set(&s, "do-timestamp", "true");
            s
        }
    };
    let mut chain: Vec<gst::Element> = vec![src];
    if let (Some((w, h)), Source::Portal(_)) = (ask_size, source) {
        let caps = make("capsfilter")?;
        caps.set_property("caps", gst::Caps::builder("video/x-raw").field("width", w as i32).field("height", h as i32).build());
        chain.push(caps);
    }
    if let Source::Test((w, h)) = source {
        let caps = make("capsfilter")?;
        caps.set_property("caps", gst::Caps::builder("video/x-raw").field("width", *w as i32).field("height", *h as i32).field("framerate", gst::Fraction::new(60, 1)).build());
        chain.push(caps);
        if let Ok(o) = make("timeoverlay") {
            set(&o, "font-desc", "Sans 48");
            set(&o, "halignment", "center");
            set(&o, "valignment", "center");
            chain.push(o);
        }
    }
    let scale = make("videoscale")?;
    set(&scale, "add-borders", "true");
    set(&scale, "n-threads", "4");
    let convert = make("videoconvert")?;
    set(&convert, "n-threads", "4");
    let rate = make("videorate")?;
    set(&rate, "drop-only", "true");
    set(&rate, "max-rate", &t.fps.to_string());
    let caps = make("capsfilter")?;
    caps.set_property("caps", raw_caps(size.0, size.1, enc.hardware));
    let queue = make("queue")?;
    set(&queue, "leaky", "downstream");
    set(&queue, "max-size-buffers", "2");
    set(&queue, "max-size-bytes", "0");
    set(&queue, "max-size-time", "0");
    let encoder = make(&enc.element)?;
    configure_encoder(&encoder, &enc.element, t.fps, t.kbps);
    let parse = make("h264parse")?;
    set(&parse, "config-interval", "-1");
    let out_caps = make("capsfilter")?;
    out_caps.set_property("caps", gst::Caps::builder("video/x-h264").field("stream-format", "byte-stream").field("alignment", "au").build());
    let sink = gst_app::AppSink::builder().sync(false).max_buffers(8).drop(true).build();
    chain.extend([scale, convert, rate.clone(), caps.clone(), queue, encoder.clone(), parse, out_caps, sink.clone().upcast()]);
    pipeline.add_many(&chain).map_err(|e| e.to_string())?;
    gst::Element::link_many(&chain).map_err(|_| "Couldn't connect the video pipeline (unsupported format?).".to_string())?;
    Ok(Pipeline { pipeline, encoder, encoder_name: enc.element.clone(), caps, rate, sink })
}

/// Asks the encoder for a keyframe as soon as possible.
pub fn force_keyframe(sink: &gst_app::AppSink) {
    let s = gst::Structure::builder("GstForceKeyUnit").field("all-headers", true).field("count", 0u32).build();
    sink.send_event(gst::event::CustomUpstream::new(s));
}

/// WebCodecs codec string from the SPS in an Annex B access unit, e.g. `avc1.64002A`.
pub fn codec_string(au: &[u8]) -> Option<String> {
    let mut i = 0;
    while i + 3 < au.len() {
        let start = if au[i..].starts_with(&[0, 0, 1]) {
            3
        } else if au[i..].starts_with(&[0, 0, 0, 1]) {
            4
        } else {
            i += 1;
            continue;
        };
        let n = i + start;
        if n + 3 < au.len() && au[n] & 0x1f == 7 {
            return Some(format!("avc1.{:02X}{:02X}{:02X}", au[n + 1], au[n + 2], au[n + 3]));
        }
        i = n;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_keep_aspect() {
        assert_eq!(output_size((2560, 1440), 720), (1280, 720));
        assert_eq!(output_size((1920, 1080), 0), (1920, 1080));
        assert_eq!(output_size((1280, 800), 1080), (1280, 800));
        assert_eq!(output_size((2880, 1800), 1080), (1728, 1080));
        assert_eq!(output_size((1366, 768), 720), (1280, 720));
    }

    #[test]
    fn codec_from_sps() {
        let au = [0, 0, 0, 1, 0x09, 0x10, 0, 0, 0, 1, 0x67, 0x64, 0x00, 0x2a, 0xac, 0, 0, 1, 0x68, 0xee];
        assert_eq!(codec_string(&au).as_deref(), Some("avc1.64002A"));
        assert_eq!(codec_string(&[0, 0, 1, 0x65, 1, 2, 3]), None);
    }
}
