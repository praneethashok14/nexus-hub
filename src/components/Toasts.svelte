<script lang="ts">
  import { app } from "../lib/state.svelte";
  import Icon from "./Icon.svelte";
</script>

<div class="toasts" role="status" aria-live="polite">
  {#each app.toasts as t (t.id)}
    <div class="toast" class:error={t.kind === "error"}>
      <Icon name={t.kind === "error" ? "CircleAlert" : "Check"} size={16} />
      <span class="selectable">{t.text}</span>
    </div>
  {/each}
</div>

<style>
  .toasts { position: fixed; bottom: 16px; right: 16px; display: flex; flex-direction: column; gap: 8px; z-index: 100; max-width: 460px; }
  .toast {
    display: flex; gap: 8px; align-items: flex-start; padding: 10px 14px; border-radius: var(--radius);
    background: var(--surface); border: 1px solid var(--border); border-left: 3px solid var(--ok);
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.18);
  }
  .toast.error { border-left-color: var(--danger); }
</style>
