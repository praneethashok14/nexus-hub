//! Screen mirroring: one shared capture + encoder, any number of viewing devices.
//!
//! - A device asks with `mirror_start`. Unless it is allowed to view without asking,
//!   the Hub shows a request (Allow once / Always / Decline).
//! - The first viewer starts the capture (the portal may show its dialog on the
//!   computer). Later viewers join the running stream at the next keyframe.
//! - Each viewer has a small queue. When it fills up (slow network or device), frames
//!   are skipped until the next keyframe and the encoder is asked for one, so a slow
//!   device catches up instead of falling further behind. With adaptive quality on,
//!   the bitrate steps down while that happens and back up once it stops.
//! - When the last viewer leaves, the capture keeps running for [`LINGER`] so a quick
//!   reconnect (a phone waking up, a page reload) resumes at once.

use super::capture::{self, Source};
use super::{now_ms, random_id, Host, Out};
use crate::proto::{
    ClientStats, Event, HostMsg, MirrorInfo, Quality, StreamInfo, Target, ViewRequestInfo, ViewerInfo, FRAME_HEADER_LEN,
    FRAME_VIDEO,
};
use gst::prelude::*;
use hyper::body::Bytes;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// How long the capture keeps running with nobody watching.
pub const LINGER: Duration = Duration::from_secs(30);
/// How long a viewing request waits for an answer in the Hub.
const REQUEST_TTL: Duration = Duration::from_secs(90);
/// After "Allow once", a device that drops off may resume without asking for this long.
const GRANT_GRACE: Duration = Duration::from_secs(120);
/// Frames queued per viewer before the host starts skipping.
pub const VIEWER_QUEUE: usize = 6;
/// Longest wait for the portal (the user may be choosing a screen).
const PORTAL_TIMEOUT: Duration = Duration::from_secs(180);

/// What goes down a viewer's video queue, in order.
pub enum Video {
    Started(StreamInfo),
    Frame(Bytes),
}

struct Viewer {
    device: String,
    name: String,
    platform: String,
    address: String,
    /// Waiting for approval under this request id.
    request: Option<String>,
    tx: mpsc::UnboundedSender<Out>,
    video: mpsc::Sender<Video>,
    need_key: bool,
    sent_info: Option<StreamInfo>,
    since: i64,
    tick_frames: u64,
    tick_bytes: u64,
    sent_fps: f64,
    sent_kbps: f64,
    dropped: u64,
    client: ClientStats,
    /// What the device asked for (applied when it's let in).
    quality: Quality,
}

struct Request {
    conn: u64,
    received_at: i64,
    expires: Instant,
    expires_at: i64,
}

struct Session {
    id: u64,
    running: bool,
    pipe: Option<capture::Pipeline>,
    source: Option<Source>,
    source_size: (u32, u32),
    info: StreamInfo,
    target: Target,
    bitrate: u32,
    started_at: i64,
    frames: u64,
    tick_frames: u64,
    tick_bytes: u64,
    measured_fps: f64,
    measured_kbps: f64,
    encode_ms: f64,
    seq: u32,
    drops: u64,
    calm_ticks: u32,
    last_key_request: Option<Instant>,
    bus_stop: Arc<AtomicBool>,
}

#[derive(Default)]
struct State {
    viewers: HashMap<u64, Viewer>,
    session: Option<Session>,
    quality: Quality,
    last_error: Option<String>,
    /// device → None while its granted connection is open, Some(until) afterwards.
    grants: HashMap<String, Option<Instant>>,
    requests: HashMap<String, Request>,
    idle_since: Option<Instant>,
    next_session: u64,
    ticks: u64,
}

#[derive(Default)]
pub struct Mirror {
    st: Mutex<State>,
}

/// Arguments for [`Mirror::request`].
pub struct Join {
    pub conn: u64,
    pub device: String,
    pub name: String,
    pub platform: String,
    pub address: String,
    pub tx: mpsc::UnboundedSender<Out>,
    pub video: mpsc::Sender<Video>,
    pub quality: Quality,
}

