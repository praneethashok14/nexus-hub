// NEXUS Virtual Desktop browser client. Speaks protocol v1 with nexus-vd-host over WSS:
// hello → pair (one-time code, approved on the computer) or auth (saved device secret),
// then optionally mirror_start → binary H.264 frames shown by player.js.
import { measureCaps, defaultName, platform, screenInfo, network, batteryManager, measureRefresh } from "/caps.js";
import { Player, webCodecsAvailable } from "/player.js";
import { Control } from "/input.js";

const PROTO = 1;
const $ = (id) => document.getElementById(id);
const VIEWS = ["v-connecting", "v-pair", "v-wait", "v-connected", "v-message"];

const state = {
  ws: null,
  host: null, // {id, name, ca_fingerprint}
  caps: null,
  pairCode: null, // from the QR link
  phase: "connecting", // connecting | pair | wait | connected | message
  retry: 0,
  retryTimer: null,
  rtt: null,
  pingN: 0,
  pings: new Map(),
  waitUntil: 0,
  keepClosed: false,
  lastRx: 0, // when the computer last sent anything (it pings every 2 s)
  device: null,
};

// ---------- saved identity ----------
const credKey = (hostId) => `nexus-vd:${hostId}`;
function loadCred(hostId) {
  try {
    return JSON.parse(localStorage.getItem(credKey(hostId)) || "null");
  } catch {
    return null;
  }
}
function saveCred(hostId, c) {
  localStorage.setItem(credKey(hostId), JSON.stringify(c));
}
function clearCred(hostId) {
  localStorage.removeItem(credKey(hostId));
}

// ---------- views ----------
function show(view) {
  state.phase = view.replace("v-", "");
  for (const v of VIEWS) $(v).hidden = v !== view;
  const pill = $("state-pill");
  const map = {
    connecting: ["Connecting", ""],
    pair: ["Not paired", "warn"],
    wait: ["Waiting", "warn"],
    connected: ["Connected", "ok"],
    message: ["Not connected", "bad"],
  };
  const [text, cls] = map[state.phase] ?? ["", ""];
  pill.textContent = text;
  pill.className = `pill ${cls}`;
}

function message(title, body, button = "Try again", action = () => connect(true)) {
  $("msg-title").textContent = title;
  $("msg-body").textContent = body;
  $("msg-btn").textContent = button;
  $("msg-btn").onclick = action;
  show("v-message");
}

function hostLine() {
  $("host-line").textContent = state.host ? `${state.host.name} · ${location.hostname}` : location.host;
}

// ---------- connection ----------
function send(obj) {
  if (state.ws?.readyState === WebSocket.OPEN) state.ws.send(JSON.stringify(obj));
}

function connect(now = false) {
  clearTimeout(state.retryTimer);
  state.keepClosed = false;
  if (state.ws && state.ws.readyState <= WebSocket.OPEN) return;
  if (state.phase !== "connected" && state.phase !== "wait") {
    $("connecting-title").textContent = state.retry ? "Reconnecting…" : "Connecting to your computer…";
    $("connecting-detail").textContent = state.retry ? `Try ${state.retry + 1}` : "";
    show("v-connecting");
  }
  const ws = new WebSocket(`wss://${location.host}/ws`);
  ws.binaryType = "arraybuffer";
  state.ws = ws;
  // The host speaks first; our hello must be sent before we answer anything.
  let helloSent = null;
  ws.onopen = () => {
    state.lastRx = performance.now();
    state.retry = 0;
    $("connecting-reload").hidden = true;
    helloSent = (async () => {
      if (!state.caps) state.caps = await measureCaps().catch(() => ({}));
      const p = platform();
      send({ t: "hello", proto: PROTO, client: { name: savedName(), platform: p.platform, form: p.form, ua: navigator.userAgent.slice(0, 200) }, caps: state.caps });
    })();
  };
  ws.onmessage = async (e) => {
    state.lastRx = performance.now();
    if (typeof e.data !== "string") {
      if (mv.open) player.frame(e.data);
      return;
    }
    let m;
    try {
      m = JSON.parse(e.data);
    } catch {
      return;
    }
    if (m.t === "hello" && helloSent) await helloSent;
    onHost(m);
  };
  ws.onclose = () => {
    if (state.ws !== ws) return;
    state.ws = null;
    state.rtt = null;
    if (mv.open) viewerStatus("Connection lost. Reconnecting…");
    controlOff();
    if (state.keepClosed) return;
    if (state.phase === "wait") {
      message("Connection lost", "The connection dropped while waiting for the computer. Press Add device in NEXUS Hub again.", "Start again", () => {
        show("v-pair");
        connect(true);
      });
      return;
    }
    if (state.phase === "message") return;
    scheduleRetry(now);
  };
}

