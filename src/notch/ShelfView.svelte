<script lang="ts">
  // The Shelf: drag files or text onto the Notch, drag them out into another app.
  //
  // Taking an item out uses the system's own drag and drop: files go out as
  // text/uri-list (real file URLs, like dragging from Dolphin), text as text/plain.
  // The item is only removed when the drop is confirmed by the app that received
  // it (dragend with a dropEffect other than "none"). Cancelled drags, drops that
  // nothing accepted, and drops back onto the Notch leave it where it was.
  import { flip } from "svelte/animate";
  import { fly, scale } from "svelte/transition";
  import { api, type ShelfItem } from "../lib/api";
  import { bytes } from "../lib/format";
  import Icon from "../components/Icon.svelte";
  import { notch, shelfIcon, shelfType } from "./store.svelte";

  let { dur }: { dur: number } = $props();

  let confirmClear = $state(false);
  let overId = $state<string | null>(null);
  let flash = $state("");

  // Press on an item and move a few pixels: NEXUS starts a native drag (GTK), so other
  // apps get real file URLs / text and NEXUS learns for sure whether the drop was taken
  // (see notch.finishDragOut).
  let press: { id: string; x: number; y: number } | null = null;

  function onPointerDown(e: PointerEvent, it: ShelfItem) {
    if (e.button !== 0 || it.missing || (e.target as HTMLElement).closest("button")) return;
    press = { id: it.id, x: e.clientX, y: e.clientY };
  }

  function onPointerMove(e: PointerEvent) {
    if (!press || notch.dragOutId) return;
    if (!(e.buttons & 1)) {
      press = null;
      return;
    }
    if (Math.hypot(e.clientX - press.x, e.clientY - press.y) < 5) return;
    const id = press.id;
    press = null;
    notch.dragOutId = id;
    notch.selfDropped = false;
    api.shelfDrag(id).catch(() => (notch.dragOutId = null));
  }

  /** Reorder: drop one Shelf item onto another (text items arrive here; files via the window's drop event). */
  function onItemDragOver(e: DragEvent, it: ShelfItem) {
    if (!notch.dragOutId || notch.dragOutId === it.id) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
    overId = it.id;
  }

  function onItemDrop(e: DragEvent, it: ShelfItem) {
    if (!notch.dragOutId) return;
    e.preventDefault();
    e.stopPropagation();
    notch.selfDropped = true;
    notch.moveShelf(notch.dragOutId, it.id);
  }

  function onKey(e: KeyboardEvent, i: number) {
    if (!e.altKey || (e.key !== "ArrowLeft" && e.key !== "ArrowRight")) {
      if (e.key === "Delete") remove(notch.shelf[i]);
      return;
    }
    e.preventDefault();
    const j = e.key === "ArrowLeft" ? i - 1 : i + 1;
    if (j < 0 || j >= notch.shelf.length) return;
    const ids = notch.shelf.map((x) => x.id);
    [ids[i], ids[j]] = [ids[j], ids[i]];
    notch.shelf = ids.map((id) => notch.shelf.find((x) => x.id === id)!);
    api.shelfReorder(ids).catch(() => notch.refreshShelf());
    requestAnimationFrame(() => (document.querySelector(`[data-shelf="${ids[j]}"]`) as HTMLElement | null)?.focus());
  }

  async function remove(it: ShelfItem) {
    notch.shelf = notch.shelf.filter((x) => x.id !== it.id);
    await api.shelfRemove(it.id).catch(() => notch.refreshShelf());
  }

  async function clearAll() {
    if (!confirmClear) {
      confirmClear = true;
      setTimeout(() => (confirmClear = false), 4000);
      return;
    }
    confirmClear = false;
    notch.shelf = [];
    await api.shelfClear().catch(() => notch.refreshShelf());
  }

  async function copyText(it: ShelfItem) {
    await api.clipCopyText(it.kind === "text" ? it.text : it.path).catch(() => {});
    flash = it.id;
    setTimeout(() => (flash = ""), 1200);
  }
</script>

<svelte:window onpointermove={onPointerMove} onpointerup={() => (press = null)} />