fn send(tx: &mpsc::UnboundedSender<Out>, m: HostMsg) {
    let _ = tx.send(Out::Msg(m));
}

impl Mirror {
    // ----- status -----

    pub fn info(&self) -> Option<MirrorInfo> {
        let st = self.st.lock().unwrap();
        let s = st.session.as_ref()?;
        let viewers = st.viewers.values().filter(|v| v.request.is_none()).count() as u32;
        Some(MirrorInfo {
            state: if !s.running {
                "starting".into()
            } else if viewers == 0 {
                "idle".into()
            } else {
                "running".into()
            },
            source_kind: s.info.source_kind.clone(),
            source: s.info.source.clone(),
            encoder: s.info.encoder.clone(),
            hardware: s.info.hardware,
            preset: s.info.preset.clone(),
            width: s.info.width,
            height: s.info.height,
            fps: s.target.fps,
            target_kbps: s.target.kbps,
            bitrate_kbps: s.bitrate,
            measured_kbps: s.measured_kbps,
            measured_fps: s.measured_fps,
            encode_ms: s.encode_ms,
            frames: s.frames,
            viewers,
            started_at: s.started_at,
        })
    }

    pub fn last_error(&self) -> Option<String> {
        self.st.lock().unwrap().last_error.clone()
    }

    pub fn viewer_info(&self, conn: u64) -> Option<ViewerInfo> {
        let st = self.st.lock().unwrap();
        let v = st.viewers.get(&conn)?;
        let running = st.session.as_ref().is_some_and(|s| s.running);
        Some(ViewerInfo {
            state: if v.request.is_some() {
                "approval".into()
            } else if running && v.sent_info.is_some() {
                "streaming".into()
            } else {
                "starting".into()
            },
            since: v.since,
            sent_fps: v.sent_fps,
            sent_kbps: v.sent_kbps,
            dropped: v.dropped,
            client: v.client.clone(),
        })
    }

    pub fn requests(&self) -> Vec<ViewRequestInfo> {
        let st = self.st.lock().unwrap();
        let mut v: Vec<ViewRequestInfo> = st.requests.iter().filter_map(|(id, r)| request_info(&st, id, r)).collect();
        v.sort_by_key(|r| r.received_at);
        v
    }

    pub fn active(&self) -> bool {
        let st = self.st.lock().unwrap();
        st.session.is_some() || !st.viewers.is_empty()
    }

    // ----- viewers -----

    /// A signed-in device asks to view the screen.
    pub fn request(&self, host: &Arc<Host>, j: Join, allowed_always: bool) {
        let mut st = self.st.lock().unwrap();
        if let Some(old) = st.viewers.get(&j.conn) {
            if old.request.is_some() {
                return; // already waiting
            }
            // Already viewing: treat as a quality change + fresh keyframe.
            drop(st);
            self.set_quality(j.quality);
            self.keyframe(j.conn);
            return;
        }
        let granted = allowed_always
            || match st.grants.get(&j.device) {
                Some(None) => true,
                Some(Some(until)) => *until > Instant::now(),
                None => false,
            };
        let mut v = Viewer {
            device: j.device.clone(),
            name: j.name.clone(),
            platform: j.platform,
            address: j.address,
            request: None,
            tx: j.tx,
            video: j.video,
            need_key: true,
            sent_info: None,
            since: now_ms(),
            tick_frames: 0,
            tick_bytes: 0,
            sent_fps: 0.0,
            sent_kbps: 0.0,
            dropped: 0,
            client: ClientStats::default(),
            quality: j.quality.clone(),
        };
        if !granted {
            let id = random_id(8);
            let r = Request {
                conn: j.conn,
                received_at: now_ms(),
                expires: Instant::now() + REQUEST_TTL,
                expires_at: now_ms() + REQUEST_TTL.as_millis() as i64,
            };
            v.request = Some(id.clone());
            send(
                &v.tx,
                HostMsg::MirrorWait { stage: "approval".into(), message: "Waiting for you to allow this on the computer (NEXUS Hub).".into() },
            );
            st.viewers.insert(j.conn, v);
            let info = request_info(&st, &id, &r);
            st.requests.insert(id, r);
            drop(st);
            log::info!("{} asks to view the screen", j.name);
            if let Some(i) = info {
                let _ = host.events.send(Event::ViewRequest(i));
            }
            host.changed();
            return;
        }
        st.grants.insert(j.device, None);
        let running = st.session.is_some();
        let change = !j.quality.preset.is_empty() && j.quality != st.quality;
        if !running || change {
            st.quality = j.quality.clone();
        }
        st.viewers.insert(j.conn, v);
        drop(st);
        // One stream for everyone: the most recent choice applies to all viewers.
        if running && change {
            self.set_quality(j.quality);
        }
        log::info!("{} started viewing the screen", j.name);
        self.ensure_running(host);
        host.changed();
    }

