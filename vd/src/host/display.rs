//! Extra displays: the virtual outputs KWin creates for NEXUS, and placing them next to
//! the real screens through KScreen (`kscreen-doctor`), the same way System Settings →
//! Display Configuration does.

use super::platform;
use crate::proto::{Output, Placement};
use std::time::Duration;

/// KWin names the virtual outputs xdg-desktop-portal-kde asks for
/// `Virtual-virtual-xdp-kde-<app id>[-n]`.
pub fn is_nexus_virtual(name: &str) -> bool {
    name.starts_with("Virtual-virtual-xdp-kde-io.github.praneethashok14.nexus")
}

pub fn output_names() -> Vec<String> {
    platform::displays().outputs.into_iter().map(|o| o.name).collect()
}

/// After a virtual stream starts: the virtual output that wasn't there before.
pub fn find_new_virtual(before: &[String]) -> Option<String> {
    for _ in 0..15 {
        let now = output_names();
        if let Some(n) = now.iter().find(|n| n.to_ascii_lowercase().starts_with("virtual") && !before.contains(n)) {
            return Some(n.clone());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    None
}

fn logical(o: &Output, scale: f64) -> (i64, i64) {
    let rotated = o.rotation == 2 || o.rotation == 8;
    let (w, h) = if rotated { (o.height, o.width) } else { (o.width, o.height) };
    let s = if scale > 0.0 { scale } else { 1.0 };
    ((w as f64 / s).round() as i64, (h as f64 / s).round() as i64)
}

/// Positions for every enabled output after putting `target` at `p` (with scale
/// `scale`), shifted so the arrangement starts at 0,0 as KScreen expects.
pub fn arrange(outputs: &[Output], target: &str, p: &Placement, scale: f64) -> Result<Vec<(String, i64, i64)>, String> {
    // The target counts even if someone turned it off: placing it turns it back on.
    let on: Vec<&Output> = outputs.iter().filter(|o| (o.enabled || o.name == target) && o.connected && o.width > 0).collect();
    let t = on.iter().find(|o| o.name == target).ok_or_else(|| format!("The display {target} isn't there (any more)."))?;
    let reference = if p.relative_to.is_empty() {
        on.iter().filter(|o| o.name != target).find(|o| o.primary).or_else(|| on.iter().find(|o| o.name != target && o.kind == "physical"))
    } else {
        on.iter().find(|o| o.name == p.relative_to)
    }
    .ok_or("There is no other display to place it next to.")?;
    if reference.name == target {
        return Err("A display can't be placed next to itself.".into());
    }
    let (rw, rh) = logical(reference, reference.scale);
    let (tw, th) = logical(t, scale);
    let (x, y) = match p.side.as_str() {
        "left" => (reference.x - tw, reference.y),
        "above" => (reference.x, reference.y - th),
        "below" => (reference.x, reference.y + rh),
        _ => (reference.x + rw, reference.y),
    };
    let mut pos: Vec<(String, i64, i64)> = on.iter().map(|o| if o.name == target { (o.name.clone(), x, y) } else { (o.name.clone(), o.x, o.y) }).collect();
    let min_x = pos.iter().map(|p| p.1).min().unwrap_or(0);
    let min_y = pos.iter().map(|p| p.2).min().unwrap_or(0);
    for p in &mut pos {
        p.1 -= min_x;
        p.2 -= min_y;
    }
    Ok(pos)
}

/// Places `output` (scale 0 = keep) and applies it with kscreen-doctor. Blocking.
pub fn place(output: &str, p: &Placement, device_scale: f64) -> Result<(), String> {
    let r = platform::displays();
    if let Some(e) = r.error {
        return Err(e);
    }
    let current = r.outputs.iter().find(|o| o.name == output).map(|o| o.scale).unwrap_or(1.0);
    let scale = if p.scale > 0.0 {
        p.scale
    } else if device_scale > 0.0 {
        device_scale
    } else {
        current
    };
    let scale = (scale * 20.0).round() / 20.0; // KWin steps of 5 %
    let pos = arrange(&r.outputs, output, p, scale)?;
    // KWin remembers per-output settings, so a NEXUS display someone set to "Replica of"
    // or turned off in System Settings would come back that way (and show nothing new on
    // the device). An extra display is always its own screen: undo both.
    let mut args: Vec<String> = vec![format!("output.{output}.enable"), format!("output.{output}.mirror.none"), format!("output.{output}.scale.{scale}")];
    for (name, x, y) in pos {
        args.push(format!("output.{name}.position.{x},{y}"));
    }
    if let Err(e) = kscreen_doctor(&args) {
        // An older kscreen-doctor may not know "mirror": try again without it.
        log::warn!("{e}; trying again without the mirror setting");
        args.retain(|a| !a.ends_with(".mirror.none"));
        kscreen_doctor(&args)?;
    }
    Ok(())
}

fn kscreen_doctor(args: &[String]) -> Result<(), String> {
    log::info!("kscreen-doctor {}", args.join(" "));
    let st = std::process::Command::new("kscreen-doctor")
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| format!("kscreen-doctor couldn't run: {e}"))?;
    if !st.status.success() {
        let err = String::from_utf8_lossy(&st.stderr);
        return Err(format!("kscreen-doctor failed: {}", err.lines().last().unwrap_or("unknown error")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(name: &str, x: i64, y: i64, w: i64, h: i64, scale: f64, primary: bool) -> Output {
        Output {
            name: name.into(),
            enabled: true,
            connected: true,
            primary,
            x,
            y,
            width: w,
            height: h,
            scale,
            rotation: 1,
            kind: if name.starts_with("Virtual") { "virtual" } else { "physical" }.into(),
            ..Default::default()
        }
    }

    #[test]
    fn places_next_to_primary() {
        let o = vec![out("eDP-1", 0, 0, 2560, 1600, 1.25, true), out("Virtual-x", 0, 0, 2388, 1668, 2.0, false)];
        let right = arrange(&o, "Virtual-x", &Placement::default(), 2.0).unwrap();
        assert_eq!(right, vec![("eDP-1".into(), 0, 0), ("Virtual-x".into(), 2048, 0)]);
        let left = arrange(&o, "Virtual-x", &Placement { side: "left".into(), ..Default::default() }, 2.0).unwrap();
        // shifted so nothing is negative
        assert_eq!(left, vec![("eDP-1".into(), 1194, 0), ("Virtual-x".into(), 0, 0)]);
        let below = arrange(&o, "Virtual-x", &Placement { side: "below".into(), ..Default::default() }, 2.0).unwrap();
        assert_eq!(below[1], ("Virtual-x".into(), 0, 1280));
        assert!(arrange(&o, "nope", &Placement::default(), 1.0).is_err());
    }
}
