//! System statistics. Sampling is on demand: the UI asks only while a page that
//! shows numbers is open, so NEXUS costs nothing in the background.

use serde::Serialize;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;
use sysinfo::{Components, Disks, Networks, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind, Users};

#[derive(Serialize, Clone, Default)]
pub struct Snapshot {
    pub cpu: f32,
    pub cores: Vec<f32>,
    pub cpu_name: String,
    pub cpu_freq_mhz: u64,
    pub mem_total: u64,
    pub mem_used: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    pub load: [f64; 3],
    pub uptime: u64,
    pub net_rx: u64, // bytes per second
    pub net_tx: u64,
    pub net_rx_total: u64,
    pub net_tx_total: u64,
    pub disks: Vec<DiskInfo>,
    pub gpus: Vec<GpuInfo>,
    pub battery: Option<Battery>,
    pub temps: Vec<Temp>,
    pub hostname: String,
    pub os: String,
    pub kernel: String,
}

#[derive(Serialize, Clone)]
pub struct DiskInfo {
    pub name: String,
    pub mount: String,
    pub fs: String,
    pub total: u64,
    pub used: u64,
    pub removable: bool,
}

#[derive(Serialize, Clone, Default)]
pub struct GpuInfo {
    pub name: String,
    pub vendor: String,
    pub busy: Option<f32>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
    pub temp: Option<f32>,
}

#[derive(Serialize, Clone)]
pub struct Battery {
    pub percent: f32,
    pub status: String,
    pub minutes_left: Option<u64>,
    pub power_w: Option<f32>,
}

#[derive(Serialize, Clone)]
pub struct Temp {
    pub label: String,
    pub celsius: f32,
}

#[derive(Serialize, Clone)]
pub struct ProcessRow {
    pub pid: u32,
    pub name: String,
    pub cpu: f32,
    pub memory: u64,
    pub user: String,
    pub cmd: String,
}

pub struct Monitor {
    sys: System,
    nets: Networks,
    disks: Disks,
    comps: Components,
    users: Users,
    last_net: Option<(Instant, u64, u64)>,
    last_disks: Option<Instant>,
    gpu_cache: Option<(Instant, Vec<GpuInfo>)>,
    static_info: (String, String, String),
}

pub struct SysMon(pub Mutex<Option<Monitor>>);

impl SysMon {
    pub fn new() -> Self {
        SysMon(Mutex::new(None))
    }

    fn with<T>(&self, f: impl FnOnce(&mut Monitor) -> T) -> Result<T, String> {
        let mut guard = self.0.lock().map_err(|e| e.to_string())?;
        if guard.is_none() {
            *guard = Some(Monitor::new()?);
        }
        Ok(f(guard.as_mut().unwrap()))
    }

    pub fn snapshot(&self) -> Result<Snapshot, String> {
        self.with(|m| m.snapshot())
    }

    pub fn processes(&self, limit: usize, sort: &str) -> Result<Vec<ProcessRow>, String> {
        self.with(|m| m.processes(limit, sort))
    }

    pub fn cpu_now(&self) -> Result<f32, String> {
        self.with(|m| {
            m.sys.refresh_cpu_usage();
            m.sys.global_cpu_usage()
        })
    }
}

impl Monitor {
    fn new() -> Result<Self, String> {
        let mut sys = System::new().map_err(|e| e.to_string())?;
        sys.refresh_cpu_all();
        sys.refresh_memory();
        let os = System::long_os_version().unwrap_or_else(|_| "Linux".into());
        let kernel = System::kernel_version().unwrap_or_default();
        let host = System::host_name().unwrap_or_default();
        Ok(Self {
            sys,
            nets: Networks::new_with_refreshed_list().map_err(|e| e.to_string())?,
            disks: Disks::new_with_refreshed_list().map_err(|e| e.to_string())?,
            comps: Components::new_with_refreshed_list().map_err(|e| e.to_string())?,
            users: Users::new_with_refreshed_list().map_err(|e| e.to_string())?,
            last_net: None,
            last_disks: None,
            gpu_cache: None,
            static_info: (host, os, kernel),
        })
    }

