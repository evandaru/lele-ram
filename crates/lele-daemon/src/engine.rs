use crate::monitor::{
    compute_pressure, detect_capabilities, read_meminfo, read_psi, read_swappiness, read_vmstat,
    read_zram,
};
use crate::processes::ProcessTracker;
use crate::reclaim::{apply_swappiness, execute_reclaim, find_helper_bin};
use crate::sys::now_secs;
use lele_common::{
    Capabilities, Config, EngineStatus, HistoryEntry, MemoryPressureLevel, MemorySnapshot,
    OptimizationResult, ProcessCategory, ProcessInfo, ProcessPriority, VmStat,
};
use std::collections::VecDeque;
use std::process::Command;

pub struct MemoryEngine {
    pub config: Config,
    pub caps: Capabilities,
    pub snapshot: MemorySnapshot,
    pub status: EngineStatus,
    pub processes: Vec<ProcessInfo>,
    pub history: VecDeque<HistoryEntry>,
    tracker: ProcessTracker,
    prev_vmstat: VmStat,
    prev_sample_secs: u64,
    original_swappiness: Option<u8>,
    in_recovery_wait: bool,
}

impl MemoryEngine {
    pub fn new(config: Config) -> Self {
        let caps = detect_capabilities();
        let vm = read_vmstat();
        let orig_swap = read_swappiness();
        let mut engine = Self {
            status: EngineStatus {
                auto_enabled: config.auto_optimize,
                ..Default::default()
            },
            config,
            caps,
            snapshot: MemorySnapshot::default(),
            processes: Vec::new(),
            history: VecDeque::with_capacity(120),
            tracker: ProcessTracker::new(),
            prev_vmstat: vm,
            prev_sample_secs: now_secs(),
            original_swappiness: orig_swap,
            in_recovery_wait: false,
        };
        engine.log_event("Lele RAM daemon started");
        engine.refresh_metrics();
        engine
    }

    pub fn log_event(&mut self, msg: impl Into<String>) {
        if self.history.len() >= 100 {
            self.history.pop_front();
        }
        self.history.push_back(HistoryEntry {
            timestamp_secs: now_secs(),
            message: msg.into(),
        });
    }

    pub fn refresh_metrics(&mut self) {
        let now = now_secs();
        let mem = read_meminfo();
        let psi = read_psi();
        let zram = read_zram();
        let vm = read_vmstat();

        let dt = now.saturating_sub(self.prev_sample_secs).max(1) as f64;
        let pswpin_rate = vm.pswpin.saturating_sub(self.prev_vmstat.pswpin) as f64 / dt;
        let pswpout_rate = vm.pswpout.saturating_sub(self.prev_vmstat.pswpout) as f64 / dt;

        let (pressure, swap_thrashing) =
            compute_pressure(&mem, &psi, pswpin_rate, pswpout_rate, self.config.psi_sensitivity);

        self.snapshot = MemorySnapshot {
            timestamp_secs: now,
            mem,
            psi,
            zram,
            pressure,
            pswpin_rate,
            pswpout_rate,
            swap_thrashing,
        };

        self.prev_vmstat = vm;
        self.prev_sample_secs = now;
        self.processes = self.tracker.scan(&self.config);
        self.caps.zram_device_present = self.snapshot.zram.present;
    }

    pub fn tick(&mut self) {
        self.refresh_metrics();

        if self.status.emergency_disabled || !self.config.auto_optimize {
            self.status.auto_enabled = false;
            self.status.current_action = if self.status.emergency_disabled {
                "Emergency Disabled".to_string()
            } else {
                "Paused (Auto-optimization OFF)".to_string()
            };
            return;
        }
        self.status.auto_enabled = true;

        let used_pct = self.snapshot.mem.used_percent();
        let now = self.snapshot.timestamp_secs;

        // Hysteresis check
        if self.in_recovery_wait {
            if used_pct <= self.config.recovery_target_percent as f64
                && self.snapshot.pressure == MemoryPressureLevel::Normal
            {
                self.in_recovery_wait = false;
                self.log_event(format!(
                    "Memory recovered to {:.1}% (target {}%)",
                    used_pct, self.config.recovery_target_percent
                ));
            }
        }

        let trigger = self.config.trigger_threshold_percent as f64;
        let should_trigger = used_pct >= trigger
            || self.snapshot.pressure == MemoryPressureLevel::Critical
            || (self.snapshot.pressure == MemoryPressureLevel::Elevated && used_pct >= trigger - 5.0);

        if !should_trigger {
            self.status.current_action = "Monitoring".to_string();
            return;
        }

        // Cooldown check (bypassed only on Critical pressure)
        if now < self.status.next_eligible_secs
            && self.snapshot.pressure != MemoryPressureLevel::Critical
        {
            self.status.current_action = format!(
                "Cooldown ({}s remaining)",
                self.status.next_eligible_secs - now
            );
            return;
        }

        self.log_event(format!(
            "RAM reached {:.0}% (pressure: {}) — evaluating optimization",
            used_pct,
            self.snapshot.pressure.as_str()
        ));
        let idle_cnt = self
            .processes
            .iter()
            .filter(|p| p.category == ProcessCategory::Idle)
            .count();
        let bg_cnt = self
            .processes
            .iter()
            .filter(|p| p.category == ProcessCategory::Background)
            .count();
        self.log_event(format!(
            "Identified {} idle and {} background process(es)",
            idle_cnt, bg_cnt
        ));

        self.run_optimization();
        self.in_recovery_wait = true;
    }