/// A device that slept or changed Wi-Fi can keep a dead socket that still says "open" and
/// never closes. The computer pings every 2 s, so silence means it's gone: start over.
function dropIfDead(limit) {
  const ws = state.ws;
  if (!ws || ws.readyState !== WebSocket.OPEN || performance.now() - state.lastRx < limit) return;
  ws.onmessage = null;
  ws.close();
  ws.onclose?.(); // the browser's own close event can take a minute on a dead connection
}

function scheduleRetry() {
  state.retry++;
  const delay = Math.min(10000, 1000 * 2 ** Math.min(state.retry - 1, 4));
  if (state.phase !== "connected") {
    $("connecting-title").textContent = "Can't reach the computer";
    // a certificate the browser no longer accepts looks the same from here; only a page
    // load brings the browser's question back
    $("connecting-reload").hidden = state.retry < 3;
    $("connecting-detail").textContent = `Is NEXUS Hub running with Virtual Desktop turned on, on the same network? Trying again in ${Math.round(delay / 1000)} s.`;
    show("v-connecting");
  } else {
    $("conn-title").textContent = "Reconnecting…";
    $("state-pill").textContent = "Reconnecting";
    $("state-pill").className = "pill warn";
  }
  state.retryTimer = setTimeout(() => connect(), delay);
}

function savedName() {
  return localStorage.getItem("nexus-vd:name") || defaultName();
}

