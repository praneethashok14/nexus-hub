<script lang="ts">
  import { listen } from "@tauri-apps/api/event";
  import { api, type Clip } from "../lib/api";
  import { ago } from "../lib/format";
  import Icon from "../components/Icon.svelte";
  import { notch } from "./store.svelte";

  let clips = $state<Clip[]>([]);
  let copied = $state<number | null>(null);
  let shelved = $state<number | null>(null);

  async function load() {
    clips = await api.clipList("", 8).catch(() => []);
  }
  $effect(() => {
    load();
    const un = listen("clipboard-changed", load);
    return () => {
      un.then((f) => f());
    };
  });

  async function copy(c: Clip) {
    await api.clipCopy(c.id).catch(() => {});
    copied = c.id;
    setTimeout(() => (copied = null), 1200);
  }
  async function toShelf(c: Clip) {
    await api.shelfAddText(c.content).catch(() => {});
    await notch.refreshShelf();
    shelved = c.id;
    setTimeout(() => (shelved = null), 1200);
  }
</script>

<div class="head">
  <span class="n-label">Clipboard</span>
  <span class="grow"></span>
  <button class="n-btn small" onclick={() => api.notchOpen("section", "clipboard")}><Icon name="ExternalLink" size={14} /> All</button>
</div>
{#if clips.length}
  <div class="list">
    {#each clips as c (c.id)}
      <div class="clip">
        <button class="txt" title="Copy" onclick={() => copy(c)}>
          {#if c.pinned}<Icon name="Pin" size={12} />{/if}
          <span class="ellipsis grow">{c.content.replace(/\s+/g, " ").slice(0, 200)}</span>
          <span class="when">{copied === c.id ? "Copied" : ago(c.last_used)}</span>
        </button>
        {#if notch.n.features.shelf}
          <button class="n-btn tiny" title="Put on the Shelf" aria-label="Put on the Shelf" onclick={() => toShelf(c)}><Icon name={shelved === c.id ? "Check" : "Inbox"} size={13} /></button>
        {/if}
      </div>
    {/each}
  </div>
{:else}
  <div class="n-empty"><Icon name="Clipboard" size={22} /><div>No clipboard history yet</div><div class="n-muted">Copy something and it shows up here (NEXUS clipboard history).</div></div>
{/if}

<style>
  .head { display: flex; align-items: center; gap: 8px; margin-bottom: 8px; }
  .list { display: flex; flex-direction: column; gap: 4px; }
  .clip { display: flex; align-items: center; gap: 4px; }
  .txt {
    flex: 1; min-width: 0; display: flex; align-items: center; gap: 8px; height: 32px; padding: 0 10px; border-radius: 10px;
    background: var(--n-chip); border: 0; color: inherit; cursor: pointer; text-align: left; font-size: 12.5px;
  }
  .txt:hover, .txt:focus-visible { background: var(--n-chip-hover); outline: none; }
  .when { font-size: 11px; color: var(--n-muted); flex: none; }
</style>
