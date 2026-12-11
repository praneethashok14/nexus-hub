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
    pub disabled_extensions: Vec<String>,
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
    "home", "chat", "palette", "monitor", "actions", "clipboard", "automation", "extensions", "settings",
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
        Self { default_provider: "ollama_local".into(), providers, max_tokens: 4096 }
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
            disabled_extensions: vec![],
        }
    }
}

impl Settings {
    /// Fill in anything an older or hand-edited file is missing.
    fn normalize(mut self) -> Self {
        for s in SECTIONS {
            if !self.sidebar.items.iter().any(|i| i.id == *s) {
                self.sidebar.items.push(SidebarItem { id: s.to_string(), visible: true });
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
    fn old_json_still_loads() {
        let db = Db::open_in_memory().unwrap();
        db.conn().execute("INSERT INTO settings VALUES('app','{\"theme\":\"light\"}')", []).unwrap();
        let s = Settings::load(&db);
        assert_eq!(s.theme, "light");
        assert_eq!(s.ai.providers.len(), crate::ai::providers::ALL.len());
    }
}
