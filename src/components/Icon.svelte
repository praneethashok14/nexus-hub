<script lang="ts">
  import { iconFor } from "../lib/icons";
  let { name, size = 18, strokeWidth = 1.75, class: cls = "" }: { name: string; size?: number; strokeWidth?: number; class?: string } = $props();
  const Cmp = $derived(iconFor(name));
</script>

<Cmp {size} {strokeWidth} class={cls} aria-hidden="true" />
