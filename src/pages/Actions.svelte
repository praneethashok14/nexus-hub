<script lang="ts">
  import { open as openDialog } from "@tauri-apps/plugin-dialog";
  import { app } from "../lib/state.svelte";
  import { api, type Action, type App } from "../lib/api";
  import { PICKABLE } from "../lib/icons";
  import { confirmAsk } from "../lib/dialogs";
  import Icon from "../components/Icon.svelte";

  let { active }: { active: boolean } = $props();
  let actions = $state<Action[]>([]);
  let apps = $state<App[]>([]);
  let editing = $state<Action | null>(null);
  let filter = $state("");

  const blank = (): Action => ({ id: "", name: "", kind: "command", target: "", icon: "zap", description: "", keywords: "", category: "", arg: null, favorite: false, builtin: false, source: "", available: true });

  async function load() {
    actions = await api.actionsList().catch(() => []);
  }
  $effect(() => {
    if (active) load();
  });

  const groups = $derived.by(() => {
    const f = filter.toLowerCase();
    const list = actions.filter((a) => !f || `${a.name} ${a.keywords} ${a.description}`.toLowerCase().includes(f));
    return [
      { title: "Favourites", items: list.filter((a) => a.favorite) },
      { title: "Your actions", items: list.filter((a) => !a.builtin && !a.id.startsWith("ext:")) },
      { title: "Built-in", items: list.filter((a) => a.builtin) },
      { title: "From extensions", items: list.filter((a) => a.id.startsWith("ext:")) },
    ];
  });

  let argFor = $state<Action | null>(null);
  let argValue = $state("");
  async function run(a: Action) {
    if (a.arg) {
      argFor = a;
      argValue = "";
      return;
    }
    await app.attempt(() => api.actionsRun(a.id), `Ran “${a.name}”`);
  }
  async function runWithArg() {
    const a = argFor;
    if (!a || !argValue.trim()) return;
    argFor = null;
    await app.attempt(() => api.actionsRun(a.id, argValue.trim()), `Ran “${a.name}”`);
  }
  async function fav(a: Action) {
    await app.attempt(() => api.actionsFavorite(a.id, !a.favorite));
    load();
  }
  async function startEdit(a?: Action) {
    editing = a ? { ...a } : blank();
    if (!apps.length) apps = await api.appsList().catch(() => []);
  }
  async function save() {
    if (!editing) return;
    const r = await app.attempt(() => api.actionsSave($state.snapshot(editing!) as Action), "Action saved");
    if (r) {
      editing = null;
      load();
    }
  }
  async function del(a: Action) {
    if (!(await confirmAsk(`Delete the action “${a.name}”?`))) return;
    await app.attempt(() => api.actionsDelete(a.id));
    editing = null;
    load();
  }
  async function pickFolder() {
    const p = await openDialog({ directory: true });
    if (typeof p === "string" && editing) editing.target = p;
  }

  const targetHint: Record<string, string> = {
    command: "Shell command, e.g. firefox --private-window",
    url: "https://…",
    folder: "/home/you/Projects",
    app: "",
  };
</script>

