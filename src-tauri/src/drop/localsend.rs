//! LocalSend protocol v2.2 (https://github.com/localsend/protocol), implemented natively.
//!
//! - Identity: a self-signed RSA-2048 certificate; the fingerprint is the uppercase hex
//!   SHA-256 of its DER, like the official apps.
//! - Discovery: UDP multicast on 224.0.0.167:53317 (announce, then `POST /register`
//!   or a UDP reply), plus an optional HTTP scan of the local /24 for networks that
//!   block multicast.
//! - Receiving: an HTTPS server (mutual TLS: senders' certificates are checked against
//!   the fingerprint they claim). `prepare-upload` always waits for the user.
//! - Sending: `prepare-upload` → `upload` per file → `cancel` on cancel; the
//!   receiver's certificate is pinned to the fingerprint it announced.
//!
//! Only addresses on the local network are ever contacted.

use super::files::{self, Outgoing, Placement};
use super::{now_ms, DropSvc, IncomingRequest, LsPeer, RequestFile, Transfer, TransferFile};
use crate::settings::Settings;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::{Request, Response, StatusCode};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::{oneshot, watch};

pub const PROTOCOL_VERSION: &str = "2.2";
pub const MULTICAST_GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 167);
pub const DEFAULT_PORT: u16 = 53317;
const API: &str = "/api/localsend/v2";

// ---------- identity ----------

pub struct Identity {
    cert: CertificateDer<'static>,
    key: Vec<u8>,
    pub fingerprint: String,
}

impl Identity {
    fn key(&self) -> PrivateKeyDer<'static> {
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key.clone()))
    }
}

pub fn fingerprint_of(der: &[u8]) -> String {
    Sha256::digest(der).iter().map(|b| format!("{b:02X}")).collect()
}

fn identity_dir() -> PathBuf {
    crate::db::data_dir().join("drop")
}

/// Load the device identity, or make one (RSA-2048 like the LocalSend apps; peers check
/// the certificate's signature and dates, and identify us by its SHA-256).
fn load_or_create_identity() -> Result<Identity, String> {
    let dir = identity_dir();
    let (cp, kp) = (dir.join("localsend-cert.der"), dir.join("localsend-key.der"));
    if let (Ok(c), Ok(k)) = (std::fs::read(&cp), std::fs::read(&kp)) {
        if !c.is_empty() && !k.is_empty() {
            return Ok(Identity { fingerprint: fingerprint_of(&c), cert: CertificateDer::from(c), key: k });
        }
    }
    let key = rcgen::KeyPair::generate_rsa_for(&rcgen::PKCS_RSA_SHA256, rcgen::RsaKeySize::_2048).map_err(|e| e.to_string())?;
    let mut params = rcgen::CertificateParams::default();
    params.distinguished_name = rcgen::DistinguishedName::new();
    params.distinguished_name.push(rcgen::DnType::CommonName, "LocalSend User");
    let cert = params.self_signed(&key).map_err(|e| e.to_string())?;
    let (c, k) = (cert.der().to_vec(), key.serialize_der());
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    write_private(&kp, &k)?;
    std::fs::write(&cp, &c).map_err(|e| e.to_string())?;
    Ok(Identity { fingerprint: fingerprint_of(&c), cert: CertificateDer::from(c), key: k })
}

fn write_private(p: &std::path::Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(p).and_then(|mut f| f.write_all(data)).map_err(|e| e.to_string())
}

// ---------- TLS ----------

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// Server side: offer client authentication (LocalSend senders present their own
/// certificate), but don't require it; any self-signed certificate is fine because
/// its fingerprint is the identity, checked against what the sender claims.
#[derive(Debug)]
struct AnyClientCert(Arc<rustls::crypto::CryptoProvider>);

