<script lang="ts">
  import { api, type NetStatus, type Snapshot } from "../lib/api";
  import { bytes, rate, duration } from "../lib/format";
  import Icon from "../components/Icon.svelte";
  import Spark from "../components/Spark.svelte";
  import BatteryIcon from "./BatteryIcon.svelte";
  import { notch } from "./store.svelte";

  let snap = $state<Snapshot | null>(null);
  let net = $state<NetStatus | null>(null);
  let cpu = $state<number[]>([]);
  // Sampled only while this panel is open.
  $effect(() => {
    const tick = async () => {
      try {
        snap = await api.sysSnapshot();
        cpu = [...cpu.slice(-59), snap.cpu];
      } catch {
        /* ignore */
      }
    };
    const netTick = async () => (net = await api.notchNet().catch(() => null));
    tick();
    netTick();
    const a = setInterval(tick, 1500);
    const b = setInterval(netTick, 10000);
    return () => {
      clearInterval(a);
      clearInterval(b);
    };
  });
  const p = $derived(notch.status?.power ?? null);
  const memPct = $derived(snap && snap.mem_total ? (snap.mem_used / snap.mem_total) * 100 : 0);
</script>

<div class="grid">
  {#if p}
    <div class="tile">
      <div class="k"><BatteryIcon percent={p.percent} charging={p.charging} size={20} /> Battery</div>
      <div class="v">{Math.round(p.percent)}%</div>
      <div class="s">{p.full ? "Fully charged" : p.charging ? "Charging" : "On battery"}{p.minutes_left ? ` · ${duration(p.minutes_left * 60)} ${p.charging ? "to full" : "left"}` : ""}</div>
    </div>
  {/if}
  <div class="tile">
    <div class="k"><Icon name="Cpu" size={15} /> CPU</div>
    <div class="v">{snap ? Math.round(snap.cpu) : "–"}%</div>
    <div class="spark"><Spark values={cpu} max={100} height={22} color="var(--n-accent)" label="CPU history" /></div>
  </div>
  <div class="tile">
    <div class="k"><Icon name="MemoryStick" size={15} /> Memory</div>
    <div class="v">{snap ? Math.round(memPct) : "–"}%</div>
    <div class="s">{snap ? `${bytes(snap.mem_used)} of ${bytes(snap.mem_total)}` : ""}</div>
  </div>
  <div class="tile">
    <div class="k"><Icon name={net && !net.connected ? "WifiOff" : net?.kind === "ethernet" ? "Cable" : "Wifi"} size={15} /> Network</div>
    <div class="v small ellipsis">{net ? (net.connected ? net.name || net.iface || "Connected" : "Offline") : "…"}</div>
    <div class="s">{snap ? `↓ ${rate(snap.net_rx)}  ↑ ${rate(snap.net_tx)}` : ""}</div>
  </div>
</div>
<div class="foot"><button class="n-btn small" onclick={() => api.notchOpen("section", "monitor")}><Icon name="Activity" size={14} /> System Monitor</button></div>

<style>
  .grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(118px, 1fr)); gap: 8px; }
  .tile { padding: 10px 12px; border-radius: 14px; background: var(--n-chip); min-width: 0; }
  .k { display: flex; align-items: center; gap: 6px; font-size: 11.5px; color: var(--n-muted); }
  .v { font-size: 22px; font-weight: 600; font-variant-numeric: tabular-nums; margin-top: 2px; }
  .v.small { font-size: 15px; margin-top: 6px; }
  .s { font-size: 11.5px; color: var(--n-muted); margin-top: 2px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .spark { margin-top: 4px; }
  .foot { display: flex; justify-content: flex-end; margin-top: 8px; }
</style>