<div class="page">
  <div class="page-head">
    <h1 class="grow">Quick Actions</h1>
    <input type="search" placeholder="Filter" bind:value={filter} style="width: 200px" />
    <button class="primary" onclick={() => startEdit()}><Icon name="Plus" size={16} /> New action</button>
  </div>
  <div class="page-body">
    {#if editing}
      <div class="card editor">
        <h2>{editing.id ? "Edit action" : "New action"}</h2>
        <div class="form">
          <label class="field"><span>Name</span><input type="text" bind:value={editing.name} placeholder="Open my project" /></label>
          <label class="field"><span>Type</span>
            <select bind:value={editing.kind}>
              <option value="command">Run a command</option>
              <option value="url">Open a website</option>
              <option value="folder">Open a folder or file</option>
              <option value="app">Start an app</option>
            </select>
          </label>
          {#if editing.kind === "app"}
            <label class="field wide"><span>App</span>
              <select bind:value={editing.target}>
                <option value="">Choose…</option>
                {#each apps as a (a.id)}<option value={a.id}>{a.name}</option>{/each}
              </select>
            </label>
          {:else}
            <label class="field wide"><span>{editing.kind === "command" ? "Command" : editing.kind === "url" ? "Address" : "Path"}</span>
              <div class="row">
                <input type="text" class="grow mono" bind:value={editing.target} placeholder={targetHint[editing.kind]} />
                {#if editing.kind === "folder"}<button onclick={pickFolder}><Icon name="FolderOpen" size={16} /> Browse</button>{/if}
              </div>
            </label>
          {/if}
          <label class="field wide"><span>Description</span><input type="text" bind:value={editing.description} placeholder="Shown under the name in Nexus Search" /></label>
          <label class="field"><span>Search keywords</span><input type="text" bind:value={editing.keywords} placeholder="proj work code" /></label>
          <label class="field"><span>Takes a word (optional)</span>
            <input type="text" value={editing.arg ?? ""} oninput={(e) => (editing!.arg = e.currentTarget.value.trim() || null)} placeholder="e.g. package" />
          </label>
          {#if editing.arg}
            <p class="muted small wide">Put <code>{"{arg}"}</code> in the {editing.kind === "url" ? "address" : "command"} where the word goes. In Nexus Search, type the first keyword, a space, then the word.</p>
          {/if}
          <div class="field wide"><span class="muted small">Icon</span>
            <div class="icons">
              {#each PICKABLE as ic}
                <button class="ghost icon" class:active={editing.icon === ic} title={ic} onclick={() => (editing!.icon = ic)}><Icon name={ic} /></button>
              {/each}
            </div>
          </div>
        </div>
        <div class="row" style="justify-content: flex-end; margin-top: 10px">
          {#if editing.id}<button class="danger" onclick={() => del(editing!)}>Delete</button>{/if}
          <div class="grow"></div>
          <button onclick={() => (editing = null)}>Cancel</button>
          <button class="primary" onclick={save}>Save</button>
        </div>
      </div>
    {/if}

    {#if argFor}
      <div class="card argbox">
        <strong>{argFor.name}</strong>
        <form class="row" onsubmit={(e) => { e.preventDefault(); runWithArg(); }}>
          <!-- svelte-ignore a11y_autofocus -->
          <input type="text" class="grow" bind:value={argValue} placeholder={argFor.arg ?? ""} autofocus />
          <button class="primary" type="submit" disabled={!argValue.trim()}>Run</button>
          <button type="button" onclick={() => (argFor = null)}>Cancel</button>
        </form>
      </div>
    {/if}
    {#each groups as g}
      {#if g.items.length}
        <h2 class="group">{g.title}</h2>
        <div class="grid">
          {#each g.items as a (g.title + a.id)}
            <div class="card action" class:unavailable={!a.available}>
              <button class="run ghost" onclick={() => run(a)} disabled={!a.available} title={a.available ? a.target : "Needs a program that isn't installed"}>
                <Icon name={a.icon} size={22} />
                <span class="ellipsis">{a.name}</span>
              </button>
              <div class="row meta">
                <span class="muted small ellipsis grow" title={a.description}>{a.arg ? `Takes a ${a.arg} · ` : ""}{a.source || "Custom"}{a.available ? "" : " · not installed"}</span>
                {#if !a.builtin && !a.id.startsWith("ext:")}
                  <button class="ghost icon tiny" title="Edit" onclick={() => startEdit(a)}><Icon name="Pencil" size={14} /></button>
                {/if}
                <button class="ghost icon tiny" class:fav={a.favorite} title={a.favorite ? "Remove from favourites" : "Add to favourites (shows on Home)"} onclick={() => fav(a)}>
                  <Icon name="Star" size={15} />
                </button>
              </div>
            </div>
          {/each}
        </div>
      {/if}
    {/each}
  </div>
</div>

<style>
  .argbox { display: flex; flex-direction: column; gap: 8px; margin-bottom: var(--gap); }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(200px, 1fr)); gap: var(--gap); }
  .group { margin: 18px 0 8px; color: var(--muted); font-size: 0.9em; }
  .group:first-of-type { margin-top: 0; }
  .action { padding: 6px; display: flex; flex-direction: column; gap: 2px; }
  .action.unavailable { opacity: 0.6; }
  .run { justify-content: flex-start; height: 44px; gap: 10px; font-weight: 500; }
  .meta { padding: 0 6px; }
  .tiny { width: 24px !important; height: 24px !important; }
  .fav { color: #f5b301; }
  .fav :global(svg) { fill: currentColor; }
  .editor { margin-bottom: 18px; }
  .form { display: grid; grid-template-columns: 1fr 1fr; gap: 10px; }
  .wide { grid-column: span 2; }
  .icons { display: flex; flex-wrap: wrap; gap: 2px; }
</style>
