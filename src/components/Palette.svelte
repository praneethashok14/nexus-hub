<script lang="ts">
  // The launcher shared by Nexus Search (Meta+Space), the Ctrl+K overlay and the
  // Command Palette page. One list, ranked across apps, files, settings pages,
  // actions, NEXUS commands, chats and extension prompts, with three fallbacks:
  // Ask AI, web search and Run command (which never runs without confirmation).
  import { onDestroy, onMount, tick } from "svelte";
  import { app, SECTIONS } from "../lib/state.svelte";
  import { MOD } from "../lib/platform";
  import {
    api, type App, type Action, type Conversation, type Extension, type FileHit, type SettingPage,
    type ProviderInfo, type CmdEvent,
  } from "../lib/api";
  import { score } from "../lib/fuzzy";
  import { calc } from "../lib/calc";
  import { renderMarkdown } from "../lib/markdown";
  import Icon from "./Icon.svelte";
  import { convertFileSrc } from "@tauri-apps/api/core";
  import { homeDir } from "@tauri-apps/api/path";

  let { overlay = false, search = false, onclose = () => {} }: { overlay?: boolean; search?: boolean; onclose?: () => void } = $props();

  interface Item {
    key: string; // stable id, also used for usage stats
    title: string;
    subtitle?: string;
    meta?: string; // right-aligned detail (shortcut, date, category)
    group: string;
    icon?: string;
    image?: string | null;
    keywords?: string;
    run: () => void | Promise<void>;
    /** "stay": keep the launcher open (a view inside it, or navigation in the main window). */
    stay?: boolean;
    /** Second action (Alt+Enter or its button), e.g. "Send with NEXUS Drop" for files. */
    alt?: { title: string; icon: string; run: () => void | Promise<void> };
  }
  interface Scored { it: Item; s: number }

  // ---------- data ----------
  let query = $state("");
  let selected = $state(0);
  let apps = $state<App[]>([]);
  let actions = $state<Action[]>([]);
  let chats = $state<Conversation[]>([]);
  let exts = $state<Extension[]>([]);
  let pages = $state<SettingPage[]>([]);
  let usage = $state<Record<string, { count: number; last_used: number }>>({});
  let engines = $state<{ id: string; name: string }[]>([]);
  let providers = $state<ProviderInfo[]>([]);
  let files = $state<{ q: string; hits: FileHit[] }>({ q: "", hits: [] });
  let input = $state<HTMLInputElement>();
  let listEl = $state<HTMLDivElement>();
  let view = $state<"list" | "ai" | "cmd">("list");

  async function load() {
    const [a, b, c, d, e, f, g, h] = await Promise.allSettled([
      api.appsList(), api.actionsList(), api.chatList("", 50), api.extList(),
      app.settings?.search.settings_pages === false ? Promise.resolve([]) : api.searchSettingsPages(),
      api.searchUsage(), api.searchEngines(), api.aiProviders(),
    ]);
    if (a.status === "fulfilled") apps = a.value;
    if (b.status === "fulfilled") actions = b.value;
    if (c.status === "fulfilled") chats = c.value;
    if (d.status === "fulfilled") exts = d.value;
    if (e.status === "fulfilled") pages = e.value;
    if (f.status === "fulfilled") usage = f.value;
    if (g.status === "fulfilled") engines = g.value;
    if (h.status === "fulfilled") providers = h.value;
  }

  // File search runs in Rust against an in-memory index; debounce it a little.
  let fileTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    const q = query.trim();
    clearTimeout(fileTimer);
    if (q.length < 2 || app.settings?.search.files === false) {
      files = { q: "", hits: [] };
      return;
    }
    fileTimer = setTimeout(async () => {
      try {
        const hits = await api.searchFiles(q, 30);
        if (query.trim() === q) files = { q, hits };
      } catch {
        files = { q, hits: [] };
      }
    }, 90);
  });

  function done() {
    query = "";
    onclose();
  }

  function setTheme(t: "light" | "dark" | "system") {
    if (!app.settings) return;
    app.settings.theme = t;
    app.save(0);
  }

  let home = $state("");
  homeDir().then((h) => (home = h.replace(/\/$/, ""))).catch(() => {});
  const tilde = (p: string) => (home && p.startsWith(home) ? "~" + p.slice(home.length) : p);
  function when(secs: number): string {
    if (!secs) return "";
    const d = new Date(secs * 1000);
    const days = (Date.now() - d.getTime()) / 86_400_000;
    if (days < 1) return d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    if (days < 365) return d.toLocaleDateString([], { day: "numeric", month: "short" });
    return d.toLocaleDateString([], { year: "numeric", month: "short" });
  }

  // ---------- AI fallback state (shared NEXUS AI backend and settings) ----------
  const providerName = (id: string) => providers.find((p) => p.id === id)?.name ?? id;
  let aiProvider = $state("");
  let aiModel = $state("");
  $effect(() => {
    if (!aiProvider && app.settings) {
      aiProvider = app.settings.ai.default_provider;
      aiModel = app.settings.ai.providers[aiProvider]?.model ?? "";
    }
  });
  const engineName = $derived.by(() => {
    const id = app.settings?.search.engine ?? "google";
    if (id === "custom") return "the web";
    return engines.find((e) => e.id === id)?.name ?? "Google";
  });

  // ---------- ranking ----------
  function boost(key: string): number {
    const u = usage[key];
    if (!u) return 0;
    const age = Date.now() / 1000 - u.last_used;
    return Math.min(u.count, 25) * 12 + (age < 86_400 ? 80 : age < 604_800 ? 40 : 0);
  }
  function scoreItem(it: Item, q: string): number {
    let s = score(q, it.title);
    if (it.keywords) s = Math.max(s, score(q, it.keywords) * 0.6);
    return s > 0 ? s + boost(it.key) : 0;
  }

  const commands: Item[] = $derived([
    ...SECTIONS.map((s, i) => ({ key: `go:${s.id}`, title: `Go to ${s.label}`, meta: search ? "" : `${MOD}+${i + 1}`, group: "NEXUS", icon: s.icon, keywords: "dashboard section open", run: () => app.request("section", s.id), stay: true })),
    { key: "dashboard", title: "Open NEXUS Dashboard", group: "NEXUS", icon: "LayoutGrid", keywords: "main window show nexus", run: () => app.request("section", app.section), stay: true },
    { key: "new-chat", title: "New AI chat", group: "NEXUS", icon: "Plus", keywords: "conversation ask", run: () => app.request("chat", "new"), stay: true },
    { key: "theme-dark", title: "Theme: Dark", group: "NEXUS", icon: "Moon", keywords: "appearance night", run: () => setTheme("dark") },
    { key: "theme-light", title: "Theme: Light", group: "NEXUS", icon: "Sun", keywords: "appearance day", run: () => setTheme("light") },
    { key: "theme-system", title: "Theme: Follow system", group: "NEXUS", icon: "Monitor", keywords: "appearance auto", run: () => setTheme("system") },
    { key: "clip-pause", title: "Pause or resume clipboard history", group: "NEXUS", icon: "Pause", keywords: "privacy clipboard", run: async () => {
      const p = await api.clipPaused();
      await api.clipPause(!p);
      app.toast(p ? "Clipboard history resumed" : "Clipboard history paused");
    } },
    { key: "reindex", title: "Rebuild the file search index", group: "NEXUS", icon: "RefreshCw", keywords: "files search refresh", run: async () => {
      await app.attempt(async () => { const n = await api.searchReindex(); app.toast(`Indexed ${n.toLocaleString()} files and folders`); });
    } },
    ...(search ? [] : [{ key: "sidebar", title: "Toggle sidebar", meta: `${MOD}+B`, group: "NEXUS", icon: "PanelLeftClose", run: () => { if (app.settings) { app.settings.sidebar.collapsed = !app.settings.sidebar.collapsed; app.save(0); } } }]),
  ]);

  const actionItem = (a: Action): Item => ({
    key: `action:${a.id}`, title: a.name, subtitle: a.description || a.source || undefined,
    meta: a.arg ? `${a.keywords.split(/[\s,]+/)[0] || a.id} ‹${a.arg}›` : a.category,
    group: a.category === "Extensions" ? "Extensions" : "Commands", icon: a.icon, keywords: `${a.keywords} ${a.category} ${a.source}`,
    run: async () => {
      if (a.arg) {
        // Needs an argument: put the trigger word in the box so the user can type it.
        query = `${a.keywords.split(/[\s,]+/)[0] || a.id} `;
        input?.focus();
        throw "keep-open";
      }
      await app.attempt(() => api.actionsRun(a.id), `Ran “${a.name}”`);
    },
  });

  const all: Item[] = $derived.by(() => {
    const prompts: Item[] = exts.filter((e) => e.enabled && !e.error).flatMap((e) =>
      e.manifest.prompts.map((p) => ({ key: `prompt:${e.manifest.id}/${p.id}`, title: p.name, subtitle: e.manifest.name, group: "Extensions", icon: "Sparkles", keywords: "prompt ai", run: () => app.request("prompt", p.prompt), stay: true })),
    );
    return [
      ...apps.map((a) => ({ key: `app:${a.id}`, title: a.name, subtitle: a.generic || a.comment, group: "Applications", image: a.icon, icon: "AppWindow", keywords: `${a.keywords} ${a.generic}`, run: async () => { await app.attempt(() => api.appsLaunch(a.id)); } })),
      ...pages.map((p) => ({ key: `kcm:${p.id}`, title: p.name, subtitle: p.comment, meta: "System Settings", group: "Settings", image: p.icon, icon: "Settings2", keywords: p.keywords, run: async () => { await app.attempt(() => api.searchOpenSetting(p.id)); } })),
      ...actions.filter((a) => a.available).map(actionItem),
      ...commands,
      ...chats.map((c) => ({ key: `chat:${c.id}`, title: c.title, subtitle: `${providerName(c.provider)} · ${c.model}`, meta: when(c.updated_at), group: "Chats", icon: "MessageSquare", run: () => app.request("chat", c.id), stay: true })),
      ...prompts,
    ];
  });

  /** "aur firefox" → run the AUR action with "firefox"; "man tar" → man page, etc. */
  const argItems: Item[] = $derived.by(() => {
    const m = /^(\S+)\s+(.+)$/.exec(query.trim());
    if (!m) return [];
    const [, word, rest] = m;
    return actions
      .filter((a) => a.available && a.arg && [a.id, a.keywords.split(/[\s,]+/)[0]].some((w) => w && w.toLowerCase() === word.toLowerCase()))
      .map((a) => ({
        key: `action:${a.id}`, title: `${a.name}: ${rest}`, subtitle: a.description, meta: a.category, group: "Commands", icon: a.icon,
        run: async () => { await app.attempt(() => api.actionsRun(a.id, rest), `Ran “${a.name}”`); },
      }));
  });

  const fallbacks: Item[] = $derived.by(() => {
    const q = query.trim();
    if (!q) return [];
    const model = aiModel ? ` · ${aiModel}` : "";
    return [
      { key: "fallback:ai", title: `Ask AI: “${q}”`, subtitle: `${providerName(aiProvider)}${model}`, group: "Other options", icon: "Bot",
        run: () => (search ? openAi(q) : app.request("ask", q)), stay: true },
      { key: "fallback:web", title: `Search ${engineName} for “${q}”`, subtitle: "Opens in your browser", group: "Other options", icon: "Globe",
        run: async () => { await app.attempt(() => api.searchWeb(q)); } },
      { key: "fallback:cmd", title: `Run “${q}” as a command…`, subtitle: "Shows the command first. Nothing runs until you confirm.", group: "Other options", icon: "SquareTerminal",
        run: () => openCmd(q), stay: true },
    ];
  });

  const items: Item[] = $derived.by(() => {
    const q = query.trim();
    const out: Item[] = [];
    const value = calc(q);
    if (value !== null) {
      out.push({ key: "calc", title: `= ${value}`, subtitle: "Press Enter to copy", group: "Calculator", icon: "Sparkles", run: async () => {
        await app.attempt(() => api.clipCopyText(String(value)), "Copied " + value);
      } });
    }
    if (!q) {
      const byKey = new Map(all.map((i) => [i.key, i]));
      const recent = Object.entries(usage)
        .sort((a, b) => b[1].last_used - a[1].last_used)
        .map(([k]) => byKey.get(k))
        .filter((i): i is Item => !!i)
        .slice(0, 6)
        .map((i) => ({ ...i, group: "Recent" }));
      out.push(...recent);
      const seen = new Set(recent.map((i) => i.key));
      out.push(...all.filter((i) => i.key.startsWith("action:") && !seen.has(i.key) && actions.find((a) => `action:${a.id}` === i.key)?.favorite).slice(0, 6).map((i) => ({ ...i, group: "Favourites" })));
      out.push(...commands.filter((c) => c.key.startsWith("go:") && !seen.has(c.key)).slice(0, search ? 4 : 9));
      return out;
    }
    const scored: Scored[] = [...argItems.map((it) => ({ it, s: 3000 })), ...all.map((it) => ({ it, s: scoreItem(it, q) }))].filter((x) => x.s > 0);
    if (files.q === q) {
      for (const f of files.hits) {
        const it: Item = {
          key: `file:${f.path}`, title: f.name, subtitle: tilde(f.path), meta: f.is_dir ? "Folder" : when(f.modified),
          group: f.is_dir ? "Folders" : "Files", icon: f.is_dir ? "Folder" : "FileText",
          run: async () => { await app.attempt(() => api.openTarget(f.path)); },
          alt: { title: "Send with NEXUS Drop (Alt+Enter)", icon: "Share2", run: () => api.dropStage([f.path]) },
        };
        // Files rank a bit below apps and commands with the same name.
        const s = score(q, f.name);
        if (s > 0) scored.push({ it, s: s - 40 + boost(it.key) });
      }
    }
    scored.sort((a, b) => b.s - a.s);
    const seen = new Set<string>();
    const ranked = scored.filter((x) => (seen.has(x.it.key) ? false : (seen.add(x.it.key), true))).slice(0, 60);
    // Group by category, ordered by each category's best hit. The best hit overall goes first.
    const order: string[] = [];
    for (const x of ranked) if (!order.includes(x.it.group)) order.push(x.it.group);
    const top = ranked[0];
    const weak = !top || top.s < 300;
    if (weak) out.push(...fallbacks);
    if (top) out.push({ ...top.it, group: "Top hit" });
    for (const g of order) out.push(...ranked.filter((x) => x.it.group === g && x !== top).slice(0, 8).map((x) => x.it));
    if (!weak) out.push(...fallbacks);
    return out;
  });

  $effect(() => {
    void query;
    selected = 0;
  });

  async function choose(it: Item | undefined) {
    if (!it) return;
    api.searchRecord(it.key).catch(() => {});
    if (it.stay) {
      if (view === "list" && !it.key.startsWith("fallback:")) query = "";
      await it.run();
      if (!search && !it.key.startsWith("fallback:cmd") && !it.key.startsWith("fallback:ai")) onclose();
      return;
    }
    try {
      await it.run();
    } catch (e) {
      if (e === "keep-open") return;
      throw e;
    }
    done();
    app.finished();
  }

  async function chooseAlt(it: Item) {
    if (!it.alt) return;
    await app.attempt(async () => it.alt!.run());
    done();
    app.finished();
  }

  async function onKey(e: KeyboardEvent) {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      selected = Math.min(items.length - 1, selected + 1);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      selected = Math.max(0, selected - 1);
    } else if (e.key === "PageDown") {
      e.preventDefault();
      selected = Math.min(items.length - 1, selected + 8);
    } else if (e.key === "PageUp") {
      e.preventDefault();
      selected = Math.max(0, selected - 8);
    } else if (e.key === "Enter" && e.altKey && items[selected]?.alt) {
      e.preventDefault();
      chooseAlt(items[selected]);
    } else if (e.key === "Enter") {
      e.preventDefault();
      choose(items[selected]);
    } else if (e.key === "Tab" && items[selected]?.key.startsWith("action:")) {
      // Tab completes an argument command's trigger word.
      const a = actions.find((x) => `action:${x.id}` === items[selected].key);
      if (a?.arg) {
        e.preventDefault();
        query = `${a.keywords.split(/[\s,]+/)[0] || a.id} `;
      }
    } else if (e.key === "Escape") {
      e.preventDefault();
      if (query) query = "";
      else done();
    } else return;
    await tick();
    listEl?.querySelector(".selected")?.scrollIntoView({ block: "nearest" });
  }

  // ---------- Ask AI view ----------
  interface Turn { role: "user" | "assistant"; content: string; error?: boolean }
  let conv = $state<Conversation | null>(null);
  let turns = $state<Turn[]>([]);
  let streaming = $state(false);
  let followup = $state("");
  let picker = $state<"" | "provider" | "model">("");
  let modelList = $state<string[]>([]);
  let modelsLoading = $state(false);
  let aiScroll = $state<HTMLDivElement>();
  let followEl = $state<HTMLTextAreaElement>();

  const enabledProviders = $derived(providers.filter((p) => app.settings?.ai.providers[p.id]?.enabled !== false));

  async function ensureModel() {
    if (aiModel) return;
    const models = await api.aiModels(aiProvider);
    modelList = models;
    if (!models.length) throw new Error(`${providerName(aiProvider)} has no models. Pick one in NEXUS Settings → AI.`);
    aiModel = models[0];
  }

  async function openAi(q: string) {
    view = "ai";
    app.busy = true;
    turns = [];
    conv = null;
    await ask(q);
  }

  async function ask(text: string) {
    text = text.trim();
    if (!text || streaming) return;
    turns.push({ role: "user", content: text });
    turns.push({ role: "assistant", content: "" });
    const reply = turns[turns.length - 1];
    streaming = true;
    try {
      await ensureModel();
      if (!conv) conv = await api.chatCreate(aiProvider, aiModel);
      else if (conv.provider !== aiProvider || conv.model !== aiModel) {
        const [fresh] = await api.chatGet(conv.id); // keep the title it got after the first answer
        conv = { ...fresh, provider: aiProvider, model: aiModel };
        await api.chatUpdate(conv);
      }
      await api.chatSend(conv.id, text, (ev) => {
        if (ev.type === "delta") reply.content += ev.text;
        else if (ev.type === "error") { reply.content = ev.message; reply.error = true; }
        else if (ev.type === "done") streaming = false;
        if (ev.type !== "start") tick().then(() => aiScroll?.scrollTo({ top: aiScroll.scrollHeight }));
      });
    } catch (e) {
      reply.content = e instanceof Error ? e.message : String(e);
      reply.error = true;
    } finally {
      streaming = false;
      await tick();
      followEl?.focus();
    }
  }

  async function pickProvider(id: string) {
    aiProvider = id;
    aiModel = app.settings?.ai.providers[id]?.model ?? "";
    modelList = [];
    picker = "";
  }

  async function openModels() {
    picker = picker === "model" ? "" : "model";
    if (picker !== "model" || modelList.length) return;
    modelsLoading = true;
    try {
      modelList = await api.aiModels(aiProvider);
    } catch (e) {
      app.toast(e instanceof Error ? e.message : String(e), "error");
      picker = "";
    } finally {
      modelsLoading = false;
    }
  }

  function openInDashboard() {
    const id = conv?.id;
    back();
    app.request("chat", id ?? "new");
  }

  // ---------- Run command view ----------
  let cmdText = $state("");
  let cmdId = "";
  let cmdState = $state<"confirm" | "running" | "done">("confirm");
  let output = $state<{ text: string; stderr: boolean }[]>([]);
  let exit = $state<{ code: number | null; cancelled: boolean } | null>(null);
  let cmdError = $state("");
  let outEl = $state<HTMLPreElement>();
  let cmdEl = $state<HTMLTextAreaElement>();

  function openCmd(q: string) {
    cmdText = q;
    cmdState = "confirm";
    output = [];
    exit = null;
    cmdError = "";
    view = "cmd";
    app.busy = true;
    // Focus the command box (so Ctrl+Enter works), never the Run button: plain Enter must not run it.
    tick().then(() => cmdEl?.focus());
  }

  async function runCmd() {
    const command = cmdText.trim();
    if (!command || cmdState === "running") return;
    cmdId = crypto.randomUUID();
    output = [];
    exit = null;
    cmdError = "";
    cmdState = "running";
    try {
      await api.cmdRun(cmdId, command, (ev: CmdEvent) => {
        if (ev.type === "output") {
          output.push({ text: ev.text, stderr: ev.stderr });
          if (output.length > 5000) output.splice(0, output.length - 5000);
          tick().then(() => outEl?.scrollTo({ top: outEl.scrollHeight }));
        } else if (ev.type === "exit") {
          exit = { code: ev.code, cancelled: ev.cancelled };
          cmdState = "done";
        } else if (ev.type === "error") {
          cmdError = ev.message;
          cmdState = "done";
        }
      });
    } catch (e) {
      cmdError = e instanceof Error ? e.message : String(e);
    } finally {
      cmdState = "done";
    }
  }

  function cancelCmd() {
    if (cmdState === "running") api.cmdCancel(cmdId).catch(() => {});
  }

  async function copyOutput() {
    await app.attempt(() => api.clipCopyText(output.map((l) => l.text).join("\n")), "Output copied");
  }

  async function back() {
    if (view === "cmd") cancelCmd();
    if (view === "ai" && streaming && conv) api.chatStop(conv.id).catch(() => {});
    view = "list";
    picker = "";
    app.busy = false;
    await tick();
    input?.focus();
  }

  function onViewKey(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      if (picker) picker = "";
      else if (view === "cmd" && cmdState === "running") cancelCmd();
      else back();
    } else if (view === "cmd" && e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      runCmd();
    }
  }

  onMount(() => {
    load();
    input?.focus();
  });
  onDestroy(() => {
    cancelCmd();
    app.busy = false;
  });
