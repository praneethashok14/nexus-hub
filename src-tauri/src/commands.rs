//! Every call the frontend can make. The UI never touches the system directly.

use crate::ai::client::{self, ChatEvent, StreamEnd};
use crate::ai::providers::{ChatMessage, Provider, ProviderInfo, ToolResult};
use crate::ai::tools;
use crate::ai::store;
use crate::db::Db;
use crate::settings::Settings;
use crate::{actions, apps, automation, clipboard, desktop, extensions, search, secrets, sysmon};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Mutex;
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, State};
use tokio::sync::watch;

pub struct AppState {
    pub db: Db,
    pub sysmon: sysmon::SysMon,
    pub running: Mutex<HashMap<String, watch::Sender<bool>>>,
    pub files: std::sync::Arc<search::FileIndex>,
    pub commands: Mutex<HashMap<String, watch::Sender<bool>>>,
}

type R<T> = Result<T, String>;

fn e<E: std::fmt::Display>(err: E) -> String {
    err.to_string()
}

// ---------- settings & theme ----------

#[tauri::command]
pub fn settings_get(st: State<AppState>) -> Settings {
    Settings::load(&st.db)
}

#[tauri::command]
pub fn settings_set(app: AppHandle, st: State<AppState>, settings: Settings) -> R<Settings> {
    let old = Settings::load(&st.db);
    let saved = settings.save(&st.db)?;
    if old.startup.autostart != saved.startup.autostart || old.startup.start_hidden != saved.startup.start_hidden {
        desktop::set_autostart(saved.startup.autostart, saved.startup.start_hidden)?;
    }
    if old.notch.enabled != saved.notch.enabled
        || old.notch.style != saved.notch.style
        || old.notch.position != saved.notch.position
        || old.notch.monitor != saved.notch.monitor
        || old.notch.margin_top != saved.notch.margin_top
        || old.notch.respect_panels != saved.notch.respect_panels
        || old.notch.over_fullscreen != saved.notch.over_fullscreen
    {
        crate::notch::sync(&app, &saved);
    }
    crate::claude::settings_changed(&app, &saved);
    if serde_json::to_string(&old.drop).ok() != serde_json::to_string(&saved.drop).ok() {
        use tauri::Manager;
        if let Some(d) = app.try_state::<crate::drop::DropSvc>() {
            let d = d.inner().clone();
            tauri::async_runtime::spawn(async move { d.apply_settings().await });
        }
    }
    if serde_json::to_string(&old.vd).ok() != serde_json::to_string(&saved.vd).ok() {
        use tauri::Manager;
        if let Some(v) = app.try_state::<crate::vd::VdSvc>() {
            let v = v.inner().clone();
            tauri::async_runtime::spawn(async move { v.apply().await });
        }
    }
    let _ = app.emit("settings-changed", &saved);
    Ok(saved)
}

#[tauri::command]
pub fn settings_reset(app: AppHandle, st: State<AppState>, part: String) -> R<Settings> {
    let mut s = Settings::load(&st.db);
    let d = Settings::default();
    match part.as_str() {
        "home" => s.home.widgets = d.home.widgets,
        "sidebar" => s.sidebar = d.sidebar,
        "notch" => s.notch = d.notch,
        "appearance" => {
            s.theme = d.theme;
            s.accent = d.accent;
            s.density = d.density;
        }
        _ => return Err("Unknown part".into()),
    }
    let saved = s.save(&st.db)?;
    if part == "notch" {
        crate::notch::sync(&app, &saved);
    }
    let _ = app.emit("settings-changed", &saved);
    Ok(saved)
}

#[tauri::command]
pub fn system_theme() -> desktop::SystemTheme {
    desktop::system_theme()
}

#[derive(Serialize)]
pub struct AppInfo {
    version: &'static str,
    data_dir: String,
    extensions_dir: String,
    wallet: Result<(), String>,
    session: String,
    /// "linux" | "macos": the frontend hides what the platform doesn't have.
    os: &'static str,
}

#[tauri::command]
pub async fn app_info() -> AppInfo {
    let wallet = tokio::task::spawn_blocking(secrets::available).await.unwrap_or_else(|e| Err(e.to_string()));
    AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        data_dir: crate::db::data_dir().to_string_lossy().to_string(),
        extensions_dir: extensions::user_dir().to_string_lossy().to_string(),
        wallet,
        session: std::env::var("XDG_SESSION_TYPE").unwrap_or_default(),
        os: std::env::consts::OS,
    }
}