    fn snapshot(&mut self) -> Snapshot {
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        let cpus = self.sys.cpus();
        let cores: Vec<f32> = cpus.iter().map(|c| c.usage()).collect();
        let cpu_name = cpus.first().map(|c| c.brand().trim().to_string()).unwrap_or_default();
        let cpu_freq_mhz = if cpus.is_empty() { 0 } else { cpus.iter().map(|c| c.frequency()).sum::<u64>() / cpus.len() as u64 };

        // Network: rate since the previous sample, ignoring loopback and virtual links.
        self.nets.refresh(true);
        let (mut rx, mut tx) = (0u64, 0u64);
        for (name, n) in &self.nets {
            if is_physical_iface(&name.to_string_lossy()) {
                rx += n.total_received();
                tx += n.total_transmitted();
            }
        }
        let now = Instant::now();
        let (net_rx, net_tx) = match self.last_net {
            Some((t, prx, ptx)) => {
                let dt = now.duration_since(t).as_secs_f64().max(0.001);
                ((rx.saturating_sub(prx) as f64 / dt) as u64, (tx.saturating_sub(ptx) as f64 / dt) as u64)
            }
            None => (0, 0),
        };
        self.last_net = Some((now, rx, tx));

        if self.last_disks.map(|t| t.elapsed().as_secs() >= 10).unwrap_or(true) {
            self.disks.refresh(true);
            self.last_disks = Some(Instant::now());
        }
        let mut seen = std::collections::HashSet::new();
        let disks = self
            .disks
            .iter()
            .filter(|d| {
                let fs = d.file_system().to_string_lossy();
                !matches!(fs.as_ref(), "tmpfs" | "devtmpfs" | "overlay" | "squashfs" | "efivarfs")
                    && d.total_space() > 0
                    // btrfs subvolumes show the same device many times; keep the first.
                    && seen.insert(d.name().to_string_lossy().to_string())
            })
            .map(|d| DiskInfo {
                name: d.name().to_string_lossy().to_string(),
                mount: d.mount_point().to_string_lossy().to_string(),
                fs: d.file_system().to_string_lossy().to_string(),
                total: d.total_space(),
                used: d.total_space().saturating_sub(d.available_space()),
                removable: d.is_removable(),
            })
            .collect();

        self.comps.refresh(false);
        let mut temps: Vec<Temp> = self
            .comps
            .iter()
            .filter_map(|c| c.temperature().filter(|t| *t > 0.0 && *t < 150.0).map(|t| Temp { label: c.label().to_string(), celsius: t }))
            .collect();
        temps.sort_by(|a, b| a.label.cmp(&b.label));

        let gpus = match &self.gpu_cache {
            Some((t, g)) if t.elapsed().as_millis() < 1900 => g.clone(),
            _ => {
                let g = read_gpus();
                self.gpu_cache = Some((Instant::now(), g.clone()));
                g
            }
        };
        let load = System::load_average().map(|l| [l.one, l.five, l.fifteen]).unwrap_or([0.0; 3]);

        Snapshot {
            cpu: self.sys.global_cpu_usage(),
            cores,
            cpu_name,
            cpu_freq_mhz,
            mem_total: self.sys.total_memory(),
            mem_used: self.sys.used_memory(),
            swap_total: self.sys.total_swap(),
            swap_used: self.sys.used_swap(),
            load,
            uptime: System::uptime().unwrap_or(0),
            net_rx,
            net_tx,
            net_rx_total: rx,
            net_tx_total: tx,
            disks,
            gpus,
            battery: read_battery(Path::new("/sys/class/power_supply")),
            temps,
            hostname: self.static_info.0.clone(),
            os: self.static_info.1.clone(),
            kernel: self.static_info.2.clone(),
        }
    }

