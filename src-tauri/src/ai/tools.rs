//! Tools the AI can call, like the Ollama app's web search or Alpaca's tools.
//!
//! Each tool is built on something NEXUS already has (its file index, system
//! monitor, clipboard history, media controls) or on a plain web request. Which
//! tools a chat may use is chosen per chat; "Run command" always asks you first.

use super::providers::ToolDef;
use crate::commands::AppState;
use crate::settings::Settings;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::oneshot;

pub const ALL: &[&str] = &["web_search", "web_fetch", "current_datetime", "system_info", "media", "search_files", "clipboard_history", "run_command"];

#[derive(Serialize, Clone, Debug)]
pub struct ToolInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Sends something from this computer (file names, clipboard) to the AI provider.
    pub private: bool,
    pub asks_first: bool,
}

pub fn info() -> Vec<ToolInfo> {
    vec![
        ToolInfo { id: "web_search", name: "Web search", description: "Search the web for current information", private: false, asks_first: false },
        ToolInfo { id: "web_fetch", name: "Read web pages", description: "Open a web address and read its text", private: false, asks_first: false },
        ToolInfo { id: "current_datetime", name: "Date and time", description: "Today's date, the time and your time zone", private: false, asks_first: false },
        ToolInfo { id: "system_info", name: "System info", description: "CPU, memory, disks, battery, GPU and OS from the System Monitor", private: false, asks_first: false },
        ToolInfo { id: "media", name: "Music", description: "See what's playing and play, pause or skip", private: false, asks_first: false },
        ToolInfo { id: "search_files", name: "Find files", description: "Search file and folder names in your home folder", private: true, asks_first: false },
        ToolInfo { id: "clipboard_history", name: "Clipboard history", description: "Read your recent NEXUS clipboard history", private: true, asks_first: false },
        ToolInfo { id: "run_command", name: "Run commands", description: "Run a terminal command, only after you click Run", private: true, asks_first: true },
    ]
}

pub fn defs(enabled: &[String]) -> Vec<ToolDef> {
    let all = [
        ToolDef {
            name: "web_search",
            description: "Search the web. Use it for current events, facts you're unsure about, prices, versions, documentation. Returns titles, URLs and snippets; use web_fetch to read a result.",
            parameters: json!({"type": "object", "properties": {"query": {"type": "string", "description": "What to search for"}, "max_results": {"type": "integer", "description": "1-10, default 5"}}, "required": ["query"]}),
        },
        ToolDef {
            name: "web_fetch",
            description: "Open a web page (http or https URL) and return its readable text.",
            parameters: json!({"type": "object", "properties": {"url": {"type": "string", "description": "The full URL"}}, "required": ["url"]}),
        },
        ToolDef {
            name: "current_datetime",
            description: "Get the user's current local date, time, weekday and time zone.",
            parameters: json!({"type": "object", "properties": {}}),
        },
        ToolDef {
            name: "system_info",
            description: "Get live information about the user's computer: OS, kernel, CPU and its usage, memory, disks, GPU, battery, network, uptime.",
            parameters: json!({"type": "object", "properties": {}}),
        },
        ToolDef {
            name: "media",
            description: "See what music or video is playing on the user's computer, or control it.",
            parameters: json!({"type": "object", "properties": {"action": {"type": "string", "enum": ["status", "play_pause", "play", "pause", "next", "previous"], "description": "Default: status"}}}),
        },
        ToolDef {
            name: "search_files",
            description: "Search the names of files and folders in the user's home folder. Returns matching paths.",
            parameters: json!({"type": "object", "properties": {"query": {"type": "string", "description": "Part of a file or folder name"}}, "required": ["query"]}),
        },
        ToolDef {
            name: "clipboard_history",
            description: "Read the most recent items the user copied (newest first).",
            parameters: json!({"type": "object", "properties": {"limit": {"type": "integer", "description": "1-20, default 5"}}}),
        },
        ToolDef {
            name: "run_command",
            description: "Run a shell command on the user's Linux computer (Arch/CachyOS, KDE Plasma) and get its output. The user must approve every command, so explain why you need it. Prefer read-only commands.",
            parameters: json!({"type": "object", "properties": {"command": {"type": "string", "description": "The command, run with sh -c"}}, "required": ["command"]}),
        },
    ];
    all.into_iter().filter(|d| enabled.iter().any(|e| e == d.name)).collect()
}

