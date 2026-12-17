<p align="center"><img src="data/icons/nexus-128.png" width="128" height="128" alt="NEXUS logo"></p>

# NEXUS

A productivity hub for KDE Plasma on Arch and CachyOS: Nexus Search (Meta+Space),
the NEXUS Notch (a floating island at the top of the screen), AI chat with six providers and tools, a command palette, a system monitor, quick actions, clipboard history, NEXUS Drop file sharing (LocalSend and AirDrop), Virtual Desktop (phones and tablets as mirrors or extra displays), automation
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

## macOS (preview)

NEXUS also builds for macOS 11 or later. There, Nexus Search opens with **Option+Space**
(Cmd+Space stays Spotlight's), apps come from the Applications folders, API keys go in the
login Keychain, and "Start at login" adds a LaunchAgent. Shortcut hints show ⌘ instead of
Ctrl. The NEXUS Notch sits above the menu bar and, on a MacBook with a camera notch, wraps
around it (Notch Mode); Now playing and Notifications aren't on the Mac Notch yet. Virtual
Desktop and NEXUS Drop's OpenDrop-based AirDrop are Linux-only (Drop still sends and receives
with LocalSend).

```sh
npm ci
npx tauri build --bundles app,dmg   # NEXUS.app and a .dmg in src-tauri/target/release/bundle/
```

The CI's `macos` job builds the same .dmg on every push. It isn't signed, so the first time
right-click NEXUS.app → Open (or run `xattr -cr /Applications/NEXUS.app`).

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
| Meta+Space (Option+Space on macOS) | Nexus Search (anywhere) |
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

**Claude Code on the Notch:** press Connect Claude Code in Settings → NEXUS Notch, and the
Notch opens whenever Claude Code needs a permission, has a plan to approve, or asks you a
question. You see the command or file change and choose Allow, Allow for this session or
Don't Allow, or pick or type an answer. Several requests queue up, and minimising the card
(Esc) keeps them waiting with a mark on the Notch. Claude's own prompt stays open too, so
you can answer in either place; NEXUS never answers by itself. Connecting adds hooks to
`~/.claude/settings.json` (Disconnect removes them).

**AI tools:** the AI can search the web, read pages, check the time, your system and
music, and (if you allow) find files, read clipboard history and run commands, which
always ask first. Pick defaults in Settings → AI providers → Tools and per chat with the
wrench button; each call shows up in the reply. Your model needs tool support
(e.g. `llama3.1`, `qwen3`, `mistral`, GPT, Claude, Gemini).

**NEXUS Drop (Ctrl+7):** send files, folders and messages to devices nearby. Drop files
on the page (or use Add files / Add folder), then click a device. Nearby devices show
up from two protocols, in one list:

- **LocalSend**: any device with the free [LocalSend](https://localsend.org) app
  (Android, iPhone, Windows, macOS, Linux) on the same network. Nothing to set up.
  If devices don't appear, click *Scan network*, and allow the ports in your firewall:
  `sudo ufw allow 53317/tcp && sudo ufw allow 53317/udp` (Drop shows the right command).
- **AirDrop**: real AirDrop to iPhones, iPads and Macs, with limits. It needs
  [OWL](https://github.com/seemoo-lab/owl) (an open AWDL implementation, run as root)
  and [OpenDrop](https://github.com/Joss943/opendrop) 0.16+
  (`pipx install git+https://github.com/Joss943/opendrop.git`), and a Wi-Fi card that
  supports *active* monitor mode with frame injection (most built-in Intel cards don't;
  a USB adapter with an Atheros AR9271/AR9280 chip does). OWL takes over that card while
  it runs. On the Apple device, set AirDrop to *Everyone for 10 Minutes* and keep the
  Share sheet open; "Contacts Only" and Bluetooth wake-up aren't possible on Linux. Turn
  it on in Drop → settings, and use *Details* to see what this computer is missing.

Every incoming transfer asks you first. Files go to `~/Downloads` (or the folder you
choose) and never replace an existing file. Send from elsewhere too: Alt+Enter on a file
in Nexus Search, the share button on a Shelf item, Dolphin's right-click
*Send with NEXUS Drop*, or `nexus --drop FILE...`.

**Virtual Desktop (Ctrl+8):** the start of using your phone, tablet or another computer
with this one. Turn it on, press *Add device* and scan the QR code with the device's
camera; then allow the device in NEXUS (both screens show the same number). Paired devices
connect from the browser, and can install the page as an app once they trust NEXUS's
certificate (the page shows how). A paired device can show this computer's screen: press
*Show screen* on it and allow it in NEXUS (KDE asks once which screen to share). Pick a
quality preset on the device; Sessions in NEXUS shows live statistics. Press *Use as
extra display* instead and the device becomes a new screen next to your monitors (KDE
asks once: choose *Share virtual screen*); place it in Displays. Layouts save which device
does what and start them in one click. Controlling the computer from the device comes
next; the plan is in
[`docs/VIRTUAL-DESKTOP.md`](docs/VIRTUAL-DESKTOP.md). If devices can't connect, allow the
port: `sudo ufw allow 53318/tcp`.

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
