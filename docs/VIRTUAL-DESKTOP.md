# NEXUS Virtual Desktop: Phase 0 findings and technical plan

NEXUS Virtual Desktop (NVD) is a section of NEXUS Hub. It lets phones, tablets, other
computers and (later) a Quest headset mirror the desktop, act as extra monitors and
control the computer. This document records what was found in Phase 0, the decisions
taken, and what each later phase has to build. It describes what is true today; anything
not built yet is marked as such.

## 1. What NEXUS Hub already is (inspected)

| Area | What exists | How NVD uses it |
|---|---|---|
| App | Tauri 2, Rust backend, Svelte 5 + TypeScript frontend, one process with windows `main` (Dashboard), `search`, `notch` | NVD is a Dashboard section (`vd`), not a window or app |
| Navigation | `SECTIONS` in `src/lib/state.svelte.ts`, sidebar order/visibility in settings, Ctrl+1…9 | New section "Virtual Desktop", migrated into existing sidebars by `Settings::normalize` |
| UI conventions | `app.css` cards, `page`/`page-head`/`page-body`, `seg` tabs, `badge`, `empty`, Lucide icons via `Icon`, `app.toast`, `confirmAsk` | All NVD screens use these; no new visual identity |
| Settings | One JSON document in SQLite (`settings.rs`), `settings-changed` event | `Settings.vd` holds every NVD preference. The host service keeps no settings of its own |
| Background work | Long-lived services as Tauri managed state (`DropService`), events pushed to the UI | `vd::VdClient` keeps the link to the host service and forwards `vd-changed` |
| Networking | NEXUS Drop: rustls/hyper/tokio-rustls, self-signed identity, LAN-only checks, firewall hints | Same crates and the same "local network only" rule; same firewall detection pattern |
| Notifications | `desktop::notify` (freedesktop D-Bus) | "Device wants to pair" notification |
| Packaging | AUR `nexus-hub`, PKGBUILD builds with cargo + npm | Adds one small binary and a systemd user unit to the same package |

The Hub has no plugin system for Rust code (extensions are manifest-only: commands,
prompts, Home widgets), so NVD is a built-in module like Drop.

## 2. Architecture

```
 NEXUS Hub (Dashboard)                       nexus-vd-host (user service, not root)
 ┌──────────────────────────┐   Unix socket  ┌─────────────────────────────────────┐
 │ Virtual Desktop section  │◄──────────────►│ control API (SO_PEERCRED, 0600)     │
 │  Overview Displays       │  JSON lines    │ pairing + trusted devices           │
 │  Devices Sessions        │                │ TLS identity (local CA + leaf cert) │
 │  Layouts Streaming Set.  │                │ HTTPS + WSS server ◄── LAN clients  │
 │ src-tauri/src/vd.rs      │                │ mDNS advert  _nexus-vd._tcp         │
 │ Settings.vd (SQLite)     │──configure────►│ readiness checks, display list      │
 └──────────────────────────┘                │ later: capture, encode, input,      │
                                             │        virtual outputs              │
                                             └─────────────────────────────────────┘
                                                   ▲ WSS (TLS)
                                    ┌──────────────┴──────────────┐
                                    │ PWA client (served by host) │ phones, tablets, PCs
                                    │ later: native + Quest client│
                                    └─────────────────────────────┘
```

**Why a separate host process.** The spec asks for a service only where system work
needs it. Here it does:

1. Later phases give the process KWin's restricted Wayland interfaces (screencast,
   virtual outputs) and portal input access. Granting those to a small binary is a much
   smaller privilege than granting them to the whole web-view app.
2. Streaming and encoder crashes must not take the Hub down, and closing the Hub window
   must not drop a running session.
3. The network listener lives outside the web-view process.

It runs as the logged-in user (systemd user unit `nexus-vd.service`), never root. It
starts only when Virtual Desktop is turned on in the Hub and opens no network port until
the Hub sends its settings. When it is off, nothing runs.

**Local API.** `$XDG_RUNTIME_DIR/nexus/vd.sock`, directory 0700, socket 0600. Every
connection is checked with `SO_PEERCRED`: only processes of the same user are served.
JSON lines: `{"id":1,"cmd":"status"}` → `{"id":1,"ok":true,"data":…}`; `subscribe`
turns a connection into an event stream. Documented in `vd/src/proto.rs`.

