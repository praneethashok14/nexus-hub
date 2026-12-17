<script lang="ts">
  // NEXUS Drop: one list of nearby devices for LocalSend and AirDrop, sending by drag
  // and drop or file picker, incoming requests that always wait for Accept, transfers
  // with progress and history. The protocols live in src-tauri/src/drop/.
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { open } from "@tauri-apps/plugin-dialog";
  import { IS_MAC } from "../lib/platform";
  import { app } from "../lib/state.svelte";
  import {
    api, errText, type AirDropCheck, type DropDevice, type DropHistory, type DropRequest, type DropSnapshot,
    type DropTransfer, type NetCheck, type StagedItem,
  } from "../lib/api";
  import { ago, bytes, rate } from "../lib/format";
  import { confirmAsk } from "../lib/dialogs";
  import Icon from "../components/Icon.svelte";

  let { active }: { active: boolean } = $props();

  let snap = $state<DropSnapshot | null>(null);
  let history = $state<DropHistory[]>([]);
  let staged = $state<StagedItem[]>([]);
  let text = $state("");
  let textMode = $state(false);
  let dragOver = $state(false);
  let showSettings = $state(false);
  let showSetup = $state(false);
  let scanning = $state(false);
  let adCheck = $state<AirDropCheck | null>(null);
  let net = $state<NetCheck | null>(null);
  let pins = $state<Record<string, string>>({});
  let routeChoice = $state<Record<string, string>>({});
  let now = $state(Date.now());

  const ds = $derived(app.settings?.drop);
  const devices = $derived(snap?.devices ?? []);
  const live = $derived((snap?.transfers ?? []).filter((t) => !done(t)));
  const finished = $derived((snap?.transfers ?? []).filter(done));
  const canSend = $derived(textMode ? text.trim().length > 0 : staged.length > 0);
  const stagedSize = $derived(staged.reduce((a, s) => a + s.size, 0));

  function done(t: DropTransfer) {
    return ["done", "declined", "failed", "cancelled"].includes(t.state);
  }

  async function load() {
    snap = await api.dropState().catch(() => snap);
    history = await api.dropHistory(100).catch(() => history);
  }

  $effect(() => {
    if (!active) return;
    load();
    api.dropRefresh(false).catch(() => {});
    api.dropNetworkCheck().then((n) => (net = n)).catch(() => {});
    const uns = [
      listen<DropSnapshot>("drop-changed", (e) => (snap = e.payload)),
      listen("drop-history", () => api.dropHistory(100).then((h) => (history = h)).catch(() => {})),
      getCurrentWebview().onDragDropEvent((ev) => {
        const p = ev.payload;
        if (p.type === "enter" || p.type === "over") dragOver = true;
        else if (p.type === "leave") dragOver = false;
        else if (p.type === "drop") {
          dragOver = false;
          addPaths(p.paths);
        }
      }),
    ];
    // Ask nearby LocalSend devices to answer again now and then while the page is open.
    const t = setInterval(() => api.dropRefresh(false).catch(() => {}), 30000);
    const clock = setInterval(() => (now = Date.now()), 1000);
    return () => {
      clearInterval(t);
      clearInterval(clock);
      uns.forEach((u) => u.then((f) => f()));
    };
  });

  // Files handed over from Nexus Search, the Shelf or `nexus --drop`.
  $effect(() => {
    const p = app.dropPaths;
    if (p && p.length) {
      app.dropPaths = null;
      textMode = false;
      addPaths(p);
    }
  });

  async function addPaths(paths: string[]) {
    const items = await api.dropDescribe(paths).catch(() => [] as StagedItem[]);
    const have = new Set(staged.map((s) => s.path));
    staged = [...staged, ...items.filter((i) => !have.has(i.path))];
    textMode = false;
  }

  async function pick(directory: boolean) {
    const r = await open({ multiple: true, directory, title: directory ? "Choose folders to send" : "Choose files to send" });
    if (!r) return;
    addPaths(Array.isArray(r) ? r : [r]);
  }

  function route(d: DropDevice) {
    return routeChoice[d.id] ?? d.preferred;
  }

  async function send(d: DropDevice) {
    if (!canSend) {
      app.toast("Add files, or write a message, first");
      return;
    }
    const proto = route(d);
    if (textMode && proto === "airdrop") {
      app.toast("AirDrop in NEXUS sends files only. Pick LocalSend for messages.", "error");
      return;
    }
    try {
      await api.dropSend(d.id, textMode ? [] : staged.map((s) => s.path), textMode ? text : null, proto);
      staged = [];
      text = "";
    } catch (e) {
      app.toast(errText(e), "error");
    }
  }

  async function decide(r: DropRequest, accept: boolean) {
    await app.attempt(() => api.dropDecide(r.id, accept));
  }

  async function refresh(scan: boolean) {
    if (scan) scanning = true;
    await api.dropRefresh(scan).catch((e) => app.toast(errText(e), "error"));
    scanning = false;
    if (scan) app.toast("Scan finished");
  }

  async function toggleReceive() {
    if (!app.settings) return;
    app.settings.drop.receive = !app.settings.drop.receive;
    await app.saveNow();
  }

  async function chooseFolder() {
    const r = await open({ directory: true, title: "Save received files in" });
    if (r && app.settings && !Array.isArray(r)) {
      app.settings.drop.receive_dir = r;
      app.save();
    }
  }

  async function checkAirdrop() {
    showSetup = true;
    adCheck = null;
    adCheck = await api.dropAirdropCheck().catch(() => null);
    net = await api.dropNetworkCheck().catch(() => net);
  }

  async function clearHistory() {
    if (!(await confirmAsk("Clear the NEXUS Drop history? Received files stay where they are.", "Clear"))) return;
    await app.attempt(() => api.dropHistoryClear());
    history = [];
  }

  function kindIcon(kind: string) {
    return ({ phone: "Smartphone", tablet: "Tablet", laptop: "Laptop", desktop: "Monitor", web: "Globe", server: "Server", headless: "SquareTerminal", apple: "Smartphone" } as Record<string, string>)[kind] ?? "Monitor";
  }
  const protoName = (p: string) => (p === "airdrop" ? "AirDrop" : "LocalSend");

  function stateText(t: DropTransfer): string {
    switch (t.state) {
      case "preparing": return "Preparing…";
      case "waiting": return t.direction === "send" ? `Waiting for ${t.peer} to accept…` : "Starting…";
      case "pin": return t.error ? "Wrong PIN, try again" : `${t.peer} asks for a PIN`;
      case "transferring": return t.measurable ? `${bytes(t.done)} of ${bytes(t.total)}${t.speed > 0 ? ` · ${rate(t.speed)}` : ""}${eta(t)}` : "Receiving…";
      case "done": return t.message && !t.files.length ? "Message" : t.error ?? "Done";
      case "declined": return t.direction === "send" ? `${t.peer} declined` : "Declined";
      case "cancelled": return t.error ?? "Cancelled";
      default: return t.error ?? "Failed";
    }
  }
  function eta(t: DropTransfer) {
    if (t.speed <= 0 || t.total <= t.done) return "";
    const s = Math.round((t.total - t.done) / t.speed);
    return s < 60 ? ` · ${s} s left` : ` · ${Math.round(s / 60)} min left`;
  }
  function title(t: { files: { name: string }[]; message: string | null }) {
    if (t.message && !t.files.length) return t.message.split("\n")[0].slice(0, 80);
    const tops = [...new Set(t.files.map((f) => f.name.split("/")[0]))];
    if (!tops.length) return "Files";
    return tops.length === 1 ? tops[0] : `${tops[0]} and ${tops.length - 1} more`;
  }
  function secondsLeft(r: DropRequest) {
    return Math.max(0, Math.round((r.expires_at - now) / 1000));
  }
  async function copyText(s: string) {
    await app.attempt(() => api.clipCopyText(s), "Copied");
  }
  function firstPath(t: DropTransfer) {
    return t.files.find((f) => f.path)?.path ?? null;
  }