fn arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(|v| v.as_str()).unwrap_or("").trim()
}

fn quote(s: &str) -> String {
    let s: String = s.chars().take(60).collect();
    format!("“{s}”")
}

/// What the chat shows while a tool runs.
pub fn label(name: &str, args: &Value) -> String {
    match name {
        "web_search" => format!("Searching the web for {}", quote(arg(args, "query"))),
        "web_fetch" => format!("Reading {}", reqwest::Url::parse(arg(args, "url")).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_else(|| arg(args, "url").chars().take(60).collect())),
        "current_datetime" => "Checking the date and time".into(),
        "system_info" => "Checking your system".into(),
        "media" => match arg(args, "action") {
            "" | "status" => "Checking what's playing".into(),
            "next" => "Skipping to the next track".into(),
            "previous" => "Going back a track".into(),
            _ => "Playing / pausing music".into(),
        },
        "search_files" => format!("Searching your files for {}", quote(arg(args, "query"))),
        "clipboard_history" => "Reading your clipboard history".into(),
        "run_command" => format!("Running `{}`", arg(args, "command").chars().take(80).collect::<String>()),
        other => format!("Using {other}"),
    }
}

// ---------- confirmations (Run command) ----------

static PENDING: Mutex<Option<HashMap<String, oneshot::Sender<bool>>>> = Mutex::new(None);

pub fn confirm_answer(id: &str, allow: bool) -> bool {
    let tx = PENDING.lock().unwrap().get_or_insert_with(HashMap::new).remove(id);
    tx.map(|t| t.send(allow).is_ok()).unwrap_or(false)
}

fn confirm_wait(id: &str) -> oneshot::Receiver<bool> {
    let (tx, rx) = oneshot::channel();
    PENDING.lock().unwrap().get_or_insert_with(HashMap::new).insert(id.to_string(), tx);
    rx
}

// ---------- running a tool ----------

pub struct Ctx<'a> {
    pub st: &'a AppState,
    pub settings: &'a Settings,
    /// Ask the user (the chat shows Run / Don't run). Returns the confirmation id.
    pub ask: &'a (dyn Fn(&str, &str, &str) + Send + Sync),
}

/// Run one tool call. Ok is what the model sees; Err is shown to the model as an error too.
pub async fn run(ctx: &Ctx<'_>, call_id: &str, name: &str, args: &Value) -> Result<String, String> {
    match name {
        "web_search" => web_search(ctx.settings, arg(args, "query"), args.get("max_results").and_then(|v| v.as_u64()).unwrap_or(5).clamp(1, 10) as usize).await,
        "web_fetch" => web_fetch(ctx.settings, arg(args, "url")).await,
        "current_datetime" => Ok(datetime()),
        "system_info" => system_info(ctx.st),
        "media" => media(arg(args, "action")).await,
        "search_files" => {
            if !ctx.settings.search.files {
                return Err("File search is turned off in NEXUS Settings → Nexus Search.".into());
            }
            let q = arg(args, "query").to_string();
            if q.is_empty() {
                return Err("Give a name to search for.".into());
            }
            ctx.st.files.refresh(false);
            let files = ctx.st.files.clone();
            let hits = tokio::task::spawn_blocking(move || files.query(&q, 15)).await.map_err(|e| e.to_string())?;
            if hits.is_empty() {
                return Ok("No matching files or folders.".into());
            }
            Ok(hits.iter().map(|h| format!("{}{}", h.path, if h.is_dir { "/" } else { "" })).collect::<Vec<_>>().join("\n"))
        }
        "clipboard_history" => {
            let n = args.get("limit").and_then(|v| v.as_i64()).unwrap_or(5).clamp(1, 20);
            let clips = crate::clipboard::list(&ctx.st.db, "", n).map_err(|e| e.to_string())?;
            if clips.is_empty() {
                return Ok("The clipboard history is empty.".into());
            }
            Ok(clips.iter().enumerate().map(|(i, c)| format!("{}. {}", i + 1, c.content.chars().take(1500).collect::<String>())).collect::<Vec<_>>().join("\n\n"))
        }
        "run_command" => {
            let cmd = arg(args, "command").to_string();
            if cmd.is_empty() {
                return Err("No command given.".into());
            }
            let rx = confirm_wait(call_id);
            (ctx.ask)(call_id, "Run this command?", &cmd);
            match tokio::time::timeout(Duration::from_secs(600), rx).await {
                Ok(Ok(true)) => {}
                Ok(Ok(false)) => return Err("The user chose not to run this command.".into()),
                _ => {
                    confirm_answer(call_id, false);
                    return Err("The user didn't approve the command in time.".into());
                }
            }
            let (ok, out) = crate::desktop::run_shell(&cmd, 120).await;
            let out = if out.trim().is_empty() { "(no output)".to_string() } else { out };
            if ok {
                Ok(out)
            } else {
                Err(format!("The command failed:\n{out}"))
            }
        }
        other => Err(format!("Unknown tool {other}")),
    }
}

