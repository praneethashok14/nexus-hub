// Prevents an extra console window on Windows in release; harmless on Linux.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Claude Code runs this for every request: no window, no GTK.
    if std::env::args().nth(1).as_deref() == Some(nexus_lib::claude::ARG) {
        return nexus_lib::claude::hook_main();
    }
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!(
            "NEXUS {}\n\nUsage: nexus [--search] [--palette] [--section NAME] [--ask TEXT] [--drop FILE...] [--hidden]\n\n  --search         open Nexus Search, the floating search bar (Meta+Space)\n  --palette        open the command palette (in the running NEXUS if there is one)\n  --section NAME   open a section: home, chat, palette, monitor, actions,\n                   clipboard, drop, automation, extensions, settings\n  --ask TEXT       ask AI: opens a new AI Chat and sends TEXT with your default model\n  --drop FILE...   send files or folders with NEXUS Drop (LocalSend / AirDrop)\n  --hidden         start in the tray without showing the window\n",
            env!("CARGO_PKG_VERSION")
        );
        return;
    }
    nexus_lib::run()
}
