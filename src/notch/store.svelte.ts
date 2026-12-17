// State for NEXUS Notch: what it shows, the event queue, and live data.
import { api, errText, type ClaudeAction, type ClaudeRequest, type MediaState, type NotchStatus, type NotificationItem, type ShelfItem, type NotchFeature } from "../lib/api";
import { app } from "../lib/state.svelte";
import { NOTCH_UNAVAILABLE } from "../lib/platform";

export type Tab = "media" | "shelf" | "notifications" | "clipboard" | "ai" | "system" | "shortcuts";
export const TABS: { id: Tab; feature: NotchFeature; label: string; icon: string }[] = [
  { id: "media", feature: "media", label: "Now playing", icon: "Music" },
  { id: "shelf", feature: "shelf", label: "Shelf", icon: "Inbox" },
  { id: "notifications", feature: "notifications", label: "Notifications", icon: "BellRing" },
  { id: "clipboard", feature: "clipboard", label: "Clipboard", icon: "Clipboard" },
  { id: "ai", feature: "ai", label: "Ask AI", icon: "Sparkles" },
  { id: "system", feature: "system", label: "System", icon: "Activity" },
  { id: "shortcuts", feature: "shortcuts", label: "NEXUS", icon: "LayoutGrid" },
];

/** Something that pops the Notch open by itself for a moment. */
export interface NotchEvent {
  id: number;
  kind: "notification" | "media" | "shelf";
  /** Higher wins: 3 critical notification, 2 notification, 1 media / shelf. */
  priority: number;
  ms: number;
  notification?: NotificationItem;
  media?: MediaState;
  text?: string;
}

/** "idle": the pill. "expanded": the panel you opened. "event": a short automatic pop-up. "drop": something is being dragged onto it. "claude": Claude waits for an answer (stays until you give one or minimise it). */
export type Mode = "idle" | "expanded" | "event" | "drop" | "claude";

/** What you picked or typed for a request so far; kept while the card is minimised. */
export interface ClaudeDraft { picks: Record<number, string[]>; custom: Record<number, string>; feedback: string }

class NotchStore {
  mode = $state<Mode>("idle");
  tab = $state<Tab>("media");
  status = $state<NotchStatus | null>(null);
  media = $state<MediaState | null>(null);
  art = $state<string>("");
  notifications = $state<NotificationItem[]>([]);
  unread = $state(0);
  shelf = $state<ShelfItem[]>([]);
  event = $state<NotchEvent | null>(null);
  /** Something inside needs the Notch to stay open (typing, dragging, an AI answer streaming). */
  holds = $state<Record<string, boolean>>({});
  hovering = $state(false);
  /** A drag from another app is over the Notch. */
  dragKind = $state<"" | "files" | "text">("");
  /** One of our Shelf items is being dragged out. */
  dragOutId = $state<string | null>(null);
  /** The AI panel's provider and model ("" = the defaults from Settings); kept while NEXUS runs. */
  aiProvider = $state("");
  aiModel = $state("");
  /** The item being dragged out was dropped back onto the Notch: not a transfer. */
  selfDropped = false;

  /** Everything Claude waits for, oldest first (NEXUS keeps the real list). */
  claude = $state<ClaudeRequest[]>([]);
  /** The one on the card. */
  claudeCurrent = $state<ClaudeRequest | null>(null);
  claudeSending = $state(false);
  claudeFlash = $state<{ ok: boolean; text: string } | null>(null);
  private claudeDrafts = $state<Record<number, ClaudeDraft>>({});
  /** A request arrived while the Notch was in use: show it as soon as that's over. */
  private claudeDue = false;

  private queue: NotchEvent[] = [];
  private eventTimer: ReturnType<typeof setTimeout> | null = null;
  private eventSeq = 0;
  private lastArtUrl = "";

