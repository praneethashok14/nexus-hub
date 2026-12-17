<script lang="ts">
  // NEXUS Virtual Desktop: pairing and managing phones, tablets and computers that
  // connect to this computer. The work happens in the nexus-vd-host service
  // (vd/, src-tauri/src/vd.rs); this page shows only what the service reports.
  import { listen } from "@tauri-apps/api/event";
  import { app } from "../lib/state.svelte";
  import { api, errText, type VdCaps, type VdCheck, type VdDevice, type VdDisplays, type VdOutput, type VdRequest, type VdState, type VdViewRequest, type VdEncoder, type VdQuality, type VdSession, type VdPlacement, type VdLayout, type VdLayoutEntry } from "../lib/api";
  import { ago, duration } from "../lib/format";
  import { confirmAsk } from "../lib/dialogs";
  import Icon from "../components/Icon.svelte";

  let { active }: { active: boolean } = $props();

  const TABS = [
    { id: "overview", label: "Overview", icon: "LayoutGrid" },
    { id: "displays", label: "Displays", icon: "Monitor" },
    { id: "devices", label: "Devices", icon: "Smartphone" },
    { id: "sessions", label: "Sessions", icon: "Cable" },
    { id: "layouts", label: "Layouts", icon: "Layers" },
    { id: "streaming", label: "Streaming", icon: "Video" },
    { id: "settings", label: "Settings", icon: "Settings2" },
  ] as const;
  type Tab = (typeof TABS)[number]["id"];

  let tab = $state<Tab>("overview");
  let vs = $state<VdState | null>(null);
  let checks = $state<VdCheck[] | null>(null);
  let checking = $state(false);
  let displays = $state<VdDisplays | null>(null);
  let now = $state(Date.now());
  let renaming = $state<string | null>(null);
  let renameText = $state("");
  let openCaps = $state<string | null>(null);
  let starting = $state(false);
  let encoders = $state<VdEncoder[] | null>(null);
  let probing = $state(false);

  const PRESETS = [
    { id: "battery", label: "Battery Saver", detail: "720p · 30 fps · 2 Mbit/s" },
    { id: "balanced", label: "Balanced", detail: "1080p · 30 fps · 6 Mbit/s" },
    { id: "quality", label: "High Quality", detail: "full size · 60 fps · 15 Mbit/s" },
    { id: "latency", label: "Low Latency", detail: "720p · 60 fps · 5 Mbit/s" },
  ];
  const presetName = (id: string) => (id === "custom" ? "Custom" : (PRESETS.find((p) => p.id === id)?.label ?? id));

  const vds = $derived(app.settings?.vd);
  const st = $derived(vs?.status ?? null);
  const pairing = $derived(st?.pairing ?? null);
  const requests = $derived(st?.requests ?? []);
  const devices = $derived(st?.devices ?? []);
  const conns = $derived(st?.connections ?? []);
  const online = $derived(devices.filter((d) => d.online).length);
  const viewRequests = $derived(st?.view_requests ?? []);
  const sessions = $derived(st?.sessions ?? []);
  const mirror = $derived(sessions.find((s) => s.kind === "mirror") ?? null);
  const extendSessions = $derived(sessions.filter((s) => s.kind === "extend"));
  const viewersOf = (id: number) => conns.filter((c) => c.mirror && c.mirror.state !== "approval" && c.mirror.session === id);
  const layouts = $derived(st?.layouts ?? []);
  const activeLayout = $derived(layouts.find((l) => l.id === st?.active_layout) ?? null);
  const plasmaOld = $derived(!!st?.plasma && Number(st.plasma.split(".")[0]) === 6 && Number(st.plasma.split(".")[1]) < 8);

  let loadTimer: ReturnType<typeof setTimeout> | null = null;
  async function load() {
    vs = await api.vdStatus().catch((e) => ({ enabled: !!vds?.enabled, running: false, error: errText(e), status: null }));
  }
  function loadSoon() {
    if (loadTimer) return;
    loadTimer = setTimeout(() => {
      loadTimer = null;
      load();
    }, 150);
  }

  async function loadChecks() {
    if (!vs?.running) return;
    checking = true;
    checks = await api.vdPlatform().catch(() => checks);
    checking = false;
  }
  async function loadDisplays() {
    if (!vs?.running) return;
    displays = await api.vdDisplays().catch((e) => ({ source: "", error: errText(e), outputs: [] }));
  }

  $effect(() => {
    if (!active) return;
    load().then(() => {
      if (!checks) loadChecks();
      if (!displays) loadDisplays();
    });
    const un = listen("vd-changed", loadSoon);
    const clock = setInterval(() => (now = Date.now()), 1000);
    return () => {
      clearInterval(clock);
      un.then((f) => f());
    };
  });

  async function turnOn() {
    if (!app.settings) return;
    starting = true;
    app.settings.vd.enabled = true;
    await app.saveNow();
    // the service starts in the background; vd-changed arrives when it's up
    setTimeout(async () => {
      await load();
      starting = false;
      loadChecks();
      loadDisplays();
    }, 1500);
  }

  async function restart() {
    starting = true;
    await app.attempt(() => api.vdRestart(), "Virtual Desktop restarted");
    starting = false;
    await load();
  }

  async function addDevice() {
    const r = await app.attempt(() => api.vdPairStart());
    if (r) load();
  }
  async function cancelPairing() {
    await api.vdPairCancel().catch(() => {});
    load();
  }
  async function decide(r: VdRequest, accept: boolean) {
    await app.attempt(() => api.vdPairDecide(r.id, accept), accept ? `${r.name} can now connect` : undefined);
    load();
  }
  async function revoke(d: VdDevice) {
    if (!(await confirmAsk(`Remove ${d.name}? It is disconnected now and has to be paired again to connect.`, "Remove"))) return;
    await app.attempt(() => api.vdDeviceRevoke(d.id), `${d.name} removed`);
  }
  async function disconnect(id: string) {
    await app.attempt(() => api.vdDeviceDisconnect(id));
  }
  function startRename(d: VdDevice) {
    renaming = d.id;
    renameText = d.name;
  }
  async function saveRename() {
    if (!renaming) return;
    const id = renaming;
    renaming = null;
    await app.attempt(() => api.vdDeviceRename(id, renameText));
  }
  async function viewDecide(r: VdViewRequest, d: "once" | "always" | "decline") {
    const msg = d === "decline" ? undefined : d === "always" ? `${r.name} can view the screen from now on` : `${r.name} can view the screen`;
    await app.attempt(() => api.vdViewDecide(r.id, d), msg);
    load();
  }
  async function allowView(id: string, allow: boolean) {
    await app.attempt(() => api.vdDeviceAllowView(id, allow));
  }
  async function allowInput(id: string, allow: boolean) {
    await app.attempt(() => api.vdDeviceAllowInput(id, allow));
  }
  async function forgetInput() {
    await app.attempt(() => api.vdInputForget(), "Remote control ended; KDE asks again next time");
    load();
  }
  async function stopMirror(conn?: number) {
    await app.attempt(() => api.vdMirrorStop(conn), conn == null ? "Screen sharing stopped" : undefined);
  }
  async function stopSession(s: VdSession) {
    await app.attempt(() => api.vdSessionStop(s.id), s.kind === "extend" ? `${s.device_name}'s extra display removed` : "Screen sharing stopped");
  }
  async function sessionQuality(s: VdSession, preset: string) {
    await app.attempt(() => api.vdMirrorQuality({ preset } as VdQuality, s.id));
  }
  async function forgetSource(virtualScreen = false) {
    await app.attempt(() => api.vdMirrorForgetSource(virtualScreen), virtualScreen ? "The next extra display asks again" : "The next session asks which screen to share");
  }

  // ---------- extra displays ----------
  const SIDES = [
    { id: "right", label: "Right of" },
    { id: "left", label: "Left of" },
    { id: "above", label: "Above" },
    { id: "below", label: "Below" },
  ] as const;
  const SCALES = [0, 1, 1.25, 1.5, 1.75, 2, 2.5, 3];
  const scaleName = (v: number) => (v ? `${Math.round(v * 100)}%` : "Automatic (device's own)");
  let selOutput = $state<string | null>(null);
  let placing = $state(false);
  const deviceById = (id: string | null) => devices.find((d) => d.id === id) ?? null;
  const sessionOfOutput = (name: string) => extendSessions.find((s) => s.output === name) ?? null;
  const sel = $derived(selOutput ? sessionOfOutput(selOutput) : null);
  const selDev = $derived(sel ? deviceById(sel.device) : null);
  async function setPlacement(deviceId: string, change: Partial<VdPlacement>) {
    const d = deviceById(deviceId);
    if (!d) return;
    const p = { ...d.placement, ...change } as VdPlacement;
    placing = true;
    await app.attempt(() => api.vdDevicePlacement(deviceId, p));
    placing = false;
    await load();
    loadDisplays();
  }
  // re-read the arrangement when an extra display comes or goes
  let outputsKey = "";
  $effect(() => {
    const k = extendSessions.map((s) => s.output ?? "").join("|");
    if (k !== outputsKey) {
      outputsKey = k;
      if (active && vs?.running) setTimeout(loadDisplays, 600);
    }
  });

  // ---------- layouts ----------
  let layoutName = $state("");
  let building = $state(false);
  let draft = $state<Record<string, { mode: "" | "mirror" | "extend"; preset: string }>>({});
  let renamingLayout = $state<string | null>(null);
  let layoutRenameText = $state("");
  function startBuild() {
    building = true;
    layoutName = "";
    draft = Object.fromEntries(devices.map((d) => [d.id, { mode: "", preset: "" }]));
  }
  async function saveLayout(fromRunning: boolean) {
    let entries: VdLayoutEntry[] | undefined;
    if (!fromRunning) {
      entries = devices
        .filter((d) => draft[d.id]?.mode)
        .map((d) => ({ device: d.id, mode: draft[d.id].mode as "mirror" | "extend", quality: { preset: draft[d.id].preset }, placement: d.placement }));
    }
    const name = layoutName.trim() || (fromRunning ? `Layout ${layouts.length + 1}` : "");
    const l = await app.attempt(() => api.vdLayoutSave(name, entries), "Layout saved");
    if (l) {
      building = false;
      layoutName = "";
    }
  }
  async function applyLayout(l: VdLayout) {
    const n = await app.attempt(() => api.vdLayoutApply(l.id));
    if (n != null) app.toast(n === l.entries.length ? `${l.name} applied` : `${l.name} applied: ${n} of ${l.entries.length} devices online, the rest start when they connect`);
  }
  async function stopLayout() {
    await app.attempt(() => api.vdLayoutStop(), "Layout stopped");
  }
  async function deleteLayout(l: VdLayout) {
    if (!(await confirmAsk(`Delete the layout ${l.name}?`, "Delete"))) return;
    await app.attempt(() => api.vdLayoutDelete(l.id), "Layout deleted");
  }
  async function saveLayoutRename() {
    if (!renamingLayout) return;
    const id = renamingLayout;
    renamingLayout = null;
    await app.attempt(() => api.vdLayoutRename(id, layoutRenameText));
  }
  function entryLine(e: VdLayoutEntry) {
    const d = deviceById(e.device);
    const what = e.mode === "extend" ? `extra display, ${SIDES.find((x) => x.id === e.placement.side)?.label.toLowerCase() ?? "right of"} ${e.placement.relative_to || "the main screen"}` : "shows the screen";
    return `${d?.name ?? "Removed device"}: ${what}${e.quality.preset ? ` · ${presetName(e.quality.preset)}` : ""}`;
  }
  async function loadEncoders(fresh = false) {
    if (!vs?.running) return;
    probing = true;
    encoders = await api.vdEncoders(fresh).catch(() => encoders);
    probing = false;
  }
  $effect(() => {
    if (active && tab === "streaming" && !encoders && vs?.running) loadEncoders();
  });
  const mbit = (k: number) => (k >= 1000 ? `${(k / 1000).toFixed(1)} Mbit/s` : `${Math.round(k)} kbit/s`);

  async function copy(text: string) {
    await app.attempt(() => api.clipCopyText(text), "Copied");
  }

  // ---------- helpers ----------
  function formIcon(form: string | undefined) {
    return ({ phone: "Smartphone", tablet: "Tablet", desktop: "Laptop", headset: "Headset" } as Record<string, string>)[form ?? ""] ?? "MonitorSmartphone";
  }
  function secondsLeft(ts: number) {
    return Math.max(0, Math.round((ts - now) / 1000));
  }
  function since(ts: number) {
    const s = Math.max(0, Math.round((now - ts) / 1000));
    return s < 60 ? `${s} s` : duration(s);
  }
  const svgData = (svg: string) => `data:image/svg+xml;base64,${btoa(unescape(encodeURIComponent(svg)))}`;
  const check = (c: string) => `${c.slice(0, 3)} ${c.slice(3)}`;
  function codecLine(caps: VdCaps | undefined) {
    const d = caps?.video?.decode;
    if (!d) return "not reported";
    const one = (k: string, label: string) => {
      const r = d[k];
      if (!r) return null;
      const ok = r.webcodecs === true || r.smooth === true;
      return ok ? `${label}${r.power_efficient ? " (hw)" : ""}` : null;
    };
    return [one("h264", "H.264"), one("hevc", "HEVC"), one("av1", "AV1"), one("vp9", "VP9")].filter(Boolean).join(", ") || "none";
  }
  function screenLine(c: VdCaps | undefined) {
    const s = c?.screen;
    if (!s) return "not reported";
    return `${s.width}×${s.height}${c?.display?.refresh_hz ? ` · ${c.display.refresh_hz} Hz` : ""}`;
  }
  function inputLine(c: VdCaps | undefined) {
    const i = c?.input;
    if (!i) return "not reported";
    const parts = [];
    if (i.touch_points > 0) parts.push(i.touch_points > 1 ? `multi-touch (${i.touch_points})` : "touch");
    if (i.pointer === "fine") parts.push("mouse/trackpad");
    if (i.gamepad) parts.push("gamepads");
    return parts.join(", ") || "none reported";
  }

  // ---------- display arrangement ----------
  function logical(o: VdOutput) {
    const rotated = o.rotation === 2 || o.rotation === 8;
    const w = Math.round((rotated ? o.height : o.width) / (o.scale || 1));
    const h = Math.round((rotated ? o.width : o.height) / (o.scale || 1));
    return { x: o.x, y: o.y, w, h };
  }
  const shown = $derived((displays?.outputs ?? []).filter((o) => o.enabled && o.connected && o.width > 0));
  const box = $derived.by(() => {
    if (!shown.length) return null;
    const r = shown.map(logical);
    const minX = Math.min(...r.map((o) => o.x));
    const minY = Math.min(...r.map((o) => o.y));
    const maxX = Math.max(...r.map((o) => o.x + o.w));
    const maxY = Math.max(...r.map((o) => o.y + o.h));
    return { minX, minY, w: maxX - minX, h: maxY - minY };
  });
  function rectStyle(o: VdOutput) {
    if (!box) return "";
    const l = logical(o);
    const pct = (v: number, of: number) => `${((v / of) * 100).toFixed(3)}%`;
    return `left:${pct(l.x - box.minX, box.w)};top:${pct(l.y - box.minY, box.h)};width:${pct(l.w, box.w)};height:${pct(l.h, box.h)}`;
  }
  const rotName = (r: number) => ({ 1: "Normal", 2: "Left", 4: "Upside down", 8: "Right" })[r] ?? "Normal";

  const stateIcon = (s: string) => ({ ok: "CircleCheck", warn: "CircleAlert", missing: "CircleX", info: "Info" })[s] ?? "Info";
