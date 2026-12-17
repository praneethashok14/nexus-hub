//! NEXUS Notch: the Dynamic Island-style bar at the top of the screen.
//!
//! It's a third window of the same NEXUS process (label `notch`), next to the
//! Dashboard and Nexus Search, so it shares their database, settings, AI backend,
//! clipboard history and commands. It runs whether or not the Dashboard is open.
//!
//! Window:
//! - On Wayland (KWin) it's a **layer-shell surface** (zwlr_layer_shell_v1) through
//!   libgtk-layer-shell, loaded at run time: anchored to the top edge, no exclusive
//!   zone, keyboard focus only on demand, never in the task bar or Alt+Tab.
//! - On X11, or if the library is missing, it falls back to a frameless, always-on-top
//!   window that skips the task bar and doesn't take focus.
//!
//! Two styles share this window and everything in it: "island" (a floating pill below
//! the top edge) and "notch" (attached to the top edge, always centred). The backend only
//! places the window for them (`NotchSettings::placement` / `top_gap`); the shape is drawn
//! by the page (src/notch/layouts.ts). Switching re-places the same window, never a new one.
//!
//! The window itself is a fixed transparent canvas big enough for the largest
//! expanded state; the pill is drawn and animated in HTML. The frontend reports the
//! pill's rectangle and only that area takes input (an input region), so clicks
//! anywhere else go to the windows underneath. This keeps animations smooth: the
//! surface never has to be resized frame by frame.

use crate::settings::{NotchSettings, Settings};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "notch";
/// Linux (layer-shell / X11 dock window) and macOS (a window above the menu bar, see
/// `mac`). Elsewhere it stays off whatever the setting says.
pub const SUPPORTED: bool = cfg!(any(target_os = "linux", target_os = "macos"));
/// Logical size of the transparent canvas the pill lives in.
pub const CANVAS_W: f64 = 760.0;
pub const CANVAS_H: f64 = 520.0;

#[derive(Serialize, Clone, Debug, Default)]
pub struct WindowInfo {
    /// "layer-shell" | "x11" | "fallback" | "macos"
    pub mode: String,
    pub wayland: bool,
    pub layer_shell: bool,
    /// macOS: the camera notch of the screen the Notch is on (logical px), if it has one.
    /// The Notch style then wraps around it.
    pub hw_notch: Option<HwNotch>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
pub struct HwNotch {
    pub w: f64,
    pub h: f64,
}

static INFO: Mutex<Option<WindowInfo>> = Mutex::new(None);

pub fn info() -> WindowInfo {
    INFO.lock().unwrap().clone().unwrap_or_default()
}

// ---------- gtk-layer-shell, loaded at run time ----------

#[cfg(target_os = "linux")]
mod lls {
    use std::ffi::{c_char, c_int, c_void, CString};
    use std::sync::OnceLock;

    pub const EDGE_LEFT: c_int = 0;
    pub const EDGE_RIGHT: c_int = 1;
    pub const EDGE_TOP: c_int = 2;
    pub const LAYER_TOP: c_int = 2;
    pub const LAYER_OVERLAY: c_int = 3;
    pub const KB_NONE: c_int = 0;
    pub const KB_ON_DEMAND: c_int = 2;

    pub struct Lib {
        _lib: libloading::Library,
        pub is_supported: Option<unsafe extern "C" fn() -> c_int>,
        pub init_for_window: unsafe extern "C" fn(*mut c_void),
        pub is_layer_window: unsafe extern "C" fn(*mut c_void) -> c_int,
        pub set_namespace: unsafe extern "C" fn(*mut c_void, *const c_char),
        pub set_layer: unsafe extern "C" fn(*mut c_void, c_int),
        pub set_anchor: unsafe extern "C" fn(*mut c_void, c_int, c_int),
        pub set_margin: unsafe extern "C" fn(*mut c_void, c_int, c_int),
        pub set_exclusive_zone: unsafe extern "C" fn(*mut c_void, c_int),
        pub set_keyboard_mode: unsafe extern "C" fn(*mut c_void, c_int),
        pub set_monitor: unsafe extern "C" fn(*mut c_void, *mut c_void),
    }

    // The function pointers are plain C functions; GTK calls happen on the main thread.
    unsafe impl Send for Lib {}
    unsafe impl Sync for Lib {}

    pub fn get() -> Option<&'static Lib> {
        static L: OnceLock<Option<Lib>> = OnceLock::new();
        L.get_or_init(|| unsafe { load().map_err(|e| log::info!("gtk-layer-shell not available: {e}")).ok() }).as_ref()
    }

    unsafe fn load() -> Result<Lib, libloading::Error> {
        let lib = libloading::Library::new("libgtk-layer-shell.so.0")?;
        macro_rules! sym {
            ($n:literal) => {
                *lib.get($n)?
            };
        }
        let is_supported = lib.get::<unsafe extern "C" fn() -> c_int>(b"gtk_layer_is_supported\0").ok().map(|s| *s);
        Ok(Lib {
            is_supported,
            init_for_window: sym!(b"gtk_layer_init_for_window\0"),
            is_layer_window: sym!(b"gtk_layer_is_layer_window\0"),
            set_namespace: sym!(b"gtk_layer_set_namespace\0"),
            set_layer: sym!(b"gtk_layer_set_layer\0"),
            set_anchor: sym!(b"gtk_layer_set_anchor\0"),
            set_margin: sym!(b"gtk_layer_set_margin\0"),
            set_exclusive_zone: sym!(b"gtk_layer_set_exclusive_zone\0"),
            set_keyboard_mode: sym!(b"gtk_layer_set_keyboard_mode\0"),
            set_monitor: sym!(b"gtk_layer_set_monitor\0"),
            _lib: lib,
        })
    }