function onHost(m) {
  switch (m.t) {
    case "hello": {
      state.host = m.host;
      state.features = m.features || {};
      hostLine();
      $("fp-cert").textContent = m.host.ca_fingerprint;
      const cred = loadCred(m.host.id);
      if (cred && !state.pairCode) {
        send({ t: "auth", device: cred.device, secret: cred.secret });
      } else {
        showPair();
      }
      break;
    }
    case "welcome":
      state.device = { id: m.device, name: m.name };
      connected();
      resumeMirror();
      break;
    case "pair_wait":
      state.waitUntil = m.expires_at;
      $("check-num").textContent = `${m.check.slice(0, 3)} ${m.check.slice(3)}`;
      show("v-wait");
      tickWait();
      break;
    case "paired":
      saveCred(state.host.id, { device: m.device, secret: m.secret });
      localStorage.setItem("nexus-vd:name", m.name);
      state.pairCode = null;
      state.device = { id: m.device, name: m.name };
      connected();
      break;
    case "denied": {
      if (state.phase === "wait") {
        message("Not allowed", m.reason, "Pair again", () => {
          state.pairCode = null;
          showPair();
        });
      } else {
        // a saved device that the computer no longer knows
        if (state.host) clearCred(state.host.id);
        showPair(m.reason);
      }
      break;
    }
    case "revoked":
      if (state.host) clearCred(state.host.id);
      state.keepClosed = true;
      message("Removed from the computer", "This device was removed in NEXUS Hub. Pair it again to use it.", "Pair again", () => {
        state.pairCode = null;
        connect(true);
      });
      break;
    case "error":
      if (m.code === "pair_code") {
        state.pairCode = null;
        showPair(m.message);
      } else if (m.code === "too_many") {
        state.keepClosed = true;
        message("Too many tries", m.message);
      } else {
        console.warn("host error", m);
      }
      break;
    case "ping":
      send({ t: "pong", n: m.n });
      break;
    case "start": {
      // NEXUS Hub applied a layout that includes this device.
      if (m.quality && m.quality.preset !== undefined) {
        $("mirror-quality").value = m.quality.preset ?? "";
        $("custom-fields").hidden = m.quality.preset !== "custom";
        if (m.quality.preset === "custom") {
          $("c-height").value = String(m.quality.height ?? 1080);
          $("c-fps").value = String(m.quality.fps ?? 30);
          $("c-mbps").value = String((m.quality.kbps ?? 8000) / 1000);
        }
      }
      const mode = m.mode === "extend" ? "extend" : "mirror";
      if (mv.open && mv.mode === mode) break;
      startMirror(true, mode);
      break;
    }
    case "mirror_wait":
      viewerStatus(m.message);
      break;
    case "mirror_started":
      mv.info = m.stream;
      player.start(m.stream);
      $("v-quality").value = m.stream.preset;
      viewerStatus("Starting the video…");
      break;
    case "mirror_stats":
      mv.host = m;
      break;
    case "input_state":
      onInputState(m);
      break;
    case "mirror_stopped":
      closeViewer(m.reason === "Stopped." ? null : m.reason);
      break;
    case "mirror_error":
      closeViewer(m.message, true);
      break;
    case "pong": {
      const t = state.pings.get(m.n);
      if (t) {
        state.pings.delete(m.n);
        state.rtt = performance.now() - t;
        $("st-rtt").textContent = `${state.rtt.toFixed(state.rtt < 10 ? 1 : 0)} ms`;
      }
      break;
    }
  }
}

function showPair(error) {
  $("pair-name").value = savedName();
  const fromQr = !!state.pairCode;
  $("pair-code").value = fromQr ? formatCode(state.pairCode) : "";
  $("code-field").hidden = fromQr;
  $("pair-intro").hidden = fromQr;
  $("pair-error").hidden = !error;
  $("pair-error").textContent = error ?? "";
  $("pair-btn").disabled = false;
  show("v-pair");
  (fromQr ? $("pair-name") : $("pair-code")).focus();
}

function formatCode(c) {
  const s = c.toUpperCase().replace(/[^0-9A-Z]/g, "");
  return s.length > 5 ? `${s.slice(0, 5)}-${s.slice(5, 10)}` : s;
}

function tickWait() {
  if (state.phase !== "wait") return;
  const s = Math.max(0, Math.round((state.waitUntil - Date.now()) / 1000));
  $("wait-left").textContent = `Waiting for an answer, ${s} s left`;
  setTimeout(tickWait, 1000);
}

function connected() {
  const scr = screenInfo();
  $("conn-title").textContent = `Connected to ${state.host.name}`;
  $("conn-sub").textContent = `This device: ${state.device.name}`;
  $("st-screen").textContent = `${scr.width}×${scr.height}`;
  $("st-hz").textContent = state.caps?.display?.refresh_hz ? `${state.caps.display.refresh_hz} Hz` : "–";
  renderCaps();
  renderMirrorCard();
  show("v-connected");
}

function yes(v) {
  return v === true ? "yes" : v === false ? "no" : "unknown";
}