    pub fn run_optimization(&mut self) -> OptimizationResult {
        self.status.current_action = "Optimizing memory...".to_string();
        let (res, actions) = execute_reclaim(
            &self.config,
            &self.caps,
            &self.processes,
            self.snapshot.pswpin_rate,
            self.snapshot.pswpout_rate,
        );

        for a in actions {
            self.log_event(a);
        }

        let now = res.timestamp_secs;
        self.status.last_optimization_secs = now;
        self.status.next_eligible_secs = now + self.config.cooldown_secs;
        self.status.total_optimizations += 1;
        self.status.last_reclaimed_kb = res.reclaimed_kb;
        self.status.last_compressed_kb = res.compressed_kb;
        self.status.current_action = "Monitoring".to_string();

        self.log_event(res.summary.clone());
        self.refresh_metrics();
        res
    }

    pub fn apply_config(&mut self, mut new_cfg: Config) {
        new_cfg.clamp_safe();
        if new_cfg.swappiness != self.config.swappiness {
            if apply_swappiness(new_cfg.swappiness, self.caps.helper_available) {
                self.log_event(format!("Updated vm.swappiness to {}", new_cfg.swappiness));
            }
        }
        self.config = new_cfg;
        self.status.auto_enabled = self.config.auto_optimize && !self.status.emergency_disabled;
        let _ = self.config.save_to_file(&Config::default_config_path());
        self.log_event("Configuration updated");
    }

    pub fn set_process_priority(&mut self, name: &str, prio: ProcessPriority) {
        self.tracker.set_user_priority(name.to_string(), prio);
        if prio == ProcessPriority::Protected && !self.config.protected_apps.iter().any(|a| a == name) {
            self.config.protected_apps.push(name.to_string());
            let _ = self.config.save_to_file(&Config::default_config_path());
        }
        self.log_event(format!("Set priority of '{}' to {}", name, prio.as_str()));
        self.refresh_metrics();
    }

    pub fn protect_app(&mut self, name: &str, protect: bool) {
        if protect {
            if !self.config.protected_apps.iter().any(|a| a == name) {
                self.config.protected_apps.push(name.to_string());
            }
            self.tracker
                .set_user_priority(name.to_string(), ProcessPriority::Protected);
            self.log_event(format!("Protected application '{}'", name));
        } else {
            self.config.protected_apps.retain(|a| a != name);
            self.tracker
                .set_user_priority(name.to_string(), ProcessPriority::Normal);
            self.log_event(format!("Removed protection from '{}'", name));
        }
        let _ = self.config.save_to_file(&Config::default_config_path());
        self.refresh_metrics();
    }

    pub fn emergency_disable(&mut self) {
        self.status.emergency_disabled = true;
        self.status.auto_enabled = false;
        self.config.auto_optimize = false;
        self.status.current_action = "Emergency Disabled".to_string();
        if let Some(orig) = self.original_swappiness {
            let _ = apply_swappiness(orig, self.caps.helper_available);
        }
        self.log_event("EMERGENCY DISABLE activated; automatic optimization stopped");
    }

    pub fn setup_zram(&mut self, size_mb: u64, algo: &str, force: bool) -> Result<String, String> {
        let Some(bin) = find_helper_bin() else {
            return Err("Privileged helper (lele-ram-helper) not installed".to_string());
        };
        let bytes = size_mb * 1024 * 1024;
        let mut args = vec!["setup-zram".to_string(), bytes.to_string(), algo.to_string()];
        if force {
            args.push("--force".to_string());
        }
        let out = Command::new("pkexec")
            .arg(bin)
            .args(&args)
            .output()
            .or_else(|_| Command::new(bin).args(&args).output())
            .map_err(|e| format!("Failed to run helper: {}", e))?;

        if out.status.success() {
            self.log_event(format!("ZRAM configured: {} MB ({})", size_mb, algo));
            self.refresh_metrics();
            Ok("ZRAM configured successfully".to_string())
        } else {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if err.is_empty() {
                "ZRAM setup failed or was cancelled".to_string()
            } else {
                err
            })
        }
    }
}
