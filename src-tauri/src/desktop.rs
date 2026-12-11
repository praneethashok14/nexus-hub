//! Small pieces of desktop integration: notifications, Klipper, KDE colours,
//! autostart, and running commands detached from NEXUS.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use zbus::zvariant::Value;

pub async fn session() -> Result<zbus::Connection, String> {
    zbus::Connection::session().await.map_err(|e| e.to_string())
}

/// Desktop notification through org.freedesktop.Notifications.
pub async fn notify(summary: &str, body: &str) -> Result<(), String> {
    let conn = session().await?;
    let hints: HashMap<&str, Value> = HashMap::new();
    let actions: Vec<&str> = vec![];
    conn.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &("NEXUS", 0u32, "nexus", summary, body, actions, hints, 8000i32),
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

async fn klipper_call<B, R>(method: &str, body: &B) -> Result<R, String>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
    R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    let conn = session().await?;
    let reply = conn
        .call_method(Some("org.kde.klipper"), "/klipper", Some("org.kde.klipper.klipper"), method, body)
        .await
        .map_err(|e| e.to_string())?;
    reply.body().deserialize::<R>().map_err(|e| e.to_string())
}

pub async fn klipper_current() -> Result<String, String> {
    klipper_call("getClipboardContents", &()).await
}

pub async fn klipper_history() -> Result<Vec<String>, String> {
    klipper_call("getClipboardHistoryMenu", &()).await
}

pub async fn klipper_set(text: &str) -> Result<(), String> {
    let conn = session().await?;
    conn.call_method(Some("org.kde.klipper"), "/klipper", Some("org.kde.klipper.klipper"), "setClipboardContents", &(text,))
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Run a shell command fully detached (it keeps running if NEXUS closes).
pub fn spawn_shell(cmd: &str) -> Result<(), String> {
    Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Couldn't run the command: {e}"))
}

/// Run a shell command and wait, with a timeout. Returns (success, output).
pub async fn run_shell(cmd: &str, timeout_secs: u64) -> (bool, String) {
    let child = tokio::process::Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn();
    let child = match child {
        Ok(c) => c,
        Err(e) => return (false, e.to_string()),
    };
    match tokio::time::timeout(std::time::Duration::from_secs(timeout_secs), child.wait_with_output()).await {
        Ok(Ok(out)) => {
            let mut s = String::from_utf8_lossy(&out.stdout).to_string();
            let err = String::from_utf8_lossy(&out.stderr);
            if !out.status.success() && !err.trim().is_empty() {
                s.push_str(&err);
            }
            let s: String = s.chars().take(4000).collect();
            (out.status.success(), s.trim_end().to_string())
        }
        Ok(Err(e)) => (false, e.to_string()),
        Err(_) => (false, format!("Timed out after {timeout_secs}s")),
    }
}

pub fn open_target(target: &str) -> Result<(), String> {
    let t = target.trim();
    let expanded = expand_home(t);
    Command::new("xdg-open")
        .arg(&expanded)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Couldn't open {t}: {e}"))
}

pub fn expand_home(p: &str) -> String {
    if let Some(rest) = p.strip_prefix("~/") {
        if let Some(h) = dirs::home_dir() {
            return h.join(rest).to_string_lossy().to_string();
        }
    }
    p.to_string()
}

#[derive(serde::Serialize, Default)]
pub struct SystemTheme {
    pub dark: Option<bool>,
    pub accent: Option<String>,
    pub font: Option<String>,
    pub reduce_motion: bool,
}

fn kdeglobals() -> Option<String> {
    std::fs::read_to_string(dirs::config_dir()?.join("kdeglobals")).ok()
}

/// Read a key from an INI-style KDE config text.
pub fn ini_get(text: &str, group: &str, key: &str) -> Option<String> {
    let mut in_group = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_group = line == format!("[{group}]");
            continue;
        }
        if in_group {
            if let Some((k, v)) = line.split_once('=') {
                if k.trim() == key {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
}

fn rgb_to_hex(s: &str) -> Option<String> {
    let p: Vec<u8> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    (p.len() >= 3).then(|| format!("#{:02x}{:02x}{:02x}", p[0], p[1], p[2]))
}

pub fn system_theme() -> SystemTheme {
    let Some(text) = kdeglobals() else { return SystemTheme::default() };
    let accent = ini_get(&text, "General", "AccentColor")
        .and_then(|s| rgb_to_hex(&s))
        .or_else(|| ini_get(&text, "Colors:Selection", "BackgroundNormal").and_then(|s| rgb_to_hex(&s)));
    let dark = ini_get(&text, "Colors:Window", "BackgroundNormal").and_then(|s| {
        let p: Vec<f32> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        (p.len() >= 3).then(|| (0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]) < 128.0)
    });
    let font = ini_get(&text, "General", "font").and_then(|f| f.split(',').next().map(String::from));
    let reduce_motion = ini_get(&text, "KDE", "AnimationDurationFactor").and_then(|f| f.parse::<f32>().ok()) == Some(0.0);
    SystemTheme { dark, accent, font, reduce_motion }
}

fn autostart_file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("autostart").join("nexus.desktop"))
}

pub fn set_autostart(on: bool, hidden: bool) -> Result<(), String> {
    let f = autostart_file().ok_or("No config folder")?;
    if on {
        std::fs::create_dir_all(f.parent().unwrap()).map_err(|e| e.to_string())?;
        let exec = if hidden { "nexus --hidden" } else { "nexus" };
        std::fs::write(
            &f,
            format!("[Desktop Entry]\nType=Application\nName=NEXUS\nExec={exec}\nIcon=nexus\nX-KDE-autostart-phase=2\nX-GNOME-Autostart-enabled=true\n"),
        )
        .map_err(|e| e.to_string())
    } else {
        match std::fs::remove_file(&f) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

pub fn which(bin: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ini() {
        let t = "[General]\nAccentColor=61,174,233\n[Colors:Window]\nBackgroundNormal=32,35,38\n";
        assert_eq!(ini_get(t, "General", "AccentColor").as_deref(), Some("61,174,233"));
        assert_eq!(rgb_to_hex("61,174,233").as_deref(), Some("#3daee9"));
        assert_eq!(ini_get(t, "Colors:Window", "AccentColor"), None);
    }
}
