# Changelog

## Unreleased

**NEXUS Notch on macOS.** The Notch now runs on a Mac too.

- It sits above the menu bar on every Space (and over full-screen apps if you allow it).
  Clicks anywhere but the Notch go through to the menu bar and windows underneath.
- On a MacBook with a camera notch, Notch Mode wraps around the real notch: solid black,
  the clock on the left of the camera and the status on the right, opening downwards.
  On other screens it works like on Linux (Island or Notch, below the menu bar or on it).
- Battery from macOS, Reveal in Finder on the Shelf, and Claude Code's cards work as on
  Linux. Now playing and Notifications aren't on the Mac Notch yet, and Shelf items can't
  be dragged out of it on a Mac.

## 2.0.0 (2026-12-17)

NEXUS 2 runs on macOS too, and Virtual Desktop devices can now control the computer.

**macOS port (preview).** NEXUS builds as NEXUS.app / a .dmg for macOS 11 and later.

- Nexus Search opens with **Option+Space** (Cmd+Space is Spotlight). NEXUS registers it
  itself while it's running.
- Apps in Search and on Home come from /Applications, ~/Applications and the system apps,
  with their icons; they open with `open`. Opening files and links uses `open` too.
- macOS versions of the built-in Quick Actions (Terminal, Finder, System Settings, Sleep,
  screenshots, Wi-Fi, Downloads, Software Update, Homebrew, man pages).
- API keys in the login Keychain, notifications through Notification Center, light/dark
  and accent colour from macOS, Start at login as a LaunchAgent, ⌘ in shortcut hints, and
  clicking the Dock icon brings the Dashboard back.
- The NEXUS Notch, Virtual Desktop and the OpenDrop-based AirDrop stay Linux-only for now
  and are hidden on a Mac.
- CI builds the .dmg on a Mac on every push. Nothing changes on Linux.

**Use the computer from your iPad** (Linux). A Virtual Desktop device can now control the computer
while it shows a screen or is an extra display: touch, Apple Pencil, mouse or trackpad, and
a hardware or on-screen keyboard.

- Allow it per device: NEXUS Hub → Virtual Desktop → Devices → **Can control this computer**
  (off by default; turning it off stops the device at once). Then press **Control** on the
  device. The first time, KDE asks whether NEXUS may control the input; the answer is kept
  until you reset it under Settings → Remote control.
- Touch works like on the iPad itself: tap to click, swipe to scroll (a flick glides on),
  hold a moment then move to drag, hold still or tap with two fingers to right-click. Two
  fingers scroll too. If you pick it on the device, touch acts as a touchscreen instead.
- Mouse, trackpad and Pencil move the pointer as you hover. ⌘ acts as Ctrl on Apple
  keyboards. **Keyboard** brings up the on-screen keyboard.
- Input goes through KDE's remote desktop portal and libei; NEXUS needs no extra rights.
  Everything a device holds down is let go when it stops or disconnects.

## 1.6.0 (2026-12-17)

**Notch Mode.** NEXUS Notch now comes in two looks: Settings → Appearance → **Notch Mode**
(also at the top of Settings → NEXUS Notch).

- **Island** is the floating pill you know, unchanged: below the top edge, left, centre or right.
- **Notch** is attached to the top edge like a laptop's camera notch: centred, flat on top
  with rounded bottom corners and soft shoulders into the edge, dark glass, and it opens
  downwards. Everything works the same: music, notifications, the Shelf and drag and drop,
  clipboard, AI, system info and Claude Code's permission and question cards.
- Switching takes effect at once, without a restart, and keeps whatever is open on the
  Notch (a Claude card with a half-typed answer stays as it is). The choice is saved.
- In Notch mode the Notch still stays below a panel at the top of the screen if “Stay below
  a panel” is on; its gap and left/right position apply to Island mode only.

**Virtual Desktop.**

- Fix: when a device's browser didn't accept the computer's certificate, the saved Virtual
  Desktop page showed "Can't reach the computer" instead of the browser's warning. There was
  no way to accept it, and the NEXUS profile that fixes it couldn't be opened either. Page
  loads now go straight to the browser, so its warning appears. A device that is stuck
  already: delete the computer's address in Safari's Website Data once, or open the page
  with the computer's `-nexus.local` address.

