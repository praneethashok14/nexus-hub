<script lang="ts">
  // Quick AI from the Notch. It's a normal NEXUS chat (same providers, keys,
  // default model and tools), so "Open in Dashboard" continues it there.
  import { api, errText, applyToolEvent, type ChatEvent, type ToolActivity, type ProviderInfo } from "../lib/api";
  import { app } from "../lib/state.svelte";
  import { renderMarkdown } from "../lib/markdown";
  import Icon from "../components/Icon.svelte";
  import ToolCalls from "../components/ToolActivity.svelte";
  import { notch } from "./store.svelte";

  let q = $state("");
  let answer = $state("");
  let asked = $state("");
  let error = $state("");
  let busy = $state(false);
  let chatId = $state<string | null>(null);
  let tools = $state<ToolActivity[]>([]);
  let notice = $state("");
  let copied = $state(false);
  let input: HTMLInputElement | undefined = $state();

  let providers = $state<ProviderInfo[]>([]);
  let picker = $state<"" | "provider" | "model">("");
  let models = $state<Record<string, string[]>>({});
  let modelsError = $state("");
  let modelsLoading = $state(false);
  let typedModel = $state("");

  const enabled = $derived(providers.filter((p) => app.settings?.ai.providers[p.id]?.enabled));
  // The pick from this panel if that provider is still on, else the default from Settings.
  const pid = $derived(notch.aiProvider && app.settings!.ai.providers[notch.aiProvider]?.enabled ? notch.aiProvider : app.settings!.ai.default_provider);
  const model = $derived((notch.aiProvider === pid && notch.aiModel) || app.settings!.ai.providers[pid]?.model || "");
  const pname = $derived(providers.find((p) => p.id === pid)?.name ?? pid);

  $effect(() => {
    api.aiProviders().then((p) => (providers = p)).catch(() => {});
  });

  function togglePicker(which: "provider" | "model") {
    picker = picker === which ? "" : which;
    if (picker === "model") loadModels(pid);
  }

  async function loadModels(id: string, force = false) {
    if (!force && models[id]) return;
    modelsLoading = true;
    modelsError = "";
    try {
      models[id] = await api.aiModels(id);
    } catch (e) {
      modelsError = errText(e);
      models[id] = [];
    } finally {
      modelsLoading = false;
    }
  }

  function pickProvider(id: string) {
    notch.aiProvider = id;
    notch.aiModel = "";
    picker = "model";
    loadModels(id);
  }

  function pickModel(m: string) {
    m = m.trim();
    if (!m) return;
    notch.aiProvider = pid;
    notch.aiModel = m;
    typedModel = "";
    picker = "";
  }

  $effect(() => {
    notch.hold("ai", busy || q.length > 0);
  });

  async function send() {
    const text = q.trim();
    if (!text || busy) return;
    error = "";
    answer = "";
    tools = [];
    notice = "";
    asked = text;
    q = "";
    busy = true;
    try {
      if (!model) throw new Error(`Pick a model for ${pname} first.`);
      if (!chatId) {
        const c = await api.chatCreate(pid, model);
        chatId = c.id;
      } else {
        // Switched provider or model mid-conversation: the chat continues with the new one.
        const [c] = await api.chatGet(chatId);
        if (c.provider !== pid || c.model !== model) await api.chatUpdate({ ...c, provider: pid, model });
      }
      await api.chatSend(chatId, text, (e: ChatEvent) => {
        if (applyToolEvent(tools, e)) return;
        if (e.type === "delta") answer += e.text;
        else if (e.type === "error") error = e.message;
        else if (e.type === "notice") notice = e.text;
      });
    } catch (e) {
      error = errText(e);
    } finally {
      busy = false;
    }
  }

  function stop() {
    if (chatId) api.chatStop(chatId);
  }

  function reset() {
    chatId = null;
    answer = "";
    asked = "";
    error = "";
    tools = [];
    input?.focus();
  }

  async function copy() {
    await api.clipCopyText(answer).catch(() => {});
    copied = true;
    setTimeout(() => (copied = false), 1200);
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      send();
    } else if (e.key === "Escape" && q) {
      e.stopPropagation();
      q = "";
    }
  }
</script>