  /** A drag out of the Shelf ended (from the native drag in notch.rs). */
  async finishDragOut(id: string, ok: boolean) {
    // A drop back onto the Notch reaches the page a moment after GTK ends the drag;
    // keep dragOutId set until then so it's seen as our own item (reorder), not a new one.
    await new Promise((r) => setTimeout(r, 350));
    if (this.dragOutId !== id) return;
    const self = this.selfDropped;
    this.dragOutId = null;
    this.selfDropped = false;
    // Only this item, only once another app took it; never after a drop back on the Shelf.
    if (ok && !self && this.n.shelf.remove_after_drop) {
      await api.shelfRemove(id).catch(() => {});
      await this.refreshShelf();
    }
  }

  get n() {
    return app.settings!.notch;
  }

  get tabs() {
    return TABS.filter((t) => this.n.features[t.feature] && !NOTCH_UNAVAILABLE.includes(t.feature));
  }

  get held(): boolean {
    return Object.values(this.holds).some(Boolean) || this.dragOutId !== null;
  }

  hold(key: string, on: boolean) {
    this.holds[key] = on;
  }

  get playing(): boolean {
    return this.media?.status === "Playing";
  }

  async refreshStatus() {
    try {
      this.status = await api.notchStatus();
    } catch {
      /* keep the last value */
    }
  }

  async refreshShelf() {
    try {
      this.shelf = await api.shelfList();
    } catch {
      /* not fatal */
    }
  }

  async setMedia(m: MediaState | null, announce: boolean) {
    const before = this.media;
    this.media = m;
    const url = m?.art_url ?? "";
    if (url !== this.lastArtUrl) {
      this.lastArtUrl = url;
      this.art = "";
      if (url) {
        try {
          const data = await api.mediaArt(url);
          if (this.lastArtUrl === url) this.art = data;
        } catch {
          /* no artwork */
        }
      }
    }
    const newTrack = m && m.status === "Playing" && m.title && (before?.title !== m.title || before?.player !== m.player || before?.status !== "Playing");
    if (announce && newTrack && this.n.features.media && this.n.media_events) {
      this.push({ kind: "media", priority: 1, ms: 3200, media: m });
    }
  }

  async onNotification(item: NotificationItem) {
    if (!this.n.features.notifications) return;
    this.notifications = [item, ...this.notifications.filter((x) => x.id !== item.id)].slice(0, 40);
    if (this.mode === "expanded" && this.tab === "notifications") return;
    this.unread++;
    // Respect Plasma's Do Not Disturb: only critical ones get through.
    if (this.n.critical_only_when_dnd && item.urgency < 2) {
      try {
        if (await api.notifDnd()) return;
      } catch {
        /* assume off */
      }
    }
    const secs = this.n.notification_secs;
    this.push({ kind: "notification", priority: item.urgency >= 2 ? 3 : 2, ms: (item.urgency >= 2 ? 2 : 1) * secs * 1000, notification: item });
  }

  /** Queue an event. Higher priority interrupts what's on screen; the rest wait their turn. */
  push(e: Omit<NotchEvent, "id">) {
    const ev: NotchEvent = { ...e, id: ++this.eventSeq };
    // A newer media event replaces an older waiting one.
    if (ev.kind === "media") this.queue = this.queue.filter((q) => q.kind !== "media");
    // Too many waiting notifications: keep the newest few.
    const waitingNotifs = this.queue.filter((q) => q.kind === "notification" && q.priority < 3);
    if (waitingNotifs.length >= 3) this.queue = this.queue.filter((q) => q !== waitingNotifs[0]);
    if (this.mode === "expanded" || this.mode === "drop" || this.mode === "claude" || this.held) {
      // You're using it: don't jump around. Critical ones still show next.
      if (ev.priority >= 3) this.queue.unshift(ev);
      else if (ev.kind === "notification") this.queue.push(ev);
      return;
    }
    if (this.event && this.event.priority >= ev.priority) {
      this.queue.push(ev);
      this.queue.sort((a, b) => b.priority - a.priority);
      return;
    }
    if (this.event) this.queue.unshift(this.event);
    this.show(ev);
  }

  private show(ev: NotchEvent) {
    this.event = ev;
    this.mode = "event";
    if (this.eventTimer) clearTimeout(this.eventTimer);
    this.eventTimer = setTimeout(() => this.endEvent(), ev.ms);
  }

