//! Reads every metric straight from the kernel (/proc, /sys) and NVIDIA's NVML.
use nvml_wrapper::{
    Nvml,
    enum_wrappers::device::{Clock, PcieUtilCounter, TemperatureSensor, TemperatureThreshold},
    enums::device::UsedGpuMemory,
};
use std::{
    collections::HashMap,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Instant,
};

#[derive(Clone, Default)]
pub struct Snapshot {
    pub host: String,
    pub kernel: String,
    pub uptime: f64,
    pub load: String,
    pub cpu: Cpu,
    pub mem: Mem,
    pub nvidia: Vec<Nvidia>,
    pub nvidia_note: Option<String>,
    pub igpu: Option<Igpu>,
    pub disks: Vec<Disk>,
    pub mounts: Vec<Mount>,
    pub nets: Vec<Net>,
    pub sensors: Vec<Sensor>,
    pub battery: Option<Battery>,
    pub ac_online: Option<bool>,
    pub procs: Vec<Proc>,
}
#[derive(Clone, Default)]
pub struct Cpu {
    pub model: String,
    pub usage: Option<f32>,
    pub cores: Vec<Core>,
    pub governor: String,
    pub epp: String,
    pub profile: String,
    pub throttle_events: Option<u64>,
    pub package_w: Option<f32>,
    pub system_w: Option<f32>,
    pub power_denied: bool,
}
#[derive(Clone, Default)]
pub struct Core {
    pub usage: f32,
    pub mhz: Option<f32>,
}
/// All values in bytes.
#[derive(Clone, Default)]
pub struct Mem {
    pub total: u64,
    pub available: u64,
    pub free: u64,
    pub cached: u64,
    pub buffers: u64,
    pub shared: u64,
    pub slab: u64,
    pub dirty: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}
#[derive(Clone, Default)]
pub struct Nvidia {
    pub name: String,
    pub driver: String,
    pub vbios: Option<String>,
    pub asleep: bool,
    pub temp: Option<f32>,
    pub slowdown_temp: Option<f32>,
    pub usage: Option<u32>,
    pub mem_ctrl: Option<u32>,
    pub encoder: Option<u32>,
    pub decoder: Option<u32>,
    pub mem_used: Option<u64>,
    pub mem_total: Option<u64>,
    pub power_w: Option<f32>,
    pub power_limit_w: Option<f32>,
    pub clock: Option<u32>,
    pub clock_max: Option<u32>,
    pub mem_clock: Option<u32>,
    pub mem_clock_max: Option<u32>,
    pub fan_pct: Option<u32>,
    pub pstate: Option<String>,
    pub throttle: Option<String>,
    pub pcie: Option<String>,
    pub pcie_tx: Option<f64>,
    pub pcie_rx: Option<f64>,
}
#[derive(Clone, Default)]
pub struct Igpu {
    pub active: Option<f32>,
    pub mhz: Option<f32>,
    pub max_mhz: Option<f32>,
}
#[derive(Clone, Default)]
pub struct Disk {
    pub name: String,
    pub model: String,
    pub size: u64,
    pub read_bps: f64,
    pub write_bps: f64,
    pub busy: f32,
    pub total_read: u64,
    pub total_written: u64,
}
#[derive(Clone, Default)]
pub struct Mount {
    pub device: String,
    pub path: String,
    pub fs: String,
    pub total: u64,
    pub used: u64,
    pub avail: u64,
}
#[derive(Clone, Default)]
pub struct Net {
    pub name: String,
    pub state: String,
    pub rx_bps: f64,
    pub tx_bps: f64,
    pub rx_total: u64,
    pub tx_total: u64,
    pub errors: u64,
    pub link_mbps: Option<i64>,
    pub signal_dbm: Option<f32>,
    pub addrs: Vec<String>,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Temp,
    Fan,
    Volt,
    Amp,
    Watt,
}
#[derive(Clone, Debug)]
pub struct Sensor {
    pub chip: String,
    pub label: String,
    pub kind: Kind,
    pub value: f32,
    /// Hardware limit reported by the driver (temperature limit or fan maximum).
    pub limit: Option<f32>,
}
impl Sensor {
    pub fn key(&self) -> String {
        format!("{} / {}", self.chip, self.label)
    }
}
#[derive(Clone, Default)]
pub struct Battery {
    pub model: String,
    pub status: String,
    pub percent: Option<f32>,
    pub volts: Option<f32>,
    pub amps: Option<f32>,
    pub watts: Option<f32>,
    pub health: Option<f32>,
    pub cycles: Option<u64>,
}
#[derive(Clone, Default)]
pub struct Proc {
    pub pid: u32,
    pub name: String,
    pub user: String,
    pub cpu: f32,
    pub rss: u64,
    pub threads: u32,
    pub gpu_mem: Option<u64>,
    /// None when the kernel refuses (processes of other users).
    pub io_bps: Option<f64>,
}