function renderCaps() {
  const c = state.caps || {};
  const d = c.video?.decode || {};
  const codec = (k, label) => {
    const r = d[k];
    if (!r) return `${label}: unknown`;
    const ok = r.webcodecs === true || r.smooth === true;
    return `${label}: ${ok ? "yes" : r.webcodecs === null && r.smooth === null ? "unknown" : "no"}${r.power_efficient ? " (hardware)" : ""}`;
  };
  const items = [
    `${c.browser ?? "Browser"} on ${platform().platform}`,
    `Screen ${c.screen?.width}×${c.screen?.height} (scale ${c.screen?.dpr})${c.screen?.orientation ? `, ${c.screen.orientation.replace("-primary", "")}` : ""}`,
    `Touch points: ${c.input?.touch_points ?? 0} · pointer: ${c.input?.pointer ?? "unknown"}`,
    [codec("h264", "H.264"), codec("hevc", "HEVC"), codec("av1", "AV1")].join(" · "),
    `WebRTC: ${yes(c.video?.webrtc)} · WebCodecs: ${yes(c.video?.webcodecs)}`,
    c.battery ? `Battery: ${c.battery.level}%${c.battery.charging ? ", charging" : ""}` : "Battery: not shared by this browser",
    c.spatial ? "VR: immersive sessions supported" : null,
  ].filter(Boolean);
  const ul = $("caps-list");
  ul.replaceChildren(...items.map((t) => Object.assign(document.createElement("li"), { textContent: t })));
}

// ---------- pairing form ----------
$("pair-form").addEventListener("submit", (e) => {
  e.preventDefault();
  const code = (state.pairCode ?? $("pair-code").value).replace(/[^0-9A-Za-z]/g, "");
  const name = $("pair-name").value.trim() || defaultName();
  if (code.length < 10) {
    $("pair-error").textContent = "The code has 10 characters.";
    $("pair-error").hidden = false;
    return;
  }
  localStorage.setItem("nexus-vd:name", name);
  $("pair-btn").disabled = true;
  if (!state.ws || state.ws.readyState !== WebSocket.OPEN) {
    connect(true);
    setTimeout(() => ($("pair-btn").disabled = false), 1500);
    return;
  }
  send({ t: "pair", code, name });
});
$("pair-code").addEventListener("input", (e) => {
  const el = e.target;
  el.value = formatCode(el.value);
});

$("btn-reload").addEventListener("click", () => location.reload());

$("btn-forget").addEventListener("click", () => {
  if (!state.host) return;
  if (!confirm(`Forget ${state.host.name}? Also remove this device in NEXUS Hub → Virtual Desktop → Devices.`)) return;
  clearCred(state.host.id);
  state.keepClosed = true;
  state.ws?.close();
  state.pairCode = null;
  showPair();
  connect(true);
});

// ---------- keep-alive, RTT from this side, capability updates ----------
setInterval(() => {
  if (document.visibilityState === "visible") dropIfDead(10000);
  if (state.phase !== "connected") return;
  const n = ++state.pingN;
  state.pings.set(n, performance.now());
  if (state.pings.size > 10) state.pings.delete(state.pings.keys().next().value);
  send({ t: "ping", n });
}, 2000);

async function pushCaps() {
  if (!state.caps) return;
  state.caps.screen = screenInfo();
  state.caps.network = network();
  send({ t: "caps", caps: state.caps });
  if (state.phase === "connected") connected();
}

screen.orientation?.addEventListener?.("change", pushCaps);
batteryManager().then((b) => {
  if (!b) return;
  const upd = () => {
    if (!state.caps) return;
    state.caps.battery = { level: Math.round(b.level * 100), charging: b.charging };
    pushCaps();
  };
  b.addEventListener("levelchange", upd);
  b.addEventListener("chargingchange", upd);
});

document.addEventListener("visibilitychange", async () => {
  if (document.visibilityState !== "visible") return;
  dropIfDead(5000);
  if (!state.ws) connect(true);
  if (state.caps && !state.caps.display.refresh_hz) {
    state.caps.display.refresh_hz = await measureRefresh();
    pushCaps();
  }
});