impl rustls::server::danger::ClientCertVerifier for AnyClientCert {
    fn offer_client_auth(&self) -> bool {
        true
    }
    fn client_auth_mandatory(&self) -> bool {
        false
    }
    fn root_hint_subjects(&self) -> &[rustls::DistinguishedName] {
        &[]
    }
    fn verify_client_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: UnixTime) -> Result<rustls::server::danger::ClientCertVerified, rustls::Error> {
        Ok(rustls::server::danger::ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Client side: LocalSend devices use self-signed certificates addressed by IP, so the
/// identity is the certificate's fingerprint. With `expected` set, any other
/// certificate is refused before a byte of the request is sent; the fingerprint seen
/// is recorded in `seen` (used during discovery, when it isn't known yet).
#[derive(Debug)]
struct PinnedServerCert {
    provider: Arc<rustls::crypto::CryptoProvider>,
    expected: Option<String>,
    seen: Arc<Mutex<Option<String>>>,
}

impl rustls::client::danger::ServerCertVerifier for PinnedServerCert {
    fn verify_server_cert(&self, end: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        let fp = fingerprint_of(end.as_ref());
        *self.seen.lock().unwrap() = Some(fp.clone());
        if let Some(exp) = &self.expected {
            if !exp.eq_ignore_ascii_case(&fp) {
                return Err(rustls::Error::General(format!("the device's certificate changed (expected {}…, got {}…)", &exp[..exp.len().min(8)], &fp[..8])));
            }
        }
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.provider.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.provider.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

fn server_tls(id: &Identity) -> Result<tokio_rustls::TlsAcceptor, String> {
    let p = provider();
    let cfg = rustls::ServerConfig::builder_with_provider(p.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_client_cert_verifier(Arc::new(AnyClientCert(p)))
        .with_single_cert(vec![id.cert.clone()], id.key())
        .map_err(|e| e.to_string())?;
    Ok(tokio_rustls::TlsAcceptor::from(Arc::new(cfg)))
}

fn client(id: &Identity, expected: Option<String>, seen: Arc<Mutex<Option<String>>>, timeout: Option<Duration>) -> Result<reqwest::Client, String> {
    let p = provider();
    let cfg = rustls::ClientConfig::builder_with_provider(p.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedServerCert { provider: p, expected, seen }))
        .with_client_auth_cert(vec![id.cert.clone()], id.key())
        .map_err(|e| e.to_string())?;
    let mut b = reqwest::Client::builder()
        .use_preconfigured_tls(cfg)
        .no_proxy() // local network only: never through a proxy
        .connect_timeout(Duration::from_secs(4))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("NEXUS-Drop/", env!("CARGO_PKG_VERSION")));
    if let Some(t) = timeout {
        b = b.timeout(t);
    }
    b.build().map_err(|e| e.to_string())
}

/// Only devices on the local network: private, link-local, CGNAT (Tailscale) and ULA
/// addresses, or any address inside a network this computer is directly attached to.
pub fn is_local(ip: &IpAddr) -> bool {
    is_private(ip)
        || match ip {
            IpAddr::V4(v) => interfaces().iter().any(|(_, a, m)| u32::from(*a) & u32::from(*m) == u32::from(*v) & u32::from(*m) && u32::from(*m) != 0),
            IpAddr::V6(_) => false,
        }
}

fn is_private(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_link_local() || v.is_loopback() || (v.octets()[0] == 100 && (v.octets()[1] & 0xc0) == 64),
        IpAddr::V6(v) => v.is_loopback() || (v.segments()[0] & 0xffc0) == 0xfe80 || (v.segments()[0] & 0xfe00) == 0xfc00,
    }
}

// ---------- wire format ----------

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct InfoDto {
    #[serde(default)]
    pub alias: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub device_model: Option<String>,
    #[serde(default)]
    pub device_type: Option<String>,
    #[serde(default)]
    pub fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub announce: Option<bool>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FileDto {
    pub id: String,
    pub file_name: String,
    pub size: u64,
    #[serde(default)]
    pub file_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct PrepareUploadDto {
    pub info: InfoDto,
    pub files: HashMap<String, FileDto>,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PrepareUploadResponse {
    pub session_id: String,
    pub files: HashMap<String, String>,
}

fn device_model() -> String {
    "Linux".into()
}

// ---------- backend state ----------

struct RecvFile {
    token: String,
    parts: Vec<String>,
    size: u64,
    sha256: Option<String>,
    index: usize,
    /// 0 waiting, 1 receiving, 2 done, 3 failed
    state: u8,
}

struct RecvSession {
    id: String,
    transfer: String,
    ip: IpAddr,
    files: Mutex<HashMap<String, RecvFile>>,
    dest: PathBuf,
    staging: PathBuf,
    placement: Mutex<Placement>,
    cancel: Arc<AtomicBool>,
    active: AtomicUsize,
    last: Mutex<Instant>,
}

#[derive(Clone, PartialEq)]
struct RunCfg {
    receive: bool,
    port: u16,
    https: bool,
}

pub struct LocalSend {
    identity: Mutex<Option<Arc<Identity>>>,
    port: AtomicU16,
    https: AtomicBool,
    server: Mutex<Option<(watch::Sender<bool>, RunCfg)>>,
    udp: Mutex<Option<watch::Sender<bool>>>,
    session: Mutex<Option<Arc<RecvSession>>>,
    /// A prepare-upload is waiting for the user.
    asking: AtomicBool,
    declines: Mutex<HashMap<IpAddr, Vec<Instant>>>,
    pin_fails: Mutex<HashMap<IpAddr, Vec<Instant>>>,
}

impl LocalSend {
    pub fn new() -> Self {
        Self {
            identity: Mutex::new(None),
            port: AtomicU16::new(DEFAULT_PORT),
            https: AtomicBool::new(true),
            server: Mutex::new(None),
            udp: Mutex::new(None),
            session: Mutex::new(None),
            asking: AtomicBool::new(false),
            declines: Mutex::new(HashMap::new()),
            pin_fails: Mutex::new(HashMap::new()),
        }
    }
    pub fn fingerprint(&self) -> String {
        self.identity.lock().unwrap().as_ref().map(|i| i.fingerprint.clone()).unwrap_or_default()
    }
    pub fn port(&self) -> u16 {
        self.port.load(Ordering::Relaxed)
    }
    fn id(&self) -> Option<Arc<Identity>> {
        self.identity.lock().unwrap().clone()
    }
    fn server_running(&self) -> bool {
        self.server.lock().unwrap().is_some()
    }
}

impl Default for LocalSend {
    fn default() -> Self {
        Self::new()
    }
}

fn my_info(svc: &DropSvc, announce: Option<bool>) -> InfoDto {
    let s = svc.settings();
    let ls = &svc.ls;
    InfoDto {
        alias: super::device_name(&s),
        version: PROTOCOL_VERSION.into(),
        device_model: Some(device_model()),
        device_type: Some("desktop".into()),
        fingerprint: ls.fingerprint(),
        port: Some(ls.port()),
        protocol: Some(if ls.https.load(Ordering::Relaxed) { "https".into() } else { "http".into() }),
        download: Some(false),
        announce,
    }
}

/// Bring the backend in line with the settings.
pub async fn apply(svc: &DropSvc, s: &Settings) {
    let d = &s.drop;
    if !d.enabled || !d.localsend.enabled {
        stop_server(svc);
        if let Some(tx) = svc.ls.udp.lock().unwrap().take() {
            let _ = tx.send(true);
        }
        svc.clear_ls_peers();
        svc.set_status("localsend", "off", "");
        return;
    }
    if svc.ls.id().is_none() {
        svc.set_status("localsend", "starting", "Creating this device's LocalSend identity…");
        match tokio::task::spawn_blocking(load_or_create_identity).await {
            Ok(Ok(id)) => *svc.ls.identity.lock().unwrap() = Some(Arc::new(id)),
            Ok(Err(e)) => {
                svc.set_status("localsend", "error", format!("Couldn't create the LocalSend identity: {e}"));
                return;
            }
            Err(e) => {
                svc.set_status("localsend", "error", format!("Couldn't create the LocalSend identity: {e}"));
                return;
            }
        }
    }
    svc.ls.https.store(d.localsend.https, Ordering::Relaxed);
    let want = RunCfg { receive: d.receive, port: d.localsend.port, https: d.localsend.https };
    let current = svc.ls.server.lock().unwrap().as_ref().map(|(_, c)| c.clone());
    if !want.receive {
        stop_server(svc);
        svc.ls.port.store(want.port, Ordering::Relaxed);
    } else if current.as_ref() != Some(&want) {
        stop_server(svc);
        if let Err(e) = start_server(svc, want).await {
            svc.set_status("localsend", "error", e);
        }
    }
    if svc.ls.udp.lock().unwrap().is_none() {
        start_multicast(svc);
    }
    let st = svc.status("localsend");
    if st.state != "error" {
        let msg = if d.receive {
            format!("Visible to LocalSend devices on port {}{}", svc.ls.port(), if d.localsend.https { "" } else { " (unencrypted HTTP)" })
        } else {
            "Receiving is off: you can send, but other devices can't send to you".into()
        };
        svc.set_status("localsend", "ready", msg);
    }
    announce(svc).await;
}

fn stop_server(svc: &DropSvc) {
    if let Some((tx, _)) = svc.ls.server.lock().unwrap().take() {
        let _ = tx.send(true);
    }
}

// ---------- server ----------

async fn start_server(svc: &DropSvc, cfg: RunCfg) -> Result<(), String> {
    let id = svc.ls.id().ok_or("no identity")?;
    // The protocol's port first; if another app (e.g. the LocalSend app) holds it, the
    // next free one. The port is part of every announcement, so peers still find us.
    let mut listener = None;
    let mut last_err = String::new();
    for port in cfg.port..cfg.port.saturating_add(10) {
        // Dual-stack IPv6 first; IPv4 only when IPv6 is turned off on this machine.
        match bind_tcp(port) {
            Ok(l) => {
                listener = Some((l, port));
                break;
            }
            Err(e) => last_err = e.to_string(),
        }
    }
    let Some((listener, port)) = listener else {
        return Err(format!("Couldn't open a port for receiving (tried {}–{}): {last_err}", cfg.port, cfg.port.saturating_add(9)));
    };
    if port != cfg.port {
        log::warn!("LocalSend port {} is busy, using {port}", cfg.port);
    }
    svc.ls.port.store(port, Ordering::Relaxed);
    let tls = if cfg.https { Some(server_tls(&id)?) } else { None };
    let (tx, mut rx) = watch::channel(false);
    *svc.ls.server.lock().unwrap() = Some((tx, cfg));
    let svc = svc.clone();
    let limit = Arc::new(tokio::sync::Semaphore::new(48));
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::select! {
                _ = rx.changed() => break,
                acc = listener.accept() => {
                    let Ok((stream, peer)) = acc else { continue };
                    let Ok(permit) = limit.clone().try_acquire_owned() else { continue };
                    let (svc, tls) = (svc.clone(), tls.clone());
                    let peer = SocketAddr::new(canonical_ip(peer.ip()), peer.port());
                    tauri::async_runtime::spawn(async move {
                        let _permit = permit;
                        serve_conn(svc, stream, peer, tls).await;
                    });
                }
            }
        }
    });
    Ok(())
}

fn bind_tcp(port: u16) -> std::io::Result<tokio::net::TcpListener> {
    let open = |v6: bool| -> std::io::Result<std::net::TcpListener> {
        let domain = if v6 { socket2::Domain::IPV6 } else { socket2::Domain::IPV4 };
        let sock = socket2::Socket::new(domain, socket2::Type::STREAM, None)?;
        if v6 {
            sock.set_only_v6(false)?;
        }
        sock.set_reuse_address(true)?;
        let addr: SocketAddr = if v6 { (std::net::Ipv6Addr::UNSPECIFIED, port).into() } else { (Ipv4Addr::UNSPECIFIED, port).into() };
        sock.bind(&addr.into())?;
        sock.listen(64)?;
        sock.set_nonblocking(true)?;
        Ok(sock.into())
    };
    let l = match open(true) {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => return Err(e),
        Err(_) => open(false)?,
    };
    tokio::net::TcpListener::from_std(l)
}

fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v) => v.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        v => v,
    }
}

