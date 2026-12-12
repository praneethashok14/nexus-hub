<script lang="ts">
  import { onMount, tick } from "svelte";
  import { save as saveDialog } from "@tauri-apps/plugin-dialog";
  import { app } from "../lib/state.svelte";
  import { api, errText, parseToolActivity, applyToolEvent, type Conversation, type Message, type ProviderInfo, type Extension, type ToolInfo, type ToolActivity } from "../lib/api";
  import { renderMarkdown } from "../lib/markdown";
  import { ago } from "../lib/format";
  import { confirmAsk } from "../lib/dialogs";
  import Icon from "../components/Icon.svelte";
  import ToolCalls from "../components/ToolActivity.svelte";

  let { active }: { active: boolean } = $props();

  let providers = $state<ProviderInfo[]>([]);
  let convs = $state<Conversation[]>([]);
  let search = $state("");
  let current = $state<Conversation | null>(null);
  let messages = $state<Message[]>([]);
  let draft = $state("");
  let streaming = $state(false);
  let streamText = $state("");
  let models = $state<Record<string, string[]>>({});
  let modelsLoading = $state(false);
  let modelsError = $state("");
  let showSystem = $state(false);
  let editingTitle = $state(false);
  let prompts = $state<{ name: string; prompt: string; ext: string }[]>([]);
  let toolInfo = $state<ToolInfo[]>([]);
  let showTools = $state(false);
  let liveTools = $state<ToolActivity[]>([]);
  let notice = $state("");
  // Tools for a chat that doesn't exist yet (null: the defaults from Settings).
  let pendingTools = $state<string[] | null>(null);
  let scroller: HTMLDivElement;
  let composer: HTMLTextAreaElement;

  // Settings for a chat that doesn't exist yet.
  let pending = $state({ provider: "", model: "", system_prompt: "" });

  const enabledProviders = $derived(providers.filter((p) => app.settings?.ai.providers[p.id]?.enabled));
  const providerId = $derived(current?.provider ?? pending.provider);
  const model = $derived(current?.model ?? pending.model);
  const systemPrompt = $derived(current?.system_prompt ?? pending.system_prompt);
  const chatTools = $derived((current ? current.tools : pendingTools) ?? app.settings?.ai.tools.enabled ?? []);
  const customTools = $derived((current ? current.tools : pendingTools) != null);

  async function setTools(list: string[] | null) {
    if (current) {
      current.tools = list;
      await app.attempt(() => api.chatSetTools(current!.id, list));
    } else pendingTools = list;
  }

  function toggleTool(id: string, on: boolean) {
    const next = on ? [...new Set([...chatTools, id])] : chatTools.filter((t) => t !== id);
    setTools(toolInfo.map((t) => t.id).filter((t) => next.includes(t)));
  }

  const providerName = (id: string) => providers.find((p) => p.id === id)?.name ?? id;

  async function refreshList() {
    convs = await api.chatList(search, 300).catch(() => []);
  }

  function newChat() {
    const s = app.settings!;
    const pid = s.ai.providers[s.ai.default_provider]?.enabled ? s.ai.default_provider : (enabledProviders[0]?.id ?? s.ai.default_provider);
    current = null;
    messages = [];
    streamText = "";
    pending = { provider: pid, model: s.ai.providers[pid]?.model ?? "", system_prompt: "" };
    pendingTools = null;
    liveTools = [];
    notice = "";
    showSystem = false;
    loadModels(pid);
    tick().then(() => composer?.focus());
  }

  async function open(id: string) {
    const r = await app.attempt(() => api.chatGet(id));
    if (!r) return;
    [current, messages] = r;
    streamText = "";
    showSystem = !!current.system_prompt;
    loadModels(current.provider);
    await scrollDown();
  }

  async function loadModels(pid: string, force = false) {
    if (!pid || (!force && models[pid])) return;
    modelsLoading = true;
    modelsError = "";
    try {
      models[pid] = await api.aiModels(pid);
      // No model chosen yet: take the provider's default, else the first one listed.
      if (providerId === pid && !model && models[pid].length) {
        await setModel(app.settings?.ai.providers[pid]?.model || models[pid][0]);
      }
    } catch (e) {
      modelsError = errText(e);
      models[pid] = [];
    } finally {
      modelsLoading = false;
    }
  }

  async function setProvider(pid: string) {
    const m = app.settings?.ai.providers[pid]?.model ?? "";
    if (current) {
      current.provider = pid;
      current.model = m;
      await api.chatUpdate($state.snapshot(current));
    } else {
      pending.provider = pid;
      pending.model = m;
    }
    loadModels(pid);
  }

  async function setModel(m: string) {
    if (current) {
      current.model = m;
      await api.chatUpdate($state.snapshot(current));
    } else pending.model = m;
  }

  async function setSystem(text: string) {
    if (current) {
      current.system_prompt = text;
      await api.chatUpdate($state.snapshot(current));
    } else pending.system_prompt = text;
  }

  async function scrollDown() {
    await tick();
    if (scroller) scroller.scrollTop = scroller.scrollHeight;
  }

  async function send(text: string) {
    if (streaming) return;
    if (!providerId) {
      app.toast("Turn on an AI provider in Settings first.", "error");
      return;
    }
    if (!current) {
      const c = await app.attempt(() => api.chatCreate(pending.provider, pending.model, pending.system_prompt));
      if (!c) return;
      if (pendingTools !== null) {
        await api.chatSetTools(c.id, pendingTools).catch(() => {});
        c.tools = pendingTools;
      }
      current = c;
    }
    const id = current.id;
    if (text.trim()) {
      messages.push({ id: -Date.now(), role: "user", content: text.trim(), provider: "", model: "", error: false, created_at: Date.now() / 1000, tools: "" });
    }
    draft = "";
    streaming = true;
    streamText = "";
    liveTools = [];
    notice = "";
    await scrollDown();
    try {
      await api.chatSend(id, text, (ev) => {
        if (current?.id !== id) return;
        if (applyToolEvent(liveTools, ev)) {
          scrollDown();
          return;
        }
        if (ev.type === "notice") notice = ev.text;
        if (ev.type === "delta") {
          streamText += ev.text;
          const nearBottom = scroller && scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 120;
          if (nearBottom) scrollDown();
        }
      });
    } catch (e) {
      app.toast(errText(e), "error");
    } finally {
      streaming = false;
      if (current?.id === id) {
        const r = await api.chatGet(id).catch(() => null);
        if (r) [current, messages] = r;
        streamText = "";
        liveTools = [];
        scrollDown();
      }
      refreshList();
    }
  }

  function stop() {
    if (current) api.chatStop(current.id);
  }

  async function regenerate() {
    if (!current || streaming) return;
    // Remove the last reply (and any error) and answer the last question again.
    let i = messages.length - 1;
    while (i >= 0 && messages[i].role === "assistant") i--;
    const firstReply = messages[i + 1];
    if (firstReply) await api.chatTruncate(current.id, firstReply.id);
    messages = messages.slice(0, i + 1);
    send("");
  }

  async function editLast(m: Message) {
    if (!current || streaming) return;
    await api.chatTruncate(current.id, m.id);
    messages = messages.filter((x) => x.id < m.id);
    draft = m.content;
    composer?.focus();
  }

  async function rename(title: string) {
    editingTitle = false;
    if (!current || !title.trim()) return;
    current.title = title.trim();
    await api.chatUpdate($state.snapshot(current));
    refreshList();
  }

  async function remove(c: Conversation) {
    if (!(await confirmAsk(`Delete “${c.title}”?`))) return;
    await app.attempt(() => api.chatDelete(c.id));
    if (current?.id === c.id) newChat();
    refreshList();
  }

  async function exportChat() {
    if (!current) return;
    const path = await saveDialog({ defaultPath: `${current.title.replace(/[\/\\:*?"<>|]/g, "_")}.md`, filters: [{ name: "Markdown", extensions: ["md"] }] });
    if (path) await app.attempt(() => api.chatExport(current!.id, path), "Chat exported");
  }

  async function copy(text: string) {
    await app.attempt(() => api.clipCopyText(text), "Copied");
  }

  function onComposerKey(e: KeyboardEvent) {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      if (draft.trim()) send(draft);
    }
  }

  async function loadPrompts() {
    const exts: Extension[] = await api.extList().catch(() => []);
    prompts = exts.filter((e) => e.enabled && !e.error).flatMap((e) => e.manifest.prompts.map((p) => ({ name: p.name, prompt: p.prompt, ext: e.manifest.name })));
  }

  // Requests from other sections (palette, home).
  $effect(() => {
    const id = app.openChatId;
    if (!id || !app.settings) return;
    app.openChatId = null;
    if (id === "new") newChat();
    else open(id);
  });
  $effect(() => {
    const text = app.chatPrefill;
    if (text == null || !app.settings) return;
    app.chatPrefill = null;
    const pick = app.chatModel;
    app.chatModel = null;
    if (pick && !current) {
      // A provider that's unknown or turned off falls back to the default one.
      if (pick.provider && app.settings.ai.providers[pick.provider]?.enabled) {
        pending.provider = pick.provider;
        pending.model = app.settings.ai.providers[pick.provider]?.model ?? "";
        loadModels(pick.provider);
      }
      if (pick.model) pending.model = pick.model;
    }
    tick().then(() => {
      if (text.endsWith("\n\n")) {
        draft = text;
        composer?.focus();
      } else send(text);
    });
  });
  $effect(() => {
    if (active) {
      refreshList();
      loadPrompts();
    }
  });

  onMount(async () => {
    providers = await api.aiProviders();
    toolInfo = await api.aiToolsList().catch(() => []);
    if (!current && !app.openChatId) newChat();
  });
