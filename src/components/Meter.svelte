<script lang="ts">
  let { value, warn = 75, bad = 90, label = "" }: { value: number; warn?: number; bad?: number; label?: string } = $props();
  const v = $derived(Math.max(0, Math.min(100, value || 0)));
</script>

<div class="meter" class:warn={v >= warn && v < bad} class:bad={v >= bad} role="meter" aria-valuenow={Math.round(v)} aria-valuemin={0} aria-valuemax={100} aria-label={label}>
  <div style={`width:${v}%`}></div>
</div>