</script>

<div class="page">
  <div class="page-head">
    <h1>Virtual Desktop</h1>
    <span class="muted small ellipsis grow">
      {#if !vds?.enabled}Off
      {:else if st?.listening}{st.host_name} · port {st.config.port} · {online} of {devices.length} device{devices.length === 1 ? "" : "s"} online
      {:else if vs && !vs.running}Service not running
      {:else}Starting…{/if}
    </span>
    {#if vds?.enabled && st?.listening}
      <button class="primary" onclick={addDevice} disabled={!!pairing}><Icon name="QrCode" size={16} /> Add device</button>
    {/if}
  </div>

  {#if vds?.enabled}
    <div class="tabs" role="tablist">
      {#each TABS as t}
        <button class="ghost tab" class:current={tab === t.id} role="tab" aria-selected={tab === t.id} onclick={() => (tab = t.id)}>
          <Icon name={t.icon} size={15} /> {t.label}
        </button>
      {/each}
    </div>
  {/if}

  <div class="page-body">
    {#if vds && !vds.enabled}
      <div class="empty intro">
        <Icon name="MonitorSmartphone" size={40} />
        <div class="big">Use your phone, tablet or another computer with this one</div>
        <p>Pair devices on your network with a QR code. Paired devices connect from their web browser, no app store needed,
          and can show this computer's screen or become an extra display next to your monitors. Using this computer from the device arrives in a later NEXUS update.</p>
        <p class="small">Turning it on starts a small background service and opens port {vds.port} on your local network.
          Only devices you approve here can connect.</p>
        <button class="primary" onclick={turnOn} disabled={starting}><Icon name="Power" size={16} /> {starting ? "Starting…" : "Turn on Virtual Desktop"}</button>
      </div>
    {:else if vs && vs.enabled && !vs.running && !starting}
      <div class="card warn-card">
        <div class="row"><Icon name="CircleAlert" /><strong class="grow">The Virtual Desktop service isn't running</strong>
          <button onclick={restart}><Icon name="RotateCcw" size={16} /> Start it</button></div>
        {#if vs.error}<p class="muted small selectable">{vs.error}</p>{/if}
      </div>
    {:else if st}
      {#if st.listen_error}
        <div class="card warn-card"><div class="row"><Icon name="CircleAlert" /><span class="grow">{st.listen_error}</span>
          <button onclick={() => (tab = "settings")}>Settings</button></div></div>
      {/if}

      {#each requests as r (r.id)}
        <div class="card request">
          <div class="row">
            <div class="dev-icon big"><Icon name={formIcon(r.form)} size={26} /></div>
            <div class="grow col tight">
              <strong class="ellipsis">{r.name} wants to connect</strong>
              <span class="muted small ellipsis">{r.platform || "Unknown platform"}{r.caps?.browser ? ` · ${r.caps.browser}` : ""} · {r.address} · answer within {secondsLeft(r.expires_at)} s</span>
              <span class="small">Only allow it if the device shows <b class="check-inline">{check(r.check)}</b></span>
            </div>
            <button onclick={() => decide(r, false)}><Icon name="X" size={16} /> Decline</button>
            <button class="primary" onclick={() => decide(r, true)}><Icon name="Check" size={16} /> Allow</button>
          </div>
        </div>
      {/each}

      {#each viewRequests as r (r.id)}
        <div class="card request">
          <div class="row">
            <div class="dev-icon big"><Icon name="Monitor" size={26} /></div>
            <div class="grow col tight">
              <strong class="ellipsis">{r.mode === "extend" ? `${r.name} wants to be an extra display` : `${r.name} wants to see your screen`}</strong>
              <span class="muted small ellipsis">{r.platform || "Unknown platform"} · {r.address} · answer within {secondsLeft(r.expires_at)} s</span>
              <span class="small muted">{r.mode === "extend"
                ? (st.virtual_remembered ? "KWin adds a new display for it; windows can be moved onto it." : "KWin adds a new display for it. The first time, choose \"Share virtual screen\" in KDE's dialog.")
                : (st.source_remembered ? "It sees the screen you chose last time." : "The first time, KDE asks you which screen to share.")}</span>
            </div>
            <button onclick={() => viewDecide(r, "decline")}><Icon name="X" size={16} /> Decline</button>
            <button onclick={() => viewDecide(r, "always")} title="Don't ask again for this device">Always allow</button>
            <button class="primary" onclick={() => viewDecide(r, "once")}><Icon name="Check" size={16} /> Allow</button>
          </div>
        </div>
      {/each}

      {#if sessions.length && tab !== "sessions"}
        <div class="card mirror-strip">
          <div class="row">
            <Icon name="Video" size={18} class="ok-text" />
            <span class="grow small">{[
                mirror ? (mirror.state === "starting" ? "Starting screen sharing…" : mirror.viewers ? `Sharing your screen with ${mirror.viewers} device${mirror.viewers === 1 ? "" : "s"}` : "Screen capture idle, stops in a moment") : null,
                extendSessions.length ? `${extendSessions.length} extra display${extendSessions.length === 1 ? "" : "s"} (${extendSessions.map((x) => x.device_name).join(", ")})` : null,
              ].filter(Boolean).join(" · ")}
              {#if activeLayout} · layout <b>{activeLayout.name}</b>{/if}
              {#if sessions.some((x) => x.source_kind === "test")} · <b class="warn-text">test pattern, not your screen</b>{/if}</span>
            <button class="small" onclick={() => (tab = "sessions")}>Details</button>
            <button class="small danger" onclick={() => stopMirror()}><Icon name="Square" size={14} /> Stop all</button>
          </div>
        </div>
      {/if}

      {#if pairing}
        <div class="overlay" role="presentation" onclick={(e) => e.target === e.currentTarget && cancelPairing()}>
          <div class="card pair" role="dialog" aria-label="Add device">
            <div class="row"><h2 class="grow">Add a device</h2><button class="ghost icon" title="Close" onclick={cancelPairing}><Icon name="X" /></button></div>
            <div class="pair-body">
              {#if pairing.qr_svg}<img class="qr" src={svgData(pairing.qr_svg)} alt="QR code for pairing" width="240" height="240" />{/if}
              <div class="col">
                <p>Scan this with the device's camera. It opens NEXUS Virtual Desktop in the browser.</p>
                <p class="muted small">Or open this address on the device and type the code:</p>
                {#each pairing.urls.slice(0, 3) as u}
                  <button class="link-row" title="Copy" onclick={() => copy(u.replace(/#.*/, ""))}><code class="selectable">{u.replace(/#.*/, "")}</code></button>
                {/each}
                <div class="code selectable">{pairing.display_code}</div>
                <p class="muted small">The code works once and ends in {secondsLeft(pairing.expires_at)} s. You'll be asked to allow the device here.</p>
                <p class="muted small">The browser warns about the certificate until the device trusts this computer; the page explains how.</p>
              </div>
            </div>
          </div>
        </div>
      {/if}

      {#if tab === "overview"}
        <div class="tiles">
          <div class="card tile"><span class="muted small">Host</span><b>{st.listening ? "Listening" : "Not listening"}</b>
            <span class="muted small ellipsis">{st.addresses[0]?.ip ?? "no network address"}:{st.config.port}</span></div>
          <div class="card tile"><span class="muted small">Devices</span><b>{online} online</b><span class="muted small">{devices.length} paired</span></div>
          <div class="card tile"><span class="muted small">Connections</span><b>{conns.length}</b>
            <span class="muted small">{conns.some((c) => c.rtt_avg_ms != null) ? `round trip ${Math.min(...conns.filter((c) => c.rtt_avg_ms != null).map((c) => c.rtt_avg_ms!)).toFixed(1)} ms best` : "none measured"}</span></div>
          <div class="card tile"><span class="muted small">Displays</span><b>{shown.length || "–"}</b>
            <span class="muted small">{shown.filter((o) => o.kind === "virtual").length} virtual</span></div>
        </div>

        <div class="cols">
          <div class="col">
            <div class="card">
              <div class="row"><h2 class="grow">Devices</h2><button class="ghost small" onclick={() => (tab = "devices")}>Manage</button></div>
              {#if !devices.length}
                <div class="small-empty">
                  <Icon name="QrCode" size={24} />
                  <div>No devices yet. Press <b>Add device</b> and scan the QR code with a phone or tablet on the same network.</div>
                </div>
              {/if}
              {#each devices as d (d.id)}
                <div class="row dev-row">
                  <div class="dev-icon"><Icon name={formIcon(d.form)} size={18} /></div>
                  <div class="grow col tight"><span class="ellipsis">{d.name}</span>
                    <span class="muted small ellipsis">{d.platform}{d.caps?.browser ? ` · ${d.caps.browser}` : ""}</span></div>
                  <span class="dot" class:ok={d.online}></span><span class="small muted">{d.online ? "Online" : `Seen ${ago(d.last_seen / 1000)}`}</span>
                </div>
              {/each}
            </div>
            <div class="card">
              <h2>What works now</h2>
              <ul class="phases small">
                <li><Icon name="CircleCheck" size={15} class="ok-text" /> Pairing with QR code or typed code, approval here, encrypted connection, removing devices</li>
                <li><Icon name="CircleCheck" size={15} class="ok-text" /> Live connection status and measured round-trip time</li>
                <li><Icon name="CircleCheck" size={15} class="ok-text" /> Screen mirroring to the device's browser, with quality presets, adaptive bitrate and live statistics (press Show screen on the device)</li>
                <li><Icon name="CircleCheck" size={15} class="ok-text" /> Devices as real extra displays (KWin virtual outputs), placed next to your monitors (press Use as extra display on the device)</li>
                <li><Icon name="CircleCheck" size={15} class="ok-text" /> Several devices at once, saved layouts that start by themselves when their devices connect</li>
                <li><Icon name="CircleCheck" size={15} class="ok-text" /> Using this computer from the device: touch, Apple Pencil, mouse or trackpad, hardware and on-screen keyboard (allow it per device, then press Control on the device)</li>
                <li><Icon name="Clock" size={15} /> Native iPhone, iPad and Android apps, Quest headset: not built yet</li>
              </ul>
            </div>
          </div>
          <div class="card">
            <div class="row"><h2 class="grow">This computer</h2>
              <button class="ghost small" onclick={loadChecks} disabled={checking}><Icon name={checking ? "LoaderCircle" : "RefreshCw"} size={14} class={checking ? "spin" : ""} /> Check again</button></div>
            {#if !checks}<p class="muted small">Checking…</p>{/if}
            {#each checks ?? [] as c (c.id)}
              <div class="check-item">
                <Icon name={stateIcon(c.state)} size={16} class={c.state === "ok" ? "ok-text" : c.state === "missing" ? "danger-text" : c.state === "warn" ? "warn-text" : "muted"} />
                <div class="col tight"><span>{c.label}</span><span class="muted small selectable">{c.detail}</span></div>
              </div>
            {/each}
            {#if st.mdns.error}<p class="small warn-text">{st.mdns.error}</p>{/if}
          </div>
        </div>
      {:else if tab === "displays"}
        <div class="card">
          <div class="row"><h2 class="grow">Arrangement</h2>
            <span class="badge">Physical</span><span class="badge accent">Virtual</span>
            <button class="ghost small" onclick={loadDisplays}><Icon name="RefreshCw" size={14} /> Refresh</button></div>
          {#if displays?.error}
            <p class="muted">{displays.error}</p>
          {:else if !box}
            <p class="muted">{displays ? "No active displays reported." : "Reading the display layout…"}</p>
          {:else}
            <div class="arrange" style={`aspect-ratio: ${box.w} / ${box.h}`}>
              {#each shown as o (o.id)}
                {@const xs = sessionOfOutput(o.name)}
                {#if xs}
                  <button class="screen virtual mine" class:sel={selOutput === o.name} style={rectStyle(o)} title={`${xs.device_name}: ${o.name} at ${o.x},${o.y}. Click to move it.`} onclick={() => (selOutput = selOutput === o.name ? null : o.name)}>
                    <b class="ellipsis">{xs.device_name}</b>
                    <span class="small">{o.width}×{o.height} · {Math.round(o.scale * 100)}%</span>
                  </button>
                {:else}
                  <div class="screen" class:virtual={o.kind === "virtual"} style={rectStyle(o)} title={`${o.name} at ${o.x},${o.y}`}>
                    <b>{o.name}</b>
                    <span class="small">{o.width}×{o.height}{o.refresh ? ` · ${Math.round(o.refresh)} Hz` : ""}</span>
                    {#if o.primary}<span class="small">Primary</span>{/if}
                  </div>
                {/if}
              {/each}
            </div>
          {/if}
          {#if sel && selDev}
            <div class="place-panel">
              <b class="grow">Place {sel.device_name}'s display</b>
              <select value={selDev.placement.side} disabled={placing} onchange={(e) => setPlacement(selDev.id, { side: e.currentTarget.value as VdPlacement["side"] })}>
                {#each SIDES as x}<option value={x.id}>{x.label}</option>{/each}
              </select>
              <select value={selDev.placement.relative_to} disabled={placing} onchange={(e) => setPlacement(selDev.id, { relative_to: e.currentTarget.value })}>
                <option value="">the main screen</option>
                {#each shown.filter((o) => o.name !== selOutput) as o}<option value={o.name}>{sessionOfOutput(o.name)?.device_name ?? o.name}</option>{/each}
              </select>
              <label class="row small">Scale
                <select value={selDev.placement.scale} disabled={placing} onchange={(e) => setPlacement(selDev.id, { scale: Number(e.currentTarget.value) })}>
                  {#each SCALES as v}<option value={v}>{scaleName(v)}</option>{/each}
                </select></label>
            </div>
          {/if}
          <p class="muted small">From KScreen ({displays?.source || "kscreen-doctor"}), as KWin sees it. Dashed outlines are virtual displays; the ones NEXUS made for your devices can be clicked and moved here, and NEXUS remembers the place for next time.
            Your real monitors are arranged in System Settings → Display Configuration. A NEXUS display is always its own screen: if it is set to "Replica of" or turned off there, NEXUS undoes that the next time it places it.</p>
          {#if plasmaOld}<p class="small warn-text">Plasma {st.plasma}: KWin makes every virtual display 1920×1080 whatever the device's size, so devices show it letterboxed. Plasma 6.8 sizes it to the device.</p>{/if}
        </div>
        {#if displays?.outputs.length}
          <div class="card">
            <table class="table small">
              <thead><tr><th>Name</th><th>Type</th><th>Mode</th><th>Scale</th><th>Rotation</th><th>Position</th><th>State</th></tr></thead>
              <tbody>
                {#each displays.outputs as o (o.id)}
                  <tr>
                    <td>{o.name}{o.primary ? " ★" : ""}</td>
                    <td><span class="badge" class:accent={o.kind === "virtual"}>{o.kind === "virtual" ? "Virtual" : "Physical"}</span></td>
                    <td>{o.width ? `${o.width}×${o.height}${o.refresh ? ` @ ${o.refresh.toFixed(o.refresh % 1 ? 2 : 0)} Hz` : ""}` : "–"}</td>
                    <td>{o.scale}</td><td>{rotName(o.rotation)}</td><td>{o.x}, {o.y}</td>
                    <td>{!o.connected ? "Disconnected" : o.enabled ? "On" : "Off"}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {/if}
      {:else if tab === "devices"}
        {#if !devices.length}
          <div class="empty"><Icon name="Smartphone" size={30} /><div class="big">No paired devices</div>
            <p>Press Add device, then scan the QR code with the phone, tablet or computer you want to use.</p></div>
        {/if}
        <div class="dev-grid">
          {#each devices as d (d.id)}
            <div class="card device">
              <div class="row">
                <div class="dev-icon big"><Icon name={formIcon(d.form)} size={24} /></div>
                <div class="grow col tight">
                  {#if renaming === d.id}
                    <input type="text" bind:value={renameText} maxlength="60" onkeydown={(e) => { if (e.key === "Enter") saveRename(); if (e.key === "Escape") renaming = null; }} />
                  {:else}
                    <strong class="ellipsis">{d.name}</strong>
                  {/if}
                  <span class="muted small ellipsis">{d.platform || "Unknown"}{d.caps?.browser ? ` · ${d.caps.browser}` : ""} · {d.form || "unknown type"}</span>
                </div>
                <span class="dot" class:ok={d.online} title={d.online ? "Online" : "Offline"}></span>
              </div>
              <dl class="facts small">
                <dt>Status</dt><dd>{d.online ? "Connected" : `Last seen ${ago(d.last_seen / 1000)}`}</dd>
                <dt>Address</dt><dd>{d.last_address || "–"}</dd>
                <dt>Screen</dt><dd>{screenLine(d.caps)}</dd>
                <dt>Input</dt><dd>{inputLine(d.caps)}</dd>
                <dt>Video</dt><dd>{codecLine(d.caps)}</dd>
                {#if d.caps?.battery}<dt>Battery</dt><dd>{d.caps.battery.level}%{d.caps.battery.charging ? ", charging" : ""}</dd>{/if}
                {#if d.caps?.network?.effective_type}<dt>Network</dt><dd>{d.caps.network.type ?? ""} {d.caps.network.effective_type}</dd>{/if}
                <dt>Paired</dt><dd>{new Date(d.paired_at).toLocaleDateString()}</dd>
                <dt>Display</dt><dd>{d.display ? `Extra display (${d.display})` : "None now"}</dd>
                <dt>Placed</dt><dd>
                  <select class="mini" value={d.placement.side} onchange={(e) => setPlacement(d.id, { side: e.currentTarget.value as VdPlacement["side"] })}>
                    {#each SIDES as x}<option value={x.id}>{x.label}</option>{/each}
                  </select>
                  {d.placement.relative_to || "the main screen"} ·
                  <select class="mini" value={d.placement.scale} onchange={(e) => setPlacement(d.id, { scale: Number(e.currentTarget.value) })}>
                    {#each SCALES as v}<option value={v}>{v ? `${Math.round(v * 100)}%` : "auto scale"}</option>{/each}
                  </select></dd>
              </dl>
              <label class="check small"><input type="checkbox" checked={d.allow_view} onchange={(e) => allowView(d.id, e.currentTarget.checked)} /> Can view the screen or be an extra display without asking</label>
              <label class="check small"><input type="checkbox" checked={d.allow_input} onchange={(e) => allowInput(d.id, e.currentTarget.checked)} /> Can control this computer (touch, mouse, keyboard) while it shows a screen{st.input?.conns?.some((c) => conns.some((x) => x.id === c && x.device === d.id)) ? " · controlling now" : ""}</label>
              <p class="muted tiny-note">Details are reported by the device's browser.</p>
              <div class="row wrap">
                {#if renaming === d.id}
                  <button class="primary small" onclick={saveRename}>Save</button><button class="small" onclick={() => (renaming = null)}>Cancel</button>
                {:else}
                  <button class="small" onclick={() => startRename(d)}><Icon name="Pencil" size={14} /> Rename</button>
                {/if}
                {#if d.online}<button class="small" onclick={() => disconnect(d.id)}><Icon name="Unplug" size={14} /> Disconnect</button>{/if}
                <button class="small" onclick={() => (openCaps = openCaps === d.id ? null : d.id)}><Icon name="Info" size={14} /> Capabilities</button>
                <span class="grow"></span>
                <button class="small danger" onclick={() => revoke(d)}><Icon name="Trash2" size={14} /> Remove</button>
              </div>
              {#if openCaps === d.id}<pre class="caps selectable">{JSON.stringify(d.caps, null, 2)}</pre>{/if}
            </div>
          {/each}
        </div>
      {:else if tab === "sessions"}
        <div class="card">
          <h2>Connections</h2>
          {#if !conns.length}<p class="muted">No device is connected right now.</p>{/if}
          {#if conns.length}
            <table class="table small">
              <thead><tr><th>Device</th><th>State</th><th>Address</th><th>Connected for</th><th>Round trip</th><th>Average</th><th></th></tr></thead>
              <tbody>
                {#each conns as c (c.id)}
                  <tr>
                    <td>{c.name || "Unknown"}{c.platform ? ` (${c.platform})` : ""}</td>
                    <td>{({ hello: "Not signed in", pairing: "Waiting for approval", authenticated: "Paired" } as Record<string, string>)[c.state] ?? c.state}</td>
                    <td>{c.address}</td>
                    <td>{since(c.since)}</td>
                    <td>{c.rtt_ms != null ? `${c.rtt_ms} ms` : "–"}</td>
                    <td>{c.rtt_avg_ms != null ? `${c.rtt_avg_ms} ms` : "–"}</td>
                    <td><button class="ghost small" onclick={() => disconnect(String(c.id))} title="Close this connection"><Icon name="Unplug" size={14} /></button></td>
                  </tr>
                {/each}
              </tbody>
            </table>
          {/if}
          <p class="muted small">Round trip is measured by this computer every 2 seconds over the encrypted connection. A device that drops off reconnects by itself.</p>
        </div>
        {#if st.mirror_error}<p class="small warn-text selectable">Last session that failed: {st.mirror_error}</p>{/if}
        {#if !sessions.length}
          <div class="card"><h2>Screen sessions</h2>
            <p class="muted">Nothing is shared right now. On a paired device, press <b>Show screen</b> or <b>Use as extra display</b>, or apply a layout.</p></div>
        {/if}
        {#each sessions as m (m.id)}
          {@const vw = viewersOf(m.id)}
          <div class="card session">
            <div class="row"><Icon name={m.kind === "extend" ? "MonitorUp" : "Monitor"} size={18} />
              <h2 class="grow">{m.kind === "extend" ? `Extra display for ${m.device_name}` : "Screen mirroring"}</h2>
              <select value={m.preset} onchange={(e) => sessionQuality(m, e.currentTarget.value)} title={m.kind === "extend" ? "Quality of this display's stream (its size stays the device's)" : "Quality for every viewing device"}>
                {#each PRESETS as p}<option value={p.id}>{p.label}</option>{/each}
                {#if m.preset === "custom"}<option value="custom">Custom (set on the device)</option>{/if}
              </select>
              <button class="danger" onclick={() => stopSession(m)}><Icon name="Square" size={14} /> {m.kind === "extend" ? "Remove display" : "Stop sharing"}</button>
            </div>
            {#if m.source_kind === "test"}<p class="small warn-text">NEXUS_VD_TEST_SOURCE is set, so devices see a test pattern, not your screen.</p>{/if}
            <div class="tiles">
              <div class="card tile"><span class="muted small">State</span><b>{({ starting: "Starting", running: m.kind === "extend" ? "Showing" : "Sharing", idle: "Idle" } as Record<string, string>)[m.state]}</b>
                <span class="muted small ellipsis" title={m.output ?? m.source}>{m.kind === "extend" ? (m.output ?? "Waiting for KWin's new display") : (m.source || "Waiting for the screen-sharing dialog")}</span></div>
              <div class="card tile"><span class="muted small">Picture</span><b>{m.width ? `${m.width}×${m.height}` : "–"}</b>
                <span class="muted small">{presetName(m.preset)} · up to {m.fps} fps</span></div>
              <div class="card tile"><span class="muted small">Frames</span><b>{m.measured_fps} fps</b>
                <span class="muted small">{m.frames} encoded</span></div>
              <div class="card tile"><span class="muted small">Bitrate</span><b>{mbit(m.measured_kbps)}</b>
                <span class="muted small">set {mbit(m.bitrate_kbps)}{m.bitrate_kbps < m.target_kbps ? ` (lowered from ${mbit(m.target_kbps)})` : ""}</span></div>
              <div class="card tile"><span class="muted small">Encoder</span><b>{m.encode_ms ? `${m.encode_ms.toFixed(1)} ms` : "–"}</b>
                <span class="muted small ellipsis" title={m.encoder}>{m.encoder}</span></div>
            </div>
            {#if vw.length}
              <table class="table small">
                <thead><tr><th>Device</th><th>State</th><th>Sent</th><th>Shown on device</th><th>Decode / on screen</th><th>Round trip</th><th>Skipped</th><th></th></tr></thead>
                <tbody>
                  {#each vw as c (c.id)}
                    {@const v = c.mirror!}
                    <tr>
                      <td>{c.name}</td>
                      <td>{v.state === "streaming" ? `${m.kind === "extend" ? "Showing" : "Watching"} ${since(v.since)}` : "Starting"}</td>
                      <td>{v.sent_fps} fps · {mbit(v.sent_kbps)}</td>
                      <td>{v.client.fps ? `${v.client.fps} fps · ${v.client.width}×${v.client.height}` : "–"}</td>
                      <td>{v.client.fps ? `${v.client.decode_ms} / ${v.client.display_ms} ms` : "–"}</td>
                      <td>{c.rtt_avg_ms != null ? `${c.rtt_avg_ms} ms` : "–"}</td>
                      <td>{v.dropped} here · {v.client.dropped} on device</td>
                      <td><button class="ghost small" title="Stop on this device" onclick={() => stopMirror(c.id)}><Icon name="X" size={14} /> Stop</button></td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            {/if}
            {#if m.viewers === 0}<p class="muted small">Nobody is watching; it stops after 30 seconds{m.kind === "extend" ? " and the display is removed (windows on it move back)" : ""}.</p>{/if}
          </div>
        {/each}
        {#if sessions.length}
          <p class="muted small">Every device that shows the screen watches the same stream, so a quality change there applies to all of them. Each extra display has its own stream at the device's size.
            "Skipped" counts frames left out because the network or device couldn't keep up; the stream then jumps to the newest picture instead of falling behind.</p>
        {/if}
      {:else if tab === "layouts"}
        <div class="card">
          <div class="row"><h2 class="grow">Layouts</h2>
            {#if activeLayout}<button onclick={stopLayout}><Icon name="Square" size={14} /> Stop {activeLayout.name}</button>{/if}
            <button onclick={startBuild} disabled={!devices.length}><Icon name="Plus" size={14} /> New layout</button>
            <button class="primary" onclick={() => saveLayout(true)} disabled={!sessions.length} title="Save which devices show the screen or are extra displays right now">Save what runs now</button>
          </div>
          <p class="muted small">A layout remembers which device shows the screen and which is an extra display, where each display sits and how it streams. Applying it starts the devices that are connected and stops the others; devices that connect later start by themselves while it is active.</p>
          {#if !layouts.length && !building}<p class="muted">No layouts yet.</p>{/if}
          {#each layouts as l (l.id)}
            <div class="layout" class:on={l.id === st.active_layout}>
              <div class="row">
                <Icon name="Layers" size={16} />
                {#if renamingLayout === l.id}
                  <input type="text" class="grow" bind:value={layoutRenameText} maxlength="60" onkeydown={(e) => { if (e.key === "Enter") saveLayoutRename(); if (e.key === "Escape") renamingLayout = null; }} />
                  <button class="small primary" onclick={saveLayoutRename}>Save</button>
                {:else}
                  <b class="grow ellipsis">{l.name}{l.id === st.active_layout ? " · active" : ""}</b>
                  <button class="small" onclick={() => { renamingLayout = l.id; layoutRenameText = l.name; }}><Icon name="Pencil" size={14} /></button>
                {/if}
                <button class="small danger" onclick={() => deleteLayout(l)}><Icon name="Trash2" size={14} /></button>
                <button class="small primary" onclick={() => applyLayout(l)}><Icon name="Play" size={14} /> Apply</button>
              </div>
              <ul class="plain small muted">
                {#each l.entries as e}<li>{entryLine(e)}{deviceById(e.device)?.online ? "" : " (offline)"}</li>{/each}
              </ul>
            </div>
          {/each}
        </div>
        {#if building}
          <div class="card form-card">
            <h2>New layout</h2>
            <label class="field"><span>Name</span><input type="text" bind:value={layoutName} maxlength="60" placeholder="Desk with iPad" /></label>
            <table class="table small">
              <thead><tr><th>Device</th><th>Role</th><th>Quality</th><th>Where (extra display)</th></tr></thead>
              <tbody>
                {#each devices as d (d.id)}
                  <tr>
                    <td>{d.name}</td>
                    <td><select bind:value={draft[d.id].mode}><option value="">Not in this layout</option><option value="mirror">Shows the screen</option><option value="extend">Extra display</option></select></td>
                    <td><select bind:value={draft[d.id].preset} disabled={!draft[d.id].mode}><option value="">Computer's default</option>{#each PRESETS as p}<option value={p.id}>{p.label}</option>{/each}</select></td>
                    <td class="muted">{draft[d.id].mode === "extend" ? `${SIDES.find((x) => x.id === d.placement.side)?.label} ${d.placement.relative_to || "the main screen"} (change it in Devices)` : "–"}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
            <div class="row"><span class="grow"></span><button onclick={() => (building = false)}>Cancel</button>
              <button class="primary" onclick={() => saveLayout(false)} disabled={!layoutName.trim() || !Object.values(draft).some((x) => x.mode)}>Save layout</button></div>
          </div>
        {/if}
      {:else if tab === "streaming"}
        {#if app.settings}
          <div class="card form-card">
            <h2>Defaults</h2>
            <div class="form">
              <label class="field"><span>Quality when a device doesn't choose</span>
                <select bind:value={app.settings.vd.stream.preset} onchange={() => app.save(0)}>
                  {#each PRESETS as p}<option value={p.id}>{p.label} ({p.detail})</option>{/each}
                </select></label>
              <label class="field"><span>Video encoder</span>
                <select bind:value={app.settings.vd.stream.encoder} onchange={() => app.save(0)}>
                  <option value="auto">Automatic (graphics card if one works, else CPU)</option>
                  <option value="hardware">Graphics card only</option>
                  <option value="software">CPU only (x264)</option>
                </select></label>
              <label class="check"><input type="checkbox" bind:checked={app.settings.vd.stream.adaptive} onchange={() => app.save(0)} /> Adaptive quality: lower the bitrate while a device can't keep up, raise it again when it can</label>
            </div>
            <p class="muted small">Devices pick a preset (or custom size, frame rate and bitrate) before they start, and can change it while watching. Changes here apply to the next session.</p>
          </div>
        {/if}
        <div class="card">
          <div class="row"><h2 class="grow">H.264 encoders on this computer</h2>
            <button class="ghost small" onclick={() => loadEncoders(true)} disabled={probing}><Icon name={probing ? "LoaderCircle" : "RefreshCw"} size={14} class={probing ? "spin" : ""} /> Test again</button></div>
          {#if !encoders}<p class="muted small">{probing ? "Testing each encoder with a short clip…" : "Not tested yet."}</p>{/if}
          {#each encoders ?? [] as e (e.element)}
            <div class="check-item">
              <Icon name={e.works ? "CircleCheck" : "CircleX"} size={16} class={e.works ? "ok-text" : "muted"} />
              <div class="col tight"><span>{e.label} <span class="muted small">{e.element}</span></span><span class="muted small selectable">{e.detail}</span></div>
            </div>
          {/each}
        </div>
        <div class="card">
          <div class="row"><h2 class="grow">Remote control</h2>
            {#if st.input?.remembered || st.input?.state === "on"}<button class="small" onclick={forgetInput}>End and ask again next time</button>{/if}</div>
          <p class="small">{st.input?.state === "on"
            ? `On: ${st.input.conns.length} device${st.input.conns.length === 1 ? "" : "s"} controlling this computer (${st.input.devices.join(", ") || "no input devices yet"}).`
            : st.input?.state === "starting" ? "Starting: answer KDE's remote control dialog if it is open."
            : st.input?.state === "error" ? `Stopped: ${st.input.error}` : "Off: no device controls this computer."}</p>
          <p class="small muted">A device can control this computer only while it shows a screen, and only if you turned on "Can control this computer" for it under Devices. The first time, KDE asks whether NEXUS may control the input; NEXUS keeps that answer until you reset it here.
            Input goes through KDE's remote desktop portal and libei, the same route KDE's own remote desktop uses. Keys go by position, so your computer's keyboard layout applies; text from the iPad's on-screen keyboard is typed as on a US layout.</p>
        </div>
        <div class="card">
          <div class="row"><h2 class="grow">Shared screen</h2>
            {#if st.source_remembered}<button class="small" onclick={() => forgetSource(false)}>Ask again next time</button>{/if}
            {#if st.virtual_remembered}<button class="small" onclick={() => forgetSource(true)}>Ask again for extra displays</button>{/if}</div>
          <p class="small muted">{st.source_remembered
            ? "KDE remembers the screen you chose in its sharing dialog, so devices start without asking you to pick again."
            : "The first time a device views the screen, KDE's sharing dialog asks which screen to share. NEXUS keeps that choice until you reset it here."}</p>
          <p class="small muted">How it works: KDE's screen-sharing portal hands the screen to NEXUS through PipeWire, GStreamer encodes it to H.264, and the frames go to the device over the same encrypted connection it already uses. The device's browser decodes them with WebCodecs.
            This is simpler than WebRTC and works in every supported browser; the trade-off is that a lost packet briefly delays the frames after it, so on a slow network NEXUS skips ahead to the newest picture instead.</p>
        </div>
        <div class="cols">
          <div class="card"><h2>This computer</h2>
            {#each (checks ?? []).filter((c) => ["gpu", "gstreamer", "pipewire", "screencast"].includes(c.id)) as c (c.id)}
              <div class="check-item"><Icon name={stateIcon(c.state)} size={16} class={c.state === "ok" ? "ok-text" : c.state === "missing" ? "danger-text" : "muted"} />
                <div class="col tight"><span>{c.label}</span><span class="muted small">{c.detail}</span></div></div>
            {/each}
          </div>
          <div class="card"><h2>Paired devices can decode</h2>
            {#if !devices.length}<p class="muted small">No paired devices.</p>{/if}
            {#each devices as d (d.id)}
              <div class="col tight dev-line"><span>{d.name}</span><span class="muted small">{codecLine(d.caps)} · WebRTC {d.caps?.video?.webrtc ? "yes" : "no"} · WebCodecs {d.caps?.video?.webcodecs ? "yes" : "no"}</span></div>
            {/each}
            <p class="muted small">"hw" means the browser says decoding is power efficient, which usually means hardware.</p>
          </div>
        </div>
      {:else if tab === "settings" && app.settings}
        <div class="card form-card">
          <h2>Virtual Desktop</h2>
          <div class="form">
            <label class="check"><input type="checkbox" bind:checked={app.settings.vd.enabled} onchange={() => app.save(0)} /> Virtual Desktop on (stops the service and closes the port when off)</label>
            <label class="field"><span>Name devices see</span>
              <input type="text" placeholder={st.host_name} bind:value={app.settings.vd.name} oninput={() => app.save(800)} /></label>
            <label class="field"><span>Port (TCP, local network only)</span>
              <input type="number" min="1024" max="65535" style="width: 120px" bind:value={app.settings.vd.port} onchange={() => app.save(0)} /></label>
            <label class="check"><input type="checkbox" bind:checked={app.settings.vd.mdns} onchange={() => app.save(0)} /> Announce on the network (mDNS) as {st.mdns.host_name}</label>
            <label class="check"><input type="checkbox" bind:checked={app.settings.vd.show_on_request} onchange={() => app.save(0)} /> Open the Dashboard when a device asks to pair or to view the screen (a notification is always shown)</label>
          </div>
        </div>
        <div class="card form-card">
          <h2>Security</h2>
          <p class="small">Certificate fingerprint (SHA-256). A device's pairing page shows the same:</p>
          <code class="fp selectable">{st.ca_fingerprint}</code>
          <ul class="small muted plain">
            <li>Only devices you allow here can connect; being on the same Wi-Fi isn't enough.</li>
            <li>Everything goes over TLS. Each device has its own secret, and removing it ends access at once.</li>
            <li>Only addresses on your local network are accepted. Nothing goes through the internet or a cloud account.</li>
            <li>The service runs as you, never as root, and opens no port while Virtual Desktop is off.</li>
          </ul>
        </div>
        <div class="card form-card">
          <h2>Service</h2>
          <p class="small muted">nexus-vd-host {st.version} · process {st.pid} · running since {new Date(st.started_at).toLocaleTimeString()}</p>
          <p class="small muted">Addresses: {st.urls.join("  ·  ") || "none"}</p>
          <div><button onclick={restart} disabled={starting}><Icon name="RotateCcw" size={16} /> Restart service</button></div>
        </div>
      {/if}
    {:else}
      <p class="muted">Starting Virtual Desktop…</p>
    {/if}
  </div>
</div>

<style>
  .tabs { display: flex; gap: 2px; padding: 0 16px 6px; border-bottom: 1px solid var(--border); overflow-x: auto; flex: none; }
  .tab { height: 30px; gap: 6px; padding: 0 10px; white-space: nowrap; }
  .tab.current { background: color-mix(in srgb, var(--accent) 16%, transparent); color: var(--accent); font-weight: 600; }
  .intro { max-width: 560px; margin: 30px auto; display: flex; flex-direction: column; align-items: center; gap: 8px; }
  .intro :global(svg) { color: var(--accent); }
  .warn-card { margin-bottom: var(--gap); border-left: 3px solid var(--warn); display: flex; flex-direction: column; gap: 6px; }
  .request { margin-bottom: var(--gap); border-left: 3px solid var(--accent); }
  .mirror-strip { margin-bottom: var(--gap); padding: 8px 12px; border-left: 3px solid var(--ok); }
  .check-inline { font-family: var(--mono); color: var(--accent); letter-spacing: 0.05em; }
  .tiles { display: grid; grid-template-columns: repeat(auto-fit, minmax(160px, 1fr)); gap: var(--gap); margin-bottom: var(--gap); }
  .tile { display: flex; flex-direction: column; gap: 2px; }
  .tile b { font-size: 1.25em; font-weight: 600; }
  .cols { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); gap: var(--gap); align-items: start; }
  @media (max-width: 980px) { .cols { grid-template-columns: 1fr; } }
  .col { gap: var(--gap); }
  .tight { gap: 1px !important; }
  .dev-row { padding: 6px 0; border-bottom: 1px solid var(--border); }
  .dev-row:last-child { border-bottom: none; }
  .dev-icon { width: 34px; height: 34px; flex: none; border-radius: var(--radius); display: grid; place-items: center; color: var(--accent); background: color-mix(in srgb, var(--accent) 13%, transparent); }
  .dev-icon.big { width: 48px; height: 48px; }
  .dot { width: 9px; height: 9px; border-radius: 50%; background: var(--muted); flex: none; opacity: 0.6; }
  .dot.ok { background: var(--ok); opacity: 1; }
  .small-empty { padding: 14px 6px; display: flex; flex-direction: column; align-items: center; gap: 6px; text-align: center; color: var(--muted); }
  .phases { list-style: none; padding: 0; margin: 0; display: flex; flex-direction: column; gap: 6px; }
  .phases li { display: flex; gap: 8px; align-items: flex-start; }
  .phases :global(svg) { flex: none; margin-top: 2px; }
  .check-item { display: flex; gap: 8px; align-items: flex-start; padding: 6px 0; }
  .check-item :global(svg) { margin-top: 2px; flex: none; }
  :global(.warn-text) { color: var(--warn); }
  .overlay { position: fixed; inset: 0; background: rgba(0, 0, 0, 0.45); display: grid; place-items: center; z-index: 50; }
  .pair { width: min(680px, 92vw); display: flex; flex-direction: column; gap: 8px; }
  .pair h2 { margin: 0; }
  .pair-body { display: flex; gap: 18px; align-items: flex-start; }
  @media (max-width: 700px) { .pair-body { flex-direction: column; align-items: center; } }
  .qr { border-radius: var(--radius); background: #fff; padding: 6px; flex: none; image-rendering: pixelated; }
  .code { font: 600 1.7em var(--mono); letter-spacing: 0.08em; color: var(--accent); }
  .link-row { height: auto; padding: 4px 8px; justify-content: flex-start; background: var(--surface-2); }
  .link-row code { font-family: var(--mono); font-size: 0.9em; }
  .arrange { position: relative; width: 100%; max-height: 360px; margin: 6px auto 12px; max-width: 760px; }
  .screen { position: absolute; box-sizing: border-box; border: 2px solid var(--border); background: var(--surface-2); border-radius: 4px;
    display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 2px; overflow: hidden; padding: 4px; text-align: center; }
  .screen.virtual { border-style: dashed; border-color: var(--accent); background: color-mix(in srgb, var(--accent) 10%, var(--surface)); }
  button.screen { font: inherit; color: inherit; cursor: pointer; height: auto; }
  .screen.mine { border-style: solid; }
  .screen.sel { box-shadow: 0 0 0 3px color-mix(in srgb, var(--accent) 45%, transparent); }
  .place-panel { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; padding: 8px 10px; margin-bottom: 8px; border-radius: var(--radius); background: var(--surface-2); }
  .session { margin-bottom: var(--gap); display: flex; flex-direction: column; gap: 8px; }
  .session h2 { margin: 0; }
  .session .tiles { margin-bottom: 0; }
  .layout { padding: 8px 0; border-bottom: 1px solid var(--border); display: flex; flex-direction: column; gap: 4px; }
  .layout:last-child { border-bottom: none; }
  .layout.on b { color: var(--accent); }
  select.mini { height: 22px; padding: 0 4px; font-size: 0.95em; }
  .table { width: 100%; border-collapse: collapse; }
  .table th { text-align: left; color: var(--muted); font-weight: 500; padding: 4px 8px; border-bottom: 1px solid var(--border); }
  .table td { padding: 6px 8px; border-bottom: 1px solid var(--border); }
  .table tr:last-child td { border-bottom: none; }
  .dev-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(330px, 1fr)); gap: var(--gap); }
  .device { display: flex; flex-direction: column; gap: 10px; }
  .facts { display: grid; grid-template-columns: max-content 1fr; gap: 3px 12px; margin: 0; }
  .facts dt { color: var(--muted); }
  .facts dd { margin: 0; min-width: 0; overflow-wrap: anywhere; }
  .tiny-note { font-size: 0.78em; margin: -4px 0 0; }
  .caps { margin: 0; max-height: 260px; overflow: auto; font: 0.8em var(--mono); background: var(--surface-2); padding: 8px; border-radius: var(--radius); }
  button.small { height: 26px; padding: 0 8px; }
  .dev-line { padding: 6px 0; border-bottom: 1px solid var(--border); }
  .dev-line:last-of-type { border-bottom: none; }
  .form-card { max-width: 860px; margin-bottom: var(--gap); }
  .form { display: flex; flex-direction: column; gap: 10px; }
  .fp { display: block; font: 0.85em var(--mono); background: var(--surface-2); padding: 8px; border-radius: var(--radius); margin-bottom: 8px; word-break: break-all; }
  .plain { padding-left: 18px; margin: 0; display: flex; flex-direction: column; gap: 3px; }
  :global(.spin) { animation: spin 1s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }
</style>
