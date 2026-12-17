//! The command registry behind Quick Actions, the Command Palette and Nexus Search:
//! built-in commands, the user's own, and commands from extensions. Every command
//! has an id, name, description, keywords, category, icon, a handler (kind +
//! target) and an optional argument.

use crate::db::Db;
use crate::desktop::{open_target, spawn_shell, which};
use rusqlite::params;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Action {
    pub id: String,
    pub name: String,
    /// "command" | "url" | "folder" | "app"
    pub kind: String,
    /// What runs. May contain `{arg}`, replaced by the argument (quoted for
    /// commands, URL-encoded for links).
    pub target: String,
    pub icon: String,
    pub description: String,
    pub keywords: String,
    pub category: String,
    /// When set, the command takes an argument; this is its label (e.g. "package").
    pub arg: Option<String>,
    pub favorite: bool,
    pub builtin: bool,
    pub source: String,
    pub available: bool,
}

struct Builtin {
    id: &'static str,
    name: &'static str,
    icon: &'static str,
    kind: &'static str,
    cmd: &'static str,
    needs: &'static str,
    description: &'static str,
    keywords: &'static str,
    category: &'static str,
    arg: Option<&'static str>,
}

const fn b(id: &'static str, name: &'static str, icon: &'static str, cmd: &'static str, needs: &'static str, description: &'static str, keywords: &'static str, category: &'static str) -> Builtin {
    Builtin { id, name, icon, kind: "command", cmd, needs, description, keywords, category, arg: None }
}

#[cfg(target_os = "macos")]
const BUILTINS: &[Builtin] = &[
    b("terminal", "Open Terminal", "terminal", "open -a Terminal", "open", "Open a new Terminal window", "console shell zsh terminal cli", "Apps"),
    b("finder", "Open Finder", "folder", "open \"$HOME\"", "open", "Open your home folder in Finder", "files file manager explorer finder", "Apps"),
    b("settings", "Open System Settings", "settings-2", "open -b com.apple.systempreferences", "open", "macOS System Settings", "preferences control panel configure", "System"),
    b("info", "Show system information", "info", "open -a 'System Information'", "open", "Hardware and software details", "about specs hardware cpu gpu", "System"),
    b("bluetooth", "Toggle Bluetooth", "bluetooth", "if [ \"$(blueutil -p)\" = 1 ]; then blueutil -p 0; else blueutil -p 1; fi", "blueutil", "Turn Bluetooth on or off (needs blueutil from Homebrew)", "bt wireless headphones on off", "System"),
    b("wifi", "Toggle Wi-Fi", "wifi", "dev=$(networksetup -listallhardwareports | awk '/Wi-Fi/{getline; print $2}'); if networksetup -getairportpower \"$dev\" | grep -q On; then networksetup -setairportpower \"$dev\" off; else networksetup -setairportpower \"$dev\" on; fi", "networksetup", "Turn Wi-Fi on or off", "wireless network internet wlan on off", "System"),
    b("lock", "Lock screen", "lock", "pmset displaysleepnow", "pmset", "Turn the display off (locks if a password is required after sleep)", "lock away screen", "Session"),
    b("suspend", "Sleep", "moon", "pmset sleepnow", "pmset", "Put the Mac to sleep", "suspend sleep standby", "Session"),
    b("screenshot", "Screenshot of an area", "scan", "screencapture -i \"$HOME/Desktop/Screenshot $(date '+%Y-%m-%d at %H.%M.%S').png\"", "screencapture", "Select a region to capture to the Desktop", "capture screen print region", "Tools"),
    b("screenshot-full", "Screenshot of the screen", "monitor", "screencapture \"$HOME/Desktop/Screenshot $(date '+%Y-%m-%d at %H.%M.%S').png\"", "screencapture", "Capture the whole screen to the Desktop", "capture screen print fullscreen", "Tools"),
    b("downloads", "Open Downloads", "download", "open \"$HOME/Downloads\"", "open", "Open your Downloads folder", "downloads folder", "Places"),
    b("updates", "Software Update", "refresh-cw", "open 'x-apple.systempreferences:com.apple.Software-Update-Settings.extension'", "open", "Check for macOS updates", "upgrade update software", "System"),
    Builtin { id: "brew", name: "Search Homebrew", icon: "package", kind: "url", cmd: "https://formulae.brew.sh/formula/{arg}", needs: "", description: "Look up a formula on formulae.brew.sh", keywords: "brew homebrew package", category: "Web", arg: Some("formula") },
    Builtin { id: "man", name: "Open a manual page", icon: "book", kind: "command", cmd: "open x-man-page://{arg}", needs: "open", description: "Read a man page in Terminal", keywords: "man manual help docs", category: "Tools", arg: Some("command") },
];

