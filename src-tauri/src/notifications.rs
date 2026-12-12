//! Incoming desktop notifications for the NEXUS Notch.
//!
//! Plasma shows notifications itself (plasmashell owns org.freedesktop.Notifications).
//! NEXUS doesn't replace that: it watches the bus as a monitor (BecomeMonitor, the
//! same mechanism `dbus-monitor` uses) and gets a read-only copy of every Notify
//! call. Nothing is answered or changed, so KDE's own popups, history and
//! Do Not Disturb keep working exactly as before.

use futures_util::StreamExt;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter};
use zbus::zvariant::OwnedValue;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Notification {
    pub id: u64,
    pub app_name: String,
    pub summary: String,
    pub body: String,
    /// Icon file path (resolved from the app icon name or desktop entry), if any.
    pub icon: Option<String>,
    pub desktop_entry: String,
    /// 0 low, 1 normal, 2 critical
    pub urgency: u8,
    pub at: i64,
}

const KEEP: usize = 40;
static HISTORY: Mutex<VecDeque<Notification>> = Mutex::new(VecDeque::new());
static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub fn history() -> Vec<Notification> {
    HISTORY.lock().unwrap().iter().rev().cloned().collect()
}

pub fn clear() {
    HISTORY.lock().unwrap().clear();
}

pub fn dismiss(id: u64) {
    HISTORY.lock().unwrap().retain(|n| n.id != id);
}

/// Strip the small HTML subset notifications may use (<b>, <i>, <a>, <br>) and
/// decode the common entities, so the Notch shows plain text.
pub fn plain(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut in_tag = false;
    let mut tag = String::new();
    for c in body.chars() {
        match c {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' if in_tag => {
                in_tag = false;
                let t = tag.trim().to_ascii_lowercase();
                if t.starts_with("br") || t == "/p" {
                    out.push('\n');
                }
            }
            _ if in_tag => tag.push(c),
            _ => out.push(c),
        }
    }
    out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#39;", "'").replace("&amp;", "&").trim().to_string()
}

type NotifyArgs = (String, u32, String, String, String, Vec<String>, HashMap<String, OwnedValue>, i32);

/// Turn the body of a Notify call into a Notification.
pub fn parse(args: NotifyArgs) -> Notification {
    let (app_name, _replaces, app_icon, summary, body, _actions, hints, _timeout) = args;
    let hint_str = |k: &str| hints.get(k).and_then(|v| String::try_from(v.clone()).ok()).unwrap_or_default();
    let urgency = hints.get("urgency").and_then(|v| u8::try_from(v.clone()).ok()).unwrap_or(1).min(2);
    let desktop_entry = hint_str("desktop-entry");
    let icon_name = [app_icon.clone(), hint_str("image-path"), hint_str("image_path")]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    Notification {
        id: NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        app_name,
        summary: plain(&summary),
        body: plain(&body),
        icon: resolve_icon(&icon_name, &desktop_entry),
        desktop_entry,
        urgency,
        at: crate::db::now(),
    }
}

fn resolve_icon(icon: &str, desktop_entry: &str) -> Option<String> {
    let icon = icon.strip_prefix("file://").unwrap_or(icon);
    if !icon.is_empty() {
        if let Some(p) = crate::apps::icon_path(icon) {
            return Some(p);
        }
    }
    if !desktop_entry.is_empty() {
        if let Some(app) = crate::apps::find(&format!("{desktop_entry}.desktop")).or_else(|| crate::apps::find(desktop_entry)) {
            if let Some(i) = app.icon {
                return Some(i);
            }
        }
        return crate::apps::icon_path(desktop_entry);
    }
    None
}

/// KDE's Do Not Disturb: plasmashell sets the `Inhibited` property while it's on.
pub async fn do_not_disturb() -> bool {
    let Ok(conn) = crate::desktop::session().await else { return false };
    let reply = conn
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.Notifications", "Inhibited"),
        )
        .await;
    reply
        .ok()
        .and_then(|m| m.body().deserialize::<OwnedValue>().ok())
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false)
}

/// Watch the bus for Notify calls for the life of NEXUS. Emits `notification`.
pub fn start_watcher(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut wait = 5;
        loop {
            match watch(&app).await {
                Ok(()) => wait = 5,
                Err(e) => {
                    log::warn!("notification watcher: {e}");
                    wait = (wait * 2).min(300);
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
        }
    });
}

async fn watch(app: &AppHandle) -> Result<(), String> {
    // A connection of its own: after BecomeMonitor it can only listen.
    let conn = zbus::Connection::session().await.map_err(|e| e.to_string())?;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::MethodCall)
        .interface("org.freedesktop.Notifications")
        .map_err(|e| e.to_string())?
        .member("Notify")
        .map_err(|e| e.to_string())?
        .build();
    zbus::fdo::MonitoringProxy::new(&conn)
        .await
        .map_err(|e| e.to_string())?
        .become_monitor(&[rule], 0)
        .await
        .map_err(|e| e.to_string())?;
    let mut stream = zbus::MessageStream::from(&conn);
    while let Some(msg) = stream.next().await {
        let Ok(msg) = msg else { continue };
        let h = msg.header();
        if h.member().map(|m| m.as_str()) != Some("Notify") {
            continue;
        }
        let Ok(args) = msg.body().deserialize::<NotifyArgs>() else { continue };
        let n = parse(args);
        if n.summary.is_empty() && n.body.is_empty() {
            continue;
        }
        {
            let mut h = HISTORY.lock().unwrap();
            h.push_back(n.clone());
            while h.len() > KEEP {
                h.pop_front();
            }
        }
        let _ = app.emit("notification", &n);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    #[test]
    fn strips_markup() {
        assert_eq!(plain("<b>Hi</b> &amp; <i>bye</i><br/>next"), "Hi & bye\nnext");
        assert_eq!(plain("a &lt;tag&gt; <a href=\"x\">link</a>"), "a <tag> link");
    }

    #[test]
    fn parses_notify_call() {
        let mut hints = HashMap::new();
        hints.insert("urgency".to_string(), OwnedValue::from(2u8));
        hints.insert("desktop-entry".to_string(), OwnedValue::try_from(Value::from("org.kde.dolphin")).unwrap());
        let n = parse(("Dolphin".into(), 0, "".into(), "Copy <b>done</b>".into(), "3 files".into(), vec![], hints, -1));
        assert_eq!(n.app_name, "Dolphin");
        assert_eq!(n.summary, "Copy done");
        assert_eq!(n.urgency, 2);
        assert_eq!(n.desktop_entry, "org.kde.dolphin");
    }
}