  /** The current event is done (timed out, clicked away). Show the next or go back to idle. */
  endEvent() {
    if (this.eventTimer) clearTimeout(this.eventTimer);
    this.eventTimer = null;
    if (this.mode === "event" && this.hovering) {
      // Keep it while the pointer is on it; check again shortly.
      this.eventTimer = setTimeout(() => this.endEvent(), 800);
      return;
    }
    this.event = null;
    const next = this.queue.shift();
    if (next && this.mode !== "expanded" && this.mode !== "drop" && this.mode !== "claude") this.show(next);
    else if (this.mode === "event") this.mode = "idle";
  }

  /** After a panel closes, show anything that waited. */
  resume() {
    if (this.mode === "idle" && this.claudeDue && this.claude.length) return this.showClaude();
    if (this.mode === "idle" && !this.event && this.queue.length) this.show(this.queue.shift()!);
  }

  /** The full list from NEXUS, on every change. */
  setClaude(list: ClaudeRequest[]) {
    const known = new Set(this.claude.map((r) => r.id));
    const fresh = list.some((r) => !known.has(r.id));
    this.claude = list;
    for (const id of Object.keys(this.claudeDrafts)) if (!list.some((r) => r.id === Number(id)) && this.claudeCurrent?.id !== Number(id)) delete this.claudeDrafts[Number(id)];
    for (const r of list) this.claudeDrafts[r.id] ??= { picks: {}, custom: {}, feedback: "" };
    if (fresh) this.claudeDue = true;
    if (this.claudeSending || this.claudeFlash) return; // claudeRespond moves on when it's done
    if (this.mode === "claude" && this.claudeCurrent && !list.some((r) => r.id === this.claudeCurrent!.id)) {
      // Gone without a button here.
      this.flashClaude(true, "Already settled in Claude", 1500);
      return;
    }
    // Don't pull the panel away while you type or drag in it; the badge shows meanwhile.
    if (fresh && this.mode !== "drop" && !(this.mode === "expanded" && this.held)) this.showClaude();
  }

  showClaude() {
    if (!this.claude.length) return;
    if (this.eventTimer) clearTimeout(this.eventTimer);
    this.eventTimer = null;
    if (this.event) {
      this.queue.unshift(this.event);
      this.event = null;
    }
    if (!this.claude.some((r) => r.id === this.claudeCurrent?.id)) this.claudeCurrent = this.claude[0];
    this.claudeDue = false;
    this.holds = {};
    this.mode = "claude";
  }

  claudeShow(i: number) {
    if (this.claude[i] && !this.claudeSending) this.claudeCurrent = this.claude[i];
  }

  claudeDraft(id: number): ClaudeDraft {
    return this.claudeDrafts[id];
  }

  async claudeRespond(req: ClaudeRequest, action: ClaudeAction, extra: { answers?: Record<string, string>; message?: string } = {}) {
    if (this.claudeSending) return;
    this.claudeSending = true;
    const done = { allow: req.kind === "plan" ? "Plan approved" : "Allowed once", allow_session: "Allowed for this session", deny: req.kind === "plan" ? "Sent to Claude" : "Not allowed", answer: "Answer sent", dismiss: "Waiting for you in Claude" }[action];
    try {
      await api.claudeRespond(req.id, action, extra);
      this.flashClaude(true, done, 950);
    } catch (e) {
      this.flashClaude(false, errText(e), 3500);
    } finally {
      this.claudeSending = false;
    }
  }

  private flashClaude(ok: boolean, text: string, ms: number) {
    this.claudeFlash = { ok, text };
    setTimeout(async () => {
      this.claude = await api.claudePending().catch(() => this.claude);
      this.claudeFlash = null;
      const i = this.claude.findIndex((r) => r.id === this.claudeCurrent?.id);
      if (i < 0) this.claudeCurrent = this.claude[0] ?? null;
      if (!this.claude.length) this.claudeDue = false;
      if (this.mode === "claude" && !this.claude.length) this.close();
      else if (this.claudeDue) this.resume();
    }, ms);
  }

  /** The ordinary panel, also while Claude waits. */
  openPanel() {
    this.open(this.tab);
  }

