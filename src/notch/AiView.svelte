<script lang="ts">
  // Quick AI from the Notch. It's a normal NEXUS chat (same providers, keys,
  // default model and tools), so "Open in Dashboard" continues it there.
  import { api, errText, applyToolEvent, type ChatEvent, type ToolActivity } from "../lib/api";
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

  const pid = $derived(app.settings!.ai.default_provider);
  const model = $derived(app.settings!.ai.providers[pid]?.model ?? "");
  const pname = $derived(
    ({ ollama_local: "Ollama", ollama_external: "Ollama (remote)", anthropic: "Claude", openai: "OpenAI", gemini: "Gemini", deepseek: "DeepSeek" } as Record<string, string>)[pid] ?? pid,
  );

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
      if (!chatId) {
        const c = await api.chatCreate(pid, model);
        chatId = c.id;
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
<div class="who n-muted">{pname}{model ? ` · ${model}` : ""}</div>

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
  .who { font-size: 11px; margin: 4px 4px 0; }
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