fn text(p: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}
fn num<T: std::str::FromStr>(p: impl AsRef<Path>) -> Option<T> {
    text(p)?.parse().ok()
}
fn list(p: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(p)
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    v.sort();
    v
}
fn fname(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// (busy, total) jiffies from the numbers of one /proc/stat cpu line.
/// guest time is already part of user time, so only the first 8 fields count.
pub fn cpu_times(line: &str) -> Option<(u64, u64)> {
    let f: Vec<u64> = line.split_whitespace().skip(1).take(8).map_while(|x| x.parse().ok()).collect();
    if f.len() < 5 {
        return None;
    }
    let total: u64 = f.iter().sum();
    Some((total - f[3] - f[4], total))
}

pub struct ProcStat {
    pub name: String,
    pub ticks: u64,
    pub threads: u32,
    pub start: u64,
    pub rss_pages: u64,
}
/// Process names may contain spaces and parentheses, so split on the last ')'.
pub fn parse_proc_stat(s: &str) -> Option<ProcStat> {
    let (a, b) = (s.find('(')?, s.rfind(')')?);
    let f: Vec<&str> = s.get(b + 1..)?.split_whitespace().collect();
    let g = |i: usize| f.get(i).and_then(|x| x.parse::<u64>().ok());
    Some(ProcStat {
        name: s.get(a + 1..b)?.to_string(),
        ticks: g(11)? + g(12)?,
        threads: g(17)? as u32,
        start: g(19)?,
        rss_pages: g(21)?,
    })
}

struct Rapl {
    path: PathBuf,
    package: bool,
    range: u64,
    last: Option<u64>,
}

pub struct Collector {
    nvml: Result<Nvml, String>,
    model: String,
    host: String,
    kernel: String,
    users: HashMap<u32, String>,
    rapl: Vec<Rapl>,
    last: Instant,
    ticks: u64,
    cpu_prev: Vec<(u64, u64)>,
    disk_prev: HashMap<String, [u64; 3]>,
    net_prev: HashMap<String, (u64, u64)>,
    proc_prev: HashMap<(u32, u64), (u64, Option<u64>)>,
    rc6_prev: Option<u64>,
    slow: HashMap<PathBuf, Vec<Sensor>>,
}

impl Collector {
    pub fn new() -> Self {
        let model = text("/proc/cpuinfo")
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("model name"))
                    .and_then(|l| l.split_once(':'))
                    .map(|x| x.1.trim().to_string())
            })
            .unwrap_or_default();
        let users = text("/etc/passwd")
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.split(':').collect();
                Some((f.get(2)?.parse().ok()?, f[0].to_string()))
            })
            .collect();
        let rapl = list("/sys/class/powercap")
            .into_iter()
            .filter_map(|p| {
                let name = text(p.join("name"))?;
                // The mmio copy repeats the same package counter.
                if fname(&p).contains("mmio") || !(name.starts_with("package") || name == "psys") {
                    return None;
                }
                Some(Rapl {
                    package: name.starts_with("package"),
                    range: num(p.join("max_energy_range_uj")).unwrap_or(0),
                    path: p.join("energy_uj"),
                    last: None,
                })
            })
            .collect();
        Self {
            nvml: Nvml::init().map_err(|e| e.to_string()),
            model,
            host: text("/proc/sys/kernel/hostname").unwrap_or_default(),
            kernel: text("/proc/sys/kernel/osrelease").unwrap_or_default(),
            users,
            rapl,
            last: Instant::now(),
            ticks: 0,
            cpu_prev: vec![],
            disk_prev: HashMap::new(),
            net_prev: HashMap::new(),
            proc_prev: HashMap::new(),
            rc6_prev: None,
            slow: HashMap::new(),
        }
    }

    pub fn sample(&mut self) -> Snapshot {
        let now = Instant::now();
        // Zero on the first sample, which has no earlier reading to compare with.
        let dt = if self.ticks == 0 { 0.0 } else { (now - self.last).as_secs_f64() };
        self.last = now;
        let mut s = Snapshot {
            host: self.host.clone(),
            kernel: self.kernel.clone(),
            uptime: text("/proc/uptime")
                .and_then(|t| t.split_whitespace().next()?.parse().ok())
                .unwrap_or(0.0),
            load: text("/proc/loadavg")
                .map(|t| t.split_whitespace().take(3).collect::<Vec<_>>().join("  "))
                .unwrap_or_default(),
            cpu: self.cpu(dt),
            mem: mem(),
            igpu: self.igpu(dt),
            disks: self.disks(dt),
            mounts: mounts(),
            nets: self.nets(dt),
            sensors: self.sensors(),
            ..Default::default()
        };
        (s.battery, s.ac_online) = power_supplies();
        let mut gpu_mem = HashMap::new();
        self.nvidia(&mut s, &mut gpu_mem);
        s.procs = self.procs(dt, &gpu_mem);
        self.ticks += 1;
        s
    }

    fn cpu(&mut self, dt: f64) -> Cpu {
        let stat = text("/proc/stat").unwrap_or_default();
        let times: Vec<_> = stat.lines().take_while(|l| l.starts_with("cpu")).filter_map(cpu_times).collect();
        let usage: Vec<f32> = if self.cpu_prev.len() == times.len() {
            times
                .iter()
                .zip(&self.cpu_prev)
                .map(|(n, o)| 100.0 * n.0.saturating_sub(o.0) as f32 / n.1.saturating_sub(o.1).max(1) as f32)
                .collect()
        } else {
            vec![]
        };
        self.cpu_prev = times;
        let base = "/sys/devices/system/cpu";
        let mut c = Cpu {
            model: self.model.clone(),
            usage: usage.first().copied(),
            cores: usage
                .iter()
                .skip(1)
                .enumerate()
                .map(|(i, u)| Core {
                    usage: *u,
                    mhz: num::<f32>(format!("{base}/cpu{i}/cpufreq/scaling_cur_freq")).map(|k| k / 1000.0),
                })
                .collect(),
            governor: text(format!("{base}/cpu0/cpufreq/scaling_governor")).unwrap_or_default(),
            epp: text(format!("{base}/cpu0/cpufreq/energy_performance_preference")).unwrap_or_default(),
            profile: text("/sys/firmware/acpi/platform_profile").unwrap_or_default(),
            throttle_events: num(format!("{base}/cpu0/thermal_throttle/package_throttle_count")),
            ..Default::default()
        };
        for r in &mut self.rapl {
            match fs::read_to_string(&r.path) {
                Ok(t) => {
                    let Ok(e) = t.trim().parse::<u64>() else { continue };
                    if let (Some(o), true) = (r.last, dt > 0.0) {
                        let d = if e >= o { e - o } else { e + r.range.saturating_sub(o) };
                        let w = Some((d as f64 / 1e6 / dt) as f32);
                        if r.package { c.package_w = w } else { c.system_w = w }
                    }
                    r.last = Some(e);
                }
                Err(e) => c.power_denied |= e.kind() == std::io::ErrorKind::PermissionDenied,
            }
        }
        c
    }

    fn igpu(&mut self, dt: f64) -> Option<Igpu> {
        let card = list("/sys/class/drm").into_iter().find(|p| p.join("gt/gt0/rc6_residency_ms").exists())?;
        let rc6: Option<u64> = num(card.join("gt/gt0/rc6_residency_ms"));
        let active = match (rc6, self.rc6_prev) {
            // RC6 is the GPU's sleep state; the rest of the interval it was awake.
            (Some(n), Some(o)) if dt > 0.0 && n >= o => {
                Some((100.0 - (n - o) as f64 / (dt * 10.0)).clamp(0.0, 100.0) as f32)
            }
            _ => None,
        };
        self.rc6_prev = rc6;
        Some(Igpu {
            active,
            mhz: num(card.join("gt_act_freq_mhz")),
            max_mhz: num(card.join("gt_max_freq_mhz")),
        })
    }

    fn disks(&mut self, dt: f64) -> Vec<Disk> {
        let mut out = vec![];
        for p in list("/sys/block") {
            let name = fname(&p);
            if ["loop", "ram", "zram", "dm-"].iter().any(|x| name.starts_with(x)) {
                continue;
            }
            let f: Vec<u64> = text(p.join("stat"))
                .unwrap_or_default()
                .split_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect();
            let size = num::<u64>(p.join("size")).unwrap_or(0) * 512;
            if f.len() < 10 || size == 0 {
                continue;
            }
            let cur = [f[2] * 512, f[6] * 512, f[9]];
            let old = self.disk_prev.insert(name.clone(), cur).unwrap_or(cur);
            let rate = |i: usize| if dt > 0.0 { cur[i].saturating_sub(old[i]) as f64 / dt } else { 0.0 };
            out.push(Disk {
                model: text(p.join("device/model")).unwrap_or_default(),
                size,
                read_bps: rate(0),
                write_bps: rate(1),
                busy: (rate(2) / 10.0).min(100.0) as f32,
                total_read: cur[0],
                total_written: cur[1],
                name,
            });
        }
        out
    }

    fn nets(&mut self, dt: f64) -> Vec<Net> {
        let wifi = text("/proc/net/wireless").unwrap_or_default();
        let mut addrs = addresses();
        let mut out = vec![];
        for p in list("/sys/class/net") {
            let name = fname(&p);
            if name == "lo" {
                continue;
            }
            let st = |k: &str| num::<u64>(p.join("statistics").join(k)).unwrap_or(0);
            let cur = (st("rx_bytes"), st("tx_bytes"));
            let old = self.net_prev.insert(name.clone(), cur).unwrap_or(cur);
            let rate = |a: u64, b: u64| if dt > 0.0 { a.saturating_sub(b) as f64 / dt } else { 0.0 };
            out.push(Net {
                state: text(p.join("operstate")).unwrap_or_default(),
                rx_bps: rate(cur.0, old.0),
                tx_bps: rate(cur.1, old.1),
                rx_total: cur.0,
                tx_total: cur.1,
                errors: st("rx_errors") + st("tx_errors") + st("rx_dropped") + st("tx_dropped"),
                link_mbps: num::<i64>(p.join("speed")).filter(|x| *x > 0),
                signal_dbm: wifi
                    .lines()
                    .find_map(|l| l.trim().strip_prefix(&format!("{name}:")))
                    .and_then(|l| l.split_whitespace().nth(2)?.trim_end_matches('.').parse().ok()),
                addrs: addrs.remove(&name).unwrap_or_default(),
                name,
            });
        }
        out
    }

    fn sensors(&mut self) -> Vec<Sensor> {
        let mut out = vec![];
        for p in list("/sys/class/hwmon") {
            let chip = text(p.join("name")).unwrap_or_default();
            // These two take 15-30 ms per read (firmware calls), so poll them every third sample.
            let slow = chip == "dell_smm" || chip == "nvme";
            if slow && !self.ticks.is_multiple_of(3)
                && let Some(v) = self.slow.get(&p)
            {
                out.extend(v.iter().cloned());
                continue;
            }
            let v = hwmon(&p, &chip);
            if slow {
                self.slow.insert(p, v.clone());
            }
            out.extend(v);
        }
        for p in list("/sys/class/thermal") {
            let Some(t) = text(p.join("type")) else { continue };
            // Placeholders, or copies of hwmon sensors.
            if !fname(&p).starts_with("thermal_zone") || t.starts_with("INT3400") || t.starts_with("iwlwifi") || t == "x86_pkg_temp" {
                continue;
            }
            let Some(v) = num::<f32>(p.join("temp")) else { continue };
            let hint = match t.as_str() {
                "TMEM" => " (memory area)",
                "TCPU" => " (CPU area)",
                "TVGA" => " (GPU area)",
                "TSKN" => " (case skin)",
                "NGFF" => " (M.2 slot)",
                _ => "",
            };
            out.push(Sensor {
                chip: "Firmware thermal zones".into(),
                label: format!("{t}{hint}"),
                kind: Kind::Temp,
                value: v / 1000.0,
                limit: None,
            });
        }
        out
    }

    fn nvidia(&self, s: &mut Snapshot, gpu_mem: &mut HashMap<u32, u64>) {
        let nvml = match &self.nvml {
            Ok(n) => n,
            Err(e) => {
                s.nvidia_note = Some(format!("NVIDIA data unavailable: {e}"));
                return;
            }
        };
        let driver = nvml.sys_driver_version().unwrap_or_default();
        for i in 0..nvml.device_count().unwrap_or(0) {
            let Ok(d) = nvml.device_by_index(i) else { continue };
            // Querying a sleeping laptop GPU would wake it and drain the battery.
            let asleep = d.pci_info().ok().is_some_and(|p| {
                let id = p.bus_id.to_lowercase();
                let id = &id[id.len().saturating_sub(12)..];
                text(format!("/sys/bus/pci/devices/{id}/power/runtime_status")).as_deref() == Some("suspended")
            });
            let mut g = Nvidia {
                name: d.name().unwrap_or_else(|_| "NVIDIA GPU".into()),
                driver: driver.clone(),
                asleep,
                ..Default::default()
            };
            if asleep {
                s.nvidia.push(g);
                continue;
            }
            g.vbios = d.vbios_version().ok();
            g.temp = d.temperature(TemperatureSensor::Gpu).ok().map(|x| x as f32);
            g.slowdown_temp = d.temperature_threshold(TemperatureThreshold::Slowdown).ok().map(|x| x as f32);
            if let Ok(u) = d.utilization_rates() {
                (g.usage, g.mem_ctrl) = (Some(u.gpu), Some(u.memory));
            }
            g.encoder = d.encoder_utilization().ok().map(|u| u.utilization);
            g.decoder = d.decoder_utilization().ok().map(|u| u.utilization);
            if let Ok(m) = d.memory_info() {
                (g.mem_used, g.mem_total) = (Some(m.used), Some(m.total));
            }
            g.power_w = d.power_usage().ok().map(|x| x as f32 / 1000.0);
            g.power_limit_w = d.enforced_power_limit().ok().map(|x| x as f32 / 1000.0);
            g.clock = d.clock_info(Clock::Graphics).ok();
            g.clock_max = d.max_clock_info(Clock::Graphics).ok();
            g.mem_clock = d.clock_info(Clock::Memory).ok();
            g.mem_clock_max = d.max_clock_info(Clock::Memory).ok();
            g.fan_pct = d.fan_speed(0).ok();
            g.pstate = d.performance_state().ok().map(|p| format!("P{}", p.as_c()));
            g.throttle = d.current_throttle_reasons().ok().map(|r| {
                let names: Vec<_> = r.iter_names().map(|(n, _)| n.to_lowercase().replace('_', " ")).collect();
                if names.is_empty() { "none".into() } else { names.join(", ") }
            });
            if let (Ok(cg), Ok(cw), Ok(mg), Ok(mw)) = (
                d.current_pcie_link_gen(),
                d.current_pcie_link_width(),
                d.max_pcie_link_gen(),
                d.max_pcie_link_width(),
            ) {
                g.pcie = Some(format!("Gen {cg} x{cw} (max Gen {mg} x{mw})"));
            }
            g.pcie_tx = d.pcie_throughput(PcieUtilCounter::Send).ok().map(|k| k as f64 * 1024.0);
            g.pcie_rx = d.pcie_throughput(PcieUtilCounter::Receive).ok().map(|k| k as f64 * 1024.0);
            // A process can be in both lists with the same total, so take the max, not the sum.
            let mut here: HashMap<u32, u64> = HashMap::new();
            for p in [d.running_graphics_processes(), d.running_compute_processes()].into_iter().flatten().flatten() {
                if let UsedGpuMemory::Used(b) = p.used_gpu_memory {
                    let e = here.entry(p.pid).or_default();
                    *e = b.max(*e);
                }
            }
            for (pid, b) in here {
                *gpu_mem.entry(pid).or_default() += b;
            }
            if let Some(t) = g.temp {
                s.sensors.push(Sensor {
                    chip: "NVIDIA GPU".into(),
                    label: "Core".into(),
                    kind: Kind::Temp,
                    value: t,
                    limit: g.slowdown_temp,
                });
            }
            if let Some(w) = g.power_w {
                s.sensors.push(Sensor {
                    chip: "NVIDIA GPU".into(),
                    label: "Board power".into(),
                    kind: Kind::Watt,
                    value: w,
                    limit: g.power_limit_w,
                });
            }
            s.nvidia.push(g);
        }
    }

    fn procs(&mut self, dt: f64, gpu_mem: &HashMap<u32, u64>) -> Vec<Proc> {
        // SAFETY: sysconf has no preconditions.
        let (hz, page) = unsafe { (libc::sysconf(libc::_SC_CLK_TCK) as f64, libc::sysconf(libc::_SC_PAGESIZE) as u64) };
        let mut prev = HashMap::new();
        let mut out = vec![];
        for e in fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
            // The process may exit at any moment; just skip it then.
            let Some(st) = text(e.path().join("stat")).and_then(|t| parse_proc_stat(&t)) else { continue };
            let io = text(e.path().join("io")).map(|t| {
                t.lines()
                    .filter(|l| l.starts_with("read_bytes") || l.starts_with("write_bytes"))
                    .filter_map(|l| l.split_once(": ")?.1.parse::<u64>().ok())
                    .sum::<u64>()
            });
            let uid = e.metadata().map(|m| m.uid()).unwrap_or(0);
            let key = (pid, st.start);
            let old = self.proc_prev.get(&key).copied();
            prev.insert(key, (st.ticks, io));
            out.push(Proc {
                pid,
                name: st.name,
                user: self.users.get(&uid).cloned().unwrap_or_else(|| uid.to_string()),
                cpu: match old {
                    Some(o) if dt > 0.0 => (st.ticks.saturating_sub(o.0) as f64 / hz / dt * 100.0) as f32,
                    _ => 0.0,
                },
                rss: st.rss_pages * page,
                threads: st.threads,
                gpu_mem: gpu_mem.get(&pid).copied(),
                io_bps: io.map(|n| match old {
                    Some((_, Some(o))) if dt > 0.0 => n.saturating_sub(o) as f64 / dt,
                    _ => 0.0,
                }),
            });
        }
        self.proc_prev = prev;
        out
    }
}