async fn serve_conn(svc: DropSvc, stream: tokio::net::TcpStream, peer: SocketAddr, tls: Option<tokio_rustls::TlsAcceptor>) {
    if !is_local(&peer.ip()) {
        return;
    }
    let builder = hyper::server::conn::http1::Builder::new();
    match tls {
        Some(acc) => {
            let Ok(Ok(s)) = tokio::time::timeout(Duration::from_secs(10), acc.accept(stream)).await else { return };
            let fp = s.get_ref().1.peer_certificates().and_then(|c| c.first()).map(|c| fingerprint_of(c.as_ref()));
            let io = hyper_util::rt::TokioIo::new(s);
            let svc2 = svc.clone();
            let _ = builder
                .serve_connection(io, hyper::service::service_fn(move |req| handle(svc2.clone(), peer.ip(), fp.clone(), req)))
                .await;
        }
        None => {
            let io = hyper_util::rt::TokioIo::new(stream);
            let _ = builder
                .serve_connection(io, hyper::service::service_fn(move |req| handle(svc.clone(), peer.ip(), None, req)))
                .await;
        }
    }
}

type Resp = Response<Full<Bytes>>;

fn status(code: StatusCode) -> Resp {
    let mut r = Response::new(Full::new(Bytes::new()));
    *r.status_mut() = code;
    r
}

fn json<T: Serialize>(v: &T) -> Resp {
    let body = serde_json::to_vec(v).unwrap_or_default();
    let mut r = Response::new(Full::new(Bytes::from(body)));
    r.headers_mut().insert(hyper::header::CONTENT_TYPE, hyper::header::HeaderValue::from_static("application/json"));
    r
}

fn query(req: &Request<Incoming>) -> HashMap<String, String> {
    req.uri()
        .query()
        .unwrap_or("")
        .split('&')
        .filter_map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            Some((pct_decode(k)?, pct_decode(v)?))
        })
        .collect()
}

