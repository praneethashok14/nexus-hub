//! HTTPS + WSS server for remote devices: serves the PWA, the CA certificate, and the
//! client protocol on `/ws`. Only local-network addresses are accepted.

use super::mirror::{Join, Kind, Video, VIEWER_QUEUE};
use super::{clean_name, now_ms, pairing, Conn, Host, Out};
use crate::proto::{ClientMsg, ConnectionInfo, Features, HostMsg, PROTO_VERSION};
use futures_util::{SinkExt, StreamExt};
use http_body_util::Full;
use hyper::body::{Bytes, Incoming};
use hyper::{header, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use std::net::{IpAddr, SocketAddr};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

const MAX_TEXT: usize = 32 * 1024;
const MAX_CAPS: usize = 8 * 1024;
const IDLE_LIMIT: Duration = Duration::from_secs(20);
/// Longest wait for one video frame to go out before the connection is given up.
const SEND_LIMIT: Duration = Duration::from_secs(8);

struct Asset {
    path: &'static str,
    mime: &'static str,
    body: &'static [u8],
}

const ASSETS: &[Asset] = &[
    Asset { path: "/", mime: "text/html; charset=utf-8", body: include_bytes!("../../client/index.html") },
    Asset { path: "/index.html", mime: "text/html; charset=utf-8", body: include_bytes!("../../client/index.html") },
    Asset { path: "/app.js", mime: "text/javascript; charset=utf-8", body: include_bytes!("../../client/app.js") },
    Asset { path: "/caps.js", mime: "text/javascript; charset=utf-8", body: include_bytes!("../../client/caps.js") },
    Asset { path: "/player.js", mime: "text/javascript; charset=utf-8", body: include_bytes!("../../client/player.js") },
    Asset { path: "/input.js", mime: "text/javascript; charset=utf-8", body: include_bytes!("../../client/input.js") },
    Asset { path: "/style.css", mime: "text/css; charset=utf-8", body: include_bytes!("../../client/style.css") },
    Asset { path: "/sw.js", mime: "text/javascript; charset=utf-8", body: include_bytes!("../../client/sw.js") },
    Asset { path: "/manifest.webmanifest", mime: "application/manifest+json", body: include_bytes!("../../client/manifest.webmanifest") },
    Asset { path: "/icon-192.png", mime: "image/png", body: include_bytes!("../../client/icon-192.png") },
    Asset { path: "/icon-512.png", mime: "image/png", body: include_bytes!("../../client/icon-512.png") },
];

/// Stops the current listener (if any) and listens on `port`.
pub async fn restart(host: Arc<Host>, port: u16) {
    if let Some(t) = host.listener.lock().unwrap().task.take() {
        t.abort();
    }
    // Dual-stack would need socket options; IPv4 covers home and school networks.
    match TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], port))).await {
        Ok(l) => {
            log::info!("listening on port {port}");
            let h = host.clone();
            let task = tokio::spawn(async move { accept_loop(h, l).await });
            let mut lst = host.listener.lock().unwrap();
            lst.port = port;
            lst.error = None;
            lst.task = Some(task);
        }
        Err(e) => {
            log::warn!("can't listen on port {port}: {e}");
            let mut lst = host.listener.lock().unwrap();
            lst.port = port;
            lst.error = Some(if e.kind() == std::io::ErrorKind::AddrInUse {
                format!("Port {port} is already used by another program. Pick another port in Virtual Desktop settings.")
            } else {
                format!("Can't listen on port {port}: {e}")
            });
        }
    }
    host.changed();
}

