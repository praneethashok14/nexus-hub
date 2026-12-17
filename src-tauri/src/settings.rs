//! Typed app settings, stored as one JSON document in the `settings` table.
//! Every field has a default, so older files keep loading after new fields appear.

use crate::db::Db;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub theme: String,        // "system" | "light" | "dark"
    pub accent: String,       // "system" or "#rrggbb"
    pub density: String,      // "comfortable" | "compact"
    pub sidebar: Sidebar,
    pub home: Home,
    pub ai: Ai,
    pub clipboard: ClipboardSettings,
    pub startup: Startup,
    pub search: SearchSettings,
    pub notch: NotchSettings,
    pub drop: DropSettings,
    pub vd: VdSettings,
    pub disabled_extensions: Vec<String>,
}

/// NEXUS Virtual Desktop. The `nexus-vd-host` service gets these with `configure`.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct VdSettings {
    /// Off by default: turning it on starts the service and opens the port on the network.
    pub enabled: bool,
    pub port: u16,
    /// Name devices see; empty = this computer's host name.
    pub name: String,
    /// Announce over mDNS (`_nexus-vd._tcp`, `<host>-nexus.local`).
    pub mdns: bool,
    /// Bring up the Dashboard when a device asks to pair or to view the screen (a
    /// notification is always shown).
    pub show_on_request: bool,
    /// Streaming defaults: preset, encoder preference, adaptive quality.
    pub stream: nexus_vd::proto::StreamConfig,
}

impl Default for VdSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: nexus_vd::proto::DEFAULT_PORT,
            name: String::new(),
            mdns: true,
            show_on_request: true,
            stream: nexus_vd::proto::StreamConfig::default(),
        }
    }
}

/// NEXUS Drop: AirDrop + LocalSend file sharing.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct DropSettings {
    pub enabled: bool,
    /// Accept requests from other devices (always asked, never automatic).
    pub receive: bool,
    /// Name other devices see; empty = this computer's host name.
    pub device_name: String,
    /// Where received files go; empty = ~/Downloads.
    pub receive_dir: String,
    /// Bring up the Dashboard when a request arrives (a notification is always shown).
    pub show_on_request: bool,
    pub localsend: LocalSendSettings,
    pub airdrop: AirDropSettings,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct LocalSendSettings {
    pub enabled: bool,
    pub port: u16,
    /// Encrypted (HTTPS, the LocalSend default). Off = plain HTTP like LocalSend's "encryption off".
    pub https: bool,
    /// Senders must enter this PIN (empty = no PIN).
    pub pin: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct AirDropSettings {
    /// Off by default: needs OWL + OpenDrop and a suitable Wi-Fi card.
    pub enabled: bool,
    /// AWDL interface created by OWL.
    pub interface: String,
    /// Python with OpenDrop; empty = found from the `opendrop` command.
    pub python: String,
}

impl Default for DropSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            receive: true,
            device_name: String::new(),
            receive_dir: String::new(),
            show_on_request: true,
            localsend: LocalSendSettings::default(),
            airdrop: AirDropSettings::default(),
        }
    }
}

impl Default for LocalSendSettings {
    fn default() -> Self {
        Self { enabled: true, port: 53317, https: true, pin: String::new() }
    }
}

impl Default for AirDropSettings {
    fn default() -> Self {
        Self { enabled: false, interface: "awdl0".into(), python: String::new() }
    }
}

