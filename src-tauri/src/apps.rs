//! Installed applications from .desktop files, their icons, and launching them.
//! On macOS: the .app bundles in the Applications folders (see `mac` below).

use crate::db::{now, Db};
use crate::desktop::{ini_get, which};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

#[derive(Serialize, Clone, Debug)]
pub struct App {
    pub id: String, // desktop file id, e.g. org.kde.dolphin.desktop
    pub name: String,
    pub generic: String,
    pub comment: String,
    pub icon: Option<String>, // absolute path to an icon file
    pub keywords: String,
    pub path: String,
}

pub fn data_dirs() -> Vec<PathBuf> {
    let mut v = vec![];
    if let Some(d) = dirs::data_dir() {
        v.push(d);
    }
    let sys = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    for d in sys.split(':').filter(|d| !d.is_empty()) {
        v.push(PathBuf::from(d));
    }
    for extra in ["/var/lib/flatpak/exports/share", "/usr/share"] {
        let p = PathBuf::from(extra);
        if !v.contains(&p) {
            v.push(p);
        }
    }
    if let Some(h) = dirs::home_dir() {
        let p = h.join(".local/share/flatpak/exports/share");
        if !v.contains(&p) {
            v.push(p);
        }
    }
    v
}

fn locale_get(text: &str, key: &str) -> Option<String> {
    let lang = std::env::var("LANG").unwrap_or_default();
    let lang = lang.split(['.', '@']).next().unwrap_or("");
    let short = lang.split('_').next().unwrap_or("");
    for k in [format!("{key}[{lang}]"), format!("{key}[{short}]")] {
        if !lang.is_empty() {
            if let Some(v) = ini_get(text, "Desktop Entry", &k) {
                return Some(v);
            }
        }
    }
    ini_get(text, "Desktop Entry", key)
}

pub fn parse_desktop(id: &str, path: &Path, text: &str) -> Option<App> {
    let get = |k: &str| ini_get(text, "Desktop Entry", k);
    if get("Type").as_deref() != Some("Application") {
        return None;
    }
    if get("NoDisplay").as_deref() == Some("true") || get("Hidden").as_deref() == Some("true") {
        return None;
    }
    let desktops = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "KDE".into());
    let current: Vec<&str> = desktops.split(':').collect();
    if let Some(only) = get("OnlyShowIn") {
        if !only.split(';').any(|d| current.contains(&d)) {
            return None;
        }
    }
    if let Some(not) = get("NotShowIn") {
        if not.split(';').any(|d| current.contains(&d)) {
            return None;
        }
    }
    if let Some(t) = get("TryExec") {
        let t = t.trim();
        if !(Path::new(t).is_absolute() && Path::new(t).exists() || which(t)) {
            return None;
        }
    }
    let name = locale_get(text, "Name")?;
    Some(App {
        id: id.to_string(),
        name,
        generic: locale_get(text, "GenericName").unwrap_or_default(),
        comment: locale_get(text, "Comment").unwrap_or_default(),
        icon: get("Icon").and_then(|i| icon_path(&i)),
        keywords: locale_get(text, "Keywords").unwrap_or_default().replace(';', " "),
        path: path.to_string_lossy().to_string(),
    })
}

#[cfg(not(target_os = "macos"))]
fn scan() -> Vec<App> {
    let mut seen: HashMap<String, ()> = HashMap::new();
    let mut apps = vec![];
    for d in data_dirs() {
        let dir = d.join("applications");
        let mut stack = vec![dir.clone()];
        while let Some(cur) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&cur) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                if p.extension().and_then(|x| x.to_str()) != Some("desktop") {
                    continue;
                }
                let id = p.strip_prefix(&dir).unwrap_or(&p).to_string_lossy().replace('/', "-");
                if seen.contains_key(&id) {
                    continue; // earlier data dirs win, like the spec says
                }
                seen.insert(id.clone(), ());
                if let Ok(text) = std::fs::read_to_string(&p) {
                    if let Some(app) = parse_desktop(&id, &p, &text) {
                        apps.push(app);
                    }
                }
            }
        }
    }
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    apps
}

static CACHE: Mutex<Option<(Instant, Vec<App>)>> = Mutex::new(None);

pub fn list() -> Vec<App> {
    let mut c = CACHE.lock().unwrap();
    if let Some((t, apps)) = c.as_ref() {
        if t.elapsed().as_secs() < 60 {
            return apps.clone();
        }
    }
    let apps = scan();
    *c = Some((Instant::now(), apps.clone()));
    apps
}