fn pct_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                let h = std::str::from_utf8(&b[i + 1..i + 3]).ok()?;
                out.push(u8::from_str_radix(h, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

async fn read_json<T: serde::de::DeserializeOwned>(req: Request<Incoming>, limit: usize) -> Option<T> {
    let body = Limited::new(req.into_body(), limit).collect().await.ok()?.to_bytes();
    serde_json::from_slice(&body).ok()
}

async fn handle(svc: DropSvc, ip: IpAddr, client_fp: Option<String>, req: Request<Incoming>) -> Result<Resp, Infallible> {
    let path = req.uri().path().trim_end_matches('/').to_string();
    let Some(route) = path.strip_prefix(API) else {
        return Ok(status(StatusCode::NOT_FOUND));
    };
    let method = req.method().clone();
    let r = match (method.as_str(), route) {
        ("GET", "/info") => json(&my_info(&svc, None)),
        ("POST", "/register") => on_register(&svc, ip, client_fp, req).await,
        ("POST", "/prepare-upload") => on_prepare(&svc, ip, client_fp, req).await,
        ("POST", "/upload") => on_upload(&svc, ip, req).await,
        ("POST", "/cancel") => on_cancel(&svc, ip, req),
        // NEXUS doesn't offer the download (browser) API.
        ("POST", "/prepare-download") | ("GET", "/download") => status(StatusCode::FORBIDDEN),
        _ => status(StatusCode::NOT_FOUND),
    };
    Ok(r)
}

/// The fingerprint that identifies a sender: its TLS client certificate when it
/// presented one (it must match what it claims), otherwise what it says.
fn sender_fingerprint(claimed: &str, client_fp: &Option<String>) -> Result<String, ()> {
    match client_fp {
        Some(fp) if !claimed.is_empty() && !claimed.eq_ignore_ascii_case(fp) => Err(()),
        Some(fp) => Ok(fp.clone()),
        None => Ok(claimed.to_string()),
    }
}

async fn on_register(svc: &DropSvc, ip: IpAddr, client_fp: Option<String>, req: Request<Incoming>) -> Resp {
    let Some(info) = read_json::<InfoDto>(req, 64 * 1024).await else { return status(StatusCode::BAD_REQUEST) };
    let Ok(fp) = sender_fingerprint(&info.fingerprint, &client_fp) else { return status(StatusCode::FORBIDDEN) };
    if !fp.is_empty() && fp != svc.ls.fingerprint() {
        svc.upsert_ls_peer(peer_from(&info, ip, fp));
    }
    json(&my_info(svc, None))
}

fn peer_from(info: &InfoDto, ip: IpAddr, fingerprint: String) -> LsPeer {
    LsPeer {
        fingerprint,
        alias: if info.alias.trim().is_empty() { ip.to_string() } else { info.alias.chars().take(64).collect() },
        model: info.device_model.clone().filter(|m| !m.is_empty()),
        device_type: info.device_type.clone(),
        ip,
        port: info.port.unwrap_or(DEFAULT_PORT),
        https: info.protocol.as_deref() != Some("http"),
        last_seen: now_ms(),
    }
}

fn recent(map: &Mutex<HashMap<IpAddr, Vec<Instant>>>, ip: IpAddr, window: Duration) -> usize {
    let mut g = map.lock().unwrap();
    let v = g.entry(ip).or_default();
    v.retain(|t| t.elapsed() < window);
    v.len()
}

fn bump(map: &Mutex<HashMap<IpAddr, Vec<Instant>>>, ip: IpAddr) {
    map.lock().unwrap().entry(ip).or_default().push(Instant::now());
}

async fn on_prepare(svc: &DropSvc, ip: IpAddr, client_fp: Option<String>, req: Request<Incoming>) -> Resp {
    let s = svc.settings();
    if !s.drop.receive {
        return status(StatusCode::FORBIDDEN);
    }
    // Someone who was turned down three times in a minute gets "too many requests"
    // without bothering the user again.
    if recent(&svc.ls.declines, ip, Duration::from_secs(60)) >= 3 || recent(&svc.ls.pin_fails, ip, Duration::from_secs(300)) >= 3 {
        return status(StatusCode::TOO_MANY_REQUESTS);
    }
    let pin = s.drop.localsend.pin.trim().to_string();
    if !pin.is_empty() {
        let given = query(&req).get("pin").cloned().unwrap_or_default();
        if given != pin {
            if !given.is_empty() {
                bump(&svc.ls.pin_fails, ip);
            }
            return status(StatusCode::UNAUTHORIZED);
        }
    }
    if svc.ls.session.lock().unwrap().is_some() || svc.ls.asking.load(Ordering::SeqCst) {
        return status(StatusCode::CONFLICT);
    }
    let Some(body) = read_json::<PrepareUploadDto>(req, 32 * 1024 * 1024).await else { return status(StatusCode::BAD_REQUEST) };
    let Ok(fp) = sender_fingerprint(&body.info.fingerprint, &client_fp) else { return status(StatusCode::FORBIDDEN) };
    if body.files.is_empty() || body.files.len() > 20_000 {
        return status(StatusCode::BAD_REQUEST);
    }
    // Check every name before showing anything.
    let mut checked: Vec<(FileDto, Vec<String>)> = Vec::new();
    for f in body.files.values() {
        match files::sanitize_rel_path(&f.file_name) {
            Ok(parts) => checked.push((f.clone(), parts)),
            Err(e) => {
                log::warn!("LocalSend request from {ip} refused: {e}");
                return status(StatusCode::BAD_REQUEST);
            }
        }
    }
    checked.sort_by(|a, b| a.1.join("/").cmp(&b.1.join("/")));
    let peer = peer_from(&body.info, ip, fp.clone());
    let kind = super::ls_kind(&peer);
    svc.upsert_ls_peer(peer.clone());

    // A text message: one text file with its content in the preview.
    let message = if checked.len() == 1 && checked[0].0.file_type.starts_with("text/") {
        checked[0].0.preview.clone()
    } else {
        None
    };
    let dest = files::receive_dir(&s.drop.receive_dir);
    let total: u64 = checked.iter().map(|(f, _)| f.size).sum();
    let request = IncomingRequest {
        id: uuid::Uuid::new_v4().to_string(),
        protocol: "localsend".into(),
        sender: peer.alias.clone(),
        sender_kind: kind.clone(),
        sender_model: peer.model.clone(),
        address: ip.to_string(),
        fingerprint: Some(fp.chars().take(8).collect()),
        files: checked.iter().map(|(f, p)| RequestFile { name: p.join("/"), size: f.size, mime: f.file_type.clone() }).collect(),
        total,
        message: message.clone().map(|m| m.chars().take(100_000).collect()),
        urls: vec![],
        preview: None,
        dest: dest.to_string_lossy().into(),
        free_space: super::free_space(&dest),
        received_at: now_ms(),
        expires_at: now_ms() + super::REQUEST_TIMEOUT.as_millis() as i64,
    };
    svc.ls.asking.store(true, Ordering::SeqCst);
    let accepted = svc.ask(request.clone()).await;
    svc.ls.asking.store(false, Ordering::SeqCst);

    if let Some(m) = message {
        let mut t = Transfer::new("receive", "localsend", &peer.alias, &kind, vec![]);
        t.message = Some(m.chars().take(100_000).collect());
        let id = svc.add_transfer(t);
        if accepted {
            svc.finish(&id, "done", None);
            return status(StatusCode::NO_CONTENT);
        }
        bump(&svc.ls.declines, ip);
        svc.finish(&id, "declined", None);
        return status(StatusCode::FORBIDDEN);
    }

    let tfiles: Vec<TransferFile> = checked
        .iter()
        .map(|(f, p)| TransferFile { name: p.join("/"), size: f.size, done: 0, state: "queued".into(), path: None, error: None })
        .collect();
    let mut t = Transfer::new("receive", "localsend", &peer.alias, &kind, tfiles);
    if !accepted {
        bump(&svc.ls.declines, ip);
        let id = svc.add_transfer(t);
        svc.finish(&id, "declined", None);
        return status(StatusCode::FORBIDDEN);
    }
    let sid = uuid::Uuid::new_v4().to_string();
    let staging = match files::staging_dir(&format!("ls-{sid}")) {
        Ok(p) => p,
        Err(e) => {
            let id = svc.add_transfer(t);
            svc.finish(&id, "failed", Some(format!("Couldn't create a staging folder: {e}")));
            return status(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    if let Err(e) = std::fs::create_dir_all(&dest) {
        let id = svc.add_transfer(t);
        svc.finish(&id, "failed", Some(format!("Couldn't open {}: {e}", dest.display())));
        return status(StatusCode::INTERNAL_SERVER_ERROR);
    }
    t.state = "waiting".into();
    t.location = Some(dest.to_string_lossy().into());
    let cancel = t.cancel.clone();
    let tid = svc.add_transfer(t);
    let mut map = HashMap::new();
    let mut tokens = HashMap::new();
    for (i, (f, parts)) in checked.into_iter().enumerate() {
        let token = uuid::Uuid::new_v4().simple().to_string();
        tokens.insert(f.id.clone(), token.clone());
        map.insert(f.id.clone(), RecvFile { token, parts, size: f.size, sha256: f.sha256.map(|h| h.to_ascii_lowercase()), index: i, state: 0 });
    }
    *svc.ls.session.lock().unwrap() = Some(Arc::new(RecvSession {
        id: sid.clone(),
        transfer: tid,
        ip,
        files: Mutex::new(map),
        dest,
        staging,
        placement: Mutex::new(Placement::default()),
        cancel,
        active: AtomicUsize::new(0),
        last: Mutex::new(Instant::now()),
    }));
    json(&PrepareUploadResponse { session_id: sid, files: tokens })
}

async fn on_upload(svc: &DropSvc, ip: IpAddr, req: Request<Incoming>) -> Resp {
    let q = query(&req);
    let (Some(sid), Some(fid), Some(token)) = (q.get("sessionId"), q.get("fileId"), q.get("token")) else {
        return status(StatusCode::BAD_REQUEST);
    };
    let Some(sess) = svc.ls.session.lock().unwrap().clone() else { return status(StatusCode::CONFLICT) };
    if &sess.id != sid {
        return status(StatusCode::CONFLICT);
    }
    if sess.ip != ip || sess.cancel.load(Ordering::SeqCst) {
        return status(StatusCode::FORBIDDEN);
    }
    let (index, size, parts, sha) = {
        let mut g = sess.files.lock().unwrap();
        let Some(f) = g.get_mut(fid) else { return status(StatusCode::FORBIDDEN) };
        if &f.token != token || f.state == 1 || f.state == 2 {
            return status(StatusCode::FORBIDDEN);
        }
        f.state = 1;
        (f.index, f.size, f.parts.clone(), f.sha256.clone())
    };
    sess.active.fetch_add(1, Ordering::SeqCst);
    *sess.last.lock().unwrap() = Instant::now();
    svc.update(&sess.transfer, |t| {
        t.state = "transferring".into();
        if let Some(f) = t.files.get_mut(index) {
            f.state = "sending".into();
        }
    });
    let result = receive_body(svc, &sess, index, size, sha.as_deref(), req.into_body()).await;
    sess.active.fetch_sub(1, Ordering::SeqCst);
    *sess.last.lock().unwrap() = Instant::now();
    let staged = sess.staging.join(format!("{index}.part"));
    let outcome = match result {
        Ok(()) => {
            let placed = {
                let dest = sess.dest.clone();
                let mut pl = sess.placement.lock().unwrap();
                pl.parent_for(&dest, &parts).and_then(|dir| files::place_file(&staged, &dir, parts.last().unwrap()))
            };
            match placed {
                Ok(p) => Ok(p),
                Err(e) => Err((StatusCode::INTERNAL_SERVER_ERROR, format!("Couldn't save: {e}"))),
            }
        }
        Err(e) => Err(e),
    };
    let _ = std::fs::remove_file(&staged);
    let code = match &outcome {
        Ok(_) => StatusCode::OK,
        Err((c, _)) => *c,
    };
    {
        let mut g = sess.files.lock().unwrap();
        if let Some(f) = g.get_mut(fid) {
            f.state = if outcome.is_ok() { 2 } else { 3 };
        }
    }
    svc.update(&sess.transfer, |t| {
        if let Some(f) = t.files.get_mut(index) {
            match &outcome {
                Ok(p) => {
                    f.state = "done".into();
                    f.path = Some(p.to_string_lossy().into());
                }
                Err((_, e)) => {
                    f.state = "failed".into();
                    f.error = Some(e.clone());
                    t.done = t.done.saturating_sub(f.done);
                    f.done = 0;
                }
            }
        }
    });
    maybe_finish_session(svc, &sess);
    status(code)
}

/// Stream one file into staging, checking size and (if given) SHA-256.
async fn receive_body(svc: &DropSvc, sess: &RecvSession, index: usize, size: u64, sha: Option<&str>, mut body: Incoming) -> Result<(), (StatusCode, String)> {
    let staged = sess.staging.join(format!("{index}.part"));
    let _ = std::fs::remove_file(&staged);
    let mut opts = tokio::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    // The staging folder itself is 0700; the file gets normal permissions
    // because it is moved, not copied, into the receive folder.
    #[cfg(unix)]
    opts.mode(0o644);
    let mut out = opts.open(&staged).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let mut hasher = Sha256::new();
    let mut written: u64 = 0;
    while let Some(frame) = body.frame().await {
        if sess.cancel.load(Ordering::SeqCst) {
            return Err((StatusCode::FORBIDDEN, "Cancelled".into()));
        }
        let frame = frame.map_err(|e| (StatusCode::BAD_REQUEST, format!("Connection lost: {e}")))?;
        let Ok(data) = frame.into_data() else { continue };
        written += data.len() as u64;
        if written > size {
            return Err((StatusCode::BAD_REQUEST, "The sender sent more data than announced".into()));
        }
        if sha.is_some() {
            hasher.update(&data);
        }
        out.write_all(&data).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("Couldn't write: {e}")))?;
        svc.add_progress(&sess.transfer, index, data.len() as u64);
        *sess.last.lock().unwrap() = Instant::now();
    }
    out.flush().await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    out.sync_all().await.ok();
    if written != size {
        return Err((StatusCode::BAD_REQUEST, format!("Incomplete file ({written} of {size} bytes)")));
    }
    if let Some(exp) = sha {
        let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if got != exp {
            return Err((StatusCode::UNPROCESSABLE_ENTITY, "Checksum mismatch: the file was damaged in transit".into()));
        }
    }
    Ok(())
}

fn maybe_finish_session(svc: &DropSvc, sess: &Arc<RecvSession>) {
    let (all_done, failed, total) = {
        let g = sess.files.lock().unwrap();
        (g.values().all(|f| f.state >= 2), g.values().filter(|f| f.state == 3).count(), g.len())
    };
    if !all_done {
        return;
    }
    end_session(svc, sess);
    if failed == 0 {
        svc.finish(&sess.transfer, "done", None);
    } else if failed == total {
        svc.finish(&sess.transfer, "failed", Some("No files were received".into()));
    } else {
        svc.finish(&sess.transfer, "done", Some(format!("{failed} of {total} files failed")));
    }
}

fn end_session(svc: &DropSvc, sess: &Arc<RecvSession>) {
    let mut g = svc.ls.session.lock().unwrap();
    if g.as_ref().is_some_and(|s| s.id == sess.id) {
        *g = None;
    }
    drop(g);
    let _ = std::fs::remove_dir_all(&sess.staging);
}

fn on_cancel(svc: &DropSvc, ip: IpAddr, req: Request<Incoming>) -> Resp {
    let q = query(&req);
    let sess = svc.ls.session.lock().unwrap().clone();
    if let Some(sess) = sess {
        if sess.ip == ip && q.get("sessionId").is_none_or(|s| *s == sess.id) {
            sess.cancel.store(true, Ordering::SeqCst);
            end_session(svc, &sess);
            svc.finish(&sess.transfer, "cancelled", Some(format!("{} cancelled the transfer", svc.transfer(&sess.transfer).map(|t| t.peer).unwrap_or_default())));
        }
    }
    status(StatusCode::OK)
}

/// Every second: end sessions the user cancelled, or that went quiet for 5 minutes.
pub async fn housekeeping(svc: &DropSvc) {
    let sess = svc.ls.session.lock().unwrap().clone();
    let Some(sess) = sess else { return };
    if sess.cancel.load(Ordering::SeqCst) {
        if sess.active.load(Ordering::SeqCst) == 0 {
            end_session(svc, &sess);
        }
        svc.finish(&sess.transfer, "cancelled", None);
        if sess.active.load(Ordering::SeqCst) == 0 {
            return;
        }
    }
    let idle = sess.last.lock().unwrap().elapsed();
    if sess.active.load(Ordering::SeqCst) == 0 && idle > Duration::from_secs(300) {
        end_session(svc, &sess);
        svc.finish(&sess.transfer, "failed", Some("The sender stopped sending".into()));
    }
}

// ---------- discovery ----------

/// IPv4 interfaces that are up (not loopback or container bridges): (name, address, netmask).
pub fn interfaces() -> Vec<(String, Ipv4Addr, Ipv4Addr)> {
    let mut out = Vec::new();
    let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills a linked list that we free with freeifaddrs.
    unsafe {
        if libc::getifaddrs(&mut ifap) != 0 {
            return out;
        }
        let mut cur = ifap;
        while !cur.is_null() {
            let ifa = &*cur;
            cur = ifa.ifa_next;
            if ifa.ifa_addr.is_null() || (*ifa.ifa_addr).sa_family as i32 != libc::AF_INET {
                continue;
            }
            if ifa.ifa_flags & libc::IFF_UP as u32 == 0 || ifa.ifa_flags & libc::IFF_LOOPBACK as u32 != 0 {
                continue;
            }
            let name = std::ffi::CStr::from_ptr(ifa.ifa_name).to_string_lossy().to_string();
            if ["docker", "veth", "br-", "virbr", "vmnet", "vboxnet", "awdl", "llw"].iter().any(|p| name.starts_with(p)) {
                continue;
            }
            let addr = &*(ifa.ifa_addr as *const libc::sockaddr_in);
            let ip = Ipv4Addr::from(u32::from_be(addr.sin_addr.s_addr));
            let mask = if ifa.ifa_netmask.is_null() {
                Ipv4Addr::new(255, 255, 255, 0)
            } else {
                Ipv4Addr::from(u32::from_be((*(ifa.ifa_netmask as *const libc::sockaddr_in)).sin_addr.s_addr))
            };
            out.push((name, ip, mask));
        }
        libc::freeifaddrs(ifap);
    }
    out
}

fn start_multicast(svc: &DropSvc) {
    let sock = (|| -> std::io::Result<std::net::UdpSocket> {
        let s = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::DGRAM, Some(socket2::Protocol::UDP))?;
        s.set_reuse_address(true)?;
        s.set_reuse_port(true)?;
        s.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, DEFAULT_PORT)).into())?;
        let mut joined = 0;
        for (_, ip, _) in interfaces() {
            if s.join_multicast_v4(&MULTICAST_GROUP, &ip).is_ok() {
                joined += 1;
            }
        }
        if joined == 0 {
            s.join_multicast_v4(&MULTICAST_GROUP, &Ipv4Addr::UNSPECIFIED)?;
        }
        s.set_nonblocking(true)?;
        Ok(s.into())
    })();
    let sock = match sock.and_then(tokio::net::UdpSocket::from_std) {
        Ok(s) => s,
        Err(e) => {
            svc.set_status("localsend", "error", format!("Couldn't listen for nearby devices (UDP {DEFAULT_PORT}): {e}"));
            return;
        }
    };
    let (tx, mut rx) = watch::channel(false);
    *svc.ls.udp.lock().unwrap() = Some(tx);
    let svc = svc.clone();
    tauri::async_runtime::spawn(async move {
        let mut buf = vec![0u8; 8192];
        loop {
            tokio::select! {
                _ = rx.changed() => break,
                r = sock.recv_from(&mut buf) => {
                    let Ok((n, from)) = r else { continue };
                    let Ok(info) = serde_json::from_slice::<InfoDto>(&buf[..n]) else { continue };
                    on_announcement(&svc, info, canonical_ip(from.ip())).await;
                }
            }
        }
    });
}