    fn processes(&mut self, limit: usize, sort: &str) -> Vec<ProcessRow> {
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_cpu().with_memory().with_user(UpdateKind::OnlyIfNotSet).with_cmd(UpdateKind::OnlyIfNotSet),
        );
        let ncpu = self.sys.cpus().len().max(1) as f32;
        let mut rows: Vec<ProcessRow> = self
            .sys
            .processes()
            .values()
            .filter(|p| p.thread_kind().is_none())
            .map(|p| ProcessRow {
                pid: p.pid().as_u32(),
                name: p.name().to_string_lossy().to_string(),
                cpu: p.cpu_usage() / ncpu,
                memory: p.memory(),
                user: p
                    .user_id()
                    .and_then(|u| self.users.get_user_by_id(u))
                    .map(|u| u.name().to_string())
                    .unwrap_or_default(),
                cmd: p.cmd().iter().map(|s| s.to_string_lossy()).collect::<Vec<_>>().join(" "),
            })
            .collect();
        match sort {
            "memory" => rows.sort_by(|a, b| b.memory.cmp(&a.memory)),
            "name" => rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
            "pid" => rows.sort_by_key(|r| r.pid),
            _ => rows.sort_by(|a, b| b.cpu.partial_cmp(&a.cpu).unwrap_or(std::cmp::Ordering::Equal)),
        }
        rows.truncate(limit);
        rows
    }
}

pub fn kill(pid: u32, force: bool) -> Result<(), String> {
    let me = std::process::id();
    if pid == me || pid <= 1 {
        return Err("Refusing to end that process.".into());
    }
    let sig = if force { "-KILL" } else { "-TERM" };
    let st = std::process::Command::new("kill").arg(sig).arg(pid.to_string()).status().map_err(|e| e.to_string())?;
    if st.success() {
        Ok(())
    } else {
        Err("Couldn't end the process (it may belong to another user).".into())
    }
}

fn is_physical_iface(name: &str) -> bool {
    !(name == "lo"
        || name.starts_with("veth")
        || name.starts_with("docker")
        || name.starts_with("br-")
        || name.starts_with("virbr")
        || name.starts_with("vnet")
        || name.starts_with("tailscale")
        || name.starts_with("tun")
        || name.starts_with("wg"))
}

fn read_trim(p: &Path) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

fn read_num<T: std::str::FromStr>(p: &Path) -> Option<T> {
    read_trim(p)?.parse().ok()
}

pub fn read_battery(root: &Path) -> Option<Battery> {
    let entries = fs::read_dir(root).ok()?;
    let mut bats: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| read_trim(&p.join("type")).as_deref() == Some("Battery") && read_trim(&p.join("scope")).as_deref() != Some("Device"))
        .collect();
    bats.sort();
    let b = bats.first()?;
    let percent: f32 = read_num(&b.join("capacity"))?;
    let status = read_trim(&b.join("status")).unwrap_or_else(|| "Unknown".into());
    // Energy (µWh, µW) or charge (µAh, µA) depending on the driver.
    let (now, full, rate) = if b.join("energy_now").exists() {
        (read_num::<f64>(&b.join("energy_now")), read_num::<f64>(&b.join("energy_full")), read_num::<f64>(&b.join("power_now")))
    } else {
        (read_num::<f64>(&b.join("charge_now")), read_num::<f64>(&b.join("charge_full")), read_num::<f64>(&b.join("current_now")))
    };
    let minutes_left = match (now, full, rate) {
        (Some(n), _, Some(r)) if r > 0.0 && status == "Discharging" => Some((n / r * 60.0) as u64),
        (Some(n), Some(f), Some(r)) if r > 0.0 && status == "Charging" => Some(((f - n).max(0.0) / r * 60.0) as u64),
        _ => None,
    };
    let power_w = read_num::<f64>(&b.join("power_now")).map(|p| (p / 1_000_000.0) as f32).filter(|p| *p > 0.0);
    Some(Battery { percent, status, minutes_left, power_w })
}

fn vendor_name(id: &str) -> &'static str {
    match id {
        "0x1002" => "AMD",
        "0x10de" => "NVIDIA",
        "0x8086" => "Intel",
        _ => "GPU",
    }
}