    pub fn namespace() -> CString {
        CString::new("nexus-notch").unwrap()
    }
}

#[cfg(target_os = "linux")]
fn gtk_ptr(w: &gtk::ApplicationWindow) -> *mut std::ffi::c_void {
    use gtk::glib::translate::ToGlibPtr;
    let p: *mut gtk::ffi::GtkWindow = gtk::prelude::Cast::upcast_ref::<gtk::Window>(w).to_glib_none().0;
    p as *mut std::ffi::c_void
}

/// Monitors GTK knows about, as "Manufacturer Model" names (what the settings store).
#[cfg(target_os = "linux")]
pub fn monitor_names() -> Vec<String> {
    use gtk::prelude::*;
    let Some(display) = gtk::gdk::Display::default() else { return vec![] };
    (0..display.n_monitors())
        .filter_map(|i| display.monitor(i))
        .map(|m| {
            let name = [m.manufacturer().map(|s| s.to_string()), m.model().map(|s| s.to_string())]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if name.is_empty() { "Screen".to_string() } else { name }
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn find_monitor(name: &str) -> Option<gtk::gdk::Monitor> {
    if name.is_empty() {
        return None;
    }
    let display = gtk::gdk::Display::default()?;
    let names = monitor_names();
    let idx = names.iter().position(|n| n == name)?;
    display.monitor(idx as i32)
}

/// Apply layer-shell or X11 placement from the settings. Main thread only.
#[cfg(target_os = "linux")]
fn place(win: &tauri::WebviewWindow, s: &NotchSettings, first: bool) {
    use gtk::prelude::*;
    let Ok(gw) = win.gtk_window() else { return };
    let wayland = gw.display().backend().is_wayland();
    let lib = if wayland { lls::get() } else { None };
    let supported = lib.map(|l| l.is_supported.map(|f| unsafe { f() } != 0).unwrap_or(true)).unwrap_or(false);
    let ptr = gtk_ptr(&gw);
    if let (Some(l), true) = (lib, supported) {
        unsafe {
            if first && (l.is_layer_window)(ptr) == 0 {
                // Must happen before the window is mapped; it's created hidden for this.
                gw.set_titlebar(None::<&gtk::Widget>);
                (l.init_for_window)(ptr);
                let ns = lls::namespace();
                (l.set_namespace)(ptr, ns.as_ptr());
            }
            (l.set_layer)(ptr, if s.over_fullscreen { lls::LAYER_OVERLAY } else { lls::LAYER_TOP });
            (l.set_anchor)(ptr, lls::EDGE_TOP, 1);
            // The Notch style is always centred and touches the top edge (or a top panel).
            (l.set_anchor)(ptr, lls::EDGE_LEFT, (s.placement() == "left") as i32);
            (l.set_anchor)(ptr, lls::EDGE_RIGHT, (s.placement() == "right") as i32);
            (l.set_margin)(ptr, lls::EDGE_TOP, s.top_gap());
            (l.set_margin)(ptr, lls::EDGE_LEFT, 0);
            (l.set_margin)(ptr, lls::EDGE_RIGHT, 0);
            // 0: stay below panels' reserved space; -1: ignore it and sit over the panel.
            (l.set_exclusive_zone)(ptr, if s.respect_panels { 0 } else { -1 });
            (l.set_keyboard_mode)(ptr, lls::KB_NONE);
            let mon = find_monitor(&s.monitor);
            let mp: *mut std::ffi::c_void = match &mon {
                Some(m) => {
                    use gtk::glib::translate::ToGlibPtr;
                    let p: *mut gtk::gdk::ffi::GdkMonitor = m.to_glib_none().0;
                    p as *mut std::ffi::c_void
                }
                None => std::ptr::null_mut(),
            };
            (l.set_monitor)(ptr, mp);
        }
        *INFO.lock().unwrap() = Some(WindowInfo { mode: "layer-shell".into(), wayland, layer_shell: true, hw_notch: None });
    } else {
        // X11 (or no layer-shell): a normal frameless window placed at the top.
        let _ = win.set_always_on_top(true);
        let _ = win.set_skip_taskbar(true);
        let _ = win.set_focusable(false);
        gw.set_type_hint(gtk::gdk::WindowTypeHint::Dock);
        gw.stick();
        let display = gw.display();
        let mon = find_monitor(&s.monitor).or_else(|| display.primary_monitor()).or_else(|| display.monitor(0));
        if let Some(m) = mon {
            let g = m.geometry();
            let x = match s.placement() {
                "left" => g.x(),
                "right" => g.x() + g.width() - CANVAS_W as i32,
                _ => g.x() + (g.width() - CANVAS_W as i32) / 2,
            };
            let top = if s.respect_panels { m.workarea().y() } else { g.y() };
            gw.move_(x, top + s.top_gap());
        }
        *INFO.lock().unwrap() = Some(WindowInfo { mode: if wayland { "fallback".into() } else { "x11".into() }, wayland, layer_shell: false, hw_notch: None });
    }
}

#[cfg(target_os = "macos")]
use mac::{monitor_names, place};

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn place(_win: &tauri::WebviewWindow, _s: &NotchSettings, _first: bool) {}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn monitor_names() -> Vec<String> {
    vec![]
}

/// macOS: a borderless window above the menu bar on every Space. On a screen with a
/// camera notch the Notch style wraps around it. Clicks outside the pill go through
/// to the menu bar and windows underneath: macOS has no input regions, so a small
/// watcher turns mouse events on only while the pointer is over the pill (`track_pointer`).
#[cfg(target_os = "macos")]
mod mac {
    use super::{HwNotch, NotchSettings, WindowInfo, CANVAS_H, CANVAS_W, INFO};
    use objc2::rc::Retained;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSMainMenuWindowLevel, NSScreen, NSWindow, NSWindowCollectionBehavior};
    use objc2_foundation::NSPoint;

    fn notch_of(scr: &NSScreen) -> Option<HwNotch> {
        let top = scr.safeAreaInsets().top;
        if top <= 0.0 {
            return None;
        }
        let (l, r) = (scr.auxiliaryTopLeftArea(), scr.auxiliaryTopRightArea());
        let w = scr.frame().size.width - l.size.width - r.size.width;
        (w > 0.0).then_some(HwNotch { w, h: top })
    }

    fn screens(mtm: MainThreadMarker) -> Vec<Retained<NSScreen>> {
        NSScreen::screens(mtm).iter().collect()
    }

    /// Screen names as macOS shows them ("Built-in Retina Display", "LG UltraFine").
    pub fn monitor_names() -> Vec<String> {
        let Some(mtm) = MainThreadMarker::new() else { return vec![] };
        screens(mtm).iter().map(|s| s.localizedName().to_string()).collect()
    }

    /// The chosen screen, else the one with a camera notch, else the menu bar's screen.
    fn pick(mtm: MainThreadMarker, name: &str) -> Option<Retained<NSScreen>> {
        let all = screens(mtm);
        let named = (!name.is_empty()).then(|| all.iter().find(|s| s.localizedName().to_string() == name).cloned()).flatten();
        named.or_else(|| all.iter().find(|s| notch_of(s).is_some()).cloned()).or_else(|| all.first().cloned())
    }

    /// Main thread only.
    pub fn place(win: &tauri::WebviewWindow, s: &NotchSettings, _first: bool) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let Some(scr) = pick(mtm, &s.monitor) else { return };
        let Ok(ptr) = win.ns_window() else { return };
        // SAFETY: Tauri hands out its live NSWindow; we're on the main thread.
        let ns: &NSWindow = unsafe { &*(ptr as *const NSWindow) };
        let frame = scr.frame();
        let visible = scr.visibleFrame();
        let hw = notch_of(&scr);
        // Height of the menu bar on that screen (0 if it hides itself).
        let menu_h = (frame.origin.y + frame.size.height) - (visible.origin.y + visible.size.height);
        let x = match s.placement() {
            "left" => frame.origin.x,
            "right" => frame.origin.x + frame.size.width - CANVAS_W,
            _ => frame.origin.x + (frame.size.width - CANVAS_W) / 2.0,
        };
        // Down from the top of the screen: the Notch style sits on the camera notch (in the
        // menu bar); otherwise below the menu bar unless "stay below a panel" is off.
        let down = if s.attached() && hw.is_some() {
            0.0
        } else {
            (if s.respect_panels { menu_h } else { 0.0 }) + s.top_gap() as f64
        };
        // Cocoa's origin is the bottom-left corner of the window.
        ns.setFrameOrigin(NSPoint::new(x, frame.origin.y + frame.size.height - down - CANVAS_H));
        // Above the menu bar (and its status items); menus that open still cover it.
        ns.setLevel(NSMainMenuWindowLevel + 2);
        let mut b = NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::Stationary | NSWindowCollectionBehavior::IgnoresCycle;
        if s.over_fullscreen {
            b |= NSWindowCollectionBehavior::FullScreenAuxiliary;
        }
        ns.setCollectionBehavior(b);
        ns.setHasShadow(false);
        *INFO.lock().unwrap() = Some(WindowInfo { mode: "macos".into(), wayland: false, layer_shell: false, hw_notch: hw });
    }
}

/// macOS stand-in for an input region: the rectangles that take the pointer, and whether
/// the window takes mouse events right now.
#[cfg(target_os = "macos")]
static INPUT_RECTS: Mutex<Vec<Rect>> = Mutex::new(Vec::new());

/// macOS: every 40 ms, let the window take the mouse only while the pointer is over the
/// pill, and tell the page when it enters or leaves (hover works without the window being
/// focused). Runs once for the life of the app; idles while the Notch is closed.
#[cfg(target_os = "macos")]
fn track_pointer(app: &AppHandle) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tauri::Emitter;
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let mut inside: Option<bool> = None;
        loop {
            let Some(w) = app.get_webview_window(LABEL) else {
                inside = None;
                std::thread::sleep(std::time::Duration::from_millis(500));
                continue;
            };
            std::thread::sleep(std::time::Duration::from_millis(40));
            let (Ok(cur), Ok(pos), Ok(scale)) = (w.cursor_position(), w.outer_position(), w.scale_factor()) else { continue };
            let (lx, ly) = ((cur.x - pos.x as f64) / scale, (cur.y - pos.y as f64) / scale);
            let now = INPUT_RECTS.lock().unwrap().iter().any(|r| lx >= r.x && lx < r.x + r.w && ly >= r.y && ly < r.y + r.h);
            if inside != Some(now) {
                inside = Some(now);
                let _ = w.set_ignore_cursor_events(!now);
                let _ = app.emit_to(LABEL, "notch-pointer", now);
            }
        }
    });
}