<div class="head">
  <span class="n-label">Shelf</span>
  <span class="n-count">{notch.shelf.length}</span>
  <span class="grow"></span>
  {#if notch.shelf.length}
    <button class="n-btn small" class:danger={confirmClear} onclick={clearAll}>
      <Icon name="Trash2" size={14} /> {confirmClear ? `Clear ${notch.shelf.length}?` : "Clear"}
    </button>
  {/if}
</div>

{#if notch.shelf.length}
  <div class="items" role="group" aria-label="Shelf items">
    {#each notch.shelf as it, i (it.id)}
      <div class="item" class:missing={it.missing} class:over={overId === it.id} class:out={notch.dragOutId === it.id}
        role="button" aria-roledescription="Shelf item" tabindex="0" data-shelf={it.id} draggable="false"
        title={it.missing ? `${it.path}\nThis file was moved or deleted.` : it.kind === "file" ? it.path : it.text.slice(0, 400)}
        aria-label={`${it.name}, ${shelfType(it)}${it.missing ? ", missing" : ""}. Drag out to use it. Alt+arrows to move, Delete to remove.`}
        ondragstart={(e) => e.preventDefault()} onpointerdown={(e) => onPointerDown(e, it)}
        ondragover={(e) => onItemDragOver(e, it)} ondragleave={() => (overId = overId === it.id ? null : overId)} ondrop={(e) => onItemDrop(e, it)}
        onkeydown={(e) => onKey(e, i)}
        animate:flip={{ duration: dur }} in:scale={{ duration: dur, start: 0.6 }} out:fly={{ duration: dur * 0.7, y: -16 }}>
        <div class="icon">
          <Icon name={it.missing ? "CircleAlert" : shelfIcon(it)} size={26} strokeWidth={1.5} />
        </div>
        <div class="name ellipsis">{it.name}</div>
        <div class="meta ellipsis">{it.missing ? "Missing" : `${shelfType(it)}${it.kind === "file" && !it.is_dir ? ` · ${bytes(it.size)}` : ""}`}</div>
        <div class="actions">
          {#if it.kind === "file"}
            <button class="n-btn tiny" title="Send with NEXUS Drop" aria-label="Send with NEXUS Drop" onclick={() => api.dropStage([it.path])} disabled={it.missing}><Icon name="Share2" size={13} /></button>
            <button class="n-btn tiny" title="Show in folder" aria-label="Show in folder" onclick={() => api.shelfReveal(it.path)} disabled={it.missing}><Icon name="FolderOpen" size={13} /></button>
          {:else}
            <button class="n-btn tiny" title="Copy" aria-label="Copy" onclick={() => copyText(it)}><Icon name={flash === it.id ? "Check" : "Copy"} size={13} /></button>
          {/if}
          <button class="n-btn tiny" title="Remove from Shelf (the file stays where it is)" aria-label="Remove from Shelf" onclick={() => remove(it)}><Icon name="X" size={13} /></button>
        </div>
      </div>
    {/each}
  </div>
  <div class="hint n-muted">Drag an item into any app to use it. It leaves the Shelf once the app accepts it; your files are never moved or deleted.</div>
{:else}
  <div class="n-empty drop-hint">
    <Icon name="Inbox" size={24} />
    <div>The Shelf is empty</div>
    <div class="n-muted">Drag files from Dolphin, or selected text from any app, onto the Notch to keep them here for a moment.</div>
  </div>
{/if}

<style>
  .head { display: flex; align-items: center; gap: 8px; margin-bottom: 10px; }
  .items { display: flex; gap: 10px; overflow-x: auto; padding: 2px 2px 6px; scroll-snap-type: x proximity; }
  .item {
    position: relative; flex: none; width: 104px; padding: 12px 8px 8px; border-radius: 14px;
    display: flex; flex-direction: column; align-items: center; gap: 4px; text-align: center;
    background: var(--n-chip); border: 1px solid transparent; cursor: grab; outline: none; scroll-snap-align: start;
    transition: background 0.15s, border-color 0.15s, opacity 0.15s, transform 0.15s;
  }
  .item:hover, .item:focus-visible { background: var(--n-chip-hover); border-color: var(--n-border); }
  .item:focus-visible { border-color: var(--n-accent); }
  .item:active { cursor: grabbing; }
  .item.over { border-color: var(--n-accent); transform: translateX(4px); }
  .item.out { opacity: 0.45; }
  .item.missing { opacity: 0.6; cursor: default; }
  .icon { width: 44px; height: 44px; border-radius: 12px; display: grid; place-items: center; color: var(--n-accent); background: color-mix(in srgb, var(--n-accent) 14%, transparent); }
  .missing .icon { color: #ff9f43; background: rgba(255, 159, 67, 0.14); }
  .name { width: 100%; font-size: 12.5px; font-weight: 500; }
  .meta { width: 100%; font-size: 11px; color: var(--n-muted); }
  .actions { position: absolute; top: 4px; right: 4px; display: flex; gap: 2px; opacity: 0; transition: opacity 0.15s; }
  .item:hover .actions, .item:focus-within .actions, .item:focus-visible .actions { opacity: 1; }
  .hint { font-size: 11.5px; margin-top: 4px; }
</style>
