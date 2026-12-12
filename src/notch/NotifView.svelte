<script lang="ts">
  import { convertFileSrc } from "@tauri-apps/api/core";
  import { fly } from "svelte/transition";
  import { flip } from "svelte/animate";
  import { api, type NotificationItem } from "../lib/api";
  import { ago } from "../lib/format";
  import Icon from "../components/Icon.svelte";
  import { notch } from "./store.svelte";

  let { dur }: { dur: number } = $props();
  let open = $state<number | null>(null);

  function dismiss(n: NotificationItem) {
    notch.notifications = notch.notifications.filter((x) => x.id !== n.id);
    api.notifDismiss(n.id);
  }
  function clear() {
    notch.notifications = [];
    api.notifClear();
  }
  function launch(n: NotificationItem) {
    if (n.desktop_entry) api.appsLaunch(`${n.desktop_entry}.desktop`).catch(() => api.appsLaunch(n.desktop_entry).catch(() => {}));
  }
</script>

<div class="head">
  <span class="n-label">Notifications</span>
  <span class="grow"></span>
  {#if notch.notifications.length}<button class="n-btn small" onclick={clear}><Icon name="Trash2" size={14} /> Clear</button>{/if}
</div>
{#if notch.notifications.length}
  <div class="list">
    {#each notch.notifications as n (n.id)}
      <div class="notif" class:critical={n.urgency >= 2} animate:flip={{ duration: dur }} out:fly={{ x: 40, duration: dur * 0.6 }}>
        <div class="ic">
          {#if n.icon}<img src={convertFileSrc(n.icon)} alt="" />{:else}<Icon name="BellRing" size={18} />{/if}
        </div>
        <button class="body" aria-expanded={open === n.id} onclick={() => (open = open === n.id ? null : n.id)}>
          <div class="row1"><span class="app ellipsis">{n.app_name || "Notification"}</span><span class="when">{ago(n.at)}</span></div>
          <div class="sum" class:ellipsis={open !== n.id}>{n.summary}</div>
          {#if n.body}<div class="txt" class:clamp={open !== n.id}>{n.body}</div>{/if}
        </button>
        <div class="acts">
          {#if n.desktop_entry}<button class="n-btn tiny" title="Open app" aria-label="Open app" onclick={() => launch(n)}><Icon name="ExternalLink" size={13} /></button>{/if}
          <button class="n-btn tiny" title="Dismiss" aria-label="Dismiss" onclick={() => dismiss(n)}><Icon name="X" size={13} /></button>
        </div>
      </div>
    {/each}
  </div>
{:else}
  <div class="n-empty"><Icon name="BellOff" size={22} /><div>No new notifications</div><div class="n-muted">Notifications from your apps appear here and pop up on the Notch. Plasma's Do Not Disturb is respected.</div></div>
{/if}

<style>
  .head { display: flex; align-items: center; gap: 8px; margin-bottom: 8px; }
  .list { display: flex; flex-direction: column; gap: 6px; max-height: 300px; overflow-y: auto; padding-right: 2px; }
  .notif { display: flex; gap: 10px; align-items: flex-start; padding: 8px 8px 8px 10px; border-radius: 14px; background: var(--n-chip); }
  .notif.critical { box-shadow: inset 3px 0 0 #ff5a52; }
  .ic { width: 30px; height: 30px; flex: none; display: grid; place-items: center; color: var(--n-muted); }
  .ic img { width: 30px; height: 30px; object-fit: contain; }
  .body { flex: 1; min-width: 0; text-align: left; background: none; border: 0; padding: 0; height: auto; display: block; color: inherit; cursor: pointer; }
  .row1 { display: flex; gap: 8px; font-size: 11.5px; color: var(--n-muted); }
  .app { flex: 1; }
  .sum { font-weight: 600; font-size: 13px; }
  .txt { font-size: 12.5px; opacity: 0.85; white-space: pre-wrap; word-break: break-word; }
  .txt.clamp { display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
  .acts { display: flex; gap: 2px; }
</style>