/// Create the Notch window if it's enabled and doesn't exist; close it if it's
/// turned off. Safe to call from any thread, as often as settings change.
pub fn sync(app: &AppHandle, s: &Settings) {
    let n = s.notch.clone();
    let existing = app.get_webview_window(LABEL);
    match (n.enabled && SUPPORTED, existing) {
        (false, Some(w)) => {
            let _ = w.destroy();
        }
        (false, None) => {}
        (true, Some(w)) => {
            let w2 = w.clone();
            let _ = app.run_on_main_thread(move || place(&w2, &n, false));
        }
        (true, None) => {
            let app = app.clone();
            // Building a window from the main thread can deadlock; do it from a worker.
            std::thread::spawn(move || {
                let built = WebviewWindowBuilder::new(&app, LABEL, WebviewUrl::App("index.html".into()))
                    .title("NEXUS Notch")
                    .inner_size(CANVAS_W, CANVAS_H)
                    .resizable(false)
                    .decorations(false)
                    .transparent(true)
                    .shadow(false)
                    .always_on_top(true)
                    .skip_taskbar(true)
                    .focused(false)
                    .visible(false);
                // macOS: on every Space, and a click on the pill works without focusing it first.
                #[cfg(target_os = "macos")]
                let built = built.visible_on_all_workspaces(true).accept_first_mouse(true);
                let built = built.build();
                match built {
                    Ok(w) => {
                        #[cfg(target_os = "macos")]
                        {
                            let _ = w.set_ignore_cursor_events(true);
                            track_pointer(&app);
                        }
                        let _ = app.run_on_main_thread(move || {
                            place(&w, &n, true);
                            let _ = w.show();
                            // Empty input region until the page reports the pill.
                            set_input(&w, &[Rect { x: CANVAS_W / 2.0 - 90.0, y: 0.0, w: 180.0, h: 36.0 }]);
                            ensure_painted(&w);
                        });
                    }
                    Err(e) => log::warn!("Couldn't create the NEXUS Notch window: {e}"),
                }
            });
        }
    }
}