// ---------- AI providers ----------

#[tauri::command]
pub fn ai_providers() -> Vec<ProviderInfo> {
    crate::ai::providers::ALL.iter().map(|p| p.info()).collect()
}

fn provider(id: &str) -> R<Provider> {
    Provider::from_id(id).ok_or_else(|| format!("Unknown provider {id}"))
}

async fn key_for(p: Provider) -> R<Option<String>> {
    if !p.needs_key() && p != Provider::OllamaExternal {
        return Ok(None);
    }
    let id = p.id().to_string();
    tokio::task::spawn_blocking(move || secrets::get(&id)).await.map_err(e)?
}

/// KDE Wallet entry for the ollama.com key used by Ollama web search (not a chat provider).
const WEB_KEY: &str = "ollama_web";

#[tauri::command]
pub async fn ai_key_status(provider_id: String) -> R<bool> {
    if provider_id == WEB_KEY {
        return Ok(tokio::task::spawn_blocking(|| secrets::get(WEB_KEY)).await.map_err(e)??.is_some());
    }
    let p = provider(&provider_id)?;
    Ok(key_for(p).await?.is_some())
}

#[tauri::command]
pub async fn ai_key_set(provider_id: String, key: String) -> R<()> {
    if provider_id != WEB_KEY {
        provider(&provider_id)?;
    }
    tokio::task::spawn_blocking(move || secrets::set(&provider_id, &key)).await.map_err(e)?
}

#[tauri::command]
pub async fn ai_key_delete(provider_id: String) -> R<()> {
    if provider_id != WEB_KEY {
        provider(&provider_id)?;
    }
    tokio::task::spawn_blocking(move || secrets::delete(&provider_id)).await.map_err(e)?
}

#[tauri::command]
pub async fn ai_models(st: State<'_, AppState>, provider_id: String) -> R<Vec<String>> {
    let p = provider(&provider_id)?;
    let cfg = Settings::load(&st.db).ai.providers.get(&provider_id).cloned().unwrap_or_else(|| p.default_config());
    let key = key_for(p).await?;
    client::list_models(p, &cfg, key).await
}

#[derive(Serialize)]
pub struct ProviderModels {
    id: &'static str,
    name: &'static str,
    /// The provider's default model from Settings.
    model: String,
    models: Vec<String>,
    /// Why the list couldn't be loaded (the provider is still usable with a typed model).
    error: String,
}

#[derive(Serialize)]
pub struct ModelsOverview {
    default_provider: String,
    providers: Vec<ProviderModels>,
}

/// The turned-on providers with their models, for `nexus --models` (the Ask AI widget).
pub async fn models_overview(db: &Db) -> ModelsOverview {
    let s = Settings::load(db);
    let jobs = crate::ai::providers::ALL.iter().copied().filter(|p| s.ai.providers.get(p.id()).map(|c| c.enabled).unwrap_or(false)).map(|p| {
        let cfg = s.ai.providers.get(p.id()).cloned().unwrap_or_else(|| p.default_config());
        async move {
            let listed = match key_for(p).await {
                Ok(key) => tokio::time::timeout(std::time::Duration::from_secs(15), client::list_models(p, &cfg, key)).await.unwrap_or_else(|_| Err("Timed out".into())),
                Err(err) => Err(err),
            };
            let (models, error) = match listed {
                Ok(m) => (m, String::new()),
                Err(e) => (vec![], e),
            };
            ProviderModels { id: p.id(), name: p.name(), model: cfg.model.clone(), models, error }
        }
    });
    ModelsOverview { default_provider: s.ai.default_provider.clone(), providers: futures_util::future::join_all(jobs).await }
}

/// One-off answer, used by automations.
pub async fn complete_once(db: &Db, provider_id: &str, model: &str, prompt: &str) -> R<String> {
    let s = Settings::load(db);
    let pid = if provider_id.is_empty() { s.ai.default_provider.clone() } else { provider_id.to_string() };
    let p = provider(&pid)?;
    let cfg = s.ai.providers.get(&pid).cloned().unwrap_or_else(|| p.default_config());
    let model = if model.is_empty() { cfg.model.clone() } else { model.to_string() };
    let key = key_for(p).await?;
    let (_tx, rx) = watch::channel(false);
    let mut out = String::new();
    client::stream_chat(p, &cfg, key, &model, "", &[ChatMessage::text("user", prompt)], s.ai.max_tokens, &[], rx, |t| out.push_str(t)).await?;
    Ok(out)
}

