<script lang="ts">
  import { save as saveDialog } from "@tauri-apps/plugin-dialog";
  import { app, SECTIONS } from "../lib/state.svelte";
  import { api, errText, type AppInfo, type ProviderInfo } from "../lib/api";
  import { confirmAsk } from "../lib/dialogs";
  import Icon from "../components/Icon.svelte";

  let { active }: { active: boolean } = $props();
  const TABS = [
    { id: "appearance", label: "Appearance", icon: "Palette" },
    { id: "sidebar", label: "Sidebar", icon: "PanelLeftOpen" },
    { id: "ai", label: "AI providers", icon: "Bot" },
    { id: "search", label: "Nexus Search", icon: "Search" },
    { id: "clipboard", label: "Clipboard", icon: "Clipboard" },
    { id: "startup", label: "Startup", icon: "Rocket" },
    { id: "data", label: "Data and privacy", icon: "Database" },
    { id: "about", label: "About", icon: "Info" },
  ];
  let tab = $state("appearance");
  let info = $state<AppInfo | null>(null);
  let providers = $state<ProviderInfo[]>([]);
  let keyStatus = $state<Record<string, boolean | string>>({});
  let keyInput = $state<Record<string, string>>({});
  let testResult = $state<Record<string, { ok: boolean; text: string } | undefined>>({});
  let models = $state<Record<string, string[]>>({});
  let busy = $state<Record<string, boolean>>({});
  let engines = $state<{ id: string; name: string }[]>([]);
  let indexed = $state("");
  async function reindex() {
    indexed = "Indexing…";
    try {
      const n = await api.searchReindex();
      indexed = `Indexed ${n.toLocaleString()} files and folders.`;
    } catch (e) {
      indexed = String(e);
    }
  }

  const ACCENTS = ["system", "#3daee9", "#2980b9", "#1abc9c", "#27ae60", "#f67400", "#da4453", "#e91e63", "#9b59b6", "#7f8c8d"];

  $effect(() => {
    if (!active) return;
    api.appInfo().then((i) => (info = i));
    api.searchEngines().then((e) => (engines = e));
    api.aiProviders().then(async (p) => {
      providers = p;
      for (const x of p.filter((x) => x.needs_key || x.key_optional)) {
        api.aiKeyStatus(x.id).then((v) => (keyStatus[x.id] = v)).catch((e) => (keyStatus[x.id] = errText(e)));
      }
    });
  });

  const s = $derived(app.settings!);
  const save = () => app.save();

  function moveSection(i: number, d: number) {
    const items = s.sidebar.items;
    const j = i + d;
    if (j < 0 || j >= items.length) return;
    [items[i], items[j]] = [items[j], items[i]];
    app.save(0);
  }

  async function saveKey(id: string) {
    const k = (keyInput[id] ?? "").trim();
    if (!k) return;
    const ok = await app.attempt(() => api.aiKeySet(id, k), "API key saved in KDE Wallet");
    if (ok !== undefined) {
      keyInput[id] = "";
      keyStatus[id] = true;
    }
  }
  async function removeKey(id: string) {
    if (!(await confirmAsk("Remove this API key from KDE Wallet?", "Remove"))) return;
    if ((await app.attempt(() => api.aiKeyDelete(id), "API key removed")) !== undefined) keyStatus[id] = false;
  }
  async function test(id: string) {
    busy[id] = true;
    testResult[id] = undefined;
    await app.saveNow();
    try {
      const m = await api.aiModels(id);
      models[id] = m;
      const cfg = app.settings?.ai.providers[id];
      if (cfg && !cfg.model && m.length) {
        cfg.model = m[0];
        app.save(0);
      }
      testResult[id] = { ok: true, text: m.length ? `Connected. ${m.length} model${m.length === 1 ? "" : "s"} available.` : "Connected, but no models were listed." };
    } catch (e) {
      testResult[id] = { ok: false, text: errText(e) };
    } finally {
      busy[id] = false;
    }
  }
  async function exportData() {
    const p = await saveDialog({ defaultPath: "nexus-export.json", filters: [{ name: "JSON", extensions: ["json"] }] });
    if (p) await app.attempt(() => api.dataExport(p), "Exported");
  }
  async function clearData(what: "chats" | "clipboard" | "recent_apps", label: string) {
    if (!(await confirmAsk(`Delete all ${label}? This can't be undone.`))) return;
    await app.attempt(() => api.dataClear(what), `Deleted ${label}`);
  }
  async function resetAppearance() {
    app.settings = (await app.attempt(() => api.settingsReset("appearance"))) ?? app.settings;
  }
  async function resetSidebar() {
    app.settings = (await app.attempt(() => api.settingsReset("sidebar"))) ?? app.settings;
  }
</script>