    /// The Hub's answer to a viewing request.
    pub fn decide(&self, host: &Arc<Host>, id: &str, decision: &str) -> Result<(), String> {
        let mut st = self.st.lock().unwrap();
        let r = st.requests.remove(id).ok_or("This request is no longer waiting.")?;
        let Some(v) = st.viewers.get_mut(&r.conn) else {
            return Err("The device has disconnected.".into());
        };
        let device = v.device.clone();
        match decision {
            "once" | "always" => {
                v.request = None;
                v.need_key = true;
                let q = v.quality.clone();
                st.grants.insert(device.clone(), None);
                let running = st.session.is_some();
                let change = !q.preset.is_empty() && q != st.quality;
                if !running || change {
                    st.quality = q.clone();
                }
                drop(st);
                if running && change {
                    self.set_quality(q);
                }
                if decision == "always" {
                    let mut s = host.store.lock().unwrap();
                    if let Some(d) = s.get_mut(&device) {
                        d.allow_view = true;
                    }
                    s.save()?;
                }
                self.ensure_running(host);
            }
            _ => {
                let v = st.viewers.remove(&r.conn).unwrap();
                send(&v.tx, HostMsg::MirrorError { code: "declined".into(), message: "Viewing the screen was declined on the computer.".into() });
                drop(st);
            }
        }
        host.changed();
        Ok(())
    }

    /// The device stopped viewing (`by_hub`: stopped from NEXUS Hub).
    pub fn stop_viewer(&self, conn: u64, reason: Option<&str>) -> bool {
        let mut st = self.st.lock().unwrap();
        let Some(v) = st.viewers.remove(&conn) else { return false };
        if let Some(r) = &v.request {
            st.requests.remove(r);
        }
        if let Some(reason) = reason {
            send(&v.tx, HostMsg::MirrorStopped { reason: reason.into() });
        }
        true
    }

    /// The connection closed.
    pub fn disconnected(&self, conn: u64, device: Option<&str>) {
        let mut st = self.st.lock().unwrap();
        if let Some(v) = st.viewers.remove(&conn) {
            if let Some(r) = &v.request {
                st.requests.remove(r);
            }
        }
        if let Some(d) = device {
            let still_here = st.viewers.values().any(|v| v.device == d);
            if !still_here {
                if let Some(g) = st.grants.get_mut(d) {
                    *g = Some(Instant::now() + GRANT_GRACE);
                }
            }
        }
    }

    /// The device was removed: forget its grants and stop its streams.
    pub fn forget_device(&self, device: &str) {
        let mut st = self.st.lock().unwrap();
        st.grants.remove(device);
        let conns: Vec<u64> = st.viewers.iter().filter(|(_, v)| v.device == device).map(|(k, _)| *k).collect();
        for c in conns {
            if let Some(v) = st.viewers.remove(&c) {
                if let Some(r) = &v.request {
                    st.requests.remove(r);
                }
            }
        }
    }

