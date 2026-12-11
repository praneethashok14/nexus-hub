# NEXUS architecture

NEXUS is a desktop productivity app for CachyOS / Arch with KDE Plasma. It has a
**Rust backend** and an **HTML frontend**, joined by **Tauri 2**. The look is plain
and clean (like a normal KDE app): it follows the system light/dark setting, with
an optional manual theme, accent colour and compact/comfortable density.

## One app, two interfaces

NEXUS is a single program with two windows run by the same Rust process:

- **Dashboard**: the main window with the nine sections.
- **Nexus Search**: a small frameless, always-on-top window (label `search`) opened by
  Meta+Space (`nexus --search`). It is created hidden at start and only shown/hidden,
  so it opens instantly when NEXUS is in the tray.

Both windows load the same frontend bundle (`main.ts` mounts `SearchApp` or `App` by
window label) and call the same Tauri commands, so they share one database, one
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
you picked. Clipboard history stays local and can be paused or turned off.

## Milestones

1. Tauri shell, sidebar, theme, settings, database, wallet.
2. AI Chat with all six providers.
3. Home, System Monitor, Quick Actions, Command Palette, Clipboard.
4. Automation, Extensions, packaging (PKGBUILD, CI, AUR-SUBMIT.md), tests.
