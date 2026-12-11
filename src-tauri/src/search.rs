//! Backend pieces that Nexus Search adds: a file index of your home folder, KDE
//! settings pages, usage ranking, web search engines, and running a confirmed
//! terminal command with live output.

use crate::db::{now, Db};
use crate::desktop::{ini_get, which};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Instant, SystemTime};

// ---------- files ----------

#[derive(Serialize, Clone, Debug)]
pub struct FileHit {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub modified: i64,
    pub score: i64,
}

struct Entry {
    path: PathBuf,
    name_lower: String,
    is_dir: bool,
    modified: i64,
}

#[derive(Default)]
pub struct FileIndex {
    entries: RwLock<Vec<Entry>>,
    built: Mutex<Option<Instant>>,
    building: Mutex<bool>,
}

const SKIP_DIRS: &[&str] = &["node_modules", "target", "__pycache__", "venv", ".venv", "build", "dist", "Trash", "steamapps", "pkg", "src-tauri/gen"];
const MAX_ENTRIES: usize = 300_000;
const MAX_DEPTH: usize = 8;

impl FileIndex {
    fn walk(root: &Path, out: &mut Vec<Entry>) {
        let mut stack = vec![(root.to_path_buf(), 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                if out.len() >= MAX_ENTRIES {
                    return;
                }
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                let Ok(ft) = e.file_type() else { continue };
                if ft.is_symlink() {
                    continue;
                }
                let path = e.path();
                let modified = e
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                if ft.is_dir() {
                    if SKIP_DIRS.contains(&name.as_str()) {
                        continue;
                    }
                    if depth < MAX_DEPTH {
                        stack.push((path.clone(), depth + 1));
                    }
                }
                out.push(Entry { name_lower: name.to_lowercase(), path, is_dir: ft.is_dir(), modified });
            }
        }
    }

    /// (Re)build in the background if it's missing or older than 10 minutes.
    pub fn refresh(self: &Arc<Self>, force: bool) {
        let stale = self.built.lock().unwrap().map(|t| t.elapsed().as_secs() > 600).unwrap_or(true);
        if !(force || stale) {
            return;
        }
        {
            let mut b = self.building.lock().unwrap();
            if *b {
                return;
            }
            *b = true;
        }
        let me = self.clone();
        std::thread::Builder::new()
            .name("nexus-file-index".into())
            .spawn(move || {
                let mut out = Vec::new();
                if let Some(home) = dirs::home_dir() {
                    Self::walk(&home, &mut out);
                }
                *me.entries.write().unwrap() = out;
                *me.built.lock().unwrap() = Some(Instant::now());
                *me.building.lock().unwrap() = false;
            })
            .ok();
    }