</script>

<div class="chat">
  <aside class="convs">
    <div class="row" style="padding: 10px">
      <input type="search" class="grow" placeholder="Search chats" bind:value={search} oninput={refreshList} />
      <button class="primary icon" title="New chat" onclick={newChat}><Icon name="Plus" /></button>
    </div>
    <div class="list conv-list">
      {#each convs as c (c.id)}
        <div class="list-item" class:selected={current?.id === c.id} role="button" tabindex="0" onclick={() => open(c.id)} onkeydown={(e) => e.key === "Enter" && open(c.id)}>
          <div class="grow">
            <div class="ellipsis">{c.title}</div>
            <div class="muted small ellipsis">{providerName(c.provider)} · {ago(c.updated_at)}</div>
          </div>
          <button class="ghost icon del" title="Delete chat" onclick={(e) => { e.stopPropagation(); remove(c); }}><Icon name="Trash2" size={15} /></button>
        </div>
      {:else}
        <div class="empty small">{search ? "No chats match." : "No chats yet."}</div>
      {/each}
    </div>
  </aside>

  <section class="main">
    <div class="page-head">
      {#if editingTitle && current}
        <!-- svelte-ignore a11y_autofocus -->
        <input type="text" class="grow" value={current.title} autofocus onblur={(e) => rename(e.currentTarget.value)} onkeydown={(e) => { if (e.key === "Enter") rename(e.currentTarget.value); if (e.key === "Escape") editingTitle = false; }} />
      {:else}
        <h1 class="ellipsis grow" ondblclick={() => current && (editingTitle = true)} title={current ? "Double-click to rename" : ""}>{current?.title ?? "New chat"}</h1>
      {/if}
      <select value={providerId} onchange={(e) => setProvider(e.currentTarget.value)} aria-label="Provider">
        {#each providers.filter((p) => app.settings?.ai.providers[p.id]?.enabled || p.id === providerId) as p (p.id)}
          <option value={p.id}>{p.name}</option>
        {/each}
      </select>
      <input type="text" list="models-list" class="model" value={model} placeholder={modelsLoading ? "Loading models…" : "Model"} onchange={(e) => setModel(e.currentTarget.value.trim())} aria-label="Model" title={modelsError || "Pick or type a model"} />
      <datalist id="models-list">
        {#each models[providerId] ?? [] as m}<option value={m}></option>{/each}
      </datalist>
      <button class="ghost icon" title="Reload models" onclick={() => loadModels(providerId, true)}><Icon name="RefreshCw" size={16} /></button>
      <button class="ghost tools-btn" class:active={showTools} title="Tools this chat may use" onclick={() => (showTools = !showTools)}><Icon name="Wrench" size={16} /> {chatTools.length}</button>
      <button class="ghost icon" class:active={showSystem} title="System prompt" onclick={() => (showSystem = !showSystem)}><Icon name="Settings2" size={16} /></button>
      {#if current}
        <button class="ghost icon" title="Rename" onclick={() => (editingTitle = true)}><Icon name="Pencil" size={16} /></button>
        <button class="ghost icon" title="Export to Markdown" onclick={exportChat}><Icon name="FileDown" size={16} /></button>
      {/if}
    </div>
    {#if modelsError && !(models[providerId]?.length)}
      <div class="notice small">{modelsError}</div>
    {/if}
    {#if showTools}
      <div class="system tool-pick">
        <div class="row small muted">
          <span class="grow">Tools the AI may use in this chat. {customTools ? "Chosen for this chat." : "Using your defaults from Settings."}</span>
          {#if customTools}<button class="ghost small" onclick={() => setTools(null)}>Use defaults</button>{/if}
        </div>
        <div class="tool-grid">
          {#each toolInfo as t (t.id)}
            <label class="tool-opt" title={t.description + (t.private ? " · Sends this computer's data to the AI provider" : "")}>
              <input type="checkbox" checked={chatTools.includes(t.id)} onchange={(e) => toggleTool(t.id, e.currentTarget.checked)} />
              <span>{t.name}{#if t.asks_first}&nbsp;<span class="muted">(asks first)</span>{/if}</span>
            </label>
          {/each}
        </div>
      </div>
    {/if}
    {#if showSystem}
      <div class="system">
        <textarea rows="2" placeholder="System prompt: how the assistant should behave in this chat (optional)" value={systemPrompt} onchange={(e) => setSystem(e.currentTarget.value)}></textarea>
      </div>
    {/if}

    <div class="messages" bind:this={scroller}>
      {#if !messages.length && !streaming}
        <div class="empty">
          <div class="big">Ask anything</div>
          {#if enabledProviders.length}
            Using {providerName(providerId)}{model ? ` · ${model}` : ""}. Enter sends, Shift+Enter adds a line.
          {:else}
            No AI provider is turned on yet. <button class="ghost" onclick={() => app.go("settings")}>Open Settings</button>
          {/if}
        </div>
      {/if}
      {#each messages as m, i (m.id)}
        <div class="msg {m.role}" class:error={m.error}>
          <div class="who small muted">
            {#if m.role === "user"}You{:else}{providerName(m.provider)}{m.model ? ` · ${m.model}` : ""}{/if}
          </div>
          {#if m.error}
            <div class="bubble selectable"><Icon name="CircleAlert" size={16} /> {m.content}</div>
          {:else if m.role === "assistant"}
            <div class="bubble md"><ToolCalls items={parseToolActivity(m.tools)} />{@html renderMarkdown(m.content)}</div>
          {:else}
            <div class="bubble selectable plain">{m.content}</div>
          {/if}
          <div class="tools">
            {#if !m.error}<button class="ghost small" onclick={() => copy(m.content)}><Icon name="Copy" size={14} /> Copy</button>{/if}
            {#if m.role === "user" && i === messages.findLastIndex((x) => x.role === "user") && !streaming}
              <button class="ghost small" onclick={() => editLast(m)}><Icon name="Pencil" size={14} /> Edit</button>
            {/if}
            {#if m.role === "assistant" && i === messages.length - 1 && !streaming}
              <button class="ghost small" onclick={regenerate}><Icon name="RefreshCw" size={14} /> {m.error ? "Retry" : "Regenerate"}</button>
            {/if}
          </div>
        </div>
      {/each}
      {#if streaming}
        <div class="msg assistant">
          <div class="who small muted">{providerName(providerId)}{model ? ` · ${model}` : ""}</div>
          {#if notice}<div class="small muted">{notice}</div>{/if}
          <div class="bubble md">
            <ToolCalls items={liveTools} />
            {#if streamText}{@html renderMarkdown(streamText)}{:else}{#if !liveTools.length}<span class="muted">Thinking…</span>{/if}{/if}
          </div>
        </div>
      {/if}
    </div>

    <div class="composer">
      {#if prompts.length}
        <select class="templates" aria-label="Prompt templates" onchange={(e) => { const p = prompts[Number(e.currentTarget.value)]; if (p) { draft = p.prompt + draft; composer.focus(); } e.currentTarget.value = ""; }}>
          <option value="">Templates…</option>
          {#each prompts as p, i}<option value={i}>{p.name}</option>{/each}
        </select>
      {/if}
      <textarea bind:this={composer} bind:value={draft} onkeydown={onComposerKey} rows="3" placeholder="Message…" disabled={!enabledProviders.length}></textarea>
      {#if streaming}
        <button onclick={stop} title="Stop"><Icon name="Square" size={16} /> Stop</button>
      {:else}
        <button class="primary" onclick={() => send(draft)} disabled={!draft.trim() || !enabledProviders.length} title="Send (Enter)"><Icon name="Send" size={16} /> Send</button>
      {/if}
    </div>
  </section>
</div>

<style>
  .chat { display: grid; grid-template-columns: 260px 1fr; height: 100%; }
  .convs { border-right: 1px solid var(--border); background: var(--surface); display: flex; flex-direction: column; min-height: 0; }
  .conv-list { overflow-y: auto; padding: 0 6px 8px; flex: 1; }
  .conv-list .del { visibility: hidden; width: 26px; height: 26px; }
  .conv-list .list-item:hover .del { visibility: visible; }
  .main { display: flex; flex-direction: column; min-width: 0; min-height: 0; }
  .model { width: 190px; }
  .main h1 { min-width: 140px; }
  .notice { padding: 6px 20px; background: color-mix(in srgb, var(--warn) 14%, transparent); border-bottom: 1px solid var(--border); }
  .system { padding: 8px 20px; border-bottom: 1px solid var(--border); background: var(--surface); }
  .system textarea { width: 100%; }
  .tools-btn { gap: 4px; padding: 0 8px; }
  .tool-pick { display: flex; flex-direction: column; gap: 6px; }
  .tool-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(190px, 1fr)); gap: 4px 12px; }
  .tool-opt { display: flex; gap: 6px; align-items: center; cursor: pointer; }
  .messages { flex: 1; overflow-y: auto; padding: 16px 20px; display: flex; flex-direction: column; gap: 14px; }
  .msg { max-width: 860px; width: 100%; margin: 0 auto; display: flex; flex-direction: column; gap: 4px; }
  .msg.user .bubble { background: color-mix(in srgb, var(--accent) 12%, var(--surface)); }
  .bubble { background: var(--surface); border: 1px solid var(--border); border-radius: 8px; padding: 10px 14px; line-height: 1.55; overflow-wrap: anywhere; }
  .bubble.plain { white-space: pre-wrap; }
  .msg.error .bubble { border-color: var(--danger); color: var(--danger); display: flex; gap: 8px; align-items: flex-start; }
  .tools { display: flex; gap: 4px; opacity: 0; transition: opacity 0.15s; }
  .msg:hover .tools { opacity: 1; }
  .tools button { height: 24px; padding: 0 8px; font-size: 0.85em; }
  .composer { display: flex; gap: 8px; align-items: flex-end; padding: 12px 20px; border-top: 1px solid var(--border); background: var(--surface); }
  .composer textarea { flex: 1; resize: none; max-height: 240px; }
  .templates { width: 120px; }
  .md :global(pre) { background: var(--surface-2); border: 1px solid var(--border); border-radius: 6px; padding: 10px; overflow-x: auto; font-family: var(--mono); font-size: 0.9em; }
  .md :global(code) { font-family: var(--mono); font-size: 0.92em; background: var(--surface-2); padding: 1px 4px; border-radius: 4px; }
  .md :global(pre code) { background: none; padding: 0; }
  .md :global(p) { margin: 0 0 8px; }
  .md :global(p:last-child) { margin-bottom: 0; }
  .md :global(table) { margin: 8px 0; }
  .md :global(blockquote) { border-left: 3px solid var(--border); margin: 0; padding-left: 10px; color: var(--muted); }
</style>
