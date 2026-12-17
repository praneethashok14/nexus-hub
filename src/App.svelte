<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { app, SECTIONS, type SectionId } from "./lib/state.svelte";
  import { api, type Settings } from "./lib/api";
  import { MOD } from "./lib/platform";
  import Icon from "./components/Icon.svelte";
  import Palette from "./components/Palette.svelte";
  import Toasts from "./components/Toasts.svelte";
  import Home from "./pages/Home.svelte";
  import Chat from "./pages/Chat.svelte";
  import PalettePage from "./pages/PalettePage.svelte";
  import Monitor from "./pages/Monitor.svelte";
  import Actions from "./pages/Actions.svelte";
  import ClipboardPage from "./pages/Clipboard.svelte";
  import Drop from "./pages/Drop.svelte";
  import VirtualDesktop from "./pages/VirtualDesktop.svelte";
  import Automation from "./pages/Automation.svelte";
  import Extensions from "./pages/Extensions.svelte";
  import SettingsPage from "./pages/Settings.svelte";

  const PAGES: Record<SectionId, any> = {
    home: Home, chat: Chat, palette: PalettePage, monitor: Monitor, actions: Actions,
    clipboard: ClipboardPage, drop: Drop, vd: VirtualDesktop, automation: Automation, extensions: Extensions, settings: SettingsPage,
  };

  let visited = $state<Record<string, boolean>>({ home: true });
  let ready = $state(false);

  const navItems = $derived(
    (app.settings?.sidebar.items ?? SECTIONS.map((s) => ({ id: s.id, visible: true })))
      .filter((i) => i.visible)
      .map((i) => SECTIONS.find((s) => s.id === i.id)!)
      .filter(Boolean),
  );
  const collapsed = $derived(app.settings?.sidebar.collapsed ?? false);

  $effect(() => {
    visited[app.section] = true;
  });

  // Theme, accent and density on the root element.
  $effect(() => {
    const root = document.documentElement;
    root.classList.toggle("dark", app.dark);
    root.classList.toggle("compact", app.settings?.density === "compact");
    root.classList.toggle("no-motion", app.system.reduce_motion);
    root.style.setProperty("--accent", app.accent);
    root.style.setProperty("--accent-fg", contrastText(app.accent));
    if (app.system.font) root.style.setProperty("--font", `"${app.system.font}", system-ui, sans-serif`);
  });

  function contrastText(hex: string): string {
    const n = parseInt(hex.slice(1), 16);
    const [r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255];
    return 0.299 * r + 0.587 * g + 0.114 * b > 160 ? "#1b1e20" : "#ffffff";
  }

  function toggleSidebar() {
    if (!app.settings) return;
    app.settings.sidebar.collapsed = !app.settings.sidebar.collapsed;
    app.save(0);
  }

  function onKey(e: KeyboardEvent) {
    const mod = e.ctrlKey || e.metaKey;
    if (mod && !e.shiftKey && !e.altKey && /^[1-9]$/.test(e.key)) {
      const item = navItems[Number(e.key) - 1];
      if (item) {
        e.preventDefault();
        app.go(item.id);
      }
    } else if (mod && (e.key === "k" || e.key === "K") && !e.shiftKey) {
      e.preventDefault();
      app.paletteOpen = !app.paletteOpen;
    } else if (mod && e.key === "b") {
      e.preventDefault();
      toggleSidebar();
    } else if (mod && e.key === ",") {
      e.preventDefault();
      app.go("settings");
    } else if (e.key === "Escape" && app.paletteOpen) {
      app.paletteOpen = false;
    }
  }

  const handleRequest = (kind: string, value: string) => app.request(kind, value);

  onMount(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    app.prefersDark = mq.matches;
    mq.addEventListener("change", (e) => (app.prefersDark = e.matches));
    const unsubs: Promise<() => void>[] = [
      listen<{ kind: string; value: string }>("cli", (e) => handleRequest(e.payload.kind, e.payload.value)),
      listen<Settings>("settings-changed", (e) => (app.settings = e.payload)),
      getCurrentWindow().onFocusChanged(({ payload }) => {
        if (payload) app.refreshSystemTheme();
      }),
    ];
    app.load().then(async () => {
      ready = true;
      const req = await api.startupRequest();
      if (req) handleRequest(req[0], req[1]);
    });
    return () => unsubs.forEach((u) => u.then((f) => f()));
  });
  import logoMark from "./assets/nexus-64.png";
