<script lang="ts">
  import { save as saveDialog } from "@tauri-apps/plugin-dialog";
  import { app, SECTIONS } from "../lib/state.svelte";
  import { api, errText, type AppInfo, type ProviderInfo, type NotchStatus, type NotchFeature, type ToolInfo, type ClaudeStatus } from "../lib/api";
  import { confirmAsk } from "../lib/dialogs";
  import { IS_MAC, MOD, SEARCH_KEYS, SEARCH_SHORTCUT, NOTCH_UNAVAILABLE } from "../lib/platform";
  import Icon from "../components/Icon.svelte";

  let { active }: { active: boolean } = $props();
  const ALL_TABS = [
    { id: "appearance", label: "Appearance", icon: "Palette" },
    { id: "sidebar", label: "Sidebar", icon: "PanelLeftOpen" },
    { id: "ai", label: "AI providers", icon: "Bot" },
    { id: "search", label: "Nexus Search", icon: "Search" },
    { id: "notch", label: "NEXUS Notch", icon: "Sparkles" },
    { id: "clipboard", label: "Clipboard", icon: "Clipboard" },
    { id: "startup", label: "Startup", icon: "Rocket" },
    { id: "data", label: "Data and privacy", icon: "Database" },
    { id: "about", label: "About", icon: "Info" },
  ];
  const TABS = ALL_TABS;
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
  let monitors = $state<string[]>([]);
  let notchInfo = $state<NotchStatus | null>(null);
  let claude = $state<ClaudeStatus | null>(null);
  const ALL_NOTCH_FEATURES: { id: NotchFeature; label: string; hint: string }[] = [
    { id: "media", label: "Now playing", hint: "Track, artwork and controls for any MPRIS player" },
    { id: "notifications", label: "Notifications", hint: "Pop up incoming KDE notifications" },
    { id: "shelf", label: "Shelf", hint: "Drag files and text onto the Notch, drag them out later" },
    { id: "clipboard", label: "Clipboard", hint: "Recent NEXUS clipboard history" },
    { id: "ai", label: "Ask AI", hint: "Quick questions with your default provider and model" },
    { id: "system", label: "System", hint: "Battery, CPU, memory and network" },
    { id: "shortcuts", label: "NEXUS shortcuts", hint: "Search, Dashboard, sections and favourite actions" },
  ];
  // Now playing and Notifications read Linux desktop services; not on a Mac.
  const NOTCH_FEATURES = ALL_NOTCH_FEATURES.filter((f) => !NOTCH_UNAVAILABLE.includes(f.id));
  $effect(() => {
    if (active && tab === "notch") {
      api.notchMonitors().then((m) => (monitors = m)).catch(() => {});
      api.notchStatus().then((st) => (notchInfo = st)).catch(() => {});
      api.claudeStatus().then((st) => (claude = st)).catch(() => {});
    }
  });
  let toolInfo = $state<ToolInfo[]>([]);
  $effect(() => {
    if (active && tab === "ai" && !toolInfo.length) {
      api.aiToolsList().then((t) => (toolInfo = t)).catch(() => {});
      api.aiKeyStatus("ollama_web").then((v) => (keyStatus["ollama_web"] = v)).catch((e) => (keyStatus["ollama_web"] = errText(e)));
    }
  });
  function toggleDefaultTool(id: string, on: boolean) {
    const t = app.settings!.ai.tools;
    t.enabled = on ? [...new Set([...t.enabled, id])] : t.enabled.filter((x) => x !== id);
    save();
  }

  async function connectClaude(on: boolean) {
    const ask = on
      ? `NEXUS adds its hooks to ${claude?.path}. Everything else in the file stays as it is, and the old version is kept next to it as settings.json.before-nexus.`
      : `NEXUS takes its hooks out of ${claude?.path}. Claude then only asks in its own window.`;
    if (!(await confirmAsk(ask, on ? "Connect" : "Disconnect"))) return;
    claude = (await app.attempt(() => api.claudeConnect(on), on ? "Connected to Claude Code" : "Disconnected from Claude Code")) ?? claude;
  }

  async function resetNotch() {
    app.settings = (await app.attempt(() => api.settingsReset("notch"))) ?? app.settings;
  }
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
  async function clearData(what: "chats" | "clipboard" | "recent_apps" | "shelf", label: string) {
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

{#snippet notchMode()}
  <div class="modes" role="radiogroup" aria-label="Notch Mode">
    {#each [["island", "Island", "A floating pill just below the top edge. Can sit left, centre or right."], ["notch", "Notch", "Attached to the top edge like a laptop's camera notch, always centred. Opens downwards."]] as [v, l, hint]}
      <button class="mode" class:active={s.notch.style === v} role="radio" aria-checked={s.notch.style === v}
        onclick={() => { s.notch.style = v as "island" | "notch"; app.save(0); }}>
        <span class="preview" aria-hidden="true"><span class={`shape ${v}`}></span></span>
        <span class="mode-text"><b>{l}</b><span class="muted small">{hint}</span></span>
      </button>
    {/each}
  </div>
{/snippet}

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
          <p class="muted small" style="margin-top: 8px">{#if IS_MAC}NEXUS follows macOS's light or dark appearance and accent colour, and turns animations off with Reduce motion (Accessibility → Display).{:else}NEXUS uses your Plasma font and turns animations off when Plasma's animation speed is set to instant.{/if}</p>
        </section>
        <section class="card">
          <h2>Notch Mode</h2>
          <p class="muted small" style="margin-bottom: 10px">How NEXUS Notch looks at the top of the screen. It changes right away, also while something is open on it; everything on the Notch works the same in both.</p>
          {@render notchMode()}
          {#if !s.notch.enabled}
            <div class="row" style="margin-top: 10px">
              <span class="muted small">The Notch is turned off.</span>
              <button onclick={() => { s.notch.enabled = true; app.save(0); }}><Icon name="Eye" size={16} /> Show it</button>
            </div>
          {/if}
          <button class="ghost small" style="margin-top: 8px" onclick={() => (tab = "notch")}>More Notch settings <Icon name="ChevronRight" size={14} /></button>
        </section>
        <button onclick={resetAppearance}><Icon name="RotateCcw" size={16} /> Reset appearance</button>
      {:else if tab === "sidebar"}
        <section class="card">
          <h2>Sections</h2>
          <p class="muted small">Order and visibility. {MOD}+1…9 follow this order. Settings always stays visible.</p>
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
          <label class="check" style="margin-top: 10px"><input type="checkbox" bind:checked={s.sidebar.collapsed} onchange={save} /> Show icons only ({MOD}+B)</label>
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
        <section class="card">
          <h2>Tools</h2>
          <p class="muted small">Tools let the AI look things up and act for you, like in the Ollama app or Alpaca. Choose the ones new chats start with; each chat can change them with the <Icon name="Wrench" size={13} /> button. Every tool call shows up in the reply. Your model has to support tool calling (for example Llama 3.1+, Qwen 3, Mistral, GPT, Claude, Gemini); if it doesn't, the chat goes on without tools.</p>
          <div class="tool-grid">
            {#each toolInfo as t (t.id)}
              <label class="check" title={t.description}>
                <input type="checkbox" checked={s.ai.tools.enabled.includes(t.id)} onchange={(e) => toggleDefaultTool(t.id, e.currentTarget.checked)} />
                <span>{t.name}<br /><span class="muted small">{t.description}{t.private ? ". Sends this to your AI provider" : ""}{t.asks_first ? ". Always asks you first" : ""}</span></span>
              </label>
            {/each}
          </div>
          <div class="grid2" style="margin-top: 12px">
            <label class="field"><span>Web search with</span>
              <select bind:value={s.ai.tools.search_engine} onchange={save}>
                <option value="duckduckgo">DuckDuckGo (no account needed)</option>
                <option value="searxng">SearXNG (your own instance)</option>
                <option value="ollama">Ollama web search (ollama.com key)</option>
              </select>
            </label>
            <label class="field"><span>Tool rounds per reply</span><input type="number" min="1" max="20" bind:value={s.ai.tools.max_rounds} onchange={save} /></label>
            {#if s.ai.tools.search_engine === "searxng"}
              <label class="field wide"><span>SearXNG address (JSON output must be enabled)</span><input type="url" placeholder="https://searx.example.org" bind:value={s.ai.tools.searxng_url} onchange={save} /></label>
            {/if}
            {#if s.ai.tools.search_engine === "ollama"}
              <div class="field wide">
                <span class="muted small">ollama.com API key (also used to read pages)</span>
                <div class="row">
                  <input type="password" class="grow" placeholder={keyStatus["ollama_web"] === true ? "Saved in KDE Wallet. Paste a new key to replace it." : "Paste your ollama.com API key"} bind:value={keyInput["ollama_web"]} autocomplete="off" />
                  <button onclick={() => saveKey("ollama_web")} disabled={!keyInput["ollama_web"]?.trim()}><Icon name="KeyRound" size={16} /> Save to wallet</button>
                  {#if keyStatus["ollama_web"] === true}<button class="ghost danger" onclick={() => removeKey("ollama_web")}>Remove</button>{/if}
                </div>
                {#if typeof keyStatus["ollama_web"] === "string"}<span class="danger-text small">{keyStatus["ollama_web"]}</span>{/if}
                <span class="small"><a href="https://ollama.com/settings/keys" target="_blank" rel="noreferrer" onclick={(e) => { e.preventDefault(); api.openTarget("https://ollama.com/settings/keys"); }}>Get a key</a></span>
              </div>
            {/if}
            <label class="check wide"><input type="checkbox" bind:checked={s.ai.tools.allow_local_urls} onchange={save} /> Let “Read web pages” open addresses on this computer and your local network</label>
          </div>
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
          <p>Press <kbd>{SEARCH_KEYS[0]}</kbd>+<kbd>{SEARCH_KEYS[1]}</kbd> anywhere to open Nexus Search, even when the Dashboard is closed. It finds apps, files, {IS_MAC ? "" : "System Settings pages, "}NEXUS commands and extensions. When nothing matches, it offers to ask AI, search the web, or run what you typed as a command (only after you confirm).</p>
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
          {#if !IS_MAC}<label class="check"><input type="checkbox" bind:checked={s.search.settings_pages} onchange={save} /> Show System Settings pages</label>{/if}
          <p class="muted small">AI answers use the provider and model from the AI providers tab; you can switch them for one question in the search window. {#if IS_MAC}NEXUS registers Option+Space itself while it's running, so keep it open (closing the window keeps it in the menu bar). If another app already uses Option+Space, that app wins; turn its shortcut off.{:else}If Meta+Space doesn't open it (for example because another app took the shortcut), go to System Settings → Keyboard → Shortcuts → NEXUS and set “Nexus Search”, or add a command shortcut for <code class="selectable">nexus --search</code>. Keeping NEXUS running in the tray (Startup tab) makes it open instantly.{/if}</p>
        </section>
      {:else if tab === "notch"}
        <section class="card col">
          <label class="check"><input type="checkbox" bind:checked={s.notch.enabled} onchange={() => app.save(0)} /> <b>Show NEXUS Notch</b> at the top of the screen</label>
          <p class="muted small">A Dynamic Island-style bar that always shows the time and battery and opens into music, notifications, the Shelf, clipboard, AI and system info. It works while the Dashboard is closed; with it on, closing the Dashboard keeps NEXUS running. The tray menu can show or hide it too.</p>
          {#if notchInfo && s.notch.enabled}
            <p class="small muted">Window: {notchInfo.window.mode === "layer-shell" ? "Wayland layer-shell (native)" : notchInfo.window.mode === "x11" ? "X11 dock window" : notchInfo.window.mode === "fallback" ? "regular window (gtk-layer-shell isn't installed or KWin doesn't offer layer-shell)" : notchInfo.window.mode === "macos" ? (notchInfo.window.hw_notch ? "above the menu bar, around the camera notch" : "above the menu bar") : "starting…"}</p>
          {/if}
          {#if !s.startup.autostart}
            <label class="check"><input type="checkbox" checked={false} onchange={() => { s.startup.autostart = true; s.startup.start_hidden = true; app.save(0); }} /> Start NEXUS at login (in the tray) so the Notch is always there</label>
          {/if}
        </section>
        {#if s.notch.enabled}
          <section class="card col">
            <h2>Notch Mode</h2>
            {@render notchMode()}
          </section>
          <section class="card col">
            <h2>Position</h2>
            {#if s.notch.style === "notch"}<p class="muted small">{#if IS_MAC}Notch mode is always centred. On a screen with a camera notch it wraps around it; elsewhere it touches the top edge (or the menu bar, if it stays below it).{:else}Notch mode is always centred and touches the top edge (or a panel at the top, if it stays below panels).{/if} Where and the gap apply to Island mode.</p>{/if}
            <div class="grid2">
              <label class="field"><span>Where</span>
                <select bind:value={s.notch.position} onchange={() => app.save(0)} disabled={s.notch.style === "notch"}>
                  <option value="center">Top centre</option><option value="left">Top left</option><option value="right">Top right</option>
                </select>
              </label>
              <label class="field"><span>Screen</span>
                <select bind:value={s.notch.monitor} onchange={() => app.save(0)}>
                  <option value="">Active screen (KWin decides)</option>
                  {#each monitors as m}<option value={m}>{m}</option>{/each}
                  {#if s.notch.monitor && !monitors.includes(s.notch.monitor)}<option value={s.notch.monitor}>{s.notch.monitor} (not connected)</option>{/if}
                </select>
              </label>
              <label class="field"><span>Gap from the top edge: {s.notch.margin_top}px</span><input type="range" min="0" max="40" bind:value={s.notch.margin_top} onchange={() => app.save(0)} disabled={s.notch.style === "notch"} /></label>
            </div>
            <label class="check"><input type="checkbox" bind:checked={s.notch.respect_panels} onchange={() => app.save(0)} /> {IS_MAC ? "Stay below the menu bar (off: sit on top of it)" : "Stay below a panel at the top of the screen (off: sit on top of it)"}</label>
            <label class="check"><input type="checkbox" bind:checked={s.notch.over_fullscreen} onchange={() => app.save(0)} /> Show above full-screen apps and games</label>
          </section>
          <section class="card col">
            <h2>Features</h2>
            {#each NOTCH_FEATURES as f}
              <label class="check"><input type="checkbox" bind:checked={s.notch.features[f.id]} onchange={save} /> {f.label} <span class="muted small">· {f.hint}</span></label>
            {/each}
          </section>
          <section class="card col">
            <h2>Claude Code</h2>
            <p class="muted small">When Claude Code needs a permission or asks you a question, the Notch opens with it and sends your answer back. Claude's own prompt stays open too: answer in either place. NEXUS never answers by itself, and nothing changes for Claude while NEXUS is closed.</p>
            {#if claude?.error}
              <p class="small danger-text">{claude.error}</p>
            {:else if claude?.connected}
              <label class="check"><input type="checkbox" bind:checked={s.notch.claude} onchange={save} /> Show Claude's requests on the Notch</label>
              {#if claude.hooks_off}<p class="small danger-text">Hooks are turned off in Claude Code's settings (disableAllHooks), so Claude won't tell NEXUS anything.</p>{/if}
              <div class="row"><span class="small muted"><Icon name="CircleCheck" size={14} /> Connected. Claude sessions that were already open may need a restart.</span></div>
              <div class="row"><button onclick={() => connectClaude(false)}><Icon name="Unplug" size={16} /> Disconnect</button></div>
            {:else if claude}
              {#if claude.outdated}<p class="small danger-text">Connected by another NEXUS version. Connect again to update it.</p>{/if}
              {#if !claude.claude_found}<p class="small muted">Claude Code wasn't found on this computer. You can connect anyway.</p>{/if}
              <div class="row"><button class="primary" onclick={() => connectClaude(true)}><Icon name="Plug" size={16} /> Connect Claude Code</button></div>
            {/if}
          </section>
          <section class="card col">
            <h2>Behaviour and animation</h2>
            <div class="grid2">
              <label class="field"><span>Open it</span>
                <select bind:value={s.notch.expand_on} onchange={save}><option value="hover">When the pointer rests on it</option><option value="click">When I click it</option></select>
              </label>
              <label class="field"><span>Shrink back after the pointer leaves: {s.notch.collapse_delay_secs.toFixed(1)} s</span><input type="range" min="0" max="5" step="0.1" bind:value={s.notch.collapse_delay_secs} onchange={save} /></label>
              <label class="field"><span>Animations</span>
                <select bind:value={s.notch.animations} onchange={save}><option value="smooth">Smooth (springy)</option><option value="reduced">Reduced (quick fades)</option><option value="off">Off</option></select>
              </label>
              <label class="field"><span>Animation speed: {s.notch.animation_speed <= 0.8 ? "fast" : s.notch.animation_speed >= 1.3 ? "slow" : "normal"}</span><input type="range" min="0.5" max="2" step="0.1" bind:value={s.notch.animation_speed} onchange={save} disabled={s.notch.animations === "off"} /></label>
              <label class="field"><span>Show a notification for (seconds)</span><input type="number" min="2" max="60" bind:value={s.notch.notification_secs} onchange={save} /></label>
            </div>
            {#if !IS_MAC}
            <label class="check"><input type="checkbox" bind:checked={s.notch.media_events} onchange={save} /> Pop up briefly when a new song starts</label>
            <label class="check"><input type="checkbox" bind:checked={s.notch.critical_only_when_dnd} onchange={save} /> In Do Not Disturb, only pop up for critical notifications</label>
            {/if}
            <p class="muted small">{IS_MAC ? "Reduce motion (Accessibility → Display)" : "Plasma's “Animation speed: instant”"} turns the Notch's animations to reduced as well.</p>
          </section>
          <section class="card col">
            <h2>Appearance</h2>
            <div class="grid2">
              <label class="field"><span>Theme</span>
                <select bind:value={s.notch.theme} onchange={save}><option value="dark">Dark (classic island)</option><option value="light">Light</option><option value="nexus">Follow NEXUS / {IS_MAC ? "macOS" : "Plasma"}</option></select>
              </label>
              <label class="field"><span>Size</span>
                <select bind:value={s.notch.size} onchange={save}><option value="compact">Compact</option><option value="regular">Regular</option><option value="large">Large</option></select>
              </label>
              <label class="field"><span>Translucency: {s.notch.translucency}%</span><input type="range" min="0" max="100" step="5" bind:value={s.notch.translucency} onchange={save} /></label>
            </div>
            <label class="check"><input type="checkbox" bind:checked={s.notch.accent_glow} onchange={save} /> Soft accent-colour glow when open</label>
          </section>
          <section class="card col">
            <h2>Clock and battery</h2>
            <div class="grid2">
              <label class="field"><span>Clock</span>
                <select bind:value={s.notch.clock_format} onchange={save}><option value="system">Like the system ({IS_MAC ? "region" : "Plasma clock / region"})</option><option value="24h">24-hour</option><option value="12h">12-hour</option></select>
              </label>
            </div>
            <label class="check"><input type="checkbox" bind:checked={s.notch.show_seconds} onchange={save} /> Show seconds</label>
            <label class="check"><input type="checkbox" bind:checked={s.notch.show_date} onchange={save} /> Show the date</label>
            <label class="check"><input type="checkbox" bind:checked={s.notch.show_battery} onchange={save} /> Show the battery (hidden by itself on computers without one)</label>
            <label class="check"><input type="checkbox" bind:checked={s.notch.show_battery_percent} onchange={save} disabled={!s.notch.show_battery} /> …with the percentage</label>
          </section>
          <section class="card col">
            <h2>Shelf</h2>
            <label class="check"><input type="checkbox" bind:checked={s.notch.shelf.expand_on_drag} onchange={save} /> Open the drop area when I drag something onto the Notch</label>
            <label class="check"><input type="checkbox" bind:checked={s.notch.shelf.remove_after_drop} onchange={save} /> Take an item off the Shelf once another app accepts it</label>
            <label class="check"><input type="checkbox" bind:checked={s.notch.shelf.show_count} onchange={save} /> Show the number of items on the closed Notch</label>
            <div class="grid2">
              <label class="field"><span>Most items to keep</span><input type="number" min="1" max="500" bind:value={s.notch.shelf.max_items} onchange={save} /></label>
            </div>
            <p class="muted small">The Shelf remembers where your files are; it never copies, moves or deletes them. Text is kept in the NEXUS database. Items stay after a restart.</p>
            <div class="row"><button class="danger" onclick={() => clearData("shelf", "Shelf items (your files are not touched)")}>Clear the Shelf</button></div>
          </section>
          <button onclick={resetNotch}><Icon name="RotateCcw" size={16} /> Reset Notch settings</button>
        {/if}
      {:else if tab === "clipboard"}
        <section class="card col">
          <label class="check"><input type="checkbox" bind:checked={s.clipboard.enabled} onchange={save} /> Keep a clipboard history</label>
          <label class="check"><input type="checkbox" bind:checked={s.clipboard.ignore_secrets} onchange={save} /> Skip things that look like API keys or tokens</label>
          <div class="grid2">
            <label class="field"><span>Items to keep (pinned items don't count)</span><input type="number" min="10" max="5000" bind:value={s.clipboard.max_items} onchange={save} /></label>
            <label class="field"><span>Check every (milliseconds)</span><input type="number" min="250" max="10000" step="250" bind:value={s.clipboard.poll_ms} onchange={save} /></label>
          </div>
          <p class="muted small">History stays on this computer in the NEXUS database.{#if !IS_MAC} On Plasma it's read from Klipper, which sees copies even when NEXUS is in the background.{/if}</p>
        </section>
      {:else if tab === "startup"}
        <section class="card col">
          <label class="check"><input type="checkbox" bind:checked={s.startup.autostart} onchange={() => app.save(0)} /> Start NEXUS when I log in</label>
          <label class="check"><input type="checkbox" bind:checked={s.startup.start_hidden} onchange={() => app.save(0)} disabled={!s.startup.autostart} /> …in the tray, without opening the window</label>
          <label class="check"><input type="checkbox" bind:checked={s.startup.close_to_tray} onchange={save} /> Closing the window keeps NEXUS running in the tray (automations and clipboard keep working)</label>
          <p class="muted small">{SEARCH_SHORTCUT} opens Nexus Search. Keep NEXUS in the {IS_MAC ? "menu bar" : "tray"} and it opens instantly.</p>
        </section>
      {:else if tab === "data"}
        <section class="card col">
          <h2>Your data</h2>
          <p class="small">Everything is stored locally{info ? ":" : "."} {#if info}<code class="selectable">{info.data_dir}</code>{/if}. API keys are only in {IS_MAC ? "the macOS Keychain" : "KDE Wallet"}. NEXUS sends nothing anywhere except chat messages to the AI provider you choose.</p>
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
          <p>A productivity hub for {IS_MAC ? "macOS" : "KDE Plasma"}. Rust + Tauri backend, HTML frontend. MIT licence.</p>
          {#if info}
            <div class="small muted">{#if info.os === "macos"}macOS{:else}Session: {info.session || "unknown"}{/if} · Data: <span class="selectable">{info.data_dir}</span></div>
            <div class="small muted">Wallet: {info.wallet.Err ? info.wallet.Err : "available"}</div>
          {/if}
          <h3 style="margin-top: 10px">Keyboard shortcuts</h3>
          <div class="keys small">
            <span>{SEARCH_SHORTCUT}</span><span>Nexus Search (anywhere)</span>
            <span>{MOD}+1 … {MOD}+9</span><span>Open a section</span>
            <span>{MOD}+K</span><span>Command palette</span>
            <span>{MOD}+B</span><span>Collapse sidebar</span>
            <span>{MOD}+,</span><span>Settings</span>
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
  .modes { display: grid; grid-template-columns: 1fr 1fr; gap: 10px; }
  .mode { display: flex; flex-direction: column; align-items: stretch; gap: 10px; padding: 10px; height: auto; text-align: left; border: 2px solid var(--border); white-space: normal; }
  .mode.active { border-color: var(--accent); background: color-mix(in srgb, var(--accent) 10%, transparent); }
  .mode-text { display: flex; flex-direction: column; gap: 2px; }
  .preview { position: relative; height: 54px; border-radius: 8px; overflow: hidden; background: linear-gradient(135deg, color-mix(in srgb, var(--accent) 35%, #20232b), #15171c); }
  .shape { position: absolute; left: 50%; transform: translateX(-50%); background: #0e0e11; border: 1px solid rgba(255, 255, 255, 0.14); }
  .shape.island { top: 7px; width: 74px; height: 15px; border-radius: 8px; box-shadow: 0 3px 8px rgba(0, 0, 0, 0.4); }
  .shape.notch { top: 0; width: 96px; height: 15px; border-top: 0; border-radius: 0 0 7px 7px; }
  .swatch:first-child { width: 70px; }
  input[type="color"] { width: 40px; height: 30px; border: 1px solid var(--border); border-radius: var(--radius); background: none; padding: 2px; }
  .keys { display: grid; grid-template-columns: 180px 1fr; gap: 4px 12px; }
  .keys span:nth-child(odd) { font-family: var(--mono); }
  .tool-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(240px, 1fr)); gap: 8px 16px; }
  .tool-grid .check { align-items: flex-start; }
</style>