/// One line for the chat after a tool finished.
pub fn summary(name: &str, result: &Result<String, String>) -> String {
    match result {
        Err(e) => e.lines().next().unwrap_or("Failed").chars().take(140).collect(),
        Ok(out) => match name {
            "web_search" => {
                let n = out.lines().filter(|l| l.starts_with(|c: char| c.is_ascii_digit())).count();
                format!("{n} result{}", if n == 1 { "" } else { "s" })
            }
            "web_fetch" => format!("Read {} characters", out.chars().count()),
            "search_files" => {
                let n = if out.starts_with("No matching") { 0 } else { out.lines().count() };
                format!("{n} match{}", if n == 1 { "" } else { "es" })
            }
            "run_command" => "Done".into(),
            _ => out.lines().next().unwrap_or("").chars().take(120).collect(),
        },
    }
}

fn datetime() -> String {
    let now = chrono::Local::now();
    let tz = std::env::var("TZ").ok().filter(|s| !s.is_empty()).or_else(|| {
        std::fs::read_link("/etc/localtime").ok().and_then(|p| {
            let s = p.to_string_lossy().to_string();
            s.split("zoneinfo/").nth(1).map(String::from)
        })
    });
    format!(
        "{} (UTC{}){}\nISO 8601: {}",
        now.format("%A %-d %B %Y, %H:%M:%S"),
        now.format("%:z"),
        tz.map(|t| format!(", time zone {t}")).unwrap_or_default(),
        now.to_rfc3339()
    )
}

fn system_info(st: &AppState) -> Result<String, String> {
    let s = st.sysmon.snapshot()?;
    let gb = |b: u64| format!("{:.1} GB", b as f64 / 1_073_741_824.0);
    let mut out = vec![
        format!("Computer: {} · {} · kernel {}", s.hostname, s.os, s.kernel),
        format!("Uptime: {} h {} min", s.uptime / 3600, (s.uptime % 3600) / 60),
        format!("CPU: {} ({} threads) at {:.0}% use, load {:.2} {:.2} {:.2}", s.cpu_name, s.cores.len(), s.cpu, s.load[0], s.load[1], s.load[2]),
        format!("Memory: {} of {} used; swap {} of {}", gb(s.mem_used), gb(s.mem_total), gb(s.swap_used), gb(s.swap_total)),
    ];
    for g in &s.gpus {
        out.push(format!(
            "GPU: {}{}{}",
            g.name,
            g.busy.map(|b| format!(", {b:.0}% busy")).unwrap_or_default(),
            match (g.vram_used, g.vram_total) {
                (Some(u), Some(t)) => format!(", VRAM {} of {}", gb(u), gb(t)),
                _ => String::new(),
            }
        ));
    }
    for d in &s.disks {
        out.push(format!("Disk {} ({}): {} of {} used", d.mount, d.fs, gb(d.used), gb(d.total)));
    }
    match &s.battery {
        Some(b) => out.push(format!("Battery: {:.0}%, {}", b.percent, b.status)),
        None => out.push("Battery: none (desktop)".into()),
    }
    if let Some(t) = s.temps.iter().max_by(|a, b| a.celsius.total_cmp(&b.celsius)) {
        out.push(format!("Hottest sensor: {} {:.0} °C", t.label, t.celsius));
    }
    out.push(format!("Network now: ↓ {} KB/s ↑ {} KB/s", s.net_rx / 1024, s.net_tx / 1024));
    Ok(out.join("\n"))
}

