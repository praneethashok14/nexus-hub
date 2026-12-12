<script lang="ts">
  import Icon from "../components/Icon.svelte";
  let { src, size = 44, radius = 10, playing = false }: { src: string; size?: number; radius?: number; playing?: boolean } = $props();
</script>

<div class="art" style={`width:${size}px;height:${size}px;border-radius:${radius}px`} class:playing>
  {#if src}
    <img {src} alt="" />
  {:else}
    <Icon name="Music" size={Math.round(size * 0.45)} />
  {/if}
</div>

<style>
  .art {
    flex: none; display: grid; place-items: center; overflow: hidden;
    background: color-mix(in srgb, var(--n-accent) 30%, var(--n-chip));
    color: var(--n-muted);
    box-shadow: 0 2px 8px rgba(0, 0, 0, 0.25);
    transition: transform var(--n-dur) var(--n-ease);
  }
  .art img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .art:not(.playing) { transform: scale(0.94); }
</style>
