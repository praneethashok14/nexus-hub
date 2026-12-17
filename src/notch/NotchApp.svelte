<script lang="ts">
  // NEXUS Notch: a Dynamic Island-style surface at the top of the screen.
  // The window is a fixed transparent canvas; this page draws the surface, animates
  // it between states, and tells NEXUS which rectangle should take input.
  // Its shape and place come from the chosen style (layouts.ts: Island or Notch);
  // the content and behaviour here are the same for both.
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { convertFileSrc } from "@tauri-apps/api/core";
  import { blur, fade } from "svelte/transition";
  import { app } from "../lib/state.svelte";
  import { api, type ClaudeRequest, type MediaState, type NotificationItem, type Settings } from "../lib/api";
  import Icon from "../components/Icon.svelte";
  import BatteryIcon from "./BatteryIcon.svelte";
  import Bars from "./Bars.svelte";
  import Art from "./Art.svelte";
  import MediaView from "./MediaView.svelte";
  import ShelfView from "./ShelfView.svelte";
  import NotifView from "./NotifView.svelte";
  import ClipView from "./ClipView.svelte";
  import AiView from "./AiView.svelte";
  import SystemView from "./SystemView.svelte";
  import ShortcutsView from "./ShortcutsView.svelte";
  import ClaudeView from "./ClaudeView.svelte";
  import { notch, clockFormatter, type Tab } from "./store.svelte";
  import { layoutFor, SIZES } from "./layouts";

  /** Permission, plan and question cards glow in their own colour. */
  const CLAUDE_COLORS = { permission: "#ffb340", plan: "#46d3b4", question: "#7aa7ff" } as const;

  let ready = $state(false);
  let now = $state(new Date());
  let w = $state(176);
  let h = $state(34);
  let current: HTMLElement | null = null;

  const n = $derived(app.settings?.notch);
  const sz = $derived(SIZES[n?.size ?? "regular"]);
  const layout = $derived(n ? layoutFor(n, notch.status?.window.hw_notch ?? null) : null);
  const attached = $derived(layout?.style === "notch");
  /** Wrapped around a real camera notch (macOS): solid black so it reads as one piece. */
  const cam = $derived(attached && !!layout?.camera);
  const motion = $derived(app.system.reduce_motion ? (n?.animations === "off" ? "off" : "reduced") : (n?.animations ?? "smooth"));
  const dur = $derived(motion === "off" ? 0 : Math.round((motion === "smooth" ? 520 : 220) * (n?.animation_speed ?? 1)));
  // The Notch style is dark glass like a real notch unless Light is picked on purpose.
  const dark = $derived(cam || (attached ? n?.theme !== "light" : n?.theme === "nexus" ? app.dark : n?.theme !== "light"));
  const fmt = $derived(n ? clockFormatter(n, notch.status?.clock) : null);
  const time = $derived(fmt ? fmt.format(now) : "");
  const date = $derived(
    n?.show_date ? new Intl.DateTimeFormat(notch.status?.clock.locale || undefined, { weekday: "short", day: "numeric" }).format(now) : "",
  );
  const power = $derived(n?.show_battery ? (notch.status?.power ?? null) : null);
  const mode = $derived(notch.mode);
  const radius = $derived(layout ? layout.radius(mode, h) : `${h / 2}px`);

  // ---- theme on the root element ----
  $effect(() => {
    if (!n) return;
    const r = document.documentElement;
    r.classList.add("notch-window");
    r.classList.toggle("n-dark", dark);
    r.classList.toggle("n-light", !dark);
    // A notch reads as part of the screen, so it stays a little more solid.
    const a = Math.max(attached ? 0.74 : 0.55, 0.98 - n.translucency * 0.0042);
    r.style.setProperty("--n-bg", cam ? "#000" : dark ? `rgba(14,14,17,${a})` : `rgba(250,250,252,${Math.min(0.97, a + 0.08)})`);
    r.style.setProperty("--n-accent", app.accent);
    r.style.setProperty("--n-dur", `${dur}ms`);
    r.style.setProperty("--n-dur-s", `${Math.round(dur * 0.6)}ms`);
    r.style.setProperty("--n-ease", motion === "smooth" ? "cubic-bezier(0.32, 1.28, 0.52, 1)" : "cubic-bezier(0.25, 0.8, 0.3, 1)");
    r.style.setProperty("--n-font", `${sz.font}px`);
    if (app.system.font) r.style.setProperty("--font", `"${app.system.font}", system-ui, sans-serif`);
  });

  // ---- content transitions ----
  const tin = (node: Element) => (motion === "smooth" ? blur(node, { duration: dur * 0.7, delay: dur * 0.18, amount: 6 }) : fade(node, { duration: dur * 0.6 }));
  const tout = (node: Element) => (motion === "smooth" ? blur(node, { duration: dur * 0.3, amount: 6 }) : fade(node, { duration: dur * 0.3 }));

  /** The newest content layer decides the pill's size. */
  function measure(node: HTMLElement) {
    current = node;
    const update = () => {
      if (current !== node) return;
      w = Math.ceil(node.offsetWidth);
      h = Math.ceil(node.offsetHeight);
    };
    const ro = new ResizeObserver(update);
    ro.observe(node);
    update();
    return {
      destroy() {
        ro.disconnect();
        if (current === node) current = null;
      },
    };
  }

  // ---- input region: only the pill takes clicks and drops ----
  let sent = { x: 0, y: 0, w: 0, h: 0 };
  let shrinkTimer: ReturnType<typeof setTimeout> | null = null;
  $effect(() => {
    if (!ready || !layout) return;
    const target = layout.inputRect(mode, w, h);
    // Growing: take the bigger area at once. Shrinking: keep it until the animation ends.
    const x1 = Math.min(sent.x, target.x);
    const union = sent.w ? { x: x1, y: 0, w: Math.max(sent.x + sent.w, target.x + target.w) - x1, h: Math.max(sent.h, target.h) } : target;
    sent = union;
    api.notchInputRegion([union]);
    if (shrinkTimer) clearTimeout(shrinkTimer);
    shrinkTimer = setTimeout(() => {
      sent = target;
      api.notchInputRegion([target]);
    }, dur + 120);
  });

  // ---- keyboard: never take it unless you're using the panel ----
  $effect(() => {
    if (ready) api.notchKeyboard(mode === "expanded" || mode === "claude" ? "on_demand" : "none");
  });

  // ---- hover / click ----
  let hoverTimer: ReturnType<typeof setTimeout> | null = null;
  let leaveTimer: ReturnType<typeof setTimeout> | null = null;
  function enter() {
    notch.hovering = true;
    if (leaveTimer) clearTimeout(leaveTimer);
    if (mode === "idle" && n?.expand_on === "hover") {
      hoverTimer = setTimeout(() => {
        if (notch.hovering && notch.mode === "idle") notch.open();
      }, 280);
    }
  }
  function leave() {
    notch.hovering = false;
    if (hoverTimer) clearTimeout(hoverTimer);
    scheduleClose();
  }
  function scheduleClose() {
    if (leaveTimer) clearTimeout(leaveTimer);
    leaveTimer = setTimeout(() => {
      if (!notch.hovering && !notch.held && notch.mode === "expanded") notch.close();
    }, (n?.collapse_delay_secs ?? 0.8) * 1000);
  }
  $effect(() => {
    // Something stopped holding it open (answer done, drag over) while the pointer is away.
    if (!notch.held && !notch.hovering && mode === "expanded") scheduleClose();
  });
  function pillClick(e: MouseEvent) {
    if (mode === "idle" || mode === "event") {
      e.stopPropagation();
      notch.open();
    }
  }
  function onKey(e: KeyboardEvent) {
    if (e.key === "Escape" && mode !== "idle") {
      e.preventDefault();
      notch.close();
    } else if (mode === "expanded" && e.ctrlKey && /^[1-7]$/.test(e.key)) {
      const t = notch.tabs[Number(e.key) - 1];
      if (t) selectTab(t.id);
    }
  }
  function selectTab(t: Tab) {
    notch.tab = t;
    if (t === "notifications") notch.unread = 0;
  }

  // ---- drag and drop onto the Notch (Shelf) ----
  let dragLeaveTimer: ReturnType<typeof setTimeout> | null = null;
  let modeBeforeDrop: "idle" | "expanded" = "idle";
  function dragEnter(kind: "files" | "text") {
    if (!n?.features.shelf) return;
    if (dragLeaveTimer) clearTimeout(dragLeaveTimer);
    if (notch.dragKind) return;
    notch.dragKind = kind;
    if (mode === "expanded" && notch.tab === "shelf") return; // the open Shelf is the drop target
    if (!n.shelf.expand_on_drag) return;
    if (mode === "claude") notch.close(true); // comes back after the drop
    modeBeforeDrop = mode === "expanded" ? "expanded" : "idle";
    notch.event = null;
    notch.mode = "drop";
  }
  function dragLeave() {
    if (dragLeaveTimer) clearTimeout(dragLeaveTimer);
    dragLeaveTimer = setTimeout(() => {
      notch.dragKind = "";
      if (notch.mode === "drop") {
        notch.mode = modeBeforeDrop;
        if (modeBeforeDrop === "idle") notch.resume();
      }
    }, 280);
  }
  let added = $state("");
  async function dropped(p: Promise<unknown>) {
    if (dragLeaveTimer) clearTimeout(dragLeaveTimer);
    notch.dragKind = "";
    try {
      const r = (await p) as { added?: number; duplicates?: number; full?: boolean } | null;
      added = r && "added" in r ? (r.full ? "Shelf is full" : r.added ? `Added ${r.added}` : "Already on the Shelf") : r ? "Added" : "Nothing to add";
    } catch {
      added = "Couldn't add that";
    }
    await notch.refreshShelf();
    notch.open("shelf");
    setTimeout(() => (added = ""), 1800);
    if (!notch.hovering) scheduleClose();
  }

  function shelfTargetAt(x: number, y: number): string | null {
    const el = document.elementFromPoint(x, y)?.closest("[data-shelf]") as HTMLElement | null;
    return el?.dataset.shelf ?? null;
  }

  function onDragEnterDom(e: DragEvent) {
    if (notch.dragOutId) return; // one of ours
    const types = Array.from(e.dataTransfer?.types ?? []);
    // Files (WebKitGTK shows them as "Files" or a bare uri-list) arrive through the window's drop events.
    if (types.includes("Files") || (types.includes("text/uri-list") && !types.includes("text/plain"))) dragEnter("files");
    else if (types.some((t) => t === "text/plain" || t === "text/uri-list" || t === "text/html")) dragEnter("text");
  }
  function onDragOverDom(e: DragEvent) {
    if (notch.dragOutId) return;
    if (!n?.features.shelf) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
    if (dragLeaveTimer) clearTimeout(dragLeaveTimer);
  }
  function onDragLeaveDom(e: DragEvent) {
    if (notch.dragOutId) return;
    // Only when the pointer left the page, not when moving between elements.
    if (!e.relatedTarget) dragLeave();
  }
  function onDropDom(e: DragEvent) {
    if (notch.dragOutId || !n?.features.shelf) return;
    e.preventDefault();
    const dt = e.dataTransfer;
    if (!dt) return;
    const uris = dt.getData("text/uri-list").split(/\r?\n/).map((l) => l.trim()).filter((l) => l && !l.startsWith("#"));
    const text = dt.getData("text/plain");
    if (uris.length && uris.every((u) => u.startsWith("file://"))) dropped(api.shelfAddFiles(uris));
    else if (text.trim()) dropped(api.shelfAddText(text));
    else if (uris.length) dropped(api.shelfAddText(uris.join("\n")));
    else dragLeave();
  }

  // ---- clock ----
  function startClock() {
    let t: ReturnType<typeof setTimeout>;
    const tick = () => {
      now = new Date();
      const ms = n?.show_seconds ? 1000 - (Date.now() % 1000) : 60000 - (Date.now() % 60000);
      t = setTimeout(tick, ms + 15);
    };
    tick();
    return () => clearTimeout(t);
  }
  $effect(() => {
    n?.show_seconds;
    return startClock();
  });

  onMount(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    app.prefersDark = mq.matches;
    mq.addEventListener("change", (e) => (app.prefersDark = e.matches));
    const unsubs: Promise<() => void>[] = [
      listen<Settings>("settings-changed", (e) => (app.settings = e.payload)),
      listen<MediaState | null>("media-changed", (e) => notch.setMedia(e.payload, true)),
      listen<NotificationItem>("notification", (e) => notch.onNotification(e.payload)),
      listen<ClaudeRequest[]>("claude-changed", (e) => notch.setClaude(e.payload)),
      listen("shelf-changed", () => notch.refreshShelf()),
      // macOS: the window only takes the mouse over the pill, so hover comes from the backend.
      listen<boolean>("notch-pointer", (e) => (e.payload ? enter() : leave())),
      listen<{ id: string; ok: boolean }>("shelf-drag-end", (e) => notch.finishDragOut(e.payload.id, e.payload.ok)),
      getCurrentWebview().onDragDropEvent((ev) => {
        const p = ev.payload;
        const dpr = window.devicePixelRatio || 1;
        if (notch.dragOutId) {
          // An item from the Shelf dropped back on the Shelf: reorder, don't remove.
          if (p.type === "drop") {
            notch.selfDropped = true;
            const target = shelfTargetAt(p.position.x / dpr, p.position.y / dpr);
            if (target) notch.moveShelf(notch.dragOutId, target);
          }
          return;
        }
        if (p.type === "enter") dragEnter("files");
        else if (p.type === "over") {
          if (dragLeaveTimer) clearTimeout(dragLeaveTimer);
        } else if (p.type === "drop") {
          if (n?.features.shelf) dropped(api.shelfAddFiles(p.paths));
        } else if (p.type === "leave") dragLeave();
      }),
    ];
    const status = setInterval(() => notch.refreshStatus(), 5000);
    app.load().then(async () => {
      await Promise.all([notch.refreshStatus(), notch.refreshShelf()]);
      notch.notifications = await api.notifList().catch(() => []);
      notch.setMedia(await api.mediaState().catch(() => null), false);
      ready = true;
      // Anything that was already waiting before this page loaded.
      notch.setClaude(await api.claudePending().catch(() => []));
    });
    return () => {
      clearInterval(status);
      unsubs.forEach((u) => u.then((f) => f()));
    };
  });

  const VIEWS: Record<Tab, any> = {
    media: MediaView, shelf: ShelfView, notifications: NotifView, clipboard: ClipView, ai: AiView, system: SystemView, shortcuts: ShortcutsView,
  };
  const View = $derived(VIEWS[notch.tab]);
