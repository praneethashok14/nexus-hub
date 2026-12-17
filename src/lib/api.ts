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
  ai: { default_provider: string; providers: Record<string, ProviderConfig>; max_tokens: number; tools: AiTools };
  clipboard: { enabled: boolean; max_items: number; poll_ms: number; ignore_secrets: boolean };
  startup: { autostart: boolean; start_hidden: boolean; close_to_tray: boolean };
  search: { engine: string; custom_url: string; files: boolean; settings_pages: boolean };
  notch: NotchSettings;
  drop: DropSettings;
  vd: VdSettings;
  disabled_extensions: string[];
}
export interface VdStreamConfig { preset: string; encoder: "auto" | "hardware" | "software"; adaptive: boolean }
export interface VdSettings { enabled: boolean; port: number; name: string; mdns: boolean; show_on_request: boolean; stream: VdStreamConfig }
// NEXUS Virtual Desktop (types mirror vd/src/proto.rs)
export interface VdDevice {
  id: string; name: string; platform: string; form: string; paired_at: number; last_seen: number; last_address: string;
  caps: VdCaps; online: boolean; allow_view: boolean; allow_input: boolean; placement: VdPlacement; display: string | null;
}
export interface VdInputStatus { state: "off" | "starting" | "on" | "error"; error: string | null; remembered: boolean; devices: string[]; conns: number[] }
export interface VdPlacement { side: "right" | "left" | "above" | "below"; relative_to: string; scale: number }
export interface VdLayoutEntry { device: string; mode: "mirror" | "extend"; quality: VdQuality; placement: VdPlacement }
export interface VdLayout { id: string; name: string; entries: VdLayoutEntry[]; created_at: number }
export interface VdConnection {
  id: number; state: "hello" | "pairing" | "authenticated"; device: string | null; name: string; platform: string; address: string;
  since: number; rtt_ms: number | null; rtt_avg_ms: number | null; caps: VdCaps; mirror: VdViewer | null;
}
export interface VdClientStats { fps: number; decode_ms: number; display_ms: number; decoded: number; dropped: number; kbps: number; width: number; height: number }
export interface VdViewer { state: "approval" | "starting" | "streaming"; mode: "mirror" | "extend"; session: number | null; since: number; sent_fps: number; sent_kbps: number; dropped: number; client: VdClientStats }
export interface VdSession {
  id: number; kind: "mirror" | "extend"; device: string | null; device_name: string; output: string | null;
  state: "starting" | "running" | "idle"; source_kind: "portal" | "test"; source: string; encoder: string; hardware: boolean; preset: string;
  width: number; height: number; fps: number; target_kbps: number; bitrate_kbps: number; measured_kbps: number; measured_fps: number;
  encode_ms: number; frames: number; viewers: number; started_at: number;
}
export interface VdViewRequest { id: string; mode: "mirror" | "extend"; conn: number; device: string; name: string; platform: string; address: string; received_at: number; expires_at: number }
export interface VdEncoder { element: string; label: string; hardware: boolean; works: boolean; detail: string }
export interface VdQuality { preset: string; height?: number; fps?: number; kbps?: number }
export interface VdPairing { code: string; display_code: string; expires_at: number; urls: string[]; qr_svg: string }
export interface VdRequest {
  id: string; name: string; platform: string; form: string; address: string; check: string; caps: VdCaps; received_at: number; expires_at: number;
}
export interface VdCodec { webcodecs: boolean | null; smooth: boolean | null; power_efficient: boolean | null }
/** Measured by the device's browser; any part may be missing. */
export interface VdCaps {
  form?: string; browser?: string;
  screen?: { width: number; height: number; css_width: number; css_height: number; dpr: number; orientation: string | null };
  input?: { touch_points: number; pointer: string; hover: boolean; gamepad: boolean };
  video?: { webcodecs: boolean; webrtc: boolean; webrtc_codecs: string[] | null; decode: Record<string, VdCodec> };
  display?: { refresh_hz: number | null; fullscreen: boolean; wake_lock: boolean; hdr: boolean };
  spatial?: boolean;
  battery?: { level: number; charging: boolean } | null;
  network?: { type: string | null; effective_type: string | null; downlink_mbps: number | null } | null;
  standalone?: boolean;
}
export interface VdStatus {
  version: string; pid: number; started_at: number; configured: boolean; config: { port: number; name: string; mdns: boolean };
  listening: boolean; listen_error: string | null; host_id: string; host_name: string; ca_fingerprint: string; urls: string[];
  addresses: { interface: string; ip: string }[]; mdns: { active: boolean; host_name: string; error: string | null };
  devices: VdDevice[]; connections: VdConnection[]; pairing: VdPairing | null; requests: VdRequest[];
  sessions: VdSession[]; mirror_error: string | null; view_requests: VdViewRequest[]; source_remembered: boolean;
  virtual_remembered: boolean; plasma: string | null; layouts: VdLayout[]; active_layout: string | null;
  input?: VdInputStatus;
}
export interface VdState { enabled: boolean; running: boolean; error: string | null; status: VdStatus | null }
export interface VdCheck { id: string; label: string; state: "ok" | "warn" | "missing" | "info"; detail: string }
export interface VdOutput {
  id: number; name: string; enabled: boolean; connected: boolean; primary: boolean; x: number; y: number; width: number; height: number;
  scale: number; rotation: number; refresh: number; kind: "physical" | "virtual"; modes: string[];
}
export interface VdDisplays { source: string; error: string | null; outputs: VdOutput[] }
export interface DropSettings {
  enabled: boolean;
  receive: boolean;
  device_name: string;
  receive_dir: string;
  show_on_request: boolean;
  localsend: { enabled: boolean; port: number; https: boolean; pin: string };
  airdrop: { enabled: boolean; interface: string; python: string };
}
export interface DropRoute { protocol: "localsend" | "airdrop"; id: string; address: string; port: number; last_seen: number; detail: string }
export interface DropDevice { id: string; name: string; kind: string; model: string | null; routes: DropRoute[]; preferred: "localsend" | "airdrop" }
export interface DropRequest {
  id: string; protocol: "localsend" | "airdrop"; sender: string; sender_kind: string; sender_model: string | null; address: string;
  fingerprint: string | null; files: { name: string; size: number; mime: string }[]; total: number; message: string | null;
  urls: string[]; preview: string | null; dest: string; free_space: number | null; received_at: number; expires_at: number;
}
export interface DropTransferFile { name: string; size: number; done: number; state: string; path: string | null; error: string | null }
export interface DropTransfer {
  id: string; direction: "send" | "receive"; protocol: "localsend" | "airdrop"; peer: string; peer_kind: string;
  files: DropTransferFile[]; total: number; done: number;
  state: "preparing" | "waiting" | "pin" | "transferring" | "done" | "declined" | "failed" | "cancelled";
  error: string | null; started: number; finished: number | null; speed: number; measurable: boolean;
  location: string | null; message: string | null;
}
export interface DropStatus { state: "off" | "starting" | "ready" | "unavailable" | "error" | ""; message: string }
export interface DropSnapshot {
  name: string; receiving: boolean; fingerprint: string; port: number;
  localsend: DropStatus; airdrop: DropStatus; devices: DropDevice[]; requests: DropRequest[]; transfers: DropTransfer[];
}
export interface DropHistory {
  id: string; direction: "send" | "receive"; protocol: string; peer: string; peer_kind: string; items: string[];
  count: number; bytes: number; status: string; error: string | null; location: string | null; message: string | null;
  started: number; finished: number;
}
export interface AirDropCheck { ready: boolean; summary: string; interface: string; items: { id: string; label: string; ok: boolean | null; detail: string }[] }
export interface NetCheck { interfaces: [string, string][]; port: number; server: boolean; multicast: boolean; firewall: string; firewall_hint: string }
export interface StagedItem { path: string; name: string; is_dir: boolean; size: number }
export type NotchFeature = "media" | "notifications" | "clipboard" | "ai" | "system" | "shortcuts" | "shelf";
export interface NotchSettings {
  enabled: boolean;
  /** "island": floating pill. "notch": attached to the top edge, always centred. */
  style: "island" | "notch";
  /** Notch style: collapsed size in logical px, 0 = follow `size`. */
  notch_width: number;
  notch_height: number;
  position: "center" | "left" | "right";
  monitor: string;
  margin_top: number;
  respect_panels: boolean;
  over_fullscreen: boolean;
  expand_on: "hover" | "click";
  collapse_delay_secs: number;
  features: Record<NotchFeature, boolean>;
  animations: "smooth" | "reduced" | "off";
  animation_speed: number;
  theme: "nexus" | "light" | "dark";
  size: "compact" | "regular" | "large";
  translucency: number;
  accent_glow: boolean;
  clock_format: "system" | "12h" | "24h";
  show_seconds: boolean;
  show_date: boolean;
  show_battery: boolean;
  show_battery_percent: boolean;
  notification_secs: number;
  critical_only_when_dnd: boolean;
  media_events: boolean;
  claude: boolean;
  shelf: { expand_on_drag: boolean; remove_after_drop: boolean; show_count: boolean; max_items: number };
}
/** Something Claude Code waits for (src-tauri/src/claude.rs). */
export interface ClaudeRequest {
  id: number; kind: "permission" | "question" | "plan"; tool: string; title: string; description: string; context: string;
  command: string; file: string; changes: { old: string; new: string }[]; details: string; plan: string;
  questions: { question: string; header?: string; multiSelect?: boolean; options?: { label: string; description?: string }[] }[] | null;
  cwd: string; project: string; agent: string; session: string; session_scope: string; cut: boolean; at: number;
}
export type ClaudeAction = "allow" | "allow_session" | "deny" | "answer" | "dismiss";
export interface ClaudeStatus { connected: boolean; outdated: boolean; hooks_off: boolean; claude_found: boolean; path: string; waiting: number; error: string }
export interface Power { percent: number; charging: boolean; plugged: boolean; full: boolean; minutes_left: number | null }
export interface NotchStatus {
  power: Power | null;
  clock: { locale: string; force_24h: boolean | null };
  shelf_count: number;
  window: { mode: string; wayland: boolean; layer_shell: boolean; hw_notch: { w: number; h: number } | null };
}
export interface NetStatus { connected: boolean; kind: string; iface: string; name: string }
export interface MediaState {
  player: string; identity: string; desktop_entry: string; status: "Playing" | "Paused" | "Stopped" | string;
  title: string; artist: string; album: string; art_url: string; length_us: number; position_us: number; rate: number;
  can_next: boolean; can_prev: boolean; can_pause: boolean; can_play: boolean; can_seek: boolean;
}
export interface NotificationItem { id: number; app_name: string; summary: string; body: string; icon: string | null; desktop_entry: string; urgency: number; at: number }
export interface ShelfItem {
  id: string; kind: "file" | "text"; path: string; uri: string; text: string; name: string; mime: string;
  size: number; is_dir: boolean; missing: boolean; added_at: number;
}
export interface Rect { x: number; y: number; w: number; h: number }
export interface SystemTheme { dark: boolean | null; accent: string | null; font: string | null; reduce_motion: boolean }
export interface AppInfo { version: string; data_dir: string; extensions_dir: string; wallet: { Ok?: null; Err?: string }; session: string; os: string }
export interface ProviderInfo { id: string; name: string; needs_key: boolean; key_optional: boolean; default_endpoint: string; key_url: string }
export interface Conversation { id: string; title: string; provider: string; model: string; system_prompt: string; created_at: number; updated_at: number; tools: string[] | null }
/** `tools`: JSON list of ToolActivity for a reply that used tools, else "". */
export interface Message { id: number; role: "user" | "assistant"; content: string; provider: string; model: string; error: boolean; created_at: number; tools: string }
export interface ToolInfo { id: string; name: string; description: string; private: boolean; asks_first: boolean }
/** One tool call shown in a reply. `ok` is null while it runs; `confirm` while it waits for you. */
export interface ToolActivity { id: string; name: string; label: string; ok: boolean | null; summary: string; confirm?: { title: string; detail: string } | null }
export interface AiTools { enabled: string[]; search_engine: "duckduckgo" | "searxng" | "ollama"; searxng_url: string; max_rounds: number; allow_local_urls: boolean }
export function parseToolActivity(json: string): ToolActivity[] {
  if (!json) return [];
  try {
    return (JSON.parse(json) as ToolActivity[]).map((a) => ({ ...a, confirm: null }));
  } catch {
    return [];
  }
}
/** Apply a tool event to a live activity list (returns true if it was one). */
export function applyToolEvent(list: ToolActivity[], ev: ChatEvent): boolean {
  if (ev.type === "tool_start") list.push({ id: ev.id, name: ev.name, label: ev.label, ok: null, summary: "", confirm: null });
  else if (ev.type === "tool_confirm") {
    const a = list.find((x) => x.id === ev.id);
    if (a) a.confirm = { title: ev.title, detail: ev.detail };
  } else if (ev.type === "tool_end") {
    const a = list.find((x) => x.id === ev.id);
    if (a) Object.assign(a, { ok: ev.ok, summary: ev.summary, confirm: null });
  } else return false;
  return true;
}
export type ChatEvent =
  | { type: "start"; conversation_id: string }
  | { type: "delta"; text: string }
  | { type: "done"; message_id: number; stopped: boolean }
  | { type: "error"; message: string; message_id: number }
  | { type: "tool_start"; id: string; name: string; label: string; args: unknown }
  | { type: "tool_end"; id: string; ok: boolean; summary: string }
  | { type: "tool_confirm"; id: string; title: string; detail: string }
  | { type: "notice"; text: string };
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
  settingsReset: (part: "home" | "sidebar" | "appearance" | "notch") => invoke<Settings>("settings_reset", { part }),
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
  chatSetTools: (id: string, tools: string[] | null) => invoke<void>("chat_set_tools", { id, tools }),
  chatToolConfirm: (id: string, allow: boolean) => invoke<boolean>("chat_tool_confirm", { id, allow }),
  aiToolsList: () => invoke<ToolInfo[]>("ai_tools_list"),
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

  notchStatus: () => invoke<NotchStatus>("notch_status"),
  notchNet: () => invoke<NetStatus>("notch_net"),
  notchInputRegion: (rects: Rect[]) => invoke<void>("notch_input_region", { rects }),
  notchKeyboard: (mode: "none" | "on_demand" | "grab") => invoke<void>("notch_keyboard", { mode }),
  claudePending: () => invoke<ClaudeRequest[]>("claude_pending"),
  claudeRespond: (id: number, action: ClaudeAction, extra: { answers?: Record<string, string>; message?: string } = {}) =>
    invoke<void>("claude_respond", { id, action, answers: extra.answers ?? null, message: extra.message ?? null }),
  claudeStatus: () => invoke<ClaudeStatus>("claude_status"),
  claudeConnect: (on: boolean) => invoke<ClaudeStatus>("claude_connect", { on }),
  notchMonitors: () => invoke<string[]>("notch_monitors"),
  notchOpen: (kind: string, value = "") => invoke<void>("notch_open", { kind, value }),
  mediaState: () => invoke<MediaState | null>("media_state"),
  mediaControl: (player: string, action: string, offsetUs?: number) => invoke<void>("media_control", { player, action, offsetUs }),
  mediaArt: (url: string) => invoke<string>("media_art", { url }),
  notifList: () => invoke<NotificationItem[]>("notif_list"),
  notifDismiss: (id: number) => invoke<void>("notif_dismiss", { id }),
  notifClear: () => invoke<void>("notif_clear"),
  notifDnd: () => invoke<boolean>("notif_dnd"),
  shelfList: () => invoke<ShelfItem[]>("shelf_list"),
  shelfAddFiles: (paths: string[]) => invoke<{ added: number; duplicates: number; skipped: number; full: boolean }>("shelf_add_files", { paths }),
  shelfAddText: (text: string) => invoke<ShelfItem | null>("shelf_add_text", { text }),
  shelfRemove: (id: string) => invoke<boolean>("shelf_remove", { id }),
  shelfClear: () => invoke<void>("shelf_clear"),
  shelfReorder: (ids: string[]) => invoke<void>("shelf_reorder", { ids }),
  shelfReveal: (path: string) => invoke<void>("shelf_reveal", { path }),
  shelfDrag: (id: string) => invoke<void>("shelf_drag", { id }),

  dropState: () => invoke<DropSnapshot>("drop_state"),
  dropHistory: (limit?: number) => invoke<DropHistory[]>("drop_history", { limit }),
  dropHistoryClear: () => invoke<void>("drop_history_clear"),
  dropRefresh: (scan = false) => invoke<void>("drop_refresh", { scan }),
  dropSend: (device: string, paths: string[], text: string | null = null, protocol: string | null = null) =>
    invoke<string>("drop_send", { device, paths, text, protocol }),
  dropDecide: (id: string, accept: boolean) => invoke<void>("drop_decide", { id, accept }),
  dropCancel: (id: string) => invoke<void>("drop_cancel", { id }),
  dropSendPin: (id: string, pin: string | null) => invoke<void>("drop_send_pin", { id, pin }),
  dropDismiss: (id: string | null = null) => invoke<void>("drop_dismiss", { id }),
  dropAirdropCheck: () => invoke<AirDropCheck>("drop_airdrop_check"),
  dropNetworkCheck: () => invoke<NetCheck>("drop_network_check"),
  /** Open the Dashboard's Drop page with these files ready to send (Search, Shelf). */
  dropStage: (paths: string[]) => invoke<void>("drop_stage", { paths }),
  dropReveal: (path: string) => invoke<void>("drop_reveal", { path }),
  dropDescribe: (paths: string[]) => invoke<StagedItem[]>("drop_describe", { paths }),

  vdStatus: () => invoke<VdState>("vd_status"),
  vdPlatform: () => invoke<VdCheck[]>("vd_platform"),
  vdDisplays: () => invoke<VdDisplays>("vd_displays"),
  vdPairStart: () => invoke<VdPairing>("vd_pair_start"),
  vdPairCancel: () => invoke<void>("vd_pair_cancel"),
  vdPairDecide: (id: string, accept: boolean) => invoke<void>("vd_pair_decide", { id, accept }),
  vdDeviceRename: (id: string, name: string) => invoke<void>("vd_device_rename", { id, name }),
  vdDeviceRevoke: (id: string) => invoke<void>("vd_device_revoke", { id }),
  vdDeviceDisconnect: (id: string) => invoke<number>("vd_device_disconnect", { id }),
  vdRestart: () => invoke<void>("vd_restart"),
  vdViewDecide: (id: string, decision: "once" | "always" | "decline") => invoke<void>("vd_view_decide", { id, decision }),
  vdDeviceAllowView: (id: string, allow: boolean) => invoke<void>("vd_device_allow_view", { id, allow }),
  vdDeviceAllowInput: (id: string, allow: boolean) => invoke<void>("vd_device_allow_input", { id, allow }),
  vdInputForget: () => invoke<void>("vd_input_forget"),
  vdMirrorStop: (conn?: number) => invoke<void>("vd_mirror_stop", { conn: conn ?? null }),
  vdMirrorQuality: (quality: VdQuality, session?: number) => invoke<void>("vd_mirror_quality", { quality, session: session ?? null }),
  vdMirrorForgetSource: (virtualScreen = false) => invoke<void>("vd_mirror_forget_source", { virtualScreen }),
  vdSessionStop: (id: number) => invoke<void>("vd_session_stop", { id }),
  vdDevicePlacement: (id: string, placement: VdPlacement) => invoke<void>("vd_device_placement", { id, placement }),
  vdDisplayPlace: (output: string, placement: VdPlacement) => invoke<void>("vd_display_place", { output, placement }),
  vdLayoutSave: (name: string, entries?: VdLayoutEntry[]) => invoke<VdLayout>("vd_layout_save", { name, entries: entries ?? null }),
  vdLayoutApply: (id: string) => invoke<number>("vd_layout_apply", { id }),
  vdLayoutStop: () => invoke<void>("vd_layout_stop"),
  vdLayoutDelete: (id: string) => invoke<void>("vd_layout_delete", { id }),
  vdLayoutRename: (id: string, name: string) => invoke<void>("vd_layout_rename", { id, name }),
  vdEncoders: (fresh = false) => invoke<VdEncoder[]>("vd_encoders", { fresh }),

  dataClear: (what: "chats" | "clipboard" | "recent_apps" | "shelf") => invoke<void>("data_clear", { what }),
  dataExport: (path: string) => invoke<void>("data_export", { path }),
};

export function errText(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : JSON.stringify(e);
}