  open(tab?: Tab) {
    if (!tab && this.claude.length) return this.showClaude();
    if (this.eventTimer) clearTimeout(this.eventTimer);
    if (this.event) {
      // Opening from a notification goes to the list; from media to the player.
      if (!tab) tab = this.event.kind === "notification" ? "notifications" : this.event.kind === "media" ? "media" : "shelf";
      this.event = null;
    }
    const available = this.tabs.map((t) => t.id);
    let t = tab ?? this.tab;
    if (!tab) {
      if (this.playing && available.includes("media")) t = "media";
      else if (this.shelf.length && available.includes("shelf") && !available.includes(this.tab)) t = "shelf";
    }
    if (!available.includes(t)) t = available[0] ?? "shortcuts";
    this.tab = t;
    if (t === "notifications") this.unread = 0;
    this.mode = "expanded";
  }

  /** Move a Shelf item so it sits where `beforeId` is. */
  moveShelf(id: string, beforeId: string) {
    const ids = this.shelf.map((x) => x.id);
    const from = ids.indexOf(id);
    const to = ids.indexOf(beforeId);
    if (from < 0 || to < 0 || from === to) return;
    ids.splice(from, 1);
    ids.splice(to, 0, id);
    this.shelf = ids.map((i) => this.shelf.find((x) => x.id === i)!);
    api.shelfReorder(ids).catch(() => this.refreshShelf());
  }

  /** `later`: something else needs the Notch for a moment; Claude's card comes back after. */
  close(later = false) {
    if (later) this.claudeDue = true;
    if (this.mode === "drop") this.dragKind = "";
    this.mode = "idle";
    this.holds = {};
    setTimeout(() => this.resume(), 400);
  }
}

export const notch = new NotchStore();

/** Format the clock the way the system does (Plasma's region / Digital Clock), unless overridden. */
export function clockFormatter(n: { clock_format: string; show_seconds: boolean }, pref: NotchStatus["clock"] | undefined): Intl.DateTimeFormat {
  const locale = pref?.locale || undefined;
  const opts: Intl.DateTimeFormatOptions = { hour: "numeric", minute: "2-digit" };
  if (n.show_seconds) opts.second = "2-digit";
  let h24: boolean | null = null;
  if (n.clock_format === "24h") h24 = true;
  else if (n.clock_format === "12h") h24 = false;
  else if (pref?.force_24h != null) h24 = pref.force_24h;
  if (h24 !== null) opts.hourCycle = h24 ? "h23" : "h12";
  if (h24 === true) opts.hour = "2-digit";
  try {
    return new Intl.DateTimeFormat(locale, opts);
  } catch {
    return new Intl.DateTimeFormat(undefined, opts);
  }
}

export function fmtTime(us: number): string {
  const s = Math.max(0, Math.floor(us / 1_000_000));
  const m = Math.floor(s / 60);
  const h = Math.floor(m / 60);
  const ss = String(s % 60).padStart(2, "0");
  return h ? `${h}:${String(m % 60).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
}

/** Icon name for a Shelf item by MIME type. */
export function shelfIcon(it: ShelfItem): string {
  if (it.kind === "text") return it.mime === "text/x-uri" ? "Link" : "FileText";
  if (it.is_dir) return "Folder";
  const m = it.mime;
  if (m.startsWith("image/")) return "Image";
  if (m.startsWith("video/")) return "Film";
  if (m.startsWith("audio/")) return "Music";
  if (m === "application/pdf") return "FileText";
  if (/zip|tar|gzip|xz|zstd|7z|rar/.test(m)) return "Package";
  if (m === "text/x-source" || m === "application/json" || m === "application/xml") return "Code";
  if (m.startsWith("text/") || m.includes("opendocument")) return "FileText";
  return "File";
}

export function shelfType(it: ShelfItem): string {
  if (it.kind === "text") return it.mime === "text/x-uri" ? "Link" : `Text · ${it.text.length.toLocaleString()} chars`;
  if (it.is_dir) return "Folder";
  const ext = it.name.includes(".") ? it.name.split(".").pop()!.toUpperCase() : "File";
  return ext.length <= 5 ? ext : "File";
}
