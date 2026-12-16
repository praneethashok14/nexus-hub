# NEXUS architecture

NEXUS is a desktop productivity app for CachyOS / Arch with KDE Plasma. It has a
**Rust backend** and an **HTML frontend**, joined by **Tauri 2**. The look is plain
and clean (like a normal KDE app): it follows the system light/dark setting, with
an optional manual theme, accent colour and compact/comfortable density.

## One app, two interfaces (and the Notch)

NEXUS is a single program with windows run by the same Rust process:

- **Dashboard**: the main window with the nine sections.
- **Nexus Search**: a small frameless, always-on-top window (label `search`) opened by
  Meta+Space (`nexus --search`). It is created hidden at start and only shown/hidden,
  so it opens instantly when NEXUS is in the tray.

- **NEXUS Notch** (0.2.0): label `notch`, see below.

All windows load the same frontend bundle (`main.ts` mounts `SearchApp`, `NotchApp` or
`App` by window label) and call the same Tauri commands, so they share one database, one
settings document, one AI backend (providers, wallet keys, models), one command
registry and one extension registry. There is no second process and no second
settings or credential store. If NEXUS isn't running, `nexus --search` starts it with
the Dashboard hidden; if it is, the single-instance plugin forwards the flag over D-Bus.
Picking something that belongs in the Dashboard (a chat, a section) hides Search and
shows the Dashboard with it.

Search sources: installed apps (`apps.rs`), an in-memory index of the home folder
refreshed in the background every 10 minutes (`search.rs`, hidden folders and build
folders skipped), KDE settings pages (`kcm_*.desktop`), the command registry
(`actions.rs`: built-in, user and extension commands with descriptions, keywords,
categories, icons and an optional `{arg}`), NEXUS commands and chats. Use counts live
in the `search_usage` table and boost ranking. Fallbacks: Ask AI (same chat backend),
web search (configurable engine) and Run command (`cmd_run`: `sh -c` in its own process
group, output streamed over a channel, `cmd_cancel` kills the group; it only ever runs
after the user presses Run).

## Why Tauri and not Electron