// ---------- conversations ----------

#[tauri::command]
pub fn chat_list(st: State<AppState>, query: String, limit: Option<i64>) -> R<Vec<store::Conversation>> {
    store::list(&st.db, &query, limit.unwrap_or(200)).map_err(e)
}

#[tauri::command]
pub fn chat_create(st: State<AppState>, provider_id: String, model: String, system_prompt: String) -> R<store::Conversation> {
    provider(&provider_id)?;
    store::create(&st.db, &provider_id, &model, &system_prompt).map_err(e)
}

#[tauri::command]
pub fn chat_get(st: State<AppState>, id: String) -> R<(store::Conversation, Vec<store::Message>)> {
    let c = store::get(&st.db, &id).map_err(e)?.ok_or("Chat not found")?;
    Ok((c, store::messages(&st.db, &id).map_err(e)?))
}

#[tauri::command]
pub fn chat_update(st: State<AppState>, id: String, title: String, provider_id: String, model: String, system_prompt: String) -> R<()> {
    provider(&provider_id)?;
    let title = if title.trim().is_empty() { "Untitled chat".to_string() } else { title.trim().to_string() };
    store::update(&st.db, &id, &title, &provider_id, &model, &system_prompt).map_err(e)
}

#[tauri::command]
pub fn chat_delete(st: State<AppState>, id: String) -> R<()> {
    store::delete(&st.db, &id).map_err(e)
}

#[tauri::command]
pub fn chat_export(st: State<AppState>, id: String, path: String) -> R<()> {
    let md = store::export_markdown(&st.db, &id).map_err(e)?;
    std::fs::write(path, md).map_err(e)
}

#[tauri::command]
pub fn chat_truncate(st: State<AppState>, id: String, from_message_id: i64) -> R<()> {
    store::truncate_from(&st.db, &id, from_message_id).map_err(e)
}

#[tauri::command]
pub fn chat_stop(st: State<AppState>, id: String) {
    if let Some(tx) = st.running.lock().unwrap().get(&id) {
        let _ = tx.send(true);
    }
}

/// Choose which tools a chat may use (None: the defaults from Settings → AI providers → Tools).
#[tauri::command]
pub fn chat_set_tools(st: State<AppState>, id: String, tools: Option<Vec<String>>) -> R<()> {
    let tools = tools.map(|t| t.into_iter().filter(|n| tools::ALL.contains(&n.as_str())).collect::<Vec<_>>());
    store::set_tools(&st.db, &id, tools.as_deref()).map_err(e)
}

/// Your answer to a tool that asked first (Run command).
#[tauri::command]
pub fn chat_tool_confirm(id: String, allow: bool) -> bool {
    tools::confirm_answer(&id, allow)
}

#[tauri::command]
pub fn ai_tools_list() -> Vec<tools::ToolInfo> {
    tools::info()
}

#[derive(Serialize)]
struct Activity<'a> {
    id: &'a str,
    name: &'a str,
    label: &'a str,
    ok: bool,
    summary: &'a str,
}

/// Errors from models or servers that can't take tools, so the chat can go on without them.
fn tools_unsupported(err: &str) -> bool {
    let l = err.to_ascii_lowercase();
    l.contains("does not support tools") || l.contains("tool use is not supported") || l.contains("tools is not supported") || l.contains("function calling is not enabled") || l.contains("function calling is not supported") || (l.contains("tool") && l.contains("not support"))
}

/// Send a message (or, with `content` empty, regenerate a reply to the history)
/// and stream the answer through `channel`. When the model calls tools, NEXUS
/// runs them, shows each one in the chat, and gives the results back to the
/// model, for up to `max_rounds` rounds.
#[tauri::command]
pub async fn chat_send(st: State<'_, AppState>, id: String, content: String, channel: Channel<ChatEvent>) -> R<()> {
    run_chat(&st, &id, &content, move |ev| {
        let _ = channel.send(ev);
    })
    .await
}

