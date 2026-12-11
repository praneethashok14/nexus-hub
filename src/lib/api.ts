// Typed wrappers around the Rust commands.
import { invoke, Channel } from "@tauri-apps/api/core";

export interface SidebarItem { id: string; visible: boolean }
export interface Widget { id: string; kind: string; size: "s" | "m" | "l" }
export interface Shortcut { name: string; target: string }
export interface ProviderConfig { enabled: boolean; endpoint: string; model: string; timeout_secs: number; temperature: number | null }
export interface Settings {
  theme: "system" | "light" | "dark";
  accent: string;
  density: "comfortable" | "compact";
  sidebar: { collapsed: boolean; items: SidebarItem[] };
  home: { widgets: Widget[]; shortcuts: Shortcut[] };
  ai: { default_provider: string; providers: Record<string, ProviderConfig>; max_tokens: number };
  clipboard: { enabled: boolean; max_items: number; poll_ms: number; ignore_secrets: boolean };
  startup: { autostart: boolean; start_hidden: boolean; close_to_tray: boolean };
  search: { engine: string; custom_url: string; files: boolean; settings_pages: boolean };
  disabled_extensions: string[];
}
export interface SystemTheme { dark: boolean | null; accent: string | null; font: string | null; reduce_motion: boolean }
export interface AppInfo { version: string; data_dir: string; extensions_dir: string; wallet: { Ok?: null; Err?: string }; session: string }
export interface ProviderInfo { id: string; name: string; needs_key: boolean; key_optional: boolean; default_endpoint: string; key_url: string }
export interface Conversation { id: string; title: string; provider: string; model: string; system_prompt: string; created_at: number; updated_at: number }
export interface Message { id: number; role: "user" | "assistant"; content: string; provider: string; model: string; error: boolean; created_at: number }
export type ChatEvent =
  | { type: "start"; conversation_id: string }
  | { type: "delta"; text: string }
  | { type: "done"; message_id: number; stopped: boolean }
  | { type: "error"; message: string; message_id: number };
export interface DiskInfo { name: string; mount: string; fs: string; total: number; used: number; removable: boolean }
export interface GpuInfo { name: string; vendor: string; busy: number | null; vram_used: number | null; vram_total: number | null; temp: number | null }
export interface Battery { percent: number; status: string; minutes_left: number | null; power_w: number | null }
export interface Snapshot {
  cpu: number; cores: number[]; cpu_name: string; cpu_freq_mhz: number;
  mem_total: number; mem_used: number; swap_total: number; swap_used: number;
  load: [number, number, number]; uptime: number;
  net_rx: number; net_tx: number; net_rx_total: number; net_tx_total: number;
  disks: DiskInfo[]; gpus: GpuInfo[]; battery: Battery | null;
  temps: { label: string; celsius: number }[];
  hostname: string; os: string; kernel: string;
}
export interface ProcessRow { pid: number; name: string; cpu: number; memory: number; user: string; cmd: string }
export interface App { id: string; name: string; generic: string; comment: string; icon: string | null; keywords: string; path: string }
export interface Action {
  id: string; name: string; kind: "command" | "url" | "folder" | "app"; target: string; icon: string;
  description: string; keywords: string; category: string; arg: string | null;
  favorite: boolean; builtin: boolean; source: string; available: boolean;
}
export interface FileHit { path: string; name: string; is_dir: boolean; modified: number; score: number }
export interface SettingPage { id: string; name: string; comment: string; keywords: string; icon: string | null }
export type CmdEvent =
  | { type: "output"; text: string; stderr: boolean }
  | { type: "exit"; code: number | null; cancelled: boolean }
  | { type: "error"; message: string };
export interface Clip { id: number; content: string; pinned: boolean; created_at: number; last_used: number }
export type Trigger =
  | { type: "interval"; minutes: number }
  | { type: "daily"; time: string; days: number[] }
  | { type: "startup" }
  | { type: "battery_below"; percent: number }
  | { type: "cpu_above"; percent: number; minutes: number };
export type Act =
  | { type: "run_action"; action_id: string }
  | { type: "notify"; title: string; body: string }
  | { type: "command"; command: string; notify_output: boolean }
  | { type: "ai_prompt"; provider: string; model: string; prompt: string };
export interface Rule { id: string; name: string; enabled: boolean; trigger: Trigger; action: Act; last_run: number | null }
export interface LogEntry { id: number; automation_id: string; name: string; at: number; ok: boolean; message: string }
export interface ExtManifest {
  id: string; name: string; version: string; description: string; author: string;
  commands: { id: string; name: string; kind: string; target: string; icon: string }[];
  prompts: { id: string; name: string; prompt: string }[];
  widgets: { id: string; name: string; command: string; interval_secs: number }[];
}
export interface Extension { manifest: ExtManifest; path: string; enabled: boolean; bundled: boolean; error: string | null }

