<script lang="ts">
  import { convertFileSrc } from "@tauri-apps/api/core";
  import { app } from "../lib/state.svelte";
  import { MOD } from "../lib/platform";
  import { sys } from "../lib/sysdata.svelte";
  import { api, type Action, type App, type Conversation, type Extension, type Widget } from "../lib/api";
  import { bytes, rate, pct, duration, ago } from "../lib/format";
  import { confirmAsk } from "../lib/dialogs";
  import Icon from "../components/Icon.svelte";
  import Spark from "../components/Spark.svelte";
  import Meter from "../components/Meter.svelte";

  let { active }: { active: boolean } = $props();

  const KINDS: Record<string, { label: string; icon: string; size: Widget["size"] }> = {
    greeting: { label: "Greeting and date", icon: "Sun", size: "l" },
    status: { label: "System status", icon: "Gauge", size: "m" },
    cpu: { label: "CPU usage", icon: "Cpu", size: "s" },
    memory: { label: "Memory usage", icon: "MemoryStick", size: "s" },
    gpu: { label: "GPU status", icon: "Gpu", size: "s" },
    battery: { label: "Battery", icon: "BatteryMedium", size: "s" },
    storage: { label: "Storage", icon: "HardDrive", size: "m" },
    network: { label: "Network activity", icon: "Network", size: "m" },
    recent_apps: { label: "Recent apps", icon: "AppWindow", size: "m" },
    recent_chats: { label: "Recent AI chats", icon: "MessageSquare", size: "m" },
    favorites: { label: "Favourite actions", icon: "Star", size: "m" },
    shortcuts: { label: "Custom shortcuts", icon: "Bookmark", size: "m" },
  };

  let editing = $state(false);
  let addOpen = $state(false);
  let dragIndex = $state<number | null>(null);
  let recentApps = $state<App[]>([]);
  let recentChats = $state<Conversation[]>([]);
  let favorites = $state<Action[]>([]);
  let exts = $state<Extension[]>([]);
  let extOutput = $state<Record<string, { text: string; error: boolean; at: number }>>({});
  let now = $state(new Date());
  let newShortcut = $state({ name: "", target: "" });

  const widgets = $derived(app.settings?.home.widgets ?? []);
  const extWidgets = $derived(
    exts.filter((e) => e.enabled && !e.error).flatMap((e) => e.manifest.widgets.map((w) => ({ kind: `ext:${e.manifest.id}/${w.id}`, label: w.name, ext: e.manifest.name, interval: w.interval_secs || 300 }))),
  );
  const needsSys = $derived(widgets.some((w) => ["status", "cpu", "memory", "gpu", "battery", "storage", "network"].includes(w.kind)));

  function label(kind: string) {
    return KINDS[kind]?.label ?? extWidgets.find((w) => w.kind === kind)?.label ?? kind;
  }

  async function loadLists() {
    const [a, c, f, e] = await Promise.allSettled([api.appsRecent(8), api.chatList("", 6), api.actionsList(), api.extList()]);
    if (a.status === "fulfilled") recentApps = a.value;
    if (c.status === "fulfilled") recentChats = c.value;
    if (f.status === "fulfilled") favorites = f.value.filter((x) => x.favorite);
    if (e.status === "fulfilled") exts = e.value;
  }

  async function runExtWidget(kind: string) {
    const [extId, wid] = kind.slice(4).split("/");
    try {
      extOutput[kind] = { text: await api.extWidget(extId, wid), error: false, at: Date.now() };
    } catch (e) {
      extOutput[kind] = { text: String(e), error: true, at: Date.now() };
    }
  }

  $effect(() => {
    if (!active) return;
    loadLists();
    const t = setInterval(() => (now = new Date()), 30_000);
    return () => clearInterval(t);
  });

  $effect(() => {
    if (active && needsSys) return sys.use();
  });

  // Extension widgets refresh on their own interval while Home is visible.
  $effect(() => {
    if (!active) return;
    const timers: ReturnType<typeof setInterval>[] = [];
    for (const w of widgets.filter((w) => w.kind.startsWith("ext:"))) {
      const meta = extWidgets.find((x) => x.kind === w.kind);
      const stale = !extOutput[w.kind] || Date.now() - extOutput[w.kind].at > (meta?.interval ?? 300) * 1000;
      if (stale) runExtWidget(w.kind);
      timers.push(setInterval(() => runExtWidget(w.kind), (meta?.interval ?? 300) * 1000));
    }
    return () => timers.forEach(clearInterval);
  });

  function update(fn: (w: Widget[]) => void) {
    if (!app.settings) return;
    fn(app.settings.home.widgets);
    app.save(0);
  }

  const move = (i: number, d: number) =>
    update((w) => {
      const j = i + d;
      if (j < 0 || j >= w.length) return;
      [w[i], w[j]] = [w[j], w[i]];
    });
  const cycleSize = (i: number) => update((w) => (w[i].size = w[i].size === "s" ? "m" : w[i].size === "m" ? "l" : "s"));
  const removeWidget = (i: number) => update((w) => w.splice(i, 1));
  const addWidget = (kind: string) => {
    update((w) => w.push({ id: `${kind}-${Date.now()}`, kind, size: KINDS[kind]?.size ?? "m" }));
    addOpen = false;
  };
  async function reset() {
    if (!(await confirmAsk("Put the Home widgets back to how they were at the start?", "Reset"))) return;
    app.settings = (await app.attempt(() => api.settingsReset("home"))) ?? app.settings;
  }

  function drop(i: number) {
    if (dragIndex === null || dragIndex === i) return;
    const from = dragIndex;
    update((w) => {
      const [it] = w.splice(from, 1);
      w.splice(i, 0, it);
    });
    dragIndex = null;
  }

  function addShortcut() {
    if (!app.settings || !newShortcut.name.trim() || !newShortcut.target.trim()) return;
    app.settings.home.shortcuts.push({ name: newShortcut.name.trim(), target: newShortcut.target.trim() });
    newShortcut = { name: "", target: "" };
    app.save(0);
  }
  function removeShortcut(i: number) {
    app.settings?.home.shortcuts.splice(i, 1);
    app.save(0);
  }

  const greeting = $derived(now.getHours() < 5 ? "Good night" : now.getHours() < 12 ? "Good morning" : now.getHours() < 18 ? "Good afternoon" : "Good evening");
  const s = $derived(sys.snap);
  const hottest = $derived(s?.temps.length ? s.temps.reduce((a, b) => (b.celsius > a.celsius ? b : a)) : null);