</script>

<svelte:window onkeydown={onKey} />

{#if ready}
  <div class="shell" class:collapsed>
    <nav class="sidebar" aria-label="Sections">
      <div class="brand">
        {#if !collapsed}<img class="logo-mark" src={logoMark} alt="" width="26" height="26" /><span class="logo">NEXUS</span>{/if}
        <button class="ghost icon" title={collapsed ? `Expand sidebar (${MOD}+B)` : `Collapse sidebar (${MOD}+B)`} onclick={toggleSidebar}>
          <Icon name={collapsed ? "PanelLeftOpen" : "PanelLeftClose"} />
        </button>
      </div>
      {#each navItems as item, i (item.id)}
        <button
          class="nav ghost"
          class:current={app.section === item.id}
          onclick={() => app.go(item.id)}
          title={`${item.label}${i < 9 ? ` (${MOD}+${i + 1})` : ""}`}
          aria-current={app.section === item.id ? "page" : undefined}
        >
          <Icon name={item.icon} size={19} />
          {#if !collapsed}
            <span class="grow ellipsis">{item.label}</span>
            {#if i < 9}<span class="key">{i + 1}</span>{/if}
          {/if}
        </button>
      {/each}
      <div class="grow"></div>
      <button class="nav ghost" onclick={() => (app.paletteOpen = true)} title={`Command palette (${MOD}+K)`}>
        <Icon name="Search" size={19} />
        {#if !collapsed}<span class="grow ellipsis">Search…</span><span class="key">{MOD} K</span>{/if}
      </button>
    </nav>
    <main>
      {#each SECTIONS as s (s.id)}
        {#if visited[s.id]}
          {@const Page = PAGES[s.id]}
          <div class="page-slot" class:hidden={app.section !== s.id}>
            <Page active={app.section === s.id} />
          </div>
        {/if}
      {/each}
    </main>
  </div>
  {#if app.paletteOpen}
    <Palette overlay onclose={() => (app.paletteOpen = false)} />
  {/if}
{/if}
<Toasts />

<style>
  .shell { display: grid; grid-template-columns: 220px 1fr; height: 100%; }
  .shell.collapsed { grid-template-columns: 56px 1fr; }
  .sidebar {
    display: flex; flex-direction: column; gap: 2px; padding: 8px;
    background: var(--surface); border-right: 1px solid var(--border); overflow-y: auto;
  }
  .brand { display: flex; align-items: center; justify-content: space-between; padding: 4px 2px 10px 8px; min-height: 44px; }
  .collapsed .brand { padding-left: 2px; justify-content: center; }
  .logo-mark { flex-shrink: 0; border-radius: 6px; }
  .logo { flex: 1; margin-left: 8px; font-weight: 700; letter-spacing: 0.12em; color: var(--accent); }
  .nav { justify-content: flex-start; width: 100%; gap: 10px; padding: 0 10px; height: calc(var(--row) + 2px); }
  .collapsed .nav { justify-content: center; padding: 0; }
  .nav.current { background: color-mix(in srgb, var(--accent) 16%, transparent); color: var(--accent); font-weight: 600; }
  .key { font-size: 0.75em; color: var(--muted); font-weight: 400; }
  main { min-width: 0; min-height: 0; position: relative; }
  .page-slot { position: absolute; inset: 0; }
  .hidden { display: none; }
</style>