async fn accept_loop(host: Arc<Host>, listener: TcpListener) {
    let tls = match super::tls::server_config(host.resolver.clone()) {
        Ok(c) => tokio_rustls::TlsAcceptor::from(Arc::new(c)),
        Err(e) => {
            log::error!("TLS setup failed: {e}");
            host.listener.lock().unwrap().error = Some(format!("TLS setup failed: {e}"));
            return;
        }
    };
    loop {
        let (tcp, peer) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                log::warn!("accept: {e}");
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
        };
        if !super::net::is_local(&peer.ip()) {
            log::warn!("refused a connection from {} (not on the local network)", peer.ip());
            continue;
        }
        let _ = tcp.set_nodelay(true);
        let (host, tls) = (host.clone(), tls.clone());
        tokio::spawn(async move {
            let stream = match tokio::time::timeout(Duration::from_secs(10), tls.accept(tcp)).await {
                Ok(Ok(s)) => s,
                Ok(Err(e)) => {
                    tls_failed(peer.ip(), &e.to_string());
                    return;
                }
                Err(_) => return,
            };
            let ip = canonical(peer.ip());
            let svc = hyper::service::service_fn(move |req| {
                let host = host.clone();
                async move { Ok::<_, std::convert::Infallible>(route(host, ip, req)) }
            });
            let conn = hyper::server::conn::http1::Builder::new()
                .timer(hyper_util::rt::TokioTimer::new())
                .header_read_timeout(Duration::from_secs(15))
                .serve_connection(TokioIo::new(stream), svc)
                .with_upgrades();
            if let Err(e) = conn.await {
                log::debug!("connection from {ip}: {e}");
            }
        });
    }
}

/// Says in the log when a device refuses the connection (at most every 30 s per device),
/// so "nothing happens on the iPad" leaves a trace.
fn tls_failed(ip: IpAddr, e: &str) {
    static LAST: Mutex<Option<HashMap<IpAddr, Instant>>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    let last = last.get_or_insert_default();
    last.retain(|_, t| t.elapsed() < Duration::from_secs(30));
    if e.contains("eof") || last.contains_key(&ip) || last.len() > 64 {
        log::debug!("TLS handshake with {ip} failed: {e}");
        return;
    }
    last.insert(ip, Instant::now());
    let low = e.to_ascii_lowercase();
    let why = if low.contains("certificate") || low.contains("unknownca") { " (the device doesn't trust the certificate: reload the page there and accept it, or install the NEXUS certificate)" } else { "" };
    log::info!("secure connection with {} failed: {e}{why}", canonical(ip));
}

fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v) => v.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        _ => ip,
    }
}

fn response(status: StatusCode, mime: &str, body: impl Into<Bytes>) -> Response<Full<Bytes>> {
    let mut r = Response::new(Full::new(body.into()));
    *r.status_mut() = status;
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, mime.parse().unwrap());
    h.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    h.insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
    h.insert(header::X_FRAME_OPTIONS, "DENY".parse().unwrap());
    h.insert(header::CACHE_CONTROL, "no-cache".parse().unwrap());
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        "default-src 'self'; connect-src 'self' wss:; img-src 'self' data: blob:; media-src 'self' blob:; style-src 'self'; script-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"
            .parse()
            .unwrap(),
    );
    r
}

fn route(host: Arc<Host>, ip: IpAddr, req: Request<Incoming>) -> Response<Full<Bytes>> {
    let path = req.uri().path().to_string();
    if req.method() != hyper::Method::GET && req.method() != hyper::Method::HEAD {
        return response(StatusCode::METHOD_NOT_ALLOWED, "text/plain", "Only GET");
    }
    match path.as_str() {
        "/ws" => websocket(host, ip, req),
        "/nexus-ca.crt" => {
            let mut r = response(StatusCode::OK, "application/x-x509-ca-cert", host.ca.der.clone());
            r.headers_mut().insert(header::CONTENT_DISPOSITION, "attachment; filename=\"nexus-ca.crt\"".parse().unwrap());
            r
        }
        "/nexus-ca.mobileconfig" => {
            let mut r = response(StatusCode::OK, "application/x-apple-aspen-config", host.ca.mobileconfig(&host.host_name()));
            r.headers_mut().insert(header::CONTENT_DISPOSITION, "attachment; filename=\"nexus-ca.mobileconfig\"".parse().unwrap());
            r
        }
        p => match ASSETS.iter().find(|a| a.path == p) {
            Some(a) => response(StatusCode::OK, a.mime, Bytes::from_static(a.body)),
            None => response(StatusCode::NOT_FOUND, "text/plain", "Not found"),
        },
    }
}

