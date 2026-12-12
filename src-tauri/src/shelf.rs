//! The NEXUS Notch Shelf: a temporary place for files and text on their way from
//! one app to another.
//!
//! Files are kept as references (their path), never copied, moved or deleted: adding
//! a file to the Shelf doesn't touch it, and taking it off the Shelf only removes
//! the row here. Text is stored in the NEXUS database. Rows survive restarts.

use crate::db::{now, Db};
use rusqlite::params;
use serde::Serialize;
use std::path::Path;

/// Longest text the Shelf keeps (1 MB). Anything longer is refused, not cut.
pub const MAX_TEXT: usize = 1_000_000;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ShelfItem {
    pub id: String,
    /// "file" | "text"
    pub kind: String,
    pub path: String,
    /// file:// URI for drag and drop (percent-encoded).
    pub uri: String,
    pub text: String,
    pub name: String,
    pub mime: String,
    pub size: i64,
    pub is_dir: bool,
    /// The file is gone (moved or deleted since it was added).
    pub missing: bool,
    pub added_at: i64,
}

/// What happened to the files offered to `add_paths`.
#[derive(Serialize, Debug, Default)]
pub struct AddResult {
    pub added: usize,
    pub duplicates: usize,
    pub skipped: usize,
    pub full: bool,
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<ShelfItem> {
    let kind: String = r.get(1)?;
    let path: String = r.get(2)?;
    let missing = kind == "file" && !Path::new(&path).exists();
    Ok(ShelfItem {
        id: r.get(0)?,
        uri: if kind == "file" { file_uri(&path) } else { String::new() },
        kind,
        path,
        text: r.get(3)?,
        name: r.get(4)?,
        mime: r.get(5)?,
        size: r.get(6)?,
        is_dir: r.get::<_, i64>(7)? != 0,
        missing,
        added_at: r.get(8)?,
    })
}

pub fn list(db: &Db) -> rusqlite::Result<Vec<ShelfItem>> {
    let conn = db.conn();
    let mut st = conn.prepare("SELECT id,kind,path,text,name,mime,size,is_dir,added_at FROM shelf ORDER BY sort, added_at, id")?;
    let rows = st.query_map([], row)?;
    rows.collect()
}

pub fn count(db: &Db) -> i64 {
    db.conn().query_row("SELECT COUNT(*) FROM shelf", [], |r| r.get(0)).unwrap_or(0)
}

fn next_sort(conn: &rusqlite::Connection) -> i64 {
    conn.query_row("SELECT COALESCE(MAX(sort),0)+1 FROM shelf", [], |r| r.get(0)).unwrap_or(1)
}

/// Add files or folders by path. Paths that don't exist, aren't absolute, or are
/// already on the Shelf are skipped. Nothing is read or copied.
pub fn add_paths(db: &Db, paths: &[String], max_items: u32) -> rusqlite::Result<AddResult> {
    let mut res = AddResult::default();
    let conn = db.conn();
    for p in paths {
        let p = p.trim();
        let path = Path::new(p);
        if p.is_empty() || !path.is_absolute() {
            res.skipped += 1;
            continue;
        }
        let Ok(meta) = std::fs::metadata(path) else {
            res.skipped += 1;
            continue;
        };
        let exists: bool = conn.query_row("SELECT COUNT(*) FROM shelf WHERE kind='file' AND path=?1", [p], |r| r.get::<_, i64>(0))? > 0;
        if exists {
            res.duplicates += 1;
            continue;
        }
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM shelf", [], |r| r.get(0))?;
        if n >= max_items as i64 {
            res.full = true;
            break;
        }
        let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string());
        let mime = if meta.is_dir() { "inode/directory".to_string() } else { mime_for(&name).to_string() };
        conn.execute(
            "INSERT INTO shelf(id,kind,path,name,mime,size,is_dir,sort,added_at) VALUES(?1,'file',?2,?3,?4,?5,?6,?7,?8)",
            params![uuid::Uuid::new_v4().to_string(), p, name, mime, if meta.is_dir() { 0 } else { meta.len() as i64 }, meta.is_dir() as i64, next_sort(&conn), now()],
        )?;
        res.added += 1;
    }
    Ok(res)
}

