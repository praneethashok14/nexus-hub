//! Claude Code requests on the NEXUS Notch: permission prompts, plans and questions.
//!
//! Claude Code runs a command (a "hook") whenever it's about to ask you something
//! (`PermissionRequest`), and takes the decision from what that command prints. NEXUS is
//! that command:
//!
//! ```text
//! Claude Code ── runs ──> nexus --claude-hook ── Unix socket ──> NEXUS ── Notch card
//!      ^                        │                                          │ a button
//!      └──── decision JSON ─────┘<─────────────────────────────────────────┘
//! ```
//!
//! Rules this module keeps:
//! - A decision only ever comes from `claude_respond`, which only a button on the card
//!   calls. Anything else (NEXUS not running, the Notch off, a timeout, an error, a
//!   dropped connection) prints nothing, and Claude's own prompt, which stays open next to
//!   the card the whole time, decides as if NEXUS weren't there.
//! - Requests live here, not in the Notch's page, so closing the Notch loses nothing.
//! - Claude doesn't tell a hook that you answered in Claude instead. NEXUS notices through
//!   `PostToolUse`, `PostToolUseFailure`, `PostToolBatch` and `Stop` (and, for commands, by
//!   seeing the command run), and takes the card away.

use serde::Serialize;
use serde_json::{json, Map, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::sync::oneshot;

pub const ARG: &str = "--claude-hook";
/// How long Claude lets the hook wait for you (seconds). Claude's default is 10 minutes.
const WAIT_SECS: u64 = 24 * 60 * 60;
/// Longest text sent to the card. Longer ones are cut, and the card says so.
const MAX_TEXT: usize = 20_000;
const MAX_MESSAGE: u64 = 32 * 1024 * 1024;
const EDIT_TOOLS: &[&str] = &["Edit", "Write", "MultiEdit", "NotebookEdit"];
/// Events that tell NEXUS a request was settled somewhere else.
const SETTLED_EVENTS: &[&str] = &["PostToolUse", "PostToolUseFailure", "PostToolBatch", "Stop"];

/// `$XDG_RUNTIME_DIR/nexus`: only this user can enter it. NEXUS_RUNTIME_DIR is for tests.
fn runtime_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("NEXUS_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        return Some(d.into());
    }
    std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()).map(|d| PathBuf::from(d).join("nexus"))
}

fn socket_path() -> Option<PathBuf> {
    Some(runtime_dir()?.join("claude.sock"))
}

/// Exists while something is waiting, so the hooks that run after every tool call can
/// skip starting NEXUS the rest of the time.
fn waiting_path() -> Option<PathBuf> {
    Some(runtime_dir()?.join("claude.waiting"))
}

// ---------- the hook side: `nexus --claude-hook` ----------

/// Runs inside Claude Code's hook, without GTK or a window. Prints a decision or nothing.
pub fn hook_main() {
    let mut raw = String::new();
    if std::io::stdin().take(MAX_MESSAGE).read_to_string(&mut raw).is_err() {
        return;
    }
    let Ok(input) = serde_json::from_str::<Value>(&raw) else { return };
    let Some(path) = socket_path() else { return };
    let line = format!("{}\n", json!({ "v": 1, "input": input }));
    if input["hook_event_name"] != "PermissionRequest" {
        if let Ok(mut s) = std::os::unix::net::UnixStream::connect(&path) {
            let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
            let _ = s.write_all(line.as_bytes());
        }
        return;
    }
    let command = if input["tool_name"] == "Bash" { input["tool_input"]["command"].as_str().unwrap_or("").to_string() } else { String::new() };
    let claude = unsafe { libc::getppid() };
    let mut lost: Option<std::time::Instant> = None;
    loop {
        match std::os::unix::net::UnixStream::connect(&path) {
            Ok(s) => {
                if matches!(wait_for_decision(s, &line, claude, &command), Wait::Finished) {
                    return;
                }
                lost = Some(std::time::Instant::now());
            }
            // NEXUS isn't running: Claude asks by itself, as always.
            Err(_) if lost.is_none() => return,
            Err(_) => {}
        }
        // NEXUS went away while you were deciding (restart, update): show the card again
        // if it comes back soon.
        if lost.is_some_and(|t| t.elapsed() > Duration::from_secs(60)) || !reader_alive() {
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

enum Wait {
    Finished,
    /// The connection to NEXUS broke before a decision.
    Lost,
}

fn wait_for_decision(mut s: std::os::unix::net::UnixStream, line: &str, claude: i32, command: &str) -> Wait {
    use std::os::fd::AsRawFd;
    if s.write_all(line.as_bytes()).is_err() {
        return Wait::Lost;
    }
    let started = process_start("self");
    loop {
        let mut fds = [
            libc::pollfd { fd: s.as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: 1, events: 0, revents: 0 },
        ];
        unsafe { libc::poll(fds.as_mut_ptr(), 2, 1000) };
        if fds[1].revents & (libc::POLLERR | libc::POLLHUP) != 0 {
            return Wait::Finished; // Claude is gone.
        }
        if fds[0].revents != 0 {
            break;
        }
        if !command.is_empty() && command_running(claude, command, started) {
            return Wait::Finished; // You allowed it in Claude and it's already running.
        }
    }
    let mut reply = String::new();
    let Ok(clone) = s.try_clone() else { return Wait::Lost };
    match BufReader::new(clone.take(MAX_MESSAGE)).read_line(&mut reply) {
        Ok(n) if n > 0 => {}
        _ => return Wait::Lost,
    }
    if let Ok(v) = serde_json::from_str::<Value>(&reply) {
        if v["output"].is_object() {
            let mut out = std::io::stdout();
            let ok = writeln!(out, "{}", v["output"]).and_then(|_| out.flush()).is_ok();
            let _ = writeln!(s, "{}", json!({ "delivered": ok }));
        }
    }
    Wait::Finished
}

/// Whether Claude still holds the other end of our output.
fn reader_alive() -> bool {
    let mut p = libc::pollfd { fd: 1, events: 0, revents: 0 };
    unsafe { libc::poll(&mut p, 1, 0) };
    p.revents & (libc::POLLERR | libc::POLLHUP) == 0
}

/// (parent pid, start time in clock ticks) from /proc/PID/stat.
fn parse_stat(stat: &str) -> Option<(i32, u64)> {
    // The process name is in parentheses and may contain anything.
    let rest = stat.rsplit_once(')')?.1;
    let f: Vec<&str> = rest.split_whitespace().collect();
    Some((f.get(1)?.parse().ok()?, f.get(19)?.parse().ok()?))
}

fn process_start(pid: &str) -> u64 {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|s| parse_stat(&s)).map(|(_, t)| t).unwrap_or(u64::MAX)
}

/// Claude runs Bash commands as `sh -c "… eval '<command>' …"`. Seeing a newer child with
/// this command means the prompt was answered in Claude. Only ever takes the card away.
fn command_running(claude: i32, command: &str, since: u64) -> bool {
    let Ok(rd) = std::fs::read_dir("/proc") else { return false };
    rd.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        let Some((ppid, start)) = std::fs::read_to_string(e.path().join("stat")).ok().and_then(|s| parse_stat(&s)) else { return false };
        ppid == claude && start >= since && std::fs::read(e.path().join("cmdline")).is_ok_and(|c| runs_command(&String::from_utf8_lossy(&c), command))
    })
}