pub fn find(id: &str) -> Option<App> {
    list().into_iter().find(|a| a.id == id)
}

// ---- icons ----

fn icon_theme() -> String {
    dirs::config_dir()
        .and_then(|c| std::fs::read_to_string(c.join("kdeglobals")).ok())
        .and_then(|t| ini_get(&t, "Icons", "Theme"))
        .unwrap_or_else(|| "breeze".into())
}

static ICON_CACHE: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);

pub fn icon_path(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    if name.starts_with('/') {
        return Path::new(name).exists().then(|| name.to_string());
    }
    let mut guard = ICON_CACHE.lock().unwrap();
    let cache = guard.get_or_insert_with(HashMap::new);
    if let Some(v) = cache.get(name) {
        return v.clone();
    }
    let found = lookup_icon(name);
    cache.insert(name.to_string(), found.clone());
    found
}

fn lookup_icon(name: &str) -> Option<String> {
    let themes = [icon_theme(), "breeze".into(), "breeze-dark".into(), "hicolor".into(), "Adwaita".into()];
    let subdirs = [
        "scalable/apps", "apps/48", "48x48/apps", "apps/64", "64x64/apps", "128x128/apps", "256x256/apps",
        "apps/32", "32x32/apps", "apps/scalable", "512x512/apps", "places/64", "devices/64", "actions/32",
    ];
    let mut bases: Vec<PathBuf> = vec![];
    if let Some(h) = dirs::home_dir() {
        bases.push(h.join(".icons"));
    }
    for d in data_dirs() {
        bases.push(d.join("icons"));
    }
    for theme in themes.iter() {
        for base in &bases {
            let tdir = base.join(theme);
            if !tdir.is_dir() {
                continue;
            }
            for sub in subdirs {
                for ext in ["svg", "png", "svgz"] {
                    let p = tdir.join(sub).join(format!("{name}.{ext}"));
                    if p.exists() && ext != "svgz" {
                        return Some(p.to_string_lossy().to_string());
                    }
                }
            }
        }
    }
    for ext in ["svg", "png", "xpm"] {
        let p = PathBuf::from(format!("/usr/share/pixmaps/{name}.{ext}"));
        if p.exists() && ext != "xpm" {
            return Some(p.to_string_lossy().to_string());
        }
    }
    None
}

// ---- launching ----

/// Remove field codes (%f, %U, ...) from an Exec line.
pub fn clean_exec(exec: &str) -> Vec<String> {
    shlex::split(exec)
        .unwrap_or_default()
        .into_iter()
        .filter(|a| !(a.len() == 2 && a.starts_with('%')))
        .map(|a| a.replace("%%", "%"))
        .collect()
}