<div class="ask">
  <Icon name="Sparkles" size={16} />
  <input bind:this={input} type="text" bind:value={q} onkeydown={onKey} placeholder={chatId ? "Ask a follow-up…" : "Ask AI anything…"}
    aria-label="Ask AI" onfocus={() => api.notchKeyboard("grab")} />
  {#if busy}
    <button class="n-btn small" onclick={stop}><Icon name="Square" size={13} /> Stop</button>
  {:else}
    <button class="n-btn small accent" disabled={!q.trim()} onclick={send} aria-label="Send"><Icon name="Send" size={14} /></button>
  {/if}
</div>
<div class="who">
  <button class="chip" class:on={picker === "provider"} onclick={() => togglePicker("provider")} aria-expanded={picker === "provider"} title="AI provider">
    <Icon name="Bot" size={12} /> {pname} <Icon name="ChevronDown" size={11} />
  </button>
  <button class="chip" class:on={picker === "model"} onclick={() => togglePicker("model")} aria-expanded={picker === "model"} title="Model">
    <span class="ellipsis">{model || "Pick a model"}</span> <Icon name="ChevronDown" size={11} />
  </button>
</div>
{#if picker === "provider"}
  <div class="menu" role="listbox" aria-label="AI provider">
    {#each enabled as p (p.id)}
      <button class="item" role="option" aria-selected={p.id === pid} class:sel={p.id === pid} onclick={() => pickProvider(p.id)}>{p.name}</button>
    {:else}
      <div class="n-muted pad">No AI provider is turned on. Open NEXUS Settings → AI providers.</div>
    {/each}
  </div>
{:else if picker === "model"}
  <div class="menu" role="listbox" aria-label="Model">
    {#if modelsLoading}<div class="n-muted pad">Loading models…</div>{/if}
    {#if modelsError}<div class="err pad">{modelsError}</div>{/if}
    {#each models[pid] ?? [] as m (m)}
      <button class="item" role="option" aria-selected={m === model} class:sel={m === model} onclick={() => pickModel(m)}>{m}</button>
    {/each}
    <div class="typed">
      <input type="text" bind:value={typedModel} placeholder="Other model name…" aria-label="Type a model name"
        onfocus={() => api.notchKeyboard("grab")} onkeydown={(e) => { if (e.key === "Enter") pickModel(typedModel); }} />
      <button class="n-btn small" onclick={() => loadModels(pid, true)} title="Reload models" aria-label="Reload models"><Icon name="RefreshCw" size={12} /></button>
    </div>
  </div>
{/if}

{#if asked}
  <div class="answer">
    <div class="q">{asked}</div>
    {#if notice}<div class="q">{notice}</div>{/if}
    <ToolCalls items={tools} compact />
    {#if answer}
      <div class="md selectable">{@html renderMarkdown(answer)}</div>
    {:else if busy && !tools.length}
      <div class="thinking"><i></i><i></i><i></i></div>
    {/if}
    {#if error}<div class="err selectable">{error}</div>{/if}
  </div>
  {#if !busy && (answer || error)}
    <div class="acts">
      {#if answer}<button class="n-btn small" onclick={copy}><Icon name={copied ? "Check" : "Copy"} size={14} /> Copy</button>{/if}
      <button class="n-btn small" onclick={() => chatId && api.notchOpen("chat", chatId)}><Icon name="ExternalLink" size={14} /> Open in Dashboard</button>
      <button class="n-btn small" onclick={reset}><Icon name="Plus" size={14} /> New</button>
    </div>
  {/if}
{/if}

<style>
  .ask { display: flex; align-items: center; gap: 8px; padding: 0 6px 0 12px; height: 40px; border-radius: 14px; background: var(--n-chip); color: var(--n-accent); }
  .ask:focus-within { box-shadow: 0 0 0 2px color-mix(in srgb, var(--n-accent) 55%, transparent); }
  .ask input { flex: 1; min-width: 0; height: 100%; border: 0; background: transparent; color: var(--n-text); font-size: 14px; padding: 0; box-shadow: none !important; }
  .ask input::placeholder { color: var(--n-muted); }
  .who { display: flex; gap: 6px; margin: 6px 2px 0; }
  .chip { display: inline-flex; align-items: center; gap: 4px; max-width: 260px; height: 22px; padding: 0 8px; border: 0; border-radius: 11px; background: var(--n-chip); color: var(--n-muted); font-size: 11px; cursor: pointer; }
  .chip:hover, .chip.on, .chip:focus-visible { color: var(--n-text); outline: none; box-shadow: 0 0 0 1px color-mix(in srgb, var(--n-accent) 55%, transparent); }
  .chip .ellipsis { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .menu { margin-top: 6px; max-height: 170px; overflow-y: auto; padding: 4px; border-radius: 12px; background: var(--n-chip); display: flex; flex-direction: column; gap: 1px; font-size: 12.5px; }
  .item { display: block; width: 100%; text-align: left; border: 0; background: transparent; color: var(--n-text); padding: 5px 8px; border-radius: 8px; cursor: pointer; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .item:hover, .item:focus-visible { background: color-mix(in srgb, var(--n-accent) 22%, transparent); outline: none; }
  .item.sel { color: var(--n-accent); font-weight: 600; }
  .pad { padding: 5px 8px; font-size: 12px; }
  .typed { display: flex; gap: 4px; padding: 4px 4px 2px; }
  .typed input { flex: 1; min-width: 0; height: 24px; border: 0; border-radius: 8px; padding: 0 8px; background: rgba(127, 127, 127, 0.15); color: var(--n-text); font-size: 12px; }
  .answer { margin-top: 10px; max-height: 260px; overflow-y: auto; padding: 10px 12px; border-radius: 14px; background: var(--n-chip); font-size: 13px; line-height: 1.5; }
  .q { color: var(--n-muted); font-size: 12px; margin-bottom: 6px; }
  .md :global(p) { margin: 0 0 6px; }
  .md :global(pre) { background: rgba(0, 0, 0, 0.25); padding: 8px; border-radius: 8px; overflow-x: auto; font-size: 12px; }
  .md :global(code) { font-family: var(--mono); font-size: 12px; }
  .md :global(a) { color: var(--n-accent); }
  .err { color: #ff8a80; margin-top: 6px; }
  .acts { display: flex; gap: 6px; justify-content: flex-end; margin-top: 8px; }
  .thinking { display: flex; gap: 4px; padding: 4px 0; }
  .thinking i { width: 6px; height: 6px; border-radius: 50%; background: var(--n-muted); animation: blink 1.2s infinite; }
  .thinking i:nth-child(2) { animation-delay: 0.2s; }
  .thinking i:nth-child(3) { animation-delay: 0.4s; }
  @keyframes blink { 0%, 80%, 100% { opacity: 0.25; } 40% { opacity: 1; } }
</style>
