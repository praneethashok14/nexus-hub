pub mod actions;
pub mod ai;
pub mod apps;
pub mod automation;
pub mod claude;
pub mod clipboard;
pub mod commands;
pub mod db;
pub mod desktop;
pub mod drop;
pub mod extensions;
pub mod media;
pub mod notch;
pub mod notifications;
pub mod search;
pub mod secrets;
pub mod settings;
pub mod shelf;
pub mod sysmon;
pub mod vd;

use commands::AppState;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};

/// What the command line asks for: ("palette" | "search" | "section" | "ask" | "ask_with", value).
/// `--ask "question" [--provider ID] [--model NAME]`: with a provider or model the kind is
/// "ask_with" and the value is JSON `{text, provider, model}`.
fn cli_request(args: &[String]) -> Option<(String, String)> {
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--palette" => return Some(("palette".into(), String::new())),
            "--search" => return Some(("search".into(), String::new())),
            "--section" => return it.next().map(|s| ("section".into(), s.clone())),
            // NEXUS Drop: `nexus --drop FILE...` (Dolphin's "Send with NEXUS Drop").
            "--drop" => {
                let paths: Vec<String> = it
                    .by_ref()
                    .filter(|p| !p.starts_with("--"))
                    .map(|p| {
                        let p = if p.starts_with("file://") { shelf::path_from_uri(p).unwrap_or_else(|| p.clone()) } else { p.clone() };
                        std::fs::canonicalize(&p).map(|c| c.to_string_lossy().to_string()).unwrap_or(p)
                    })
                    .collect();
                return Some(("drop".into(), serde_json::to_string(&paths).unwrap_or_else(|_| "[]".into())));
            }
            // Used by the Plasma widgets: a new AI Chat that sends the question right away.
            "--ask" => {
                let text = it.next().filter(|s| !s.trim().is_empty())?.clone();
                let (mut provider, mut model) = (String::new(), String::new());
                while let Some(o) = it.next() {
                    match o.as_str() {
                        "--provider" => provider = it.next().cloned().unwrap_or_default(),
                        "--model" => model = it.next().cloned().unwrap_or_default(),
                        _ => {}
                    }
                }
                if provider.trim().is_empty() && model.trim().is_empty() {
                    return Some(("ask".into(), text));
                }
                let v = serde_json::json!({ "text": text, "provider": provider.trim(), "model": model.trim() });
                return Some(("ask_with".into(), v.to_string()));
            }
            _ => {}
        }
    }
    None
}

/// `nexus --models`: print the turned-on AI providers and their models as JSON, then
/// exit without opening a window (the Ask AI widget uses it for its pickers).
fn print_models() {
    let db = match db::Db::open_default() {
        Ok(db) => db,
        Err(e) => {
            eprintln!("Couldn't open the NEXUS database: {e}");
            std::process::exit(1);
        }
    };
    let out = tauri::async_runtime::block_on(commands::models_overview(&db));
    println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
}

pub(crate) fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn handle_cli(app: &AppHandle, args: &[String]) {
    match cli_request(args) {
        Some((kind, _)) if kind == "search" => toggle_search(app),
        Some((kind, value)) => {
            show_main(app);
            let _ = app.emit_to("main", "cli", serde_json::json!({ "kind": kind, "value": value }));
        }
        None => show_main(app),
    }
}

/// Keyboard shortcut for Nexus Search: Meta+Space on Linux (set through Plasma),
/// Option+Space on macOS (Cmd+Space is Spotlight; NEXUS registers it itself).
pub const SEARCH_SHORTCUT: &str = if cfg!(target_os = "macos") { "Option+Space" } else { "Meta+Space" };

/// Nexus Search: the small floating window (Meta+Space / Option+Space). Pressing the shortcut
/// again while it's open closes it.
pub(crate) fn toggle_search(app: &AppHandle) {
    let Some(w) = app.get_webview_window("search") else { return };
    if w.is_visible().unwrap_or(false) {
        let _ = w.hide();
        return;
    }
    let _ = w.center();
    // macOS: open on the Space you're on (and over full-screen apps), not the one it was last on.
    #[cfg(target_os = "macos")]
    let _ = w.set_visible_on_all_workspaces(true);
    let _ = w.show();
    let _ = w.set_always_on_top(true);
    let _ = w.set_focus();
    let _ = app.emit_to("search", "search-opened", ());
}