/// Upgrades `/ws` to a WebSocket after checking it comes from this host's own page.
fn websocket(host: Arc<Host>, ip: IpAddr, mut req: Request<Incoming>) -> Response<Full<Bytes>> {
    let hv = |n: header::HeaderName| req.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let upgrade = hv(header::UPGRADE);
    let key = hv(header::SEC_WEBSOCKET_KEY);
    if !upgrade.eq_ignore_ascii_case("websocket") || key.is_empty() || hv(header::SEC_WEBSOCKET_VERSION) != "13" {
        return response(StatusCode::BAD_REQUEST, "text/plain", "WebSocket only");
    }
    // A page from another site must not drive this socket from a paired browser.
    let origin = hv(header::ORIGIN);
    let host_hdr = hv(header::HOST);
    if !origin.is_empty() && origin != format!("https://{host_hdr}") {
        log::warn!("refused a WebSocket from {ip} with origin {origin}");
        return response(StatusCode::FORBIDDEN, "text/plain", "Wrong origin");
    }
    let accept = tokio_tungstenite::tungstenite::handshake::derive_accept_key(key.as_bytes());
    let upgrade_fut = hyper::upgrade::on(&mut req);
    tokio::spawn(async move {
        match upgrade_fut.await {
            Ok(up) => {
                let mut cfg = WebSocketConfig::default();
                cfg.max_message_size = Some(64 * 1024);
                cfg.max_frame_size = Some(64 * 1024);
                let ws = WebSocketStream::from_raw_socket(TokioIo::new(up), Role::Server, Some(cfg)).await;
                session(host, ip, ws).await;
            }
            Err(e) => log::debug!("upgrade from {ip} failed: {e}"),
        }
    });
    let mut r = Response::new(Full::new(Bytes::new()));
    *r.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
    let h = r.headers_mut();
    h.insert(header::UPGRADE, "websocket".parse().unwrap());
    h.insert(header::CONNECTION, "Upgrade".parse().unwrap());
    h.insert(header::SEC_WEBSOCKET_ACCEPT, accept.parse().unwrap());
    r
}

fn text(m: &HostMsg) -> Message {
    Message::text(serde_json::to_string(m).unwrap_or_default())
}

fn caps_ok(v: &serde_json::Value) -> bool {
    v.is_object() && serde_json::to_string(v).map(|s| s.len() <= MAX_CAPS).unwrap_or(false)
}