</script>

{#snippet listView()}
  <div class="search">
    <Icon name="Search" />
    <input bind:this={input} type="text" bind:value={query} onkeydown={onKey}
      placeholder={search ? "Search apps, files, settings and commands" : "Search apps, files, actions, chats, settings… or type a sum"} aria-label="Search" />
    {#if overlay || search}<span class="muted small">Esc</span>{/if}
  </div>
  <div class="results" bind:this={listEl} role="listbox">
    {#each items as it, i (it.group + it.key)}
      {#if i === 0 || items[i - 1].group !== it.group}
        <div class="group">{it.group}</div>
      {/if}
      <div
        class="list-item"
        class:selected={i === selected}
        role="option"
        tabindex="-1"
        aria-selected={i === selected}
        onclick={() => choose(it)}
        onkeydown={() => {}}
        onmousemove={() => (selected = i)}
      >
        {#if it.image}
          <img src={convertFileSrc(it.image)} alt="" width="22" height="22" />
        {:else}
          <Icon name={it.icon ?? "Zap"} size={20} />
        {/if}
        <span class="text">
          <span class="ellipsis title">{it.title}</span>
          {#if it.subtitle}<span class="muted small ellipsis">{it.subtitle}</span>{/if}
        </span>
        {#if it.meta}<span class="muted small meta">{it.meta}</span>{/if}
        {#if it.alt && i === selected}
          <button class="alt-btn" title={it.alt.title} aria-label={it.alt.title} onclick={(e) => { e.stopPropagation(); chooseAlt(it); }}><Icon name={it.alt.icon} size={14} /></button>
        {/if}
        {#if i === selected}<Icon name="CornerDownLeft" size={14} class="enter" />{/if}
      </div>
    {:else}
      <div class="empty">Type to search apps, files, settings and commands.</div>
    {/each}
  </div>
{/snippet}

{#snippet aiView()}
  <div class="bar">
    <button class="icon-btn" onclick={back} title="Back (Esc)"><Icon name="ArrowLeft" /></button>
    <strong class="grow">Ask AI</strong>
    <div class="pick">
      <button class="chip" onclick={() => (picker = picker === "provider" ? "" : "provider")} title="Provider">
        <Icon name="Bot" size={14} /> {providerName(aiProvider)} <Icon name="ChevronDown" size={12} />
      </button>
      {#if picker === "provider"}
        <div class="menu">
          {#each enabledProviders as p (p.id)}
            <button class="list-item" class:selected={p.id === aiProvider} onclick={() => pickProvider(p.id)}>{p.name}</button>
          {/each}
        </div>
      {/if}
    </div>
    <div class="pick">
      <button class="chip" onclick={openModels} title="Model">
        {aiModel || "Pick a model"} <Icon name="ChevronDown" size={12} />
      </button>
      {#if picker === "model"}
        <div class="menu">
          {#if modelsLoading}<div class="muted small pad">Loading models…</div>{/if}
          {#each modelList as m (m)}
            <button class="list-item" class:selected={m === aiModel} onclick={() => { aiModel = m; picker = ""; }}>{m}</button>
          {/each}
        </div>
      {/if}
    </div>
    <button class="btn small" onclick={openInDashboard} title="Continue this conversation in the Dashboard">
      <Icon name="ExternalLink" size={14} /> Open in Dashboard
    </button>
  </div>
  <div class="ai" bind:this={aiScroll}>
    {#each turns as t, i (i)}
      {#if t.role === "user"}
        <div class="q">{t.content}</div>
      {:else if t.error}
        <div class="err"><Icon name="CircleAlert" size={16} /> {t.content}</div>
      {:else if t.content}
        <div class="md">{@html renderMarkdown(t.content)}</div>
      {:else}
        <div class="muted small">Thinking…</div>
      {/if}
    {/each}
  </div>
  <div class="follow">
    <textarea bind:this={followEl} bind:value={followup} rows="1" placeholder={streaming ? "Answering…" : "Ask a follow-up (Enter to send)"}
      onkeydown={(e) => {
        if (e.key === "Enter" && !e.shiftKey) {
          e.preventDefault();
          const t = followup;
          followup = "";
          ask(t);
        }
      }}></textarea>
    {#if streaming}
      <button class="btn small" onclick={() => conv && api.chatStop(conv.id)}><Icon name="Square" size={14} /> Stop</button>
    {/if}
  </div>
{/snippet}

{#snippet cmdView()}
  <div class="bar">
    <button class="icon-btn" onclick={back} title="Back (Esc)"><Icon name="ArrowLeft" /></button>
    <strong class="grow">Run command</strong>
    {#if cmdState === "running"}<span class="muted small">Running…</span>{/if}
  </div>
  <div class="cmd">
    {#if cmdState === "confirm"}
      <p class="small">This runs in a shell as you, in your home folder. Check it before you run it.</p>
    {/if}
    <textarea class="mono" bind:this={cmdEl} bind:value={cmdText} rows="2" readonly={cmdState === "running"} aria-label="Command" spellcheck="false"></textarea>
    <div class="row">
      {#if cmdState === "running"}
        <button class="btn danger" onclick={cancelCmd}><Icon name="X" size={14} /> Cancel</button>
      {:else}
        <button class="btn primary" onclick={runCmd} disabled={!cmdText.trim()}>
          <Icon name="Play" size={14} /> {cmdState === "confirm" ? "Run" : "Run again"}
        </button>
        <span class="muted small">or {MOD}+Enter</span>
      {/if}
      <span class="grow"></span>
      {#if exit}
        <span class="small" class:bad={exit.cancelled || exit.code !== 0}>
          {exit.cancelled ? "Cancelled" : exit.code === 0 ? "Finished" : exit.code === null ? "Stopped by a signal" : `Exited with code ${exit.code}`}
        </span>
      {/if}
      {#if output.length && cmdState !== "running"}
        <button class="btn small" onclick={copyOutput}><Icon name="Copy" size={14} /> Copy output</button>
      {/if}
    </div>
    {#if cmdError}<div class="err"><Icon name="CircleAlert" size={16} /> {cmdError}</div>{/if}
    {#if cmdState !== "confirm"}
      <pre class="out" bind:this={outEl}>{#each output as l, i (i)}<span class:stderr={l.stderr}>{l.text}
</span>{/each}{#if cmdState === "done" && !output.length && !cmdError}<span class="muted">(no output)</span>{/if}</pre>
    {/if}
  </div>
{/snippet}

{#snippet body()}
  <div class="palette" class:inline={!overlay && !search} class:spot={search}
    role="dialog" tabindex="-1" aria-label="Nexus Search" onkeydown={view === "list" ? undefined : onViewKey}>
    {#if view === "list"}
      {@render listView()}
    {:else if view === "ai"}
      {@render aiView()}
    {:else}
      {@render cmdView()}
    {/if}
  </div>
{/snippet}

{#if overlay}
  <div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && done()}>
    {@render body()}
  </div>
{:else}
  {@render body()}
{/if}

<style>
  .backdrop { position: fixed; inset: 0; background: rgba(0, 0, 0, 0.3); display: flex; justify-content: center; align-items: flex-start; padding-top: 12vh; z-index: 50; }
  .palette { width: min(680px, 92vw); height: min(480px, 76vh); display: flex; flex-direction: column; background: var(--surface); border: 1px solid var(--border); border-radius: 10px; box-shadow: 0 12px 40px rgba(0, 0, 0, 0.3); overflow: hidden; outline: none; }
  .palette.spot { width: 100%; height: 100vh; border-radius: 12px; box-shadow: none; }
  .palette.spot .search input { font-size: 1.25em; height: 46px; }
  .palette.inline { width: 100%; max-width: 760px; height: 100%; box-shadow: var(--shadow); margin: 0 auto; }
  .search { display: flex; align-items: center; gap: 10px; padding: 8px 14px; border-bottom: 1px solid var(--border); }
  .search input { flex: 1; border: none; height: 38px; font-size: 1.05em; background: transparent; box-shadow: none; padding: 0; outline: none; }
  .results { overflow-y: auto; padding: 6px; flex: 1; }
  .group { font-size: 0.75em; color: var(--muted); padding: 8px 10px 3px; text-transform: uppercase; letter-spacing: 0.05em; }
  .text { display: flex; flex-direction: column; min-width: 0; flex: 1; line-height: 1.25; }
  .title { font-weight: 500; }
  .meta { white-space: nowrap; flex-shrink: 0; }
  .alt-btn { width: 24px; height: 24px; padding: 0; flex-shrink: 0; }
  .list-item :global(.enter) { opacity: 0.6; flex-shrink: 0; }
  img { object-fit: contain; flex-shrink: 0; }
  .bar { display: flex; align-items: center; gap: 8px; padding: 8px 10px; border-bottom: 1px solid var(--border); }
  .pick { position: relative; }
  .chip { display: inline-flex; align-items: center; gap: 4px; padding: 3px 8px; border-radius: 999px; border: 1px solid var(--border); background: var(--bg); font-size: 0.85em; max-width: 180px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .menu { position: absolute; right: 0; top: calc(100% + 4px); z-index: 5; min-width: 200px; max-height: 260px; overflow-y: auto; background: var(--surface); border: 1px solid var(--border); border-radius: 8px; box-shadow: 0 8px 24px rgba(0, 0, 0, 0.25); padding: 4px; }
  .menu .list-item { width: 100%; text-align: left; justify-content: flex-start; }
  .pad { padding: 6px 10px; }
  .ai { flex: 1; overflow-y: auto; padding: 10px 16px; display: flex; flex-direction: column; gap: 10px; }
  .q { align-self: flex-end; background: var(--accent-soft, var(--bg)); border: 1px solid var(--border); padding: 6px 10px; border-radius: 10px; max-width: 85%; white-space: pre-wrap; }
  .md { line-height: 1.5; }
  .md :global(pre) { overflow-x: auto; }
  .err { display: flex; gap: 6px; align-items: flex-start; color: var(--danger, #d33); font-size: 0.92em; }
  .follow { display: flex; gap: 8px; align-items: center; padding: 8px 10px; border-top: 1px solid var(--border); }
  .follow textarea { flex: 1; resize: none; min-height: 34px; }
  .cmd { flex: 1; display: flex; flex-direction: column; gap: 8px; padding: 10px 14px; min-height: 0; }
  .cmd p { margin: 0; }
  .mono { font-family: ui-monospace, "JetBrains Mono", "Hack", monospace; }
  .cmd textarea { resize: none; }
  .row { display: flex; align-items: center; gap: 8px; }
  .bad { color: var(--danger, #d33); }
  .out { flex: 1; min-height: 60px; overflow: auto; margin: 0; padding: 8px 10px; background: var(--bg); border: 1px solid var(--border); border-radius: 6px; font-family: ui-monospace, "JetBrains Mono", "Hack", monospace; font-size: 0.85em; white-space: pre-wrap; word-break: break-word; }
  .stderr { color: var(--danger, #d33); }
</style>