**Code layout.**

- `vd/` – crate `nexus-vd`: `proto.rs` (client protocol + local API types, shared with
  the Hub), and behind the `host` feature the service: `main.rs`, `server.rs`,
  `control.rs`, `pairing.rs`, `store.rs`, `tls.rs`, `mdns.rs`, `platform.rs`,
  `displays.rs`.
- `vd/client/` – the PWA (plain HTML/CSS/ES modules, no build step), embedded into the
  host binary.
- `src-tauri/src/vd.rs` – Hub side: starts/stops the service, talks to the socket,
  Tauri commands, `vd-changed` events.
- `src/pages/VirtualDesktop.svelte` + `src/pages/vd/*.svelte` – the section.

## 3. Platform research and decisions

### 3.1 Genuine extended displays on KDE Plasma Wayland

X11 tricks (xrandr `--setmonitor`, dummy drivers, `evdi` with X) do not apply to KWin
Wayland. What KWin offers:

- **KWin virtual outputs through screencasting.** KWin's `zkde_screencast_unstable_v1`
  protocol has `stream_virtual_output`, and xdg-desktop-portal-kde exposes the same
  thing as the ScreenCast portal source type `VIRTUAL` (bit 4). Either creates a real
  KWin output: it appears in Display Configuration, windows can be moved onto it, and
  its contents arrive as a PipeWire stream. This is what krfb's virtual monitor and
  KRdp use.
