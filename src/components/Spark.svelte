<script lang="ts">
  // A small line chart. Values are drawn against `max` (or their own peak).
  let { values, max = 0, height = 40, color = "var(--accent)", label = "" }: { values: number[]; max?: number; height?: number; color?: string; label?: string } = $props();
  const W = 120;
  const path = $derived.by(() => {
    if (values.length < 2) return "";
    const top = max || Math.max(1, ...values);
    const step = W / (60 - 1);
    const offset = W - (values.length - 1) * step;
    return values.map((v, i) => `${i ? "L" : "M"}${(offset + i * step).toFixed(1)},${(height - (Math.min(v, top) / top) * (height - 2) - 1).toFixed(1)}`).join(" ");
  });
</script>

<svg viewBox={`0 0 ${W} ${height}`} preserveAspectRatio="none" style={`height:${height}px`} role="img" aria-label={label}>
  {#if path}
    <path d={`${path} L${W},${height} L${W - (values.length - 1) * (W / 59)},${height} Z`} fill={color} opacity="0.12" />
    <path d={path} fill="none" stroke={color} stroke-width="1.5" vector-effect="non-scaling-stroke" />
  {/if}
</svg>

<style>
  svg { width: 100%; display: block; }
</style>
