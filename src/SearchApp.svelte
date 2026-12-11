<script lang="ts">
  // Nexus Search: the floating, Spotlight-style window (Meta+Space).
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { app } from "./lib/state.svelte";
  import { api, type Settings } from "./lib/api";
  import Palette from "./components/Palette.svelte";
  import Toasts from "./components/Toasts.svelte";

  app.remote = true;
  let ready = $state(false);
  let session = $state(0); // remounts the palette each time the window opens, so it starts empty
  let hadFocus = false; // only a real focus loss (after we had focus) closes the window

  $effect(() => {
    const root = document.documentElement;
    root.classList.add("search-window");
    root.classList.toggle("dark", app.dark);
    root.classList.toggle("no-motion", app.system.reduce_motion);
    root.style.setProperty("--accent", app.accent);
    if (app.system.font) root.style.setProperty("--font", `"${app.system.font}", system-ui, sans-serif`);
  });

  onMount(() => {
    const win = getCurrentWindow();
    const unsubs = [
      listen<Settings>("settings-changed", (e) => (app.settings = e.payload)),
      listen("search-opened", () => {
        // Keep a running command or AI answer on screen; otherwise start fresh.
        if (!app.busy) session++;
        hadFocus = document.hasFocus();
        app.refreshSystemTheme();
      }),
      // Clicking anywhere else closes it, like Spotlight / KRunner.
      win.onFocusChanged(({ payload }) => {
        if (payload) hadFocus = true;
        else if (hadFocus && !app.busy) {
          hadFocus = false;
          api.searchDone("", "");
        }
      }),
    ];
    app.load().then(() => (ready = true));
    return () => unsubs.forEach((u) => u.then((f) => f()));
  });
</script>

{#if ready}
  {#key session}
    <Palette search onclose={() => api.searchDone("", "")} />
  {/key}
{/if}
<Toasts />

<style>
  :global(html.search-window), :global(html.search-window body) { background: transparent; }
</style>
