//! Clipboard history. On Plasma, Klipper (part of plasmashell) already sees every
//! copy, even on Wayland, so we ask it over D-Bus. Without Klipper we read the
//! clipboard directly (Wayland data-control or X11).

use crate::db::{now, Db};
use crate::settings::Settings;
use rusqlite::params;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter};

#[derive(Serialize, Clone, Debug)]
pub struct Clip {
    pub id: i64,
    pub content: String,
    pub pinned: bool,
    pub created_at: i64,
    pub last_used: i64,
}

pub static PAUSED: AtomicBool = AtomicBool::new(false);
static OWNER: std::sync::Mutex<Option<arboard::Clipboard>> = std::sync::Mutex::new(None);

fn hash(s: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    format!("{:016x}:{}", h.finish(), s.len())
}

/// Very rough check for things that look like keys or tokens.
pub fn looks_secret(s: &str) -> bool {
    let t = s.trim();
    if t.contains(char::is_whitespace) || t.len() < 20 || t.len() > 200 {
        return false;
    }
    let prefixes = ["sk-", "sk_", "ghp_", "gho_", "github_pat_", "AIza", "xox", "glpat-", "AKIA", "eyJ"];
    if prefixes.iter().any(|p| t.starts_with(p)) {
        return true;
    }
    let classes = [t.chars().any(|c| c.is_ascii_lowercase()), t.chars().any(|c| c.is_ascii_uppercase()), t.chars().any(|c| c.is_ascii_digit())];
    classes.iter().all(|x| *x) && !t.contains('/') && !t.contains('.') && t.len() >= 32
}

pub fn add(db: &Db, content: &str, max_items: u32) -> rusqlite::Result<bool> {
    if content.trim().is_empty() || content.len() > 1_000_000 {
        return Ok(false);
    }
    let conn = db.conn();
    let h = hash(content);
    let t = now();
    let changed = conn.execute(
        "INSERT INTO clipboard(content,hash,created_at,last_used) VALUES(?1,?2,?3,?3)
         ON CONFLICT(hash) DO UPDATE SET last_used=excluded.last_used",
        params![content, h, t],
    )?;
    conn.execute(
        "DELETE FROM clipboard WHERE pinned=0 AND id NOT IN (SELECT id FROM clipboard WHERE pinned=0 ORDER BY last_used DESC, id DESC LIMIT ?1)",
        [max_items],
    )?;
    Ok(changed > 0)
}

pub fn list(db: &Db, query: &str, limit: i64) -> rusqlite::Result<Vec<Clip>> {
    let conn = db.conn();
    let mut st = conn.prepare(
        "SELECT id,content,pinned,created_at,last_used FROM clipboard WHERE ?1='' OR content LIKE '%' || ?1 || '%'
         ORDER BY pinned DESC, last_used DESC, id DESC LIMIT ?2",
    )?;
    let rows = st.query_map(params![query.trim(), limit], |r| {
        Ok(Clip { id: r.get(0)?, content: r.get(1)?, pinned: r.get::<_, i64>(2)? != 0, created_at: r.get(3)?, last_used: r.get(4)? })
    })?;
    rows.collect()
}

pub fn get(db: &Db, id: i64) -> rusqlite::Result<String> {
    db.conn().query_row("SELECT content FROM clipboard WHERE id=?1", [id], |r| r.get(0))
}

pub fn touch(db: &Db, id: i64) -> rusqlite::Result<()> {
    db.conn().execute("UPDATE clipboard SET last_used=?2 WHERE id=?1", params![id, now()])?;
    Ok(())
}

pub fn set_pinned(db: &Db, id: i64, pinned: bool) -> rusqlite::Result<()> {
    db.conn().execute("UPDATE clipboard SET pinned=?2 WHERE id=?1", params![id, pinned as i64])?;
    Ok(())
}

pub fn delete(db: &Db, id: i64) -> rusqlite::Result<()> {
    db.conn().execute("DELETE FROM clipboard WHERE id=?1", [id])?;
    Ok(())
}

pub fn clear(db: &Db, keep_pinned: bool) -> rusqlite::Result<()> {
    db.conn().execute(if keep_pinned { "DELETE FROM clipboard WHERE pinned=0" } else { "DELETE FROM clipboard" }, [])?;
    Ok(())
}

/// Copy text to the system clipboard.
pub async fn copy(text: &str) -> Result<(), String> {
    if crate::desktop::klipper_set(text).await.is_ok() {
        return Ok(());
    }
    let t = text.to_string();
    tokio::task::spawn_blocking(move || {
        // Keep one clipboard handle alive: on X11 and Wayland the copied text is
        // served by this process and disappears if the handle is dropped.
        let mut guard = OWNER.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
        }
        guard.as_mut().unwrap().set_text(t).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

pub fn start_watcher(app: AppHandle, db: Db, stop: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("nexus-clipboard".into())
        .spawn(move || {
            let mut last = String::new();
            let mut direct: Option<arboard::Clipboard> = None;
            let mut klipper_ok = true;
            let mut tick = 0u64;
            while !stop.load(Ordering::Relaxed) {
                let s = Settings::load(&db).clipboard;
                std::thread::sleep(std::time::Duration::from_millis(s.poll_ms));
                tick += 1;
                if !s.enabled || PAUSED.load(Ordering::Relaxed) {
                    continue;
                }
                // Retry Klipper now and then in case plasmashell restarted.
                if !klipper_ok && tick % 30 == 0 {
                    klipper_ok = true;
                }
                let mut current = None;
                if klipper_ok {
                    match tauri::async_runtime::block_on(crate::desktop::klipper_current()) {
                        Ok(t) => current = Some(t),
                        Err(_) => klipper_ok = false,
                    }
                }
                if current.is_none() {
                    if direct.is_none() {
                        direct = arboard::Clipboard::new().ok();
                    }
                    current = direct.as_mut().and_then(|c| c.get_text().ok());
                }
                let Some(text) = current else { continue };
                if text == last {
                    continue;
                }
                last = text.clone();
                if s.ignore_secrets && looks_secret(&text) {
                    continue;
                }
                if let Ok(true) = add(&db, &text, s.max_items) {
                    let _ = app.emit("clipboard-changed", ());
                }
            }
        })
        .expect("clipboard thread");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_dedupes_and_trims() {
        let db = Db::open_in_memory().unwrap();
        for i in 0..15 {
            add(&db, &format!("item {i}"), 10).unwrap();
        }
        add(&db, "item 14", 10).unwrap();
        assert_eq!(list(&db, "", 100).unwrap().len(), 10);
        let first = list(&db, "item 5", 100).unwrap();
        assert_eq!(first.len(), 1);
        set_pinned(&db, first[0].id, true).unwrap();
        for i in 20..40 {
            add(&db, &format!("item {i}"), 10).unwrap();
        }
        let all = list(&db, "", 100).unwrap();
        assert_eq!(all.len(), 11);
        assert!(all[0].pinned);
        clear(&db, true).unwrap();
        assert_eq!(list(&db, "", 100).unwrap().len(), 1);
    }

    #[test]
    fn secret_heuristic() {
        assert!(looks_secret("sk-ant-api03-abcdefghijklmnopqrstuvwxyz"));
        assert!(looks_secret("ghp_aBcDeFgHiJkLmNoPqRsTuVwXyZ0123456789"));
        assert!(!looks_secret("hello world this is text"));
        assert!(!looks_secret("https://example.com/some/long/path"));
    }
}
