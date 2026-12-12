//! Now playing, through MPRIS (org.mpris.MediaPlayer2.* on the session bus).
//! Every player on Linux speaks it: Spotify, Elisa, VLC, mpv (with mpv-mpris),
//! Firefox and Chromium tabs, and Plasma's own media controls use it too.
//!
//! A background task listens for PropertiesChanged / NameOwnerChanged signals and
//! emits `media-changed` to the Notch, so nothing is polled while music isn't changing.

use futures_util::StreamExt;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter};
use zbus::zvariant::{OwnedValue, Value};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct MediaState {
    /// Bus name of the player, used to send controls to the right one.
    pub player: String,
    /// Friendly name ("Spotify", "Firefox").
    pub identity: String,
    pub desktop_entry: String,
    /// "Playing" | "Paused" | "Stopped"
    pub status: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art_url: String,
    /// Track length and position in microseconds (0 when unknown).
    pub length_us: i64,
    pub position_us: i64,
    pub rate: f64,
    pub can_next: bool,
    pub can_prev: bool,
    pub can_pause: bool,
    pub can_play: bool,
    pub can_seek: bool,
}

/// Players seen playing, most recent last, so "the" player is the one you used last.
static RECENT: Mutex<Vec<String>> = Mutex::new(Vec::new());
static ART: Mutex<Option<(String, String)>> = Mutex::new(None);

async fn players(conn: &zbus::Connection) -> Vec<String> {
    let Ok(dbus) = zbus::fdo::DBusProxy::new(conn).await else { return vec![] };
    dbus.list_names()
        .await
        .map(|v| v.into_iter().map(|n| n.to_string()).filter(|n| n.starts_with(PREFIX)).collect())
        .unwrap_or_default()
}

async fn props(conn: &zbus::Connection, name: &str, iface: &str) -> HashMap<String, OwnedValue> {
    let reply = conn
        .call_method(Some(name), PATH, Some("org.freedesktop.DBus.Properties"), "GetAll", &(iface,))
        .await;
    match reply {
        Ok(m) => m.body().deserialize::<HashMap<String, OwnedValue>>().unwrap_or_default(),
        Err(_) => HashMap::new(),
    }
}

fn s(v: Option<&OwnedValue>) -> String {
    v.and_then(|v| String::try_from(v.clone()).ok()).unwrap_or_default()
}

fn b(v: Option<&OwnedValue>) -> bool {
    v.and_then(|v| bool::try_from(v.clone()).ok()).unwrap_or(false)
}

fn int(v: Option<&OwnedValue>) -> i64 {
    match v.map(|v| &**v) {
        Some(Value::I64(x)) => *x,
        Some(Value::U64(x)) => *x as i64,
        Some(Value::I32(x)) => *x as i64,
        Some(Value::U32(x)) => *x as i64,
        Some(Value::F64(x)) => *x as i64,
        _ => 0,
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a.iter().filter_map(|x| if let Value::Str(s) = x { Some(s.to_string()) } else { None }).collect(),
        Some(Value::Str(s)) => vec![s.to_string()],
        Some(Value::Value(inner)) => strings(Some(inner)),
        _ => vec![],
    }
}

fn meta_str(m: &HashMap<String, OwnedValue>, key: &str) -> String {
    match m.get(key).map(|v| &**v) {
        Some(Value::Str(s)) => s.to_string(),
        Some(Value::ObjectPath(p)) => p.to_string(),
        Some(other) => strings(Some(other)).join(", "),
        None => String::new(),
    }
}

async fn read_player(conn: &zbus::Connection, name: &str) -> Option<MediaState> {
    let p = props(conn, name, PLAYER).await;
    if p.is_empty() {
        return None;
    }
    let root = props(conn, name, "org.mpris.MediaPlayer2").await;
    let meta: HashMap<String, OwnedValue> = p
        .get("Metadata")
        .and_then(|v| HashMap::<String, OwnedValue>::try_from(v.clone()).ok())
        .unwrap_or_default();
    let mut st = MediaState {
        player: name.to_string(),
        identity: s(root.get("Identity")),
        desktop_entry: s(root.get("DesktopEntry")),
        status: s(p.get("PlaybackStatus")),
        title: meta_str(&meta, "xesam:title"),
        artist: meta_str(&meta, "xesam:artist"),
        album: meta_str(&meta, "xesam:album"),
        art_url: meta_str(&meta, "mpris:artUrl"),
        length_us: int(meta.get("mpris:length")),
        position_us: int(p.get("Position")),
        rate: p.get("Rate").and_then(|v| f64::try_from(v.clone()).ok()).unwrap_or(1.0),
        can_next: b(p.get("CanGoNext")),
        can_prev: b(p.get("CanGoPrevious")),
        can_pause: b(p.get("CanPause")),
        can_play: b(p.get("CanPlay")),
        can_seek: b(p.get("CanSeek")),
    };
    if st.identity.is_empty() {
        st.identity = name.trim_start_matches(PREFIX).split('.').next().unwrap_or("").to_string();
    }
    Some(st)
}