/// Add a piece of text (or a link). Returns the new item, or None if it was empty,
/// too long, the same as an item already there, or the Shelf is full.
pub fn add_text(db: &Db, text: &str, max_items: u32) -> rusqlite::Result<Option<ShelfItem>> {
    if text.trim().is_empty() || text.len() > MAX_TEXT {
        return Ok(None);
    }
    let conn = db.conn();
    let dup: i64 = conn.query_row("SELECT COUNT(*) FROM shelf WHERE kind='text' AND text=?1", [text], |r| r.get(0))?;
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM shelf", [], |r| r.get(0))?;
    if dup > 0 || n >= max_items as i64 {
        return Ok(None);
    }
    let id = uuid::Uuid::new_v4().to_string();
    let first: String = text.trim().lines().next().unwrap_or("").chars().take(80).collect();
    let mime = if is_link(text) { "text/x-uri" } else { "text/plain" };
    conn.execute(
        "INSERT INTO shelf(id,kind,text,name,mime,size,sort,added_at) VALUES(?1,'text',?2,?3,?4,?5,?6,?7)",
        params![id, text, first, mime, text.len() as i64, next_sort(&conn), now()],
    )?;
    let mut st = conn.prepare("SELECT id,kind,path,text,name,mime,size,is_dir,added_at FROM shelf WHERE id=?1")?;
    st.query_row([&id], row).map(Some)
}

/// Remove one row. Never touches the file it points to.
pub fn remove(db: &Db, id: &str) -> rusqlite::Result<bool> {
    Ok(db.conn().execute("DELETE FROM shelf WHERE id=?1", [id])? > 0)
}

/// Remove every row. Never touches any file.
pub fn clear(db: &Db) -> rusqlite::Result<()> {
    db.conn().execute("DELETE FROM shelf", [])?;
    Ok(())
}

/// Put the rows in this order. Ids not listed keep their place after the listed ones.
pub fn reorder(db: &Db, ids: &[String]) -> rusqlite::Result<()> {
    let mut conn = db.conn();
    let tx = conn.transaction()?;
    let others: Vec<String> = {
        let mut st = tx.prepare("SELECT id FROM shelf ORDER BY sort, added_at, id")?;
        let all = st.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        all.into_iter().filter(|i| !ids.contains(i)).collect()
    };
    for (i, id) in ids.iter().chain(others.iter()).enumerate() {
        tx.execute("UPDATE shelf SET sort=?2 WHERE id=?1", params![id, i as i64])?;
    }
    tx.commit()
}

pub fn is_link(text: &str) -> bool {
    let t = text.trim();
    !t.contains(char::is_whitespace) && (t.starts_with("http://") || t.starts_with("https://"))
}

