//! `nexus-vd-host`: the NEXUS Virtual Desktop host service.
//!
//! Started by NEXUS Hub (through the `nexus-vd.service` systemd user unit, or directly)
//! when Virtual Desktop is turned on. Runs as the logged-in user. Opens no network port
//! until the Hub sends its settings over the control socket.

use nexus_vd::host::{control, Host};
use std::path::PathBuf;

struct Logger;

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::max_level()
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) && r.target().starts_with("nexus") {
            // journald adds the time; keep lines short
            eprintln!("{} {}", r.level(), r.args());
        }
    }
    fn flush(&self) {}
}

fn usage() -> ! {
    eprintln!("usage: nexus-vd-host [--socket PATH] [--data DIR] [--verbose]");
    std::process::exit(2);
}

fn main() {
    let mut socket = nexus_vd::proto::socket_path();
    let mut data: Option<PathBuf> = None;
    let mut level = log::LevelFilter::Info;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--socket" => socket = args.next().map(PathBuf::from).unwrap_or_else(|| usage()),
            "--data" => data = Some(args.next().map(PathBuf::from).unwrap_or_else(|| usage())),
            "--verbose" | "-v" => level = log::LevelFilter::Debug,
            "--version" => {
                println!("nexus-vd-host {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            _ => usage(),
        }
    }
    let _ = log::set_logger(&Logger);
    log::set_max_level(level);
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("nexus-vd-host must not run as root. It runs as your user, started by NEXUS Hub.");
        std::process::exit(1);
    }
    let data = data.unwrap_or_else(|| {
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("nexus").join("vd")
    });
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("tokio runtime");
    let code = rt.block_on(async move {
        let host = match Host::new(data) {
            Ok(h) => h,
            Err(e) => {
                log::error!("{e}");
                return 1;
            }
        };
        let listener = match control::bind(&socket) {
            Ok(l) => l,
            Err(e) => {
                log::error!("{e}");
                return 1;
            }
        };
        log::info!("nexus-vd-host {} ready on {}", env!("CARGO_PKG_VERSION"), socket.display());
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        tokio::spawn(control::serve(host.clone(), listener, tx));
        tokio::spawn(host.clone().housekeeping());
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal");
        tokio::select! {
            _ = rx.recv() => log::info!("stopping (asked by NEXUS Hub)"),
            _ = term.recv() => log::info!("stopping (SIGTERM)"),
            _ = tokio::signal::ctrl_c() => log::info!("stopping"),
        }
        host.mirror.stop_all("The computer's NEXUS service stopped.").await;
        host.mdns.lock().unwrap().stop();
        let _ = std::fs::remove_file(&socket);
        0
    });
    rt.shutdown_timeout(std::time::Duration::from_millis(300));
    std::process::exit(code);
}
