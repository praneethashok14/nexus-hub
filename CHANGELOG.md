# Changelog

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