/// Make sure the Notch really appears after it's created. Main thread only.
///
/// The first time a layer-shell window with a WebKit view in it is mapped, GTK gets
/// KWin's configure but never paints a frame, so the surface exists and stays invisible
/// until it's mapped again (which is what changing the Notch's screen in Settings did).
/// Nothing has been shown at that point, so mapping it again here isn't visible.
#[cfg(target_os = "linux")]
fn ensure_painted(win: &tauri::WebviewWindow) {
    use gtk::glib::{self, ControlFlow};
    use gtk::prelude::*;
    use std::cell::Cell;
    use std::rc::Rc;

    if !info().layer_shell {
        return;
    }
    let Ok(gw) = win.gtk_window() else { return };
    let painted = Rc::new(Cell::new(false));
    let p = painted.clone();
    let mut handler = Some(gw.connect_draw(move |_, _| {
        p.set(true);
        glib::Propagation::Proceed
    }));
    let win = win.clone();
    let weak = gw.downgrade();
    drop(gw);
    let mut checks = 0;
    let mut remaps = 0;
    glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
        let Some(gw) = weak.upgrade() else { return ControlFlow::Break };
        checks += 1;
        if !painted.get() && checks <= 25 {
            // Not mapped yet: the show request is still on its way.
            if gw.is_mapped() && remaps < 5 {
                remaps += 1;
                log::info!("The Notch wasn't painted after it was shown; mapping it again ({remaps})");
                gw.hide();
                gw.show();
                // The page may have reported the pill before the new surface existed.
                let rects = LAST_INPUT.lock().unwrap().clone();
                set_input(&win, &rects);
            }
            return ControlFlow::Continue;
        }
        if !painted.get() {
            log::warn!("The NEXUS Notch window was never painted");
        }
        if let Some(h) = handler.take() {
            gw.disconnect(h);
        }
        ControlFlow::Break
    });
}

#[cfg(not(target_os = "linux"))]
fn ensure_painted(_win: &tauri::WebviewWindow) {}

/// The input region last asked for, to apply again when the surface is recreated.
#[cfg(target_os = "linux")]
static LAST_INPUT: Mutex<Vec<Rect>> = Mutex::new(Vec::new());

#[derive(Deserialize, Serialize, Clone, Copy, Debug)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Only these rectangles of the canvas take pointer input (and drops).
#[cfg(target_os = "linux")]
fn set_input(win: &tauri::WebviewWindow, rects: &[Rect]) {
    use gtk::prelude::*;
    *LAST_INPUT.lock().unwrap() = rects.to_vec();
    let Ok(gw) = win.gtk_window() else { return };
    let Some(gdk_win) = gw.window() else { return };
    let ints: Vec<gtk::cairo::RectangleInt> = rects
        .iter()
        .filter(|r| r.w > 0.0 && r.h > 0.0)
        .map(|r| gtk::cairo::RectangleInt::new(r.x.floor() as i32, r.y.floor() as i32, r.w.ceil() as i32, r.h.ceil() as i32))
        .collect();
    let region = gtk::cairo::Region::create_rectangles(&ints);
    gdk_win.input_shape_combine_region(&region, 0, 0);
}