Both give an HTML frontend. Electron ships its own copy of Chromium and Node
(about 150 MB on disk, 150-300 MB of RAM at idle). Tauri uses the system web view
(WebKitGTK, already in Arch's repos) and a Rust process, so the package is a few
MB and idle memory is much lower. That fits the "low resource consumption" goal,
and the backend is Rust as asked. The one trade-off: WebKitGTK is a GTK library,
but it is a normal Arch package that runs fine on Plasma and needs nothing from GNOME.

## Stack

| Part | Choice |
|---|---|
| Backend | Rust, Tauri 2, tokio |
| Frontend | Svelte 5 + TypeScript, built by Vite into static HTML/JS/CSS |
| Data | SQLite via `rusqlite` (bundled), one file in `~/.local/share/nexus/nexus.db` |
| API keys | `keyring` crate → Secret Service (KDE Wallet on Plasma). Never written to a file; no plain-text fallback |
| AI requests | `reqwest` (rustls) streaming, pushed to the UI over Tauri channels |
| System stats | `sysinfo` crate + `/sys` for AMD/Intel GPU + `nvidia-smi` when present |
| Desktop integration | `zbus` (D-Bus): Klipper history, lock screen, notifications; Tauri single-instance plugin (also D-Bus) |
| Clipboard | `arboard` with Wayland data-control, so history works in the background on KWin |
| Packaging | `PKGBUILD` that builds with cargo + npm, `.desktop` file, icon, CI that builds the Arch package |

## NEXUS Notch

A third window of the same process (`notch.rs`, frontend in `src/notch/`). It is a
fixed, transparent, undecorated 760×520 canvas; the pill is drawn and animated in
HTML/CSS inside it, and the frontend reports the pill's rectangles so only they take
input (`gdk_window_input_shape_combine_region`); the rest of the canvas lets clicks
through.

- Placement: on Wayland it becomes a layer-shell surface (namespace `nexus-notch`,
  layer TOP or OVERLAY, anchored top/left/right, exclusive zone 0 or -1, keyboard NONE
  or ON_DEMAND). `libgtk-layer-shell.so.0` is loaded at runtime with `libloading`,
  because the gtk-layer-shell crate is tied to an older gtk-rs than Tauri 2.
  Without it (or on X11) the window is a dock-type window placed at the top.
- Focus: keyboard mode is NONE while collapsed or hover-expanded; ON_DEMAND once
  expanded so a click (e.g. into the AI box) can take focus. It never grabs on its own.
- Data: `media.rs` (MPRIS over zbus, art as data URLs), `notifications.rs` (a D-Bus
  monitor on `org.freedesktop.Notifications.Notify`, KDE's `Inhibited` for DND),
  battery from `/sys/class/power_supply`, clock format from `plasma-localerc` and the
  Digital Clock's `use24hFormat`, network from sysfs + NetworkManager.
- Shelf (`shelf.rs`, table `shelf`): file references (absolute paths) and text, never
  copies. Drag in: Tauri's native file drop events and HTML5 text drops. Drag out:
  a native GTK drag started by `shelf_drag` once the pointer moves 5 px on an item
  (`text/uri-list` with RFC 8089 file URIs plus text targets); the item is removed only
  when GTK's drag ends without `drag-failed` (event `shelf-drag-end`) and the drop
  wasn't back onto the Shelf. WebKit's HTML5 drag wasn't reliable to other apps on Wayland.
- Settings live in `Settings.notch`; `settings_set` re-places the window when its
  position settings change.

## Claude Code on the Notch

`claude.rs` and `src/notch/ClaudeView.svelte`. Claude Code (terminal, IDE, desktop app) runs
a hook command when it's about to ask for a permission (`PermissionRequest`; its questions,
`AskUserQuestion`, and plans, `ExitPlanMode`, come the same way) and takes a decision from
what the command prints. Settings → NEXUS Notch → Connect Claude Code adds
`nexus --claude-hook` to `~/.claude/settings.json`; the button is the only thing that does.

- `nexus --claude-hook` runs before Tauri and GTK start, sends the request over
  `$XDG_RUNTIME_DIR/nexus/claude.sock` (folder mode 0700), waits, prints the decision, and
  confirms it was written. The real list of requests lives in `claude.rs`; the Notch gets
  the whole list on every change (`claude-changed`) and loads it when its page starts.
- Only `claude_respond` (a button) makes a decision. NEXUS closed, the Notch or the option
  off, a timeout (24 h), an error or a broken connection all print nothing, and Claude's own
  prompt, which stays open in parallel, goes on alone. If NEXUS restarts, the hook
  reconnects for up to a minute and the card comes back. Buttons ignore the first 0.7 s, so
  a card that opens under the pointer can't catch a click.
- "Allow for this session" returns `updatedPermissions` with destination `session`: Claude's
  own suggestions, or else the exact command / web domain / MCP tool. Mode switches are
  dropped, except Claude's "accept edits" for file edits. The card says what it covers. No
  narrow rule (for example a command with `*`, a wildcard in rules): the button is off.
- Answered in Claude instead: a cancelled prompt ends the hook, which closes the socket.
  After a Yes Claude leaves the hook running, so `PostToolUse`, `PostToolUseFailure`,
  `PostToolBatch` and `Stop` hooks settle the request, and for Bash the waiting hook also
  looks for the command among Claude's child processes. Those hooks only start NEXUS
  while `claude.waiting` exists.
- Not possible with Claude Code's hooks, so not built: questions Claude writes as ordinary
  text at the end of a reply (there's no request to answer), prompts for a sandboxed
  command's network access, sessions running in the cloud, and the claude.ai chat.
  MCP servers' own forms (`Elicitation`) stay in Claude.
- `NEXUS_RUNTIME_DIR` moves the socket, for tests.

## NEXUS Drop

`src-tauri/src/drop/` with the page `src/pages/Drop.svelte`. One `DropService` (Tauri
managed state) owns the device list, incoming requests, transfers and history (table
`drop_history`); two protocol backends sit behind it and the UI only sees the unified
`Snapshot` (event `drop-changed`, sent at most 4 times a second).

- `localsend.rs`: LocalSend protocol v2.2, native. Identity = self-signed RSA-2048 cert
  (`~/.local/share/nexus/drop/`), fingerprint = uppercase SHA-256 of its DER. Discovery:
  UDP multicast 224.0.0.167:53317 (`announce`, answered with `POST /register` or a UDP
  reply) and an optional /24 HTTP scan. Server: hyper + tokio-rustls, client certificates
  requested and checked against the fingerprint a sender claims; `prepare-upload` waits
  for the user (`DropService::ask`), one session at a time (409), repeated declines or
  wrong PINs get 429. Uploads stream into `~/.cache/nexus/drop/<id>/` (0700), are checked
  for size and SHA-256 (422), then hard-linked into place (`files::place_file`, never
  overwriting). Client: reqwest with a pinned-fingerprint verifier and our client cert,
  never through a proxy, only to local-network addresses (`is_local`).
- `airdrop.rs`: OpenDrop + OWL, both GPL-3.0 and installed by the user. NEXUS runs
  `data/drop/nexus-airdrop-bridge.py` (GPL-3.0-or-later) with the Python from the
  `opendrop` script's shebang and talks JSON lines over stdin/stdout. Auto-accept is off,
  so every AirDrop `/Ask` waits for `decide`. Only started when the AWDL interface exists
  (`check` lists Wi-Fi card, monitor mode, OWL, `awdl0`, OpenDrop, helper). Received files
  land in a staging folder and are moved with `files::place_file`/`place_dir`.
- `files.rs`: name checks (`sanitize_rel_path`), placement without overwriting, folder
  expansion for sending, MIME types.
- Entry points: `drop_stage` (Search Alt+Enter, Shelf), `nexus --drop` (Dolphin service
  menu `data/io.github.praneethashok14.nexus-drop.desktop`), the `cli` event kind `drop`.

## NEXUS Virtual Desktop

Dashboard section `vd` (`src/pages/VirtualDesktop.svelte`), Hub side `src-tauri/src/vd.rs`,
and the `nexus-vd-host` service in `vd/` (its own crate; the Hub uses only its `proto`
types). The service owns the network listener (HTTPS + WSS on port 53318), its CA and
server certificate, pairing, trusted devices (`~/.local/share/nexus/vd/`, secrets stored as
SHA-256 only), mDNS, and screen mirroring (`host/capture.rs`: ScreenCast portal +
GStreamer H.264; `host/mirror.rs`: one shared capture, viewers, approval, adaptive
bitrate, statistics); later also input and virtual outputs.
The Hub keeps the settings (`Settings.vd`) and sends them with `configure` over the local
socket `$XDG_RUNTIME_DIR/nexus/vd.sock` (0600, `SO_PEERCRED` checked). Events from the
service (`changed`, `pair_request`, `view_request`) become the Tauri event `vd-changed` and a
notification. The browser client is plain HTML/JS in `vd/client/`, embedded in the service.
Research, decisions and the phase plan: `docs/VIRTUAL-DESKTOP.md`.

## AI tools

`ai/tools.rs` defines the tools (name, description, JSON-schema parameters) and runs
them; `ai/providers.rs` turns them into each provider's format (Ollama/OpenAI/DeepSeek
`tools` + `tool_calls`, Anthropic `tool_use`/`tool_result`, Gemini
`functionDeclarations`/`functionCall`, echoing Gemini's raw part so its thought
signature survives) and parses tool calls out of the stream. `commands::run_chat` is
the loop: stream a reply; if it asked for tools, run them (emitting
`tool_start`/`tool_end`, or `tool_confirm` for Run command, answered by
`chat_tool_confirm`), add the results to the history and ask again, up to
`ai.tools.max_rounds`; the last round offers no tools so the model must answer. If a
model rejects tools the chat continues without them and shows a notice. A chat's
tools are `conversations.tools` (NULL = defaults from `ai.tools.enabled`); the calls
made for a reply are saved in `messages.tools` and shown above it.

Web search: DuckDuckGo's HTML endpoint, SearXNG JSON, or `ollama.com/api/web_search`
(key in the wallet as `ollama_web`). Web fetch: reqwest with a redirect policy and a
DNS check that refuse local and private addresses unless allowed, HTML reduced to text,
capped at 14,000 characters.

## Layout

```
NEXUS/
  src-tauri/            Rust backend
    src/main.rs         app setup, tray, single instance, CLI (--search, --palette, --section, --ask)
    src/search.rs       Nexus Search: file index, settings pages, usage, web search, run command
    src/db.rs           SQLite connection + migrations
    src/settings.rs     settings stored in SQLite
    src/secrets.rs      wallet access
    src/ai/             providers (one file each), streaming, conversation store
    src/sysmon.rs       CPU, memory, GPU, battery, disks, network, processes
    src/apps.rs         installed apps from .desktop files, launching, recents
    src/actions.rs      built-in and custom quick actions
    src/clipboard.rs    history watcher + Klipper import
    src/automation.rs   rules engine (trigger -> action) with a log
    src/extensions.rs   manifest-based extensions
    src/notch.rs        NEXUS Notch window: layer-shell, input region, status, commands
    src/claude.rs       Claude Code permission prompts and questions: hook, socket, decisions
    src/media.rs        MPRIS players
    src/notifications.rs KDE / freedesktop notifications for the Notch
    src/shelf.rs        Shelf items (file references and text)
    src/ai/tools.rs     AI tools (web search, web fetch, system, media, files, commands)
    src/vd.rs           Virtual Desktop: starts nexus-vd-host, talks to its socket
    src/drop/           NEXUS Drop (LocalSend, AirDrop)
  vd/                   nexus-vd-host service + browser client (vd/client)
  src/                  Svelte frontend, one component per section
  aur/PKGBUILD
```

The frontend never touches the system directly: every action is a Tauri command
in Rust, so permissions stay narrow (Tauri's capability file allows only NEXUS's
own commands).

## Sections

1. **Home**: grid of widgets (greeting/date, system status, CPU, memory, GPU,
   battery, storage, network, recent apps, recent chats, favourite actions, custom
   shortcuts). Edit mode: add, hide, drag to rearrange, resize, reset.
2. **AI Chat**: conversations with any configured provider and model, streamed
   replies, stop, regenerate, rename, delete, export to Markdown, system prompt.
3. **Command Palette**: fuzzy search over apps, actions, sections, chats, settings and
   extension commands. Ctrl+K anywhere; `nexus --palette` can be bound to a global
   shortcut in KDE settings (Wayland doesn't let apps grab global keys themselves).
4. **System Monitor**: live CPU (total and per core), memory, swap, GPU, disks,
   network, temperatures, battery, top processes with "end process".
5. **Quick Actions**: built-ins (lock, suspend, screenshot, KDE settings, ...) and your own
   (command, URL, folder, app). Favourites appear on Home.
6. **Clipboard**: searchable history, pin, copy back, delete, clear, size limit, pause.
7. **Automation**: rules like "daily at 09:00 → action", "battery below 20% → notify",
   "CPU above 90% for 1 min → notify", "on start → action", with a run log.
8. **Extensions**: folders with `manifest.json` that add commands, AI prompt templates
   and Home widgets. Enable, disable, install from folder, remove.
9. **Settings**: appearance, sidebar order/visibility, AI providers, clipboard,
   startup (autostart, start in tray), data (export, clear).

Sidebar shortcuts: Ctrl+1 … Ctrl+9.

## AI providers

Each provider has its own settings (enabled, endpoint, default model, timeout, API
key in the wallet) and one Rust module that builds the request and parses the stream:

| Provider | Endpoint | Stream |
|---|---|---|
| Ollama Local | `http://localhost:11434` (editable) | NDJSON |
| Ollama External | your URL, optional key | NDJSON |
| Anthropic Claude | `https://api.anthropic.com/v1/messages` | SSE |
| OpenAI | `https://api.openai.com/v1/chat/completions` | SSE |
| Google Gemini | `…/v1beta/models/{model}:streamGenerateContent?alt=sse` | SSE |
| DeepSeek | `https://api.deepseek.com/chat/completions` | SSE |

Model lists come from each provider's models endpoint, and a "Test connection"
button checks each one.

## Privacy

No telemetry. Nothing leaves the computer except chat requests to the provider
you picked and the web searches/page reads the AI makes with tools you turned on.
Tools that share local data (file names, clipboard, command output) are off by default. Clipboard history stays local and can be paused or turned off.

## Milestones

1. Tauri shell, sidebar, theme, settings, database, wallet.
2. AI Chat with all six providers.
3. Home, System Monitor, Quick Actions, Command Palette, Clipboard.
4. Automation, Extensions, packaging (PKGBUILD, CI, AUR-SUBMIT.md), tests.
5. 0.2.0: NEXUS Notch with Shelf, AI tools.
6. 1.1.0: NEXUS Drop. 1.2.0: Virtual Desktop part 1 (pairing, devices, status). 1.3.0: Virtual Desktop part 2 (screen mirroring). 1.4.0: extra displays (KWin virtual outputs), layouts. 1.5.0: Claude Code permission prompts and questions on the Notch.
