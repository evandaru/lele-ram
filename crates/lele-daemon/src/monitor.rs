use lele_common::{Capabilities, MemInfo, MemoryPressureLevel, PsiMetrics, VmStat, ZramStats};
use std::fs;
use std::path::Path;

pub fn read_meminfo() -> MemInfo {
    let mut info = MemInfo::default();
    let Ok(content) = fs::read_to_string("/proc/meminfo") else {
        return info;
    };
    for line in content.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let val = rest
            .split_whitespace()
            .next()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        match key {
            "MemTotal" => info.total_kb = val,
            "MemFree" => info.free_kb = val,
            "MemAvailable" => info.available_kb = val,
            "Buffers" => info.buffers_kb = val,
            "Cached" => info.cached_kb = val,
            "SReclaimable" => info.sreclaimable_kb = val,
            "Shmem" => info.shmem_kb = val,
            "Active(anon)" => info.active_anon_kb = val,
            "Inactive(anon)" => info.inactive_anon_kb = val,
            "Active(file)" => info.active_file_kb = val,
            "Inactive(file)" => info.inactive_file_kb = val,
            "SwapTotal" => info.swap_total_kb = val,
            "SwapFree" => info.swap_free_kb = val,
            _ => {}
        }
    }
    info
}

pub fn read_psi() -> PsiMetrics {
    let mut psi = PsiMetrics::default();
    let Ok(content) = fs::read_to_string("/proc/pressure/memory") else {
        return psi;
    };
    psi.available = true;
    for line in content.lines() {
        let mut parts = line.split_whitespace();
        let kind = parts.next().unwrap_or("");
        for token in parts {
            let Some((k, v)) = token.split_once('=') else {
                continue;
            };
            match (kind, k) {
                ("some", "avg10") => psi.some_avg10 = v.parse().unwrap_or(0.0),
                ("some", "avg60") => psi.some_avg60 = v.parse().unwrap_or(0.0),
                ("some", "avg300") => psi.some_avg300 = v.parse().unwrap_or(0.0),
                ("some", "total") => psi.some_total_us = v.parse().unwrap_or(0),
                ("full", "avg10") => psi.full_avg10 = v.parse().unwrap_or(0.0),
                ("full", "avg60") => psi.full_avg60 = v.parse().unwrap_or(0.0),
                ("full", "avg300") => psi.full_avg300 = v.parse().unwrap_or(0.0),
                ("full", "total") => psi.full_total_us = v.parse().unwrap_or(0),
                _ => {}
            }
        }
    }
    psi
}

pub fn read_vmstat() -> VmStat {
    let mut vm = VmStat::default();
    let Ok(content) = fs::read_to_string("/proc/vmstat") else {
        return vm;
    };
    for line in content.lines() {
        let Some((key, val_s)) = line.split_once(' ') else {
            continue;
        };
        let val = val_s.trim().parse::<u64>().unwrap_or(0);
        match key {
            "pswpin" => vm.pswpin = val,
            "pswpout" => vm.pswpout = val,
            "pgsteal_kswapd" => vm.pgsteal_kswapd = val,
            "pgsteal_direct" => vm.pgsteal_direct = val,
            "pgscan_kswapd" => vm.pgscan_kswapd = val,
            "pgscan_direct" => vm.pgscan_direct = val,
            _ => {}
        }
    }
    vm
}

