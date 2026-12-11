<script lang="ts">
  import Palette from "../components/Palette.svelte";
  let { active }: { active: boolean } = $props();
</script>

<div class="page">
  <div class="page-head">
    <h1>Command Palette</h1>
    <span class="muted small">Ctrl+K opens it anywhere in NEXUS. To open it from anywhere on your desktop, bind <code>nexus --palette</code> to a shortcut in System Settings → Keyboard → Shortcuts.</span>
  </div>
  <div class="page-body">
    {#if active}<Palette />{/if}
  </div>
</div>