</script>

<div class="page">
  <div class="page-head">
    <h1>Drop</h1>
    {#if snap && ds?.enabled}
      <span class="muted small ellipsis grow" title={snap.fingerprint ? `LocalSend fingerprint ${snap.fingerprint}` : ""}>
        {snap.receiving ? `Visible as “${snap.name}”` : `Hidden · sending as “${snap.name}”`}
      </span>
    {:else}
      <span class="grow"></span>
    {/if}
    {#if ds?.enabled}
      <label class="check small" title="Let nearby devices ask to send you files. You always choose Accept or Decline.">
        <input type="checkbox" checked={ds.receive} onchange={toggleReceive} /> Receiving
      </label>
      <button onclick={() => refresh(false)} title="Look for nearby devices again"><Icon name="RefreshCw" size={16} /> Refresh</button>
      <button onclick={() => refresh(true)} disabled={scanning} title="Try every address on this network (when Wi-Fi blocks discovery)">
        <Icon name={scanning ? "LoaderCircle" : "Radar"} size={16} class={scanning ? "spin" : ""} /> {scanning ? "Scanning…" : "Scan network"}
      </button>
    {/if}
    <button class="ghost icon" class:active={showSettings} onclick={() => (showSettings = !showSettings)} title="Drop settings"><Icon name="Settings2" /></button>
  </div>

  <div class="page-body">
    {#if ds && !ds.enabled}
      <div class="empty">
        <div class="big">NEXUS Drop is off</div>
        <p>Share files with phones and computers nearby through LocalSend{IS_MAC ? "" : " and AirDrop"}.</p>
        <button class="primary" onclick={() => { if (app.settings) { app.settings.drop.enabled = true; app.saveNow(); } }}>Turn on NEXUS Drop</button>
      </div>
    {/if}

    {#if showSettings && ds && app.settings}
      <div class="card settings">
        <div class="row"><h2 class="grow">Drop settings</h2><button class="ghost small" onclick={() => (showSettings = false)}>Done</button></div>
        <div class="form">
          <label class="check"><input type="checkbox" bind:checked={app.settings.drop.enabled} onchange={() => app.save(0)} /> NEXUS Drop</label>
          <label class="field"><span>Name other devices see</span>
            <input type="text" placeholder={snap?.name ?? "This computer's name"} bind:value={app.settings.drop.device_name} oninput={() => app.save(800)} /></label>
          <div class="field"><span class="muted small">Save received files in</span>
            <div class="row"><input class="grow" type="text" placeholder="~/Downloads" bind:value={app.settings.drop.receive_dir} oninput={() => app.save(800)} />
              <button onclick={chooseFolder}><Icon name="FolderOpen" size={16} /> Choose…</button></div></div>
          <label class="check"><input type="checkbox" bind:checked={app.settings.drop.show_on_request} onchange={() => app.save(0)} /> Open the Dashboard when someone wants to send something (a notification is always shown)</label>
        </div>
        <h3 class="sub">LocalSend</h3>
        <div class="form">
          <label class="check"><input type="checkbox" bind:checked={app.settings.drop.localsend.enabled} onchange={() => app.save(0)} /> Use LocalSend (Android, iPhone, Windows, macOS and Linux apps on the same network)</label>
          <div class="row wrap">
            <label class="field"><span>Port</span><input type="number" min="1024" max="65535" style="width: 110px" bind:value={app.settings.drop.localsend.port} onchange={() => app.save(0)} /></label>
            <label class="field"><span>PIN for senders (optional)</span><input type="text" style="width: 160px" placeholder="No PIN" bind:value={app.settings.drop.localsend.pin} oninput={() => app.save(800)} /></label>
          </div>
          <label class="check"><input type="checkbox" bind:checked={app.settings.drop.localsend.https} onchange={() => app.save(0)} /> Encryption (HTTPS). Only turn off for devices whose LocalSend has encryption off.</label>
        </div>
        <h3 class="sub">AirDrop</h3>
        {#if IS_MAC}
        <p class="muted small">On a Mac, use AirDrop from Finder's Share menu. NEXUS Drop sends and receives with LocalSend here.</p>
        {:else}
        <div class="form">
          <label class="check"><input type="checkbox" bind:checked={app.settings.drop.airdrop.enabled} onchange={() => { app.save(0); checkAirdrop(); }} /> Use AirDrop (needs OWL, OpenDrop and a Wi-Fi card that supports it)</label>
          <div class="row wrap">
            <label class="field"><span>AWDL interface</span><input type="text" style="width: 110px" bind:value={app.settings.drop.airdrop.interface} oninput={() => app.save(800)} /></label>
            <label class="field grow"><span>Python with OpenDrop (empty: found automatically)</span><input type="text" placeholder="~/.local/share/pipx/venvs/opendrop/bin/python" bind:value={app.settings.drop.airdrop.python} oninput={() => app.save(800)} /></label>
          </div>
          <div><button onclick={checkAirdrop}><Icon name="ShieldCheck" size={16} /> Check AirDrop support</button></div>
        </div>
        {/if}
      </div>
    {/if}

    {#if ds?.enabled && snap}
      {#each snap.requests as r (r.id)}
        <div class="card request">
          <div class="row">
            {#if r.preview}<img class="preview" src={r.preview} alt="" width="56" height="56" />{:else}<div class="dev-icon big"><Icon name={kindIcon(r.sender_kind)} size={26} /></div>{/if}
            <div class="grow col tight">
              <strong class="ellipsis">{r.message ? `${r.sender} sent a message` : `${r.sender} wants to send you ${r.files.length + r.urls.length === 1 ? "1 item" : `${r.files.length + r.urls.length} items`}${r.total ? ` (${bytes(r.total)})` : ""}`}</strong>
              <span class="muted small ellipsis">
                {protoName(r.protocol)} · {r.address}{r.fingerprint ? ` · ID ${r.fingerprint}` : ""}{r.sender_model ? ` · ${r.sender_model}` : ""} · answer within {secondsLeft(r)} s
              </span>
            </div>
            <button onclick={() => decide(r, false)}><Icon name="X" size={16} /> Decline</button>
            <button class="primary" onclick={() => decide(r, true)} disabled={!r.message && r.free_space != null && r.total > r.free_space}>
              <Icon name="Check" size={16} /> {r.message ? "Show" : "Accept"}
            </button>
          </div>
          {#if r.message}
            <pre class="msg selectable">{r.message.slice(0, 2000)}</pre>
          {:else}
            <div class="req-files">
              {#each r.files.slice(0, 8) as f}
                <div class="row small"><Icon name={f.name.includes("/") ? "Folder" : "File"} size={14} /><span class="ellipsis grow">{f.name}</span>{#if f.size}<span class="muted">{bytes(f.size)}</span>{/if}</div>
              {/each}
              {#each r.urls.slice(0, 3) as u}<div class="row small"><Icon name="Link" size={14} /><span class="ellipsis grow">{u}</span></div>{/each}
              {#if r.files.length > 8}<div class="muted small">and {r.files.length - 8} more</div>{/if}
            </div>
            <div class="muted small">Saved to {r.dest}{r.free_space != null && r.total > r.free_space ? ` · not enough space (${bytes(r.free_space)} free)` : ""}. Existing files are never replaced.</div>
          {/if}
        </div>
      {/each}

      <div class="cols">
        <div class="col main">
          <div class="card send" class:over={dragOver}>
            <div class="row">
              <h2 class="grow">Send</h2>
              <div class="seg">
                <button class:active={!textMode} onclick={() => (textMode = false)}><Icon name="File" size={15} /> Files</button>
                <button class:active={textMode} onclick={() => (textMode = true)} title="LocalSend devices show it as a message"><Icon name="MessageSquareText" size={15} /> Message</button>
              </div>
            </div>
            {#if textMode}
              <textarea rows="3" placeholder="Write a message for a LocalSend device" bind:value={text}></textarea>
            {:else if staged.length}
              <div class="staged">
                {#each staged as s (s.path)}
                  <div class="row staged-item">
                    <Icon name={s.is_dir ? "Folder" : "File"} size={16} />
                    <span class="ellipsis grow" title={s.path}>{s.name}</span>
                    <span class="muted small">{s.is_dir ? "Folder" : bytes(s.size)}</span>
                    <button class="ghost icon tiny" title="Remove" onclick={() => (staged = staged.filter((x) => x.path !== s.path))}><Icon name="X" size={14} /></button>
                  </div>
                {/each}
              </div>
              <div class="row">
                <span class="muted small grow">{staged.length} item{staged.length === 1 ? "" : "s"}{stagedSize ? ` · ${bytes(stagedSize)} plus folders` : ""}. Pick a device below.</span>
                <button class="ghost small" onclick={() => (staged = [])}>Clear</button>
              </div>
            {:else}
              <div class="zone">
                <Icon name="Upload" size={26} />
                <div>Drop files or folders here</div>
              </div>
            {/if}
            {#if !textMode}
              <div class="row">
                <button onclick={() => pick(false)}><Icon name="Plus" size={16} /> Add files</button>
                <button onclick={() => pick(true)}><Icon name="FolderUp" size={16} /> Add folder</button>
              </div>
            {/if}
          </div>

          <div class="card">
            <div class="row"><h2 class="grow">Nearby</h2><span class="muted small">{devices.length || ""}</span></div>
            {#if !devices.length}
              <div class="empty small-empty">
                <Icon name="Radar" size={24} />
                <div class="big">Looking for devices…</div>
                Open LocalSend on the other device (same Wi-Fi). {snap.airdrop.state === "ready" ? "Apple devices appear when AirDrop is set to Everyone and the Share sheet is open." : ""}
                {#if net?.firewall}<div class="small">If nothing shows up, the {net.firewall} firewall may be blocking it: <code class="selectable">{net.firewall_hint}</code></div>{/if}
              </div>
            {/if}
            <div class="list">
              {#each devices as d (d.id)}
                <div class="device list-item" role="button" tabindex="0" title={canSend ? `Send to ${d.name} with ${protoName(route(d))}` : "Add files first"}
                  onclick={() => send(d)} onkeydown={(e) => (e.key === "Enter" || e.key === " ") && send(d)}>
                  <div class="dev-icon"><Icon name={kindIcon(d.kind)} size={20} /></div>
                  <div class="grow col tight">
                    <span class="ellipsis name">{d.name}</span>
                    <span class="muted small ellipsis">{d.model ? `${d.model} · ` : ""}{d.routes.map((r) => `${protoName(r.protocol)} ${r.address}`).join(" · ")}</span>
                  </div>
                  {#if d.routes.length > 1}
                    <select title="How to send" value={route(d)} onclick={(e) => e.stopPropagation()} onchange={(e) => (routeChoice[d.id] = (e.target as HTMLSelectElement).value)}>
                      {#each d.routes as r}<option value={r.protocol}>{protoName(r.protocol)}</option>{/each}
                    </select>
                  {:else}
                    <span class="badge" class:accent={d.routes[0].protocol === "airdrop"} title={d.routes[0].detail}>{protoName(d.routes[0].protocol)}</span>
                  {/if}
                  <button class="primary send-btn" disabled={!canSend} onclick={(e) => { e.stopPropagation(); send(d); }}><Icon name="SendHorizontal" size={15} /> Send</button>
                </div>
              {/each}
            </div>
          </div>
        </div>

        <div class="col side">
          {#if live.length || finished.length}
            <div class="card">
              <div class="row"><h2 class="grow">Transfers</h2>{#if finished.length}<button class="ghost small" onclick={() => api.dropDismiss(null)}>Clear finished</button>{/if}</div>
              <div class="list">
                {#each [...live, ...finished] as t (t.id)}
                  <div class="transfer" class:dim={done(t) && t.state !== "done"}>
                    <div class="row">
                      <Icon name={t.direction === "send" ? "ArrowUp" : "ArrowDown"} size={16} />
                      <span class="ellipsis grow" title={t.files.map((f) => f.name).join("\n")}>{title(t)}</span>
                      <span class="badge">{protoName(t.protocol)}</span>
                      {#if !done(t)}
                        <button class="ghost icon tiny" title={t.protocol === "airdrop" ? "Cancel (restarts AirDrop, which stops any other AirDrop transfer)" : "Cancel"} onclick={() => api.dropCancel(t.id)}><Icon name="X" size={14} /></button>
                      {:else if t.direction === "receive" && t.state === "done" && firstPath(t)}
                        <button class="ghost icon tiny" title="Show in folder" onclick={() => api.dropReveal(firstPath(t)!)}><Icon name="FolderOpen" size={14} /></button>
                      {:else if t.message}
                        <button class="ghost icon tiny" title="Copy" onclick={() => copyText(t.message!)}><Icon name="Copy" size={14} /></button>
                      {/if}
                    </div>
                    <div class="muted small ellipsis">{t.direction === "send" ? "To" : "From"} {t.peer} · {stateText(t)}</div>
                    {#if t.state === "transferring" || t.state === "waiting"}
                      <div class="meter" class:indeterminate={!t.measurable || t.state === "waiting"}><div style={`width: ${t.measurable && t.total ? Math.min(100, (t.done / t.total) * 100) : 100}%`}></div></div>
                    {/if}
                    {#if t.state === "pin"}
                      <div class="row">
                        <input type="password" placeholder="PIN" style="width: 120px" bind:value={pins[t.id]} onkeydown={(e) => e.key === "Enter" && api.dropSendPin(t.id, pins[t.id] ?? "")} />
                        <button class="primary" onclick={() => api.dropSendPin(t.id, pins[t.id] ?? "")}>Send</button>
                      </div>
                    {/if}
                    {#if t.message && t.direction === "receive" && t.state === "done" && !t.files.length}
                      <pre class="msg selectable">{t.message.slice(0, 2000)}</pre>
                    {/if}
                  </div>
                {/each}
              </div>
            </div>
          {/if}

          <div class="card">
            <h2>Connections</h2>
            <div class="status-row">
              <span class="dot" class:ok={snap.localsend.state === "ready"} class:bad={snap.localsend.state === "error"}></span>
              <div class="grow col tight"><strong>LocalSend</strong><span class="muted small">{snap.localsend.message || (snap.localsend.state === "off" ? "Off" : "Starting…")}</span></div>
            </div>
            <div class="status-row">
              <span class="dot" class:ok={snap.airdrop.state === "ready"} class:bad={snap.airdrop.state === "error"}></span>
              <div class="grow col tight">
                <strong>AirDrop</strong>
                <span class="muted small">{snap.airdrop.state === "off" ? "Off. Needs OWL + OpenDrop and a Wi-Fi card with active monitor mode." : snap.airdrop.message}</span>
              </div>
              <button class="ghost small" onclick={() => (showSetup ? (showSetup = false) : checkAirdrop())}>{showSetup ? "Hide" : "Details"}</button>
            </div>
            {#if showSetup}
              <div class="setup">
                {#if !adCheck}
                  <div class="muted small">Checking this computer…</div>
                {:else}
                  {#each adCheck.items as i (i.id)}
                    <div class="check-item">
                      <Icon name={i.ok === true ? "CircleCheck" : i.ok === false ? "CircleX" : "Info"} size={15} class={i.ok === true ? "ok-text" : i.ok === false ? "danger-text" : "muted"} />
                      <div class="grow"><strong class="small">{i.label}</strong><div class="muted small selectable">{i.detail}</div></div>
                    </div>
                  {/each}
                  <p class="muted small">NEXUS never sends over normal Wi-Fi and calls it AirDrop: AirDrop here only runs on the AWDL link that OWL creates. Use LocalSend for everything else.</p>
                {/if}
                {#if net}
                  <div class="muted small">
                    Network: {net.interfaces.map(([n, ip]) => `${n} ${ip}`).join(", ") || "not connected"} · receiving on TCP {net.port}{net.server ? "" : " (off)"}, discovery on UDP 53317{net.multicast ? "" : " (not listening)"}.
                    {#if net.firewall}<br />{net.firewall} is active. To let devices reach you: <code class="selectable">{net.firewall_hint}</code>{/if}
                  </div>
                {/if}
              </div>
            {/if}
          </div>

          <div class="card">
            <div class="row"><h2 class="grow">History</h2>{#if history.length}<button class="ghost small" onclick={clearHistory}>Clear</button>{/if}</div>
            {#if !history.length}
              <div class="muted small">Nothing sent or received yet.</div>
            {/if}
            <div class="list">
              {#each history.slice(0, 40) as h (h.id)}
                <div class="hist row" title={h.items.join("\n")}>
                  <Icon name={h.direction === "send" ? "ArrowUp" : "ArrowDown"} size={14} />
                  <div class="grow col tight">
                    <span class="ellipsis small">{h.message && !h.items.length ? h.message.split("\n")[0] : h.items.length > 1 ? `${h.items[0].replace(/\/+$/, "")} and ${h.items.length - 1} more` : h.items[0]?.replace(/\/+$/, "") ?? "Files"}</span>
                    <span class="muted small ellipsis">{h.direction === "send" ? "To" : "From"} {h.peer} · {protoName(h.protocol)} · {ago(h.finished / 1000)}{h.bytes ? ` · ${bytes(h.bytes)}` : ""}</span>
                  </div>
                  <span class="badge" class:accent={h.status === "done"}>{h.status === "done" ? (h.error ? "Partly" : "Done") : h.status[0].toUpperCase() + h.status.slice(1)}</span>
                  {#if h.direction === "receive" && h.location && h.status === "done"}
                    <button class="ghost icon tiny" title="Open folder" onclick={() => api.openTarget(h.location!)}><Icon name="FolderOpen" size={14} /></button>
                  {/if}
                </div>
              {/each}
            </div>
          </div>
        </div>
      </div>
    {/if}
  </div>
</div>

<style>
  .cols { display: grid; grid-template-columns: minmax(0, 1.25fr) minmax(0, 1fr); gap: var(--gap); align-items: start; }
  @media (max-width: 980px) { .cols { grid-template-columns: 1fr; } }
  .col.main, .col.side { gap: var(--gap); }
  .tight { gap: 1px; }
  .settings { margin-bottom: var(--gap); max-width: 900px; }
  .form { display: flex; flex-direction: column; gap: 10px; margin-bottom: 6px; }
  .sub { margin: 14px 0 8px; color: var(--muted); font-size: 0.9em; }
  .request { margin-bottom: var(--gap); border-left: 3px solid var(--accent); display: flex; flex-direction: column; gap: 8px; }
  .preview { border-radius: var(--radius); object-fit: cover; }
  .req-files { display: flex; flex-direction: column; gap: 3px; padding-left: 4px; max-height: 180px; overflow: auto; }
  .msg { margin: 0; padding: 8px 10px; background: var(--surface-2); border: 1px solid var(--border); border-radius: var(--radius); white-space: pre-wrap; font-family: var(--font); max-height: 220px; overflow: auto; }
  .send { display: flex; flex-direction: column; gap: 10px; transition: border-color 0.15s, background 0.15s; }
  .send.over { border-color: var(--accent); background: color-mix(in srgb, var(--accent) 7%, var(--surface)); }
  .send h2 { margin: 0; }
  .zone { display: flex; flex-direction: column; align-items: center; gap: 4px; padding: 18px 10px 4px; color: var(--muted); border: 1px dashed var(--border); border-radius: var(--radius); }
  .over .zone { border-color: var(--accent); color: var(--accent); }
  .zone div:nth-child(2) { color: var(--text); }
  .staged { display: flex; flex-direction: column; gap: 2px; max-height: 220px; overflow: auto; }
  .staged-item { padding: 3px 4px; border-radius: var(--radius); }
  .staged-item:hover { background: var(--hover); }
  .seg { display: inline-flex; }
  .seg button { border-radius: 0; height: 28px; }
  .seg button:first-child { border-radius: var(--radius) 0 0 var(--radius); }
  .seg button:last-child { border-radius: 0 var(--radius) var(--radius) 0; border-left: none; }
  .device { padding: 8px; }
  .device .name { font-weight: 500; }
  .device select { height: 28px; }
  .send-btn { height: 28px; }
  .dev-icon { width: 36px; height: 36px; flex: none; border-radius: var(--radius); display: grid; place-items: center; color: var(--accent); background: color-mix(in srgb, var(--accent) 13%, transparent); }
  .dev-icon.big { width: 56px; height: 56px; }
  .small-empty { padding: 18px 10px; display: flex; flex-direction: column; align-items: center; gap: 4px; }
  .small-empty code, .setup code { font-family: var(--mono); font-size: 0.9em; background: var(--surface-2); padding: 1px 4px; border-radius: 4px; }
  .transfer { display: flex; flex-direction: column; gap: 4px; padding: 8px 2px; border-bottom: 1px solid var(--border); }
  .transfer:last-child { border-bottom: none; }
  .transfer.dim { opacity: 0.75; }
  .tiny { width: 26px !important; height: 26px !important; }
  button.small { height: 26px; padding: 0 8px; }
  .meter.indeterminate > div { width: 30% !important; animation: slide 1.2s ease-in-out infinite; }
  @keyframes slide { 0% { margin-left: -30%; } 100% { margin-left: 100%; } }
  .status-row { display: flex; align-items: center; gap: 10px; padding: 6px 0; }
  .dot { width: 9px; height: 9px; border-radius: 50%; background: var(--muted); flex: none; }
  .dot.ok { background: var(--ok); }
  .dot.bad { background: var(--danger); }
  .setup { display: flex; flex-direction: column; gap: 8px; padding: 8px 0 0; border-top: 1px solid var(--border); margin-top: 4px; }
  .check-item { display: flex; gap: 8px; align-items: flex-start; }
  .check-item :global(svg) { margin-top: 2px; flex: none; }
  .hist { padding: 6px 2px; border-bottom: 1px solid var(--border); }
  .hist:last-child { border-bottom: none; }
  :global(.spin) { animation: spin 1s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }
</style>
