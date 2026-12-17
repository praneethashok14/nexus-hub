import { api, errText, type Settings, type SystemTheme } from "./api";
import { HAS_VD } from "./platform";

const ALL_SECTIONS = [
  { id: "home", label: "Home", icon: "House" },
  { id: "chat", label: "AI Chat", icon: "MessageSquare" },
  { id: "palette", label: "Command Palette", icon: "Command" },
  { id: "monitor", label: "System Monitor", icon: "Activity" },
  { id: "actions", label: "Quick Actions", icon: "Zap" },
  { id: "clipboard", label: "Clipboard", icon: "Clipboard" },
  { id: "drop", label: "Drop", icon: "Share2" },
  { id: "vd", label: "Virtual Desktop", icon: "MonitorSmartphone" },
  { id: "automation", label: "Automation", icon: "Workflow" },
  { id: "extensions", label: "Extensions", icon: "Puzzle" },
  { id: "settings", label: "Settings", icon: "Settings" },
] as const;
export type SectionId = (typeof ALL_SECTIONS)[number]["id"];
/** The sections this computer has (Virtual Desktop is Linux-only). */
export const SECTIONS = ALL_SECTIONS.filter((s) => s.id !== "vd" || HAS_VD);

interface Toast { id: number; text: string; kind: "info" | "error" }

class AppState {
  settings = $state<Settings | null>(null);
  system = $state<SystemTheme>({ dark: null, accent: null, font: null, reduce_motion: false });
  section = $state<SectionId>("home");
  paletteOpen = $state(false);
  toasts = $state<Toast[]>([]);
  /** Set by other pages to open a specific chat. */
  openChatId = $state<string | null>(null);
  /** Text to prefill in the chat box (from palette prompts). */
  chatPrefill = $state<string | null>(null);
  /** Provider and model for the next prefilled chat (`nexus --ask … --provider … --model …`). */
  chatModel = $state<{ provider: string; model: string } | null>(null);
  prefersDark = $state(false);
  /** Files handed to NEXUS Drop (Search, Shelf, `nexus --drop`), picked up by the Drop page. */
  dropPaths = $state<string[] | null>(null);
  private saveTimer: ReturnType<typeof setTimeout> | null = null;
  private toastId = 0;

  get dark(): boolean {
    const t = this.settings?.theme ?? "system";
    if (t === "dark") return true;
    if (t === "light") return false;
    return this.system.dark ?? this.prefersDark;
  }

  get accent(): string {
    const a = this.settings?.accent ?? "system";
    if (a !== "system" && /^#[0-9a-f]{6}$/i.test(a)) return a;
    return this.system.accent ?? "#3daee9";
  }

  async load() {
    this.settings = await api.settingsGet();
    await this.refreshSystemTheme();
  }

  async refreshSystemTheme() {
    try {
      this.system = await api.systemTheme();
    } catch {
      /* not fatal */
    }
  }

  /** Save after a short pause so typing in a field doesn't write on every key. */
  save(delay = 300) {
    if (this.saveTimer) clearTimeout(this.saveTimer);
    this.saveTimer = setTimeout(() => this.saveNow(), delay);
  }

  async saveNow() {
    if (!this.settings) return;
    if (this.saveTimer) clearTimeout(this.saveTimer);
    this.saveTimer = null;
    try {
      this.settings = await api.settingsSet($state.snapshot(this.settings) as Settings);
    } catch (e) {
      this.toast(errText(e), "error");
    }
  }

  /** True in the floating Nexus Search window, which hands navigation to the main window. */
  remote = false;
  /** The search window is showing a running command or AI answer: don't hide it on blur. */
  busy = false;

  /**
   * Open something in the main window: kind is "section", "palette", "chat" (an id
   * or "new"), "ask" (send text to a new chat), "ask_with" (JSON {text, provider, model}) or "prompt" (prefill a new chat).
   */
  request(kind: string, value = "") {
    if (this.remote) {
      api.searchDone(kind, value);
      return;
    }
    if (kind === "palette") this.paletteOpen = true;
    else if (kind === "drop") {
      try {
        const paths = JSON.parse(value || "[]");
        if (Array.isArray(paths)) this.dropPaths = paths.filter((p) => typeof p === "string");
      } catch {
        /* ignore */
      }
      this.go("drop");
    }
    else if (kind === "section" && SECTIONS.some((s) => s.id === value)) this.go(value as SectionId);
    else if (kind === "chat") {
      this.openChatId = value || "new";
      this.go("chat");
    } else if (kind === "ask_with") {
      let v: { text?: string; provider?: string; model?: string } = {};
      try {
        v = JSON.parse(value);
      } catch {
        return;
      }
      if (!v.text?.trim()) return;
      this.openChatId = "new";
      this.chatModel = { provider: v.provider ?? "", model: v.model ?? "" };
      this.chatPrefill = v.text;
      this.go("chat");
    } else if (kind === "ask" || kind === "prompt") {
      this.openChatId = "new";
      this.chatPrefill = kind === "prompt" && !value.endsWith("\n\n") ? value + "\n\n" : value;
      this.go("chat");
    }
  }

  /** Close the search window after a local action (no-op in the main window). */
  finished() {
    if (this.remote) api.searchDone("", "");
  }

  go(id: SectionId) {
    this.section = id;
    this.paletteOpen = false;
  }

  toast(text: string, kind: "info" | "error" = "info") {
    const id = ++this.toastId;
    this.toasts.push({ id, text, kind });
    setTimeout(() => (this.toasts = this.toasts.filter((t) => t.id !== id)), kind === "error" ? 7000 : 3500);
  }

  async attempt<T>(fn: () => Promise<T>, ok?: string): Promise<T | undefined> {
    try {
      const r = await fn();
      if (ok) this.toast(ok);
      return r;
    } catch (e) {
      this.toast(errText(e), "error");
      return undefined;
    }
  }
}

export const app = new AppState();