#[cfg(not(target_os = "macos"))]
const BUILTINS: &[Builtin] = &[
    b("terminal", "Open terminal", "terminal", "konsole", "konsole", "Open a new Konsole window", "console shell bash konsole cli", "Apps"),
    b("dolphin", "Open Dolphin", "folder", "dolphin", "dolphin", "Open the file manager in your home folder", "files file manager explorer", "Apps"),
    b("settings", "Open System Settings", "settings-2", "systemsettings", "systemsettings", "Plasma's System Settings", "preferences control panel configure kde", "System"),
    b("info", "Show system information", "info", "kinfocenter", "kinfocenter", "Hardware and software details (Info Center)", "about specs hardware cpu gpu kinfocenter", "System"),
    b("bluetooth", "Toggle Bluetooth", "bluetooth", "if bluetoothctl show | grep -q 'Powered: yes'; then bluetoothctl power off; else bluetoothctl power on; fi", "bluetoothctl", "Turn Bluetooth on or off", "bt wireless headphones on off", "System"),
    b("wifi", "Toggle Wi-Fi", "wifi", "if [ \"$(nmcli radio wifi)\" = enabled ]; then nmcli radio wifi off; else nmcli radio wifi on; fi", "nmcli", "Turn Wi-Fi on or off", "wireless network internet wlan on off", "System"),
    b("lock", "Lock screen", "lock", "loginctl lock-session", "loginctl", "Lock the session", "lock away screen", "Session"),
    b("suspend", "Sleep", "moon", "systemctl suspend", "systemctl", "Suspend to RAM", "suspend sleep standby", "Session"),
    b("screenshot", "Screenshot of an area", "scan", "spectacle -r", "spectacle", "Select a region to capture with Spectacle", "capture screen print region", "Tools"),
    b("screenshot-full", "Screenshot of the screen", "monitor", "spectacle -f", "spectacle", "Capture the whole screen with Spectacle", "capture screen print fullscreen", "Tools"),
    b("downloads", "Open Downloads", "download", "xdg-open \"$(xdg-user-dir DOWNLOAD 2>/dev/null || echo $HOME/Downloads)\"", "xdg-open", "Open your Downloads folder", "downloads folder", "Places"),
    b("updates", "Update system (pacman)", "refresh-cw", "konsole -e sh -c 'sudo pacman -Syu; echo; read -p \"Press Enter to close\" _'", "konsole", "Run a full system upgrade in Konsole", "upgrade pacman update syu", "System"),
    b("restart-plasma", "Restart Plasma shell", "rotate-ccw", "systemctl --user restart plasma-plasmashell", "systemctl", "Restart the panel and desktop if they misbehave", "plasmashell panel reload fix", "System"),
    Builtin { id: "aur", name: "Search the AUR", icon: "package", kind: "url", cmd: "https://aur.archlinux.org/packages?K={arg}", needs: "", description: "Look up a package on the Arch User Repository", keywords: "aur package yay paru", category: "Web", arg: Some("package") },
    Builtin { id: "wiki", name: "Search the Arch Wiki", icon: "book", kind: "url", cmd: "https://wiki.archlinux.org/index.php?search={arg}", needs: "", description: "Search wiki.archlinux.org", keywords: "wiki arch docs help", category: "Web", arg: Some("topic") },
    Builtin { id: "pkg", name: "Search Arch packages", icon: "package", kind: "url", cmd: "https://archlinux.org/packages/?q={arg}", needs: "", description: "Search the official repositories", keywords: "pacman package repo", category: "Web", arg: Some("package") },
    Builtin { id: "man", name: "Open a manual page", icon: "book", kind: "command", cmd: "konsole -e man {arg}", needs: "konsole", description: "Read a man page in Konsole", keywords: "man manual help docs", category: "Tools", arg: Some("command") },
];