</script>

<div class="page">
  <div class="page-head">
    <h1 class="grow">Home</h1>
    {#if editing}
      <div class="add">
        <button onclick={() => (addOpen = !addOpen)}><Icon name="Plus" size={16} /> Add widget</button>
        {#if addOpen}
          <div class="menu card">
            {#each Object.entries(KINDS) as [kind, k]}
              <button class="ghost" onclick={() => addWidget(kind)}><Icon name={k.icon} size={16} /> {k.label}</button>
            {/each}
            {#each extWidgets as w}
              <button class="ghost" onclick={() => addWidget(w.kind)}><Icon name="Puzzle" size={16} /> {w.label} <span class="muted small">({w.ext})</span></button>
            {/each}
          </div>
        {/if}
      </div>
      <button onclick={reset}><Icon name="RotateCcw" size={16} /> Reset layout</button>
      <button class="primary" onclick={() => { editing = false; addOpen = false; }}><Icon name="Check" size={16} /> Done</button>
    {:else}
      <button onclick={() => (editing = true)}><Icon name="LayoutGrid" size={16} /> Customize</button>
    {/if}
  </div>
  <div class="page-body">
    {#if !widgets.length}
      <div class="empty"><div class="big">No widgets</div>Click Customize, then Add widget.</div>
    {/if}
    <div class="grid">
      {#each widgets as w, i (w.id)}
        <div
          class="card widget size-{w.size}"
          class:editing
          class:dragging={dragIndex === i}
          draggable={editing}
          role="group"
          aria-label={label(w.kind)}
          ondragstart={(e) => { dragIndex = i; e.dataTransfer?.setData("text/plain", String(i)); }}
          ondragover={(e) => editing && e.preventDefault()}
          ondrop={(e) => { e.preventDefault(); drop(i); }}
          ondragend={() => (dragIndex = null)}
        >
          {#if editing}
            <div class="edit-bar">
              <Icon name="GripVertical" size={16} class="muted" />
              <span class="small grow ellipsis">{label(w.kind)}</span>
              <button class="ghost icon tiny" title="Move earlier" onclick={() => move(i, -1)}><Icon name="ChevronUp" size={14} /></button>
              <button class="ghost icon tiny" title="Move later" onclick={() => move(i, 1)}><Icon name="ChevronDown" size={14} /></button>
              <button class="ghost icon tiny" title="Change size" onclick={() => cycleSize(i)}><Icon name={w.size === "l" ? "Minimize2" : "Maximize2"} size={14} /></button>
              <button class="ghost icon tiny" title="Hide widget" onclick={() => removeWidget(i)}><Icon name="EyeOff" size={14} /></button>
            </div>
          {/if}

          {#if w.kind === "greeting"}
            <div class="greet">
              <div>
                <div class="hello">{greeting}</div>
                <div class="muted">{now.toLocaleDateString([], { weekday: "long", day: "numeric", month: "long", year: "numeric" })} · {now.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}</div>
              </div>
              <button onclick={() => (app.paletteOpen = true)}><Icon name="Search" size={16} /> Search or run… <span class="muted small">{MOD} K</span></button>
            </div>
          {:else if w.kind === "status"}
            <h3><Icon name="Gauge" size={16} /> System</h3>
            {#if s}
              <div class="kv"><span>Computer</span><span class="ellipsis">{s.hostname}</span></div>
              <div class="kv"><span>System</span><span class="ellipsis">{s.os}</span></div>
              <div class="kv"><span>Up for</span><span>{duration(s.uptime)}</span></div>
              <div class="kv"><span>Load</span><span>{s.load.map((l) => l.toFixed(2)).join("  ")}</span></div>
              <div class="kv"><span>CPU / Memory</span><span>{pct(s.cpu)} / {pct((s.mem_used / s.mem_total) * 100)}</span></div>
              {#if hottest}<div class="kv"><span>Hottest sensor</span><span>{Math.round(hottest.celsius)} °C</span></div>{/if}
            {/if}
          {:else if w.kind === "cpu"}
            <h3><Icon name="Cpu" size={16} /> CPU</h3>
            <div class="big-num">{pct(s?.cpu)}</div>
            <Spark values={sys.cpuHist} max={100} label="CPU history" />
            <div class="muted small ellipsis">{s?.cpu_name ?? ""}</div>
          {:else if w.kind === "memory"}
            <h3><Icon name="MemoryStick" size={16} /> Memory</h3>
            <div class="big-num">{s ? pct((s.mem_used / s.mem_total) * 100) : "–"}</div>
            <Spark values={sys.memHist} max={100} label="Memory history" />
            <div class="muted small">{s ? `${bytes(s.mem_used)} of ${bytes(s.mem_total)}` : ""}</div>
          {:else if w.kind === "gpu"}
            <h3><Icon name="Gpu" size={16} /> GPU</h3>
            {#if s?.gpus.length}
              {@const g = s.gpus[0]}
              <div class="big-num">{g.busy != null ? pct(g.busy) : "–"}</div>
              <div class="muted small ellipsis" title={g.name}>{g.name}</div>
              {#if g.vram_total}<div class="muted small">VRAM {bytes(g.vram_used)} / {bytes(g.vram_total)}</div>{/if}
              {#if g.temp != null}<div class="muted small">{Math.round(g.temp)} °C</div>{/if}
            {:else}
              <div class="muted">No GPU found</div>
            {/if}
          {:else if w.kind === "battery"}
            <h3><Icon name={s?.battery?.status === "Charging" ? "BatteryCharging" : "BatteryMedium"} size={16} /> Battery</h3>
            {#if s?.battery}
              <div class="big-num">{pct(s.battery.percent)}</div>
              <Meter value={s.battery.percent} warn={101} bad={101} label="Battery level" />
              <div class="muted small">{s.battery.status}{s.battery.minutes_left != null ? ` · ${duration(s.battery.minutes_left * 60)} ${s.battery.status === "Charging" ? "to full" : "left"}` : ""}</div>
            {:else}
              <div class="muted">No battery (desktop PC)</div>
            {/if}
          {:else if w.kind === "storage"}
            <h3><Icon name="HardDrive" size={16} /> Storage</h3>
            {#each s?.disks ?? [] as d}
              <div class="disk">
                <div class="row small"><span class="grow ellipsis">{d.mount}</span><span class="muted">{bytes(d.used)} / {bytes(d.total)}</span></div>
                <Meter value={(d.used / d.total) * 100} label={`${d.mount} used`} />
              </div>
            {/each}
          {:else if w.kind === "network"}
            <h3><Icon name="Network" size={16} /> Network</h3>
            <div class="row">
              <div class="grow"><span class="muted small"><Icon name="ArrowDown" size={12} /> Down</span><div class="mid-num">{s ? rate(s.net_rx) : "–"}</div></div>
              <div class="grow"><span class="muted small"><Icon name="ArrowUp" size={12} /> Up</span><div class="mid-num">{s ? rate(s.net_tx) : "–"}</div></div>
            </div>
            <Spark values={sys.rxHist} label="Download history" />
          {:else if w.kind === "recent_apps"}
            <h3><Icon name="AppWindow" size={16} /> Recent apps</h3>
            {#if recentApps.length}
              <div class="apps">
                {#each recentApps as a (a.id)}
                  <button class="ghost app" title={a.name} onclick={() => app.attempt(() => api.appsLaunch(a.id))}>
                    {#if a.icon}<img src={convertFileSrc(a.icon)} alt="" width="28" height="28" />{:else}<Icon name="AppWindow" size={28} />{/if}
                    <span class="small ellipsis">{a.name}</span>
                  </button>
                {/each}
              </div>
            {:else}
              <div class="muted small">Apps you open from NEXUS (palette or actions) show up here.</div>
            {/if}
          {:else if w.kind === "recent_chats"}
            <h3><Icon name="MessageSquare" size={16} /> Recent chats</h3>
            {#each recentChats as c (c.id)}
              <div class="list-item" role="button" tabindex="0" onclick={() => { app.openChatId = c.id; app.go("chat"); }} onkeydown={(e) => e.key === "Enter" && ((app.openChatId = c.id), app.go("chat"))}>
                <span class="grow ellipsis">{c.title}</span><span class="muted small">{ago(c.updated_at)}</span>
              </div>
            {:else}
              <div class="muted small">No chats yet. <button class="ghost" onclick={() => { app.openChatId = "new"; app.go("chat"); }}>Start one</button></div>
            {/each}
          {:else if w.kind === "favorites"}
            <h3><Icon name="Star" size={16} /> Favourite actions</h3>
            {#if favorites.length}
              <div class="row wrap">
                {#each favorites as f (f.id)}
                  <button onclick={() => app.attempt(() => api.actionsRun(f.id), `Ran “${f.name}”`)}><Icon name={f.icon} size={16} /> {f.name}</button>
                {/each}
              </div>
            {:else}
              <div class="muted small">Star actions in Quick Actions to pin them here.</div>
            {/if}
          {:else if w.kind === "shortcuts"}
            <h3><Icon name="Bookmark" size={16} /> Shortcuts</h3>
            <div class="row wrap">
              {#each app.settings?.home.shortcuts ?? [] as sc, si}
                <span class="sc">
                  <button onclick={() => app.attempt(() => api.openTarget(sc.target))} title={sc.target}><Icon name={sc.target.startsWith("http") ? "Globe" : "Folder"} size={16} /> {sc.name}</button>
                  {#if editing}<button class="ghost icon tiny" title="Remove" onclick={() => removeShortcut(si)}><Icon name="X" size={14} /></button>{/if}
                </span>
              {/each}
            </div>
            {#if editing}
              <div class="row" style="margin-top: 8px">
                <input type="text" placeholder="Name" bind:value={newShortcut.name} style="width: 110px" />
                <input type="text" class="grow" placeholder="Folder, file or https:// link" bind:value={newShortcut.target} onkeydown={(e) => e.key === "Enter" && addShortcut()} />
                <button onclick={addShortcut}><Icon name="Plus" size={16} /></button>
              </div>
            {:else if !app.settings?.home.shortcuts.length}
              <div class="muted small">Click Customize to add links to folders, files or websites.</div>
            {/if}
          {:else if w.kind.startsWith("ext:")}
            {@const meta = extWidgets.find((x) => x.kind === w.kind)}
            <h3><Icon name="Puzzle" size={16} /> {meta?.label ?? "Extension widget"}
              <button class="ghost icon tiny" title="Refresh" onclick={() => runExtWidget(w.kind)}><Icon name="RefreshCw" size={13} /></button></h3>
            {#if !meta}
              <div class="muted small">This extension is off or was removed.</div>
            {:else if extOutput[w.kind]}
              <pre class="out selectable" class:danger-text={extOutput[w.kind].error}>{extOutput[w.kind].text || "(no output)"}</pre>
            {:else}
              <div class="muted small">Loading…</div>
            {/if}
          {/if}
        </div>
      {/each}
    </div>
  </div>
</div>

<style>
  .grid { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: var(--gap); grid-auto-flow: dense; }
  @media (max-width: 1000px) { .grid { grid-template-columns: repeat(2, minmax(0, 1fr)); } .size-l { grid-column: span 2 !important; } }
  .size-s { grid-column: span 1; }
  .size-m { grid-column: span 2; }
  .size-l { grid-column: span 4; }
  .widget { display: flex; flex-direction: column; gap: 6px; min-height: 120px; min-width: 0; }
  .widget.editing { outline: 1px dashed var(--accent); cursor: grab; }
  .widget.dragging { opacity: 0.4; }
  .edit-bar { display: flex; align-items: center; gap: 2px; margin: calc(var(--pad) * -0.5) calc(var(--pad) * -0.5) 4px; padding: 2px 4px; background: var(--surface-2); border-radius: 4px; }
  .tiny { width: 24px !important; height: 24px !important; }
  h3 { display: flex; align-items: center; gap: 6px; color: var(--muted); font-size: 0.9em; }
  .big-num { font-size: 1.9em; font-weight: 600; font-variant-numeric: tabular-nums; }
  .mid-num { font-size: 1.2em; font-weight: 600; font-variant-numeric: tabular-nums; }
  .greet { display: flex; align-items: center; justify-content: space-between; gap: 12px; height: 100%; }
  .hello { font-size: 1.6em; font-weight: 600; }
  .widget:has(.greet) { min-height: 0; }
  .kv { display: flex; justify-content: space-between; gap: 10px; font-size: 0.92em; }
  .kv span:first-child { color: var(--muted); }
  .disk { display: flex; flex-direction: column; gap: 3px; }
  .apps { display: grid; grid-template-columns: repeat(auto-fill, minmax(76px, 1fr)); gap: 4px; }
  .app { flex-direction: column; height: auto; padding: 8px 4px; gap: 4px; min-width: 0; }
  .app span { max-width: 100%; }
  .app img { object-fit: contain; }
  .sc { display: inline-flex; align-items: center; }
  .menu { position: absolute; z-index: 20; display: flex; flex-direction: column; align-items: stretch; padding: 4px; margin-top: 4px; max-height: 60vh; overflow-y: auto; min-width: 230px; }
  .menu button { justify-content: flex-start; }
  .add { position: relative; }
  .out { margin: 0; font-family: var(--mono); font-size: 0.85em; white-space: pre-wrap; max-height: 160px; overflow: auto; }
</style>
