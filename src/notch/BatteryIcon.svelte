<script lang="ts">
  // A battery glyph whose fill follows the charge, with a bolt while charging.
  let { percent, charging, size = 22 }: { percent: number; charging: boolean; size?: number } = $props();
  const level = $derived(Math.max(0, Math.min(100, percent)));
  const low = $derived(!charging && level <= 15);
  const w = $derived(Math.max(1.5, (level / 100) * 15));
</script>

<svg class="battery" class:low class:charging width={size} height={size * 0.5} viewBox="0 0 24 12" aria-hidden="true">
  <rect x="0.75" y="0.75" width="19.5" height="10.5" rx="3" ry="3" fill="none" stroke="currentColor" stroke-opacity="0.55" stroke-width="1.2" />
  <rect x="21.4" y="3.8" width="1.9" height="4.4" rx="0.9" fill="currentColor" fill-opacity="0.55" />
  <rect class="fill" x="2.75" y="2.75" width={w} height="6.5" rx="1.6" />
  {#if charging}
    <path class="bolt" d="M11.6 1.6 L7.4 6.6 H10.3 L9.2 10.4 L13.6 5.3 H10.7 Z" />
  {/if}
</svg>

<style>
  .battery { display: block; color: var(--n-text); overflow: visible; }
  .fill { fill: var(--n-text); transition: width var(--n-dur-s) var(--n-ease), fill var(--n-dur-s) ease; }
  .low .fill { fill: #ff5a52; }
  .charging .fill { fill: #34d058; }
  .bolt { fill: var(--n-text); stroke: var(--n-bg-solid); stroke-width: 0.9; paint-order: stroke; }
</style>