fn favorites(db: &Db) -> Vec<String> {
    let conn = db.conn();
    let mut st = conn.prepare("SELECT id FROM action_favorites").unwrap();
    st.query_map([], |r| r.get(0)).map(|r| r.flatten().collect()).unwrap_or_default()
}

pub fn builtins(favs: &[String]) -> Vec<Action> {
    BUILTINS
        .iter()
        .map(|b| {
            let id = format!("builtin:{}", b.id);
            Action {
                favorite: favs.contains(&id),
                id,
                name: b.name.into(),
                kind: b.kind.into(),
                target: b.cmd.into(),
                icon: b.icon.into(),
                description: b.description.into(),
                keywords: b.keywords.into(),
                category: b.category.into(),
                arg: b.arg.map(String::from),
                builtin: true,
                source: "Built-in".into(),
                available: b.needs.is_empty() || which(b.needs),
            }
        })
        .collect()
}

pub fn custom(db: &Db, favs: &[String]) -> Vec<Action> {
    let conn = db.conn();
    let mut st = conn
        .prepare("SELECT id,name,kind,target,icon,description,keywords,arg FROM actions ORDER BY sort, name COLLATE NOCASE")
        .unwrap();
    st.query_map([], |r| {
        let id: String = r.get(0)?;
        let arg: String = r.get(7)?;
        Ok(Action {
            favorite: favs.contains(&id),
            id,
            name: r.get(1)?,
            kind: r.get(2)?,
            target: r.get(3)?,
            icon: r.get(4)?,
            description: r.get(5)?,
            keywords: r.get(6)?,
            category: "Yours".into(),
            arg: if arg.is_empty() { None } else { Some(arg) },
            builtin: false,
            source: String::new(),
            available: true,
        })
    })
    .map(|r| r.flatten().collect())
    .unwrap_or_default()
}

pub fn all(db: &Db) -> Vec<Action> {
    let favs = favorites(db);
    let mut v = builtins(&favs);
    v.extend(custom(db, &favs));
    v.extend(crate::extensions::actions(db, &favs));
    v
}

pub fn save(db: &Db, mut a: Action) -> Result<Action, String> {
    if a.name.trim().is_empty() || a.target.trim().is_empty() {
        return Err("Give the action a name and a target.".into());
    }
    if !["command", "url", "folder", "app"].contains(&a.kind.as_str()) {
        return Err("Unknown action type".into());
    }
    if a.id.is_empty() || a.id.starts_with("builtin:") || a.id.starts_with("ext:") {
        a.id = format!("custom:{}", uuid::Uuid::new_v4());
    }
    let arg = a.arg.clone().map(|s| s.trim().to_string()).unwrap_or_default();
    if !arg.is_empty() && !a.target.contains("{arg}") {
        return Err("This action takes an argument, so put {arg} in the target where it goes.".into());
    }
    db.conn()
        .execute(
            "INSERT INTO actions(id,name,kind,target,icon,description,keywords,arg) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, kind=excluded.kind, target=excluded.target, icon=excluded.icon,
             description=excluded.description, keywords=excluded.keywords, arg=excluded.arg",
            params![a.id, a.name.trim(), a.kind, a.target.trim(), a.icon, a.description.trim(), a.keywords.trim(), arg],
        )
        .map_err(|e| e.to_string())?;
    Ok(a)
}