pub async fn run_chat(st: &AppState, id: &str, content: &str, emit: impl Fn(ChatEvent) + Clone + Send + Sync + 'static) -> R<()> {
    let id = id.to_string();
    let db = st.db.clone();
    let conv = store::get(&db, &id).map_err(e)?.ok_or("Chat not found")?;
    let p = provider(&conv.provider)?;
    let settings = Settings::load(&db);
    let cfg = settings.ai.providers.get(&conv.provider).cloned().unwrap_or_else(|| p.default_config());
    if !cfg.enabled {
        return Err(format!("{} is turned off. Turn it on in Settings → AI providers.", p.name()));
    }
    let model = if conv.model.is_empty() { cfg.model.clone() } else { conv.model.clone() };
    if !content.trim().is_empty() {
        store::add_message(&db, &id, "user", content.trim_end(), "", "", false).map_err(e)?;
        store::auto_title(&db, &id, &content).map_err(e)?;
    }
    let mut history: Vec<ChatMessage> = store::messages(&db, &id)
        .map_err(e)?
        .into_iter()
        .filter(|m| !m.error && !m.content.is_empty())
        .map(|m| ChatMessage::text(&m.role, &m.content))
        .collect();
    if history.last().map(|m| m.role != "user").unwrap_or(true) {
        return Err("Nothing to answer.".into());
    }
    let enabled = conv.tools.clone().unwrap_or_else(|| settings.ai.tools.enabled.clone());
    let mut defs = tools::defs(&enabled);
    let (tx, rx) = watch::channel(false);
    st.running.lock().unwrap().insert(id.clone(), tx);
    emit(ChatEvent::Start { conversation_id: id.clone() });
    let key = key_for(p).await;
    let mut text = String::new();
    let mut activity: Vec<(String, String, String, bool, String)> = vec![];
    let ask_emit = emit.clone();
    let ask = move |cid: &str, title: &str, detail: &str| {
        ask_emit(ChatEvent::ToolConfirm { id: cid.to_string(), title: title.to_string(), detail: detail.to_string() });
    };
    let result: Result<StreamEnd, String> = match key {
        Err(err) => Err(err),
        Ok(key) => {
            let ctx = tools::Ctx { st: &st, settings: &settings, ask: &ask };
            let max_rounds = settings.ai.tools.max_rounds.max(1);
            let mut round = 0u32;
            loop {
                round += 1;
                // Last round: no tools, so the model has to answer with what it has.
                let offered: &[_] = if round > max_rounds { &[] } else { &defs };
                let mut round_text = String::new();
                let sent = client::stream_chat(p, &cfg, key.clone(), &model, &conv.system_prompt, &history, settings.ai.max_tokens, offered, rx.clone(), |t| {
                    round_text.push_str(t);
                    emit(ChatEvent::Delta { text: t.to_string() });
                })
                .await;
                let (end, calls) = match sent {
                    Err(err) if !defs.is_empty() && round_text.is_empty() && tools_unsupported(&err) => {
                        defs.clear();
                        emit(ChatEvent::Notice { text: format!("{model} can't use tools, so this reply is without them.") });
                        round -= 1;
                        continue;
                    }
                    Err(err) => {
                        text.push_str(&round_text);
                        break Err(err);
                    }
                    Ok(r) => r,
                };
                text.push_str(&round_text);
                if calls.is_empty() || matches!(end, StreamEnd::Stopped) {
                    break Ok(end);
                }
                history.push(ChatMessage { role: "assistant".into(), content: round_text, tool_calls: calls.clone(), tool_results: vec![] });
                let mut results = vec![];
                let mut stopped = false;
                for call in &calls {
                    let label = tools::label(&call.name, &call.args);
                    emit(ChatEvent::ToolStart { id: call.id.clone(), name: call.name.clone(), label: label.clone(), args: call.args.clone() });
                    let mut stop = rx.clone();
                    let out = if !defs.iter().any(|d| d.name == call.name) {
                        Err(format!("The tool {} is not turned on in this chat.", call.name))
                    } else {
                        tokio::select! {
                            r = tools::run(&ctx, &call.id, &call.name, &call.args) => r,
                            _ = stop.wait_for(|s| *s) => {
                                tools::confirm_answer(&call.id, false);
                                stopped = true;
                                Err("Stopped".to_string())
                            }
                        }
                    };
                    let summary = tools::summary(&call.name, &out);
                    let ok = out.is_ok();
                    emit(ChatEvent::ToolEnd { id: call.id.clone(), ok, summary: summary.clone() });
                    activity.push((call.id.clone(), call.name.clone(), label, ok, summary));
                    let content = match out {
                        Ok(s) => s,
                        Err(err) => format!("Error: {err}"),
                    };
                    results.push(ToolResult { call_id: call.id.clone(), name: call.name.clone(), content });
                    if stopped {
                        break;
                    }
                }
                if stopped {
                    break Ok(StreamEnd::Stopped);
                }
                history.push(ChatMessage { role: "tool".into(), content: String::new(), tool_calls: vec![], tool_results: results });
                if !text.is_empty() && !text.ends_with("\n\n") {
                    text.push_str("\n\n");
                    emit(ChatEvent::Delta { text: "\n\n".into() });
                }
            }
        }
    };
    st.running.lock().unwrap().remove(&id);
    let text = text.trim_end().to_string();
    let activity_json = if activity.is_empty() {
        String::new()
    } else {
        serde_json::to_string(&activity.iter().map(|(id, name, label, ok, summary)| Activity { id, name, label, ok: *ok, summary }).collect::<Vec<_>>()).unwrap_or_default()
    };
    match result {
        Ok(end) => {
            let stopped = matches!(end, StreamEnd::Stopped);
            let mid = if text.is_empty() && stopped && activity.is_empty() {
                0
            } else {
                let shown = if text.is_empty() && !stopped { "(No answer)" } else { &text };
                store::add_message_with_tools(&db, &id, "assistant", shown, p.id(), &model, false, &activity_json).map_err(e)?
            };
            emit(ChatEvent::Done { message_id: mid, stopped });
        }
        Err(err) => {
            // Keep what arrived, and record the error so the chat shows it.
            if !text.is_empty() || !activity.is_empty() {
                store::add_message_with_tools(&db, &id, "assistant", if text.is_empty() { "…" } else { &text }, p.id(), &model, false, &activity_json).map_err(e)?;
            }
            let mid = store::add_message(&db, &id, "assistant", &err, p.id(), &model, true).map_err(e)?;
            emit(ChatEvent::Error { message: err, message_id: mid });
        }
    }
    Ok(())
}