<div class="page">
  <div class="page-head"><h1>Settings</h1></div>
  <div class="layout">
    <nav class="tabs">
      {#each TABS as t}
        <button class="ghost" class:current={tab === t.id} onclick={() => (tab = t.id)}><Icon name={t.icon} size={17} /> {t.label}</button>
      {/each}
    </nav>
    <div class="content">
      {#if tab === "appearance"}
        <section class="card">
          <h2>Theme</h2>
          <div class="row">
            {#each [["system", "Follow system", "Monitor"], ["light", "Light", "Sun"], ["dark", "Dark", "Moon"]] as [v, l, ic]}
              <button class:active={s.theme === v} onclick={() => { s.theme = v as any; save(); }}><Icon name={ic} size={16} /> {l}</button>
            {/each}
          </div>
          <p class="muted small" style="margin-top: 8px">“Follow system” uses your Plasma colour scheme{app.system.dark == null ? " (couldn't read it, so the web view's setting is used)" : ""}.</p>
        </section>
        <section class="card">
          <h2>Accent colour</h2>
          <div class="row wrap">
            {#each ACCENTS as a}
              <button class="swatch" class:active={s.accent === a} title={a === "system" ? "Plasma accent colour" : a} onclick={() => { s.accent = a; save(); }}
                style={`--c:${a === "system" ? (app.system.accent ?? "#3daee9") : a}`}>
                {#if a === "system"}<span class="small">System</span>{/if}
              </button>
            {/each}
            <label class="row small">Custom <input type="color" value={s.accent.startsWith("#") ? s.accent : app.accent} oninput={(e) => { s.accent = e.currentTarget.value; save(); }} /></label>
          </div>
        </section>
        <section class="card">
          <h2>Density</h2>
          <div class="row">
            <button class:active={s.density === "comfortable"} onclick={() => { s.density = "comfortable"; save(); }}>Comfortable</button>
            <button class:active={s.density === "compact"} onclick={() => { s.density = "compact"; save(); }}>Compact</button>
          </div>
          <p class="muted small" style="margin-top: 8px">NEXUS uses your Plasma font and turns animations off when Plasma's animation speed is set to instant.</p>
        </section>
        <button onclick={resetAppearance}><Icon name="RotateCcw" size={16} /> Reset appearance</button>
      {:else if tab === "sidebar"}
        <section class="card">
          <h2>Sections</h2>
          <p class="muted small">Order and visibility. Ctrl+1…9 follow this order. Settings always stays visible.</p>
          <div class="list">
            {#each s.sidebar.items as it, i (it.id)}
              {@const meta = SECTIONS.find((x) => x.id === it.id)}
              <div class="list-item">
                <input type="checkbox" checked={it.visible} disabled={it.id === "settings"} onchange={(e) => { it.visible = e.currentTarget.checked; app.save(0); }} aria-label={`Show ${meta?.label}`} />
                <Icon name={meta?.icon ?? "Zap"} size={17} />
                <span class="grow">{meta?.label}</span>
                <button class="ghost icon" title="Move up" onclick={() => moveSection(i, -1)} disabled={i === 0}><Icon name="ChevronUp" size={16} /></button>
                <button class="ghost icon" title="Move down" onclick={() => moveSection(i, 1)} disabled={i === s.sidebar.items.length - 1}><Icon name="ChevronDown" size={16} /></button>
              </div>
            {/each}
          </div>
          <label class="check" style="margin-top: 10px"><input type="checkbox" bind:checked={s.sidebar.collapsed} onchange={save} /> Show icons only (Ctrl+B)</label>
        </section>
        <button onclick={resetSidebar}><Icon name="RotateCcw" size={16} /> Reset sidebar</button>
      {:else if tab === "ai"}
        <section class="card">
          <h2>General</h2>
          <div class="grid2">
            <label class="field"><span>Default provider for new chats</span>
              <select bind:value={s.ai.default_provider} onchange={save}>
                {#each providers as p}<option value={p.id}>{p.name}{s.ai.providers[p.id]?.enabled ? "" : " (off)"}</option>{/each}
              </select>
            </label>
            <label class="field"><span>Max reply length (tokens, used by Claude)</span><input type="number" min="256" max="64000" step="256" bind:value={s.ai.max_tokens} onchange={save} /></label>
          </div>
          {#if info && info.wallet.Err}
            <p class="danger-text small" style="margin-top: 8px">{info.wallet.Err}</p>
          {/if}
        </section>
        {#each providers as p (p.id)}
          {@const c = s.ai.providers[p.id]}
          {#if c}
            <section class="card provider" class:off={!c.enabled}>
              <div class="row">
                <h2 class="grow" style="margin: 0">{p.name}</h2>
                <label class="check"><input type="checkbox" bind:checked={c.enabled} onchange={save} /> Enabled</label>
              </div>
              {#if c.enabled}
                <div class="grid2" style="margin-top: 10px">
                  <label class="field"><span>Endpoint</span><input type="url" bind:value={c.endpoint} placeholder={p.default_endpoint || "https://your-server:11434"} onchange={save} /></label>
                  <label class="field"><span>Default model</span>
                    <input type="text" list={`models-${p.id}`} bind:value={c.model} placeholder="Click Test connection to list models" onchange={save} />
                    <datalist id={`models-${p.id}`}>{#each models[p.id] ?? [] as m}<option value={m}></option>{/each}</datalist>
                  </label>
                  <label class="field"><span>Timeout (seconds)</span><input type="number" min="10" max="3600" bind:value={c.timeout_secs} onchange={save} /></label>
                  <label class="field"><span>Temperature (empty = provider default)</span>
                    <input type="number" min="0" max="2" step="0.1" value={c.temperature ?? ""} onchange={(e) => { const v = e.currentTarget.value; c.temperature = v === "" ? null : Number(v); save(); }} />
                  </label>
                  {#if p.needs_key || p.key_optional}
                    <div class="field wide">
                      <span class="muted small">API key {p.key_optional ? "(optional, sent as a Bearer token)" : ""}</span>
                      <div class="row">
                        <input type="password" class="grow" placeholder={keyStatus[p.id] === true ? "Saved in KDE Wallet. Paste a new key to replace it." : "Paste your API key"} bind:value={keyInput[p.id]} autocomplete="off" />
                        <button onclick={() => saveKey(p.id)} disabled={!keyInput[p.id]?.trim()}><Icon name="KeyRound" size={16} /> Save to wallet</button>
                        {#if keyStatus[p.id] === true}<button class="ghost danger" onclick={() => removeKey(p.id)}>Remove</button>{/if}
                      </div>
                      {#if typeof keyStatus[p.id] === "string"}<span class="danger-text small">{keyStatus[p.id]}</span>{/if}
                      {#if p.key_url}<span class="small"><a href={p.key_url} target="_blank" rel="noreferrer" onclick={(e) => { e.preventDefault(); api.openTarget(p.key_url); }}>Get a key</a></span>{/if}
                    </div>
                  {/if}
                </div>
                <div class="row" style="margin-top: 10px">
                  <button onclick={() => test(p.id)} disabled={busy[p.id]}><Icon name="PlugZap" size={16} /> {busy[p.id] ? "Testing…" : "Test connection"}</button>
                  {#if testResult[p.id]}<span class="small selectable" class:ok-text={testResult[p.id]!.ok} class:danger-text={!testResult[p.id]!.ok}>{testResult[p.id]!.text}</span>{/if}
                </div>
              {/if}
            </section>
          {/if}
        {/each}
      {:else if tab === "search"}
        <section class="card col">
          <p>Press <kbd>Meta</kbd>+<kbd>Space</kbd> anywhere to open Nexus Search, even when the Dashboard is closed. It finds apps, files, System Settings pages, NEXUS commands and extensions. When nothing matches, it offers to ask AI, search the web, or run what you typed as a command (only after you confirm).</p>
          <div class="grid2">
            <label class="field"><span>Web search engine</span>
              <select bind:value={s.search.engine} onchange={save}>
                {#each engines as e (e.id)}<option value={e.id}>{e.name}</option>{/each}
                <option value="custom">Custom…</option>
              </select>
            </label>
            {#if s.search.engine === "custom"}
              <label class="field"><span>Search address ({"{q}"} is replaced by your text)</span>
                <input type="text" class="mono" bind:value={s.search.custom_url} onchange={save} placeholder="https://example.com/search?q={"{q}"}" />
              </label>
            {/if}
          </div>
          <label class="check"><input type="checkbox" bind:checked={s.search.files} onchange={save} /> Search files and folders in my home folder (hidden folders are skipped)</label>
          <div class="row">
            <button onclick={reindex} disabled={!s.search.files}><Icon name="RefreshCw" size={16} /> Rebuild file index</button>
            <span class="muted small">{indexed || "The index refreshes by itself every 10 minutes."}</span>
          </div>
          <label class="check"><input type="checkbox" bind:checked={s.search.settings_pages} onchange={save} /> Show System Settings pages</label>
          <p class="muted small">AI answers use the provider and model from the AI providers tab; you can switch them for one question in the search window. If Meta+Space doesn't open it (for example because another app took the shortcut), go to System Settings → Keyboard → Shortcuts → NEXUS and set “Nexus Search”, or add a command shortcut for <code class="selectable">nexus --search</code>. Keeping NEXUS running in the tray (Startup tab) makes it open instantly.</p>
        </section>
      {:else if tab === "clipboard"}
        <section class="card col">
          <label class="check"><input type="checkbox" bind:checked={s.clipboard.enabled} onchange={save} /> Keep a clipboard history</label>
          <label class="check"><input type="checkbox" bind:checked={s.clipboard.ignore_secrets} onchange={save} /> Skip things that look like API keys or tokens</label>
          <div class="grid2">
            <label class="field"><span>Items to keep (pinned items don't count)</span><input type="number" min="10" max="5000" bind:value={s.clipboard.max_items} onchange={save} /></label>
            <label class="field"><span>Check every (milliseconds)</span><input type="number" min="250" max="10000" step="250" bind:value={s.clipboard.poll_ms} onchange={save} /></label>
          </div>
          <p class="muted small">History stays on this computer in the NEXUS database. On Plasma it's read from Klipper, which sees copies even when NEXUS is in the background.</p>
        </section>
      {:else if tab === "startup"}
        <section class="card col">
          <label class="check"><input type="checkbox" bind:checked={s.startup.autostart} onchange={() => app.save(0)} /> Start NEXUS when I log in</label>
          <label class="check"><input type="checkbox" bind:checked={s.startup.start_hidden} onchange={() => app.save(0)} disabled={!s.startup.autostart} /> …in the tray, without opening the window</label>
          <label class="check"><input type="checkbox" bind:checked={s.startup.close_to_tray} onchange={save} /> Closing the window keeps NEXUS running in the tray (automations and clipboard keep working)</label>
          <p class="muted small">Meta+Space opens Nexus Search. Keep NEXUS in the tray and it opens instantly.</p>
        </section>
      {:else if tab === "data"}
        <section class="card col">
          <h2>Your data</h2>
          <p class="small">Everything is stored locally{info ? ":" : "."} {#if info}<code class="selectable">{info.data_dir}</code>{/if}. API keys are only in KDE Wallet. NEXUS sends nothing anywhere except chat messages to the AI provider you choose.</p>
          <div class="row wrap">
            <button onclick={exportData}><Icon name="FileDown" size={16} /> Export everything (JSON)</button>
          </div>
        </section>
        <section class="card col">
          <h2>Delete</h2>
          <div class="row wrap">
            <button class="danger" onclick={() => clearData("chats", "AI chats")}>Delete all chats</button>
            <button class="danger" onclick={() => clearData("clipboard", "clipboard history, including pinned items")}>Delete clipboard history</button>
            <button class="danger" onclick={() => clearData("recent_apps", "recent apps")}>Forget recent apps</button>
          </div>
        </section>
      {:else if tab === "about"}
        <section class="card col">
          <h2>NEXUS {info?.version ?? ""}</h2>
          <p>A productivity hub for KDE Plasma. Rust + Tauri backend, HTML frontend. MIT licence.</p>
          {#if info}
            <div class="small muted">Session: {info.session || "unknown"} · Data: <span class="selectable">{info.data_dir}</span></div>
            <div class="small muted">Wallet: {info.wallet.Err ? info.wallet.Err : "available"}</div>
          {/if}
          <h3 style="margin-top: 10px">Keyboard shortcuts</h3>
          <div class="keys small">
            <span>Ctrl+1 … Ctrl+9</span><span>Open a section</span>
            <span>Ctrl+K</span><span>Command palette</span>
            <span>Ctrl+B</span><span>Collapse sidebar</span>
            <span>Ctrl+,</span><span>Settings</span>
            <span>Enter / Shift+Enter</span><span>Send / new line in chat</span>
          </div>
        </section>
      {/if}
    </div>
  </div>
</div>

<style>
  .layout { flex: 1; display: grid; grid-template-columns: 200px 1fr; min-height: 0; }
  .tabs { display: flex; flex-direction: column; gap: 2px; padding: 12px 8px; border-right: 1px solid var(--border); background: var(--surface); }
  .tabs button { justify-content: flex-start; gap: 10px; }
  .tabs button.current { background: color-mix(in srgb, var(--accent) 16%, transparent); color: var(--accent); }
  .content { overflow-y: auto; padding: 16px 20px; display: flex; flex-direction: column; gap: 12px; align-items: flex-start; }
  .content > section { width: 100%; max-width: 820px; }
  .grid2 { display: grid; grid-template-columns: 1fr 1fr; gap: 10px; }
  .wide { grid-column: span 2; }
  .provider.off { opacity: 0.8; }
  .swatch { width: 44px; height: 30px; padding: 0; background: var(--c); border: 2px solid transparent; color: #fff; }
  .swatch.active { border-color: var(--text); }
  .swatch:first-child { width: 70px; }
  input[type="color"] { width: 40px; height: 30px; border: 1px solid var(--border); border-radius: var(--radius); background: none; padding: 2px; }
  .keys { display: grid; grid-template-columns: 180px 1fr; gap: 4px 12px; }
  .keys span:nth-child(odd) { font-family: var(--mono); }
</style>
