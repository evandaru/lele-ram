use crate::sys::{clock_ticks_per_sec, now_secs};
use lele_common::{Config, ProcessCategory, ProcessInfo, ProcessPriority};
use std::collections::HashMap;
use std::fs;
use std::process::Command;

const PROTECTED_SYSTEM_PROCS: &[&str] = &[
    "init",
    "openrc-init",
    "runit",
    "s6-svscan",
    "s6-supervise",
    "elogind",
    "dbus-daemon",
    "dbus-broker",
    "Xorg",
    "Xwayland",
    "xfwm4",
    "xfce4-session",
    "xfce4-panel",
    "xfdesktop",
    "xfsettingsd",
    "lightdm",
    "gdm",
    "sddm",
    "kwin_x11",
    "kwin_wayland",
    "gnome-shell",
    "sway",
    "i3",
    "openbox",
    "pipewire",
    "wireplumber",
    "pulseaudio",
    "NetworkManager",
    "connmand",
    "wpa_supplicant",
    "udevd",
    "eudev",
    "lele-ramd",
    "lele-ram",
    "lele-ram-helper",
];

struct PrevProcStat {
    cpu_ticks: u64,
    last_active_secs: u64,
}

pub struct ProcessTracker {
    prev_stats: HashMap<u32, PrevProcStat>,
    prev_total_cpu: u64,
    last_scan_secs: u64,
    user_priorities: HashMap<String, ProcessPriority>,
    cached_fg_pid: Option<u32>,
    last_fg_check_secs: u64,
}

impl ProcessTracker {
    pub fn new() -> Self {
        Self {
            prev_stats: HashMap::new(),
            prev_total_cpu: read_total_cpu_jiffies(),
            last_scan_secs: now_secs(),
            user_priorities: HashMap::new(),
            cached_fg_pid: None,
            last_fg_check_secs: 0,
        }
    }

    pub fn set_user_priority(&mut self, name: String, prio: ProcessPriority) {
        self.user_priorities.insert(name, prio);
    }

    pub fn scan(&mut self, cfg: &Config) -> Vec<ProcessInfo> {
        let now = now_secs();
        let total_cpu = read_total_cpu_jiffies();
        let cpu_delta = total_cpu.saturating_sub(self.prev_total_cpu).max(1);
        let elapsed_secs = now.saturating_sub(self.last_scan_secs).max(1);
        let num_cpus = read_num_cpus().max(1);
        let _clk = clock_ticks_per_sec();

        if cfg.protect_foreground && now.saturating_sub(self.last_fg_check_secs) >= 4 {
            self.cached_fg_pid = detect_foreground_pid();
            self.last_fg_check_secs = now;
        }
        let fg_pid = if cfg.protect_foreground {
            self.cached_fg_pid
        } else {
            None
        };

        let mut results = Vec::with_capacity(128);
        let mut next_stats = HashMap::with_capacity(self.prev_stats.len());

        let Ok(entries) = fs::read_dir("/proc") else {
            return results;
        };

        for entry in entries.flatten() {
            let fname = entry.file_name();
            let Some(pid_str) = fname.to_str() else {
                continue;
            };
            let Ok(pid) = pid_str.parse::<u32>() else {
                continue;
            };
            if pid <= 2 {
                continue;
            }

            let proc_dir = entry.path();
            let Ok(stat_str) = fs::read_to_string(proc_dir.join("stat")) else {
                continue;
            };

            let Some((comm, proc_ticks, rss_pages)) = parse_proc_stat(&stat_str) else {
                continue;
            };
            if rss_pages == 0 {
                continue; // kernel thread
            }
            let rss_kb = rss_pages * 4;

            let cpu_pct = if let Some(prev) = self.prev_stats.get(&pid) {
                let d_proc = proc_ticks.saturating_sub(prev.cpu_ticks);
                ((d_proc as f64 / cpu_delta as f64) * 100.0 * num_cpus as f64).min(100.0 * num_cpus as f64)
            } else {
                0.0
            };

            let last_active_secs = if cpu_pct >= 0.8 {
                now
            } else if let Some(prev) = self.prev_stats.get(&pid) {
                prev.last_active_secs
            } else {
                now.saturating_sub(elapsed_secs)
            };
            let idle_secs = now.saturating_sub(last_active_secs);

            next_stats.insert(
                pid,
                PrevProcStat {
                    cpu_ticks: proc_ticks,
                    last_active_secs,
                },
            );

            let cgroup = read_proc_cgroup(&proc_dir.join("cgroup"));
            let is_fg = fg_pid == Some(pid);

            let is_system_protected = cfg.protect_desktop_env
                && PROTECTED_SYSTEM_PROCS
                    .iter()
                    .any(|p| comm.eq_ignore_ascii_case(p));
            let is_user_protected = cfg
                .protected_apps
                .iter()
                .any(|p| comm.eq_ignore_ascii_case(p));
            let user_prio = self.user_priorities.get(&comm).copied();

            let priority = if is_fg
                || is_system_protected
                || is_user_protected
                || user_prio == Some(ProcessPriority::Protected)
            {
                ProcessPriority::Protected
            } else if let Some(p) = user_prio {
                p
            } else if cpu_pct >= 5.0 {
                ProcessPriority::High
            } else if idle_secs >= cfg.idle_threshold_secs {
                ProcessPriority::Low
            } else {
                ProcessPriority::Normal
            };

            let category = if priority == ProcessPriority::Protected {
                ProcessCategory::Protected
            } else if cpu_pct >= 1.5 || priority == ProcessPriority::High {
                ProcessCategory::Active
            } else if idle_secs >= cfg.idle_threshold_secs {
                ProcessCategory::Idle
            } else {
                ProcessCategory::Background
            };

            results.push(ProcessInfo {
                pid,
                name: comm,
                rss_kb,
                cpu_percent: cpu_pct,
                category,
                priority,
                idle_secs,
                cgroup,
                is_foreground: is_fg,
            });
        }

        self.prev_stats = next_stats;
        self.prev_total_cpu = total_cpu;
        self.last_scan_secs = now;

        results.sort_by(|a, b| b.rss_kb.cmp(&a.rss_kb));
        results
    }
}