/// Pick the player to show: one that's playing (the one used most recently if
/// several are), else the most recently played one that's paused, else any with a track.
pub fn choose(states: Vec<MediaState>, recent: &[String]) -> Option<MediaState> {
    let rank = |s: &MediaState| recent.iter().position(|r| *r == s.player).map(|i| i as i64).unwrap_or(-1);
    let pick = |want: &str| states.iter().filter(|s| s.status == want).max_by_key(|s| rank(s)).cloned();
    pick("Playing")
        .or_else(|| pick("Paused").filter(|s| !s.title.is_empty()))
        .or_else(|| states.iter().filter(|s| !s.title.is_empty()).max_by_key(|s| rank(s)).cloned())
}

pub async fn current() -> Result<Option<MediaState>, String> {
    let conn = crate::desktop::session().await?;
    let mut states = vec![];
    for name in players(&conn).await {
        if let Some(st) = read_player(&conn, &name).await {
            states.push(st);
        }
    }
    let mut recent = RECENT.lock().unwrap();
    for st in states.iter().filter(|s| s.status == "Playing") {
        recent.retain(|r| *r != st.player);
        recent.push(st.player.clone());
    }
    if recent.len() > 20 {
        let n = recent.len() - 20;
        recent.drain(0..n);
    }
    Ok(choose(states, &recent))
}

/// play_pause | play | pause | next | previous | seek (offset in µs)
pub async fn control(player: &str, action: &str, offset_us: i64) -> Result<(), String> {
    if !player.starts_with(PREFIX) {
        return Err("Not a media player".into());
    }
    let conn = crate::desktop::session().await?;
    let method = match action {
        "play_pause" => "PlayPause",
        "play" => "Play",
        "pause" => "Pause",
        "next" => "Next",
        "previous" => "Previous",
        "seek" => {
            conn.call_method(Some(player), PATH, Some(PLAYER), "Seek", &(offset_us,)).await.map_err(|e| e.to_string())?;
            return Ok(());
        }
        _ => return Err(format!("Unknown media action {action}")),
    };
    conn.call_method(Some(player), PATH, Some(PLAYER), method, &()).await.map_err(|e| e.to_string())?;
    Ok(())
}

/// Album art as a data: URL, so the Notch can show it without opening the asset
/// protocol to the whole disk. Local files and http(s) up to 4 MB; the last one is cached.
pub async fn art(url: &str) -> Result<String, String> {
    if url.is_empty() {
        return Err("No artwork".into());
    }
    if let Some((u, d)) = ART.lock().unwrap().as_ref() {
        if u == url {
            return Ok(d.clone());
        }
    }
    const MAX: usize = 4 * 1024 * 1024;
    let bytes: Vec<u8> = if let Some(path) = crate::shelf::path_from_uri(url) {
        let meta = tokio::fs::metadata(&path).await.map_err(|e| e.to_string())?;
        if meta.len() as usize > MAX {
            return Err("Artwork too large".into());
        }
        tokio::fs::read(&path).await.map_err(|e| e.to_string())?
    } else if url.starts_with("https://") || url.starts_with("http://") {
        let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(6)).build().map_err(|e| e.to_string())?;
        let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
        if resp.content_length().unwrap_or(0) as usize > MAX {
            return Err("Artwork too large".into());
        }
        let b = resp.bytes().await.map_err(|e| e.to_string())?;
        if b.len() > MAX {
            return Err("Artwork too large".into());
        }
        b.to_vec()
    } else if let Some(rest) = url.strip_prefix("data:image/") {
        return Ok(format!("data:image/{rest}"));
    } else {
        return Err("Unsupported artwork address".into());
    };
    let mime = sniff_image(&bytes).ok_or("Artwork isn't an image")?;
    let data = format!("data:{mime};base64,{}", base64(&bytes));
    *ART.lock().unwrap() = Some((url.to_string(), data.clone()));
    Ok(data)
}

