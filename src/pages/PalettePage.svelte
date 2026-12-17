<script lang="ts">
  import Palette from "../components/Palette.svelte";
  import { IS_MAC, MOD } from "../lib/platform";
  let { active }: { active: boolean } = $props();
</script>

<div class="page">
  <div class="page-head">
    <h1>Command Palette</h1>
    <span class="muted small">{MOD}+K opens it anywhere in NEXUS.{#if !IS_MAC} To open it from anywhere on your desktop, bind <code>nexus --palette</code> to a shortcut in System Settings → Keyboard → Shortcuts.{/if}</span>
  </div>
  <div class="page-body">
    {#if active}<Palette />{/if}
  </div>
</div>
