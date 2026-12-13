//! SQLite storage. One connection behind a mutex is plenty for a desktop app;
//! WAL mode keeps reads fast while the clipboard watcher writes.

use rusqlite::Connection;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);

const MIGRATIONS: &[&str] = &[
    // 1: first schema
    r#"
    CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
    CREATE TABLE conversations (
        id TEXT PRIMARY KEY,
        title TEXT NOT NULL,
        provider TEXT NOT NULL,
        model TEXT NOT NULL,
        system_prompt TEXT NOT NULL DEFAULT '',
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    );
    CREATE TABLE messages (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
        role TEXT NOT NULL,
        content TEXT NOT NULL,
        provider TEXT NOT NULL DEFAULT '',
        model TEXT NOT NULL DEFAULT '',
        error INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL
    );
    CREATE INDEX messages_conv ON messages(conversation_id, id);
    CREATE TABLE clipboard (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        content TEXT NOT NULL,
        hash TEXT NOT NULL UNIQUE,
        pinned INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL,
        last_used INTEGER NOT NULL
    );
    CREATE TABLE actions (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        kind TEXT NOT NULL,
        target TEXT NOT NULL,
        icon TEXT NOT NULL DEFAULT '',
        favorite INTEGER NOT NULL DEFAULT 0,
        sort INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE action_favorites (id TEXT PRIMARY KEY);
    CREATE TABLE automations (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        enabled INTEGER NOT NULL DEFAULT 1,
        trigger TEXT NOT NULL,
        action TEXT NOT NULL,
        last_run INTEGER
    );
    CREATE TABLE automation_log (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        automation_id TEXT NOT NULL,
        name TEXT NOT NULL,
        at INTEGER NOT NULL,
        ok INTEGER NOT NULL,
        message TEXT NOT NULL
    );
    CREATE TABLE recent_apps (
        desktop_id TEXT PRIMARY KEY,
        last_used INTEGER NOT NULL,
        count INTEGER NOT NULL DEFAULT 1
    );
    "#,
    // 2: richer command registry and search ranking
    r#"
    ALTER TABLE actions ADD COLUMN description TEXT NOT NULL DEFAULT '';
    ALTER TABLE actions ADD COLUMN keywords TEXT NOT NULL DEFAULT '';
    ALTER TABLE actions ADD COLUMN arg TEXT NOT NULL DEFAULT '';
    CREATE TABLE search_usage (
        key TEXT PRIMARY KEY,
        count INTEGER NOT NULL DEFAULT 1,
        last_used INTEGER NOT NULL
    );
    "#,
    // 3: NEXUS Notch Shelf. Files are stored as references (path), never copied.
    r#"
    CREATE TABLE shelf (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        path TEXT NOT NULL DEFAULT '',
        text TEXT NOT NULL DEFAULT '',
        name TEXT NOT NULL,
        mime TEXT NOT NULL DEFAULT '',
        size INTEGER NOT NULL DEFAULT 0,
        is_dir INTEGER NOT NULL DEFAULT 0,
        sort INTEGER NOT NULL DEFAULT 0,
        added_at INTEGER NOT NULL
    );
    "#,
    // 4: AI tools. conversations.tools is the chat's tool list as JSON (NULL means
    // the defaults from Settings); messages.tools is the tool activity shown in a reply.
    r#"
    ALTER TABLE conversations ADD COLUMN tools TEXT;
    ALTER TABLE messages ADD COLUMN tools TEXT NOT NULL DEFAULT '';
    "#,
    // 5: NEXUS Drop transfer history (names and folders, never file contents).
    r#"
    CREATE TABLE drop_history (
        id TEXT PRIMARY KEY,
        direction TEXT NOT NULL,
        protocol TEXT NOT NULL,
        peer TEXT NOT NULL,
        peer_kind TEXT NOT NULL DEFAULT '',
        items TEXT NOT NULL DEFAULT '[]',
        count INTEGER NOT NULL DEFAULT 0,
        bytes INTEGER NOT NULL DEFAULT 0,
        status TEXT NOT NULL,
        error TEXT,
        location TEXT,
        message TEXT,
        started INTEGER NOT NULL,
        finished INTEGER NOT NULL
    );
    CREATE INDEX drop_history_finished ON drop_history(finished);
    "#,
];

pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("NEXUS_DATA_DIR") {
        return PathBuf::from(dir);
    }
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("nexus")
}

impl Db {
    pub fn open_default() -> rusqlite::Result<Db> {
        let dir = data_dir();
        let _ = std::fs::create_dir_all(&dir);
        Self::open(dir.join("nexus.db"))
    }

    pub fn open(path: PathBuf) -> rusqlite::Result<Db> {
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> rusqlite::Result<Db> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> rusqlite::Result<Db> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            conn.execute_batch(&format!("BEGIN; {sql}; COMMIT;"))?;
            conn.pragma_update(None, "user_version", (i + 1) as i64)?;
        }
        Ok(Db(Arc::new(Mutex::new(conn))))
    }

    pub fn conn(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_fresh_db() {
        let db = Db::open_in_memory().unwrap();
        let v: i64 = db
            .conn()
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v as usize, MIGRATIONS.len());
    }
}
