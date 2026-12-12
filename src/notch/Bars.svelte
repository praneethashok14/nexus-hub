<script lang="ts">
  // The small "now playing" equaliser on the collapsed Notch.
  let { playing }: { playing: boolean } = $props();
</script>

<span class="bars" class:playing aria-hidden="true"><i></i><i></i><i></i><i></i></span>

<style>
  .bars { display: inline-flex; align-items: flex-end; gap: 2px; height: 12px; }
  .bars i { width: 2.5px; height: 30%; border-radius: 2px; background: var(--n-accent); transition: height var(--n-dur-s) ease; }
  .playing i { animation: eq 0.9s ease-in-out infinite; }
  .playing i:nth-child(2) { animation-delay: -0.3s; animation-duration: 0.75s; }
  .playing i:nth-child(3) { animation-delay: -0.55s; animation-duration: 1.05s; }
  .playing i:nth-child(4) { animation-delay: -0.15s; animation-duration: 0.85s; }
  @keyframes eq { 0%, 100% { height: 25%; } 50% { height: 100%; } }
</style>
