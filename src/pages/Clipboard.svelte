<script lang="ts">
  import { listen } from "@tauri-apps/api/event";
  import { app } from "../lib/state.svelte";
  import { api, type Clip } from "../lib/api";
  import { ago } from "../lib/format";
  import { confirmAsk } from "../lib/dialogs";
  import Icon from "../components/Icon.svelte";
  import { IS_MAC } from "../lib/platform";

  let { active }: { active: boolean } = $props();
  let clips = $state<Clip[]>([]);
  let query = $state("");
  let paused = $state(false);
  let klipper = $state<boolean | null>(null);
  let expanded = $state<number | null>(null);

  async function load() {
    clips = await api.clipList(query, 500).catch(() => []);
  }

  $effect(() => {
    if (!active) return;
    load();
    api.clipPaused().then((p) => (paused = p));
    api.clipSource().then((s) => (klipper = s.klipper)).catch(() => (klipper = false));
    const un = listen("clipboard-changed", load);
    return () => {
      un.then((f) => f());
    };
  });

  async function copy(c: Clip) {
    await app.attempt(() => api.clipCopy(c.id), "Copied to clipboard");
    load();
  }
  async function pin(c: Clip) {
    await api.clipPin(c.id, !c.pinned);
    load();
  }
  async function del(c: Clip) {
    await api.clipDelete(c.id);
    load();
  }
  async function clear() {
    if (!(await confirmAsk("Clear clipboard history? Pinned items are kept.", "Clear"))) return;
    await app.attempt(() => api.clipClear(true), "History cleared");
    load();
  }
  async function togglePause() {
    paused = !paused;
    await api.clipPause(paused);
  }
  async function importKlipper() {
    const n = await app.attempt(() => api.clipImportKlipper());
    if (n !== undefined) app.toast(`Imported ${n} item${n === 1 ? "" : "s"} from Klipper`);
    load();
  }
  async function askAi(c: Clip) {
    app.openChatId = "new";
    app.chatPrefill = `${c.content}\n\n`;
    app.go("chat");
  }
  const enabled = $derived(app.settings?.clipboard.enabled ?? true);
</script>

<div class="page">
  <div class="page-head">
    <h1 class="grow">Clipboard</h1>
    <input type="search" placeholder="Search history" bind:value={query} oninput={load} style="width: 240px" />
    <button onclick={togglePause} class:active={paused} title="Stop recording for a while, e.g. while copying passwords"><Icon name={paused ? "Play" : "Pause"} size={16} /> {paused ? "Resume" : "Pause"}</button>
    {#if klipper}<button onclick={importKlipper} title="Copy Plasma's clipboard history into NEXUS"><Icon name="Download" size={16} /> Import from Klipper</button>{/if}
    <button onclick={clear}><Icon name="Trash2" size={16} /> Clear</button>
  </div>
  <div class="page-body">
    {#if !enabled}
      <div class="notice card small">Clipboard history is turned off in Settings. <button class="ghost" onclick={() => app.go("settings")}>Open Settings</button></div>
    {:else if paused}
      <div class="notice card small">Recording is paused. New copies aren't saved until you resume.</div>
    {/if}
    {#if klipper === false && enabled && !IS_MAC}
      <div class="notice card small muted">Plasma's clipboard (Klipper) isn't reachable, so NEXUS reads the clipboard directly. On Wayland that may only work while NEXUS is focused.</div>
    {/if}
    <div class="list">
      {#each clips as c (c.id)}
        <div class="card clip" class:pinned={c.pinned}>
          <button class="text ghost" onclick={() => copy(c)} title="Copy">
            {#if expanded === c.id}
              <pre class="selectable">{c.content}</pre>
            {:else}
              <span class="ellipsis">{c.content.replace(/\s+/g, " ").slice(0, 300)}</span>
            {/if}
          </button>
          <div class="row tools">
            <span class="muted small">{ago(c.last_used)} · {c.content.length} chars</span>
            {#if c.content.length > 120 || c.content.includes("\n")}
              <button class="ghost small" onclick={() => (expanded = expanded === c.id ? null : c.id)}>{expanded === c.id ? "Less" : "More"}</button>
            {/if}
            <div class="grow"></div>
            <button class="ghost icon tiny" title="Ask AI about this" onclick={() => askAi(c)}><Icon name="Bot" size={15} /></button>
            <button class="ghost icon tiny" title="Copy" onclick={() => copy(c)}><Icon name="Copy" size={15} /></button>
            <button class="ghost icon tiny" title={c.pinned ? "Unpin" : "Pin (kept when clearing)"} onclick={() => pin(c)}><Icon name={c.pinned ? "PinOff" : "Pin"} size={15} /></button>
            <button class="ghost icon tiny" title="Delete" onclick={() => del(c)}><Icon name="X" size={15} /></button>
          </div>
        </div>
      {:else}
        <div class="empty"><div class="big">{query ? "Nothing matches." : "Nothing copied yet."}</div>{query ? "" : "Text you copy anywhere will appear here."}</div>
      {/each}
    </div>
  </div>
</div>

<style>
  .list { gap: 6px; max-width: 900px; }
  .clip { padding: 4px 6px; }
  .clip.pinned { border-left: 3px solid var(--accent); }
  .text { width: 100%; justify-content: flex-start; height: auto; min-height: 32px; padding: 6px 8px; text-align: left; }
  .text pre { margin: 0; white-space: pre-wrap; font-family: var(--mono); font-size: 0.9em; max-height: 300px; overflow: auto; }
  .tools { padding: 0 8px 2px; }
  .tools button.small { height: 22px; padding: 0 6px; }
  .tiny { width: 26px !important; height: 26px !important; }
  .notice { margin-bottom: 10px; max-width: 900px; }
</style>