    pub fn client_stats(&self, conn: u64, stats: ClientStats) {
        if let Some(v) = self.st.lock().unwrap().viewers.get_mut(&conn) {
            v.client = stats;
        }
    }

    /// A viewer's decoder needs a keyframe.
    pub fn keyframe(&self, conn: u64) {
        let mut st = self.st.lock().unwrap();
        if let Some(v) = st.viewers.get_mut(&conn) {
            v.need_key = true;
        }
        if let Some(s) = st.session.as_mut() {
            request_key(s, true);
        }
    }

    // ----- session -----

    /// Changes the stream's quality (shared by all viewers).
    pub fn set_quality(&self, q: Quality) {
        let mut st = self.st.lock().unwrap();
        st.quality = q.clone();
        let Some(s) = st.session.as_mut() else { return };
        let Some(p) = s.pipe.as_ref() else { return };
        let t = q.target(&s.info.preset_default());
        let preset = q.preset_id(&s.info.preset_default());
        let size = capture::output_size(s.source_size, t.height);
        if size != (s.info.width, s.info.height) || t.fps != s.target.fps {
            p.caps.set_property("caps", capture::raw_caps(size.0, size.1, s.info.hardware));
            capture::set(&p.rate, "max-rate", &t.fps.to_string());
            let gop = (t.fps * 2).to_string();
            capture::set(&p.encoder, "key-int-max", &gop);
            capture::set(&p.encoder, "gop-size", &gop);
            capture::set(&p.encoder, "keyframe-period", &gop);
        }
        capture::set_bitrate(&p.encoder, &p.encoder_name, t.kbps);
        log::info!("mirror quality → {preset}: {}×{} {} fps {} kbit/s", size.0, size.1, t.fps, t.kbps);
        s.target = t;
        s.bitrate = t.kbps;
        s.calm_ticks = 0;
        s.info.width = size.0;
        s.info.height = size.1;
        s.info.fps = t.fps;
        s.info.bitrate_kbps = t.kbps;
        s.info.preset = preset;
        request_key(s, true);
    }

    fn ensure_running(&self, host: &Arc<Host>) {
        let mut st = self.st.lock().unwrap();
        st.idle_since = None;
        if let Some(s) = st.session.as_mut() {
            if s.running {
                request_key(s, true);
            }
            return;
        }
        st.next_session += 1;
        let id = st.next_session;
        st.last_error = None;
        st.session = Some(Session {
            id,
            running: false,
            pipe: None,
            source: None,
            source_size: (0, 0),
            info: StreamInfo::default(),
            target: Target::default(),
            bitrate: 0,
            started_at: now_ms(),
            frames: 0,
            tick_frames: 0,
            tick_bytes: 0,
            measured_fps: 0.0,
            measured_kbps: 0.0,
            encode_ms: 0.0,
            seq: 0,
            drops: 0,
            calm_ticks: 0,
            last_key_request: None,
            bus_stop: Arc::new(AtomicBool::new(false)),
        });
        drop(st);
        let host = host.clone();
        tokio::spawn(async move {
            let r = start(&host, id).await;
            if let Err(e) = r {
                log::warn!("mirroring failed to start: {e}");
                host.mirror.fail(&host, id, &e, "start_failed").await;
            }
            host.changed();
        });
    }

    /// Ends session `id` with an error sent to every viewer.
    pub async fn fail(&self, host: &Arc<Host>, id: u64, message: &str, code: &str) {
        let (s, viewers) = {
            let mut st = self.st.lock().unwrap();
            if st.session.as_ref().map(|s| s.id) != Some(id) {
                return;
            }
            st.last_error = Some(message.to_string());
            let viewers: Vec<Viewer> = {
                let ids: Vec<u64> = st.viewers.iter().filter(|(_, v)| v.request.is_none()).map(|(k, _)| *k).collect();
                ids.into_iter().filter_map(|k| st.viewers.remove(&k)).collect()
            };
            (st.session.take(), viewers)
        };
        for v in viewers {
            send(&v.tx, HostMsg::MirrorError { code: code.into(), message: message.into() });
        }
        if let Some(s) = s {
            teardown(s).await;
        }
        host.changed();
    }