async fn media(action: &str) -> Result<String, String> {
    let cur = crate::media::current().await?;
    let Some(m) = cur else { return Ok("Nothing is playing (no media player is open).".into()) };
    if !(action.is_empty() || action == "status") {
        crate::media::control(&m.player, action, 0).await?;
        tokio::time::sleep(Duration::from_millis(400)).await;
        let after = crate::media::current().await?.unwrap_or(m);
        return Ok(format!("Done. {}: {} – {} ({})", after.identity, after.artist, after.title, after.status));
    }
    Ok(format!(
        "{} in {}: “{}” by {}{} ({}{})",
        m.status,
        m.identity,
        m.title,
        if m.artist.is_empty() { "unknown artist" } else { &m.artist },
        if m.album.is_empty() { String::new() } else { format!(", album {}", m.album) },
        fmt_us(m.position_us),
        if m.length_us > 0 { format!(" of {}", fmt_us(m.length_us)) } else { String::new() }
    ))
}

fn fmt_us(us: i64) -> String {
    let s = (us.max(0) / 1_000_000) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

// ---------- the web ----------

const UA: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";

fn http(allow_local: bool) -> Result<reqwest::Client, String> {
    let policy = reqwest::redirect::Policy::custom(move |a| {
        if a.previous().len() > 5 {
            a.error("too many redirects")
        } else if !allow_local && a.url().host_str().map(is_local_name).unwrap_or(true) {
            a.error("redirected to a local address")
        } else {
            a.follow()
        }
    });
    reqwest::Client::builder()
        .user_agent(UA)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(25))
        .redirect(policy)
        .build()
        .map_err(|e| e.to_string())
}

/// Names and literal IPs that point at this computer or the local network.
pub fn is_local_name(host: &str) -> bool {
    let h = host.trim_matches(|c| c == '[' || c == ']').to_ascii_lowercase();
    if h == "localhost" || h.ends_with(".localhost") || h.ends_with(".local") || h.ends_with(".lan") || h.ends_with(".internal") || h.ends_with(".home.arpa") {
        return true;
    }
    h.parse::<std::net::IpAddr>().map(is_local_ip).unwrap_or(false)
}

pub fn is_local_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v) => v.is_loopback() || v.is_private() || v.is_link_local() || v.is_unspecified() || v.is_broadcast() || v.octets()[0] == 100 && (v.octets()[1] & 0xC0) == 64,
        std::net::IpAddr::V6(v) => {
            v.is_loopback() || v.is_unspecified() || (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80 || v.to_ipv4_mapped().map(|m| is_local_ip(m.into())).unwrap_or(false)
        }
    }
}

async fn check_url(url: &str, allow_local: bool) -> Result<reqwest::Url, String> {
    let u = reqwest::Url::parse(url.trim()).map_err(|_| format!("Not a valid web address: {url}"))?;
    if u.scheme() != "http" && u.scheme() != "https" {
        return Err("Only http and https addresses can be read.".into());
    }
    let host = u.host_str().ok_or("The address has no host.")?.to_string();
    if !allow_local {
        if is_local_name(&host) {
            return Err("That address is on this computer or the local network; reading it is turned off (Settings → AI providers → Tools).".into());
        }
        let port = u.port_or_known_default().unwrap_or(443);
        if let Ok(addrs) = tokio::net::lookup_host((host.as_str(), port)).await {
            if addrs.into_iter().any(|a| is_local_ip(a.ip())) {
                return Err("That name points to the local network; reading it is turned off (Settings → AI providers → Tools).".into());
            }
        }
    }
    Ok(u)
}

