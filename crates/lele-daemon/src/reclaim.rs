use crate::monitor::{compute_pressure, read_meminfo, read_psi, read_vmstat, read_zram};
use crate::sys::now_secs;
use lele_common::{
    Capabilities, Config, OptimizationMode, OptimizationResult, ProcessCategory, ProcessInfo,
};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::Command;

const PROTECTED_CGROUP_PREFIXES: &[&str] = &[
    "/openrc.elogind",
    "/openrc.dbus",
    "/openrc.lightdm",
    "/openrc.NetworkManager",
    "/openrc.connmand",
    "/openrc.udev",
    "/init.scope",
    "/system.slice",
];

pub fn execute_reclaim(
    cfg: &Config,
    caps: &Capabilities,
    procs: &[ProcessInfo],
    pswpin_rate: f64,
    pswpout_rate: f64,
) -> (OptimizationResult, Vec<String>) {
    let mem_before = read_meminfo();
    let psi_before = read_psi();
    let zram_before = read_zram();
    let (pressure_before, thrashing) = compute_pressure(
        &mem_before,
        &psi_before,
        pswpin_rate,
        pswpout_rate,
        cfg.psi_sensitivity,
    );

    let mut actions = Vec::new();

    if thrashing && cfg.mode == OptimizationMode::Aggressive {
        actions.push("Swap thrashing detected; aggressive reclaim paused".to_string());
        let res = OptimizationResult {
            timestamp_secs: now_secs(),
            reclaimed_kb: 0,
            compressed_kb: 0,
            swap_used_kb: mem_before.swap_used_kb(),
            pressure_before,
            pressure_after: pressure_before,
            summary: "Paused due to swap thrashing".to_string(),
        };
        return (res, actions);
    }

    // Select eligible cgroups from Idle and Background processes (never Protected)
    let mut target_cgroups: Vec<(String, u64)> = Vec::new();
    let mut seen = HashSet::new();

    for p in procs {
        if p.category == ProcessCategory::Protected || p.category == ProcessCategory::Active {
            continue;
        }
        if cfg.mode == OptimizationMode::Smart && p.category != ProcessCategory::Idle {
            // In Smart mode, prefer Idle first; only include Background if RSS is large
            if p.rss_kb < 128 * 1024 {
                continue;
            }
        }
        if p.cgroup.is_empty() || p.cgroup == "/" {
            continue;
        }
        if PROTECTED_CGROUP_PREFIXES
            .iter()
            .any(|pref| p.cgroup.starts_with(pref))
        {
            continue;
        }
        if seen.insert(p.cgroup.clone()) {
            let weight = if p.category == ProcessCategory::Idle {
                p.rss_kb / 2
            } else {
                p.rss_kb / 4
            };
            target_cgroups.push((p.cgroup.clone(), weight.max(4 * 1024)));
        }
    }

    let rate_limit_bytes = (cfg.reclaim_rate_limit_mb as u64) * 1024 * 1024;
    let mut total_requested_bytes: u64 = 0;
    let mut cgroups_reclaimed = 0usize;

    if caps.cgroup_v2 && caps.memory_reclaim_supported {
        for (cg, est_kb) in target_cgroups {
            if total_requested_bytes >= rate_limit_bytes {
                break;
            }
            let req_bytes = (est_kb * 1024)
                .min(rate_limit_bytes - total_requested_bytes)
                .max(4 * 1024 * 1024);
            if try_cgroup_reclaim(&cg, req_bytes, caps.helper_available) {
                total_requested_bytes += req_bytes;
                cgroups_reclaimed += 1;
            }
        }
    }

    if cgroups_reclaimed > 0 {
        actions.push(format!(
            "Cgroup v2 memory.reclaim executed on {} background/idle group(s) ({} MB requested)",
            cgroups_reclaimed,
            total_requested_bytes / (1024 * 1024)
        ));
    } else if !caps.memory_reclaim_supported {
        actions.push("cgroup v2 memory.reclaim not supported by kernel".to_string());
    } else {
        actions.push("No eligible background/idle cgroups needed reclaim".to_string());
    }

    // Brief settle to let kernel update counters
    std::thread::sleep(std::time::Duration::from_millis(120));

    let mem_after = read_meminfo();
    let psi_after = read_psi();
    let zram_after = read_zram();
    let _vm_after = read_vmstat();

    let (pressure_after, _) = compute_pressure(
        &mem_after,
        &psi_after,
        pswpin_rate,
        pswpout_rate,
        cfg.psi_sensitivity,
    );

    // Actual measured reclaimed RAM (Available increase) and compressed memory delta (never conflated!)
    let reclaimed_kb = mem_after
        .available_kb
        .saturating_sub(mem_before.available_kb);
    let compressed_kb = zram_after
        .compr_data_size
        .saturating_sub(zram_before.compr_data_size)
        / 1024;

    let summary = format!(
        "Reclaimed {} MB, Compressed {} MB ({} -> {})",
        reclaimed_kb / 1024,
        compressed_kb / 1024,
        pressure_before.as_str(),
        pressure_after.as_str()
    );

    let result = OptimizationResult {
        timestamp_secs: now_secs(),
        reclaimed_kb,
        compressed_kb,
        swap_used_kb: mem_after.swap_used_kb(),
        pressure_before,
        pressure_after,
        summary,
    };

    (result, actions)
}

fn try_cgroup_reclaim(cgroup_rel: &str, bytes: u64, helper_available: bool) -> bool {
    let rel = cgroup_rel.trim_start_matches('/');
    if rel.is_empty() || rel.contains("..") {
        return false;
    }
    let path = Path::new("/sys/fs/cgroup").join(rel).join("memory.reclaim");
    if !path.exists() {
        return false;
    }
    if fs::write(&path, format!("{}\n", bytes)).is_ok() {
        return true;
    }
    if helper_available {
        let helper = find_helper_bin();
        if let Some(bin) = helper {
            if let Ok(status) = Command::new(bin)
                .args(["reclaim-cgroup", rel, &bytes.to_string()])
                .status()
            {
                return status.success();
            }
        }
    }
    false
}

pub fn find_helper_bin() -> Option<&'static str> {
    if Path::new("/usr/local/bin/lele-ram-helper").exists() {
        Some("/usr/local/bin/lele-ram-helper")
    } else if Path::new("/usr/bin/lele-ram-helper").exists() {
        Some("/usr/bin/lele-ram-helper")
    } else {
        None
    }
}

pub fn apply_swappiness(val: u8, helper_available: bool) -> bool {
    let path = Path::new("/proc/sys/vm/swappiness");
    if fs::write(path, format!("{}\n", val)).is_ok() {
        return true;
    }
    if helper_available {
        if let Some(bin) = find_helper_bin() {
            if let Ok(st) = Command::new(bin)
                .args(["set-swappiness", &val.to_string()])
                .status()
            {
                return st.success();
            }
        }
    }
    false
}
