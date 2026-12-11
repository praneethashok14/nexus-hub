<script lang="ts">
  import { open as openDialog } from "@tauri-apps/plugin-dialog";
  import { app } from "../lib/state.svelte";
  import { api, type Extension } from "../lib/api";
  import { confirmAsk } from "../lib/dialogs";
  import Icon from "../components/Icon.svelte";

  let { active }: { active: boolean } = $props();
  let exts = $state<Extension[]>([]);
  let showHelp = $state(false);

  async function load() {
    exts = await api.extList().catch(() => []);
  }
  $effect(() => {
    if (active) load();
  });

  async function toggle(e: Extension) {
    const s = await app.attempt(() => api.extSetEnabled(e.manifest.id, !e.enabled));
    if (s) app.settings = s;
    load();
  }
  async function install() {
    const p = await openDialog({ directory: true, title: "Choose an extension folder (with manifest.json)" });
    if (typeof p !== "string") return;
    const m = await app.attempt(() => api.extInstall(p));
    if (m) app.toast(`Installed “${m.name}”`);
    load();
  }
  async function remove(e: Extension) {
    if (!(await confirmAsk(`Remove the extension “${e.manifest.name}”? Its folder will be deleted.`, "Remove"))) return;
    await app.attempt(() => api.extRemove(e.manifest.id), "Extension removed");
    load();
  }

  const example = `{
  "id": "my-tools",
  "name": "My tools",
  "version": "1.0.0",
  "description": "What it adds",
  "commands": [
    { "id": "news", "name": "Arch news", "kind": "url", "target": "https://archlinux.org/news/" },
    { "id": "btop", "name": "Open btop", "kind": "command", "target": "konsole -e btop" }
  ],
  "prompts": [
    { "id": "eli5", "name": "Explain simply", "prompt": "Explain this like I'm 12:\\n\\n" }
  ],
  "widgets": [
    { "id": "kernel", "name": "Kernel", "command": "uname -r", "interval_secs": 3600 }
  ]
}`;
</script>

<div class="page">
  <div class="page-head">
    <h1 class="grow">Extensions</h1>
    <button onclick={() => (showHelp = !showHelp)}><Icon name="Info" size={16} /> How to make one</button>
    <button onclick={() => api.extOpenFolder()}><Icon name="FolderOpen" size={16} /> Open folder</button>
    <button class="primary" onclick={install}><Icon name="Plus" size={16} /> Install from folder</button>
  </div>
  <div class="page-body">
    {#if showHelp}
      <div class="card help">
        <p>An extension is a folder with a <code>manifest.json</code>. It can add <b>commands</b> (they appear in Quick Actions and the Command Palette), <b>prompts</b> (templates in AI Chat), and <b>widgets</b> (Home widgets showing a command's output). NEXUS never runs code from an extension on its own; it only runs the commands listed, when you click them or when a widget refreshes. Read the manifest before installing one.</p>
        <pre class="mono selectable">{example}</pre>
      </div>
    {/if}
    <div class="list">
      {#each exts as e (e.path)}
        <div class="card ext" class:off={!e.enabled}>
          <div class="row">
            <Icon name="Puzzle" size={22} />
            <div class="grow">
              <div class="row"><b>{e.manifest.name}</b>{#if e.manifest.version}<span class="muted small">v{e.manifest.version}</span>{/if}{#if e.bundled}<span class="badge">Bundled</span>{/if}{#if e.manifest.author}<span class="muted small">by {e.manifest.author}</span>{/if}</div>
              {#if e.error}
                <div class="danger-text small">{e.error}</div>
              {:else}
                <div class="muted small">{e.manifest.description}</div>
              {/if}
            </div>
            {#if !e.error}
              <label class="check"><input type="checkbox" checked={e.enabled} onchange={() => toggle(e)} /> {e.enabled ? "On" : "Off"}</label>
            {/if}
            {#if !e.bundled}<button class="ghost danger" onclick={() => remove(e)}>Remove</button>{/if}
          </div>
          {#if !e.error}
            <div class="row wrap contributes">
              {#each e.manifest.commands as c}<span class="badge accent" title={c.target}><Icon name="Zap" size={12} /> {c.name}</span>{/each}
              {#each e.manifest.prompts as p}<span class="badge accent"><Icon name="Sparkles" size={12} /> {p.name}</span>{/each}
              {#each e.manifest.widgets as w}<span class="badge accent" title={w.command}><Icon name="LayoutGrid" size={12} /> {w.name}</span>{/each}
            </div>
          {/if}
        </div>
      {:else}
        <div class="empty"><div class="big">No extensions</div>Install one from a folder, or put folders in the extensions folder.</div>
      {/each}
    </div>
  </div>
</div>

<style>
  .list { gap: 8px; max-width: 900px; }
  .ext { display: flex; flex-direction: column; gap: 8px; }
  .ext.off { opacity: 0.7; }
  .contributes { padding-left: 32px; gap: 6px; }
  .badge :global(svg) { margin-right: 3px; }
  .help { max-width: 900px; margin-bottom: 14px; }
  .help pre { background: var(--surface-2); padding: 10px; border-radius: 6px; border: 1px solid var(--border); overflow-x: auto; }
</style>
