//! Small pieces of desktop integration: notifications, Klipper, KDE colours,
//! autostart, and running commands detached from NEXUS. macOS has its own
//! versions of opening things, notifications, colours and autostart below.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use zbus::zvariant::Value;

pub async fn session() -> Result<zbus::Connection, String> {
    zbus::Connection::session().await.map_err(|e| e.to_string())
}

/// Desktop notification through org.freedesktop.Notifications.
pub async fn notify(summary: &str, body: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        // Passed as arguments, never pasted into the script, so quotes in them are harmless.
        let script = "on run argv\ndisplay notification (item 2 of argv) with title \"NEXUS\" subtitle (item 1 of argv)\nend run";
        let ok = tokio::process::Command::new("osascript").args(["-e", script, summary, body]).status().await.map(|s| s.success());
        return if ok.unwrap_or(false) { Ok(()) } else { Err("Couldn't show the notification".into()) };
    }
    #[allow(unreachable_code)]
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
    Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" })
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

#[cfg_attr(target_os = "macos", allow(dead_code))]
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

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn rgb_to_hex(s: &str) -> Option<String> {
    let p: Vec<u8> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    (p.len() >= 3).then(|| format!("#{:02x}{:02x}{:02x}", p[0], p[1], p[2]))
}

#[cfg(target_os = "macos")]
pub fn system_theme() -> SystemTheme {
    // `defaults` prints "Dark" in dark mode and fails (no such key) in light mode.
    let read = |key: &str| {
        Command::new("defaults").args(["read", "-g", key]).stderr(Stdio::null()).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let dark = Some(read("AppleInterfaceStyle").as_deref() == Some("Dark"));
    // AppleAccentColor: -1 graphite, 0 red, 1 orange, 2 yellow, 3 green, 4 blue (also unset), 5 purple, 6 pink.
    let accent = match read("AppleAccentColor").and_then(|v| v.parse::<i32>().ok()) {
        Some(-1) => "#8c8c8c",
        Some(0) => "#ff5257",
        Some(1) => "#f7821b",
        Some(2) => "#ffc600",
        Some(3) => "#62ba46",
        Some(5) => "#a550a7",
        Some(6) => "#f74f9e",
        _ => "#007aff",
    };
    let reduce_motion = Command::new("defaults")
        .args(["read", "com.apple.universalaccess", "reduceMotion"])
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "1");
    SystemTheme { dark, accent: Some(accent.into()), font: None, reduce_motion }
}

#[cfg(not(target_os = "macos"))]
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

#[cfg(not(target_os = "macos"))]
fn autostart_file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("autostart").join("nexus.desktop"))
}

/// macOS: a LaunchAgent that starts NEXUS at login.
#[cfg(target_os = "macos")]
fn autostart_file() -> Option<PathBuf> {
    Some(dirs::home_dir()?.join("Library/LaunchAgents/io.github.praneethashok14.nexus.plist"))
}

#[cfg(not(target_os = "macos"))]
fn autostart_contents(hidden: bool) -> String {
    let exec = if hidden { "nexus --hidden" } else { "nexus" };
    format!("[Desktop Entry]\nType=Application\nName=NEXUS\nExec={exec}\nIcon=nexus\nX-KDE-autostart-phase=2\nX-GNOME-Autostart-enabled=true\n")
}

#[cfg(target_os = "macos")]
fn autostart_contents(hidden: bool) -> String {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "/Applications/NEXUS.app/Contents/MacOS/nexus".into());
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let hidden_arg = if hidden { "\n    <string>--hidden</string>" } else { "" };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key>\n  <string>io.github.praneethashok14.nexus</string>\n  <key>ProgramArguments</key>\n  <array>\n    <string>{}</string>{hidden_arg}\n  </array>\n  <key>RunAtLoad</key>\n  <true/>\n</dict>\n</plist>\n",
        esc(&exe)
    )
}

pub fn set_autostart(on: bool, hidden: bool) -> Result<(), String> {
    let f = autostart_file().ok_or("No config folder")?;
    if on {
        std::fs::create_dir_all(f.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&f, autostart_contents(hidden)).map_err(|e| e.to_string())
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
