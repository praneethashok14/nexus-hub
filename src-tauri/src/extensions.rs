//! Extensions are folders with a manifest.json. They can add commands (shown in
//! Quick Actions and the Command Palette), AI prompt templates and Home widgets
//! that show a command's output. They are declarative: NEXUS never loads code
//! from them, it only runs the commands they list, which you can read first.

use crate::actions::Action;
use crate::db::{data_dir, Db};
use crate::settings::Settings;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub commands: Vec<ExtCommand>,
    pub prompts: Vec<ExtPrompt>,
    pub widgets: Vec<ExtWidget>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct ExtCommand {
    pub id: String,
    pub name: String,
    pub kind: String, // command | url | folder
    pub target: String,
    pub icon: String,
    pub description: String,
    pub keywords: String,
    pub arg: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct ExtPrompt {
    pub id: String,
    pub name: String,
    pub prompt: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct ExtWidget {
    pub id: String,
    pub name: String,
    pub command: String,
    pub interval_secs: u64,
}

#[derive(Serialize, Clone, Debug)]
pub struct Extension {
    pub manifest: Manifest,
    pub path: String,
    pub enabled: bool,
    pub bundled: bool,
    pub error: Option<String>,
}

pub fn user_dir() -> PathBuf {
    data_dir().join("extensions")
}

pub fn system_dirs() -> Vec<PathBuf> {
    let mut v = vec![];
    if let Ok(d) = std::env::var("NEXUS_SYSTEM_EXTENSIONS") {
        v.push(PathBuf::from(d));
    }
    v.push(PathBuf::from("/usr/share/nexus/extensions"));
    if cfg!(debug_assertions) {
        v.push(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../extensions")));
    }
    v
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

pub fn read_manifest(dir: &Path) -> Result<Manifest, String> {
    let text = std::fs::read_to_string(dir.join("manifest.json")).map_err(|e| format!("No manifest.json: {e}"))?;
    let m: Manifest = serde_json::from_str(&text).map_err(|e| format!("manifest.json is not valid: {e}"))?;
    if !valid_id(&m.id) {
        return Err("manifest.json needs an \"id\" made of letters, numbers, - _ or .".into());
    }
    if m.name.trim().is_empty() {
        return Err("manifest.json needs a \"name\"".into());
    }
    for c in &m.commands {
        if !valid_id(&c.id) || c.target.trim().is_empty() || !["command", "url", "folder"].contains(&c.kind.as_str()) {
            return Err(format!("Command \"{}\" needs an id, a kind (command, url or folder) and a target", c.name));
        }
    }
    Ok(m)
}

fn scan_dir(dir: &Path, bundled: bool, disabled: &[String], out: &mut Vec<Extension>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut paths: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    paths.sort();
    for p in paths {
        let path = p.to_string_lossy().to_string();
        match read_manifest(&p) {
            Ok(m) => {
                if out.iter().any(|e| e.manifest.id == m.id) {
                    continue; // the user's copy wins over a bundled one
                }
                let enabled = !disabled.contains(&m.id);
                out.push(Extension { manifest: m, path, enabled, bundled, error: None })
            }
            Err(e) => out.push(Extension {
                manifest: Manifest { id: p.file_name().unwrap().to_string_lossy().to_string(), name: p.file_name().unwrap().to_string_lossy().to_string(), ..Default::default() },
                path,
                enabled: false,
                bundled,
                error: Some(e),
            }),
        }
    }
}

pub fn list_with(disabled: &[String]) -> Vec<Extension> {
    let mut out = vec![];
    scan_dir(&user_dir(), false, disabled, &mut out);
    for d in system_dirs() {
        scan_dir(&d, true, disabled, &mut out);
    }
    out
}

pub fn list(db: &Db) -> Vec<Extension> {
    list_with(&Settings::load(db).disabled_extensions)
}

pub fn enabled(db: &Db) -> Vec<Manifest> {
    list(db).into_iter().filter(|e| e.enabled && e.error.is_none()).map(|e| e.manifest).collect()
}

pub fn actions(db: &Db, favs: &[String]) -> Vec<Action> {
    let mut out = vec![];
    for m in enabled(db) {
        for c in &m.commands {
            let id = format!("ext:{}/{}", m.id, c.id);
            out.push(Action {
                favorite: favs.contains(&id),
                id,
                name: c.name.clone(),
                kind: c.kind.clone(),
                target: c.target.clone(),
                icon: if c.icon.is_empty() { "puzzle".into() } else { c.icon.clone() },
                description: c.description.clone(),
                keywords: c.keywords.clone(),
                category: "Extensions".into(),
                arg: c.arg.clone().filter(|a| !a.is_empty()),
                builtin: false,
                source: m.name.clone(),
                available: true,
            });
        }
    }
    out
}

fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let ft = e.file_type()?;
        let to = dst.join(e.file_name());
        if ft.is_dir() {
            copy_dir(&e.path(), &to)?;
        } else if ft.is_file() {
            std::fs::copy(e.path(), to)?;
        }
    }
    Ok(())
}

pub fn install(from: &Path) -> Result<Manifest, String> {
    let m = read_manifest(from)?;
    let dst = user_dir().join(&m.id);
    if dst.exists() {
        return Err(format!("An extension with id \"{}\" is already installed. Remove it first.", m.id));
    }
    copy_dir(from, &dst).map_err(|e| e.to_string())?;
    Ok(m)
}

pub fn remove(id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err("Bad extension id".into());
    }
    let dir = user_dir().join(id);
    if !dir.join("manifest.json").exists() {
        return Err("Only extensions you installed can be removed; bundled ones can be turned off.".into());
    }
    std::fs::remove_dir_all(dir).map_err(|e| e.to_string())
}

pub async fn run_widget(db: &Db, ext_id: &str, widget_id: &str) -> Result<String, String> {
    let m = enabled(db).into_iter().find(|m| m.id == ext_id).ok_or("Extension is off or missing")?;
    let w = m.widgets.iter().find(|w| w.id == widget_id).ok_or("Widget not found")?;
    let (ok, out) = crate::desktop::run_shell(&w.command, 10).await;
    if ok {
        Ok(out)
    } else {
        Err(if out.is_empty() { "Command failed".into() } else { out })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_reads() {
        let d = std::env::temp_dir().join(format!("nexus-ext-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("manifest.json"), r#"{"id":"demo","name":"Demo","commands":[{"id":"a","name":"A","kind":"url","target":"https://x"}]}"#).unwrap();
        let m = read_manifest(&d).unwrap();
        assert_eq!(m.commands.len(), 1);
        std::fs::write(d.join("manifest.json"), r#"{"id":"../evil","name":"x"}"#).unwrap();
        assert!(read_manifest(&d).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn bundled_examples_are_valid() {
        let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../extensions"));
        let list = {
            let mut out = vec![];
            scan_dir(&dir, true, &[], &mut out);
            out
        };
        assert!(!list.is_empty());
        for e in list {
            assert!(e.error.is_none(), "{}: {:?}", e.path, e.error);
        }
    }
}