    /// Stops everything (from the Hub, or when the service quits).
    pub async fn stop_all(&self, reason: &str) {
        let (s, viewers) = {
            let mut st = self.st.lock().unwrap();
            st.requests.clear();
            let v: Vec<Viewer> = st.viewers.drain().map(|(_, v)| v).collect();
            (st.session.take(), v)
        };
        for v in viewers {
            send(&v.tx, HostMsg::MirrorStopped { reason: reason.into() });
        }
        if let Some(s) = s {
            teardown(s).await;
        }
    }

    /// Once a second: statistics, adaptive bitrate, timeouts, idle shutdown.
    pub async fn tick(&self, host: &Arc<Host>, adaptive: bool) {
        let mut expired: Vec<mpsc::UnboundedSender<Out>> = Vec::new();
        let mut stop: Option<Session> = None;
        let mut changed = false;
        {
            let mut st = self.st.lock().unwrap();
            st.ticks += 1;
            let even_tick = st.ticks.is_multiple_of(2);
            let now = Instant::now();
            // Requests nobody answered.
            let gone: Vec<String> = st.requests.iter().filter(|(_, r)| r.expires <= now).map(|(k, _)| k.clone()).collect();
            for id in gone {
                if let Some(r) = st.requests.remove(&id) {
                    if let Some(v) = st.viewers.remove(&r.conn) {
                        expired.push(v.tx);
                    }
                    changed = true;
                }
            }
            st.grants.retain(|_, g| g.is_none_or(|t| t > now));

            let active = st.viewers.values().filter(|v| v.request.is_none()).count();
            if let Some(s) = st.session.as_mut() {
                changed = true;
                s.measured_fps = s.tick_frames as f64;
                s.measured_kbps = (s.tick_bytes as f64 * 8.0 / 1000.0).round();
                s.tick_frames = 0;
                s.tick_bytes = 0;
                // Adaptive bitrate, every 2 s.
                if adaptive && s.running && even_tick {
                    if let Some(p) = s.pipe.as_ref() {
                        if s.drops > 0 {
                            let floor = (s.target.kbps / 4).max(300);
                            let next = ((s.bitrate as f64 * 0.75) as u32).max(floor);
                            if next < s.bitrate {
                                log::info!("viewers fall behind: bitrate {} → {next} kbit/s", s.bitrate);
                                s.bitrate = next;
                                capture::set_bitrate(&p.encoder, &p.encoder_name, next);
                            }
                            s.calm_ticks = 0;
                        } else if s.bitrate < s.target.kbps {
                            s.calm_ticks += 1;
                            if s.calm_ticks >= 4 {
                                let next = ((s.bitrate as f64 * 1.15) as u32).min(s.target.kbps);
                                s.bitrate = next;
                                capture::set_bitrate(&p.encoder, &p.encoder_name, next);
                                s.calm_ticks = 0;
                            }
                        }
                        s.drops = 0;
                    }
                }
                s.info.bitrate_kbps = s.bitrate;
            }
            let (fps, kbps, enc_ms, bitrate) =
                st.session.as_ref().map(|s| (s.measured_fps, s.measured_kbps, s.encode_ms, s.bitrate)).unwrap_or_default();
            for v in st.viewers.values_mut() {
                v.sent_fps = v.tick_frames as f64;
                v.sent_kbps = (v.tick_bytes as f64 * 8.0 / 1000.0).round();
                v.tick_frames = 0;
                v.tick_bytes = 0;
                if v.request.is_none() && v.sent_info.is_some() {
                    send(&v.tx, HostMsg::MirrorStats { fps, kbps, encode_ms: (enc_ms * 10.0).round() / 10.0, bitrate_kbps: bitrate, dropped: v.dropped });
                }
            }
            if !st.viewers.is_empty() {
                changed = true;
            }
            // Nobody watching: stop after LINGER.
            if st.session.as_ref().is_some_and(|s| s.running) && active == 0 {
                let since = *st.idle_since.get_or_insert(now);
                if now.duration_since(since) >= LINGER {
                    log::info!("nobody is watching; screen capture stopped");
                    stop = st.session.take();
                    st.idle_since = None;
                }
            } else {
                st.idle_since = None;
            }
        }
        for tx in expired {
            send(&tx, HostMsg::MirrorError { code: "no_answer".into(), message: "Nobody answered on the computer in time.".into() });
        }
        if let Some(s) = stop {
            teardown(s).await;
            changed = true;
        }
        if changed {
            host.changed();
        }
    }