pub fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else if b == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn urldecode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() => {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'?'));
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

pub struct Hit {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

fn format_hits(hits: &[Hit]) -> String {
    if hits.is_empty() {
        return "No results.".into();
    }
    hits.iter().enumerate().map(|(i, h)| format!("{}. {}\n{}\n{}", i + 1, h.title, h.url, h.snippet)).collect::<Vec<_>>().join("\n\n")
}

async fn web_search(s: &Settings, query: &str, max: usize) -> Result<String, String> {
    if query.is_empty() {
        return Err("Give something to search for.".into());
    }
    let t = &s.ai.tools;
    let hits = match t.search_engine.as_str() {
        "searxng" => {
            let base = t.searxng_url.trim().trim_end_matches('/');
            if base.is_empty() {
                return Err("Set your SearXNG address in Settings → AI providers → Tools.".into());
            }
            let c = http(true)?;
            let v: Value = c.get(format!("{base}/search?q={}&format=json", urlencode(query))).send().await.map_err(|e| e.to_string())?.error_for_status().map_err(|e| format!("SearXNG: {e} (is the JSON format enabled on your instance?)"))?.json().await.map_err(|e| e.to_string())?;
            v["results"].as_array().map(|a| a.iter().map(|r| Hit { title: r["title"].as_str().unwrap_or("").into(), url: r["url"].as_str().unwrap_or("").into(), snippet: r["content"].as_str().unwrap_or("").into() }).collect()).unwrap_or_default()
        }
        "ollama" => {
            let key = ollama_key().await?;
            let c = http(false)?;
            let v: Value = c
                .post("https://ollama.com/api/web_search")
                .bearer_auth(key)
                .json(&json!({"query": query, "max_results": max}))
                .send()
                .await
                .map_err(|e| e.to_string())?
                .error_for_status()
                .map_err(|e| format!("Ollama web search: {e}"))?
                .json()
                .await
                .map_err(|e| e.to_string())?;
            v["results"].as_array().map(|a| a.iter().map(|r| Hit { title: r["title"].as_str().unwrap_or("").into(), url: r["url"].as_str().unwrap_or("").into(), snippet: r["content"].as_str().unwrap_or("").chars().take(600).collect() }).collect()).unwrap_or_default()
        }
        _ => {
            let c = http(false)?;
            let html = c
                .post("https://html.duckduckgo.com/html/")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(format!("q={}&kl=wt-wt", urlencode(query)))
                .send()
                .await
                .map_err(|e| format!("DuckDuckGo: {e}"))?
                .text()
                .await
                .map_err(|e| e.to_string())?;
            let hits = parse_ddg(&html);
            if hits.is_empty() && html.contains("anomaly") {
                return Err("DuckDuckGo asked for a check this time. Try again later, or pick SearXNG or Ollama web search in Settings → AI providers → Tools.".into());
            }
            hits
        }
    };
    Ok(format_hits(&hits.into_iter().filter(|h| !h.url.is_empty()).take(max).collect::<Vec<_>>()))
}

async fn ollama_key() -> Result<String, String> {
    tokio::task::spawn_blocking(|| crate::secrets::get("ollama_web"))
        .await
        .map_err(|e| e.to_string())??
        .ok_or_else(|| "Add your ollama.com API key in Settings → AI providers → Tools to use Ollama web search.".to_string())
}

/// Results from DuckDuckGo's HTML page (no account or key needed).
pub fn parse_ddg(html: &str) -> Vec<Hit> {
    let mut hits = vec![];
    for block in html.split("result__body").skip(1) {
        // Stop at the next result, so its markup (ad badges, links) doesn't bleed in.
        let block = block.split("<div class=\"result").next().unwrap_or(block);
        if block.contains("badge--ad") {
            continue;
        }
        let Some(a) = block.find("class=\"result__a\"") else { continue };
        let tag_start = block[..a].rfind("<a").unwrap_or(a);
        let tag_end = block[a..].find('>').map(|i| a + i).unwrap_or(a);
        let tag = &block[tag_start..tag_end];
        let href = tag.split("href=\"").nth(1).and_then(|r| r.split('"').next()).unwrap_or("");
        let href = href.replace("&amp;", "&");
        let url = if let Some(q) = href.split("uddg=").nth(1) { urldecode(q.split('&').next().unwrap_or("")) } else if href.starts_with("//") { format!("https:{href}") } else { href.to_string() };
        if url.contains("duckduckgo.com/y.js") {
            continue;
        }
        let title_html = block[tag_end + 1..].split("</a>").next().unwrap_or("");
        let snippet_html = block
            .split("class=\"result__snippet\"")
            .nth(1)
            .and_then(|r| r.split_once('>'))
            .map(|(_, r)| r.split("</a>").next().unwrap_or("").split("</div>").next().unwrap_or(""))
            .unwrap_or("");
        hits.push(Hit { title: html_to_text(title_html).0, url, snippet: html_to_text(snippet_html).0 });
    }
    hits
}

async fn web_fetch(s: &Settings, url: &str) -> Result<String, String> {
    if url.is_empty() {
        return Err("Give a URL to read.".into());
    }
    if s.ai.tools.search_engine == "ollama" {
        if let Ok(key) = ollama_key().await {
            let c = http(false)?;
            if let Ok(r) = c.post("https://ollama.com/api/web_fetch").bearer_auth(key).json(&json!({"url": url})).send().await {
                if let Ok(v) = r.error_for_status().map_err(|e| e.to_string()) {
                    if let Ok(v) = v.json::<Value>().await {
                        let text: String = v["content"].as_str().unwrap_or("").chars().take(14_000).collect();
                        return Ok(format!("Title: {}\nURL: {url}\n\n{text}", v["title"].as_str().unwrap_or("")));
                    }
                }
            }
        }
    }
    let allow_local = s.ai.tools.allow_local_urls;
    let u = check_url(url, allow_local).await?;
    let c = http(allow_local)?;
    let resp = c.get(u.clone()).header("accept", "text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.5").send().await.map_err(|e| format!("Couldn't open {u}: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("{u} answered {status}"));
    }
    let ctype = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    if ctype.contains("pdf") || ctype.starts_with("image/") || ctype.starts_with("video/") || ctype.starts_with("audio/") || ctype.contains("octet-stream") {
        return Err(format!("{u} is a {ctype} file, not a page NEXUS can read."));
    }
    let mut body = Vec::new();
    let mut stream = resp.bytes_stream();
    use futures_util::StreamExt;
    while let Some(chunk) = stream.next().await {
        body.extend_from_slice(&chunk.map_err(|e| e.to_string())?);
        if body.len() > 3_000_000 {
            break;
        }
    }
    let raw = String::from_utf8_lossy(&body);
    let (text, title) = if ctype.contains("html") || raw.trim_start().starts_with('<') { html_to_text(&raw) } else { (raw.to_string(), String::new()) };
    let text: String = text.chars().take(14_000).collect();
    Ok(format!("Title: {title}\nURL: {u}\n\n{text}"))
}

/// Readable text (and the <title>) from HTML: scripts, styles and markup removed.
pub fn html_to_text(html: &str) -> (String, String) {
    let lower = html.to_ascii_lowercase();
    let title = lower
        .find("<title")
        .and_then(|i| lower[i..].find('>').map(|j| i + j + 1))
        .and_then(|s| lower[s..].find("</title>").map(|e| (s, s + e)))
        .map(|(s, e)| decode_entities(html[s..e].trim()))
        .unwrap_or_default();
    let mut out = String::with_capacity(html.len() / 3);
    let bytes = html.as_bytes();
    let mut i = 0;
    const SKIP: [&str; 6] = ["script", "style", "noscript", "svg", "template", "head"];
    const BLOCK: [&str; 18] = ["p", "div", "br", "li", "tr", "h1", "h2", "h3", "h4", "h5", "h6", "section", "article", "header", "footer", "pre", "blockquote", "table"];
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let rest = &lower[i + 1..];
            let closing = rest.starts_with('/');
            let name: String = rest.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            if rest.starts_with("!--") {
                i = lower[i..].find("-->").map(|e| i + e + 3).unwrap_or(bytes.len());
                continue;
            }
            if !closing && SKIP.contains(&name.as_str()) {
                let end = format!("</{name}");
                i = lower[i..].find(&end).map(|e| i + e).and_then(|e| lower[e..].find('>').map(|g| e + g + 1)).unwrap_or(bytes.len());
                continue;
            }
            if BLOCK.contains(&name.as_str()) {
                out.push('\n');
            } else if name == "td" || name == "th" {
                out.push(' ');
            }
            i = lower[i..].find('>').map(|e| i + e + 1).unwrap_or(bytes.len());
            continue;
        }
        let next = lower[i..].find('<').map(|e| i + e).unwrap_or(bytes.len());
        out.push_str(&html[i..next]);
        i = next;
    }
    let text = decode_entities(&out);
    let mut lines: Vec<String> = vec![];
    for l in text.lines() {
        let l = l.split_whitespace().collect::<Vec<_>>().join(" ");
        if l.is_empty() {
            if lines.last().map(|x| !x.is_empty()).unwrap_or(false) {
                lines.push(String::new());
            }
        } else {
            lines.push(l);
        }
    }
    (lines.join("\n").trim().to_string(), title)
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.find(';').filter(|e| *e <= 10);
        let Some(e) = end else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..e];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            "ndash" => Some('–'),
            "mdash" => Some('—'),
            "hellip" => Some('…'),
            "rsquo" => Some('’'),
            "lsquo" => Some('‘'),
            "rdquo" => Some('”'),
            "ldquo" => Some('“'),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_text() {
        let (t, title) = html_to_text("<html><head><title>Arch &amp; Co</title><style>p{}</style></head><body><script>var x=1</script><h1>Hello</h1><p>World &lt;3 &#x2764;</p><!-- c --><ul><li>a</li><li>b</li></ul></body></html>");
        assert_eq!(title, "Arch & Co");
        assert_eq!(t, "Hello\n\nWorld <3 ❤\n\na\n\nb");
    }

    #[test]
    fn duckduckgo_results() {
        let html = r#"<div class="result results_links results_links_deep web-result "><div class="links_main links_deep result__body"><h2 class="result__title"><a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fwiki.archlinux.org%2Ftitle%2FKDE&amp;rut=abc">KDE - <b>ArchWiki</b></a></h2><a class="result__snippet" href="x">KDE is a software project &amp; more</a></div></div>
        <div class="result result--ad"><div class="links_main result__body"><a class="result__a" href="https://duckduckgo.com/y.js?ad_domain=x">Ad</a></div></div>"#;
        let hits = parse_ddg(html);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "KDE - ArchWiki");
        assert_eq!(hits[0].url, "https://wiki.archlinux.org/title/KDE");
        assert_eq!(hits[0].snippet, "KDE is a software project & more");
    }

    #[test]
    fn local_addresses_blocked() {
        for h in ["localhost", "127.0.0.1", "192.168.1.10", "10.0.0.2", "[::1]", "fd00::1", "printer.local", "100.64.1.1", "169.254.1.1"] {
            assert!(is_local_name(h), "{h}");
        }
        for h in ["archlinux.org", "8.8.8.8", "2a00:1450::1"] {
            assert!(!is_local_name(h), "{h}");
        }
    }

    #[test]
    fn defs_follow_selection() {
        let d = defs(&["web_search".into(), "run_command".into(), "bogus".into()]);
        assert_eq!(d.iter().map(|t| t.name).collect::<Vec<_>>(), ["web_search", "run_command"]);
        assert_eq!(ALL.len(), info().len());
        assert!(label("web_search", &json!({"query": "kde 6.6"})).contains("kde 6.6"));
        assert_eq!(urlencode("a b&c"), "a+b%26c");
    }

    #[tokio::test]
    async fn confirmations_reach_the_waiting_tool() {
        let rx = confirm_wait("t1");
        assert!(confirm_answer("t1", true));
        assert!(rx.await.unwrap());
        assert!(!confirm_answer("nope", true));
    }
}