async fn on_announcement(svc: &DropSvc, info: InfoDto, ip: IpAddr) {
    if info.fingerprint.is_empty() || info.fingerprint == svc.ls.fingerprint() || !is_local(&ip) {
        return;
    }
    svc.upsert_ls_peer(peer_from(&info, ip, info.fingerprint.clone()));
    if info.announce != Some(true) || !svc.ls.server_running() {
        return;
    }
    // Answer: register with them over HTTP(S); if that fails, a UDP reply.
    let svc = svc.clone();
    tauri::async_runtime::spawn(async move {
        let port = info.port.unwrap_or(DEFAULT_PORT);
        let https = info.protocol.as_deref() != Some("http");
        if register_with(&svc, ip, port, https).await.is_err() {
            send_multicast(&my_info(&svc, Some(false))).await;
        }
    });
}

/// `POST /register` to one address; adds the device on success.
async fn register_with(svc: &DropSvc, ip: IpAddr, port: u16, https: bool) -> Result<(), String> {
    let id = svc.ls.id().ok_or("no identity")?;
    let seen = Arc::new(Mutex::new(None));
    let c = client(&id, None, seen.clone(), Some(Duration::from_secs(3)))?;
    let url = format!("{}://{}{API}/register", if https { "https" } else { "http" }, host_port(ip, port));
    let resp = c.post(url).json(&my_info(svc, None)).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(resp.status().to_string());
    }
    let mut info: InfoDto = resp.json().await.map_err(|e| e.to_string())?;
    info.port = Some(port);
    info.protocol = Some(if https { "https".into() } else { "http".into() });
    let fp = if https { seen.lock().unwrap().clone().unwrap_or_default() } else { info.fingerprint.clone() };
    if !fp.is_empty() && fp != svc.ls.fingerprint() {
        svc.upsert_ls_peer(peer_from(&info, ip, fp));
    }
    Ok(())
}

