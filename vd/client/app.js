// NEXUS Virtual Desktop browser client. Speaks protocol v1 with nexus-vd-host over WSS:
// hello → pair (one-time code, approved on the computer) or auth (saved device secret).
import { measureCaps, defaultName, platform, screenInfo, network, batteryManager, measureRefresh } from "/caps.js";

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
  state.ws = ws;
  // The host speaks first; our hello must be sent before we answer anything.
  let helloSent = null;
  ws.onopen = () => {
    state.retry = 0;
    helloSent = (async () => {
      if (!state.caps) state.caps = await measureCaps().catch(() => ({}));
      const p = platform();
      send({ t: "hello", proto: PROTO, client: { name: savedName(), platform: p.platform, form: p.form, ua: navigator.userAgent.slice(0, 200) }, caps: state.caps });
    })();
  };
  ws.onmessage = async (e) => {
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

function scheduleRetry() {
  state.retry++;
  const delay = Math.min(10000, 1000 * 2 ** Math.min(state.retry - 1, 4));
  if (state.phase !== "connected") {
    $("connecting-title").textContent = "Can't reach the computer";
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
