<script lang="ts">
  import { sys } from "../lib/sysdata.svelte";
  import { app } from "../lib/state.svelte";
  import { api, type ProcessRow } from "../lib/api";
  import { bytes, rate, pct, duration } from "../lib/format";
  import { confirmAsk } from "../lib/dialogs";
  import Icon from "../components/Icon.svelte";
  import Spark from "../components/Spark.svelte";
  import Meter from "../components/Meter.svelte";

  let { active }: { active: boolean } = $props();
  let procs = $state<ProcessRow[]>([]);
  let sort = $state("cpu");
  let filter = $state("");
  let showCores = $state(true);

  $effect(() => {
    if (active) return sys.use();
  });

  async function loadProcs() {
    procs = await api.sysProcesses(filter ? 2000 : 60, sort).catch(() => procs);
  }
  $effect(() => {
    if (!active) return;
    void sort;
    loadProcs();
    const t = setInterval(loadProcs, 2000);
    return () => clearInterval(t);
  });

  const shown = $derived(filter ? procs.filter((p) => `${p.name} ${p.cmd} ${p.pid}`.toLowerCase().includes(filter.toLowerCase())).slice(0, 100) : procs);

  async function end(p: ProcessRow, force: boolean) {
    const ok = await confirmAsk(`${force ? "Force-kill" : "End"} “${p.name}” (PID ${p.pid})? Unsaved work in it will be lost.`, force ? "Kill" : "End process");
    if (!ok) return;
    await app.attempt(() => api.sysKill(p.pid, force), `${force ? "Killed" : "Asked to close"} ${p.name}`);
    loadProcs();
  }

  const s = $derived(sys.snap);
</script>