fn gpu_name(dev: &Path, vendor: &str) -> String {
    // lspci knows the marketing name; fall back to the vendor.
    let slot = fs::read_link(dev).ok().and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_string()));
    if let Some(slot) = slot {
        if let Ok(out) = std::process::Command::new("lspci").args(["-s", &slot, "-mm"]).output() {
            let s = String::from_utf8_lossy(&out.stdout);
            let parts: Vec<&str> = s.split('"').filter(|p| !p.trim().is_empty()).collect();
            if parts.len() >= 4 {
                let name = parts[3];
                let name = name.rsplit_once('[').map(|(_, n)| n.trim_end_matches(']')).unwrap_or(name);
                return format!("{vendor} {name}");
            }
        }
    }
    format!("{vendor} graphics")
}

static GPU_NAMES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn read_gpus() -> Vec<GpuInfo> {
    let mut out = vec![];
    let mut nvidia_seen = false;
    if let Ok(entries) = fs::read_dir("/sys/class/drm") {
        let mut cards: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let n = p.file_name().unwrap().to_string_lossy().to_string();
                n.starts_with("card") && !n.contains('-')
            })
            .collect();
        cards.sort();
        for card in cards {
            let dev = card.join("device");
            let vendor_id = read_trim(&dev.join("vendor")).unwrap_or_default();
            if vendor_id.is_empty() {
                continue;
            }
            let vendor = vendor_name(&vendor_id);
            if vendor == "NVIDIA" {
                nvidia_seen = true;
                continue;
            }
            let key = card.to_string_lossy().to_string();
            let name = {
                let mut cache = GPU_NAMES.lock().unwrap();
                match cache.iter().find(|(k, _)| *k == key) {
                    Some((_, n)) => n.clone(),
                    None => {
                        let n = gpu_name(&dev, vendor);
                        cache.push((key, n.clone()));
                        n
                    }
                }
            };
            let temp = fs::read_dir(dev.join("hwmon"))
                .ok()
                .and_then(|mut d| d.next())
                .and_then(|h| h.ok())
                .and_then(|h| read_num::<f32>(&h.path().join("temp1_input")))
                .map(|t| t / 1000.0);
            out.push(GpuInfo {
                name,
                vendor: vendor.into(),
                busy: read_num(&dev.join("gpu_busy_percent")),
                vram_used: read_num(&dev.join("mem_info_vram_used")),
                vram_total: read_num(&dev.join("mem_info_vram_total")),
                temp,
            });
        }
    }
    if nvidia_seen {
        if let Ok(o) = std::process::Command::new("nvidia-smi")
            .args(["--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu", "--format=csv,noheader,nounits"])
            .output()
        {
            for line in String::from_utf8_lossy(&o.stdout).lines() {
                let f: Vec<&str> = line.split(',').map(str::trim).collect();
                if f.len() == 5 {
                    out.push(GpuInfo {
                        name: f[0].to_string(),
                        vendor: "NVIDIA".into(),
                        busy: f[1].parse().ok(),
                        vram_used: f[2].parse::<u64>().ok().map(|m| m * 1024 * 1024),
                        vram_total: f[3].parse::<u64>().ok().map(|m| m * 1024 * 1024),
                        temp: f[4].parse().ok(),
                    });
                }
            }
        }
        if !out.iter().any(|g| g.vendor == "NVIDIA") {
            out.push(GpuInfo { name: "NVIDIA graphics (install nvidia-utils for stats)".into(), vendor: "NVIDIA".into(), ..Default::default() });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_fake_battery() {
        let dir = std::env::temp_dir().join(format!("nexus-bat-{}", std::process::id()));
        let b = dir.join("BAT0");
        fs::create_dir_all(&b).unwrap();
        for (f, v) in [("type", "Battery"), ("capacity", "42"), ("status", "Discharging"), ("energy_now", "20000000"), ("energy_full", "50000000"), ("power_now", "10000000")] {
            fs::write(b.join(f), v).unwrap();
        }
        let bat = read_battery(&dir).unwrap();
        assert_eq!(bat.percent, 42.0);
        assert_eq!(bat.minutes_left, Some(120));
        assert_eq!(bat.power_w, Some(10.0));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn snapshot_works_here() {
        let m = SysMon::new();
        let s = m.snapshot().unwrap();
        assert!(s.mem_total > 0);
        assert!(!s.cores.is_empty());
        assert!(!m.processes(5, "cpu").unwrap().is_empty());
    }
}