/// Called by the search window when it's done. A non-empty `kind` asks the main
/// window to open something (a section, a chat, an AI question).
#[tauri::command]
fn search_done(app: AppHandle, kind: String, value: String) {
    if let Some(w) = app.get_webview_window("search") {
        let _ = w.hide();
    }
    if !kind.is_empty() {
        show_main(&app);
        let _ = app.emit_to("main", "cli", serde_json::json!({ "kind": kind, "value": value }));
    }
}

#[tauri::command]
fn startup_request(state: tauri::State<StartupArgs>) -> Option<(String, String)> {
    state.0.lock().unwrap().take()
}

struct StartupArgs(Mutex<Option<(String, String)>>);

pub fn run() {
    // WebKitGTK's DMA-BUF renderer misbehaves on some NVIDIA setups; this is the usual fix.
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() && std::path::Path::new("/proc/driver/nvidia").exists() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
    let args: Vec<String> = std::env::args().collect();
    if args.iter().skip(1).any(|a| a == "--models") {
        print_models();
        return;
    }
    let db = db::Db::open_default().expect("Couldn't open the NEXUS database");
    let files = Arc::new(search::FileIndex::default());
    if settings::Settings::load(&db).search.files {
        files.refresh(true);
    }
    let start_hidden = args.iter().any(|a| a == "--hidden" || a == "--search");

    let builder = tauri::Builder::default().plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
        handle_cli(app, &argv);
    }));
    #[cfg(target_os = "macos")]
    let builder = builder.plugin(mac_search_shortcut());
    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            db: db.clone(),
            sysmon: sysmon::SysMon::new(),
            running: Mutex::new(Default::default()),
            files: files.clone(),
            commands: Mutex::new(Default::default()),
        })
        .manage(StartupArgs(Mutex::new(cli_request(&args).filter(|(k, _)| k != "search"))))
        .setup(move |app| {
            let handle = app.handle().clone();
            let show = MenuItem::with_id(app, "show", "Show NEXUS", true, None::<&str>)?;
            let search = MenuItem::with_id(app, "search", "Nexus Search", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            // The Notch is Linux-only for now (it needs layer-shell / X11 dock windows).
            let menu = if notch::SUPPORTED {
                let notch_item = MenuItem::with_id(app, "notch", "Show/Hide NEXUS Notch", true, None::<&str>)?;
                Menu::with_items(app, &[&show, &search, &notch_item, &quit])?
            } else {
                Menu::with_items(app, &[&show, &search, &quit])?
            };
            TrayIconBuilder::with_id("nexus")
                .icon(app.default_window_icon().cloned().expect("icon"))
                .tooltip("NEXUS")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, ev| match ev.id().as_ref() {
                    "show" => show_main(app),
                    "search" => toggle_search(app),
                    "notch" => {
                        let st = app.state::<AppState>();
                        let mut s = settings::Settings::load(&st.db);
                        s.notch.enabled = !s.notch.enabled;
                        if let Ok(saved) = s.save(&st.db) {
                            notch::sync(app, &saved);
                            claude::settings_changed(app, &saved);
                            let _ = app.emit("settings-changed", &saved);
                        }
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                        let app = tray.app_handle();
                        if let Some(w) = app.get_webview_window("main") {
                            if w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false) {
                                let _ = w.hide();
                            } else {
                                show_main(app);
                            }
                        }
                    }
                })
                .build(app)?;

            let s = settings::Settings::load(&db);
            if let Some(w) = app.get_webview_window("main") {
                if !(start_hidden || s.startup.start_hidden && args.iter().any(|a| a == "--hidden")) {
                    let _ = w.show();
                }
            }
            clipboard::start_watcher(handle.clone(), db.clone(), Arc::new(AtomicBool::new(false)));
            automation::start_engine(handle.clone(), db.clone());
            // NEXUS Notch: its own window, independent of the Dashboard.
            media::start_watcher(handle.clone());
            notifications::start_watcher(handle.clone());
            notch::sync(&handle, &s);
            // Claude Code's permission prompts and questions, answered on the Notch.
            claude::start(handle.clone(), db.clone());
            // NEXUS Drop: LocalSend + AirDrop backends, one service for every window.
            app.manage(drop::DropService::start(handle.clone(), db.clone()));
            // NEXUS Virtual Desktop: starts the nexus-vd-host service when it's turned on.
            app.manage(vd::VdService::start(Some(handle.clone()), db.clone()));
            if args.iter().any(|a| a == "--search") {
                // Give the search page a moment to load before showing it.
                let h = handle.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
                    toggle_search(&h);
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let state = window.state::<AppState>();
                let s = settings::Settings::load(&state.db);
                // With the Notch on, closing the Dashboard keeps NEXUS (and the Notch) running.
                if window.label() != "main" || s.startup.close_to_tray || s.notch.enabled && notch::SUPPORTED {
                    let _ = window.hide();
                } else {
                    // The hidden search window would otherwise keep NEXUS running.
                    window.app_handle().exit(0);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            startup_request,
            search_done,
            commands::settings_get,
            commands::settings_set,
            commands::settings_reset,
            commands::system_theme,
            commands::app_info,
            commands::ai_providers,
            commands::ai_key_status,
            commands::ai_key_set,
            commands::ai_key_delete,
            commands::ai_models,
            commands::chat_list,
            commands::chat_create,
            commands::chat_get,
            commands::chat_update,
            commands::chat_delete,
            commands::chat_export,
            commands::chat_truncate,
            commands::chat_stop,
            commands::chat_send,
            commands::chat_set_tools,
            commands::chat_tool_confirm,
            commands::ai_tools_list,
            commands::sys_snapshot,
            commands::sys_processes,
            commands::sys_kill,
            commands::apps_list,
            commands::apps_recent,
            commands::apps_launch,
            commands::actions_list,
            commands::actions_save,
            commands::actions_delete,
            commands::actions_favorite,
            commands::actions_run,
            commands::open_target,
            commands::search_files,
            commands::search_reindex,
            commands::search_settings_pages,
            commands::search_open_setting,
            commands::search_record,
            commands::search_usage,
            commands::search_engines,
            commands::search_web,
            commands::cmd_run,
            commands::cmd_cancel,
            commands::clip_list,
            commands::clip_copy,
            commands::clip_copy_text,
            commands::clip_pin,
            commands::clip_delete,
            commands::clip_clear,
            commands::clip_pause,
            commands::clip_paused,
            commands::clip_import_klipper,
            commands::clip_source,
            commands::auto_list,
            commands::auto_save,
            commands::auto_delete,
            commands::auto_run_now,
            commands::auto_log,
            commands::auto_clear_log,
            commands::ext_list,
            commands::ext_set_enabled,
            commands::ext_install,
            commands::ext_remove,
            commands::ext_widget,
            commands::ext_open_folder,
            commands::data_clear,
            commands::data_export,
            notch::commands::notch_status,
            notch::commands::notch_net,
            notch::commands::notch_input_region,
            notch::commands::notch_keyboard,
            notch::commands::notch_monitors,
            notch::commands::notch_open,
            notch::commands::media_state,
            notch::commands::media_control,
            notch::commands::media_art,
            notch::commands::notif_list,
            notch::commands::notif_dismiss,
            notch::commands::notif_clear,
            notch::commands::notif_dnd,
            notch::commands::shelf_list,
            notch::commands::shelf_add_files,
            notch::commands::shelf_add_text,
            notch::commands::shelf_remove,
            notch::commands::shelf_clear,
            notch::commands::shelf_reorder,
            notch::commands::shelf_reveal,
            notch::commands::shelf_drag,
            claude::commands::claude_pending,
            claude::commands::claude_respond,
            claude::commands::claude_status,
            claude::commands::claude_connect,
            drop::commands::drop_state,
            drop::commands::drop_history,
            drop::commands::drop_history_clear,
            drop::commands::drop_refresh,
            drop::commands::drop_send,
            drop::commands::drop_decide,
            drop::commands::drop_cancel,
            drop::commands::drop_send_pin,
            drop::commands::drop_dismiss,
            drop::commands::drop_airdrop_check,
            drop::commands::drop_network_check,
            drop::commands::drop_stage,
            drop::commands::drop_reveal,
            drop::commands::drop_describe,
            vd::commands::vd_status,
            vd::commands::vd_platform,
            vd::commands::vd_displays,
            vd::commands::vd_pair_start,
            vd::commands::vd_pair_cancel,
            vd::commands::vd_pair_decide,
            vd::commands::vd_device_rename,
            vd::commands::vd_device_revoke,
            vd::commands::vd_device_disconnect,
            vd::commands::vd_restart,
            vd::commands::vd_view_decide,
            vd::commands::vd_device_allow_view,
            vd::commands::vd_device_allow_input,
            vd::commands::vd_input_forget,
            vd::commands::vd_mirror_stop,
            vd::commands::vd_mirror_quality,
            vd::commands::vd_mirror_forget_source,
            vd::commands::vd_encoders,
            vd::commands::vd_session_stop,
            vd::commands::vd_device_placement,
            vd::commands::vd_display_place,
            vd::commands::vd_layout_save,
            vd::commands::vd_layout_apply,
            vd::commands::vd_layout_stop,
            vd::commands::vd_layout_delete,
            vd::commands::vd_layout_rename,
        ])
        .build(tauri::generate_context!())
        .expect("error while running NEXUS")
        .run(|_app, ev| match ev {
            // No network port stays open without the Hub there to approve devices.
            tauri::RunEvent::Exit => vd::stop_blocking(),
            // macOS: clicking the Dock icon brings the Dashboard back.
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => show_main(_app),
            _ => {}
        });
}