fn parse_proc_stat(stat: &str) -> Option<(String, u64, u64)> {
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    if close <= open {
        return None;
    }
    let comm = stat[open + 1..close].to_string();
    let rest: Vec<&str> = stat[close + 2..].split_whitespace().collect();
    // After ')': index 0 is state (field 3).
    // utime is field 14 -> index 11, stime is field 15 -> index 12, rss is field 24 -> index 21.
    if rest.len() <= 21 {
        return None;
    }
    let utime: u64 = rest[11].parse().ok()?;
    let stime: u64 = rest[12].parse().ok()?;
    let rss: u64 = rest[21].parse().ok()?;
    Some((comm, utime + stime, rss))
}

fn read_proc_cgroup(path: &std::path::Path) -> String {
    let Ok(content) = fs::read_to_string(path) else {
        return String::new();
    };
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("0::") {
            return rest.trim().to_string();
        }
    }
    String::new()
}

fn read_total_cpu_jiffies() -> u64 {
    let Ok(stat) = fs::read_to_string("/proc/stat") else {
        return 0;
    };
    let Some(first) = stat.lines().next() else {
        return 0;
    };
    first
        .split_whitespace()
        .skip(1)
        .filter_map(|v| v.parse::<u64>().ok())
        .sum()
}

fn read_num_cpus() -> u64 {
    let Ok(stat) = fs::read_to_string("/proc/stat") else {
        return 1;
    };
    stat.lines()
        .filter(|l| l.starts_with("cpu") && l.as_bytes().get(3).map_or(false, |b| b.is_ascii_digit()))
        .count() as u64
}

fn detect_foreground_pid() -> Option<u32> {
    if std::env::var_os("DISPLAY").is_none() {
        return None;
    }
    let out = Command::new("xprop")
        .args(["-root", "_NET_ACTIVE_WINDOW"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let win_id = text.split_whitespace().last()?;
    if !win_id.starts_with("0x") || win_id == "0x0" {
        return None;
    }
    let pid_out = Command::new("xprop")
        .args(["-id", win_id, "_NET_WM_PID"])
        .output()
        .ok()?;
    if !pid_out.status.success() {
        return None;
    }
    let pid_text = String::from_utf8_lossy(&pid_out.stdout);
    pid_text.split_whitespace().last()?.parse().ok()
}