fn hwmon(p: &Path, chip: &str) -> Vec<Sensor> {
    let nice = match chip {
        "coretemp" => "Intel CPU".into(),
        "k10temp" | "zenpower" => "AMD CPU".into(),
        "nvme" => "NVMe SSD".into(),
        "dell_smm" => "Dell system board".into(),
        "BAT0" | "BAT1" => "Battery".into(),
        c if c.starts_with("iwlwifi") => "Wi-Fi card".into(),
        c if c.starts_with("ucsi_source") => format!("USB-C port {}", c.trim_start_matches(|x| x != ':').trim_matches([':', '0'])),
        c => c.to_string(),
    };
    let mut names: Vec<(String, u32, Kind, f32)> = list(&p.to_string_lossy())
        .iter()
        .filter_map(|f| {
            let n = fname(f);
            let stem = n.strip_suffix("_input").or_else(|| n.strip_suffix("_average"))?;
            let digits = stem.find(|c: char| c.is_ascii_digit())?;
            let (kind, div) = match &stem[..digits] {
                "temp" => (Kind::Temp, 1000.0),
                "fan" => (Kind::Fan, 1.0),
                "in" => (Kind::Volt, 1000.0),
                "curr" => (Kind::Amp, 1000.0),
                "power" => (Kind::Watt, 1e6),
                _ => return None,
            };
            Some((n.clone(), stem[digits..].parse().ok()?, kind, div))
        })
        .collect();
    names.sort_by_key(|x| (x.2 as u8, x.1));
    names
        .into_iter()
        .filter_map(|(file, i, kind, div)| {
            let value = num::<f32>(p.join(&file))? / div;
            let stem = file.rsplit_once('_')?.0;
            let read = |k: &str| num::<f32>(p.join(format!("{stem}_{k}"))).map(|x| x / div);
            // Some NVMe sensors report 65261 °C as "no limit".
            let limit = match kind {
                Kind::Temp => read("crit").or_else(|| read("max")).filter(|x| (1.0..150.0).contains(x)),
                Kind::Fan => read("max").filter(|x| *x > 0.0),
                _ => None,
            };
            let label = text(p.join(format!("{stem}_label"))).filter(|l| !l.is_empty()).unwrap_or_else(|| {
                let k = match kind {
                    Kind::Temp => "Temperature",
                    Kind::Fan => "Fan",
                    Kind::Volt => "Voltage",
                    Kind::Amp => "Current",
                    Kind::Watt => "Power",
                };
                if kind == Kind::Fan || chip == "dell_smm" { format!("{k} {i}") } else { k.into() }
            });
            Some(Sensor { chip: nice.clone(), label, kind, value, limit })
        })
        .collect()
}

