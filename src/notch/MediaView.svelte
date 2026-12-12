<script lang="ts">
  import { api } from "../lib/api";
  import Icon from "../components/Icon.svelte";
  import Art from "./Art.svelte";
  import { notch, fmtTime } from "./store.svelte";

  const m = $derived(notch.media);
  let fetchedAt = $state(performance.now());
  let now = $state(performance.now());

  // While this view is open, keep the position fresh (players don't signal it).
  $effect(() => {
    const t = setInterval(async () => {
      try {
        const s = await api.mediaState();
        fetchedAt = performance.now();
        notch.setMedia(s, false);
      } catch {
        /* ignore */
      }
    }, 1000);
    const raf = setInterval(() => (now = performance.now()), 250);
    return () => {
      clearInterval(t);
      clearInterval(raf);
    };
  });

  const pos = $derived.by(() => {
    if (!m) return 0;
    const extra = m.status === "Playing" ? (now - fetchedAt) * 1000 * (m.rate || 1) : 0;
    return Math.min(m.length_us || Infinity, m.position_us + extra);
  });
  const frac = $derived(m && m.length_us > 0 ? Math.min(1, pos / m.length_us) : 0);

  async function ctl(action: string, offset?: number) {
    if (!m) return;
    try {
      await api.mediaControl(m.player, action, offset);
      const s = await api.mediaState();
      fetchedAt = performance.now();
      notch.setMedia(s, false);
    } catch {
      /* the player went away */
    }
  }

  function seek(e: MouseEvent) {
    if (!m || !m.can_seek || !m.length_us) return;
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const target = ((e.clientX - r.left) / r.width) * m.length_us;
    ctl("seek", Math.round(target - pos));
  }

  function seekKey(e: KeyboardEvent) {
    if (e.key === "ArrowRight") ctl("seek", 5_000_000);
    else if (e.key === "ArrowLeft") ctl("seek", -5_000_000);
  }
</script>

{#if m}
  <div class="media">
    <Art src={notch.art} size={84} radius={16} playing={m.status === "Playing"} />
    <div class="info">
      <div class="title ellipsis" title={m.title}>{m.title || "Unknown track"}</div>
      <div class="artist ellipsis">{m.artist || m.album || m.identity}</div>
      <div class="player ellipsis">{m.album && m.artist ? `${m.album} · ` : ""}{m.identity}</div>
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <div class="bar" class:seekable={m.can_seek && m.length_us > 0} role="slider" tabindex="0" aria-label="Position"
        aria-valuemin={0} aria-valuemax={Math.round(m.length_us / 1e6)} aria-valuenow={Math.round(pos / 1e6)}
        onclick={seek} onkeydown={seekKey}>
        <div class="track"><div class="done" style={`width:${frac * 100}%`}></div></div>
      </div>
      <div class="times"><span>{fmtTime(pos)}</span><span>{m.length_us ? fmtTime(m.length_us) : "–:–"}</span></div>
    </div>
  </div>
  <div class="controls">
    <button class="n-btn round" title="Previous" aria-label="Previous" disabled={!m.can_prev} onclick={() => ctl("previous")}><Icon name="SkipBack" size={20} /></button>
    <button class="n-btn round big" title={m.status === "Playing" ? "Pause" : "Play"} aria-label={m.status === "Playing" ? "Pause" : "Play"}
      disabled={!(m.can_pause || m.can_play)} onclick={() => ctl("play_pause")}>
      <Icon name={m.status === "Playing" ? "Pause" : "Play"} size={24} />
    </button>
    <button class="n-btn round" title="Next" aria-label="Next" disabled={!m.can_next} onclick={() => ctl("next")}><Icon name="SkipForward" size={20} /></button>
  </div>
{:else}
  <div class="n-empty">
    <Icon name="Music" size={22} />
    <div>Nothing is playing</div>
    <div class="n-muted">Music and videos from any player (Spotify, Elisa, VLC, Firefox…) show up here.</div>
  </div>
{/if}

<style>
  .media { display: flex; gap: 16px; align-items: center; }
  .info { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .title { font-size: 15px; font-weight: 600; }
  .artist { color: var(--n-text); opacity: 0.85; }
  .player { color: var(--n-muted); font-size: 12px; }
  .bar { padding: 8px 0 4px; outline: none; }
  .bar.seekable { cursor: pointer; }
  .track { height: 4px; border-radius: 2px; background: var(--n-chip); overflow: hidden; }
  .bar:focus-visible .track { box-shadow: 0 0 0 2px var(--n-accent); }
  .done { height: 100%; background: var(--n-text); border-radius: 2px; transition: width 0.25s linear; }
  .times { display: flex; justify-content: space-between; font-size: 11px; color: var(--n-muted); font-variant-numeric: tabular-nums; }
  .controls { display: flex; justify-content: center; gap: 18px; margin-top: 8px; }
</style>