#[cfg(target_os = "macos")]
fn set_input(_win: &tauri::WebviewWindow, rects: &[Rect]) {
    *INPUT_RECTS.lock().unwrap() = rects.iter().filter(|r| r.w > 0.0 && r.h > 0.0).copied().collect();
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn set_input(_win: &tauri::WebviewWindow, _rects: &[Rect]) {}

/// Keyboard focus for the Notch:
/// - "none": never takes the keyboard (collapsed, or expanded by hovering).
/// - "on_demand": takes it only if you click inside it (expanded).
/// - "grab": you clicked into a text field (the AI box), so take it now.
#[cfg(target_os = "linux")]
fn set_keyboard(win: &tauri::WebviewWindow, mode: &str) {
    let Ok(gw) = win.gtk_window() else { return };
    if let Some(l) = lls::get() {
        let ptr = gtk_ptr(&gw);
        if unsafe { (l.is_layer_window)(ptr) } != 0 {
            let m = if mode == "none" { lls::KB_NONE } else { lls::KB_ON_DEMAND };
            unsafe { (l.set_keyboard_mode)(ptr, m) };
            return;
        }
    }
    let _ = win.set_focusable(mode != "none");
    if mode == "grab" {
        let _ = win.set_focus();
    }
}

/// macOS: the window becomes key when you click into it; "grab" (a text field was
/// clicked) makes sure it is.
#[cfg(not(target_os = "linux"))]
fn set_keyboard(win: &tauri::WebviewWindow, mode: &str) {
    if mode == "grab" {
        let _ = win.set_focus();
    }
}

// ---------- status for the collapsed Notch ----------

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Power {
    pub percent: f32,
    /// Connected to power and charging (or full on AC).
    pub charging: bool,
    pub plugged: bool,
    pub full: bool,
    pub minutes_left: Option<u64>,
}

/// macOS: battery state from `pmset -g batt`, or None on a Mac without a battery.
#[cfg(target_os = "macos")]
pub fn mac_power() -> Option<Power> {
    let out = std::process::Command::new("pmset").args(["-g", "batt"]).output().ok()?;
    parse_pmset(&String::from_utf8_lossy(&out.stdout))
}

/// `Now drawing from 'AC Power'` / ` -InternalBattery-0 (id=…)\t85%; charging; 1:23 remaining present: true`
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn parse_pmset(text: &str) -> Option<Power> {
    let plugged = text.lines().next().is_some_and(|l| l.contains("AC Power"));
    let line = text.lines().find(|l| l.contains("InternalBattery"))?;
    let info = line.split_once('\t').map(|(_, r)| r).unwrap_or(line);
    let mut parts = info.split(';').map(str::trim);
    let percent: f32 = parts.next()?.trim_end_matches('%').parse().ok()?;
    let state = parts.next().unwrap_or("");
    let minutes_left = parts.next().and_then(|r| {
        let (h, m) = r.split_whitespace().next()?.split_once(':')?;
        let t = h.parse::<u64>().ok()? * 60 + m.parse::<u64>().ok()?;
        (t > 0).then_some(t)
    });
    let full = state == "charged" || percent >= 100.0 && plugged;
    Some(Power {
        percent: percent.clamp(0.0, 100.0),
        charging: state == "charging" || plugged && (full || state == "AC attached"),
        plugged: plugged || state == "charging",
        full,
        minutes_left: if state == "discharging" { minutes_left } else { None },
    })
}

/// Battery state, or None on a desktop PC (no system battery).
pub fn power(root: &std::path::Path) -> Option<Power> {
    #[cfg(target_os = "macos")]
    if std::env::var_os("NEXUS_POWER_SUPPLY_DIR").is_none() {
        let _ = root;
        return mac_power();
    }
    let b = crate::sysmon::read_battery(root)?;
    let plugged = ac_online(root);
    let status = b.status.as_str();
    let full = status == "Full";
    Some(Power {
        percent: b.percent.clamp(0.0, 100.0),
        charging: status == "Charging" || (plugged && (full || status == "Not charging")),
        plugged: plugged || status == "Charging",
        full,
        minutes_left: b.minutes_left,
    })
}

fn ac_online(root: &std::path::Path) -> bool {
    let Ok(rd) = std::fs::read_dir(root) else { return false };
    rd.flatten().map(|e| e.path()).any(|p| {
        let t = std::fs::read_to_string(p.join("type")).unwrap_or_default();
        matches!(t.trim(), "Mains" | "USB" | "USB_C" | "USB_PD") && std::fs::read_to_string(p.join("online")).map(|s| s.trim() == "1").unwrap_or(false)
    })
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct ClockPref {
    /// Locale for time formatting (from Plasma's region settings or $LC_TIME/$LANG), BCP 47.
    pub locale: String,
    /// Some(true/false) when Plasma's Digital Clock forces 24-hour or 12-hour.
    pub force_24h: Option<bool>,
}

/// The system's 12/24-hour preference: Plasma's Digital Clock setting if it forces
/// one, else the region (Formats) locale, which the page turns into an hour cycle.
pub fn clock_pref() -> ClockPref {
    let cfg = dirs::config_dir();
    let locale = cfg
        .as_ref()
        .and_then(|c| std::fs::read_to_string(c.join("plasma-localerc")).ok())
        .and_then(|t| crate::desktop::ini_get(&t, "Formats", "LC_TIME").or_else(|| crate::desktop::ini_get(&t, "Formats", "LANG")))
        .or_else(|| ["LC_ALL", "LC_TIME", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())))
        .unwrap_or_default();
    let force_24h = cfg
        .and_then(|c| std::fs::read_to_string(c.join("plasma-org.kde.plasma.desktop-appletsrc")).ok())
        .and_then(|t| digital_clock_24h(&t));
    ClockPref { locale: bcp47(&locale), force_24h }
}

/// "de_DE.UTF-8@euro" → "de-DE"; "C"/"POSIX" → "".
pub fn bcp47(posix: &str) -> String {
    let base = posix.split(['.', '@']).next().unwrap_or("").trim();
    if base.is_empty() || base == "C" || base == "POSIX" {
        return String::new();
    }
    base.replace('_', "-")
}

/// Plasma's Digital Clock stores `use24hFormat`: 0 = 12-hour, 1 = follow region, 2 = 24-hour.
pub fn digital_clock_24h(applets: &str) -> Option<bool> {
    applets.lines().filter_map(|l| l.trim().strip_prefix("use24hFormat=")).find_map(|v| match v.trim() {
        "0" => Some(false),
        "2" => Some(true),
        _ => None,
    })
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct NetStatus {
    pub connected: bool,
    /// "wifi" | "ethernet" | "other" | ""
    pub kind: String,
    pub iface: String,
    /// NetworkManager's connection name (Wi-Fi network name), when available.
    pub name: String,
}

pub async fn net_status() -> NetStatus {
    let mut st = NetStatus::default();
    if let Ok(rd) = std::fs::read_dir("/sys/class/net") {
        let mut ifaces: Vec<_> = rd.flatten().map(|e| e.path()).collect();
        ifaces.sort();
        for p in ifaces {
            let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
            if name == "lo" || !p.join("device").exists() {
                continue;
            }
            let up = std::fs::read_to_string(p.join("operstate")).map(|s| s.trim() == "up").unwrap_or(false);
            if up {
                st.connected = true;
                st.iface = name;
                st.kind = if p.join("wireless").exists() || p.join("phy80211").exists() { "wifi".into() } else { "ethernet".into() };
                break;
            }
        }
    }
    if let Ok(conn) = zbus::Connection::system().await {
        let get = |path: String, iface: &'static str, prop: &'static str| {
            let conn = conn.clone();
            async move {
                conn.call_method(Some("org.freedesktop.NetworkManager"), path.as_str(), Some("org.freedesktop.DBus.Properties"), "Get", &(iface, prop))
                    .await
                    .ok()
                    .and_then(|m| m.body().deserialize::<zbus::zvariant::OwnedValue>().ok())
            }
        };
        if let Some(v) = get("/org/freedesktop/NetworkManager".into(), "org.freedesktop.NetworkManager", "PrimaryConnection").await {
            if let Ok(path) = zbus::zvariant::OwnedObjectPath::try_from(v) {
                if path.as_str() != "/" {
                    if let Some(id) = get(path.to_string(), "org.freedesktop.NetworkManager.Connection.Active", "Id").await {
                        st.name = String::try_from(id).unwrap_or_default();
                    }
                    if let Some(t) = get(path.to_string(), "org.freedesktop.NetworkManager.Connection.Active", "Type").await {
                        let t = String::try_from(t).unwrap_or_default();
                        st.connected = true;
                        st.kind = match t.as_str() {
                            "802-11-wireless" => "wifi".into(),
                            "802-3-ethernet" => "ethernet".into(),
                            _ if st.kind.is_empty() => "other".into(),
                            _ => st.kind.clone(),
                        };
                    }
                }
            }
        }
    }
    st
}

// ---------- commands ----------

// ---------- dragging a Shelf item out ----------

/// Result of a drag out of the Shelf, sent to the Notch as `shelf-drag-end`.
#[derive(Serialize, Clone, Debug)]
pub struct DragEnd {
    pub id: String,
    /// The other app took it (false: cancelled, or nothing accepted the drop).
    pub ok: bool,
}

/// Start a native GTK drag for a Shelf item, like dragging from Dolphin: files go out as
/// text/uri-list (plus the path as text), text as the usual text targets. GTK tells us
/// for sure whether the drop was taken (`drag-failed` is only emitted when it wasn't),
/// which WebKit's HTML5 drag doesn't report reliably on Wayland.
#[cfg(target_os = "linux")]
fn begin_drag(app: &AppHandle, win: &tauri::WebviewWindow, item: crate::shelf::ShelfItem) {
    use gtk::prelude::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use tauri::Emitter;

    let Ok(gw) = win.gtk_window() else { return };
    let widget: gtk::Widget = gw.upcast();
    let targets = gtk::TargetList::new(&[]);
    const URIS: u32 = 1;
    const TEXT: u32 = 2;
    let is_link = item.kind == "text" && item.mime == "text/x-uri";
    if item.kind == "file" || is_link {
        targets.add(&gtk::gdk::Atom::intern("text/uri-list"), 0, URIS);
    }
    targets.add_text_targets(TEXT);
    let uri = if item.kind == "file" { item.uri.clone() } else { item.text.trim().to_string() };
    let text = if item.kind == "file" { item.path.clone() } else { item.text.clone() };

    let failed = Rc::new(Cell::new(false));
    let handlers: Rc<RefCell<Vec<gtk::glib::SignalHandlerId>>> = Rc::new(RefCell::new(vec![]));
    let h1 = widget.connect_drag_data_get(move |_, _, sel, info, _| {
        if info == URIS {
            sel.set_uris(&[uri.as_str()]);
        } else {
            sel.set_text(&text);
        }
    });
    let f = failed.clone();
    let h2 = widget.connect_drag_failed(move |_, _, _| {
        f.set(true);
        gtk::glib::Propagation::Proceed
    });
    let (app2, id, hs) = (app.clone(), item.id.clone(), handlers.clone());
    let h3 = widget.connect_drag_end(move |w, _| {
        let _ = app2.emit_to(LABEL, "shelf-drag-end", DragEnd { id: id.clone(), ok: !failed.get() });
        // One drag, one set of handlers.
        let w = w.clone();
        let hs = hs.clone();
        gtk::glib::idle_add_local_once(move || {
            for h in hs.borrow_mut().drain(..) {
                w.disconnect(h);
            }
        });
    });
    handlers.borrow_mut().extend([h1, h2, h3]);

    match widget.drag_begin_with_coordinates(&targets, gtk::gdk::DragAction::COPY, 1, None, -1, -1) {
        Some(ctx) => {
            let icon = if item.kind == "file" {
                if item.is_dir { "folder".to_string() } else { gtk::gio::content_type_get_generic_icon_name(&item.mime).map(|s| s.to_string()).unwrap_or_else(|| "text-x-generic".into()) }
            } else if is_link {
                "text-html".into()
            } else {
                "text-x-generic".into()
            };
            ctx.drag_set_icon_name(&icon, 0, 0);
        }
        None => {
            for h in handlers.borrow_mut().drain(..) {
                widget.disconnect(h);
            }
            let _ = app.emit_to(LABEL, "shelf-drag-end", DragEnd { id: item.id, ok: false });
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn begin_drag(_app: &AppHandle, _win: &tauri::WebviewWindow, _item: crate::shelf::ShelfItem) {}

pub mod commands {
    use super::*;
    use crate::commands::AppState;
    use crate::{media, notifications, shelf};
    use tauri::{Emitter, State};

    type R<T> = Result<T, String>;

    #[derive(Serialize)]
    pub struct Status {
        power: Option<Power>,
        clock: ClockPref,
        shelf_count: i64,
        window: WindowInfo,
    }

    #[tauri::command]
    pub fn notch_status(st: State<AppState>) -> Status {
        Status {
            // NEXUS_POWER_SUPPLY_DIR lets tests point at a fake /sys/class/power_supply.
            power: power(std::path::Path::new(&std::env::var("NEXUS_POWER_SUPPLY_DIR").unwrap_or_else(|_| "/sys/class/power_supply".into()))),
            clock: clock_pref(),
            shelf_count: shelf::count(&st.db),
            window: info(),
        }
    }

    #[tauri::command]
    pub async fn notch_net() -> NetStatus {
        net_status().await
    }

    #[tauri::command]
    pub fn notch_input_region(app: AppHandle, rects: Vec<Rect>) {
        if let Some(w) = app.get_webview_window(LABEL) {
            let w2 = w.clone();
            let _ = app.run_on_main_thread(move || set_input(&w2, &rects));
        }
    }

    #[tauri::command]
    pub fn notch_keyboard(app: AppHandle, mode: String) {
        if let Some(w) = app.get_webview_window(LABEL) {
            let w2 = w.clone();
            let _ = app.run_on_main_thread(move || set_keyboard(&w2, &mode));
        }
    }

    #[tauri::command]
    pub fn notch_monitors(app: AppHandle) -> Vec<String> {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = app.run_on_main_thread(move || {
            let _ = tx.send(monitor_names());
        });
        rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap_or_default()
    }

    /// Open something from the Notch: "search", "dashboard", or anything the
    /// Dashboard understands ("section", "chat", "ask", "palette").
    #[tauri::command]
    pub fn notch_open(app: AppHandle, kind: String, value: String) {
        match kind.as_str() {
            "search" => crate::toggle_search(&app),
            "dashboard" => crate::show_main(&app),
            _ => {
                crate::show_main(&app);
                let _ = app.emit_to("main", "cli", serde_json::json!({ "kind": kind, "value": value }));
            }
        }
    }

    // media

    #[tauri::command]
    pub async fn media_state() -> R<Option<media::MediaState>> {
        media::current().await
    }

    #[tauri::command]
    pub async fn media_control(player: String, action: String, offset_us: Option<i64>) -> R<()> {
        media::control(&player, &action, offset_us.unwrap_or(0)).await
    }

    #[tauri::command]
    pub async fn media_art(url: String) -> R<String> {
        media::art(&url).await
    }

    // notifications

    #[tauri::command]
    pub fn notif_list() -> Vec<notifications::Notification> {
        notifications::history()
    }

    #[tauri::command]
    pub fn notif_dismiss(id: u64) {
        notifications::dismiss(id)
    }

    #[tauri::command]
    pub fn notif_clear() {
        notifications::clear()
    }

    #[tauri::command]
    pub async fn notif_dnd() -> bool {
        notifications::do_not_disturb().await
    }

    // shelf

    fn changed(app: &AppHandle) {
        let _ = app.emit("shelf-changed", ());
    }

    #[tauri::command]
    pub fn shelf_list(st: State<AppState>) -> R<Vec<shelf::ShelfItem>> {
        shelf::list(&st.db).map_err(|e| e.to_string())
    }

    /// Paths or file:// URIs dropped on the Notch.
    #[tauri::command]
    pub fn shelf_add_files(app: AppHandle, st: State<AppState>, paths: Vec<String>) -> R<shelf::AddResult> {
        let max = Settings::load(&st.db).notch.shelf.max_items;
        let mut local = vec![];
        let mut links = vec![];
        for p in paths {
            if p.starts_with('/') {
                local.push(p);
            } else if let Some(path) = shelf::path_from_uri(&p) {
                local.push(path);
            } else if shelf::is_link(&p) {
                links.push(p);
            }
        }
        let mut r = shelf::add_paths(&st.db, &local, max).map_err(|e| e.to_string())?;
        for l in links {
            if shelf::add_text(&st.db, &l, max).map_err(|e| e.to_string())?.is_some() {
                r.added += 1;
            }
        }
        changed(&app);
        Ok(r)
    }

    #[tauri::command]
    pub fn shelf_add_text(app: AppHandle, st: State<AppState>, text: String) -> R<Option<shelf::ShelfItem>> {
        let max = Settings::load(&st.db).notch.shelf.max_items;
        let r = shelf::add_text(&st.db, &text, max).map_err(|e| e.to_string())?;
        changed(&app);
        Ok(r)
    }

    /// Take one item off the Shelf (after a confirmed drop, or by hand). Never deletes files.
    #[tauri::command]
    pub fn shelf_remove(app: AppHandle, st: State<AppState>, id: String) -> R<bool> {
        let r = shelf::remove(&st.db, &id).map_err(|e| e.to_string())?;
        changed(&app);
        Ok(r)
    }

    #[tauri::command]
    pub fn shelf_clear(app: AppHandle, st: State<AppState>) -> R<()> {
        shelf::clear(&st.db).map_err(|e| e.to_string())?;
        changed(&app);
        Ok(())
    }

    #[tauri::command]
    pub fn shelf_reorder(app: AppHandle, st: State<AppState>, ids: Vec<String>) -> R<()> {
        shelf::reorder(&st.db, &ids).map_err(|e| e.to_string())?;
        changed(&app);
        Ok(())
    }

    /// Drag a Shelf item out with the system's drag and drop (the pointer is held down
    /// on the item). The Notch hears back through `shelf-drag-end`.
    #[tauri::command]
    pub fn shelf_drag(app: AppHandle, st: State<AppState>, id: String) -> R<()> {
        let item = shelf::list(&st.db).map_err(|e| e.to_string())?.into_iter().find(|i| i.id == id).ok_or("That item isn't on the Shelf any more.")?;
        if item.missing {
            return Err("The file isn't there any more.".into());
        }
        let win = app.get_webview_window(LABEL).ok_or("The Notch isn't open.")?;
        let (app2, w) = (app.clone(), win.clone());
        win.run_on_main_thread(move || begin_drag(&app2, &w, item)).map_err(|e| e.to_string())
    }

    #[tauri::command]
    pub fn shelf_reveal(path: String) -> R<()> {
        // macOS: Finder, with the file selected.
        #[cfg(target_os = "macos")]
        return std::process::Command::new("open").arg("-R").arg(&path).spawn().map(|_| ()).map_err(|e| e.to_string());
        #[allow(unreachable_code)]
        // Open the folder that holds the file (Dolphin selects it with --select).
        if crate::desktop::which("dolphin") {
            std::process::Command::new("dolphin")
                .arg("--select")
                .arg(&path)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map(|_| ())
                .map_err(|e| e.to_string())
        } else {
            let parent = std::path::Path::new(&path).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or(path);
            crate::desktop::open_target(&parent)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn supply(root: &std::path::Path, name: &str, files: &[(&str, &str)]) {
        let d = root.join(name);
        std::fs::create_dir_all(&d).unwrap();
        for (f, v) in files {
            std::fs::write(d.join(f), v).unwrap();
        }
    }

    fn root(tag: &str) -> std::path::PathBuf {
        let r = std::env::temp_dir().join(format!("nexus-notch-ps-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&r);
        std::fs::create_dir_all(&r).unwrap();
        r
    }

    #[test]
    fn battery_charging_and_desktop() {
        let r = root("a");
        supply(&r, "BAT0", &[("type", "Battery"), ("capacity", "57"), ("status", "Discharging")]);
        supply(&r, "AC", &[("type", "Mains"), ("online", "0")]);
        let p = power(&r).unwrap();
        assert_eq!((p.percent, p.charging, p.plugged), (57.0, false, false));

        supply(&r, "BAT0", &[("status", "Charging")]);
        supply(&r, "AC", &[("online", "1")]);
        let p = power(&r).unwrap();
        assert!(p.charging && p.plugged);

        // Full and on AC still shows the plug.
        supply(&r, "BAT0", &[("status", "Full"), ("capacity", "100")]);
        let p = power(&r).unwrap();
        assert!(p.charging && p.full);

        // A desktop: only a mouse battery (scope=Device) and AC. No indicator.
        let d = root("b");
        supply(&d, "hidpp_battery_0", &[("type", "Battery"), ("scope", "Device"), ("capacity", "80"), ("status", "Discharging")]);
        supply(&d, "AC", &[("type", "Mains"), ("online", "1")]);
        assert!(power(&d).is_none());
    }

    #[test]
    fn pmset_battery() {
        let p = parse_pmset("Now drawing from 'Battery Power'\n -InternalBattery-0 (id=1234)\t85%; discharging; 3:10 remaining present: true\n").unwrap();
        assert_eq!((p.percent, p.charging, p.plugged, p.full, p.minutes_left), (85.0, false, false, false, Some(190)));
        let p = parse_pmset("Now drawing from 'AC Power'\n -InternalBattery-0 (id=1234)\t42%; charging; 0:51 remaining present: true\n").unwrap();
        assert!(p.charging && p.plugged && !p.full && p.minutes_left.is_none());
        let p = parse_pmset("Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t100%; charged; 0:00 remaining present: true\n").unwrap();
        assert!(p.full && p.charging);
        assert!(parse_pmset("Now drawing from 'AC Power'\n").is_none());
    }

    #[test]
    fn clock_preferences() {
        assert_eq!(bcp47("de_DE.UTF-8"), "de-DE");
        assert_eq!(bcp47("en_US.UTF-8@euro"), "en-US");
        assert_eq!(bcp47("C"), "");
        let applets = "[Containments][2][Applets][20][Configuration][Appearance]\nshowDate=false\nuse24hFormat=2\n";
        assert_eq!(digital_clock_24h(applets), Some(true));
        assert_eq!(digital_clock_24h("use24hFormat=0"), Some(false));
        assert_eq!(digital_clock_24h("use24hFormat=1"), None);
        assert_eq!(digital_clock_24h("nothing"), None);
    }
}
