<script lang="ts">
  import { api, type Action } from "../lib/api";
  import Icon from "../components/Icon.svelte";

  let favs = $state<Action[]>([]);
  $effect(() => {
    api.actionsList().then((a) => (favs = a.filter((x) => x.favorite && x.available && !x.arg).slice(0, 8))).catch(() => {});
  });
  const items: { label: string; icon: string; kind: string; value?: string }[] = [
    { label: "Nexus Search", icon: "Search", kind: "search" },
    { label: "Dashboard", icon: "House", kind: "dashboard" },
    { label: "AI Chat", icon: "MessageSquare", kind: "chat", value: "new" },
    { label: "Command Palette", icon: "Command", kind: "palette" },
    { label: "System Monitor", icon: "Activity", kind: "section", value: "monitor" },
    { label: "Clipboard", icon: "Clipboard", kind: "section", value: "clipboard" },
    { label: "Quick Actions", icon: "Zap", kind: "section", value: "actions" },
    { label: "Settings", icon: "Settings", kind: "section", value: "settings" },
  ];
  let ran = $state("");
  async function run(a: Action) {
    try {
      await api.actionsRun(a.id);
      ran = a.id;
      setTimeout(() => (ran = ""), 1200);
    } catch {
      /* shown in the Dashboard log */
    }
  }
</script>

<div class="grid">
  {#each items as it}
    <button class="tile" onclick={() => api.notchOpen(it.kind, it.value ?? "")}><Icon name={it.icon} size={18} /><span>{it.label}</span></button>
  {/each}
</div>
{#if favs.length}
  <div class="n-label sub">Favourite actions</div>
  <div class="grid">
    {#each favs as a (a.id)}
      <button class="tile" onclick={() => run(a)} title={a.description || a.name}><Icon name={ran === a.id ? "Check" : a.icon || "Zap"} size={18} /><span class="ellipsis">{a.name}</span></button>
    {/each}
  </div>
{/if}

<style>
  .grid { display: grid; grid-template-columns: repeat(4, 1fr); gap: 8px; }
  .tile {
    display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 6px; height: 64px; padding: 6px;
    border-radius: 14px; background: var(--n-chip); border: 0; color: inherit; cursor: pointer; font-size: 11.5px; min-width: 0;
  }
  .tile span { max-width: 100%; }
  .tile:hover, .tile:focus-visible { background: var(--n-chip-hover); outline: none; }
  .tile:focus-visible { box-shadow: 0 0 0 2px var(--n-accent); }
  .sub { margin: 12px 0 8px; }
</style>