fn mem() -> Mem {
    let t = text("/proc/meminfo").unwrap_or_default();
    let m: HashMap<&str, u64> = t
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            Some((k, v.split_whitespace().next()?.parse::<u64>().ok()? * 1024))
        })
        .collect();
    let g = |k: &str| m.get(k).copied().unwrap_or(0);
    Mem {
        total: g("MemTotal"),
        available: g("MemAvailable"),
        free: g("MemFree"),
        cached: g("Cached"),
        buffers: g("Buffers"),
        shared: g("Shmem"),
        slab: g("Slab"),
        dirty: g("Dirty"),
        swap_total: g("SwapTotal"),
        swap_free: g("SwapFree"),
    }
}

fn mounts() -> Vec<Mount> {
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for l in text("/proc/mounts").unwrap_or_default().lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() < 3 || !f[0].starts_with("/dev/") || f[0].starts_with("/dev/loop") || !seen.insert(f[0].to_string()) {
            continue;
        }
        let path = f[1].replace("\\040", " ");
        let Ok(c) = std::ffi::CString::new(path.clone()) else { continue };
        // SAFETY: c is a valid C string and v a writable statvfs; v is read only on success.
        let v = unsafe {
            let mut v: libc::statvfs = std::mem::zeroed();
            if libc::statvfs(c.as_ptr(), &mut v) != 0 {
                continue;
            }
            v
        };
        out.push(Mount {
            device: f[0].into(),
            path,
            fs: f[2].into(),
            total: v.f_blocks * v.f_frsize,
            used: v.f_blocks.saturating_sub(v.f_bfree) * v.f_frsize,
            avail: v.f_bavail * v.f_frsize,
        });
    }
    out
}