// ---------- certificate trust and install ----------
async function checkTrust() {
  const ios = /iPhone|iPad|iPod/.test(navigator.userAgent) || (/Macintosh/.test(navigator.userAgent) && navigator.maxTouchPoints > 1);
  let trusted = false;
  if ("serviceWorker" in navigator) {
    try {
      await navigator.serviceWorker.register("/sw.js", { scope: "/" });
      trusted = true;
    } catch {
      trusted = false; // browsers refuse service workers on certificates they don't trust
    }
  }
  const standalone = matchMedia("(display-mode: standalone)").matches || navigator.standalone === true;
  if (!trusted) {
    const steps = ios
      ? [
          ['Open <a href="/nexus-ca.mobileconfig">the NEXUS profile</a> and tap Allow.', true],
          ["Settings → General → VPN & Device Management → NEXUS Virtual Desktop → Install.", false],
          ["Settings → General → About → Certificate Trust Settings → turn on the NEXUS certificate.", false],
          ["Come back and reload this page.", false],
        ]
      : /Android/.test(navigator.userAgent)
        ? [
            ['Download <a href="/nexus-ca.crt" download>the NEXUS certificate</a>.', true],
            ["Settings → Security → More security settings → Install from device storage → CA certificate, and pick nexus-ca.crt.", false],
            ["Reload this page.", false],
          ]
        : [
            ['Download <a href="/nexus-ca.crt" download>the NEXUS certificate</a>.', true],
            ["Add it to your system's or browser's trusted authorities (Windows: double-click → Install → Trusted Root Certification Authorities; macOS: Keychain Access → System → Always Trust).", false],
            ["Reload this page.", false],
          ];
    $("cert-steps").replaceChildren(
      ...steps.map(([html, isHtml]) => {
        const li = document.createElement("li");
        if (isHtml) li.innerHTML = html; // fixed strings above, no outside data
        else li.textContent = html;
        return li;
      }),
    );
    $("v-cert").hidden = false;
  } else if (!standalone) {
    $("install-text").textContent = ios
      ? "Tip: tap Share → Add to Home Screen to keep NEXUS Virtual Desktop as an app. iOS keeps the app's data apart from Safari, so you pair once more inside the app (type the code from NEXUS Hub)."
      : "Tip: install this page as an app from the browser menu (Install app / Add to Home screen).";
    $("v-install").hidden = false;
  }
}

// ---------- start ----------
(function start() {
  const m = location.hash.match(/pair=([0-9A-Za-z-]+)/);
  if (m) {
    state.pairCode = m[1].replace(/-/g, "");
    // keep the one-time code out of history and bookmarks
    history.replaceState(null, "", location.pathname);
  }
  hostLine();
  checkTrust();
  connect(true);
})();

// ---------- screen mirroring ----------
const mv = {
  open: false, // viewer shown
  mode: "mirror", // or "extend" (this device is an extra display)
  info: null, // StreamInfo from the host
  host: null, // last mirror_stats
  statsOn: localStorage.getItem("nexus-vd:stats") === "1",
  lastKeyReq: 0,
  barTimer: null,
  wakeLock: null,
  wantControl: localStorage.getItem("nexus-vd:control") === "1", // turn Control on by itself
  controlPending: false,
  toastTimer: null,
};
const RESUME = "nexus-vd:mirroring";

const player = new Player($("screen"), {
  needKey() {
    const now = performance.now();
    if (now - mv.lastKeyReq < 500) return;
    mv.lastKeyReq = now;
    send({ t: "keyframe_request" });
  },
  error(msg) {
    send({ t: "mirror_stop" });
    closeViewer(msg, true);
  },
  firstFrame() {
    $("v-status").hidden = true;
    sessionStorage.setItem(RESUME, mv.mode);
    renderControl();
    if (mv.wantControl && !control.on && !mv.controlPending) startControl();
    hideBarSoon();
  },
});

function chosenQuality() {
  const preset = $("mirror-quality").value;
  if (preset !== "custom") return { preset };
  return {
    preset,
    height: Number($("c-height").value),
    fps: Number($("c-fps").value),
    kbps: Math.round(Number($("c-mbps").value || 8) * 1000),
  };
}

function saveQuality() {
  localStorage.setItem("nexus-vd:quality", JSON.stringify(chosenQuality()));
}

