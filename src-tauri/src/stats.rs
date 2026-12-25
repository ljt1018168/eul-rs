use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use sysinfo::{Disks, Networks, ProcessesToUpdate, System};

use crate::battery::read_battery;
use crate::smc;
use crate::sys_extra::{vm_memory_breakdown, CpuSplit};

pub type NetPrev = HashMap<String, (u64, u64, Instant)>;

pub fn build_snapshot(
    sys: &System,
    nets: &[Value],
    disks: &Disks,
    bat: Value,
    smc_val: Value,
    cpu_split: Option<(f64, f64, f64, f64)>,
    vm_breakdown: Option<Value>,
) -> Value {
    // ---- CPU ----
    let cores: Vec<Value> = sys
        .cpus()
        .iter()
        .map(|c| json!({ "usage": (c.cpu_usage() * 100.0).round() / 100.0 }))
        .collect();
    let total_usage = sys.global_cpu_usage();
    let freq: f64 = sys
        .cpus()
        .iter()
        .map(|c| c.frequency() as f64)
        .sum::<f64>()
        / sys.cpus().len().max(1) as f64;
    let la = System::load_average();
    let cpu = json!({
        "usage": (total_usage * 100.0).round() / 100.0,
        "cores": cores,
        "freqMhz": freq,
        "loadAvg": [la.one, la.five, la.fifteen],
        "uptimeSec": System::uptime(),
        "coreCount": sys.cpus().len(),
        "user": cpu_split.map(|c| (c.0 * 100.0).round() / 100.0),
        "system": cpu_split.map(|c| (c.1 * 100.0).round() / 100.0),
        "nice": cpu_split.map(|c| (c.2 * 100.0).round() / 100.0),
        "idle": cpu_split.map(|c| (c.3 * 100.0).round() / 100.0),
    });

    // ---- Memory ----
    let total = sys.total_memory();
    let used = sys.used_memory();
    let mut memory = json!({
        "total": total,
        "used": used,
        "available": total.saturating_sub(used),
        "percent": if total > 0 { (used as f64 / total as f64 * 100.0 * 100.0).round() / 100.0 } else { 0.0 },
        "swapTotal": sys.total_swap(),
        "swapUsed": sys.used_swap(),
    });
    if let Some(b) = vm_breakdown {
        if let (Some(obj), Some(mem)) = (b.as_object(), memory.as_object_mut()) {
            for (k, v) in obj {
                mem.insert(k.clone(), v.clone());
            }
        }
    }

    // ---- Disks ----
    let disk_list: Vec<Value> = disks
        .list()
        .iter()
        .map(|d| {
            let total = d.total_space();
            let avail = d.available_space();
            json!({
                "name": d.name().to_string_lossy(),
                "mount": d.mount_point().to_string_lossy(),
                "total": total,
                "available": avail,
                "percent": if total > 0 { ((total - avail) as f64 / total as f64 * 100.0 * 10.0).round() / 10.0 } else { 0.0 },
            })
        })
        .collect();

    // ---- Processes ----
    let mut by_cpu: Vec<(u32, String, f32, u64)> = Vec::new();
    let mut by_mem: Vec<(u32, String, f32, u64)> = Vec::new();
    for (pid, p) in sys.processes() {
        let name = p.name().to_string_lossy().to_string();
        if name.is_empty() {
            continue;
        }
        by_cpu.push((pid.as_u32(), name.clone(), p.cpu_usage(), p.memory()));
        by_mem.push((pid.as_u32(), name, p.cpu_usage(), p.memory()));
    }
    by_cpu.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    by_mem.sort_by(|a, b| b.3.cmp(&a.3));
    let top = |list: &[(u32, String, f32, u64)]| -> Vec<Value> {
        list.iter()
            .take(8)
            .map(|(pid, name, cpu, mem)| {
                json!({ "pid": pid, "name": name, "cpu": (cpu * 100.0).round() / 100.0, "mem": mem })
            })
            .collect()
    };
    let processes = json!({ "byCpu": top(&by_cpu), "byMem": top(&by_mem) });

    json!({
        "cpu": cpu,
        "memory": memory,
        "network": { "interfaces": nets },
        "disks": disk_list,
        "battery": bat,
        "sensors": smc_val,
        "processes": processes,
        "timestamp": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    })
}

fn default_route_iface() -> String {
    std::process::Command::new("route")
        .arg("-n")
        .arg("get")
        .arg("default")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| {
            s.lines()
                .find(|l| l.trim().starts_with("interface:"))
                .and_then(|l| l.split(':').nth(1))
                .map(|v| v.trim().to_string())
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "en0".to_string())
}

