//! What this computer can do for Virtual Desktop, checked rather than assumed.
//! Shown in the Hub's Overview so later phases (capture, input, virtual outputs) start
//! from facts.

use crate::proto::{Check, DisplaysReport, Output};
use serde_json::Value;
use std::process::Command;
use std::time::Duration;

fn check(id: &str, label: &str, state: &str, detail: impl Into<String>) -> Check {
    Check { id: id.into(), label: label.into(), state: state.into(), detail: detail.into() }
}

/// Runs a command with a time limit, returning trimmed stdout on success.
pub fn run(cmd: &str, args: &[&str], limit: Duration) -> Option<String> {
    let mut child = Command::new(cmd)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                use std::io::Read;
                let mut s = String::new();
                child.stdout.take()?.read_to_string(&mut s).ok()?;
                return st.success().then(|| s.trim().to_string());
            }
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn portal_prop(iface: &str, prop: &str) -> Option<u32> {
    let out = run(
        "busctl",
        &["--user", "get-property", "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", iface, prop],
        Duration::from_secs(3),
    )?;
    // "u 7"
    out.split_whitespace().nth(1)?.parse().ok()
}

fn parse_version(s: &str) -> Option<(u32, u32)> {
    let v = s.split_whitespace().find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit()))?;
    let mut it = v.split('.').map(|p| p.parse::<u32>().ok());
    Some((it.next()??, it.next().flatten().unwrap_or(0)))
}

/// The Plasma (KWin) version, checked once. NEXUS Shell runs KWin without plasmashell,
/// so KWin's own version comes first.
pub fn plasma_version() -> Option<(u32, u32)> {
    static V: std::sync::OnceLock<Option<(u32, u32)>> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        if let Ok(v) = std::env::var("NEXUS_VD_PLASMA_VERSION") {
            return parse_version(&v);
        }
        ["kwin_wayland", "plasmashell"]
            .iter()
            .find_map(|c| run(c, &["--version"], Duration::from_secs(4)).as_deref().and_then(parse_version))
    })
}