fn runs_command(cmdline: &str, command: &str) -> bool {
    let plain = cmdline.replace(r#"'"'"'"#, "'").replace(r"'\''", "'");
    plain.contains(&format!("eval '{}", command.trim()))
}

// ---------- requests ----------

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Change {
    pub old: String,
    pub new: String,
}

/// What the card shows. All text comes from Claude Code's own request.
#[derive(Serialize, Clone, Debug, Default)]
pub struct Request {
    pub id: u64,
    /// "permission" | "question" | "plan"
    pub kind: String,
    pub tool: String,
    /// "Run a command", "Change a file", …
    pub title: String,
    /// Claude's own description of the action.
    pub description: String,
    /// The last thing Claude wrote before asking, when it can be read.
    pub context: String,
    pub command: String,
    pub file: String,
    pub changes: Vec<Change>,
    /// Anything without its own layout: the tool's input as it is.
    pub details: String,
    pub plan: String,
    pub questions: Value,
    /// Folder Claude works in, and its name.
    pub cwd: String,
    pub project: String,
    /// Set when a subagent asks.
    pub agent: String,
    pub session: String,
    /// What "Allow for this session" lets Claude do; empty when there's no safe rule.
    pub session_scope: String,
    /// Some text was too long and is cut.
    pub cut: bool,
    pub at: i64,
}

enum Reply {
    /// Leave it to Claude's own prompt.
    Pass,
    Output(Value, oneshot::Sender<bool>),
}

struct Entry {
    req: Request,
    input: Value,
    agent_id: String,
    session_updates: Vec<Value>,
    reply: oneshot::Sender<Reply>,
}

static PENDING: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn pending() -> std::sync::MutexGuard<'static, Vec<Entry>> {
    PENDING.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn list() -> Vec<Request> {
    pending().iter().map(|e| e.req.clone()).collect()
}

fn changed(app: &AppHandle) {
    let l = list();
    if let Some(p) = waiting_path() {
        if l.is_empty() {
            let _ = std::fs::remove_file(p);
        } else {
            let _ = std::fs::write(p, b"");
        }
    }
    let _ = app.emit("claude-changed", l);
}

/// Characters that can make text look different from what it is (right-to-left overrides,
/// zero-width and control characters) are spelled out, so the card can't be fooled.
fn visible(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let hidden = matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{00AD}')
            || (c.is_control() && !matches!(c, '\n' | '\t'));
        if hidden {
            out.push_str(&format!("⟨U+{:04X}⟩", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

fn text(v: &Value, cut: &mut bool) -> String {
    let s = visible(v.as_str().unwrap_or(""));
    if s.chars().count() > MAX_TEXT {
        *cut = true;
        return s.chars().take(MAX_TEXT).collect::<String>() + "…";
    }
    s
}

fn describe(input: &Value) -> Request {
    let tool = input["tool_name"].as_str().unwrap_or("").to_string();
    let ti = &input["tool_input"];
    let mut cut = false;
    let cwd = input["cwd"].as_str().unwrap_or("").to_string();
    let mut r = Request {
        kind: "permission".into(),
        description: text(&ti["description"], &mut cut),
        project: Path::new(&cwd).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        cwd,
        agent: input["agent_type"].as_str().unwrap_or("").into(),
        session: input["session_id"].as_str().unwrap_or("").into(),
        questions: Value::Null,
        at: chrono::Utc::now().timestamp_millis(),
        ..Default::default()
    };
    match tool.as_str() {
        "AskUserQuestion" => {
            r.kind = "question".into();
            r.title = "Claude has a question".into();
            r.questions = ti["questions"].clone();
        }
        "ExitPlanMode" => {
            r.kind = "plan".into();
            r.title = "Approve Claude's plan?".into();
            r.plan = text(&ti["plan"], &mut cut);
        }
        "Bash" => {
            r.title = "Run a command".into();
            r.command = text(&ti["command"], &mut cut);
            if ti["run_in_background"] == true {
                r.title = "Run a command in the background".into();
            }
            if ti["dangerouslyDisableSandbox"] == true {
                r.title = "Run a command outside the sandbox".into();
            }
        }
        "Write" => {
            r.file = text(&ti["file_path"], &mut cut);
            r.title = if Path::new(&r.file).exists() { "Replace a file's contents".into() } else { "Create a file".into() };
            r.changes = vec![Change { old: String::new(), new: text(&ti["content"], &mut cut) }];
        }
        "Edit" | "MultiEdit" => {
            r.title = "Change a file".into();
            r.file = text(&ti["file_path"], &mut cut);
            let edits = ti["edits"].as_array().cloned().unwrap_or_else(|| vec![ti.clone()]);
            r.changes = edits.iter().map(|e| Change { old: text(&e["old_string"], &mut cut), new: text(&e["new_string"], &mut cut) }).collect();
        }
        "NotebookEdit" => {
            r.title = "Change a notebook".into();
            r.file = text(&ti["notebook_path"], &mut cut);
            r.changes = vec![Change { old: String::new(), new: text(&ti["new_source"], &mut cut) }];
        }
        "Read" => {
            r.title = "Read a file".into();
            r.file = text(&ti["file_path"], &mut cut);
        }
        "WebFetch" => {
            r.title = "Open a web page".into();
            r.details = text(&ti["url"], &mut cut);
            r.description = text(&ti["prompt"], &mut cut);
        }
        "WebSearch" => {
            r.title = "Search the web".into();
            r.details = text(&ti["query"], &mut cut);
        }
        t => {
            r.title = match t.strip_prefix("mcp__").and_then(|m| m.split_once("__")) {
                Some((server, name)) => format!("Use {} from {}", visible(name).replace('_', " "), visible(server).replace('_', " ")),
                None => format!("Use {}", visible(t)),
            };
            r.details = text(&Value::String(serde_json::to_string_pretty(ti).unwrap_or_default()), &mut cut);
        }
    }
    r.tool = tool;
    r.cut = cut;
    r
}

/// The permission updates behind "Allow for this session", and what they mean in words.
/// They start from the ones Claude Code suggests, always with destination `session` (kept
/// in memory, gone when the session ends; no settings file is written). A suggestion that
/// would switch the mode is only used for file edits, where it's Claude's own "accept
/// edits for this session".
fn session_updates(input: &Value) -> (Vec<Value>, String) {
    let tool = input["tool_name"].as_str().unwrap_or("");
    let ti = &input["tool_input"];
    let mut ups: Vec<Value> = vec![];
    let mut words: Vec<String> = vec![];
    if tool == "ExitPlanMode" || tool == "AskUserQuestion" {
        return (ups, String::new());
    }
    let mut have_rule = false;
    for s in input["permission_suggestions"].as_array().into_iter().flatten() {
        let mut u = s.clone();
        match s["type"].as_str().unwrap_or("") {
            "addRules" if s["behavior"] == "allow" => {
                let rules = s["rules"].as_array().cloned().unwrap_or_default();
                if rules.is_empty() {
                    continue;
                }
                have_rule = true;
                for r in &rules {
                    let name = visible(r["toolName"].as_str().unwrap_or(""));
                    words.push(match r["ruleContent"].as_str() {
                        Some(c) => format!("{name}: {}", visible(c)),
                        None => format!("every use of {name}"),
                    });
                }
            }
            "addDirectories" => {
                for d in s["directories"].as_array().into_iter().flatten().filter_map(|d| d.as_str()) {
                    words.push(format!("files in {}", visible(d)));
                }
            }
            "setMode" if s["mode"] == "acceptEdits" && EDIT_TOOLS.contains(&tool) => {
                have_rule = true;
                words.insert(0, "all file edits and simple file commands in the project".into());
            }
            _ => continue,
        }
        u["destination"] = "session".into();
        ups.push(u);
    }
    if !have_rule {
        // `*` is a wildcard in rules: an "exact" rule with one would allow more than this.
        let rule = match tool {
            "Bash" => ti["command"].as_str().filter(|c| !c.is_empty() && !c.contains('*')).map(|c| (json!({ "toolName": "Bash", "ruleContent": c }), "this exact command".to_string())),
            "WebFetch" => ti["url"]
                .as_str()
                .and_then(|u| reqwest::Url::parse(u).ok())
                .and_then(|u| u.host_str().map(|h| h.to_string()))
                .map(|h| (json!({ "toolName": "WebFetch", "ruleContent": format!("domain:{h}") }), format!("pages on {h}"))),
            "WebSearch" => Some((json!({ "toolName": "WebSearch" }), "web searches".into())),
            t if t.starts_with("mcp__") => Some((json!({ "toolName": t }), "every use of this tool".into())),
            _ => None,
        };
        let Some((rule, w)) = rule else { return (vec![], String::new()) };
        ups.push(json!({ "type": "addRules", "rules": [rule], "behavior": "allow", "destination": "session" }));
        words.insert(0, w);
    }
    (ups, words.join(" · "))
}

/// The last thing Claude wrote in this turn, from the end of the session's transcript.
/// Claude Code doesn't promise this file's format, so anything unexpected means "nothing".
fn last_words(path: &str) -> String {
    use std::io::{Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(256 * 1024)));
    let mut buf = vec![];
    if f.take(512 * 1024).read_to_end(&mut buf).is_err() {
        return String::new();
    }
    words_from_transcript(&String::from_utf8_lossy(&buf))
}

fn words_from_transcript(tail: &str) -> String {
    for line in tail.lines().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if v["isSidechain"] == true {
            continue;
        }
        let content = &v["message"]["content"];
        match v["type"].as_str() {
            Some("assistant") => {
                let t = content.as_array().into_iter().flatten().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n");
                let t = t.trim();
                if !t.is_empty() {
                    let short: String = t.chars().take(600).collect();
                    return visible(&short) + if t.chars().count() > 600 { "…" } else { "" };
                }
            }
            // Your message started this turn: nothing was said since.
            Some("user") if !content.as_array().is_some_and(|a| a.iter().any(|b| b["type"] == "tool_result")) => break,
            _ => {}
        }
    }
    String::new()
}

/// Whether `event` (a later hook) means this request was already settled in Claude.
fn settled_by(entry_input: &Value, entry_agent: &str, event: &Value) -> bool {
    if entry_input["session_id"] != event["session_id"] || entry_agent != event["agent_id"].as_str().unwrap_or("") {
        return false;
    }
    match event["hook_event_name"].as_str().unwrap_or("") {
        // The whole batch of tool calls, or the whole turn, is over.
        "PostToolBatch" | "Stop" => true,
        "PostToolUse" | "PostToolUseFailure" => {
            entry_input["tool_name"] == event["tool_name"]
                && match entry_input["tool_name"].as_str() {
                    // Answers are added to the input, so compare the questions.
                    Some("AskUserQuestion") => entry_input["tool_input"]["questions"] == event["tool_input"]["questions"],
                    Some("ExitPlanMode") => true,
                    _ => entry_input["tool_input"] == event["tool_input"],
                }
        }
        _ => false,
    }
}

// ---------- the NEXUS side: the socket ----------

/// Off, or no Notch to show it on: leave everything to Claude's own prompt.
fn wanted(db: &crate::db::Db) -> bool {
    let n = crate::settings::Settings::load(db).notch;
    n.enabled && n.claude
}

/// Call after the Notch settings change: gives waiting requests back to Claude if the
/// Notch can't show them any more.
pub fn settings_changed(app: &AppHandle, s: &crate::settings::Settings) {
    if s.notch.enabled && crate::notch::SUPPORTED && s.notch.claude {
        return;
    }
    let all: Vec<Entry> = std::mem::take(&mut *pending());
    if !all.is_empty() {
        for e in all {
            let _ = e.reply.send(Reply::Pass);
        }
        changed(app);
    }
}

pub fn start(app: AppHandle, db: crate::db::Db) {
    let Some(path) = socket_path() else {
        log::warn!("Claude requests are off: XDG_RUNTIME_DIR isn't set");
        return;
    };
    if let Some(p) = waiting_path() {
        let _ = std::fs::remove_file(p);
    }
    tauri::async_runtime::spawn(async move {
        let listener = match bind(&path) {
            Ok(l) => l,
            Err(e) => return log::warn!("Claude requests are off: couldn't open {}: {e}", path.display()),
        };
        loop {
            match listener.accept().await {
                Ok((s, _)) => {
                    let (app, db) = (app.clone(), db.clone());
                    tauri::async_runtime::spawn(async move { serve(app, db, s).await });
                }
                Err(e) => {
                    log::warn!("Claude requests: {e}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    });
}

fn bind(path: &Path) -> std::io::Result<tokio::net::UnixListener> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let dir = path.parent().unwrap_or(Path::new("/"));
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    // NEXUS is single-instance, so a socket that's already there is a leftover.
    let _ = std::fs::remove_file(path);
    tokio::net::UnixListener::bind(path)
}

async fn serve(app: AppHandle, db: crate::db::Db, stream: tokio::net::UnixStream) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let (rd, mut wr) = stream.into_split();
    let mut rd = BufReader::new(rd.take(MAX_MESSAGE));
    let mut line = String::new();
    match tokio::time::timeout(Duration::from_secs(10), rd.read_line(&mut line)).await {
        Ok(Ok(n)) if n > 0 => {}
        _ => return,
    }
    let Ok(mut msg) = serde_json::from_str::<Value>(&line) else { return };
    let input = msg["input"].take();
    let pass = b"{\"pass\":true}\n";
    let event = input["hook_event_name"].as_str().unwrap_or("").to_string();
    if event != "PermissionRequest" {
        if SETTLED_EVENTS.contains(&event.as_str()) {
            let before = pending().len();
            // Dropping an entry closes its reply channel: its hook is told to pass.
            pending().retain(|e| !settled_by(&e.input, &e.agent_id, &input));
            if pending().len() != before {
                changed(&app);
            }
        }
        return;
    }
    if !wanted(&db) {
        let _ = wr.write_all(pass).await;
        return;
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let agent_id = input["agent_id"].as_str().unwrap_or("").to_string();
    let mut req = describe(&input);
    req.id = id;
    if agent_id.is_empty() {
        req.context = last_words(input["transcript_path"].as_str().unwrap_or(""));
    }
    let (updates, scope) = session_updates(&input);
    req.session_scope = scope;
    let (tx, rx) = oneshot::channel();
    pending().push(Entry { req, input, agent_id, session_updates: updates, reply: tx });
    changed(&app);

    let mut other = String::new();
    tokio::select! {
        r = rx => match r {
            Ok(Reply::Output(out, ack)) => {
                let sent = wr.write_all(format!("{}\n", json!({ "output": out })).as_bytes()).await.is_ok();
                let mut back = String::new();
                let ok = sent
                    && matches!(tokio::time::timeout(Duration::from_secs(3), rd.read_line(&mut back)).await, Ok(Ok(n)) if n > 0)
                    && serde_json::from_str::<Value>(&back).is_ok_and(|v| v["delivered"] == true);
                let _ = ack.send(ok);
            }
            Ok(Reply::Pass) | Err(_) => {
                let _ = wr.write_all(pass).await;
            }
        },
        // The hook ended without us: cancelled, timed out, the session closed, or you
        // answered in Claude.
        _ = rd.read_line(&mut other) => {
            pending().retain(|e| e.req.id != id);
            changed(&app);
        }
    }
}

// ---------- decisions ----------

fn output(decision: Value) -> Value {
    json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision } })
}

/// Build Claude's answer for a button. Every "allow" starts here, from a click.
fn decide(input: &Value, session_updates: &[Value], action: &str, answers: Option<&Map<String, Value>>, message: &str) -> Result<Value, String> {
    let tool = input["tool_name"].as_str().unwrap_or("");
    let question = tool == "AskUserQuestion";
    match action {
        "allow" if question => Err("Pick an answer first.".into()),
        // A plan needs its input handed back along with the approval.
        "allow" if tool == "ExitPlanMode" => Ok(output(json!({ "behavior": "allow", "updatedInput": input["tool_input"] }))),
        "allow" => Ok(output(json!({ "behavior": "allow" }))),
        "allow_session" if question || session_updates.is_empty() => Err("This can only be allowed once.".into()),
        "allow_session" => Ok(output(json!({ "behavior": "allow", "updatedPermissions": session_updates }))),
        "deny" => {
            let m = message.trim();
            let m = if m.is_empty() { "The user pressed Don't Allow in the NEXUS Notch. Don't try this another way; ask them what to do instead.".to_string() } else { m.to_string() };
            Ok(output(json!({ "behavior": "deny", "message": m })))
        }
        "answer" if question => {
            let given = answers.ok_or("Pick an answer first.")?;
            let mut a = Map::new();
            for q in input["tool_input"]["questions"].as_array().into_iter().flatten() {
                let name = q["question"].as_str().unwrap_or("");
                match given.get(name).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
                    Some(v) => a.insert(name.to_string(), v.into()),
                    None => return Err("Answer every question first.".into()),
                };
            }
            let mut updated = input["tool_input"].clone();
            updated["answers"] = Value::Object(a);
            Ok(output(json!({ "behavior": "allow", "updatedInput": updated })))
        }
        _ => Err("Unknown answer.".into()),
    }
}

// ---------- Claude Code's settings ----------

fn claude_settings_path() -> Option<PathBuf> {
    let dir = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()).map(PathBuf::from).or_else(|| Some(dirs::home_dir()?.join(".claude")))?;
    Some(dir.join("settings.json"))
}

fn own_path() -> String {
    let p = std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "/usr/bin/nexus".into());
    // After an update the running NEXUS's file was replaced.
    p.trim_end_matches(" (deleted)").to_string()
}

/// The hooks NEXUS adds. The shell checks first, so nothing starts (and Claude behaves as
/// usual) when NEXUS is closed, removed, or has nothing waiting.
fn our_hooks(exe: &str) -> Vec<(&'static str, Value)> {
    let exe = format!("'{}'", exe.replace('\'', r"'\''"));
    let dir = r#""${NEXUS_RUNTIME_DIR:-$XDG_RUNTIME_DIR/nexus}""#;
    let cmd = |test: &str| format!("[ {test} ] && [ -x {exe} ] || exit 0; exec {exe} {ARG}");
    let ask = json!({ "hooks": [{ "type": "command", "command": cmd(&format!("-S {dir}/claude.sock")), "timeout": WAIT_SECS }] });
    let settled = json!({ "hooks": [{ "type": "command", "command": cmd(&format!("-e {dir}/claude.waiting")), "timeout": 10, "async": true }] });
    std::iter::once(("PermissionRequest", ask)).chain(SETTLED_EVENTS.iter().map(|e| (*e, settled.clone()))).collect()
}

fn is_ours(hook: &Value) -> bool {
    hook["command"].as_str().is_some_and(|c| c.ends_with(ARG))
}

/// Take NEXUS's hooks out, leaving everyone else's as they are.
fn remove_ours(settings: &mut Value) {
    let Some(hooks) = settings.get_mut("hooks").and_then(|h| h.as_object_mut()) else { return };
    for groups in hooks.values_mut() {
        if let Some(groups) = groups.as_array_mut() {
            groups.retain_mut(|g| match g["hooks"].as_array_mut() {
                Some(list) if list.iter().any(is_ours) => {
                    list.retain(|h| !is_ours(h));
                    !list.is_empty()
                }
                _ => true,
            });
        }
    }
    hooks.retain(|_, g| !g.as_array().is_some_and(|a| a.is_empty()));
    if hooks.is_empty() {
        settings.as_object_mut().unwrap().shift_remove("hooks");
    }
}

fn add_ours(settings: &mut Value, exe: &str) -> Result<(), String> {
    remove_ours(settings);
    let obj = settings.as_object_mut().ok_or("Claude Code's settings file doesn't look right.")?;
    let hooks = obj.entry("hooks").or_insert_with(|| json!({})).as_object_mut().ok_or("The hooks in Claude Code's settings file don't look right.")?;
    for (event, group) in our_hooks(exe) {
        hooks.entry(event).or_insert_with(|| json!([])).as_array_mut().ok_or("The hooks in Claude Code's settings file don't look right.")?.push(group);
    }
    Ok(())
}

fn read_settings(path: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(path) {
        Ok(t) if t.trim().is_empty() => Ok(json!({})),
        Ok(t) => match serde_json::from_str::<Value>(&t) {
            Ok(v) if v.is_object() => Ok(v),
            _ => Err(format!("{} isn't valid JSON, so NEXUS left it alone. Fix it first.", path.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(format!("Couldn't read {}: {e}", path.display())),
    }
}

/// Replace the file in one step, keeping a copy of the old one next to it.
fn write_settings(path: &Path, v: &Value) -> Result<(), String> {
    let err = |e: std::io::Error| format!("Couldn't save {}: {e}", path.display());
    // Dotfile managers link this file: write the real one, not over the link.
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = real.parent().ok_or("No folder for Claude Code's settings.")?;
    std::fs::create_dir_all(dir).map_err(err)?;
    let tmp = dir.join(format!(".settings.json.nexus-{}", std::process::id()));
    let text = serde_json::to_string_pretty(v).map_err(|e| e.to_string())? + "\n";
    let r = (|| {
        std::fs::write(&tmp, text)?;
        if let Ok(m) = std::fs::metadata(&real) {
            std::fs::copy(&real, dir.join("settings.json.before-nexus"))?;
            std::fs::set_permissions(&tmp, m.permissions())?;
        }
        std::fs::rename(&tmp, &real)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r.map_err(err)
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Status {
    /// Claude Code's settings file has NEXUS's hooks, up to date.
    pub connected: bool,
    /// They're there, but from another NEXUS version or place.
    pub outdated: bool,
    /// `disableAllHooks` is set, so Claude ignores them.
    pub hooks_off: bool,
    pub claude_found: bool,
    pub path: String,
    pub waiting: usize,
    pub error: String,
}

fn status_of(settings: &Value, exe: &str) -> (bool, bool) {
    let groups = |e: &str| settings["hooks"][e].as_array().cloned().unwrap_or_default();
    let connected = our_hooks(exe).iter().all(|(e, g)| groups(e).contains(g));
    let any = settings["hooks"].as_object().is_some_and(|h| h.values().filter_map(|g| g.as_array()).flatten().filter_map(|g| g["hooks"].as_array()).flatten().any(is_ours));
    (connected, any && !connected)
}

pub mod commands {
    use super::*;

    type R<T> = Result<T, String>;

    #[tauri::command]
    pub fn claude_pending() -> Vec<Request> {
        list()
    }

    /// A button on the card. `action`: "allow" | "allow_session" | "deny" | "answer", or
    /// "dismiss" to decide in Claude instead (nothing is sent).
    #[tauri::command]
    pub async fn claude_respond(app: AppHandle, id: u64, action: String, answers: Option<Map<String, Value>>, message: Option<String>) -> R<()> {
        let gone = "Claude isn't waiting for this any more.";
        let (entry, out) = {
            let mut p = pending();
            let i = p.iter().position(|e| e.req.id == id).ok_or(gone)?;
            let out = match action.as_str() {
                "dismiss" => None,
                a => Some(decide(&p[i].input, &p[i].session_updates, a, answers.as_ref(), message.as_deref().unwrap_or(""))?),
            };
            // Taken out of the list first: a second click can't answer twice.
            (p.remove(i), out)
        };
        let result = match out {
            None => {
                let _ = entry.reply.send(Reply::Pass);
                Ok(())
            }
            Some(out) => {
                let (tx, rx) = oneshot::channel();
                let sent = entry.reply.send(Reply::Output(out, tx)).is_ok();
                if sent && tokio::time::timeout(Duration::from_secs(4), rx).await.is_ok_and(|r| r == Ok(true)) {
                    Ok(())
                } else {
                    Err("That didn't reach Claude. Answer in Claude instead.".to_string())
                }
            }
        };
        changed(&app);
        result
    }

    #[tauri::command]
    pub fn claude_status() -> Status {
        let Some(path) = claude_settings_path() else { return Status { error: "No home folder.".into(), ..Default::default() } };
        let mut st = Status {
            path: path.to_string_lossy().to_string(),
            claude_found: crate::desktop::which("claude") || path.parent().is_some_and(|d| d.exists()),
            waiting: pending().len(),
            ..Default::default()
        };
        match read_settings(&path) {
            Ok(v) => {
                (st.connected, st.outdated) = status_of(&v, &own_path());
                st.hooks_off = v["disableAllHooks"] == true;
            }
            Err(e) => st.error = e,
        }
        st
    }

    /// Add (or take out) NEXUS's hooks in Claude Code's settings. Only from the button.
    #[tauri::command]
    pub fn claude_connect(on: bool) -> R<Status> {
        let path = claude_settings_path().ok_or("No home folder.")?;
        let mut v = read_settings(&path)?;
        if on {
            add_ours(&mut v, &own_path())?;
        } else {
            remove_ours(&mut v);
        }
        write_settings(&path, &v)?;
        Ok(claude_status())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bash(cmd: &str, suggestions: Value) -> Value {
        json!({ "session_id": "s1", "cwd": "/home/me/proj", "hook_event_name": "PermissionRequest", "tool_name": "Bash",
            "tool_input": { "command": cmd, "description": "Do it" }, "permission_suggestions": suggestions })
    }

    #[test]
    fn describes_requests() {
        let r = describe(&bash("rm -rf build", Value::Null));
        assert_eq!((r.kind.as_str(), r.command.as_str(), r.description.as_str(), r.project.as_str()), ("permission", "rm -rf build", "Do it", "proj"));
        let r = describe(&json!({ "tool_name": "Edit", "tool_input": { "file_path": "/a/b.rs", "old_string": "x", "new_string": "y" } }));
        assert_eq!(r.file, "/a/b.rs");
        assert_eq!(r.changes, vec![Change { old: "x".into(), new: "y".into() }]);
        let r = describe(&json!({ "tool_name": "mcp__files__read_all", "tool_input": { "a": 1 } }));
        assert_eq!(r.title, "Use read all from files");
        assert!(r.details.contains("\"a\": 1"));
        assert_eq!(describe(&json!({ "tool_name": "AskUserQuestion", "tool_input": { "questions": [] } })).kind, "question");
        // Nothing can hide in the text, and long text says it's cut.
        let r = describe(&bash("echo \u{202E}hi\u{200B}\r", Value::Null));
        assert_eq!(r.command, "echo ⟨U+202E⟩hi⟨U+200B⟩⟨U+000D⟩");
        assert!(describe(&bash(&"x".repeat(MAX_TEXT + 1), Value::Null)).cut);
        // Broken input must not panic.
        describe(&Value::Null);
    }

    #[test]
    fn session_rules_stay_in_the_session_and_narrow() {
        let sug = json!([
            { "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "npm run build" }], "behavior": "allow", "destination": "localSettings" },
            { "type": "setMode", "mode": "acceptEdits", "destination": "session" },
            { "type": "setMode", "mode": "bypassPermissions", "destination": "session" }
        ]);
        let (u, w) = session_updates(&bash("npm run build", sug));
        assert_eq!(u.len(), 1, "a command never switches the mode");
        assert_eq!(u[0]["destination"], "session");
        assert_eq!(w, "Bash: npm run build");

        // Only a folder is suggested: add the exact command too.
        let (u, w) = session_updates(&bash("touch /x/a", json!([{ "type": "addDirectories", "directories": ["/x"], "destination": "localSettings" }])));
        assert!(u.iter().all(|u| u["destination"] == "session"));
        assert_eq!(u[1]["rules"][0]["ruleContent"], "touch /x/a");
        assert_eq!(w, "this exact command · files in /x");

        // A star would be a wildcard, so there's no exact rule.
        assert!(session_updates(&bash("rm *.log", Value::Null)).0.is_empty());

        let edit = json!({ "tool_name": "Write", "tool_input": {}, "permission_suggestions": [{ "type": "setMode", "mode": "acceptEdits", "destination": "session" }] });
        assert_eq!(session_updates(&edit).0.len(), 1);
        let bypass = json!({ "tool_name": "Write", "tool_input": {}, "permission_suggestions": [{ "type": "setMode", "mode": "bypassPermissions", "destination": "session" }] });
        assert!(session_updates(&bypass).0.is_empty());
        let web = json!({ "tool_name": "WebFetch", "tool_input": { "url": "https://kde.org/a?b" } });
        assert_eq!(session_updates(&web).0[0]["rules"][0]["ruleContent"], "domain:kde.org");
        assert!(session_updates(&json!({ "tool_name": "ExitPlanMode", "tool_input": {} })).0.is_empty());
    }

    #[test]
    fn decisions() {
        let i = bash("ls", Value::Null);
        let d = |i: &Value, u: &[Value], a: &str, m: &str| decide(i, u, a, None, m).map(|v| v["hookSpecificOutput"]["decision"].clone());
        assert_eq!(d(&i, &[], "allow", "").unwrap(), json!({ "behavior": "allow" }));
        assert!(d(&i, &[], "allow_session", "").is_err());
        assert_eq!(d(&i, &[json!(1)], "allow_session", "").unwrap()["updatedPermissions"], json!([1]));
        assert_eq!(d(&i, &[], "deny", " no ").unwrap(), json!({ "behavior": "deny", "message": "no" }));
        assert!(d(&i, &[], "deny", "").unwrap()["message"].as_str().unwrap().contains("Don't Allow"));
        for bad in ["", "dismiss", "answer", "yes"] {
            assert!(d(&i, &[], bad, "").is_err());
        }
        let q = json!({ "tool_name": "AskUserQuestion", "tool_input": { "questions": [{ "question": "A?" }, { "question": "B?" }], "keep": 1 } });
        assert!(d(&q, &[], "allow", "").is_err(), "a question is never just allowed");
        let one = json!({ "A?": "x" });
        assert!(decide(&q, &[], "answer", one.as_object(), "").is_err());
        let both = json!({ "A?": "x", "B?": "y, z", "C?": "no" });
        let out = decide(&q, &[], "answer", both.as_object(), "").unwrap();
        let u = &out["hookSpecificOutput"]["decision"]["updatedInput"];
        assert_eq!(u["answers"], json!({ "A?": "x", "B?": "y, z" }));
        assert_eq!(u["keep"], 1);
    }

    #[test]
    fn settled_elsewhere() {
        let i = bash("make", Value::Null);
        let ev = |name: &str, s: &str, cmd: &str| json!({ "hook_event_name": name, "session_id": s, "tool_name": "Bash", "tool_input": { "description": "Do it", "command": cmd } });
        assert!(settled_by(&i, "", &ev("PostToolUse", "s1", "make")));
        assert!(!settled_by(&i, "", &ev("PostToolUse", "s1", "ls")));
        assert!(!settled_by(&i, "", &ev("PostToolUse", "s2", "make")));
        assert!(settled_by(&i, "", &ev("Stop", "s1", "")));
        assert!(!settled_by(&i, "agent", &ev("Stop", "s1", "")), "a subagent keeps its request");
        let q = json!({ "session_id": "s1", "tool_name": "AskUserQuestion", "tool_input": { "questions": [1] } });
        assert!(settled_by(&q, "", &json!({ "hook_event_name": "PostToolUse", "session_id": "s1", "tool_name": "AskUserQuestion", "tool_input": { "questions": [1], "answers": {} } })));
    }

    #[test]
    fn finds_the_running_command() {
        assert!(runs_command("/usr/bin/zsh\0-c\0source x && eval 'echo '\"'\"'hi'\"'\"' && make' && pwd", "echo 'hi' && make"));
        assert!(!runs_command("/usr/bin/zsh\0-c\0eval 'echo no'", "make"));
        assert_eq!(parse_stat("12 (a ) b) S 7 1 1 0 -1 4 0 0 0 0 0 0 0 0 20 0 1 0 999 5 5"), Some((7, 999)));
        assert_ne!(process_start("self"), u64::MAX);
    }

    #[test]
    fn transcript_words() {
        let t = r#"{"type":"user","message":{"content":"old"}}
{"type":"assistant","message":{"content":[{"type":"text","text":"I'll clean up first."}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use"}]}}
{"type":"user","message":{"content":[{"type":"tool_result"}]}}
not json"#;
        assert_eq!(words_from_transcript(t), "I'll clean up first.");
        assert_eq!(words_from_transcript(&format!("{t}\n{}", r#"{"type":"user","message":{"content":"new"}}"#)), "");
        assert_eq!(words_from_transcript(""), "");
    }

    #[test]
    fn connects_without_touching_other_settings() {
        let before = json!({ "theme": "auto", "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "mine" }] }], "Other": [] }, "z": 1 });
        let mut v = before.clone();
        add_ours(&mut v, "/usr/bin/nexus").unwrap();
        assert_eq!(status_of(&v, "/usr/bin/nexus"), (true, false));
        assert_eq!(status_of(&v, "/opt/it's/nexus"), (false, true));
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 2);
        let once = v.clone();
        add_ours(&mut v, "/usr/bin/nexus").unwrap();
        assert_eq!(v, once, "connecting twice changes nothing");
        assert_eq!(v.as_object().unwrap().keys().collect::<Vec<_>>(), ["theme", "hooks", "z"]);
        remove_ours(&mut v);
        assert_eq!(v["hooks"], json!({ "Stop": before["hooks"]["Stop"] }));
        let mut empty = json!({ "a": 1 });
        add_ours(&mut empty, "/x").unwrap();
        remove_ours(&mut empty);
        assert_eq!(empty, json!({ "a": 1 }));

        let d = std::env::temp_dir().join(format!("nexus-claude-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("settings.json");
        std::fs::write(&p, "{ broken").unwrap();
        assert!(read_settings(&p).is_err());
        write_settings(&p, &empty).unwrap();
        assert_eq!(read_settings(&p).unwrap(), empty);
        assert_eq!(std::fs::read_to_string(d.join("settings.json.before-nexus")).unwrap(), "{ broken");
        let _ = std::fs::remove_dir_all(&d);
    }
}
