<script lang="ts">
  // Tool calls in an AI reply: what ran, how it went, and Run / Don't run for
  // tools that ask first. Used by the Dashboard chat and the Notch.
  import { api, type ToolActivity } from "../lib/api";
  import Icon from "./Icon.svelte";

  let { items, compact = false }: { items: ToolActivity[]; compact?: boolean } = $props();

  const icons: Record<string, string> = {
    web_search: "Search",
    web_fetch: "Globe",
    current_datetime: "Clock",
    system_info: "Cpu",
    media: "Music",
    search_files: "Folder",
    clipboard_history: "Copy",
    run_command: "Terminal",
  };

  async function answer(a: ToolActivity, allow: boolean) {
    a.confirm = null;
    if (allow) a.summary = "Running…";
    await api.chatToolConfirm(a.id, allow).catch(() => false);
  }
</script>

{#if items.length}
  <div class="tool-activity" class:compact>
    {#each items as a (a.id)}
      <div class="tool" class:ok={a.ok === true} class:fail={a.ok === false} class:running={a.ok === null}>
        <span class="ic">
          {#if a.ok === null && !a.confirm}<span class="spin" aria-label="Running"></span>{:else}<Icon name={icons[a.name] ?? "Wrench"} size={13} />{/if}
        </span>
        <span class="label ellipsis" title={a.label}>{a.label}</span>
        {#if a.summary}<span class="sum muted ellipsis" title={a.summary}>· {a.summary}</span>{/if}
        {#if a.ok === false}<Icon name="CircleAlert" size={13} />{/if}
      </div>
      {#if a.confirm}
        <div class="confirm" role="group" aria-label={a.confirm.title}>
          <div class="small">{a.confirm.title}</div>
          <pre>{a.confirm.detail}</pre>
          <div class="row">
            <button class="primary small" onclick={() => answer(a, true)}><Icon name="Play" size={13} /> Run</button>
            <button class="small" onclick={() => answer(a, false)}><Icon name="X" size={13} /> Don't run</button>
          </div>
        </div>
      {/if}
    {/each}
  </div>
{/if}

<style>
  .tool-activity { display: flex; flex-direction: column; gap: 4px; margin-bottom: 6px; }
  .tool { display: flex; align-items: center; gap: 6px; font-size: 0.85em; padding: 3px 8px; border-radius: 6px; background: var(--surface-2, rgba(127, 127, 127, 0.12)); border: 1px solid var(--border, rgba(127, 127, 127, 0.25)); max-width: 100%; width: fit-content; }
  .tool.fail { border-color: var(--danger, #d33); }
  .ic { display: inline-flex; width: 14px; justify-content: center; opacity: 0.8; }
  .label { min-width: 0; }
  .sum { flex-shrink: 1; min-width: 0; }
  .ellipsis { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .spin { width: 11px; height: 11px; border: 2px solid currentColor; border-right-color: transparent; border-radius: 50%; animation: spin 0.8s linear infinite; opacity: 0.7; }
  @keyframes spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .spin { animation: none; } }
  .confirm { border: 1px solid var(--warn, #c90); border-radius: 8px; padding: 8px 10px; display: flex; flex-direction: column; gap: 6px; }
  .confirm pre { margin: 0; font-family: var(--mono, monospace); font-size: 0.85em; white-space: pre-wrap; overflow-wrap: anywhere; max-height: 140px; overflow-y: auto; }
  .confirm .row { display: flex; gap: 6px; }
  .compact .tool { font-size: 0.78em; padding: 2px 6px; background: rgba(127, 127, 127, 0.18); border-color: rgba(127, 127, 127, 0.3); color: inherit; }
  .compact .confirm { border-color: #ff9f43; }
</style>