fn host_port(ip: IpAddr, port: u16) -> String {
    match ip {
        IpAddr::V6(v) => format!("[{v}]:{port}"),
        IpAddr::V4(v) => format!("{v}:{port}"),
    }
}

async fn send_multicast(info: &InfoDto) {
    let Ok(msg) = serde_json::to_vec(info) else { return };
    let _ = tokio::task::spawn_blocking(move || {
        let ifs = interfaces();
        let targets: Vec<Option<Ipv4Addr>> = if ifs.is_empty() { vec![None] } else { ifs.iter().map(|i| Some(i.1)).collect() };
        for iface in targets {
            let Ok(s) = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::DGRAM, Some(socket2::Protocol::UDP)) else { continue };
            if let Some(ip) = iface {
                let _ = s.set_multicast_if_v4(&ip);
            }
            let _ = s.set_multicast_ttl_v4(1);
            let _ = s.send_to(&msg, &SocketAddr::from((MULTICAST_GROUP, DEFAULT_PORT)).into());
        }
    })
    .await;
}

pub async fn announce(svc: &DropSvc) {
    if svc.ls.id().is_none() || svc.ls.udp.lock().unwrap().is_none() {
        return;
    }
    send_multicast(&my_info(svc, Some(true))).await;
}

/// Announce again, and with `scan` also try every address of the local /24 networks
/// (for Wi-Fi that blocks multicast; LocalSend calls this "legacy" discovery).
pub async fn refresh(svc: &DropSvc, scan: bool) {
    let s = svc.settings();
    if !s.drop.enabled || !s.drop.localsend.enabled {
        return;
    }
    announce(svc).await;
    if !scan {
        return;
    }
    use futures_util::StreamExt;
    let mut targets = Vec::new();
    for (_, ip, _) in interfaces() {
        if !ip.is_private() {
            continue;
        }
        let o = ip.octets();
        for last in 1..=254u8 {
            if last != o[3] {
                targets.push(IpAddr::V4(Ipv4Addr::new(o[0], o[1], o[2], last)));
            }
        }
    }
    targets.dedup();
    futures_util::stream::iter(targets)
        .for_each_concurrent(64, |ip| {
            let svc = svc.clone();
            async move {
                if let Err(e) = register_with(&svc, ip, DEFAULT_PORT, true).await {
                    // An HTTP-only device answers TLS with garbage, not a refused connection.
                    if !e.contains("onnect") && !e.contains("timed out") {
                        let _ = register_with(&svc, ip, DEFAULT_PORT, false).await;
                    }
                }
            }
        })
        .await;
}