/// macOS: Option+Space toggles Nexus Search from anywhere.
#[cfg(target_os = "macos")]
fn mac_search_shortcut() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut, ShortcutState};
    let opt_space = Shortcut::new(Some(Modifiers::ALT), Code::Space);
    tauri_plugin_global_shortcut::Builder::new()
        .with_shortcut(opt_space)
        .unwrap_or_else(|e| {
            log::warn!("couldn't register {SEARCH_SHORTCUT}: {e}");
            tauri_plugin_global_shortcut::Builder::new()
        })
        .with_handler(move |app, shortcut, ev| {
            if *shortcut == opt_space && ev.state() == ShortcutState::Pressed {
                toggle_search(app);
            }
        })
        .build()
}

#[cfg(test)]
mod tests {
    #[test]
    fn cli_parsing() {
        let a = |v: &[&str]| super::cli_request(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&["nexus", "--palette"]), Some(("palette".into(), "".into())));
        assert_eq!(a(&["nexus", "--section", "chat"]), Some(("section".into(), "chat".into())));
        assert_eq!(a(&["nexus"]), None);
        assert_eq!(a(&["nexus", "--search"]), Some(("search".into(), "".into())));
        assert_eq!(a(&["nexus", "--ask", "what's $HOME?"]), Some(("ask".into(), "what's $HOME?".into())));
        assert_eq!(a(&["nexus", "--ask", "--hidden"]), Some(("ask".into(), "--hidden".into())));
        assert_eq!(a(&["nexus", "--ask", "  "]), None);
        assert_eq!(a(&["nexus", "--ask"]), None);
        let (k, v) = a(&["nexus", "--ask", "hi", "--provider", "anthropic", "--model", "claude-x"]).unwrap();
        assert_eq!(k, "ask_with");
        let v: serde_json::Value = serde_json::from_str(&v).unwrap();
        assert_eq!((v["text"].as_str(), v["provider"].as_str(), v["model"].as_str()), (Some("hi"), Some("anthropic"), Some("claude-x")));
        assert_eq!(a(&["nexus", "--ask", "hi", "--provider", ""]), Some(("ask".into(), "hi".into())));
        let (k, v) = a(&["nexus", "--drop", "/nonexistent/a b.txt", "file:///tmp/x%20y"]).unwrap();
        assert_eq!(k, "drop");
        let v: Vec<String> = serde_json::from_str(&v).unwrap();
        assert_eq!(v, vec!["/nonexistent/a b.txt".to_string(), "/tmp/x y".to_string()]);
    }
}