## 1.5.1 (2026-12-17)

- Fix: after NEXUS restarted, or the computer slept or changed networks, a Virtual Desktop
  device could stop connecting. NEXUS made a new certificate each time, and a device where
  you had tapped past the browser's warning had only accepted the old one. NEXUS now keeps
  its certificate and only makes a new one for a network address it doesn't cover yet, or
  before it expires. You have to accept it once more after this update; devices with the
  NEXUS certificate installed and trusted don't need to.
- When the page can't connect, it now offers to reload, which brings the browser's question
  back. Refused secure connections are in the log (`journalctl --user -u nexus-vd`).
- Fix: with a monitor attached, an extra display could be placed on top of it.

## 1.5.0 (2026-12-16)

**Claude Code on the Notch.** When Claude Code needs a permission, has a plan to approve or
asks you a question, the Notch opens with it and sends your answer back.

- Permissions show the command or the file change, what Claude says about it, and **Allow**,
  **Allow for this session** (the card says what that covers; it ends with the session and
  no settings file is changed) and **Don't Allow**.
- Questions show every option as a button, several questions at once, and a box for your own
  answer. Plans can be approved, or sent back with what to change.
- Requests queue up, from several Claude sessions too. Esc minimises the card; a mark on the
  Notch shows something is still waiting.
- Claude's own prompt stays open, so you can answer in either place. NEXUS never answers by
  itself: if it's closed, restarted or something fails, Claude just asks as always.
- Turn it on with Settings → NEXUS Notch → **Connect Claude Code**, which adds hooks to
  `~/.claude/settings.json` (Disconnect removes them).
- Not possible with Claude Code: answering questions it only writes as text in a reply,
  sandbox network prompts, and the claude.ai chat or cloud sessions.

## 1.4.3 (2026-12-16)

- Fix: Virtual Desktop worked once on a device and then every new try as an extra display
  failed with "The video pipeline couldn't start". Plasma had remembered the device's
  display as "Replica of" the computer's screen, and NEXUS's command to undo that (1.4.1)
  never took effect: `kscreen-doctor` splits names at dots and the display's name contains
  some, but it reports success anyway. NEXUS now addresses displays by number, checks the
  answer, and undoes "Replica of" before the video starts.
- Fix: for the same reason an extra display ignored its place and scale. It now goes where
  Displays says, and uses the device's own pixel density (things on it get bigger).
- Fix: after the device slept or changed Wi-Fi, its page could hang on a dead connection.
  It now notices within 10 seconds, or right when you come back to it, and reconnects.

## 1.4.2 (2026-12-16)

- Fix: on Wayland the NEXUS Notch stayed invisible after NEXUS started (or after turning the
  Notch on) until its screen was changed in Settings and changed back. Its window was there
  but never painted the first time it was shown. NEXUS now notices that and shows it again
  by itself, right away.

## 1.4.1 (2026-12-16)

- Fix: a device's extra display stayed blank or wouldn't start after its NEXUS display was
  set to "Replica of" (or turned off) in System Settings → Display Configuration. KWin
  remembers that per display, so it came back every time. NEXUS now always turns its
  extra displays back into their own screen when it places them.
- Fix: when the device couldn't reach the computer (NEXUS closed, Virtual Desktop off,
  firewall), Safari showed "FetchEvent.respondWith received an error: Returned response is
  null" instead of a page. The device page now explains what to check, with Try again.

## 1.4.0 (2026-12-14)

**Virtual Desktop, parts 3 and 4: extra displays and layouts.** A paired phone, tablet or
computer can now be a real extra screen of this computer, and setups can be saved.

- On the device, press **Use as extra display**. KWin adds a new virtual screen for it, NEXUS
  places it next to your monitors and streams it to the device; move windows onto it like
  onto a second monitor. The first time, KDE's dialog asks: choose **Share virtual screen**.
- On Plasma 6.8 or newer the new screen has the device's own size and pixel density. Before
  6.8 KWin makes it 1920×1080 and the device shows it letterboxed.
- **Displays** tab: click a device's display to put it right, left, above or below any
  screen and set its scale; NEXUS remembers the place for next time. Devices tab has the
  same setting per device.
- Several devices at once: one can show the screen while others are extra displays. Each
  extra display has its own stream and quality.