pub fn delete(db: &Db, id: &str) -> Result<(), String> {
    let c = db.conn();
    c.execute("DELETE FROM actions WHERE id=?1", [id]).map_err(|e| e.to_string())?;
    c.execute("DELETE FROM action_favorites WHERE id=?1", [id]).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn set_favorite(db: &Db, id: &str, fav: bool) -> Result<(), String> {
    let c = db.conn();
    if fav {
        c.execute("INSERT OR IGNORE INTO action_favorites(id) VALUES(?1)", [id])
    } else {
        c.execute("DELETE FROM action_favorites WHERE id=?1", [id])
    }
    .map(|_| ())
    .map_err(|e| e.to_string())
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Put the argument into the target safely for the kind of action.
pub fn fill(a: &Action, arg: Option<&str>) -> Result<String, String> {
    if a.arg.is_none() {
        return Ok(a.target.clone());
    }
    let arg = arg.map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| format!("\"{}\" needs a {}.", a.name, a.arg.as_deref().unwrap_or("value")))?;
    let value = match a.kind.as_str() {
        "url" => url_encode(arg),
        "command" => shlex::try_quote(arg).map_err(|e| e.to_string())?.into_owned(),
        _ => arg.to_string(),
    };
    Ok(a.target.replace("{arg}", &value))
}

pub fn run_action(db: &Db, a: &Action, arg: Option<&str>) -> Result<(), String> {
    let target = fill(a, arg)?;
    match a.kind.as_str() {
        "command" => spawn_shell(&target),
        "url" | "folder" => open_target(&target),
        "app" => crate::apps::launch(db, &target),
        _ => Err("Unknown action type".into()),
    }
}

pub fn run(db: &Db, id: &str) -> Result<String, String> {
    run_with(db, id, None)
}

pub fn run_with(db: &Db, id: &str, arg: Option<&str>) -> Result<String, String> {
    let a = all(db).into_iter().find(|a| a.id == id).ok_or("That action no longer exists.")?;
    if !a.available {
        return Err(format!("\"{}\" needs a program that isn't installed.", a.name));
    }
    run_action(db, &a, arg)?;
    Ok(a.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(name: &str, kind: &str, target: &str) -> Action {
        Action { name: name.into(), kind: kind.into(), target: target.into(), available: true, ..Default::default() }
    }

    #[test]
    fn custom_actions_and_favorites() {
        let db = Db::open_in_memory().unwrap();
        let a = save(&db, action("Docs", "url", "https://wiki.archlinux.org")).unwrap();
        assert!(a.id.starts_with("custom:"));
        set_favorite(&db, &a.id, true).unwrap();
        set_favorite(&db, "builtin:lock", true).unwrap();
        let all = all(&db);
        assert!(all.iter().find(|x| x.id == a.id).unwrap().favorite);
        assert!(all.iter().find(|x| x.id == "builtin:lock").unwrap().favorite);
        delete(&db, &a.id).unwrap();
        assert!(!super::all(&db).iter().any(|x| x.id == a.id));
        assert!(save(&db, action("", "url", "x")).is_err());
    }

    #[test]
    fn arguments_are_escaped() {
        let mut a = action("Man", "command", "man {arg}");
        a.arg = Some("command".into());
        assert_eq!(fill(&a, Some("ls; rm -rf ~")).unwrap(), "man 'ls; rm -rf ~'");
        assert!(fill(&a, None).is_err());
        let mut u = action("AUR", "url", "https://aur.archlinux.org/packages?K={arg}");
        u.arg = Some("package".into());
        assert_eq!(fill(&u, Some("visual studio&x")).unwrap(), "https://aur.archlinux.org/packages?K=visual+studio%26x");
        let db = Db::open_in_memory().unwrap();
        let mut bad = action("X", "url", "https://x");
        bad.arg = Some("q".into());
        assert!(save(&db, bad).is_err());
    }
}