// ---------- system ----------

#[tauri::command]
pub async fn sys_snapshot(st: State<'_, AppState>) -> R<sysmon::Snapshot> {
    st.sysmon.snapshot()
}

#[tauri::command]
pub async fn sys_processes(st: State<'_, AppState>, limit: usize, sort: String) -> R<Vec<sysmon::ProcessRow>> {
    st.sysmon.processes(limit, &sort)
}

#[tauri::command]
pub fn sys_kill(pid: u32, force: bool) -> R<()> {
    sysmon::kill(pid, force)
}

// ---------- apps & actions ----------

#[tauri::command]
pub async fn apps_list() -> Vec<apps::App> {
    tokio::task::spawn_blocking(apps::list).await.unwrap_or_default()
}

#[tauri::command]
pub fn apps_recent(st: State<AppState>, limit: usize) -> Vec<apps::App> {
    apps::recent(&st.db, limit)
}

#[tauri::command]
pub fn apps_launch(st: State<AppState>, id: String) -> R<()> {
    apps::launch(&st.db, &id)
}

#[tauri::command]
pub fn actions_list(st: State<AppState>) -> Vec<actions::Action> {
    actions::all(&st.db)
}

#[tauri::command]
pub fn actions_save(st: State<AppState>, action: actions::Action) -> R<actions::Action> {
    actions::save(&st.db, action)
}

#[tauri::command]
pub fn actions_delete(st: State<AppState>, id: String) -> R<()> {
    actions::delete(&st.db, &id)
}

#[tauri::command]
pub fn actions_favorite(st: State<AppState>, id: String, favorite: bool) -> R<()> {
    actions::set_favorite(&st.db, &id, favorite)
}

#[tauri::command]
pub fn actions_run(st: State<AppState>, id: String, arg: Option<String>) -> R<String> {
    actions::run_with(&st.db, &id, arg.as_deref())
}

// ---------- Nexus Search ----------