pub fn launch(db: &Db, id: &str) -> Result<(), String> {
    let app = find(id).ok_or_else(|| format!("App {id} not found"))?;
    #[cfg(target_os = "macos")]
    std::process::Command::new("open").arg(&app.path).spawn().map_err(|e| format!("Couldn't open {}: {e}", app.name))?;
    #[cfg(not(target_os = "macos"))]
    launch_desktop_file(&app)?;
    db.conn()
        .execute(
            "INSERT INTO recent_apps(desktop_id,last_used,count) VALUES(?1,?2,1)
             ON CONFLICT(desktop_id) DO UPDATE SET last_used=excluded.last_used, count=count+1",
            rusqlite::params![id, now()],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn launch_desktop_file(app: &App) -> Result<(), String> {
    let launched = if which("kioclient") {
        std::process::Command::new("kioclient").args(["exec", &app.path]).spawn().is_ok()
    } else if which("gio") {
        std::process::Command::new("gio").args(["launch", &app.path]).spawn().is_ok()
    } else {
        false
    };
    if !launched {
        let text = std::fs::read_to_string(&app.path).map_err(|e| e.to_string())?;
        let exec = ini_get(&text, "Desktop Entry", "Exec").ok_or("No Exec line")?;
        let args = clean_exec(&exec);
        let (bin, rest) = args.split_first().ok_or("Empty Exec line")?;
        std::process::Command::new(bin).args(rest).spawn().map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn recent(db: &Db, limit: usize) -> Vec<App> {
    let ids: Vec<String> = {
        let conn = db.conn();
        let mut st = match conn.prepare("SELECT desktop_id FROM recent_apps ORDER BY last_used DESC LIMIT 30") {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        st.query_map([], |r| r.get(0)).map(|r| r.flatten().collect()).unwrap_or_default()
    };
    let all = list();
    ids.iter().filter_map(|id| all.iter().find(|a| &a.id == id).cloned()).take(limit).collect()
}

// ---- macOS: .app bundles ----

#[cfg(target_os = "macos")]
fn scan() -> Vec<App> {
    mac::scan()
}

#[cfg(target_os = "macos")]
mod mac {
    use super::App;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    fn roots() -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> =
            ["/Applications", "/Applications/Utilities", "/System/Applications", "/System/Applications/Utilities", "/System/Library/CoreServices/Applications"]
                .iter()
                .map(PathBuf::from)
                .collect();
        if let Some(h) = dirs::home_dir() {
            v.push(h.join("Applications"));
        }
        v
    }

    /// Where converted icons are kept (inside the asset protocol's scope in tauri.macos.conf.json).
    fn icon_dir() -> Option<PathBuf> {
        Some(dirs::cache_dir()?.join("nexus").join("app-icons"))
    }

    fn plist_value(app: &Path, key: &str) -> Option<String> {
        let out = Command::new("plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(app.join("Contents/Info.plist"))
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (out.status.success() && !v.is_empty()).then_some(v)
    }

    /// The app's icon as a 64px PNG, converted once with `sips` and cached by bundle path.
    fn icon_for(app: &Path, stem: &str) -> Option<String> {
        let dir = icon_dir()?;
        let key: String = app.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
        let png = dir.join(format!("{key}.png"));
        let fresh = |p: &Path| {
            let (Ok(a), Ok(b)) = (std::fs::metadata(p).and_then(|m| m.modified()), std::fs::metadata(app).and_then(|m| m.modified())) else { return false };
            a >= b
        };
        if fresh(&png) {
            return Some(png.to_string_lossy().to_string());
        }
        let mut file = plist_value(app, "CFBundleIconFile").unwrap_or_else(|| stem.to_string());
        if !file.ends_with(".icns") {
            file.push_str(".icns");
        }
        let icns = app.join("Contents/Resources").join(file);
        if !icns.is_file() {
            return None;
        }
        std::fs::create_dir_all(&dir).ok()?;
        let ok = Command::new("sips")
            .args(["-s", "format", "png", "-Z", "64"])
            .arg(&icns)
            .arg("--out")
            .arg(&png)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        ok.then(|| png.to_string_lossy().to_string())
    }

    static SEEN: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, (std::time::SystemTime, App)>>> = std::sync::Mutex::new(None);

    pub fn scan() -> Vec<App> {
        let mut seen = std::collections::HashSet::new();
        let mut apps = vec![];
        for root in roots() {
            let Ok(rd) = std::fs::read_dir(&root) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()) != Some("app") {
                    continue;
                }
                let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                if stem.is_empty() || !seen.insert(stem.clone()) {
                    continue; // /Applications wins over the system copies
                }
                // Reading Info.plist and converting icons runs a few tools per app: keep
                // the result until the bundle changes.
                let mtime = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
                let mut guard = SEEN.lock().unwrap();
                let cache = guard.get_or_insert_with(Default::default);
                if let Some((t, app)) = cache.get(&p) {
                    if Some(*t) == mtime {
                        apps.push(app.clone());
                        continue;
                    }
                }
                let name = plist_value(&p, "CFBundleDisplayName").filter(|n| !n.contains('$')).unwrap_or_else(|| stem.clone());
                let id = plist_value(&p, "CFBundleIdentifier").unwrap_or_else(|| p.to_string_lossy().to_string());
                let app = App {
                    icon: icon_for(&p, &stem),
                    id,
                    keywords: if name != stem { stem.clone() } else { String::new() },
                    name,
                    generic: String::new(),
                    comment: String::new(),
                    path: p.to_string_lossy().to_string(),
                };
                if let Some(t) = mtime {
                    cache.insert(p.clone(), (t, app.clone()));
                }
                apps.push(app);
            }
        }
        apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        apps
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_entry_and_exec() {
        let t = "[Desktop Entry]\nType=Application\nName=Files\nName[fr]=Fichiers\nExec=dolphin %u\nIcon=/nonexistent.png\nKeywords=file;manager;\n";
        let a = parse_desktop("x.desktop", Path::new("/x.desktop"), t).unwrap();
        assert!(a.name == "Files" || a.name == "Fichiers");
        assert_eq!(a.keywords.trim(), "file manager");
        assert_eq!(clean_exec("dolphin %u --x \"a b\""), vec!["dolphin", "--x", "a b"]);
        assert!(parse_desktop("y", Path::new("/y"), "[Desktop Entry]\nType=Application\nName=Y\nNoDisplay=true\n").is_none());
    }
}