// ---------- sending ----------

pub async fn send(svc: &DropSvc, fingerprint: &str, paths: Vec<String>, text: Option<String>) -> Result<String, String> {
    let peer = svc.ls_peer(fingerprint).ok_or("That device isn't nearby any more.")?;
    if !is_local(&peer.ip) {
        return Err("NEXUS Drop only sends to devices on your local network.".into());
    }
    let items: Vec<Outgoing> = match &text {
        Some(t) if !t.trim().is_empty() => vec![],
        _ => tokio::task::spawn_blocking(move || files::collect(&paths)).await.map_err(|e| e.to_string())??,
    };
    let kind = super::ls_kind(&peer);
    let tfiles = if let Some(t) = &text {
        vec![TransferFile { name: "Message".into(), size: t.len() as u64, done: 0, state: "queued".into(), path: None, error: None }]
    } else {
        items.iter().map(|o| TransferFile { name: o.name.clone(), size: o.size, done: 0, state: "queued".into(), path: None, error: None }).collect()
    };
    let mut t = Transfer::new("send", "localsend", &peer.alias, &kind, tfiles);
    t.message = text.clone();
    t.state = "waiting".into();
    let pin_slot = Arc::new(Mutex::new(None));
    t.pin = Some(pin_slot.clone());
    let cancel = t.cancel.clone();
    let id = svc.add_transfer(t);
    let (svc2, id2) = (svc.clone(), id.clone());
    tauri::async_runtime::spawn(async move {
        let r = run_send(&svc2, &id2, &peer, items, text, cancel.clone(), pin_slot).await;
        match r {
            Ok(state) => svc2.finish(&id2, state, None),
            Err(e) if cancel.load(Ordering::SeqCst) => svc2.finish(&id2, "cancelled", if e.is_empty() { None } else { Some(e) }),
            Err(e) => svc2.finish(&id2, "failed", Some(e)),
        }
    });
    Ok(id)
}

async fn until_cancelled(flag: Arc<AtomicBool>) {
    while !flag.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

fn friendly(e: reqwest::Error) -> String {
    let mut s = e.to_string();
    let mut src: Option<&dyn std::error::Error> = std::error::Error::source(&e);
    while let Some(x) = src {
        s = x.to_string();
        src = x.source();
    }
    if e.is_connect() {
        format!("Couldn't connect to the device ({s}). Is LocalSend open and on the same network?")
    } else if e.is_timeout() {
        "The device stopped responding.".into()
    } else {
        s
    }
}

async fn run_send(
    svc: &DropSvc,
    id: &str,
    peer: &LsPeer,
    items: Vec<Outgoing>,
    text: Option<String>,
    cancel: Arc<AtomicBool>,
    pin_slot: Arc<Mutex<Option<oneshot::Sender<Option<String>>>>>,
) -> Result<&'static str, String> {
    let me = svc.ls.id().ok_or("LocalSend isn't ready yet")?;
    let expected = if peer.https { Some(peer.fingerprint.clone()) } else { None };
    let base = format!("{}://{}{API}", if peer.https { "https" } else { "http" }, host_port(peer.ip, peer.port));
    // Waiting for the other person to accept can take a while; uploads have no limit.
    let ask_client = client(&me, expected.clone(), Arc::new(Mutex::new(None)), Some(Duration::from_secs(600)))?;
    let up_client = client(&me, expected, Arc::new(Mutex::new(None)), None)?;

    let mut dto_files = HashMap::new();
    let mut order: Vec<(String, usize)> = Vec::new();
    if let Some(t) = &text {
        let fid = uuid::Uuid::new_v4().to_string();
        dto_files.insert(fid.clone(), FileDto { id: fid.clone(), file_name: format!("{fid}.txt"), size: t.len() as u64, file_type: "text/plain".into(), sha256: None, preview: Some(t.clone()) });
    } else {
        for (i, o) in items.iter().enumerate() {
            let fid = uuid::Uuid::new_v4().to_string();
            dto_files.insert(fid.clone(), FileDto { id: fid.clone(), file_name: o.name.clone(), size: o.size, file_type: o.mime.clone(), sha256: None, preview: None });
            order.push((fid, i));
        }
    }
    let body = PrepareUploadDto { info: my_info(svc, None), files: dto_files };

    let mut pin: Option<String> = None;
    let prepared: PrepareUploadResponse = loop {
        let mut url = format!("{base}/prepare-upload");
        if let Some(p) = &pin {
            url.push_str(&format!("?pin={}", p.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>()));
        }
        let req = ask_client.post(url).json(&body).send();
        let resp = tokio::select! {
            r = req => r.map_err(friendly)?,
            _ = until_cancelled(cancel.clone()) => return Err(String::new()),
        };
        match resp.status().as_u16() {
            200 => break resp.json().await.map_err(|e| format!("Unexpected answer from the device: {e}"))?,
            204 => {
                svc.update(id, |t| {
                    t.done = t.total;
                    for f in t.files.iter_mut() {
                        f.done = f.size;
                    }
                });
                return Ok("done");
            }
            401 => {
                let (tx, rx) = oneshot::channel();
                *pin_slot.lock().unwrap() = Some(tx);
                let retry = pin.is_some();
                svc.update(id, |t| {
                    t.state = "pin".into();
                    t.error = if retry { Some("Wrong PIN".into()) } else { None };
                });
                match rx.await {
                    Ok(Some(p)) if !p.trim().is_empty() => {
                        pin = Some(p.trim().to_string());
                        svc.update(id, |t| {
                            t.state = "waiting".into();
                            t.error = None;
                        });
                    }
                    _ => {
                        cancel.store(true, Ordering::SeqCst);
                        return Err(String::new());
                    }
                }
            }
            403 => return Ok("declined"),
            409 => return Err("The device is busy with another transfer. Try again in a moment.".into()),
            429 => return Err("The device refused: too many requests (or wrong PINs). Wait a minute and try again.".into()),
            c => return Err(format!("The device answered with an error ({c}).")),
        }
    };
    *pin_slot.lock().unwrap() = None;
    svc.update(id, |t| t.state = "transferring".into());

    let session = prepared.session_id.clone();
    let result = upload_all(svc, id, &up_client, &base, &prepared, &order, &items, cancel.clone()).await;
    if cancel.load(Ordering::SeqCst) || result.is_err() {
        let _ = ask_client.post(format!("{base}/cancel?sessionId={session}")).timeout(Duration::from_secs(3)).send().await;
    }
    result.map(|_| "done")
}