pub fn sniff_image(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else if b.starts_with(b"GIF8") {
        Some("image/gif")
    } else if b.starts_with(b"BM") {
        Some("image/bmp")
    } else {
        None
    }
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Listen for player changes and emit `media-changed` (debounced). Runs for the
/// life of NEXUS; costs nothing while no player changes.
pub fn start_watcher(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            if let Err(e) = watch(&app).await {
                log::warn!("media watcher: {e}");
            }
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        }
    });
}

async fn watch(app: &AppHandle) -> Result<(), String> {
    let conn = zbus::Connection::session().await.map_err(|e| e.to_string())?;
    let rules = [
        zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.freedesktop.DBus.Properties")
            .map_err(|e| e.to_string())?
            .member("PropertiesChanged")
            .map_err(|e| e.to_string())?
            .path(PATH)
            .map_err(|e| e.to_string())?
            .build(),
        zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.freedesktop.DBus")
            .map_err(|e| e.to_string())?
            .member("NameOwnerChanged")
            .map_err(|e| e.to_string())?
            .arg0ns("org.mpris.MediaPlayer2")
            .map_err(|e| e.to_string())?
            .build(),
        zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(PLAYER)
            .map_err(|e| e.to_string())?
            .member("Seeked")
            .map_err(|e| e.to_string())?
            .build(),
    ];
    let mut streams = vec![];
    for r in rules {
        streams.push(zbus::MessageStream::for_match_rule(r, &conn, Some(64)).await.map_err(|e| e.to_string())?);
    }
    let mut all = futures_util::stream::select_all(streams);
    let mut last: Option<MediaState> = None;
    let emit = |last: &mut Option<MediaState>, now: Option<MediaState>| {
        // Position changes on every read; only send real changes (and seeks).
        let key = |s: &Option<MediaState>| s.as_ref().map(|m| (m.player.clone(), m.status.clone(), m.title.clone(), m.artist.clone(), m.art_url.clone(), m.can_next, m.can_prev));
        if key(last) != key(&now) {
            let _ = app.emit("media-changed", &now);
        }
        *last = now;
    };
    emit(&mut last, current().await.ok().flatten());
    while let Some(msg) = all.next().await {
        if msg.is_err() {
            continue;
        }
        // Players send bursts of changes; wait a moment and read once.
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        while let Ok(Some(_)) = tokio::time::timeout(std::time::Duration::from_millis(30), all.next()).await {}
        let is_seek = msg.as_ref().map(|m| m.header().member().map(|x| x.as_str() == "Seeked").unwrap_or(false)).unwrap_or(false);
        let now = current().await.ok().flatten();
        if is_seek {
            let _ = app.emit("media-changed", &now);
            last = now;
        } else {
            emit(&mut last, now);
        }
    }
    Err("signal stream ended".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(player: &str, status: &str, title: &str) -> MediaState {
        MediaState { player: player.into(), status: status.into(), title: title.into(), ..Default::default() }
    }

    #[test]
    fn picks_playing_then_recent() {
        let a = st("org.mpris.MediaPlayer2.spotify", "Paused", "Song A");
        let b = st("org.mpris.MediaPlayer2.firefox.instance_1_2", "Playing", "Video");
        let c = st("org.mpris.MediaPlayer2.elisa", "Playing", "Song C");
        assert_eq!(choose(vec![a.clone(), b.clone()], &[]).unwrap().player, b.player);
        // Two playing: the one that started most recently wins.
        let recent = vec![b.player.clone(), c.player.clone()];
        assert_eq!(choose(vec![a.clone(), b.clone(), c.clone()], &recent).unwrap().player, c.player);
        // Nothing playing: the paused one with a track.
        assert_eq!(choose(vec![a.clone(), st("org.mpris.MediaPlayer2.vlc", "Stopped", "")], &[]).unwrap().player, a.player);
        assert!(choose(vec![st("org.mpris.MediaPlayer2.vlc", "Stopped", "")], &[]).is_none());
    }

    #[test]
    fn base64_and_sniff() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(sniff_image(&[0x89, b'P', b'N', b'G', 0, 0]), Some("image/png"));
        assert_eq!(sniff_image(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(sniff_image(b"<html>"), None);
    }
}