fn collect_networks(
    networks: &Networks,
    prev: &mut NetPrev,
    primary: &str,
) -> Vec<Value> {
    let now = Instant::now();
    let mut out = Vec::new();
    for (name, data) in networks {
        // NOTE (sysinfo on macOS): `received()`/`transmitted()` are per-refresh
        // deltas that reset every call; `total_*` are monotonic since boot.
        let rx = data.total_received();
        let tx = data.total_transmitted();
        let (rx_rate, tx_rate) = match prev.get(name) {
            Some((prx, ptx, t)) => {
                let dt = now.duration_since(*t).as_secs_f64().max(0.05);
                let drx = rx.saturating_sub(*prx) as f64 / dt;
                let dtx = tx.saturating_sub(*ptx) as f64 / dt;
                (drx as u64, dtx as u64)
            }
            None => (0, 0),
        };
        prev.insert(name.clone(), (rx, tx, now));
        // Always keep the primary route interface (stable row count in the UI);
        // include real physical/VLAN interfaces once they carried real traffic.
        // Virtual interfaces (utun/awdl/llw/bridge/lo/...) are noisy and skipped.
        let virtual_iface = [
            "utun", "awdl", "llw", "bridge", "ipsec", "anstk", "gif", "stf", "lo", "ap", "anpi",
            "nan",
        ]
        .iter()
        .any(|p| name.starts_with(p));
        if name == primary || (rx > 1024 && !virtual_iface) || (tx > 1024 && !virtual_iface) {
            out.push(json!({
                "name": name,
                "rxRate": rx_rate,
                "txRate": tx_rate,
                "rxTotal": rx,
                "txTotal": tx,
                "primary": name == primary,
            }));
        }
    }
    // Stable ordering: primary first, then by total traffic.
    out.sort_by(|a, b| {
        let ap = a["primary"].as_bool().unwrap_or(false);
        let bp = b["primary"].as_bool().unwrap_or(false);
        bp.cmp(&ap).then(
            b["rxTotal"].as_u64().cmp(&a["rxTotal"].as_u64()),
        )
    });
    out
}

fn spawn_collector_inner(state: super::Shared) {
    let mut sys = System::new();
    let mut networks = Networks::new_with_refreshed_list();
    let mut disks = Disks::new_with_refreshed_list();
    let mut prev: NetPrev = HashMap::new();
    let mut iface = default_route_iface();
    let mut smc_mon = smc::open();
    if smc_mon.is_none() {
        eprintln!("[eul-rs] SMC unavailable, temperature/fans disabled");
    }
    let mut cpu_split = CpuSplit::new();
    let _ = cpu_split.sample(); // prime

    sys.refresh_cpu_usage(); // prime for usage deltas
    sys.refresh_processes(ProcessesToUpdate::All, true);
    let mut i: u32 = 0;
    loop {
        std::thread::sleep(Duration::from_millis(1000));
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        sys.refresh_processes(ProcessesToUpdate::All, true);
        networks.refresh(true);
        if i % 30 == 0 {
            disks.refresh(true);
            iface = default_route_iface();
        }

        let nets = collect_networks(&networks, &mut prev, &iface);
        let bat = read_battery();
        let smc_val = smc_mon.as_mut().map(|m| m.read()).unwrap_or(json!({ "available": false }));
        let split = cpu_split.sample();
        let vm = vm_memory_breakdown();
        let snap = build_snapshot(&sys, &nets, &disks, bat, smc_val, split, vm);
        *state.lock().unwrap() = snap;
        i += 1;
    }
}

pub fn spawn_collector(state: super::Shared) {
    std::thread::spawn(move || spawn_collector_inner(state));
}

/// One-shot snapshot for CLI verification (`--dump`).
/// Process CPU usage needs two warm-up refresh intervals on macOS.
pub fn dump_once() {
    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::All, true);
    std::thread::sleep(Duration::from_millis(1100));
    sys.refresh_processes(ProcessesToUpdate::All, true);
    std::thread::sleep(Duration::from_millis(1100));
    sys.refresh_cpu_usage();
    sys.refresh_memory();
    sys.refresh_processes(ProcessesToUpdate::All, true);
    let networks = Networks::new_with_refreshed_list();
    let disks = Disks::new_with_refreshed_list();
    let mut smc_mon = smc::open();
    let smc_val = smc_mon.as_mut().map(|m| m.read()).unwrap_or(json!({ "available": false }));
    let mut cpu_split = CpuSplit::new();
    let _ = cpu_split.sample();
    std::thread::sleep(Duration::from_millis(300));
    let split = cpu_split.sample();
    let vm = vm_memory_breakdown();
    let snap = build_snapshot(
        &sys,
        &[],
        &disks,
        read_battery(),
        smc_val,
        split,
        vm,
    );
    let _ = networks;
    println!("{}", serde_json::to_string_pretty(&snap).unwrap_or_default());
}