fn addresses() -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    // SAFETY: the list from getifaddrs is walked while valid and freed once; each address
    // is cast only after checking its family.
    unsafe {
        let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut head) != 0 {
            return out;
        }
        let mut p = head;
        while !p.is_null() {
            let a = &*p;
            p = a.ifa_next;
            if a.ifa_addr.is_null() {
                continue;
            }
            let ip = match (*a.ifa_addr).sa_family as i32 {
                libc::AF_INET => {
                    let s = &*(a.ifa_addr as *const libc::sockaddr_in);
                    std::net::Ipv4Addr::from(u32::from_be(s.sin_addr.s_addr)).to_string()
                }
                libc::AF_INET6 => {
                    let s = &*(a.ifa_addr as *const libc::sockaddr_in6);
                    std::net::Ipv6Addr::from(s.sin6_addr.s6_addr).to_string()
                }
                _ => continue,
            };
            let name = std::ffi::CStr::from_ptr(a.ifa_name).to_string_lossy().into_owned();
            out.entry(name).or_default().push(ip);
        }
        libc::freeifaddrs(head);
    }
    out
}

fn power_supplies() -> (Option<Battery>, Option<bool>) {
    let (mut bat, mut ac) = (None, None);
    for p in list("/sys/class/power_supply") {
        match text(p.join("type")).as_deref() {
            Some("Mains") => ac = num::<u8>(p.join("online")).map(|x| x == 1),
            Some("Battery") if bat.is_none() && text(p.join("scope")).as_deref() != Some("Device") => {
                let g = |k: &str| num::<f32>(p.join(k));
                let volts = g("voltage_now").map(|x| x / 1e6);
                let amps = g("current_now").map(|x| x.abs() / 1e6);
                bat = Some(Battery {
                    model: text(p.join("model_name")).unwrap_or_default(),
                    status: text(p.join("status")).unwrap_or_default(),
                    percent: g("capacity"),
                    volts,
                    amps,
                    watts: g("power_now").map(|x| x / 1e6).or_else(|| Some(volts? * amps?)),
                    health: g("charge_full")
                        .zip(g("charge_full_design"))
                        .or_else(|| g("energy_full").zip(g("energy_full_design")))
                        .map(|(a, b)| 100.0 * a / b),
                    // Many laptops report 0 when they do not count cycles.
                    cycles: num::<u64>(p.join("cycle_count")).filter(|x| *x > 0),
                });
            }
            _ => {}
        }
    }
    (bat, ac)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cpu_line_ignores_guest_time() {
        assert_eq!(cpu_times("cpu0 100 0 50 800 50 0 0 0 40 0"), Some((150, 1000)));
        assert_eq!(cpu_times("cpu"), None);
    }
    #[test]
    fn process_name_with_parens_and_spaces() {
        let s = "42 (a (b) c) S 1 1 1 0 -1 0 0 0 0 0 7 3 0 0 20 0 5 0 999 1000 250 0";
        let p = parse_proc_stat(s).unwrap();
        assert_eq!((p.name.as_str(), p.ticks, p.threads, p.start, p.rss_pages), ("a (b) c", 10, 5, 999, 250));
    }
}