#[allow(clippy::too_many_arguments)]
async fn upload_all(
    svc: &DropSvc,
    id: &str,
    c: &reqwest::Client,
    base: &str,
    prepared: &PrepareUploadResponse,
    order: &[(String, usize)],
    items: &[Outgoing],
    cancel: Arc<AtomicBool>,
) -> Result<(), String> {
    let mut sent = 0;
    for (fid, i) in order {
        let Some(token) = prepared.files.get(fid) else {
            svc.update(id, |t| {
                if let Some(f) = t.files.get_mut(*i) {
                    f.state = "skipped".into();
                }
            });
            continue;
        };
        if cancel.load(Ordering::SeqCst) {
            return Err(String::new());
        }
        svc.update(id, |t| {
            if let Some(f) = t.files.get_mut(*i) {
                f.state = "sending".into();
            }
        });
        let item = &items[*i];
        let file = tokio::fs::File::open(&item.path).await.map_err(|e| format!("{}: {e}", item.name))?;
        let (svc2, id2, idx, flag) = (svc.clone(), id.to_string(), *i, cancel.clone());
        let stream = futures_util::stream::unfold(Some(file), move |state| {
            let (svc2, id2, flag) = (svc2.clone(), id2.clone(), flag.clone());
            async move {
                use tokio::io::AsyncReadExt;
                let mut f = state?;
                if flag.load(Ordering::SeqCst) {
                    return Some((Err(std::io::Error::other("cancelled")), None));
                }
                let mut buf = vec![0u8; 256 * 1024];
                match f.read(&mut buf).await {
                    Ok(0) => None,
                    Ok(n) => {
                        buf.truncate(n);
                        svc2.add_progress(&id2, idx, n as u64);
                        Some((Ok::<Vec<u8>, std::io::Error>(buf), Some(f)))
                    }
                    Err(e) => Some((Err(e), None)),
                }
            }
        });
        let url = format!(
            "{base}/upload?sessionId={}&fileId={}&token={}",
            enc(&prepared.session_id),
            enc(fid),
            enc(token)
        );
        let resp = c
            .post(url)
            .header(reqwest::header::CONTENT_LENGTH, item.size)
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(reqwest::Body::wrap_stream(stream))
            .send()
            .await;
        let failed = match resp {
            Ok(r) if r.status().is_success() => None,
            Ok(r) if r.status().as_u16() == 403 && !cancel.load(Ordering::SeqCst) => {
                return Err("The receiver cancelled the transfer.".into());
            }
            Ok(r) if r.status().as_u16() == 422 => Some("The receiver found the file damaged (checksum)".to_string()),
            Ok(r) => Some(format!("The device answered {}", r.status())),
            Err(_) if cancel.load(Ordering::SeqCst) => return Err(String::new()),
            Err(e) => return Err(friendly(e)),
        };
        svc.update(id, |t| {
            if let Some(f) = t.files.get_mut(*i) {
                match &failed {
                    None => f.state = "done".into(),
                    Some(e) => {
                        f.state = "failed".into();
                        f.error = Some(e.clone());
                    }
                }
            }
        });
        if failed.is_none() {
            sent += 1;
        }
    }
    if sent == 0 && !order.is_empty() {
        return Err("No files were accepted.".into());
    }
    Ok(())
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

// ---------- network check ----------

#[derive(Serialize, Clone, Debug)]
pub struct NetCheck {
    pub interfaces: Vec<(String, String)>,
    pub port: u16,
    pub server: bool,
    pub multicast: bool,
    /// "ufw" | "firewalld" | "nftables" | "iptables" | ""
    pub firewall: String,
    pub firewall_hint: String,
}

pub fn net_check(svc: &DropSvc) -> NetCheck {
    let port = svc.ls.port();
    let active = |unit: &str| {
        std::process::Command::new("systemctl")
            .args(["is-active", "--quiet", unit])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    };
    let (firewall, hint) = if active("ufw") {
        ("ufw", format!("sudo ufw allow {port}/tcp && sudo ufw allow {DEFAULT_PORT}/udp"))
    } else if active("firewalld") {
        ("firewalld", format!("sudo firewall-cmd --permanent --add-port={port}/tcp --add-port={DEFAULT_PORT}/udp && sudo firewall-cmd --reload"))
    } else if active("nftables") {
        ("nftables", format!("Allow incoming TCP {port} and UDP {DEFAULT_PORT} (multicast 224.0.0.167) in /etc/nftables.conf"))
    } else if active("iptables") {
        ("iptables", format!("sudo iptables -A INPUT -p tcp --dport {port} -j ACCEPT && sudo iptables -A INPUT -p udp --dport {DEFAULT_PORT} -j ACCEPT"))
    } else {
        ("", String::new())
    };
    NetCheck {
        interfaces: interfaces().into_iter().map(|(n, ip, _)| (n, ip.to_string())).collect(),
        port,
        server: svc.ls.server_running(),
        multicast: svc.ls.udp.lock().unwrap().is_some(),
        firewall: firewall.into(),
        firewall_hint: hint,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_only() {
        for ok in ["192.168.1.4", "10.0.0.2", "172.16.5.1", "169.254.1.1", "100.100.1.1", "fe80::1", "fd00::5", "127.0.0.1"] {
            assert!(is_private(&ok.parse().unwrap()), "{ok}");
        }
        for bad in ["8.8.8.8", "1.1.1.1", "2001:4860::8888", "100.128.0.1"] {
            assert!(!is_private(&bad.parse().unwrap()), "{bad}");
        }
    }

    #[test]
    fn percent_decoding() {
        assert_eq!(pct_decode("a%20b+c").unwrap(), "a b c");
        assert_eq!(pct_decode("abc").unwrap(), "abc");
        assert_eq!(enc("a b/c"), "a%20b%2Fc");
    }

    #[test]
    fn wire_format_matches_spec() {
        let v: InfoDto = serde_json::from_str(
            r#"{"alias":"Nice Orange","version":"2.0","deviceModel":"Samsung","deviceType":"mobile","fingerprint":"x","port":53317,"protocol":"https","download":true,"announce":true}"#,
        )
        .unwrap();
        assert_eq!(v.device_model.as_deref(), Some("Samsung"));
        assert_eq!(v.announce, Some(true));
        let s = serde_json::to_value(InfoDto { alias: "a".into(), version: "2.2".into(), fingerprint: "f".into(), ..Default::default() }).unwrap();
        assert!(s.get("deviceModel").is_some() && s.get("announce").is_none());
        let p: PrepareUploadResponse = serde_json::from_str(r#"{"sessionId":"s","files":{"a":"t"}}"#).unwrap();
        assert_eq!(p.files["a"], "t");
    }

    #[test]
    fn sender_identity_must_match_certificate() {
        assert_eq!(sender_fingerprint("ABC", &Some("abc".into())), Ok("abc".into()));
        assert!(sender_fingerprint("ABC", &Some("DEF".into())).is_err());
        assert_eq!(sender_fingerprint("", &Some("DEF".into())), Ok("DEF".into()));
        assert_eq!(sender_fingerprint("ABC", &None), Ok("ABC".into()));
    }
}