/// One connected device.
pub async fn session<S>(host: Arc<Host>, ip: IpAddr, ws: WebSocketStream<S>)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let id = host.next_conn_id();
    let (tx, mut rx) = mpsc::unbounded_channel::<Out>();
    host.conns.lock().unwrap().insert(
        id,
        Conn {
            info: ConnectionInfo { id, state: "hello".into(), address: ip.to_string(), since: now_ms(), ..Default::default() },
            tx: tx.clone(),
        },
    );
    host.changed();
    log::info!("device connected from {ip} (connection {id})");
    let (mut sink, mut stream) = ws.split();
    let hello = HostMsg::Hello { proto: PROTO_VERSION, host: host.host_info(), features: Features { mirror: true, extend: true, input: true } };
    let (vtx, mut vrx) = mpsc::channel::<Video>(VIEWER_QUEUE);
    if sink.send(text(&hello)).await.is_err() {
        finish(&host, id);
        return;
    }
    let mut ping = tokio::time::interval(Duration::from_secs(2));
    let mut last_rx = Instant::now();
    let mut said_hello = false;
    let mut pending: Vec<(u64, Instant)> = Vec::new();
    let mut n: u64 = 0;
    let mut rtt_avg: Option<f64> = None;

    loop {
        tokio::select! {
            m = stream.next() => {
                let t = match m {
                    Some(Ok(Message::Text(t))) => t,
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(_)) => { last_rx = Instant::now(); continue; }
                };
                last_rx = Instant::now();
                if t.len() > MAX_TEXT { break; }
                let msg: ClientMsg = match serde_json::from_str(t.as_str()) {
                    Ok(m) => m,
                    Err(_) => {
                        let _ = tx.send(Out::Msg(HostMsg::Error { code: "bad_message".into(), message: "The computer didn't understand a message.".into() }));
                        continue;
                    }
                };
                match msg {
                    ClientMsg::Hello { proto, client, caps } => {
                        if proto < 1 {
                            let _ = tx.send(Out::Msg(HostMsg::Error { code: "proto".into(), message: "This client is too old.".into() }));
                            let _ = tx.send(Out::Close);
                            continue;
                        }
                        said_hello = true;
                        if let Some(c) = host.conns.lock().unwrap().get_mut(&id) {
                            c.info.name = clean_name(&client.name);
                            c.info.platform = clean_name(&client.platform);
                            if caps_ok(&caps) { c.info.caps = caps; }
                        }
                        host.changed();
                    }
                    ClientMsg::Pair { code, name } => {
                        if !said_hello {
                            let _ = tx.send(Out::Msg(HostMsg::Error { code: "hello_first".into(), message: "Send hello first.".into() }));
                            continue;
                        }
                        let state = host.conns.lock().unwrap().get(&id).map(|c| c.info.state.clone()).unwrap_or_default();
                        if state != "hello" {
                            let _ = tx.send(Out::Msg(HostMsg::Error { code: "state".into(), message: "Already paired or waiting.".into() }));
                            continue;
                        }
                        let res = host.pairing.lock().unwrap().redeem(&code, ip);
                        match res {
                            Err(e) => {
                                log::info!("pairing code from {ip} refused: {:?}", e);
                                let _ = tx.send(Out::Msg(HostMsg::Error { code: "pair_code".into(), message: e.text().into() }));
                            }
                            Ok(()) => {
                                let (cname, platform, form, caps) = {
                                    let c = host.conns.lock().unwrap();
                                    let i = &c.get(&id).unwrap().info;
                                    (i.name.clone(), i.platform.clone(), i.caps["form"].as_str().unwrap_or("").to_string(), i.caps.clone())
                                };
                                let mut name = clean_name(&name);
                                if name.is_empty() { name = if cname.is_empty() { "Unnamed device".into() } else { cname }; }
                                let r = host.pairing.lock().unwrap().add_request(pairing::Request {
                                    id: super::random_id(8), conn: id, name: name.clone(), platform: platform.clone(),
                                    form: clean_name(&form), address: ip, check: String::new(), caps,
                                    received_ms: now_ms(), expires: Instant::now(), expires_ms: 0,
                                });
                                if let Some(c) = host.conns.lock().unwrap().get_mut(&id) {
                                    c.info.state = "pairing".into();
                                    c.info.name = name;
                                }
                                log::info!("pairing request from {} ({ip}), check {}", r.name, r.check);
                                let _ = tx.send(Out::Msg(HostMsg::PairWait { check: r.check.clone(), expires_at: r.expires_ms }));
                                let _ = host.events.send(super::request_event(&r));
                                host.changed();
                            }
                        }
                    }
                    ClientMsg::Auth { device, secret } => {
                        if !said_hello {
                            let _ = tx.send(Out::Msg(HostMsg::Error { code: "hello_first".into(), message: "Send hello first.".into() }));
                            continue;
                        }
                        if !host.pairing.lock().unwrap().auth_allowed(ip) {
                            let _ = tx.send(Out::Msg(HostMsg::Error { code: "too_many".into(), message: pairing::PairError::TooMany.text().into() }));
                            let _ = tx.send(Out::Close);
                            continue;
                        }
                        let ok = host.store.lock().unwrap().verify(&device, &secret);
                        if !ok {
                            host.pairing.lock().unwrap().auth_failed(ip);
                            log::info!("unknown or revoked device {device} from {ip}");
                            let _ = tx.send(Out::Msg(HostMsg::Denied { reason: "This device is no longer paired with this computer. Pair it again from NEXUS Hub.".into() }));
                            continue;
                        }
                        let caps = host.conns.lock().unwrap().get(&id).map(|c| c.info.caps.clone()).unwrap_or_default();
                        let name = {
                            let mut s = host.store.lock().unwrap();
                            let name = {
                                let d = s.get_mut(&device).unwrap();
                                d.last_seen = now_ms();
                                d.last_address = ip.to_string();
                                if caps.is_object() { d.caps = caps; }
                                d.name.clone()
                            };
                            let _ = s.save();
                            name
                        };
                        if let Some(c) = host.conns.lock().unwrap().get_mut(&id) {
                            c.info.state = "authenticated".into();
                            c.info.device = Some(device.clone());
                            c.info.name = name.clone();
                        }
                        log::info!("{name} ({ip}) signed in");
                        let _ = tx.send(Out::Msg(HostMsg::Welcome { device: device.clone(), name }));
                        // In the active layout: start as it says.
                        let entry = host.layouts.lock().unwrap().active_entry(&device);
                        if let Some(e) = entry {
                            let _ = tx.send(Out::Msg(HostMsg::Start { mode: e.mode, quality: e.quality }));
                        }
                        host.changed();
                    }
                    ClientMsg::Ping { n } => { let _ = tx.send(Out::Msg(HostMsg::Pong { n })); }
                    ClientMsg::Pong { n: got } => {
                        if let Some(pos) = pending.iter().position(|(k, _)| *k == got) {
                            let rtt = pending[pos].1.elapsed().as_secs_f64() * 1000.0;
                            pending.drain(..=pos);
                            let avg = rtt_avg.map_or(rtt, |a| a * 0.8 + rtt * 0.2);
                            rtt_avg = Some(avg);
                            if let Some(c) = host.conns.lock().unwrap().get_mut(&id) {
                                c.info.rtt_ms = Some((rtt * 10.0).round() / 10.0);
                                c.info.rtt_avg_ms = Some((avg * 10.0).round() / 10.0);
                            }
                            host.changed();
                        }
                    }
                    ClientMsg::MirrorStart { quality, mode, width, height, scale } => {
                        let (state, device, name, platform) = host.conns.lock().unwrap().get(&id)
                            .map(|c| (c.info.state.clone(), c.info.device.clone().unwrap_or_default(), c.info.name.clone(), c.info.platform.clone()))
                            .unwrap_or_default();
                        if state != "authenticated" {
                            let _ = tx.send(Out::Msg(HostMsg::MirrorError { code: "not_signed_in".into(), message: "Sign in first.".into() }));
                            continue;
                        }
                        let kind = if mode == "extend" {
                            if width < 320 || height < 240 || width > 7680 || height > 4320 {
                                let _ = tx.send(Out::Msg(HostMsg::MirrorError { code: "bad_size".into(), message: format!("A {width}×{height} display isn't supported.") }));
                                continue;
                            }
                            let scale = if scale.is_finite() { scale.clamp(1.0, 4.0) } else { 1.0 };
                            Kind::Extend { device: device.clone(), name: name.clone(), size: (width, height), scale }
                        } else {
                            Kind::Mirror
                        };
                        let always = host.store.lock().unwrap().get(&device).is_some_and(|d| d.allow_view);
                        host.mirror.request(&host, Join {
                            conn: id, device, name, platform, address: ip.to_string(),
                            tx: tx.clone(), video: vtx.clone(), quality, kind,
                        }, always);
                    }
                    ClientMsg::MirrorStop {} => {
                        host.input.stop(&host, id);
                        if host.mirror.stop_viewer(id, Some("Stopped.")) { host.changed(); }
                    }
                    ClientMsg::InputStart {} => {
                        let (state, device) = host.conns.lock().unwrap().get(&id)
                            .map(|c| (c.info.state.clone(), c.info.device.clone().unwrap_or_default()))
                            .unwrap_or_default();
                        let state_msg = |s: &str, m: &str| HostMsg::InputState { state: s.into(), message: m.into() };
                        if state != "authenticated" {
                            let _ = tx.send(Out::Msg(state_msg("error", "Sign in first.")));
                        } else if !host.store.lock().unwrap().get(&device).is_some_and(|d| d.allow_input) {
                            let _ = tx.send(Out::Msg(state_msg("denied", "This device may not control the computer yet. On the computer, open NEXUS Hub → Virtual Desktop → Devices and turn on \"Can control this computer\" for it.")));
                        } else if host.mirror.input_target(id).is_none() {
                            let _ = tx.send(Out::Msg(state_msg("error", "Show the screen or use this device as an extra display first.")));
                        } else {
                            host.input.start(&host, id);
                        }
                    }
                    ClientMsg::InputStop {} => {
                        if host.input.stop(&host, id) {
                            let _ = tx.send(Out::Msg(HostMsg::InputState { state: "off".into(), message: String::new() }));
                        }
                    }
                    ClientMsg::Input { ev } => host.input.handle(&host, id, ev),
                    ClientMsg::MirrorQuality { quality } => {
                        if let Some(sid) = host.mirror.session_of(id) {
                            host.mirror.set_quality(sid, quality);
                            host.changed();
                        }
                    }
                    ClientMsg::KeyframeRequest {} => host.mirror.keyframe(id),
                    ClientMsg::Stats { stats } => host.mirror.client_stats(id, stats),
                    ClientMsg::Caps { caps } => {
                        if !caps_ok(&caps) { continue; }
                        let device = {
                            let mut c = host.conns.lock().unwrap();
                            let Some(c) = c.get_mut(&id) else { continue };
                            c.info.caps = caps.clone();
                            (c.info.state == "authenticated").then(|| c.info.device.clone()).flatten()
                        };
                        if let Some(d) = device {
                            if let Some(dev) = host.store.lock().unwrap().get_mut(&d) { dev.caps = caps; }
                        }
                        host.changed();
                    }
                }
            }
            v = vrx.recv() => match v {
                Some(Video::Started(info)) => {
                    if sink.send(text(&HostMsg::MirrorStarted { stream: info })).await.is_err() { break; }
                }
                Some(Video::Frame(b)) => {
                    // A device that vanished without closing (Wi-Fi gone) stalls the
                    // socket; give up on it instead of waiting for TCP's long timeout.
                    match tokio::time::timeout(SEND_LIMIT, sink.send(Message::Binary(b))).await {
                        Ok(Ok(())) => {}
                        Ok(Err(_)) => break,
                        Err(_) => { log::info!("connection {id} from {ip} stopped taking data"); break; }
                    }
                }
                None => {}
            },
            o = rx.recv() => match o {
                Some(Out::Msg(m)) => { if sink.send(text(&m)).await.is_err() { break; } }
                Some(Out::Close) | None => { let _ = sink.send(Message::Close(None)).await; break; }
            },
            _ = ping.tick() => {
                if last_rx.elapsed() > IDLE_LIMIT {
                    log::info!("connection {id} from {ip} timed out");
                    break;
                }
                if said_hello {
                    n += 1;
                    pending.push((n, Instant::now()));
                    if pending.len() > 10 { pending.remove(0); }
                    if sink.send(text(&HostMsg::Ping { n })).await.is_err() { break; }
                }
            }
        }
    }
    finish(&host, id);
}

fn finish(host: &Host, id: u64) {
    host.input.stop(host, id);
    let gone = host.conns.lock().unwrap().remove(&id);
    host.mirror.disconnected(id, gone.as_ref().and_then(|c| c.info.device.as_deref()));
    host.pairing.lock().unwrap().drop_conn(id);
    if let Some(c) = gone {
        log::info!("connection {id} ({}) closed", c.info.address);
        if let Some(d) = c.info.device {
            let mut s = host.store.lock().unwrap();
            if let Some(dev) = s.get_mut(&d) {
                dev.last_seen = now_ms();
                let _ = s.save();
            }
        }
    }
    host.changed();
}