- **Sessions** tab: one card per session with live numbers, quality and Stop / Remove
  display.
- **Layouts** tab: save what runs now or build a layout (which device shows the screen,
  which is an extra display, quality). Applying one starts its connected devices and stops
  the rest; while it is active, its devices start by themselves when they connect.
- Using this computer from the device (touch, mouse, keyboard) is still not built.

## 1.3.0 (2026-12-14)

**Virtual Desktop, part 2: screen mirroring.** A paired phone, tablet or computer can now
show this computer's screen in its browser.

- On the device, press **Show screen**. The first time, NEXUS asks you here: **Allow**,
  **Always allow** (this device won't ask again; change it per device in Devices) or
  **Decline**. KDE's own screen-sharing dialog then asks which screen to share; NEXUS keeps
  that choice (Streaming → "Ask again next time" resets it).
- Capture goes through KDE's screen-sharing portal and PipeWire, encoding through GStreamer
  with the graphics card (VA-API, NVENC) when one works, else the CPU (x264). Streaming →
  "H.264 encoders on this computer" tests each one.
- Quality presets: Battery Saver (720p30, 2 Mbit/s), Balanced (1080p30, 6 Mbit/s), High
  Quality (full size, 60 fps, 15 Mbit/s), Low Latency (720p60, 5 Mbit/s) and Custom. Chosen on
  the device before starting and changeable while watching; the default is in Streaming.
- Adaptive quality (on by default): while a device can't keep up, NEXUS skips to the newest
  picture and lowers the bitrate, then raises it again.
- Reconnection: if the connection drops (phone locks, Wi-Fi blips, page reload), the device
  reconnects and the picture resumes without asking again. The capture keeps running 30
  seconds after the last viewer leaves so this is instant.
- Real statistics everywhere: frames per second, bitrate, encode time, round trip, decode
  and display time, skipped frames, on the device (Stats button) and in Sessions.
- Sessions: what is shared, with which encoder, at what size; per device what was sent and
  what the device showed; change quality for everyone; stop one device or all.
- Watching only: touch, mouse and keyboard control come in the next part.
- Package: now depends on `gstreamer`, `gst-plugins-base(-libs)` and `gst-plugin-pipewire`;
  optional `gst-plugins-ugly` (x264) and `gst-plugins-bad` (graphics-card encoders).

## 1.2.0 (2026-12-14)

**NEXUS Virtual Desktop, part 1: pairing devices.** A new **Virtual Desktop** section
(Ctrl+8) is the start of using phones, tablets, other computers and later a Quest headset
with this computer. This release builds the foundation; screen mirroring, remote input and
extra displays come in the next releases (see `docs/VIRTUAL-DESKTOP.md`).

- Off by default. Turning it on starts `nexus-vd-host`, a small service that runs as you
  (never root), through the `nexus-vd` systemd user unit or directly. It opens TCP port
  53318 on the local network only, and stops when you turn Virtual Desktop off or quit NEXUS.
- **Add device** shows a QR code. Scanning it opens the NEXUS Virtual Desktop web app on the
  device (no app store; it can be installed as an app once the device trusts the computer).
  You can also open the address and type the one-time code. Codes last 2 minutes and work once.
- Every device must be **allowed in NEXUS**, with a 6-digit number shown on both screens to
  compare. Being on the same Wi-Fi gives nothing. Each device gets its own secret; removing a
  device cuts it off at once.
- Encrypted with TLS from NEXUS's own certificate authority. Devices can install it once
  (iPhone/iPad profile or a .crt file, with steps on the page) and compare its fingerprint
  with the one in Settings.
- Devices: name, platform, browser, online state, last seen, address, and what the device
  measured and reported (screen, refresh rate, touch/pointer, H.264/HEVC/AV1 decoding,
  battery where the browser shares it). Rename, disconnect, remove.
- Sessions: live connections with round-trip time measured every 2 seconds. Devices
  reconnect by themselves.
- Displays: the current monitor arrangement from KScreen, marked physical or virtual.
- Overview: what this computer has for the next phases (Wayland, Plasma version, PipeWire,
  screen-capture and remote-input portals, GPU, GStreamer, firewall).
- The host announces itself over mDNS as `_nexus-vd._tcp` and `<host>-nexus.local`.
- The new section takes Ctrl+8, so Automation moves to Ctrl+9 (shortcuts follow the sidebar order).
- Package: new `/usr/lib/nexus/nexus-vd-host` and `/usr/lib/systemd/user/nexus-vd.service`;
  optional `libkscreen` and `xdg-desktop-portal-kde`.

## 1.1.0 (2026-12-13)

**NEXUS Drop**: share files with nearby devices, built into the Dashboard (new **Drop**
section, Ctrl+7) and into Nexus Search, the Shelf and Dolphin. One list of nearby devices,
two real protocols:

- **LocalSend** (protocol v2.2, implemented natively in Rust): works with the LocalSend
  apps on Android, iPhone/iPad, Windows, macOS and Linux on the same network. HTTPS with
  the same self-signed identity scheme as LocalSend (and mutual TLS, so a sender can't
  pretend to be another device), multicast discovery plus an optional network scan,
  files, whole folders and text messages, optional PIN. Tested both ways against the
  official LocalSend client (localsend-cli 1.19.1).
- **AirDrop** through OpenDrop (maintained fork, 0.16+) and OWL, which you install
  yourself. It only runs over AWDL (the `awdl0` link OWL creates), so ordinary Wi-Fi is
  never labelled AirDrop. It needs a Wi-Fi card with active monitor mode and frame
  injection; Apple devices must be set to "Everyone for 10 Minutes". Drop → Connections →
  Details checks this computer step by step and says exactly what's missing.
- Incoming transfers always wait for **Accept** (with a desktop notification, declined
  automatically after 2 minutes, or 60 s for AirDrop). Names are checked (no `..`,
  absolute paths or control characters), files are written to a private staging folder
  first, checked for size and checksum, and never replace an existing file or folder
  (`photo (1).jpg`, `Album (1)/`).
- Progress, speed and time left for every transfer, cancel at any time, and history.
- Send from anywhere: drag files onto the Drop page, Alt+Enter (or the share button) on a
  file in Nexus Search, the share button on a Shelf item, Dolphin's right-click
  "Send with NEXUS Drop", or `nexus --drop FILE...`.
- Nothing goes to the internet: only addresses on your local network are contacted.
- Package: `python` and `iw` are new optional dependencies (AirDrop only). The AirDrop
  helper script is GPL-3.0-or-later because it uses OpenDrop; the rest stays MIT.

## 1.0.2 (2026-12-13)

- New NEXUS logo (replaces the one from 1.0.1): the liquid glass tile with the white "N"
  and sparkle, used exactly as designed in Figma. Shipped as PNG sizes from 16 to 512 px
  (the scalable SVG icon is no longer installed, since SVG renderers drop the glass
  effect); also the window/tray icon, sidebar and README.

## 1.0.1 (2026-12-12)

- New NEXUS logo: the blue-to-violet tile with the "N" and sparkle, now in liquid glass
  (translucent glass letters with light edges and soft depth). Used for the app icon
  (16 to 512 px), the window and tray icon, the Dashboard sidebar and the README.

## 1.0.0 (2026-12-12)

First stable release (after 0.2.0). Pick the provider and model everywhere you can Ask AI, and the Shelf drag-out fix.

- NEXUS Notch: the AI panel has provider and model pickers (with the model list from
  the provider, or type any model name). Switching mid-conversation continues the
  same chat with the new model.
- `nexus --ask "question" --provider ID --model NAME` asks with a specific provider
  and model (used by the Ask AI widget in nexus-widgets 1.1.0).
- `nexus --models` prints the turned-on providers and their models as JSON and exits,
  without opening a window.
- Automation's "Ask AI and notify" suggests the provider's models.
- (Already had pickers: AI Chat and Nexus Search's Ask AI.)
- Fixed: dragging an item out of the Shelf into another app didn't work on Plasma.
  The Shelf now starts a native system drag (like Dolphin), so apps get real file
  URLs or text, and NEXUS knows for sure whether the drop was taken before it
  removes the item.

## 0.2.0 (2026-12-12)

NEXUS Notch and AI tools. Both are part of NEXUS itself: same process, settings,
database and AI backend (no new package or app).

- **NEXUS Notch**: a pill-shaped floating island at the top of the screen (Wayland
  layer-shell on Plasma, a dock window on X11). It runs whenever NEXUS runs, even with
  the Dashboard closed.
  - Idle: the time (follows your Plasma 12/24-hour setting) on the left, battery and
    percent with a charging bolt on the right (hidden on desktop PCs), plus the album
    art and a level meter while music plays.
  - Hover or click to expand into panels: Music (MPRIS: art, seek, play/pause/skip),
    Shelf, Notifications (KDE notifications, respects Do Not Disturb), Clipboard (NEXUS
    history), AI (your default provider and model, with tools), System (battery, CPU,
    memory, network) and Shortcuts. Ctrl+1…7 switch panels, Esc closes.
  - Events (a notification, a new song) pop the Notch open for a few seconds, by priority.
  - It never takes keyboard focus unless you click into it; only the pill itself takes
    the mouse, the rest of the top edge stays clickable.
  - **Shelf**: drag files (from Dolphin) or text onto the Notch to keep them; drag them out
    to any app. Stores references only and never copies, moves or deletes your files.
    An item is removed only after a confirmed drop (optional); cancelled drops keep it.
    Reorder, remove one, clear all; kept across restarts; missing files are marked.
  - Settings → NEXUS Notch: on/off, position, screen, margins, over full-screen apps,
    hover or click, panels, animations and speed, theme, size, translucency, clock
    format, seconds/date, battery, notification time, Shelf options. The tray menu has
    Show/Hide NEXUS Notch.
- **AI tools** (like the Ollama app or Alpaca): the AI can search the web (DuckDuckGo
  without an account, your SearXNG, or Ollama web search), read web pages, check the date
  and time, your system, what's playing (and skip/pause), and, if you turn them on, find
  files, read clipboard history and run commands (each command asks you first).
  - Choose default tools in Settings → AI providers → Tools, and per chat with the
    wrench button. Every tool call is shown in the reply. Works with Ollama, OpenAI,
    DeepSeek, Claude and Gemini models that support tool calling; models without tool
    support just answer without them.
  - "Read web pages" refuses addresses on your computer or local network unless you allow it.
- Closing the Dashboard keeps NEXUS running while the Notch is on.

## 0.1.1 (2026-12-11)

- New `nexus --ask "question"`: opens a new AI Chat in the Dashboard and sends the
  question with your default provider and model (starts NEXUS if it isn't running).
  The NEXUS Plasma widgets (`nexus-widgets`) use it for their Ask AI widget.

## 0.1.0 (2026-12-11)

First release.

- Nexus Search (Meta+Space, `nexus --search`): a floating launcher that shares the
  Dashboard's settings, AI providers, commands and extensions. Finds apps, files,
  System Settings pages, commands and chats; ranks exact, then frequent/recent, then
  partial matches; commands that take a word (`aur firefox`, `man tar`). Fallbacks:
  Ask AI (streamed, switch provider/model, open in Dashboard), web search
  (Google by default, configurable) and Run command (shown first, runs only after
  you confirm, live output, cancel).

- Nine sections: Home, AI Chat, Command Palette, System Monitor, Quick Actions,
  Clipboard, Automation, Extensions and Settings, with Ctrl+1…9 shortcuts.
- AI Chat with Ollama (local and external), Anthropic Claude, OpenAI, Google Gemini
  and DeepSeek: streamed replies, stop, regenerate, edit, rename, Markdown export,
  per-chat system prompt, prompt templates. API keys live only in KDE Wallet.
- Customisable Home: add, hide, drag to reorder, resize, reset.
- Command palette (Ctrl+K or `nexus --palette`) with apps, actions, chats,
  commands, prompt templates, a calculator and "Ask AI".
- System monitor: CPU per thread, memory, swap, GPU (AMD/Intel via sysfs, NVIDIA via
  nvidia-smi), disks, network, temperatures, battery, processes with End/Kill.
- Clipboard history through Klipper (works in the background on Wayland), with
  search, pin, pause and a filter for API keys.
- Automation rules: daily, interval, on start, battery low, CPU high → notify,
  run an action, run a command, or ask AI.
- Declarative extensions (commands, prompts, Home widgets); two bundled.
- Light, dark or follow Plasma; Plasma accent colour or your own; compact density;
  configurable sidebar; tray icon; autostart.