/// file:// URI with the path percent-encoded (RFC 8089), as text/uri-list expects.
pub fn file_uri(path: &str) -> String {
    let mut out = String::from("file://");
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~!$&'()*+,;=:@".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Turn a dropped URI into a local path (None for non-file URIs).
pub fn path_from_uri(uri: &str) -> Option<String> {
    let rest = uri.trim().strip_prefix("file://")?;
    // file://host/path: only the local host is ours.
    let rest = if rest.starts_with('/') { rest } else { rest.strip_prefix("localhost")? };
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() && bytes[i + 1].is_ascii_hexdigit() && bytes[i + 2].is_ascii_hexdigit() {
            let v = u8::from_str_radix(&rest[i + 1..i + 3], 16).unwrap_or(b'%');
            out.push(v);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// A MIME type from the file extension. Good enough to pick an icon and a label;
/// the receiving app looks at the file itself.
pub fn mime_for(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "heic" | "heif" => "image/heif",
        "bmp" => "image/bmp",
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "m4a" | "aac" => "audio/aac",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "tar" => "application/x-tar",
        "gz" | "tgz" => "application/gzip",
        "xz" | "txz" => "application/x-xz",
        "zst" => "application/zstd",
        "7z" => "application/x-7z-compressed",
        "rar" => "application/vnd.rar",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        "xml" => "application/xml",
        "doc" | "docx" | "odt" => "application/vnd.oasis.opendocument.text",
        "xls" | "xlsx" | "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "ppt" | "pptx" | "odp" => "application/vnd.oasis.opendocument.presentation",
        "rs" | "py" | "js" | "ts" | "c" | "h" | "cpp" | "go" | "java" | "sh" | "toml" | "yaml" | "yml" | "svelte" | "qml" => "text/x-source",
        "iso" | "img" => "application/x-cd-image",
        "deb" | "rpm" | "appimage" => "application/x-executable",
        _ if name.ends_with(".pkg.tar.zst") => "application/x-executable",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("nexus-shelf-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn files_are_references_and_never_touched() {
        let db = Db::open_in_memory().unwrap();
        let d = tmpdir("ref");
        let f = d.join("report final.pdf");
        std::fs::write(&f, b"%PDF-1.4 hello").unwrap();
        let p = f.to_string_lossy().to_string();
        let r = add_paths(&db, &[p.clone(), p.clone(), "relative/path".into(), "/nope/missing".into()], 50).unwrap();
        assert_eq!((r.added, r.duplicates, r.skipped), (1, 1, 2));
        let items = list(&db).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].mime, "application/pdf");
        assert_eq!(items[0].size, 14);
        assert!(items[0].uri.ends_with("report%20final.pdf"));
        // Removing the item leaves the file alone.
        assert!(remove(&db, &items[0].id).unwrap());
        assert!(f.exists());
        assert_eq!(std::fs::read(&f).unwrap(), b"%PDF-1.4 hello");
        add_paths(&db, &[p.clone()], 50).unwrap();
        clear(&db).unwrap();
        assert!(f.exists());
        assert_eq!(count(&db), 0);
    }

    #[test]
    fn missing_files_are_flagged_not_dropped() {
        let db = Db::open_in_memory().unwrap();
        let d = tmpdir("missing");
        let f = d.join("gone.txt");
        std::fs::write(&f, b"x").unwrap();
        add_paths(&db, &[f.to_string_lossy().to_string()], 50).unwrap();
        std::fs::remove_file(&f).unwrap();
        let items = list(&db).unwrap();
        assert_eq!(items.len(), 1);
        assert!(items[0].missing);
    }

    #[test]
    fn text_items_dedupe_limit_and_persist() {
        let path = std::env::temp_dir().join(format!("nexus-shelf-db-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let db = Db::open(path.clone()).unwrap();
            assert!(add_text(&db, "hello\nworld", 3).unwrap().is_some());
            assert!(add_text(&db, "hello\nworld", 3).unwrap().is_none());
            assert!(add_text(&db, "   ", 3).unwrap().is_none());
            let link = add_text(&db, "https://archlinux.org", 3).unwrap().unwrap();
            assert_eq!(link.mime, "text/x-uri");
            assert!(add_text(&db, "third", 3).unwrap().is_some());
            assert!(add_text(&db, "fourth", 3).unwrap().is_none(), "shelf is full");
            assert!(add_text(&db, &"x".repeat(MAX_TEXT + 1), 30).unwrap().is_none());
        }
        // A new connection (a NEXUS restart) sees the same items in the same order.
        let db = Db::open(path.clone()).unwrap();
        let items = list(&db).unwrap();
        assert_eq!(items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["hello", "https://archlinux.org", "third"]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn reorder_moves_items() {
        let db = Db::open_in_memory().unwrap();
        for t in ["a", "b", "c", "d"] {
            add_text(&db, t, 50).unwrap();
        }
        let ids: Vec<String> = list(&db).unwrap().into_iter().map(|i| i.id).collect();
        reorder(&db, &[ids[2].clone(), ids[0].clone()]).unwrap();
        let names: Vec<String> = list(&db).unwrap().into_iter().map(|i| i.name).collect();
        assert_eq!(names, ["c", "a", "b", "d"]);
    }

    #[test]
    fn uris_round_trip() {
        let p = "/home/praneeth/Bilder/Ström & Co #1 (100%).png";
        let u = file_uri(p);
        assert_eq!(u, "file:///home/praneeth/Bilder/Str%C3%B6m%20&%20Co%20%231%20(100%25).png");
        assert_eq!(path_from_uri(&u).as_deref(), Some(p));
        assert_eq!(path_from_uri("file://localhost/tmp/a%20b").as_deref(), Some("/tmp/a b"));
        assert_eq!(path_from_uri("https://example.com/x"), None);
        assert_eq!(path_from_uri("file://otherhost/tmp/x"), None);
    }
}