    /// Rebuild the index now (blocking) and return how many entries it has.
    pub fn rebuild_now(&self) -> usize {
        {
            let mut b = self.building.lock().unwrap();
            if *b {
                drop(b);
                // Another rebuild is running: wait for it.
                while *self.building.lock().unwrap() {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                return self.len();
            }
            *b = true;
        }
        let mut out = Vec::new();
        if let Some(home) = dirs::home_dir() {
            Self::walk(&home, &mut out);
        }
        let n = out.len();
        *self.entries.write().unwrap() = out;
        *self.built.lock().unwrap() = Some(Instant::now());
        *self.building.lock().unwrap() = false;
        n
    }

    pub fn len(&self) -> usize {
        self.entries.read().unwrap().len()
    }

    pub fn query(&self, q: &str, limit: usize) -> Vec<FileHit> {
        let q = q.trim().to_lowercase();
        if q.chars().count() < 2 {
            return vec![];
        }
        let words: Vec<&str> = q.split_whitespace().collect();
        let entries = self.entries.read().unwrap();
        let now = now();
        let mut hits: Vec<FileHit> = entries
            .iter()
            .filter_map(|e| {
                let mut score = if e.name_lower == q {
                    1000
                } else if e.name_lower.starts_with(&q) {
                    700
                } else if e.name_lower.contains(&q) {
                    500
                } else if words.len() > 1 && words.iter().all(|w| e.name_lower.contains(w)) {
                    400
                } else {
                    return None;
                };
                // Shallower paths and recently changed files first.
                score -= e.path.components().count() as i64 * 8;
                score -= (e.name_lower.len() as i64 - q.len() as i64).max(0);
                let age_days = (now - e.modified).max(0) / 86400;
                score += (60 - age_days.min(60)) / 2;
                if e.is_dir {
                    score += 10;
                }
                Some(FileHit {
                    path: e.path.to_string_lossy().to_string(),
                    name: e.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                    is_dir: e.is_dir,
                    modified: e.modified,
                    score,
                })
            })
            .collect();
        hits.sort_by(|a, b| b.score.cmp(&a.score));
        hits.truncate(limit);
        hits
    }
}

// ---------- KDE settings pages ----------

#[derive(Serialize, Clone, Debug)]
pub struct SettingPage {
    pub id: String,
    pub name: String,
    pub comment: String,
    pub keywords: String,
    pub icon: Option<String>,
}

pub fn settings_pages() -> Vec<SettingPage> {
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for d in crate::apps::data_dirs() {
        let Ok(rd) = std::fs::read_dir(d.join("applications")) else { continue };
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().to_string();
            if !(fname.starts_with("kcm_") && fname.ends_with(".desktop")) {
                continue;
            }
            let id = fname.trim_end_matches(".desktop").to_string();
            if !seen.insert(id.clone()) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
            let Some(name) = ini_get(&text, "Desktop Entry", "Name") else { continue };
            out.push(SettingPage {
                comment: ini_get(&text, "Desktop Entry", "Comment").unwrap_or_default(),
                keywords: ini_get(&text, "Desktop Entry", "X-KDE-Keywords")
                    .or_else(|| ini_get(&text, "Desktop Entry", "Keywords"))
                    .unwrap_or_default()
                    .replace([',', ';'], " "),
                icon: ini_get(&text, "Desktop Entry", "Icon").and_then(|i| crate::apps::icon_path(&i)),
                id,
                name,
            });
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

pub fn open_setting(id: &str) -> Result<(), String> {
    if !id.starts_with("kcm_") || id.contains('/') {
        return Err("Not a settings page".into());
    }
    let (bin, args): (&str, Vec<&str>) = if which("systemsettings") {
        ("systemsettings", vec![id])
    } else if which("kcmshell6") {
        ("kcmshell6", vec![id])
    } else {
        return Err("System Settings isn't installed.".into());
    };
    std::process::Command::new(bin).args(args).spawn().map(|_| ()).map_err(|e| e.to_string())
}

// ---------- usage ranking ----------

pub fn record_use(db: &Db, key: &str) -> Result<(), String> {
    db.conn()
        .execute(
            "INSERT INTO search_usage(key,count,last_used) VALUES(?1,1,?2)
             ON CONFLICT(key) DO UPDATE SET count=count+1, last_used=excluded.last_used",
            rusqlite::params![key, now()],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[derive(Serialize)]
pub struct Usage {
    pub count: i64,
    pub last_used: i64,
}

pub fn usage(db: &Db) -> HashMap<String, Usage> {
    let conn = db.conn();
    let mut st = conn.prepare("SELECT key,count,last_used FROM search_usage ORDER BY last_used DESC LIMIT 2000").unwrap();
    st.query_map([], |r| Ok((r.get::<_, String>(0)?, Usage { count: r.get(1)?, last_used: r.get(2)? })))
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
}

// ---------- web search ----------

pub const ENGINES: &[(&str, &str, &str)] = &[
    ("duckduckgo", "DuckDuckGo", "https://duckduckgo.com/?q={q}"),
    ("google", "Google", "https://www.google.com/search?q={q}"),
    ("bing", "Bing", "https://www.bing.com/search?q={q}"),
    ("brave", "Brave Search", "https://search.brave.com/search?q={q}"),
    ("startpage", "Startpage", "https://www.startpage.com/do/search?q={q}"),
    ("kagi", "Kagi", "https://kagi.com/search?q={q}"),
];

pub fn web_url(engine: &str, custom: &str, q: &str) -> Result<String, String> {
    let template = if engine == "custom" {
        let c = custom.trim();
        if !(c.starts_with("https://") || c.starts_with("http://")) || !c.contains("{q}") {
            return Err("Set a custom search URL with {q} in Settings → Search.".into());
        }
        c.to_string()
    } else {
        ENGINES.iter().find(|e| e.0 == engine).unwrap_or(&ENGINES[0]).2.to_string()
    };
    Ok(template.replace("{q}", &crate::actions::url_encode(q.trim())))
}

// ---------- confirmed terminal commands ----------

#[derive(Serialize, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CmdEvent {
    Output { text: String, stderr: bool },
    Exit { code: Option<i32>, cancelled: bool },
    Error { message: String },
}

/// Runs `command` with `sh -c` in the home folder, streaming output. Only ever
/// called after the user pressed Run on the confirmation screen.
pub async fn run_command(command: &str, mut cancel: tokio::sync::watch::Receiver<bool>, send: impl Fn(CmdEvent) + Send + Sync + 'static) {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let send = Arc::new(send);
    let mut child = match tokio::process::Command::new("sh")
        .arg("-c")
        .arg(command)
        .current_dir(dirs::home_dir().unwrap_or_else(|| PathBuf::from("/")))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .process_group(0)
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            send(CmdEvent::Error { message: format!("Couldn't start the command: {e}") });
            return;
        }
    };
    let pid = child.id();
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let (s1, s2) = (send.clone(), send.clone());
    let t1 = tokio::spawn(async move {
        let mut lines = BufReader::new(out).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            s1(CmdEvent::Output { text: l, stderr: false });
        }
    });
    let t2 = tokio::spawn(async move {
        let mut lines = BufReader::new(err).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            s2(CmdEvent::Output { text: l, stderr: true });
        }
    });
    tokio::select! {
        status = child.wait() => {
            let _ = t1.await;
            let _ = t2.await;
            match status {
                Ok(s) => send(CmdEvent::Exit { code: s.code(), cancelled: false }),
                Err(e) => send(CmdEvent::Error { message: e.to_string() }),
            }
        }
        _ = cancel.changed() => {
            // End the whole process group, not just the shell.
            if let Some(pid) = pid {
                let _ = std::process::Command::new("kill").args(["-TERM", "--", &format!("-{pid}")]).status();
            }
            let _ = child.kill().await;
            t1.abort();
            t2.abort();
            send(CmdEvent::Exit { code: None, cancelled: true });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_urls() {
        assert_eq!(web_url("google", "", "rust lang").unwrap(), "https://www.google.com/search?q=rust+lang");
        assert!(web_url("custom", "https://x.org/?s=", "a").is_err());
        assert_eq!(web_url("custom", "https://x.org/?s={q}", "a&b").unwrap(), "https://x.org/?s=a%26b");
        assert!(web_url("nope", "", "a").unwrap().starts_with("https://duckduckgo.com"));
    }

    #[test]
    fn file_index_ranks_names() {
        let root = std::env::temp_dir().join(format!("nexus-idx-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Projects/nexus/node_modules/junk")).unwrap();
        std::fs::write(root.join("Projects/nexus/README.md"), "x").unwrap();
        std::fs::write(root.join("Projects/nexus/node_modules/junk/readme.md"), "x").unwrap();
        std::fs::write(root.join("notes about nexus.txt"), "x").unwrap();
        std::fs::create_dir_all(root.join(".hidden")).unwrap();
        std::fs::write(root.join(".hidden/nexus.txt"), "x").unwrap();
        let idx = FileIndex::default();
        let mut v = vec![];
        FileIndex::walk(&root, &mut v);
        *idx.entries.write().unwrap() = v;
        let hits = idx.query("nexus", 10);
        assert_eq!(hits[0].name, "nexus");
        assert!(hits[0].is_dir);
        assert!(hits.iter().any(|h| h.name == "notes about nexus.txt"));
        assert!(!hits.iter().any(|h| h.path.contains(".hidden")));
        assert_eq!(idx.query("readme", 10).len(), 1, "node_modules is skipped");
        assert_eq!(idx.query("notes nexus", 10).len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn runs_and_cancels_commands() {
        let (tx, rx) = tokio::sync::watch::channel(false);
        let got = Arc::new(Mutex::new(Vec::<String>::new()));
        let g = got.clone();
        run_command("echo hi; echo oops >&2; exit 3", rx, move |e| {
            g.lock().unwrap().push(match e {
                CmdEvent::Output { text, stderr } => format!("{}{text}", if stderr { "!" } else { "" }),
                CmdEvent::Exit { code, cancelled } => format!("exit {code:?} {cancelled}"),
                CmdEvent::Error { message } => message,
            })
        })
        .await;
        let v = got.lock().unwrap().clone();
        assert!(v.contains(&"hi".to_string()) && v.contains(&"!oops".to_string()));
        assert_eq!(v.last().unwrap(), "exit Some(3) false");
        drop(tx);

        let (tx, rx) = tokio::sync::watch::channel(false);
        let got = Arc::new(Mutex::new(Vec::<String>::new()));
        let g = got.clone();
        let task = tokio::spawn(run_command("sleep 30", rx, move |e| {
            if let CmdEvent::Exit { cancelled, .. } = e {
                g.lock().unwrap().push(format!("cancelled {cancelled}"));
            }
        }));
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        tx.send(true).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), task).await.unwrap().unwrap();
        assert_eq!(got.lock().unwrap().as_slice(), ["cancelled true"]);
    }
}