pub fn checks(port: u16) -> Vec<Check> {
    let mut out = Vec::new();
    let env = |k: &str| std::env::var(k).unwrap_or_default();

    // Session
    let session = env("XDG_SESSION_TYPE");
    let wayland = env("WAYLAND_DISPLAY");
    out.push(match (session.as_str(), wayland.is_empty()) {
        (_, false) => check("session", "Wayland session", "ok", format!("The host service sees the Wayland display {wayland}.")),
        ("x11", _) => check("session", "Wayland session", "warn", "This is an X11 session. Virtual Desktop is built for Plasma on Wayland."),
        _ => check("session", "Wayland session", "warn", "The host service doesn't see WAYLAND_DISPLAY. Screen capture and virtual displays need it; log out and in once after installing."),
    });

    // Desktop / Plasma version
    let desktop = env("XDG_CURRENT_DESKTOP");
    let plasma = run("plasmashell", &["--version"], Duration::from_secs(4));
    out.push(match plasma.as_deref().and_then(parse_version) {
        Some((maj, min)) if maj > 6 || (maj == 6 && min >= 8) => {
            check("plasma", "KDE Plasma", "ok", format!("Plasma {maj}.{min}. Virtual displays can take any size the device asks for."))
        }
        Some((6, min)) => check(
            "plasma",
            "KDE Plasma",
            "info",
            format!("Plasma 6.{min}. Virtual displays work, but KWin fixes their size at 1920×1080 before Plasma 6.8."),
        ),
        Some((maj, min)) => check("plasma", "KDE Plasma", "warn", format!("Plasma {maj}.{min} is older than Plasma 6.")),
        None if desktop.contains("KDE") => check("plasma", "KDE Plasma", "info", "KDE session, but plasmashell didn't report a version."),
        None => check("plasma", "KDE Plasma", "warn", format!("Not a Plasma session ({}).", if desktop.is_empty() { "unknown desktop" } else { &desktop })),
    });

    // PipeWire
    let rt = env("XDG_RUNTIME_DIR");
    let pw = !rt.is_empty() && std::path::Path::new(&rt).join("pipewire-0").exists();
    out.push(if pw {
        check("pipewire", "PipeWire", "ok", "Running. Screen capture arrives through it.")
    } else {
        check("pipewire", "PipeWire", "missing", "No PipeWire socket found. Screen capture needs PipeWire.")
    });

    // ScreenCast portal
    match (portal_prop("org.freedesktop.portal.ScreenCast", "version"), portal_prop("org.freedesktop.portal.ScreenCast", "AvailableSourceTypes")) {
        (Some(v), Some(t)) => {
            let mut kinds = Vec::new();
            if t & 1 != 0 {
                kinds.push("screens");
            }
            if t & 2 != 0 {
                kinds.push("windows");
            }
            if t & 4 != 0 {
                kinds.push("virtual displays");
            }
            let state = if t & 4 != 0 { "ok" } else { "warn" };
            out.push(check("screencast", "Screen capture portal", state, format!("Version {v}. Can share: {}.", kinds.join(", "))));
        }
        _ => out.push(check("screencast", "Screen capture portal", "missing", "xdg-desktop-portal's ScreenCast interface didn't answer. Install xdg-desktop-portal-kde.")),
    }

    // RemoteDesktop portal (input)
    match (portal_prop("org.freedesktop.portal.RemoteDesktop", "version"), portal_prop("org.freedesktop.portal.RemoteDesktop", "AvailableDeviceTypes")) {
        (Some(v), Some(t)) => {
            let mut kinds = Vec::new();
            if t & 1 != 0 {
                kinds.push("keyboard");
            }
            if t & 2 != 0 {
                kinds.push("pointer");
            }
            if t & 4 != 0 {
                kinds.push("touch");
            }
            let eis = if v >= 2 { " Supports libei (ConnectToEIS)." } else { "" };
            out.push(check("input", "Remote input portal", "ok", format!("Version {v}. Devices: {}.{eis}", kinds.join(", "))));
        }
        _ => out.push(check("input", "Remote input portal", "missing", "xdg-desktop-portal's RemoteDesktop interface didn't answer.")),
    }

    // GPU render nodes (for hardware encoding later)
    let mut gpus = Vec::new();
    if let Ok(rd) = std::fs::read_dir("/dev/dri") {
        let mut nodes: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("renderD")).collect();
        nodes.sort();
        for n in nodes {
            let driver = std::fs::read_link(format!("/sys/class/drm/{n}/device/driver"))
                .ok()
                .and_then(|p| p.file_name().map(|f| f.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "unknown driver".into());
            gpus.push(format!("{n} ({driver})"));
        }
    }
    out.push(if gpus.is_empty() {
        check("gpu", "GPU for encoding", "warn", "No GPU render node found. Streaming would have to encode on the CPU.")
    } else {
        check("gpu", "GPU for encoding", "info", format!("{}. Hardware H.264 encoding is tested when streaming is built (Phase 2).", gpus.join(", ")))
    });

    // GStreamer: PipeWire source and an H.264 encoder (screen mirroring)
    out.push(match super::capture::init() {
        Err(e) => check("gstreamer", "GStreamer", "missing", format!("{e} Install gstreamer and gst-plugins-base.")),
        Ok(()) => {
            let (maj, min, mic, _) = gst::version();
            if gst::ElementFactory::find("pipewiresrc").is_some() {
                check("gstreamer", "GStreamer", "ok", format!("{maj}.{min}.{mic} with the PipeWire source"))
            } else {
                check("gstreamer", "GStreamer", "missing", format!("{maj}.{min}.{mic}, but the PipeWire source is missing: install gst-plugin-pipewire."))
            }
        }
    });
    out.push(match super::capture::encoders(false) {
        Err(e) => check("encoder", "Video encoder", "missing", e),
        Ok(list) => {
            let works: Vec<&crate::proto::EncoderInfo> = list.iter().filter(|e| e.works).collect();
            match (works.iter().find(|e| e.hardware), works.first()) {
                (Some(h), _) => check("encoder", "Video encoder", "ok", format!("{} (graphics card)", h.label)),
                (None, Some(c)) => check("encoder", "Video encoder", "ok", format!("{} only; no working graphics-card encoder (gst-plugins-bad with VA-API or NVENC)", c.label)),
                (None, None) => check("encoder", "Video encoder", "missing", "No H.264 encoder works. Install gst-plugins-ugly (x264), or gst-plugins-bad for the graphics card."),
            }
        }
    });

    // Firewall
    let active = |u: &str| Command::new("systemctl").args(["is-active", "--quiet", u]).stderr(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
    let fw = if active("ufw") {
        Some(("ufw", format!("sudo ufw allow {port}/tcp")))
    } else if active("firewalld") {
        Some(("firewalld", format!("sudo firewall-cmd --permanent --add-port={port}/tcp && sudo firewall-cmd --reload")))
    } else if active("nftables") {
        Some(("nftables", format!("allow incoming TCP {port} in /etc/nftables.conf")))
    } else {
        None
    };
    out.push(match fw {
        Some((name, hint)) => check("firewall", "Firewall", "info", format!("{name} is running. If devices can't connect: {hint}")),
        None => check("firewall", "Firewall", "ok", "No firewall service found running."),
    });
    out
}

/// The current monitor arrangement, from KScreen.
pub fn displays() -> DisplaysReport {
    let Some(json) = run("kscreen-doctor", &["-j"], Duration::from_secs(5)) else {
        return DisplaysReport {
            source: "kscreen-doctor".into(),
            error: Some("kscreen-doctor didn't answer (it comes with Plasma's libkscreen).".into()),
            outputs: vec![],
        };
    };
    match serde_json::from_str::<Value>(&json) {
        Ok(v) => DisplaysReport { source: "kscreen-doctor".into(), error: None, outputs: parse_outputs(&v) },
        Err(e) => DisplaysReport { source: "kscreen-doctor".into(), error: Some(format!("Couldn't read kscreen-doctor's output: {e}")), outputs: vec![] },
    }
}

pub fn parse_outputs(v: &Value) -> Vec<Output> {
    let mut out = Vec::new();
    for o in v["outputs"].as_array().into_iter().flatten() {
        let name = o["name"].as_str().unwrap_or("").to_string();
        let mode_id = o["currentModeId"].as_str().map(str::to_string).or_else(|| o["currentModeId"].as_i64().map(|i| i.to_string()));
        let modes = o["modes"].as_array().cloned().unwrap_or_default();
        let id_of = |m: &Value| m["id"].as_str().map(str::to_string).or_else(|| m["id"].as_i64().map(|i| i.to_string()));
        let cur = modes.iter().find(|m| mode_id.is_some() && id_of(m) == mode_id);
        let (w, h) = cur
            .map(|m| (m["size"]["width"].as_i64().unwrap_or(0), m["size"]["height"].as_i64().unwrap_or(0)))
            .unwrap_or((o["size"]["width"].as_i64().unwrap_or(0), o["size"]["height"].as_i64().unwrap_or(0)));
        let mut mode_names: Vec<String> = modes.iter().filter_map(|m| m["name"].as_str().map(str::to_string)).collect();
        mode_names.dedup();
        out.push(Output {
            id: o["id"].as_i64().unwrap_or(0),
            kind: if name.to_ascii_lowercase().starts_with("virtual") { "virtual" } else { "physical" }.into(),
            name,
            enabled: o["enabled"].as_bool().unwrap_or(false),
            connected: o["connected"].as_bool().unwrap_or(false),
            primary: o["priority"].as_i64() == Some(1) || o["primary"].as_bool().unwrap_or(false),
            x: o["pos"]["x"].as_i64().unwrap_or(0),
            y: o["pos"]["y"].as_i64().unwrap_or(0),
            width: w,
            height: h,
            scale: o["scale"].as_f64().unwrap_or(1.0),
            rotation: o["rotation"].as_i64().unwrap_or(1),
            refresh: cur.and_then(|m| m["refreshRate"].as_f64()).unwrap_or(0.0),
            modes: mode_names,
            replica_of: o["replicationSource"].as_i64().unwrap_or(0),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("plasmashell 6.5.4"), Some((6, 5)));
        assert_eq!(parse_version("plasmashell 6.8.0"), Some((6, 8)));
        assert_eq!(parse_version("nothing"), None);
    }

    #[test]
    fn kscreen_json() {
        let v: Value = serde_json::from_str(
            r#"{"outputs":[
              {"id":1,"name":"eDP-1","enabled":true,"connected":true,"priority":1,"pos":{"x":0,"y":0},"scale":1.25,"rotation":1,
               "currentModeId":"2","modes":[{"id":"1","name":"1280x720@60","refreshRate":60.0,"size":{"width":1280,"height":720}},
                                            {"id":"2","name":"2560x1600@165","refreshRate":165.0,"size":{"width":2560,"height":1600}}]},
              {"id":2,"name":"Virtual-NEXUS-1","enabled":true,"connected":true,"priority":2,"replicationSource":1,"pos":{"x":2048,"y":0},"scale":1,"rotation":8,
               "currentModeId":"1","modes":[{"id":"1","name":"1920x1080@60","refreshRate":60.0,"size":{"width":1920,"height":1080}}]}]}"#,
        )
        .unwrap();
        let o = parse_outputs(&v);
        assert_eq!(o.len(), 2);
        assert_eq!((o[0].width, o[0].height, o[0].refresh), (2560, 1600, 165.0));
        assert!(o[0].primary && o[0].kind == "physical");
        assert_eq!(o[1].kind, "virtual");
        assert_eq!(o[1].rotation, 8);
        assert_eq!((o[0].replica_of, o[1].replica_of), (0, 1));
    }
}