<div class="page">
  <div class="page-head">
    <h1 class="grow">System Monitor</h1>
    {#if s}<span class="muted small">{s.hostname} · {s.os} · kernel {s.kernel} · up {duration(s.uptime)}</span>{/if}
  </div>
  <div class="page-body">
    {#if !s}
      <div class="empty">{sys.error || "Reading system information…"}</div>
    {:else}
      <div class="tiles">
        <div class="card tile">
          <div class="row"><h3 class="grow"><Icon name="Cpu" size={16} /> CPU</h3><span class="val">{pct(s.cpu)}</span></div>
          <Spark values={sys.cpuHist} max={100} height={56} label="CPU history" />
          <div class="muted small ellipsis">{s.cpu_name} · {s.cores.length} threads · {(s.cpu_freq_mhz / 1000).toFixed(2)} GHz · load {s.load[0].toFixed(2)}</div>
        </div>
        <div class="card tile">
          <div class="row"><h3 class="grow"><Icon name="MemoryStick" size={16} /> Memory</h3><span class="val">{pct((s.mem_used / s.mem_total) * 100)}</span></div>
          <Spark values={sys.memHist} max={100} height={56} label="Memory history" />
          <div class="muted small">{bytes(s.mem_used)} of {bytes(s.mem_total)}{s.swap_total ? ` · swap ${bytes(s.swap_used)} of ${bytes(s.swap_total)}` : ""}</div>
        </div>
        <div class="card tile">
          <div class="row"><h3 class="grow"><Icon name="Network" size={16} /> Network</h3><span class="val small">↓ {rate(s.net_rx)} · ↑ {rate(s.net_tx)}</span></div>
          <Spark values={sys.rxHist} height={56} label="Download history" />
          <div class="muted small">Since boot: ↓ {bytes(s.net_rx_total)} · ↑ {bytes(s.net_tx_total)}</div>
        </div>
      </div>

      {#if showCores}
        <div class="card section">
          <div class="row"><h3 class="grow">CPU threads</h3><button class="ghost small" onclick={() => (showCores = false)}>Hide</button></div>
          <div class="cores">
            {#each s.cores as c, i}
              <div class="core" title={`Thread ${i}: ${pct(c)}`}>
                <div class="bar"><div style={`height:${Math.min(100, c)}%`}></div></div>
                <span class="muted tiny">{i}</span>
              </div>
            {/each}
          </div>
        </div>
      {:else}
        <button class="ghost small" onclick={() => (showCores = true)}>Show CPU threads</button>
      {/if}

      <div class="two">
        <div class="card section">
          <h3><Icon name="Gpu" size={16} /> Graphics</h3>
          {#each s.gpus as g}
            <div class="gpu">
              <div class="row"><span class="grow ellipsis">{g.name}</span>{#if g.busy != null}<span class="val small">{pct(g.busy)}</span>{/if}</div>
              {#if g.busy != null}<Meter value={g.busy} label="GPU busy" />{/if}
              <div class="muted small">
                {#if g.vram_total}VRAM {bytes(g.vram_used)} / {bytes(g.vram_total)}{/if}
                {#if g.temp != null} · {Math.round(g.temp)} °C{/if}
                {#if g.busy == null && !g.vram_total}No live stats for this GPU.{/if}
              </div>
            </div>
          {:else}
            <div class="muted small">No GPU found.</div>
          {/each}
          <h3 style="margin-top: 12px"><Icon name="BatteryMedium" size={16} /> Battery</h3>
          {#if s.battery}
            <div class="row"><span class="grow">{s.battery.status}</span><span class="val small">{pct(s.battery.percent)}</span></div>
            <Meter value={s.battery.percent} warn={101} bad={101} label="Battery" />
            <div class="muted small">
              {#if s.battery.minutes_left != null}{duration(s.battery.minutes_left * 60)} {s.battery.status === "Charging" ? "until full" : "left"}{/if}
              {#if s.battery.power_w} · {s.battery.power_w.toFixed(1)} W{/if}
            </div>
          {:else}
            <div class="muted small">No battery.</div>
          {/if}
        </div>
        <div class="card section">
          <h3><Icon name="HardDrive" size={16} /> Disks</h3>
          {#each s.disks as d}
            <div class="disk">
              <div class="row small"><span class="grow ellipsis" title={d.name}>{d.mount} <span class="muted">({d.fs}{d.removable ? ", removable" : ""})</span></span><span class="muted">{bytes(d.used)} / {bytes(d.total)}</span></div>
              <Meter value={(d.used / d.total) * 100} label={`${d.mount} used`} />
            </div>
          {/each}
          {#if s.temps.length}
            <h3 style="margin-top: 12px"><Icon name="Thermometer" size={16} /> Temperatures</h3>
            <div class="temps">
              {#each s.temps as t}
                <div class="kv small"><span class="ellipsis">{t.label}</span><span class:danger-text={t.celsius >= 85}>{Math.round(t.celsius)} °C</span></div>
              {/each}
            </div>
          {/if}
        </div>
      </div>

      <div class="card section procs">
        <div class="row">
          <h3 class="grow">Processes</h3>
          <input type="search" placeholder="Filter" bind:value={filter} oninput={loadProcs} style="width: 200px" />
        </div>
        <div class="table-wrap">
          <table>
            <thead>
              <tr>
                <th class="sortable" onclick={() => (sort = "name")}>Name {sort === "name" ? "▾" : ""}</th>
                <th class="sortable num" onclick={() => (sort = "pid")}>PID {sort === "pid" ? "▴" : ""}</th>
                <th>User</th>
                <th class="sortable num" onclick={() => (sort = "cpu")}>CPU {sort === "cpu" ? "▾" : ""}</th>
                <th class="sortable num" onclick={() => (sort = "memory")}>Memory {sort === "memory" ? "▾" : ""}</th>
                <th></th>
              </tr>
            </thead>
            <tbody>
              {#each shown as p (p.pid)}
                <tr title={p.cmd}>
                  <td class="ellipsis name">{p.name}</td>
                  <td class="num">{p.pid}</td>
                  <td class="muted">{p.user}</td>
                  <td class="num">{p.cpu.toFixed(1)}%</td>
                  <td class="num">{bytes(p.memory)}</td>
                  <td class="actions">
                    <button class="ghost small" onclick={() => end(p, false)}>End</button>
                    <button class="ghost small danger" onclick={() => end(p, true)}>Kill</button>
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      </div>
    {/if}
  </div>
</div>

<style>
  .tiles { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: var(--gap); }
  .tile { display: flex; flex-direction: column; gap: 6px; }
  h3 { display: flex; align-items: center; gap: 6px; color: var(--muted); font-size: 0.9em; margin-bottom: 4px; }
  .val { font-weight: 600; font-variant-numeric: tabular-nums; font-size: 1.2em; }
  .val.small { font-size: 0.95em; }
  .section { margin-top: var(--gap); }
  .cores { display: grid; grid-template-columns: repeat(auto-fill, minmax(22px, 1fr)); gap: 4px; }
  .core { display: flex; flex-direction: column; align-items: center; gap: 2px; }
  .bar { width: 100%; height: 44px; background: var(--surface-2); border: 1px solid var(--border); border-radius: 3px; display: flex; align-items: flex-end; overflow: hidden; }
  .bar div { width: 100%; background: var(--accent); transition: height 0.4s; }
  .tiny { font-size: 0.7em; }
  .two { display: grid; grid-template-columns: 1fr 1fr; gap: var(--gap); }
  .gpu, .disk { display: flex; flex-direction: column; gap: 3px; margin-bottom: 8px; }
  .temps { display: grid; grid-template-columns: 1fr 1fr; column-gap: 16px; }
  .kv { display: flex; justify-content: space-between; gap: 8px; }
  .table-wrap { max-height: 420px; overflow: auto; }
  td.name { max-width: 260px; }
  td.actions { text-align: right; white-space: nowrap; }
  td.actions button { height: 24px; padding: 0 8px; visibility: hidden; }
  tr:hover td.actions button { visibility: visible; }
</style>