- **Known limits.** Before Plasma 6.8 the portal's virtual output was fixed at
  1920×1080 and could not be resized
  ([KDE bug 512620](https://bugs.kde.org/show_bug.cgi?id=512620),
  [485850](https://bugs.kde.org/show_bug.cgi?id=485850)); 6.8 added client-negotiated
  sizes. New virtual outputs have had odd priority/placement
  ([510755](https://bugs.kde.org/show_bug.cgi?id=510755)). The portal route also asks
  the user each time unless a restore token is kept.
- **Alternatives rejected:** VKMS (kernel virtual KMS device) needs root, a kernel module
  and a KWin restart; EVDI (DisplayLink driver) needs a DKMS module and root. Both are
  heavier than what KWin already offers.

**Decision (Phase 4):** use the ScreenCast portal with `VIRTUAL` source type first (no
special KWin permission, user approves once, restore token stored), and the direct
`zkde_screencast_unstable_v1.stream_virtual_output` route as an option for the service
(needs a `.desktop` file with `X-KDE-Wayland-Interfaces=zkde_screencast_unstable_v1`
and an absolute `Exec`, which the package can ship). Resolution changes need Plasma ≥ 6.8;
on older Plasma the UI will say so instead of pretending. Position/rotation of virtual
outputs are set through KScreen like any other output. NVD will never call mirroring
"extension": the Displays view marks every output as physical or virtual from KScreen's
own data.

### 3.2 Screen capture (Phase 2)

ScreenCast portal (`MONITOR` sources) → PipeWire node → encoder. Works on Plasma 6 and
also GNOME. The KDE portal remembers permission with `persist_mode=2` restore tokens,
which NVD stores per session.

### 3.3 Streaming and codecs (Phase 2)

| Client | WebRTC H.264 | WebCodecs `VideoDecoder` | HEVC |
|---|---|---|---|
| iOS/iPadOS Safari | yes | 16.4+ | Safari only, WebCodecs |
| Android Chrome | yes | yes | depends on device |
| Desktop Chrome/Edge | yes | yes | with hardware support |
| Firefox | yes | 130+ desktop | no |

(Sources: [caniuse VideoDecoder](https://caniuse.com/mdn-api_videodecoder).)

**Decision as built in 1.3.0** (changed from the plan below after building): H.264 over the
existing WSS connection, decoded with WebCodecs and drawn on a canvas. See 3.3.1.

**Original plan:** H.264 is the baseline every client can decode in hardware. Transport:
**WebRTC** (UDP, congestion control, jitter buffer, works on every target browser).
Encoding with GStreamer (`pipewiresrc` → `vah264enc`/`vaapih264enc` on AMD/Intel,
`nvh264enc` on NVIDIA, `x264enc` software fallback) and `webrtcbin`, driven from the
service. The client sends its measured decoder support in `hello`; the host picks the
codec per client (HEVC/AV1 only when both sides report support). Statistics come from
WebRTC `getStats()` on the client and encoder timestamps on the host; nothing is shown
that wasn't measured. Fallback if WebRTC turns out unreliable on a network: H.264 over
the existing WSS connection decoded with WebCodecs.

#### 3.3.1 What 1.3.0 does

- Capture: `ashpd` ScreenCast (`MONITOR`, cursor embedded, `persist_mode=2`, restore token
  in `~/.local/share/nexus/vd/screencast.token`), registered as the Hub's app id so the KDE
  dialog names NEXUS. One capture is shared by every viewing device.
- Pipeline (in the service, gstreamer-rs): `pipewiresrc (keepalive 1 s) → videoscale →
  videoconvert → videorate (drop-only, max fps) → caps → leaky queue → encoder → h264parse
  (SPS/PPS before every keyframe) → appsink`. Encoders tried in order vah264enc,
  vah264lpenc, nvh264enc, vaapih264enc, then x264enc (zerolatency, ultrafast, no
  B-frames) and openh264enc; each one is test-encoded once before use.
- Transport: one binary WebSocket message per access unit, 14-byte header (type, keyframe
  flag, sequence, capture time). `mirror_started` announces size/codec before the first
  frame and whenever it changes. The browser converts to avcC + length-prefixed NAL units,
  which every WebCodecs implementation accepts.
- Why not WebRTC yet: `webrtcbin` needs ICE/DTLS/SRTP plumbing and a signalling path for
  little gain on a LAN, while WSS + WebCodecs works on every target (Safari 16.4+, Chrome
  94+, Firefox 130+) and reuses the paired, encrypted connection. The cost is TCP
  head-of-line blocking: a lost packet delays the frames behind it. NEXUS counters that
  with a 6-frame queue per viewer: when it is full the host skips to the next keyframe
  (and asks the encoder for one), and adaptive quality lowers the bitrate 25% per 2 s
  while that happens and raises it 15% after 8 calm seconds. WebRTC stays an option for
  Wi-Fi with heavy loss and for Phase 6.
- Approval: `mirror_start` from a device without "Always allow" creates a request shown in
  the Hub (90 s). "Allow" grants the device while connected and for 2 minutes after it
  drops, so reconnects resume without asking.
- Statistics (all measured): host fps and kbit/s per second, capture → encoded time
  (frame age at the encoder input plus time inside the encoder), per viewer frames/bytes
  sent and frames skipped; device fps, arrival → decoded and arrival → drawn time, frames
  skipped. The client's latency figure is labelled an estimate (encode + half RTT +
  decode/draw).
- Test hook: `NEXUS_VD_TEST_SOURCE=1` streams GStreamer's test pattern instead of the
  screen; every place that shows the source says so.

#### 3.3.2 Extra displays and layouts (1.4.0, Phases 4 and 5)

- Sessions: the host now runs any number of capture sessions. One **mirror** session (a real
  screen) is shared by every device that shows the screen; each device used as an **extra
  display** has its own **extend** session, with its own virtual output, pipeline and
  encoder. Status lists them in `sessions`.
- Virtual outputs: `mirror_start {mode: "extend", width, height, scale}` (device pixels and
  devicePixelRatio, measured by the page) opens the ScreenCast portal with source type
  `VIRTUAL`. xdg-desktop-portal-kde asks KWin for a virtual output named
  `Virtual-virtual-xdp-kde-io.github.praneethashok14.nexus[-n]`, which becomes a real
  screen: windows can be moved onto it and it shows in KScreen. When the session ends the
  portal closes and KWin removes the output. The virtual choice has its own restore token
  (`screencast-virtual.token`); portal starts are serialized because each start replaces it.
- Size: Plasma 6.8+ (KWin commit 452707eb) sizes the virtual output from the stream's
  format, so the host puts a capsfilter with the device's size right after `pipewiresrc`.
  Before 6.8 KWin fixes it at 1920×1080; NEXUS streams that and the device letterboxes it,
  and the automatic scale stays 100%. The version comes from `kwin_wayland --version`
  (then `plasmashell --version`).
- Placement: the new output is found by diffing `kscreen-doctor -j` before and after the
  portal starts, then placed with one `kscreen-doctor output.X.scale.S output.A.position.x,y …`
  call (every output's position shifted so the arrangement starts at 0,0). Each device
  stores `placement {side right|left|above|below, relative_to output or "" = primary, scale
  0 = device's pixel ratio}`; the Hub's Displays tab (click a NEXUS display) and Devices tab
  change it and move a showing display at once. Real monitors are never moved except to
  keep the arrangement at 0,0.
- Layouts (`layouts.json`): `{id, name, entries [{device, mode, quality, placement}]}` and
  one active layout. Applying stops devices outside it, sends `start {mode, quality}` to
  connected devices in it, and stores their placements; a device in the active layout gets
  `start` right after it signs in, so it starts by itself. "Save what runs now" builds a
  layout from the running sessions.
- Approval: the same Allow / Always allow / Decline, with the request saying whether the
  device wants to view or to be an extra display.
- Tested in the cloud only, with the test source and a fake `kscreen-doctor` (it logs the
  arguments and applies them to a JSON file): sizes, placement maths, several sessions at
  once, layouts. Not yet tested against a real KWin virtual output.

### 3.4 Input (Phase 3, built in 1.7.0)

Wayland does not let ordinary clients inject input. Route: the **RemoteDesktop portal**
(KDE implements it; version 2's `ConnectToEIS` gives a **libei** connection for pointer,
keyboard and touch). `uinput` is rejected: it needs the `input` group (effectively
root-equivalent for input).

- Permission, twice: each device has "Can control this computer" in the Hub (off by
  default; turning it off stops the device at once), and KDE's own remote control dialog
  asks once. Its answer is kept with a restore token (`remotedesktop.token`,
  `persist_mode=2`); the Hub's Remote control card ends the session and forgets it.
- A device may send input only while it shows a screen (mirror or extra display). The host
  refuses `input_start` otherwise, and drops input from connections that didn't start.
- One portal session and libei connection serve every device. It opens on the first
  `input_start` and closes 20 s after the last device stops. libei's event stream isn't
  `Send`, so it runs on its own thread with a current-thread tokio runtime.
- Coordinates: the client sends 0–1 across the picture (letterboxing removed). The host
  maps them onto the screen that picture shows: the extra display's KScreen output, or
  for a mirror the output at the position the portal reported (else the primary one).
  libei's region for that screen (matched by mapping id or position) wins over KScreen's
  geometry, since libei drops positions outside its regions. Positions are clamped inside.
- Keys go by DOM `code` → evdev, so the computer's layout decides the character. Text from
  an on-screen keyboard (which reports no reliable codes) goes as `text` and is typed as
  on a US layout. Everything a device holds (keys, buttons, touches) is let go when it
  stops, disconnects or loses permission.
- Client (`vd/client/input.js`): mouse, trackpad and Apple Pencil act as a mouse (hover
  moves the pointer). Touch acts as a mouse by default, with iPadOS's own gestures: tap =
  click, swipe = scroll (gliding on after a flick), hold 0.3 s then move = drag, hold still
  0.7 s = right click, two fingers = scroll, two-finger tap = right click. Scrolling moves
  3 desktop pixels per finger pixel. Or touch acts as a touchscreen.
  ⌘ acts as Ctrl on Apple devices. The bar hides; a small handle brings it back.
- Test hook: `NEXUS_VD_TEST_EIS=<socket>` connects to an EIS server instead of the portal
  (tested in the cloud with reis's demo server, logging what arrives).

### 3.5 PWA client

- Served by the host over HTTPS at `https://<ip>:53318/` (also `https://<host>.local:53318/`
  where mDNS name resolution works). Installable (manifest + service worker).
- **TLS trust is the main browser limit.** The host creates its own certificate
  authority on first start (`~/.local/share/nexus/vd/`). Until a device trusts that
  CA, the browser shows a warning; after one tap-through the page works, but browsers
  will not register a service worker, so it can't be installed or used offline. The
  page offers the CA as `/nexus-ca.crt` and as an iOS profile `/nexus-ca.mobileconfig`
  with steps. The CA's SHA-256 fingerprint is shown in the Hub and on the pairing page
  to compare.
- **iOS home-screen apps have separate storage from Safari.** A device paired in Safari
  must pair again inside the installed app; the PWA supports typing the pairing code
  for that, no camera needed.
- Browsers cannot create native extended displays or see mDNS. The PWA does mirroring
  and input; extended displays on a browser client are just a stream of a KWin virtual
  output (that is genuine extension, because the output exists on the host).

### 3.6 Discovery and pairing (Phase 1, built)

1. Hub → Virtual Desktop → Add device. The service creates a one-time code
   (10 characters, base32, 2 minutes) and the Hub shows a QR code for
   `https://<ip>:53318/#pair=<code>` plus the typed form.
2. The phone's camera opens the link. The page shows the computer's name and CA
   fingerprint, asks for a device name, and sends `pair` over WSS with its measured
   capabilities.
3. Both screens show the same 6-digit check number (derived from the code and the
   request id). The Hub asks "Allow <name> to connect?". Nothing is trusted until the
   user presses Allow. A notification is shown if the Hub window is hidden.
4. On Allow the host creates a 256-bit device secret, stores only its SHA-256, and sends
   the secret to the device, which keeps it in local storage. Later connections send
   `auth {device, secret}` over TLS.
5. Revoke deletes the stored hash and closes the connection at once.

Wrong codes are rate-limited per address (5 per minute) and a code dies after 10 wrong
tries in total. Only private/LAN addresses are accepted. Being on the same Wi-Fi gives
nothing without an approved pairing.

Discovery: the service announces `_nexus-vd._tcp` over mDNS (for future native
clients) and the Hub shows the LAN addresses. Browsers can't browse mDNS, so for the PWA
the QR code or typed address is the discovery step.

### 3.7 VR (Phase 7)

Meta Quest: the Quest Browser supports WebXR, so a WebXR client can render several NVD
streams on curved quads with controller and hand input, reusing the same protocol
(`caps.spatial = true`). A native OpenXR client (Android NDK) is the fallback if WebXR
video texture performance is not enough. The protocol already carries a `form` and
capability list so the host can treat a headset as a spatial client.

## 4. Client protocol v1

WSS `/ws`, JSON text frames (binary frames reserved for media later).

```
client → host  hello   {proto:1, client:{name, platform, form, ua}, caps:{...}}
host → client  hello   {proto:1, host:{id, name, ca_fingerprint}, features:{mirror:false, extend:false, input:false}}
client → host  pair    {code, name}            → host: pair_wait {check}
                                                → host: paired {device, secret} | denied {reason}
client → host  auth    {device, secret}        → host: welcome {device:{id,name}} | denied
host → client  ping    {n}  → client pong {n}  (round-trip time, measured by the host)
client → host  caps    {...}                    (updated capabilities, e.g. battery)
host → client  revoked {}                       then close
client → host  input_start {} / input_stop {}  → host: input_state {state, message}
client → host  input {ev:[{k:"move",x,y} | {k:"button",b,down} | {k:"scroll",dx,dy,discrete}
               | {k:"scroll_stop"} | {k:"key",code,down} | {k:"text",s}
               | {k:"touch",id,phase,x,y} | {k:"release"}]}
```

`caps` are measured by the client, never assumed: screen size × devicePixelRatio,
orientation, touch points, pointer type, hover, H.264/HEVC/AV1/VP9 decode support from
`VideoDecoder.isConfigSupported`, WebRTC availability, fullscreen, wake lock, gamepads,
measured refresh rate, battery (only where the browser exposes it), network type (only
where exposed). The Hub labels them "reported by the device".

## 5. Roadmap status

| Phase | Content | Status |
|---|---|---|
| 0 | Inspection, research, this plan | done |
| 1 | Hub section, overview, host service + local API, mDNS, QR pairing, PWA, devices (rename/revoke/disconnect), real RTT, display list, readiness checks | built in 1.2.0 |
| 2 | Portal capture → GStreamer H.264 → WSS + WebCodecs, quality presets, adaptive bitrate, real stats, reconnection, viewing approval | built in 1.3.0 |
| 3 | RemoteDesktop portal + libei input, per-device input permission, coordinate mapping | built in 1.7.0 |
| 4 | Virtual outputs (portal `VIRTUAL`), placement through KScreen, arrangement editor | built in 1.4.0 |
| 5 | Several clients and displays, saved layouts, session management | built in 1.4.0 |
| 6 | iOS/Android polish, native clients where browsers fall short | not started |
| 7 | Quest client (WebXR first, OpenXR fallback) | not started |

The Hub shows unbuilt parts as "not built yet" text, never as working buttons.