export const api = {
  searchDone: (kind: string, value: string) => invoke<void>("search_done", { kind, value }),
  startupRequest: () => invoke<[string, string] | null>("startup_request"),
  settingsGet: () => invoke<Settings>("settings_get"),
  settingsSet: (settings: Settings) => invoke<Settings>("settings_set", { settings }),
  settingsReset: (part: "home" | "sidebar" | "appearance") => invoke<Settings>("settings_reset", { part }),
  systemTheme: () => invoke<SystemTheme>("system_theme"),
  appInfo: () => invoke<AppInfo>("app_info"),

  aiProviders: () => invoke<ProviderInfo[]>("ai_providers"),
  aiKeyStatus: (providerId: string) => invoke<boolean>("ai_key_status", { providerId }),
  aiKeySet: (providerId: string, key: string) => invoke<void>("ai_key_set", { providerId, key }),
  aiKeyDelete: (providerId: string) => invoke<void>("ai_key_delete", { providerId }),
  aiModels: (providerId: string) => invoke<string[]>("ai_models", { providerId }),

  chatList: (query = "", limit?: number) => invoke<Conversation[]>("chat_list", { query, limit }),
  chatCreate: (providerId: string, model: string, systemPrompt = "") => invoke<Conversation>("chat_create", { providerId, model, systemPrompt }),
  chatGet: (id: string) => invoke<[Conversation, Message[]]>("chat_get", { id }),
  chatUpdate: (c: Conversation) => invoke<void>("chat_update", { id: c.id, title: c.title, providerId: c.provider, model: c.model, systemPrompt: c.system_prompt }),
  chatDelete: (id: string) => invoke<void>("chat_delete", { id }),
  chatExport: (id: string, path: string) => invoke<void>("chat_export", { id, path }),
  chatTruncate: (id: string, fromMessageId: number) => invoke<void>("chat_truncate", { id, fromMessageId }),
  chatStop: (id: string) => invoke<void>("chat_stop", { id }),
  chatSend: (id: string, content: string, onEvent: (e: ChatEvent) => void) => {
    const channel = new Channel<ChatEvent>();
    channel.onmessage = onEvent;
    return invoke<void>("chat_send", { id, content, channel });
  },

  sysSnapshot: () => invoke<Snapshot>("sys_snapshot"),
  sysProcesses: (limit: number, sort: string) => invoke<ProcessRow[]>("sys_processes", { limit, sort }),
  sysKill: (pid: number, force: boolean) => invoke<void>("sys_kill", { pid, force }),

  appsList: () => invoke<App[]>("apps_list"),
  appsRecent: (limit: number) => invoke<App[]>("apps_recent", { limit }),
  appsLaunch: (id: string) => invoke<void>("apps_launch", { id }),

  actionsList: () => invoke<Action[]>("actions_list"),
  actionsSave: (action: Action) => invoke<Action>("actions_save", { action }),
  actionsDelete: (id: string) => invoke<void>("actions_delete", { id }),
  actionsFavorite: (id: string, favorite: boolean) => invoke<void>("actions_favorite", { id, favorite }),
  actionsRun: (id: string, arg?: string) => invoke<string>("actions_run", { id, arg }),
  searchFiles: (query: string, limit?: number) => invoke<FileHit[]>("search_files", { query, limit }),
  searchReindex: () => invoke<number>("search_reindex"),
  searchSettingsPages: () => invoke<SettingPage[]>("search_settings_pages"),
  searchOpenSetting: (id: string) => invoke<void>("search_open_setting", { id }),
  searchRecord: (key: string) => invoke<void>("search_record", { key }),
  searchUsage: () => invoke<Record<string, { count: number; last_used: number }>>("search_usage"),
  searchEngines: () => invoke<{ id: string; name: string }[]>("search_engines"),
  searchWeb: (query: string) => invoke<void>("search_web", { query }),
  cmdRun: (id: string, command: string, onEvent: (e: CmdEvent) => void) => {
    const channel = new Channel<CmdEvent>();
    channel.onmessage = onEvent;
    return invoke<void>("cmd_run", { id, command, channel });
  },
  cmdCancel: (id: string) => invoke<void>("cmd_cancel", { id }),
  openTarget: (target: string) => invoke<void>("open_target", { target }),

  clipList: (query = "", limit?: number) => invoke<Clip[]>("clip_list", { query, limit }),
  clipCopy: (id: number) => invoke<void>("clip_copy", { id }),
  clipCopyText: (text: string) => invoke<void>("clip_copy_text", { text }),
  clipPin: (id: number, pinned: boolean) => invoke<void>("clip_pin", { id, pinned }),
  clipDelete: (id: number) => invoke<void>("clip_delete", { id }),
  clipClear: (keepPinned: boolean) => invoke<void>("clip_clear", { keepPinned }),
  clipPause: (paused: boolean) => invoke<void>("clip_pause", { paused }),
  clipPaused: () => invoke<boolean>("clip_paused"),
  clipImportKlipper: () => invoke<number>("clip_import_klipper"),
  clipSource: () => invoke<{ klipper: boolean }>("clip_source"),

  autoList: () => invoke<Rule[]>("auto_list"),
  autoSave: (rule: Rule) => invoke<Rule>("auto_save", { rule }),
  autoDelete: (id: string) => invoke<void>("auto_delete", { id }),
  autoRunNow: (id: string) => invoke<string>("auto_run_now", { id }),
  autoLog: (limit: number) => invoke<LogEntry[]>("auto_log", { limit }),
  autoClearLog: () => invoke<void>("auto_clear_log"),

  extList: () => invoke<Extension[]>("ext_list"),
  extSetEnabled: (id: string, enabled: boolean) => invoke<Settings>("ext_set_enabled", { id, enabled }),
  extInstall: (path: string) => invoke<ExtManifest>("ext_install", { path }),
  extRemove: (id: string) => invoke<void>("ext_remove", { id }),
  extWidget: (extId: string, widgetId: string) => invoke<string>("ext_widget", { extId, widgetId }),
  extOpenFolder: () => invoke<void>("ext_open_folder"),

  dataClear: (what: "chats" | "clipboard" | "recent_apps") => invoke<void>("data_clear", { what }),
  dataExport: (path: string) => invoke<void>("data_export", { path }),
};

export function errText(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : JSON.stringify(e);
}