    // ----- frames (GStreamer streaming thread) -----

    fn on_frame(&self, id: u64, data: &[u8], key: bool, pts_us: u64, encode_ms: Option<f64>, sink: &gst_app::AppSink) {
        let mut st = self.st.lock().unwrap();
        let State { session, viewers, .. } = &mut *st;
        let Some(s) = session.as_mut().filter(|s| s.id == id) else { return };
        if key {
            if let Some(c) = capture::codec_string(data) {
                if c != s.info.codec {
                    log::info!("stream format {c} {}×{}", s.info.width, s.info.height);
                    s.info.codec = c;
                }
            }
        }
        if s.info.codec.is_empty() {
            return; // nothing decodable before the first SPS
        }
        s.frames += 1;
        s.tick_frames += 1;
        s.tick_bytes += data.len() as u64;
        if let Some(ms) = encode_ms {
            s.encode_ms = if s.encode_ms == 0.0 { ms } else { s.encode_ms * 0.9 + ms * 0.1 };
        }
        s.seq = s.seq.wrapping_add(1);
        let mut buf = Vec::with_capacity(FRAME_HEADER_LEN + data.len());
        buf.push(FRAME_VIDEO);
        buf.push(key as u8);
        buf.extend_from_slice(&s.seq.to_be_bytes());
        buf.extend_from_slice(&pts_us.to_be_bytes());
        buf.extend_from_slice(data);
        let frame = Bytes::from(buf);
        let mut want_key = false;
        for v in viewers.values_mut() {
            if v.request.is_some() {
                continue;
            }
            if v.need_key && !key {
                want_key = true;
                continue;
            }
            if key && v.sent_info.as_ref() != Some(&s.info) {
                if v.video.try_send(Video::Started(s.info.clone())).is_err() {
                    v.need_key = true;
                    v.dropped += 1;
                    s.drops += 1;
                    want_key = true;
                    continue;
                }
                v.sent_info = Some(s.info.clone());
            }
            match v.video.try_send(Video::Frame(frame.clone())) {
                Ok(()) => {
                    v.tick_frames += 1;
                    v.tick_bytes += frame.len() as u64;
                    if key {
                        v.need_key = false;
                    }
                }
                Err(_) => {
                    v.dropped += 1;
                    s.drops += 1;
                    v.need_key = true;
                    want_key = true;
                }
            }
        }
        if want_key && request_key(s, false) {
            let sink = sink.clone();
            std::thread::spawn(move || capture::force_keyframe(&sink));
        }
    }
}

impl StreamInfo {
    fn preset_default(&self) -> String {
        if self.preset.is_empty() {
            "balanced".into()
        } else {
            self.preset.clone()
        }
    }
}

/// Rate-limits keyframe requests (one per 500 ms). With `now`, sends it itself.
fn request_key(s: &mut Session, now: bool) -> bool {
    let ok = s.last_key_request.is_none_or(|t| t.elapsed() >= Duration::from_millis(500));
    if !ok {
        return false;
    }
    s.last_key_request = Some(Instant::now());
    if now {
        if let Some(p) = s.pipe.as_ref() {
            let sink = p.sink.clone();
            std::thread::spawn(move || capture::force_keyframe(&sink));
        }
        return false;
    }
    true
}