function loadQuality() {
  try {
    const q = JSON.parse(localStorage.getItem("nexus-vd:quality") || "null");
    if (!q) return;
    $("mirror-quality").value = q.preset ?? "";
    if (q.preset === "custom") {
      $("c-height").value = String(q.height ?? 1080);
      $("c-fps").value = String(q.fps ?? 30);
      $("c-mbps").value = String((q.kbps ?? 8000) / 1000);
    }
  } catch {}
  $("custom-fields").hidden = $("mirror-quality").value !== "custom";
}

function renderMirrorCard(error) {
  const btn = $("btn-mirror");
  let problem = null;
  if (!webCodecsAvailable()) {
    problem = "This browser can't show the screen: it has no WebCodecs video decoder. It needs Safari or iOS 16.4 or newer, Chrome or Edge 94 or newer, or Firefox 130 or newer.";
  } else if (state.features && state.features.mirror === false) {
    problem = "The NEXUS on this computer is too old for screen mirroring. Update NEXUS Hub.";
  }
  btn.disabled = !!problem;
  const noExtend = !!problem || !(state.features && state.features.extend);
  $("btn-extend").disabled = noExtend;
  $("extend-note").hidden = !!problem || !noExtend;
  $("extend-note").textContent = noExtend && !problem ? "Extra displays need NEXUS 1.4 or newer on the computer." : "";
  const e = problem || error;
  $("mirror-error").hidden = !e;
  $("mirror-error").textContent = e ?? "";
}

function viewerStatus(text) {
  if (!mv.open) return;
  $("v-status-text").textContent = text;
  $("v-status").hidden = false;
  showBar();
}

async function openViewer(auto) {
  mv.open = true;
  mv.host = null;
  $("viewer").hidden = false;
  $("v-stats").hidden = !mv.statsOn;
  $("v-stats-btn").setAttribute("aria-pressed", String(mv.statsOn));
  renderControl();
  viewerStatus(auto ? "Resuming…" : "Asking the computer…");
  try {
    mv.wakeLock = await navigator.wakeLock?.request("screen");
  } catch {}
}

function closeViewer(error, isError) {
  if (!mv.open && !error) return;
  mv.open = false;
  controlOff();
  player.stop();
  $("viewer").hidden = true;
  sessionStorage.removeItem(RESUME);
  mv.wakeLock?.release?.().catch(() => {});
  mv.wakeLock = null;
  if (document.fullscreenElement) document.exitFullscreen?.().catch(() => {});
  renderMirrorCard(isError ? error : null);
  if (error && !isError) {
    $("mirror-error").hidden = false;
    $("mirror-error").textContent = error;
  }
}

/// This screen in device pixels, the long side first when held sideways.
function screenSize() {
  const dpr = window.devicePixelRatio || 1;
  let w = Math.round(screen.width * dpr);
  let h = Math.round(screen.height * dpr);
  const landscape = (screen.orientation?.type ?? "").startsWith("landscape") || window.innerWidth > window.innerHeight;
  if (landscape !== w > h) [w, h] = [h, w];
  // keep it within 4K; the scale follows so things stay the same size
  const k = Math.min(1, 3840 / Math.max(w, h));
  return { width: Math.round((w * k) / 2) * 2, height: Math.round((h * k) / 2) * 2, scale: Math.max(1, dpr * k) };
}

function startMsg(mode) {
  const m = { t: "mirror_start", mode, quality: chosenQuality() };
  return mode === "extend" ? { ...m, ...screenSize() } : m;
}

function startMirror(auto = false, mode = "mirror") {
  if (!webCodecsAvailable()) return renderMirrorCard();
  saveQuality();
  mv.mode = mode;
  openViewer(auto);
  send(startMsg(mode));
}

function resumeMirror() {
  const saved = sessionStorage.getItem(RESUME);
  if (mv.open || saved) {
    if (!mv.open) mv.mode = saved === "extend" ? "extend" : "mirror";
    loadQuality();
    if (!mv.open) openViewer(true);
    send(startMsg(mv.mode));
  }
}

