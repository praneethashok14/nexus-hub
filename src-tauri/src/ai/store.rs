//! Conversations and messages in SQLite.

use crate::db::{now, Db};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;

#[derive(Serialize, Clone, Debug)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub provider: String,
    pub model: String,
    pub system_prompt: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Serialize, Clone, Debug)]
pub struct Message {
    pub id: i64,
    pub role: String,
    pub content: String,
    pub provider: String,
    pub model: String,
    pub error: bool,
    pub created_at: i64,
}

fn row_conv(r: &rusqlite::Row) -> rusqlite::Result<Conversation> {
    Ok(Conversation {
        id: r.get(0)?,
        title: r.get(1)?,
        provider: r.get(2)?,
        model: r.get(3)?,
        system_prompt: r.get(4)?,
        created_at: r.get(5)?,
        updated_at: r.get(6)?,
    })
}

const CONV_COLS: &str = "id,title,provider,model,system_prompt,created_at,updated_at";

pub fn list(db: &Db, query: &str, limit: i64) -> rusqlite::Result<Vec<Conversation>> {
    let conn = db.conn();
    let like = format!("%{}%", query.trim());
    let mut st = conn.prepare(&format!(
        "SELECT {CONV_COLS} FROM conversations c WHERE ?1='%%' OR title LIKE ?1
         OR EXISTS(SELECT 1 FROM messages m WHERE m.conversation_id=c.id AND m.content LIKE ?1)
         ORDER BY updated_at DESC LIMIT ?2"
    ))?;
    let rows = st.query_map(params![like, limit], row_conv)?;
    rows.collect()
}

pub fn get(db: &Db, id: &str) -> rusqlite::Result<Option<Conversation>> {
    db.conn()
        .query_row(&format!("SELECT {CONV_COLS} FROM conversations WHERE id=?1"), [id], row_conv)
        .optional()
}

pub fn create(db: &Db, provider: &str, model: &str, system_prompt: &str) -> rusqlite::Result<Conversation> {
    let c = Conversation {
        id: uuid::Uuid::new_v4().to_string(),
        title: "New chat".into(),
        provider: provider.into(),
        model: model.into(),
        system_prompt: system_prompt.into(),
        created_at: now(),
        updated_at: now(),
    };
    db.conn().execute(
        &format!("INSERT INTO conversations({CONV_COLS}) VALUES(?1,?2,?3,?4,?5,?6,?7)"),
        params![c.id, c.title, c.provider, c.model, c.system_prompt, c.created_at, c.updated_at],
    )?;
    Ok(c)
}

pub fn update(db: &Db, id: &str, title: &str, provider: &str, model: &str, system_prompt: &str) -> rusqlite::Result<()> {
    db.conn().execute(
        "UPDATE conversations SET title=?2, provider=?3, model=?4, system_prompt=?5 WHERE id=?1",
        params![id, title, provider, model, system_prompt],
    )?;
    Ok(())
}

pub fn delete(db: &Db, id: &str) -> rusqlite::Result<()> {
    db.conn().execute("DELETE FROM conversations WHERE id=?1", [id])?;
    Ok(())
}

pub fn messages(db: &Db, id: &str) -> rusqlite::Result<Vec<Message>> {
    let conn = db.conn();
    let mut st = conn.prepare(
        "SELECT id,role,content,provider,model,error,created_at FROM messages WHERE conversation_id=?1 ORDER BY id",
    )?;
    let rows = st.query_map([id], |r| {
        Ok(Message {
            id: r.get(0)?,
            role: r.get(1)?,
            content: r.get(2)?,
            provider: r.get(3)?,
            model: r.get(4)?,
            error: r.get::<_, i64>(5)? != 0,
            created_at: r.get(6)?,
        })
    })?;
    rows.collect()
}

pub fn add_message(db: &Db, conv: &str, role: &str, content: &str, provider: &str, model: &str, error: bool) -> rusqlite::Result<i64> {
    let conn = db.conn();
    conn.execute(
        "INSERT INTO messages(conversation_id,role,content,provider,model,error,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![conv, role, content, provider, model, error as i64, now()],
    )?;
    let id = conn.last_insert_rowid();
    conn.execute("UPDATE conversations SET updated_at=?2 WHERE id=?1", params![conv, now()])?;
    Ok(id)
}

/// Delete a message and everything after it (used by edit and regenerate).
pub fn truncate_from(db: &Db, conv: &str, message_id: i64) -> rusqlite::Result<()> {
    db.conn().execute("DELETE FROM messages WHERE conversation_id=?1 AND id>=?2", params![conv, message_id])?;
    Ok(())
}

/// Give a chat a title from its first message, the first time.
pub fn auto_title(db: &Db, conv: &str, first_user_text: &str) -> rusqlite::Result<()> {
    let mut t: String = first_user_text.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() > 60 {
        t = t.chars().take(57).collect::<String>() + "…";
    }
    if t.is_empty() {
        return Ok(());
    }
    db.conn().execute("UPDATE conversations SET title=?2 WHERE id=?1 AND title='New chat'", params![conv, t])?;
    Ok(())
}

pub fn export_markdown(db: &Db, id: &str) -> rusqlite::Result<String> {
    let c = get(db, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let mut out = format!("# {}\n\n_{} · {}_\n\n", c.title, c.provider, c.model);
    if !c.system_prompt.is_empty() {
        out += &format!("> System: {}\n\n", c.system_prompt.replace('\n', "\n> "));
    }
    for m in messages(db, id)? {
        let who = if m.role == "user" { "You" } else { "Assistant" };
        out += &format!("## {who}\n\n{}\n\n", m.content);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversation_lifecycle() {
        let db = Db::open_in_memory().unwrap();
        let c = create(&db, "ollama_local", "llama3", "").unwrap();
        let m1 = add_message(&db, &c.id, "user", "Plan a trip to Ghent next weekend please", "", "", false).unwrap();
        add_message(&db, &c.id, "assistant", "Sure", "ollama_local", "llama3", false).unwrap();
        auto_title(&db, &c.id, "Plan a trip to Ghent next weekend please").unwrap();
        assert_eq!(get(&db, &c.id).unwrap().unwrap().title, "Plan a trip to Ghent next weekend please");
        assert_eq!(list(&db, "Sure", 10).unwrap().len(), 1);
        assert_eq!(list(&db, "", 10).unwrap().len(), 1);
        assert_eq!(list(&db, "zzz", 10).unwrap().len(), 0);
        assert!(export_markdown(&db, &c.id).unwrap().contains("## Assistant"));
        truncate_from(&db, &c.id, m1 + 1).unwrap();
        assert_eq!(messages(&db, &c.id).unwrap().len(), 1);
        delete(&db, &c.id).unwrap();
        assert!(get(&db, &c.id).unwrap().is_none());
        assert_eq!(db.conn().query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }
}
