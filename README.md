<p align="center"><img src="data/icons/nexus-128.png" width="128" height="128" alt="NEXUS logo"></p>

# NEXUS

A productivity hub for KDE Plasma on Arch and CachyOS: Nexus Search (Meta+Space),
the NEXUS Notch (a floating island at the top of the screen), AI chat with six providers and tools, a command palette, a system monitor, quick actions, clipboard history, automation
rules and extensions, in one plain, native-feeling window.

Rust backend (Tauri 2), HTML frontend (Svelte + TypeScript), SQLite storage,
API keys in KDE Wallet. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Install (Arch / CachyOS)

From the AUR (once published):

```sh
paru -S nexus-hub      # or: yay -S nexus-hub
```

Or build it yourself from this folder:

```sh
cd aur && makepkg -si
```

## Run from source

```sh
sudo pacman -S --needed webkit2gtk-4.1 gtk3 libayatana-appindicator cargo npm
npm ci
npm run tauri dev          # live-reloading dev build
npm run tauri build -- --no-bundle   # release binary in src-tauri/target/release/nexus
```

## Using it

| Keys | What |
|---|---|
| Ctrl+1 … Ctrl+9 | Open a section (order follows the sidebar) |
| Meta+Space | Nexus Search (anywhere) |
| Ctrl+K | Command palette inside the Dashboard |
| Ctrl+B | Collapse the sidebar |
| Ctrl+, | Settings |
| Enter / Shift+Enter | Send / new line in chat |

NEXUS has two faces that share everything (settings, AI providers and keys, chats,
commands, extensions, the database): the **Dashboard** (the main window) and
**Nexus Search**, a floating Spotlight-style launcher.

**Nexus Search (Meta+Space):** opens anywhere, even with the Dashboard closed. Type to
find apps, files and folders in your home, System Settings pages, NEXUS commands,
quick actions and extensions; results are ranked by exact match, then what you use
often and recently, then partial matches. ↑/↓ to move, Enter to open, Esc to close.
Some commands take a word: `aur firefox`, `wiki pipewire`, `pacman htop`, `man tar`.
When nothing matches it offers:

- **Ask AI**: streams an answer from your default provider and model (switchable on the
  spot), with *Open in Dashboard* to continue the conversation there.
- **Search Google** (or DuckDuckGo, Bing, Brave, Startpage, Kagi, or your own URL;
  Settings → Nexus Search).
- **Run command**: shows the command, runs it only when you press Run (or Ctrl+Enter),
  streams the output, and can be cancelled. Text you type is never run on its own.

The package registers Meta+Space through Plasma's global shortcuts. If it doesn't work
(another app may own it), set it in System Settings → Keyboard → Shortcuts → NEXUS →
"Nexus Search", or add a command shortcut for `nexus --search`.

**NEXUS Notch:** a pill at the top of the screen with the time and battery. Hover it to
open Music, Shelf, Notifications, Clipboard, AI, System and Shortcuts; notifications and
new songs pop it open briefly. Drag files or text onto it to keep them on the Shelf, and
drag them out into any app (the Shelf only keeps references; your files are never
moved or deleted). Ctrl+1…7 switch panels while it's open, Esc closes it. Change
everything in Settings → NEXUS Notch, or hide it from the tray menu. On Plasma Wayland it
uses the layer-shell protocol (package `gtk-layer-shell`).

**AI tools:** the AI can search the web, read pages, check the time, your system and
music, and (if you allow) find files, read clipboard history and run commands, which
always ask first. Pick defaults in Settings → AI providers → Tools and per chat with the
wrench button; each call shows up in the reply. Your model needs tool support
(e.g. `llama3.1`, `qwen3`, `mistral`, GPT, Claude, Gemini).

**Plasma widgets:** install `nexus-widgets` for desktop and panel widgets
(Nexus Search, Ask AI, System Monitor, Clipboard). They hand everything to NEXUS; Ask AI
uses `nexus --ask "question" [--provider ID] [--model NAME]`, which opens a new AI Chat and sends the question, and `nexus --models`, which prints your turned-on providers and their models as JSON.

**AI providers:** Settings → AI providers. Turn one on, paste the API key (it goes straight
into KDE Wallet, never to a file), click *Test connection*, pick a default model.
For local models install `ollama`, `systemctl enable --now ollama`, then `ollama pull llama3.2`.

**Clipboard:** on Plasma NEXUS reads Klipper's clipboard over D-Bus, so it records copies
even while NEXUS is in the tray. Pause it before copying passwords.

**Automation:** rules run while NEXUS is open or in the tray. Turn on
Settings → Startup → "Start NEXUS when I log in" to keep them running.

## Extensions

A folder with a `manifest.json` in `~/.local/share/nexus/extensions/`. It can add
commands (Quick Actions and palette), AI prompt templates and Home widgets that show a
command's output. See the two bundled ones in [`extensions/`](extensions) and the
"How to make one" button on the Extensions page.

## Data

Everything is in `~/.local/share/nexus/nexus.db`. Settings → Data can export it to JSON
or delete chats and clipboard history. NEXUS sends nothing anywhere except your chat
messages to the AI provider you picked, and, when the AI uses a web tool, the search
or page request it makes. Shelf items are kept in the `shelf` table.

## Development

```sh
npm run check                                   # type-check the frontend
cargo test --manifest-path src-tauri/Cargo.toml # backend tests
```

MIT licence.