$("btn-mirror").addEventListener("click", () => startMirror(false, "mirror"));
$("btn-extend").addEventListener("click", () => startMirror(false, "extend"));
$("mirror-quality").addEventListener("change", () => {
  $("custom-fields").hidden = $("mirror-quality").value !== "custom";
  saveQuality();
});
for (const id of ["c-height", "c-fps", "c-mbps"]) $(id).addEventListener("change", saveQuality);

$("v-stop").addEventListener("click", () => {
  send({ t: "mirror_stop" });
  closeViewer(null);
});
$("v-quality").addEventListener("change", () => {
  const v = $("v-quality").value;
  $("mirror-quality").value = v;
  $("custom-fields").hidden = v !== "custom";
  saveQuality();
  send({ t: "mirror_quality", quality: chosenQuality() });
  viewerStatus("Changing quality…");
  // if only the bitrate changed there is no new format, so hide the note again
  setTimeout(() => player.gotFirst && ($("v-status").hidden = true), 1500);
});
$("v-stats-btn").addEventListener("click", () => {
  mv.statsOn = !mv.statsOn;
  localStorage.setItem("nexus-vd:stats", mv.statsOn ? "1" : "0");
  $("v-stats").hidden = !mv.statsOn;
  $("v-stats-btn").setAttribute("aria-pressed", String(mv.statsOn));
  renderStats();
});
$("v-full").addEventListener("click", async () => {
  const el = $("viewer");
  try {
    if (document.fullscreenElement || document.webkitFullscreenElement) {
      await (document.exitFullscreen?.() ?? document.webkitExitFullscreen?.());
    } else {
      await (el.requestFullscreen?.({ navigationUI: "hide" }) ?? el.webkitRequestFullscreen?.());
      await screen.orientation?.lock?.("landscape").catch(() => {});
    }
  } catch {
    // iPhone Safari has no full screen for pages; add the page to the Home Screen instead.
    viewerStatus("This browser doesn't allow full screen here. Add this page to the Home Screen to use it without the browser bars.");
    setTimeout(() => player.gotFirst && ($("v-status").hidden = true), 4000);
  }
});

function showBar() {
  $("v-bar").classList.remove("hide");
  $("v-handle").hidden = true;
  clearTimeout(mv.barTimer);
}
function hideBarSoon() {
  clearTimeout(mv.barTimer);
  mv.barTimer = setTimeout(() => {
    if (mv.open && player.gotFirst && $("v-status").hidden) {
      $("v-bar").classList.add("hide");
      $("v-handle").hidden = !(control.on || mv.controlPending);
    }
  }, 3000);
}
$("v-handle").addEventListener("click", () => {
  showBar();
  hideBarSoon();
});

// ---------- controlling the computer ----------
const control = new Control($("screen"), $("v-text"), send);
$("v-touch").value = control.touchMode;

function toast(text, ms = 4000) {
  clearTimeout(mv.toastTimer);
  $("v-toast").textContent = text;
  $("v-toast").hidden = !text;
  if (text) mv.toastTimer = setTimeout(() => ($("v-toast").hidden = true), ms);
}

function renderControl() {
  const can = !!(state.features && state.features.input);
  $("v-control").hidden = !can;
  $("v-control").setAttribute("aria-pressed", String(control.on));
  $("v-control").textContent = mv.controlPending ? "Control…" : "Control";
  $("v-kbd").hidden = !control.on;
  $("v-touch").hidden = !control.on || navigator.maxTouchPoints < 1;
}

function startControl() {
  mv.controlPending = true;
  send({ t: "input_start" });
  renderControl();
}

/** Control ends on this side (viewer closed, connection lost); `wantControl` stays. */
function controlOff() {
  control.setOn(false);
  mv.controlPending = false;
  renderControl();
}