pub fn read_zram() -> ZramStats {
    let mut stats = ZramStats::default();
    let swaps = fs::read_to_string("/proc/swaps").unwrap_or_default();

    let Ok(entries) = fs::read_dir("/sys/block") else {
        return stats;
    };

    let mut zram_dirs: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("zram") {
                Some(name)
            } else {
                None
            }
        })
        .collect();
    zram_dirs.sort();

    for dev in zram_dirs {
        let base = Path::new("/sys/block").join(&dev);
        let disksize: u64 = fs::read_to_string(base.join("disksize"))
            .unwrap_or_default()
            .trim()
            .parse()
            .unwrap_or(0);

        stats.present = true;
        stats.device_name = dev.clone();
        stats.disksize_bytes += disksize;

        if stats.algorithm.is_empty() {
            if let Ok(alg_raw) = fs::read_to_string(base.join("comp_algorithm")) {
                for tok in alg_raw.split_whitespace() {
                    if tok.starts_with('[') && tok.ends_with(']') {
                        let active = tok.trim_start_matches('[').trim_end_matches(']');
                        stats.algorithm = active.to_string();
                        stats.available_algos.push(active.to_string());
                    } else {
                        stats.available_algos.push(tok.to_string());
                    }
                }
            }
        }

        if let Ok(mm) = fs::read_to_string(base.join("mm_stat")) {
            let nums: Vec<u64> = mm
                .split_whitespace()
                .filter_map(|s| s.parse().ok())
                .collect();
            if nums.len() >= 3 {
                stats.orig_data_size += nums[0];
                stats.compr_data_size += nums[1];
                stats.mem_used_total += nums[2];
                if nums.len() >= 6 {
                    stats.same_pages += nums[5];
                }
                if nums.len() >= 7 {
                    stats.pages_compacted += nums[6];
                }
            }
        }

        if swaps.lines().any(|l| l.contains(&dev)) {
            stats.is_swap_active = true;
        }
    }

    stats
}

pub fn detect_capabilities() -> Capabilities {
    let psi_available = Path::new("/proc/pressure/memory").exists();
    let zram_module_available = Path::new("/sys/module/zram").exists()
        || Path::new("/sys/class/zram-control").exists()
        || fs::read_to_string("/proc/modules")
            .map(|m| m.contains("zram"))
            .unwrap_or(false);
    let zram_device_present = Path::new("/sys/block/zram0").exists();
    let cgroup_v2 = Path::new("/sys/fs/cgroup/cgroup.controllers").exists();
    let memory_reclaim_supported = Path::new("/sys/fs/cgroup/memory.reclaim").exists();
    let swappiness_writable = fs::OpenOptions::new()
        .write(true)
        .open("/proc/sys/vm/swappiness")
        .is_ok();
    let helper_available = Path::new("/usr/local/bin/lele-ram-helper").exists()
        || Path::new("/usr/bin/lele-ram-helper").exists()
        || std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("lele-ram-helper").exists()))
            .unwrap_or(false);

    Capabilities {
        psi_available,
        zram_module_available,
        zram_device_present,
        cgroup_v2,
        memory_reclaim_supported,
        swappiness_writable,
        helper_available,
    }
}

pub fn compute_pressure(
    mem: &MemInfo,
    psi: &PsiMetrics,
    pswpin_rate: f64,
    pswpout_rate: f64,
    psi_sensitivity: u8,
) -> (MemoryPressureLevel, bool) {
    let used_pct = mem.used_percent();
    let swap_thrashing = pswpin_rate > 256.0 && pswpout_rate > 256.0;

    // Sensitivity multiplier: 1 (low -> higher thresholds), 2 (normal), 3 (high -> lower thresholds)
    let (some_elev, some_crit, full_crit) = match psi_sensitivity {
        1 => (20.0, 50.0, 15.0),
        3 => (5.0, 20.0, 5.0),
        _ => (10.0, 35.0, 10.0),
    };

    let psi_critical = psi.available && (psi.full_avg10 >= full_crit || psi.some_avg10 >= some_crit);
    let psi_elevated = psi.available && (psi.some_avg10 >= some_elev || psi.full_avg10 >= 2.0);

    let level = if used_pct >= 92.0 || psi_critical || swap_thrashing {
        MemoryPressureLevel::Critical
    } else if used_pct >= 78.0 || psi_elevated || pswpout_rate > 512.0 {
        MemoryPressureLevel::Elevated
    } else {
        MemoryPressureLevel::Normal
    };

    (level, swap_thrashing)
}

pub fn read_swappiness() -> Option<u8> {
    fs::read_to_string("/proc/sys/vm/swappiness")
        .ok()
        .and_then(|s| s.trim().parse().ok())
}