#[tauri::command]
pub async fn search_files(st: State<'_, AppState>, query: String, limit: Option<usize>) -> R<Vec<search::FileHit>> {
    if !Settings::load(&st.db).search.files {
        return Ok(vec![]);
    }
    st.files.refresh(false);
    let files = st.files.clone();
    tokio::task::spawn_blocking(move || files.query(&query, limit.unwrap_or(8))).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn search_reindex(st: State<'_, AppState>) -> R<usize> {
    let files = st.files.clone();
    tokio::task::spawn_blocking(move || files.rebuild_now()).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn search_settings_pages(st: State<'_, AppState>) -> R<Vec<search::SettingPage>> {
    if !Settings::load(&st.db).search.settings_pages {
        return Ok(vec![]);
    }
    tokio::task::spawn_blocking(search::settings_pages).await.map_err(e)
}

#[tauri::command]
pub fn search_open_setting(id: String) -> R<()> {
    search::open_setting(&id)
}

#[tauri::command]
pub fn search_record(st: State<AppState>, key: String) -> R<()> {
    search::record_use(&st.db, &key)
}

#[tauri::command]
pub fn search_usage(st: State<AppState>) -> HashMap<String, search::Usage> {
    search::usage(&st.db)
}

#[derive(Serialize)]
pub struct Engine {
    id: &'static str,
    name: &'static str,
}

#[tauri::command]
pub fn search_engines() -> Vec<Engine> {
    search::ENGINES.iter().map(|(id, name, _)| Engine { id, name }).collect()
}

#[tauri::command]
pub fn search_web(st: State<AppState>, query: String) -> R<()> {
    let s = Settings::load(&st.db).search;
    let url = search::web_url(&s.engine, &s.custom_url, &query)?;
    desktop::open_target(&url)
}

/// Run a terminal command the user typed and confirmed. Output streams back.
#[tauri::command]
pub async fn cmd_run(st: State<'_, AppState>, id: String, command: String, channel: Channel<search::CmdEvent>) -> R<()> {
    if command.trim().is_empty() {
        return Err("Nothing to run.".into());
    }
    let (tx, rx) = watch::channel(false);
    st.commands.lock().unwrap().insert(id.clone(), tx);
    search::run_command(&command, rx, move |ev| {
        let _ = channel.send(ev);
    })
    .await;
    st.commands.lock().unwrap().remove(&id);
    Ok(())
}

#[tauri::command]
pub fn cmd_cancel(st: State<AppState>, id: String) {
    if let Some(tx) = st.commands.lock().unwrap().get(&id) {
        let _ = tx.send(true);
    }
}

#[tauri::command]
pub fn open_target(target: String) -> R<()> {
    desktop::open_target(&target)
}

// ---------- clipboard ----------

#[tauri::command]
pub fn clip_list(st: State<AppState>, query: String, limit: Option<i64>) -> R<Vec<clipboard::Clip>> {
    clipboard::list(&st.db, &query, limit.unwrap_or(500)).map_err(e)
}

#[tauri::command]
pub async fn clip_copy(st: State<'_, AppState>, id: i64) -> R<()> {
    let text = clipboard::get(&st.db, id).map_err(e)?;
    clipboard::touch(&st.db, id).map_err(e)?;
    clipboard::copy(&text).await
}

#[tauri::command]
pub async fn clip_copy_text(text: String) -> R<()> {
    clipboard::copy(&text).await
}

#[tauri::command]
pub fn clip_pin(st: State<AppState>, id: i64, pinned: bool) -> R<()> {
    clipboard::set_pinned(&st.db, id, pinned).map_err(e)
}

#[tauri::command]
pub fn clip_delete(st: State<AppState>, id: i64) -> R<()> {
    clipboard::delete(&st.db, id).map_err(e)
}

#[tauri::command]
pub fn clip_clear(st: State<AppState>, keep_pinned: bool) -> R<()> {
    clipboard::clear(&st.db, keep_pinned).map_err(e)
}

#[tauri::command]
pub fn clip_pause(paused: bool) {
    clipboard::PAUSED.store(paused, std::sync::atomic::Ordering::Relaxed);
}

#[tauri::command]
pub fn clip_paused() -> bool {
    clipboard::PAUSED.load(std::sync::atomic::Ordering::Relaxed)
}

#[tauri::command]
pub async fn clip_import_klipper(st: State<'_, AppState>) -> R<usize> {
    let items = desktop::klipper_history().await.map_err(|_| "Couldn't reach Klipper (Plasma's clipboard). Is it running?".to_string())?;
    let max = Settings::load(&st.db).clipboard.max_items;
    let mut n = 0;
    for it in items.iter().rev() {
        if clipboard::add(&st.db, it, max).map_err(e)? {
            n += 1;
        }
    }
    Ok(n)
}

#[derive(Serialize)]
pub struct ClipSource {
    klipper: bool,
}

#[tauri::command]
pub async fn clip_source() -> ClipSource {
    ClipSource { klipper: desktop::klipper_current().await.is_ok() }
}

// ---------- automation ----------

#[tauri::command]
pub fn auto_list(st: State<AppState>) -> Vec<automation::Rule> {
    automation::list(&st.db)
}

#[tauri::command]
pub fn auto_save(st: State<AppState>, rule: automation::Rule) -> R<automation::Rule> {
    automation::save(&st.db, rule)
}

#[tauri::command]
pub fn auto_delete(st: State<AppState>, id: String) -> R<()> {
    automation::delete(&st.db, &id)
}

#[tauri::command]
pub async fn auto_run_now(st: State<'_, AppState>, id: String) -> R<String> {
    let r = automation::list(&st.db).into_iter().find(|r| r.id == id).ok_or("Rule not found")?;
    let (ok, msg) = automation::execute(&st.db, &r).await;
    if ok {
        Ok(msg)
    } else {
        Err(msg)
    }
}

#[tauri::command]
pub fn auto_log(st: State<AppState>, limit: i64) -> Vec<automation::LogEntry> {
    automation::log(&st.db, limit)
}

#[tauri::command]
pub fn auto_clear_log(st: State<AppState>) {
    automation::clear_log(&st.db)
}

// ---------- extensions ----------

#[tauri::command]
pub fn ext_list(st: State<AppState>) -> Vec<extensions::Extension> {
    extensions::list(&st.db)
}

#[tauri::command]
pub fn ext_set_enabled(app: AppHandle, st: State<AppState>, id: String, enabled: bool) -> R<Settings> {
    let mut s = Settings::load(&st.db);
    s.disabled_extensions.retain(|x| *x != id);
    if !enabled {
        s.disabled_extensions.push(id);
    }
    let saved = s.save(&st.db)?;
    let _ = app.emit("settings-changed", &saved);
    Ok(saved)
}

#[tauri::command]
pub fn ext_install(path: String) -> R<extensions::Manifest> {
    extensions::install(std::path::Path::new(&path))
}

#[tauri::command]
pub fn ext_remove(id: String) -> R<()> {
    extensions::remove(&id)
}

#[tauri::command]
pub async fn ext_widget(st: State<'_, AppState>, ext_id: String, widget_id: String) -> R<String> {
    extensions::run_widget(&st.db, &ext_id, &widget_id).await
}

#[tauri::command]
pub fn ext_open_folder() -> R<()> {
    let d = extensions::user_dir();
    std::fs::create_dir_all(&d).map_err(e)?;
    desktop::open_target(&d.to_string_lossy())
}

// ---------- data ----------

#[tauri::command]
pub fn data_clear(st: State<AppState>, what: String) -> R<()> {
    let c = st.db.conn();
    match what.as_str() {
        "chats" => c.execute_batch("DELETE FROM messages; DELETE FROM conversations;"),
        "clipboard" => c.execute_batch("DELETE FROM clipboard;"),
        "recent_apps" => c.execute_batch("DELETE FROM recent_apps;"),
        "shelf" => c.execute_batch("DELETE FROM shelf;"),
        _ => return Err("Unknown data kind".into()),
    }
    .map_err(e)
}

#[tauri::command]
pub fn data_export(st: State<AppState>, path: String) -> R<()> {
    let db = &st.db;
    let convs = store::list(db, "", 100_000).map_err(e)?;
    let chats: Vec<_> = convs
        .into_iter()
        .map(|c| {
            let msgs = store::messages(db, &c.id).unwrap_or_default();
            serde_json::json!({"conversation": c, "messages": msgs})
        })
        .collect();
    let out = serde_json::json!({
        "app": "NEXUS",
        "version": env!("CARGO_PKG_VERSION"),
        "exported_at": crate::db::now(),
        "settings": Settings::load(db),
        "actions": actions::custom(db, &[]),
        "automations": automation::list(db),
        "chats": chats,
    });
    std::fs::write(path, serde_json::to_string_pretty(&out).map_err(e)?).map_err(e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A fake Ollama that asks for a tool first and answers after it got the result.
    async fn fake_ollama(bodies: Arc<Mutex<Vec<String>>>) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let (mut sock, _) = l.accept().await.unwrap();
                let bodies = bodies.clone();
                tokio::spawn(async move {
                    let mut buf = vec![];
                    let mut chunk = [0u8; 8192];
                    let body = loop {
                        let n = sock.read(&mut chunk).await.unwrap();
                        buf.extend_from_slice(&chunk[..n]);
                        let text = String::from_utf8_lossy(&buf).to_string();
                        if let Some(h) = text.find("\r\n\r\n") {
                            let len = text[..h].lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                            if buf.len() >= h + 4 + len {
                                break String::from_utf8_lossy(&buf[h + 4..h + 4 + len]).to_string();
                            }
                        }
                        if n == 0 {
                            break String::new();
                        }
                    };
                    let round = {
                        let mut b = bodies.lock().unwrap();
                        b.push(body);
                        b.len()
                    };
                    let out = if round == 1 {
                        "{\"message\":{\"role\":\"assistant\",\"content\":\"\",\"tool_calls\":[{\"function\":{\"name\":\"current_datetime\",\"arguments\":{}}}]},\"done\":false}\n{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true}\n"
                    } else {
                        "{\"message\":{\"role\":\"assistant\",\"content\":\"It is Saturday.\"},\"done\":false}\n{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true}\n"
                    };
                    let resp = format!("HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{out}", out.len());
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        url
    }

    #[tokio::test]
    async fn chat_runs_tools_and_answers() {
        let bodies = Arc::new(Mutex::new(vec![]));
        let url = fake_ollama(bodies.clone()).await;
        let st = AppState { db: Db::open_in_memory().unwrap(), sysmon: sysmon::SysMon::new(), running: Mutex::new(HashMap::new()), files: Default::default(), commands: Mutex::new(HashMap::new()) };
        let mut s = Settings::load(&st.db);
        let cfg = s.ai.providers.get_mut("ollama_local").unwrap();
        cfg.enabled = true;
        cfg.endpoint = url;
        cfg.model = "llama3.1".into();
        s.ai.tools.enabled = vec!["current_datetime".into(), "web_search".into()];
        s.save(&st.db).unwrap();
        let conv = store::create(&st.db, "ollama_local", "llama3.1", "").unwrap();
        let events = Arc::new(Mutex::new(vec![]));
        let ev2 = events.clone();
        run_chat(&st, &conv.id, "What day is it?", move |e| ev2.lock().unwrap().push(serde_json::to_value(&e).unwrap())).await.unwrap();

        let events = events.lock().unwrap();
        let kinds: Vec<&str> = events.iter().map(|e| e["type"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["start", "tool_start", "tool_end", "delta", "done"], "{events:?}");
        assert_eq!(events[1]["name"], "current_datetime");
        assert_eq!(events[2]["ok"], true);

        let bodies = bodies.lock().unwrap();
        assert_eq!(bodies.len(), 2);
        let first: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
        let names: Vec<&str> = first["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["web_search", "current_datetime"]);
        let second: serde_json::Value = serde_json::from_str(&bodies[1]).unwrap();
        let msgs = second["messages"].as_array().unwrap();
        assert_eq!(msgs[msgs.len() - 2]["tool_calls"][0]["function"]["name"], "current_datetime");
        assert_eq!(msgs[msgs.len() - 1]["role"], "tool");
        assert!(msgs[msgs.len() - 1]["content"].as_str().unwrap().contains("ISO 8601"));

        let saved = store::messages(&st.db, &conv.id).unwrap();
        let reply = saved.last().unwrap();
        assert_eq!(reply.content, "It is Saturday.");
        assert!(reply.tools.contains("current_datetime"), "{}", reply.tools);
    }

    #[tokio::test]
    async fn chat_without_tool_support_goes_on() {
        assert!(tools_unsupported("registry.ollama.ai/library/gemma3:latest does not support tools"));
        assert!(tools_unsupported("Function calling is not enabled for this model"));
        assert!(!tools_unsupported("connection refused"));
    }
}