function onInputState(m) {
  mv.controlPending = m.state === "waiting";
  if (m.state === "on") {
    control.setOn(true);
    const tip = navigator.maxTouchPoints > 0 && control.touchMode === "mouse"
      ? "You're in control. Tap to click, swipe to scroll, hold then move to drag, hold still or tap with two fingers to right-click."
      : "You can use the computer from here now.";
    toast(mv.wantControl ? "" : tip, 6000);
    mv.wantControl = true;
    localStorage.setItem("nexus-vd:control", "1");
    hideBarSoon();
  } else {
    control.setOn(false);
    if (m.state === "waiting") {
      showBar();
      toast(m.message, 180000);
    } else if (m.state === "denied" || m.state === "error") {
      // asked by hand or not: it won't work by itself, so stop trying
      mv.wantControl = false;
      localStorage.setItem("nexus-vd:control", "0");
      showBar();
      toast(m.message, 10000);
    } else if (m.message) {
      toast(m.message);
    }
  }
  renderControl();
}

$("v-control").addEventListener("click", () => {
  if (control.on || mv.controlPending) {
    send({ t: "input_stop" });
    mv.wantControl = false;
    localStorage.setItem("nexus-vd:control", "0");
    controlOff();
    toast("");
    showBar();
    hideBarSoon();
  } else {
    mv.wantControl = false; // set once it works
    startControl();
  }
});
$("v-kbd").addEventListener("click", () => {
  control.showKeyboard();
  hideBarSoon();
});
$("v-touch").addEventListener("change", () => {
  control.setTouchMode($("v-touch").value);
  hideBarSoon();
});
$("screen").addEventListener("pointerup", () => {
  if (control.on || mv.controlPending) return; // taps are for the computer; the handle shows the bar
  if ($("v-bar").classList.contains("hide")) {
    showBar();
    hideBarSoon();
  } else {
    $("v-bar").classList.add("hide");
  }
});

function fmtKbps(k) {
  return k >= 1000 ? `${(k / 1000).toFixed(1)} Mbit/s` : `${Math.round(k)} kbit/s`;
}

function renderStats() {
  if (!mv.open || !mv.statsOn) return;
  const i = mv.info;
  const p = player.last;
  const h = mv.host;
  const rtt = state.rtt;
  const lines = [];
  if (i) {
    lines.push(`${i.width}×${i.height} ${i.codec || "H.264"} · ${i.preset}`);
    lines.push(`Encoder   ${i.encoder}`);
    if (i.source_kind === "test") lines.push("Source    TEST PATTERN, not your screen");
  }
  lines.push(`Frames    ${p.fps} fps shown${i ? ` (up to ${i.fps})` : ""}`);
  lines.push(`Received  ${fmtKbps(p.kbps)}${h ? ` · encoder set to ${fmtKbps(h.bitrate_kbps)}` : ""}`);
  if (h) lines.push(`Encode    ${h.encode_ms.toFixed(1)} ms on the computer`);
  lines.push(`Network   ${rtt != null ? `${rtt.toFixed(rtt < 10 ? 1 : 0)} ms round trip` : "–"}`);
  lines.push(`Decode    ${p.decode_ms} ms · on screen after ${p.display_ms} ms`);
  if (h && rtt != null) lines.push(`Latency   ≈ ${Math.round(h.encode_ms + rtt / 2 + p.display_ms)} ms (estimate: encode + ½ round trip + decode/draw)`);
  lines.push(`Skipped   ${h ? h.dropped : 0} by the computer · ${player.total.dropped} on this device`);
  $("v-stats").textContent = lines.join("\n");
}

setInterval(() => {
  if (!mv.open || !player.info) return;
  renderStats();
  send({ t: "stats", stats: player.stats() });
}, 1000);

document.addEventListener("visibilitychange", async () => {
  if (document.visibilityState !== "visible" || !mv.open) return;
  send({ t: "keyframe_request" });
  try {
    mv.wakeLock = await navigator.wakeLock?.request("screen");
  } catch {}
});

loadQuality();