/// NEXUS Notch: the Dynamic Island-style bar at the top of the screen.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct NotchSettings {
    pub enabled: bool,
    /// "island": a floating pill below the top edge (the original look).
    /// "notch": attached to the top edge like a laptop's camera notch, always centred.
    pub style: String,
    /// Notch style only: width and height of the collapsed notch in logical pixels,
    /// 0 = follow the Size setting. Not shown in Settings.
    pub notch_width: u32,
    pub notch_height: u32,
    /// "center" | "left" | "right"
    pub position: String,
    /// Monitor connector/model name, or "" to let KWin pick (the active screen).
    pub monitor: String,
    /// Gap from the top edge, in pixels.
    pub margin_top: i32,
    /// Keep clear of a top panel (true) or sit over it (false).
    pub respect_panels: bool,
    /// Stay visible above full-screen windows.
    pub over_fullscreen: bool,
    /// "hover" (expand when the pointer rests on it) | "click"
    pub expand_on: String,
    /// Seconds after the pointer leaves before it shrinks back.
    pub collapse_delay_secs: f32,
    pub features: NotchFeatures,
    /// "smooth" | "reduced" | "off"
    pub animations: String,
    /// 0.5 (fast) … 2.0 (slow)
    pub animation_speed: f32,
    /// "nexus" (follow NEXUS theme) | "light" | "dark"
    pub theme: String,
    /// "compact" | "regular" | "large"
    pub size: String,
    /// Glass strength 0..100 (0 = solid).
    pub translucency: u8,
    pub accent_glow: bool,
    /// "system" | "12h" | "24h"
    pub clock_format: String,
    pub show_seconds: bool,
    pub show_date: bool,
    pub show_battery: bool,
    pub show_battery_percent: bool,
    pub notification_secs: u32,
    pub critical_only_when_dnd: bool,
    pub media_events: bool,
    /// Show Claude Code's permission prompts and questions (once it's connected).
    pub claude: bool,
    pub shelf: ShelfSettings,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct NotchFeatures {
    pub media: bool,
    pub notifications: bool,
    pub clipboard: bool,
    pub ai: bool,
    pub system: bool,
    pub shortcuts: bool,
    pub shelf: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct ShelfSettings {
    /// Open the Shelf when something is dragged onto the Notch.
    pub expand_on_drag: bool,
    /// Take an item off the Shelf after it was dropped somewhere else.
    pub remove_after_drop: bool,
    /// Show the item count on the collapsed Notch.
    pub show_count: bool,
    pub max_items: u32,
}

impl Default for NotchFeatures {
    fn default() -> Self {
        Self { media: true, notifications: true, clipboard: true, ai: true, system: true, shortcuts: true, shelf: true }
    }
}

impl Default for ShelfSettings {
    fn default() -> Self {
        Self { expand_on_drag: true, remove_after_drop: true, show_count: true, max_items: 50 }
    }
}

impl NotchSettings {
    /// Attached to the top edge (Notch style) rather than floating (Island style).
    pub fn attached(&self) -> bool {
        self.style == "notch"
    }

    /// Where the window goes: the Notch style is always centred.
    pub fn placement(&self) -> &str {
        if self.attached() { "center" } else { self.position.as_str() }
    }

    /// Gap from the top edge: none for the Notch style.
    pub fn top_gap(&self) -> i32 {
        if self.attached() { 0 } else { self.margin_top }
    }
}

impl Default for NotchSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            style: "island".into(),
            notch_width: 0,
            notch_height: 0,
            position: "center".into(),
            monitor: String::new(),
            margin_top: 6,
            respect_panels: true,
            over_fullscreen: false,
            expand_on: "hover".into(),
            collapse_delay_secs: 0.8,
            features: NotchFeatures::default(),
            animations: "smooth".into(),
            animation_speed: 1.0,
            theme: "dark".into(),
            size: "regular".into(),
            translucency: 70,
            accent_glow: true,
            clock_format: "system".into(),
            show_seconds: false,
            show_date: false,
            show_battery: true,
            show_battery_percent: true,
            notification_secs: 6,
            critical_only_when_dnd: true,
            media_events: true,
            claude: true,
            shelf: ShelfSettings::default(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct SearchSettings {
    /// duckduckgo | google | bing | brave | startpage | kagi | custom
    pub engine: String,
    pub custom_url: String,
    pub files: bool,
    pub settings_pages: bool,
}

impl Default for SearchSettings {
    fn default() -> Self {
        Self { engine: "google".into(), custom_url: String::new(), files: true, settings_pages: true }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Sidebar {
    pub collapsed: bool,
    pub items: Vec<SidebarItem>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SidebarItem {
    pub id: String,
    pub visible: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Home {
    pub widgets: Vec<Widget>,
    pub shortcuts: Vec<Shortcut>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Widget {
    pub id: String,
    pub kind: String,
    pub size: String, // "s" | "m" | "l"
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Shortcut {
    pub name: String,
    pub target: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Ai {
    pub default_provider: String,
    pub providers: BTreeMap<String, ProviderConfig>,
    pub max_tokens: u32,
    pub tools: AiTools,
}

/// Tools the AI may use (like the Ollama app's web search, or Alpaca's tools).
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct AiTools {
    /// Tools switched on for new chats. Each chat can change its own set.
    pub enabled: Vec<String>,
    /// "duckduckgo" (no account) | "searxng" (your instance) | "ollama" (ollama.com web search, needs a key)
    pub search_engine: String,
    pub searxng_url: String,
    /// Tool rounds per answer before the model must reply.
    pub max_rounds: u32,
    /// Let "Read web page" open addresses on this computer or the local network.
    pub allow_local_urls: bool,
}

impl Default for AiTools {
    fn default() -> Self {
        Self {
            enabled: ["web_search", "web_fetch", "current_datetime", "system_info", "media"].iter().map(|s| s.to_string()).collect(),
            search_engine: "duckduckgo".into(),
            searxng_url: String::new(),
            max_rounds: 6,
            allow_local_urls: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct ProviderConfig {
    pub enabled: bool,
    pub endpoint: String,
    pub model: String,
    pub timeout_secs: u64,
    pub temperature: Option<f32>,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self { enabled: false, endpoint: String::new(), model: String::new(), timeout_secs: 120, temperature: None }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct ClipboardSettings {
    pub enabled: bool,
    pub max_items: u32,
    pub poll_ms: u64,
    pub ignore_secrets: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Startup {
    pub autostart: bool,
    pub start_hidden: bool,
    pub close_to_tray: bool,
}

pub const SECTIONS: &[&str] = &[
    "home", "chat", "palette", "monitor", "actions", "clipboard", "drop", "vd", "automation", "extensions", "settings",
];

pub fn default_widgets() -> Vec<Widget> {
    [
        ("greeting", "l"),
        ("cpu", "s"),
        ("memory", "s"),
        ("gpu", "s"),
        ("battery", "s"),
        ("storage", "m"),
        ("network", "m"),
        ("favorites", "m"),
        ("recent_chats", "m"),
        ("recent_apps", "m"),
        ("shortcuts", "m"),
    ]
    .iter()
    .map(|(k, s)| Widget { id: k.to_string(), kind: k.to_string(), size: s.to_string() })
    .collect()
}

impl Default for Sidebar {
    fn default() -> Self {
        Self {
            collapsed: false,
            items: SECTIONS.iter().map(|s| SidebarItem { id: s.to_string(), visible: true }).collect(),
        }
    }
}

impl Default for Home {
    fn default() -> Self {
        Self { widgets: default_widgets(), shortcuts: vec![] }
    }
}

impl Default for Ai {
    fn default() -> Self {
        let mut providers = BTreeMap::new();
        for p in crate::ai::providers::ALL {
            providers.insert(p.id().to_string(), p.default_config());
        }
        Self { default_provider: "ollama_local".into(), providers, max_tokens: 4096, tools: AiTools::default() }
    }
}

impl Default for ClipboardSettings {
    fn default() -> Self {
        Self { enabled: true, max_items: 200, poll_ms: 1000, ignore_secrets: true }
    }
}

impl Default for Startup {
    fn default() -> Self {
        Self { autostart: false, start_hidden: false, close_to_tray: true }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            accent: "system".into(),
            density: "comfortable".into(),
            sidebar: Sidebar::default(),
            home: Home::default(),
            ai: Ai::default(),
            clipboard: ClipboardSettings::default(),
            startup: Startup::default(),
            search: SearchSettings::default(),
            notch: NotchSettings::default(),
            drop: DropSettings::default(),
            vd: VdSettings::default(),
            disabled_extensions: vec![],
        }
    }
}

impl Settings {
    /// Fill in anything an older or hand-edited file is missing.
    fn normalize(mut self) -> Self {
        for (k, s) in SECTIONS.iter().enumerate() {
            if !self.sidebar.items.iter().any(|i| i.id == *s) {
                // A new section (e.g. Drop) goes after the one it follows by default, or
                // before Settings, never after it.
                let after = k.checked_sub(1).and_then(|p| self.sidebar.items.iter().position(|i| i.id == SECTIONS[p])).map(|i| i + 1);
                let at = after.or_else(|| self.sidebar.items.iter().position(|i| i.id == "settings")).unwrap_or(self.sidebar.items.len());
                self.sidebar.items.insert(at, SidebarItem { id: s.to_string(), visible: true });
            }
        }
        self.sidebar.items.retain(|i| SECTIONS.contains(&i.id.as_str()));
        // Settings must always stay reachable.
        for i in self.sidebar.items.iter_mut() {
            if i.id == "settings" {
                i.visible = true;
            }
        }
        for p in crate::ai::providers::ALL {
            self.ai.providers.entry(p.id().to_string()).or_insert_with(|| p.default_config());
        }
        if !self.ai.providers.contains_key(&self.ai.default_provider) {
            self.ai.default_provider = "ollama_local".into();
        }
        self.clipboard.max_items = self.clipboard.max_items.clamp(10, 5000);
        self.clipboard.poll_ms = self.clipboard.poll_ms.clamp(250, 10_000);
        self.ai.tools.enabled.retain(|t| crate::ai::tools::ALL.contains(&t.as_str()));
        self.ai.tools.enabled.dedup();
        if !["duckduckgo", "searxng", "ollama"].contains(&self.ai.tools.search_engine.as_str()) {
            self.ai.tools.search_engine = "duckduckgo".into();
        }
        self.ai.tools.max_rounds = self.ai.tools.max_rounds.clamp(1, 20);
        let n = &mut self.notch;
        if !["island", "notch"].contains(&n.style.as_str()) {
            n.style = "island".into();
        }
        if n.notch_width != 0 {
            n.notch_width = n.notch_width.clamp(160, 600);
        }
        if n.notch_height != 0 {
            n.notch_height = n.notch_height.clamp(24, 60);
        }
        if !["center", "left", "right"].contains(&n.position.as_str()) {
            n.position = "center".into();
        }
        if !["hover", "click"].contains(&n.expand_on.as_str()) {
            n.expand_on = "hover".into();
        }
        if !["smooth", "reduced", "off"].contains(&n.animations.as_str()) {
            n.animations = "smooth".into();
        }
        if !["nexus", "light", "dark"].contains(&n.theme.as_str()) {
            n.theme = "dark".into();
        }
        if !["compact", "regular", "large"].contains(&n.size.as_str()) {
            n.size = "regular".into();
        }
        if !["system", "12h", "24h"].contains(&n.clock_format.as_str()) {
            n.clock_format = "system".into();
        }
        n.margin_top = n.margin_top.clamp(0, 200);
        n.collapse_delay_secs = n.collapse_delay_secs.clamp(0.0, 10.0);
        n.animation_speed = n.animation_speed.clamp(0.5, 2.0);
        n.translucency = n.translucency.min(100);
        n.notification_secs = n.notification_secs.clamp(2, 60);
        n.shelf.max_items = n.shelf.max_items.clamp(1, 500);
        let d = &mut self.drop;
        if d.localsend.port < 1024 {
            d.localsend.port = 53317;
        }
        d.localsend.pin = d.localsend.pin.trim().chars().filter(|c| c.is_ascii_alphanumeric()).take(32).collect();
        d.device_name = d.device_name.trim().chars().filter(|c| !c.is_control()).take(64).collect();
        if d.airdrop.interface.trim().is_empty() || d.airdrop.interface.contains('/') {
            d.airdrop.interface = "awdl0".into();
        }
        let v = &mut self.vd;
        if v.port < 1024 || v.port == self.drop.localsend.port {
            v.port = nexus_vd::proto::DEFAULT_PORT;
        }
        v.name = v.name.trim().chars().filter(|c| !c.is_control()).take(60).collect();
        self
    }

    pub fn load(db: &Db) -> Settings {
        let raw: Option<String> = db
            .conn()
            .query_row("SELECT value FROM settings WHERE key='app'", [], |r| r.get(0))
            .ok();
        raw.and_then(|s| serde_json::from_str::<Settings>(&s).ok())
            .unwrap_or_default()
            .normalize()
    }

    pub fn save(self, db: &Db) -> Result<Settings, String> {
        let s = self.normalize();
        let json = serde_json::to_string(&s).map_err(|e| e.to_string())?;
        db.conn()
            .execute(
                "INSERT INTO settings(key,value) VALUES('app',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [json],
            )
            .map_err(|e| e.to_string())?;
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_fill_missing() {
        let db = Db::open_in_memory().unwrap();
        let mut s = Settings::load(&db);
        assert_eq!(s.sidebar.items.len(), SECTIONS.len());
        s.theme = "dark".into();
        s.sidebar.items.retain(|i| i.id != "clipboard");
        s.sidebar.items.iter_mut().for_each(|i| i.visible = false);
        s.save(&db).unwrap();
        let s = Settings::load(&db);
        assert_eq!(s.theme, "dark");
        assert!(s.sidebar.items.iter().any(|i| i.id == "clipboard"));
        assert!(s.sidebar.items.iter().find(|i| i.id == "settings").unwrap().visible);
    }

    #[test]
    fn new_section_lands_in_its_place() {
        let db = Db::open_in_memory().unwrap();
        let mut s = Settings::load(&db);
        s.sidebar.items.retain(|i| i.id != "drop" && i.id != "vd");
        s.vd.port = 53317; // clashes with LocalSend
        let s = s.save(&db).unwrap();
        let ids: Vec<&str> = s.sidebar.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, SECTIONS.to_vec());
        assert!(s.drop.enabled && s.drop.receive && !s.drop.airdrop.enabled);
        assert_eq!(s.drop.localsend.port, 53317);
        assert!(!s.vd.enabled && s.vd.mdns);
        assert_eq!(s.vd.port, 53318);
    }

    #[test]
    fn old_json_still_loads() {
        let db = Db::open_in_memory().unwrap();
        db.conn().execute("INSERT INTO settings VALUES('app','{\"theme\":\"light\"}')", []).unwrap();
        let s = Settings::load(&db);
        assert_eq!(s.theme, "light");
        assert_eq!(s.ai.providers.len(), crate::ai::providers::ALL.len());
        // Settings from 0.1.x have no "notch" key: it gets the defaults.
        assert!(s.notch.enabled);
        assert_eq!(s.notch.position, "center");
        assert!(s.notch.features.shelf && s.notch.claude);
        // ...and from before 1.6 no "style": the floating island.
        assert_eq!(s.notch.style, "island");
    }

    #[test]
    fn notch_values_are_checked() {
        let db = Db::open_in_memory().unwrap();
        let mut s = Settings::load(&db);
        s.notch.position = "middle".into();
        s.notch.margin_top = -5;
        s.notch.shelf.max_items = 0;
        s.notch.clock_format = "36h".into();
        s.notch.style = "dynamic".into();
        s.notch.notch_width = 5000;
        let s = s.save(&db).unwrap();
        assert_eq!(s.notch.style, "island");
        assert_eq!(s.notch.notch_width, 600);
        assert_eq!(s.notch.notch_height, 0);
        assert_eq!(s.notch.position, "center");
        assert_eq!(s.notch.margin_top, 0);
        assert_eq!(s.notch.shelf.max_items, 1);
        assert_eq!(s.notch.clock_format, "system");
    }

    #[test]
    fn notch_style_is_attached_and_centred() {
        let mut n = NotchSettings { position: "left".into(), margin_top: 12, ..Default::default() };
        assert_eq!((n.placement(), n.top_gap()), ("left", 12));
        n.style = "notch".into();
        assert!(n.attached());
        assert_eq!((n.placement(), n.top_gap()), ("center", 0));
    }
}