</script>

<svelte:window onkeydown={onKey} ondragenter={onDragEnterDom} ondragover={onDragOverDom} ondragleave={onDragLeaveDom} ondrop={onDropDom} />

{#if ready && n && layout}
  <div class="stage" class:left={layout.align === "left"} class:right={layout.align === "right"} class:attached class:cam>
    <div class="shell" class:lift={mode !== "expanded" && mode !== "claude" && mode !== "drop"} style={`--n-shoulder:${layout.shoulder}px`}>
    {#if layout.shoulder}<span class="shoulder l" aria-hidden="true"></span><span class="shoulder r" aria-hidden="true"></span>{/if}
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
    <div class="pill" class:expanded={mode === "expanded" || mode === "claude"} class:claude={mode === "claude"} class:event={mode === "event"} class:drop={mode === "drop"} class:glow={n.accent_glow && mode !== "idle"}
      class:hot={notch.dragKind !== ""}
      style={`width:${w}px;height:${h}px;border-radius:${radius}${mode === "claude" && notch.claudeCurrent ? `;--n-accent:${CLAUDE_COLORS[notch.claudeCurrent.kind]}` : ""}`}
      role="region" aria-label="NEXUS Notch"
      onpointerenter={enter} onpointerleave={leave} onclick={pillClick}>
      {#key mode === "claude" ? "claude" : mode === "expanded" ? "expanded" : mode === "event" ? `event-${notch.event?.id}` : mode}
        <div class="layer" use:measure in:tin out:tout>
          {#if mode === "idle"}
            <button class="idle" class:cam style={`height:${layout.idle.h}px;min-width:${layout.idle.minW}px;padding:0 ${layout.idle.pad}px;--cam:${layout.camera}px`} aria-label={`${time}${power ? `, battery ${Math.round(power.percent)}%${power.charging ? ", charging" : ""}` : ""}${notch.claude.length ? `. Claude is waiting for you (${notch.claude.length})` : ""}. Open NEXUS Notch`}
              onclick={pillClick}>
              <span class="wing l">
              <span class="time">{#key time}<span in:fade={{ duration: dur * 0.5 }}>{time}</span>{/key}</span>
              {#if date}<span class="date">{date}</span>{/if}
              {#if notch.playing && n.features.media}
                <span class="live"><Art src={notch.art} size={sz.h - 14} radius={5} playing /><Bars playing /></span>
              {/if}
              </span>
              <span class="gap"></span>
              <span class="wing r">
              {#if notch.claude.length}
                <span class="waiting" class:question={notch.claude[0].kind === "question"}>
                  <Icon name={notch.claude[0].kind === "question" ? "MessageCircleQuestion" : "ShieldAlert"} size={13} />{#if notch.claude.length > 1}{notch.claude.length}{/if}
                </span>
              {/if}
              {#if notch.unread && n.features.notifications}<span class="dot" title={`${notch.unread} new`}></span>{/if}
              {#if n.shelf.show_count && notch.shelf.length && n.features.shelf}
                <span class="count" title={`${notch.shelf.length} on the Shelf`}><Icon name="Inbox" size={12} />{notch.shelf.length}</span>
              {/if}
              {#if power}
                <span class="bat">
                  <BatteryIcon percent={power.percent} charging={power.charging} size={sz.h * 0.66} />
                  {#if n.show_battery_percent}<span class="pct">{Math.round(power.percent)}%</span>{/if}
                </span>
              {/if}
              </span>
            </button>
          {:else if mode === "event" && notch.event?.kind === "notification" && notch.event.notification}
            {@const nt = notch.event.notification}
            <div class="ev" class:critical={nt.urgency >= 2}>
              <div class="ev-icon">{#if nt.icon}<img src={convertFileSrc(nt.icon)} alt="" />{:else}<Icon name="BellRing" size={20} />{/if}</div>
              <div class="ev-text">
                <div class="ev-app">{nt.app_name || "Notification"}</div>
                <div class="ev-sum ellipsis">{nt.summary}</div>
                {#if nt.body}<div class="ev-body">{nt.body}</div>{/if}
              </div>
            </div>
          {:else if mode === "event" && notch.event?.kind === "media" && notch.event.media}
            {@const md = notch.event.media}
            <div class="ev media-ev">
              <Art src={notch.art} size={44} radius={10} playing />
              <div class="ev-text">
                <div class="ev-sum ellipsis">{md.title}</div>
                <div class="ev-app ellipsis">{md.artist || md.identity}</div>
              </div>
              <Bars playing />
            </div>
          {:else if mode === "drop"}
            <div class="dropzone" class:active={notch.dragKind !== ""}>
              <div class="drop-icon"><Icon name="Inbox" size={26} /></div>
              <div>
                <div class="drop-title">Drop to add to the Shelf</div>
                <div class="n-muted small">{notch.dragKind === "text" ? "Text" : "Files and folders"} · {notch.shelf.length} item{notch.shelf.length === 1 ? "" : "s"} on the Shelf</div>
              </div>
            </div>
          {:else if mode === "claude" && notch.claudeCurrent}
            <div class="panel claude-panel" style={`width:${sz.panel}px`}>
              {#key notch.claudeCurrent.id}
                <div in:fade={{ duration: dur * 0.4 }}><ClaudeView req={notch.claudeCurrent} {dur} /></div>
              {/key}
            </div>
          {:else if mode === "expanded"}
            <div class="panel" style={`width:${sz.panel}px`}>
              <div class="top">
                <span class="time">{time}</span>
                <div class="tabs" role="tablist" aria-label="Notch sections">
                  {#each notch.tabs as t, i (t.id)}
                    <button role="tab" class="tab" class:on={notch.tab === t.id} aria-selected={notch.tab === t.id} title={`${t.label} (Ctrl+${i + 1})`}
                      aria-label={t.label} onclick={() => selectTab(t.id)}>
                      <Icon name={t.icon} size={16} />
                      {#if t.id === "notifications" && notch.unread}<span class="badge-dot"></span>{/if}
                      {#if t.id === "shelf" && notch.shelf.length}<span class="badge-n">{notch.shelf.length}</span>{/if}
                    </button>
                  {/each}
                  {#if notch.claude.length}
                    <button class="tab claude-tab" title="Claude is waiting for you" aria-label="Claude is waiting for you" onclick={() => notch.showClaude()}>
                      <Icon name="ShieldAlert" size={16} /><span class="badge-n">{notch.claude.length}</span>
                    </button>
                  {/if}
                </div>
                {#if power}
                  <span class="bat"><BatteryIcon percent={power.percent} charging={power.charging} size={22} /><span class="pct">{Math.round(power.percent)}%</span></span>
                {:else}
                  <span class="bat-spacer"></span>
                {/if}
              </div>
              {#if added}<div class="added" transition:fade={{ duration: 150 }}><Icon name="CircleCheck" size={14} /> {added}</div>{/if}
              <div class="body">
                {#key notch.tab}
                  <div class="view" in:fade={{ duration: dur * 0.5, delay: dur * 0.15 }}>
                    <View {dur} />
                  </div>
                {/key}
              </div>
            </div>
          {/if}
        </div>
      {/key}
    </div>
    </div>
  </div>
{/if}

<style>
  :global(html.notch-window), :global(html.notch-window body), :global(html.notch-window #app) { background: transparent !important; overflow: hidden; }
  :global(html.notch-window body) { font-size: var(--n-font); color: var(--n-text); }
  :global(html.n-dark) {
    --n-text: #f5f5f7; --n-muted: rgba(235, 235, 245, 0.6); --n-chip: rgba(255, 255, 255, 0.07); --n-chip-hover: rgba(255, 255, 255, 0.13);
    --n-border: rgba(255, 255, 255, 0.12); --n-bg-solid: #0e0e11; --n-highlight: rgba(255, 255, 255, 0.09);
  }
  :global(html.n-light) {
    --n-text: #1d1d1f; --n-muted: rgba(60, 60, 67, 0.62); --n-chip: rgba(0, 0, 0, 0.05); --n-chip-hover: rgba(0, 0, 0, 0.09);
    --n-border: rgba(0, 0, 0, 0.1); --n-bg-solid: #fafafc; --n-highlight: rgba(255, 255, 255, 0.8);
  }
  :global(.n-btn) {
    display: inline-flex; align-items: center; gap: 5px; height: 30px; padding: 0 10px; border-radius: 10px;
    border: 0; background: var(--n-chip); color: var(--n-text); cursor: pointer; font-size: 12px;
  }
  :global(.n-btn:hover:not(:disabled)) { background: var(--n-chip-hover); border: 0; }
  :global(.n-btn:focus-visible) { outline: none; box-shadow: 0 0 0 2px var(--n-accent); border: 0; }
  :global(.n-btn:disabled) { opacity: 0.35; }
  :global(.n-btn.small) { height: 26px; padding: 0 9px; font-size: 11.5px; }
  :global(.n-btn.tiny) { height: 22px; width: 22px; padding: 0; justify-content: center; border-radius: 7px; background: var(--n-bg-solid); }
  :global(.n-btn.round) { width: 40px; height: 40px; padding: 0; justify-content: center; border-radius: 50%; background: transparent; }
  :global(.n-btn.round:hover:not(:disabled)) { background: var(--n-chip); }
  :global(.n-btn.round.big) { width: 52px; height: 52px; background: var(--n-chip); }
  :global(.n-btn.accent) { background: var(--n-accent); color: #fff; }
  :global(.n-btn.danger) { background: rgba(255, 90, 82, 0.2); color: #ff7b74; }
  :global(.n-label) { font-size: 11px; font-weight: 600; letter-spacing: 0.04em; text-transform: uppercase; color: var(--n-muted); }
  :global(.n-count) { font-size: 11px; padding: 1px 7px; border-radius: 8px; background: var(--n-chip); color: var(--n-muted); }
  :global(.n-muted) { color: var(--n-muted); }
  :global(.n-empty) { display: flex; flex-direction: column; align-items: center; gap: 4px; padding: 14px 20px 10px; text-align: center; font-size: 13px; color: var(--n-text); }
  :global(.n-empty .n-muted) { font-size: 12px; max-width: 380px; }

  .stage { position: fixed; top: 0; left: 0; right: 0; display: flex; justify-content: center; padding: 0 10px; pointer-events: none; }
  .stage.left { justify-content: flex-start; }
  .stage.right { justify-content: flex-end; }
  .pill {
    position: relative; overflow: hidden; pointer-events: auto; color: var(--n-text);
    background: var(--n-bg) linear-gradient(180deg, var(--n-highlight), transparent 38%);
    background-blend-mode: normal;
    border: 1px solid var(--n-border);
    box-shadow: 0 1px 0 var(--n-highlight) inset, 0 8px 24px rgba(0, 0, 0, 0.32), 0 2px 6px rgba(0, 0, 0, 0.18);
    transition: width var(--n-dur) var(--n-ease), height var(--n-dur) var(--n-ease), border-radius var(--n-dur) var(--n-ease),
      box-shadow var(--n-dur-s) ease, border-color var(--n-dur-s) ease, transform var(--n-dur-s) var(--n-ease);
    will-change: width, height;
    font-family: var(--font);
  }
  :global(html.n-dark) .pill { background-image: linear-gradient(180deg, rgba(255, 255, 255, 0.05), transparent 45%); }
  .shell { position: relative; pointer-events: none; transition: transform var(--n-dur-s) var(--n-ease); }
  .shell.lift:hover { transform: scale(1.035); }
  .pill.glow { border-color: color-mix(in srgb, var(--n-accent) 38%, var(--n-border)); box-shadow: 0 1px 0 var(--n-highlight) inset, 0 12px 34px rgba(0, 0, 0, 0.38), 0 0 26px color-mix(in srgb, var(--n-accent) 22%, transparent); }
  .pill.hot { border-color: var(--n-accent); }
  .layer { position: absolute; top: 0; left: 50%; transform: translateX(-50%); width: max-content; }
  .stage.left .layer { left: 0; transform: none; }
  .stage.right .layer { left: auto; right: 0; transform: none; }

  /* Notch style: part of the top edge. Flat top, no top border, rounded bottom, and
     concave shoulders that blend it into the edge; it grows downwards from there. */
  .stage.attached .shell { transform-origin: 50% 0; }
  .stage.attached .shell.lift:hover { transform: scale(1.025, 1.08); }
  .stage.attached .pill {
    border-top-width: 0;
    background-image: linear-gradient(0deg, rgba(255, 255, 255, 0.045), transparent 42%);
    box-shadow: 0 -1px 0 var(--n-highlight) inset, 0 10px 26px rgba(0, 0, 0, 0.34), 0 2px 6px rgba(0, 0, 0, 0.16);
  }
  :global(html.n-dark) .stage.attached .pill { border-color: rgba(255, 255, 255, 0.07); }
  .stage.attached .pill.glow {
    border-color: color-mix(in srgb, var(--n-accent) 30%, rgba(255, 255, 255, 0.07));
    box-shadow: 0 -1px 0 var(--n-highlight) inset, 0 14px 34px rgba(0, 0, 0, 0.4), 0 6px 24px color-mix(in srgb, var(--n-accent) 20%, transparent);
  }
  .stage.attached .pill.hot { border-color: var(--n-accent); }
  .shoulder { position: absolute; top: 0; width: var(--n-shoulder); height: var(--n-shoulder); }
  .shoulder.l { left: calc(1px - var(--n-shoulder)); background: radial-gradient(circle at 0 100%, transparent calc(var(--n-shoulder) - 0.5px), var(--n-bg) var(--n-shoulder)); }
  .shoulder.r { right: calc(1px - var(--n-shoulder)); background: radial-gradient(circle at 100% 100%, transparent calc(var(--n-shoulder) - 0.5px), var(--n-bg) var(--n-shoulder)); }

  /* idle */
  .idle { display: flex; align-items: center; gap: 8px; min-width: 150px; background: none; border: 0; color: inherit; cursor: pointer; font: inherit; white-space: nowrap; }
  .idle:focus-visible { outline: none; }
  /* The idle row's two halves; only a camera notch (macOS) lays them out on their own. */
  .idle .wing { display: contents; }
  .idle .gap { flex: 1; }
  .idle.cam { display: grid; grid-template-columns: 1fr var(--cam) 1fr; gap: 0; }
  .idle.cam .wing { display: flex; align-items: center; gap: 8px; min-width: 0; overflow: hidden; }
  .idle.cam .wing.r { justify-content: flex-end; }
  .stage.cam .pill { border-color: transparent; box-shadow: none; background-image: none; }
  .stage.cam .shell.lift:hover { transform: none; }
  .time { font-weight: 600; font-variant-numeric: tabular-nums; letter-spacing: 0.01em; display: inline-grid; }
  .time > :global(span) { grid-area: 1 / 1; }
  .date { color: var(--n-muted); font-size: 0.92em; }
  .live { display: inline-flex; align-items: center; gap: 6px; margin-left: 4px; }
  .bat { display: inline-flex; align-items: center; gap: 5px; font-variant-numeric: tabular-nums; }
  .pct { font-size: 0.92em; font-weight: 500; }
  .dot { width: 7px; height: 7px; border-radius: 50%; background: var(--n-accent); box-shadow: 0 0 8px var(--n-accent); }
  .count { display: inline-flex; align-items: center; gap: 3px; font-size: 11px; padding: 1px 6px; border-radius: 8px; background: var(--n-chip); color: var(--n-muted); }

  .waiting { display: inline-flex; align-items: center; gap: 3px; height: 20px; padding: 0 6px; border-radius: 10px; font-size: 11px; font-weight: 600; color: #ffb340; background: rgba(255, 179, 64, 0.18); animation: waiting 2.2s ease-in-out infinite; }
  .waiting.question { color: #7aa7ff; background: rgba(122, 167, 255, 0.18); }
  @keyframes waiting { 50% { opacity: 0.55; } }
  @media (prefers-reduced-motion: reduce) { .waiting { animation: none; } }
  .claude-panel { padding-top: 12px; }
  .claude-tab { color: #ffb340; }
  .claude-tab .badge-n { background: #ffb340; color: #101014; }

  /* events */
  .ev { display: flex; align-items: center; gap: 12px; width: 420px; padding: 10px 16px 10px 12px; min-height: 64px; cursor: pointer; }
  .ev.critical .ev-icon { box-shadow: 0 0 0 2px #ff5a52; }
  .ev-icon { width: 40px; height: 40px; border-radius: 12px; flex: none; display: grid; place-items: center; background: var(--n-chip); color: var(--n-accent); overflow: hidden; }
  .ev-icon img { width: 30px; height: 30px; object-fit: contain; }
  .ev-text { flex: 1; min-width: 0; }
  .ev-app { font-size: 11.5px; color: var(--n-muted); }
  .ev-sum { font-weight: 600; font-size: 13.5px; }
  .ev-body { font-size: 12.5px; opacity: 0.85; display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; word-break: break-word; }
  .media-ev { width: 360px; min-height: 60px; }

  /* drop target */
  .dropzone { display: flex; align-items: center; gap: 14px; width: 400px; margin: 8px; padding: 16px 18px; border-radius: 22px; border: 2px dashed color-mix(in srgb, var(--n-accent) 55%, transparent); background: color-mix(in srgb, var(--n-accent) 10%, transparent); }
  .dropzone.active .drop-icon { transform: translateY(2px) scale(1.08); }
  .drop-icon { width: 46px; height: 46px; border-radius: 14px; display: grid; place-items: center; background: var(--n-accent); color: #fff; transition: transform var(--n-dur-s) var(--n-ease); animation: bob 1.4s ease-in-out infinite; }
  @keyframes bob { 50% { transform: translateY(3px); } }
  .drop-title { font-weight: 600; }
  .small { font-size: 12px; }

  /* expanded */
  .panel { padding: 8px 14px 14px; max-height: 500px; display: flex; flex-direction: column; }
  .top { display: flex; align-items: center; gap: 10px; height: 34px; margin-bottom: 8px; }
  .top .time { min-width: 64px; }
  .tabs { flex: 1; display: flex; justify-content: center; gap: 2px; }
  .tab { position: relative; width: 34px; height: 30px; border: 0; border-radius: 10px; background: transparent; color: var(--n-muted); display: grid; place-items: center; cursor: pointer; padding: 0; }
  .tab:hover { background: var(--n-chip); color: var(--n-text); border: 0; }
  .tab.on { background: var(--n-chip-hover); color: var(--n-accent); }
  .tab:focus-visible { outline: none; box-shadow: 0 0 0 2px var(--n-accent); }
  .badge-dot { position: absolute; top: 5px; right: 6px; width: 6px; height: 6px; border-radius: 50%; background: #ff5a52; }
  .badge-n { position: absolute; top: 1px; right: 0; min-width: 14px; height: 14px; padding: 0 3px; border-radius: 7px; background: var(--n-accent); color: #fff; font-size: 9.5px; line-height: 14px; font-weight: 600; }
  .bat-spacer { min-width: 64px; }
  .top .bat { min-width: 64px; justify-content: flex-end; }
  .body { position: relative; min-height: 0; overflow-y: auto; overflow-x: hidden; }
  .added { display: flex; align-items: center; gap: 6px; font-size: 12px; color: #34d058; margin: -4px 0 6px; }
</style>