fn request_info(st: &State, id: &str, r: &Request) -> Option<ViewRequestInfo> {
    let v = st.viewers.get(&r.conn)?;
    Some(ViewRequestInfo {
        id: id.into(),
        conn: r.conn,
        device: v.device.clone(),
        name: v.name.clone(),
        platform: v.platform.clone(),
        address: v.address.clone(),
        received_at: r.received_at,
        expires_at: r.expires_at,
    })
}

async fn teardown(mut s: Session) {
    s.bus_stop.store(true, Ordering::SeqCst);
    if let Some(p) = s.pipe.take() {
        let _ = tokio::task::spawn_blocking(move || {
            let _ = p.pipeline.set_state(gst::State::Null);
        })
        .await;
    }
    if let Some(Source::Portal(p)) = s.source.take() {
        p.close().await;
    }
    log::info!("screen capture stopped");
}

/// Opens the source, builds the pipeline and starts it.
async fn start(host: &Arc<Host>, id: u64) -> Result<(), String> {
    let cfg = host.config().stream;
    let pref = cfg.encoder.clone();
    let enc = tokio::task::spawn_blocking(move || capture::pick_encoder(&pref)).await.map_err(|e| e.to_string())??;
    let source = if capture::test_source() {
        log::warn!("NEXUS_VD_TEST_SOURCE is set: streaming a test pattern instead of the screen");
        Source::Test
    } else {
        let remembered = capture::has_token(&host.data_dir);
        let msg = if remembered {
            "Starting screen capture…"
        } else {
            "Choose a screen in the screen-sharing dialog on the computer."
        };
        {
            let st = host.mirror.st.lock().unwrap();
            for v in st.viewers.values().filter(|v| v.request.is_none()) {
                send(&v.tx, HostMsg::MirrorWait { stage: "screen".into(), message: msg.into() });
            }
        }
        let p = tokio::time::timeout(PORTAL_TIMEOUT, capture::open_portal(&host.data_dir))
            .await
            .map_err(|_| "Nobody chose a screen on the computer in time.".to_string())??;
        Source::Portal(p)
    };

    let default = cfg.preset.clone();
    let src_size = source.size();
    let prepared = {
        let mut st = host.mirror.st.lock().unwrap();
        let quality = st.quality.clone();
        st.session.as_mut().filter(|s| s.id == id).map(|s| {
            let t = quality.target(&default);
            let size = capture::output_size(src_size, t.height);
            s.info = StreamInfo {
                codec: String::new(),
                width: size.0,
                height: size.1,
                fps: t.fps,
                bitrate_kbps: t.kbps,
                preset: quality.preset_id(&default),
                encoder: enc.label.clone(),
                hardware: enc.hardware,
                source: source.label(),
                source_kind: source.kind().into(),
            };
            s.source_size = src_size;
            s.target = t;
            s.bitrate = t.kbps;
            (t, size, s.bus_stop.clone())
        })
    };
    let Some((t, size, stop)) = prepared else {
        // Everyone left while the portal was open.
        if let Source::Portal(p) = source {
            p.close().await;
        }
        return Ok(());
    };
    let pipe = capture::build(&source, &enc, size, t)?;
    // Capture → encoded time: at the encoder's input, the frame's age (running time now
    // minus its capture timestamp); at its output (frames come out in order, no
    // B-frames), plus the time spent inside the encoder.
    let inside: Arc<Mutex<std::collections::VecDeque<(Instant, f64)>>> = Arc::default();
    let measured: Arc<Mutex<Option<f64>>> = Arc::default();
    if let (Some(sinkpad), Some(srcpad)) = (pipe.encoder.static_pad("sink"), pipe.encoder.static_pad("src")) {
        let (q, enc) = (inside.clone(), pipe.encoder.clone());
        sinkpad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            let age = match (info.buffer().and_then(|b| b.pts()), enc.current_running_time()) {
                (Some(p), Some(now)) if now >= p => (now - p).nseconds() as f64 / 1e6,
                _ => 0.0,
            };
            let mut q = q.lock().unwrap();
            q.push_back((Instant::now(), age));
            if q.len() > 16 {
                q.clear(); // out of step (an encoder that drops or holds frames)
            }
            gst::PadProbeReturn::Ok
        });
        let (q, m) = (inside.clone(), measured.clone());
        srcpad.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            if let Some((t, age)) = q.lock().unwrap().pop_front() {
                *m.lock().unwrap() = Some(age + t.elapsed().as_secs_f64() * 1000.0);
            }
            gst::PadProbeReturn::Ok
        });
    }
    let weak: Weak<Host> = Arc::downgrade(host);
    let sink_for_cb = pipe.sink.clone();
    pipe.sink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_sample(move |sink| {
                let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                let Some(buf) = sample.buffer() else { return Ok(gst::FlowSuccess::Ok) };
                let key = !buf.flags().contains(gst::BufferFlags::DELTA_UNIT);
                let pts = buf.pts();
                let enc_ms = measured.lock().unwrap().take();
                let Ok(map) = buf.map_readable() else { return Ok(gst::FlowSuccess::Ok) };
                let Some(host) = weak.upgrade() else { return Err(gst::FlowError::Flushing) };
                host.mirror.on_frame(id, map.as_slice(), key, pts.map(|p| p.useconds()).unwrap_or(0), enc_ms, &sink_for_cb);
                Ok(gst::FlowSuccess::Ok)
            })
            .build(),
    );
    // Bus: errors and end-of-stream end the session.
    let bus = pipe.pipeline.bus().ok_or("no bus")?;
    let rt = tokio::runtime::Handle::current();
    let weak2 = Arc::downgrade(host);
    let kind = source.kind();
    let stop_bus = stop.clone();
    std::thread::Builder::new()
        .name("nvd-bus".into())
        .spawn(move || {
            while !stop_bus.load(Ordering::SeqCst) {
                let Some(msg) = bus.timed_pop(gst::ClockTime::from_mseconds(250)) else { continue };
                let end = match msg.view() {
                    gst::MessageView::Error(e) => {
                        log::warn!("pipeline error: {} ({:?})", e.error(), e.debug());
                        Some(if kind == "portal" && e.src().is_some_and(|s| s.name().starts_with("pipewiresrc")) {
                            "Screen sharing was stopped on the computer.".to_string()
                        } else {
                            format!("Video pipeline error: {}", e.error())
                        })
                    }
                    gst::MessageView::Eos(_) => Some("Screen sharing was stopped on the computer.".to_string()),
                    _ => None,
                };
                if let Some(m) = end {
                    if let Some(h) = weak2.upgrade() {
                        rt.spawn(async move { h.mirror.fail(&h, id, &m, "ended").await });
                    }
                    break;
                }
            }
        })
        .map_err(|e| e.to_string())?;
    pipe.pipeline.set_state(gst::State::Playing).map_err(|_| "The video pipeline couldn't start.".to_string())?;
    log::info!(
        "screen capture started: {} → {}×{} {} fps {} kbit/s with {}",
        source.label(),
        size.0,
        size.1,
        t.fps,
        t.kbps,
        enc.element
    );
    let leftover = {
        let mut st = host.mirror.st.lock().unwrap();
        match st.session.as_mut().filter(|s| s.id == id) {
            Some(s) => {
                s.pipe = Some(pipe);
                s.source = Some(source);
                s.running = true;
                request_key(s, true);
                None
            }
            None => Some((pipe, source)),
        }
    };
    if let Some((pipe, source)) = leftover {
        stop.store(true, Ordering::SeqCst);
        let _ = pipe.pipeline.set_state(gst::State::Null);
        if let Source::Portal(p) = source {
            p.close().await;
        }
    }
    Ok(())
}
