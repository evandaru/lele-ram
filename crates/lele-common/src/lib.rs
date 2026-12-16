pub mod config;
pub mod ipc;
pub mod types;

pub use config::{Config, OptimizationMode};
pub use types::{
    format_bytes, format_kb, Capabilities, EngineStatus, HistoryEntry, MemInfo,
    MemoryPressureLevel, MemorySnapshot, OptimizationResult, ProcessCategory, ProcessInfo,
    ProcessPriority, PsiMetrics, VmStat, ZramStats,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::{
        deserialize_config, deserialize_history, deserialize_opt_result, deserialize_processes,
        serialize_config, serialize_history, serialize_opt_result, serialize_processes,
        StatusPayload,
    };

    #[test]
    fn config_toml_roundtrip() {
        let mut cfg = Config::default();
        cfg.trigger_threshold_percent = 85;
        cfg.recovery_target_percent = 72;
        cfg.mode = OptimizationMode::Balanced;
        cfg.protected_apps = vec!["firefox".into(), "code".into()];
        let toml = cfg.to_toml_string();
        let parsed = Config::from_toml_str(&toml);
        assert_eq!(parsed.trigger_threshold_percent, 85);
        assert_eq!(parsed.recovery_target_percent, 72);
        assert_eq!(parsed.mode, OptimizationMode::Balanced);
        assert_eq!(parsed.protected_apps, vec!["firefox", "code"]);
    }

    #[test]
    fn ipc_status_roundtrip() {
        let mut payload = StatusPayload {
            snapshot: MemorySnapshot::default(),
            engine: EngineStatus::default(),
            caps: Capabilities::default(),
        };
        payload.snapshot.mem.total_kb = 12_000_000;
        payload.snapshot.mem.available_kb = 2_400_000;
        payload.snapshot.pressure = MemoryPressureLevel::Elevated;
        payload.snapshot.zram.present = true;
        payload.snapshot.zram.device_name = "zram0".into();
        payload.snapshot.zram.algorithm = "lz4".into();
        payload.snapshot.zram.available_algos = vec!["lz4".into(), "zstd".into()];
        let wire = payload.serialize();
        let decoded = StatusPayload::deserialize(&wire).expect("status deserialize");
        assert_eq!(decoded.snapshot.mem.total_kb, 12_000_000);
        assert_eq!(decoded.snapshot.pressure, MemoryPressureLevel::Elevated);
        assert_eq!(decoded.snapshot.zram.algorithm, "lz4");
    }

    #[test]
    fn ipc_processes_and_history_roundtrip() {
        let procs = vec![ProcessInfo {
            pid: 1234,
            name: "firefox".into(),
            rss_kb: 512_000,
            cpu_percent: 3.5,
            category: ProcessCategory::Background,
            priority: ProcessPriority::Normal,
            idle_secs: 90,
            cgroup: "/user.slice".into(),
            is_foreground: false,
        }];
        let p_wire = serialize_processes(&procs);
        let p_dec = deserialize_processes(&p_wire).expect("procs deserialize");
        assert_eq!(p_dec.len(), 1);
        assert_eq!(p_dec[0].pid, 1234);
        assert_eq!(p_dec[0].name, "firefox");

        let hist = vec![HistoryEntry {
            timestamp_secs: 1700000000,
            message: "Reclaimed 420 MB".into(),
        }];
        let h_wire = serialize_history(&hist);
        let h_dec = deserialize_history(&h_wire).expect("hist deserialize");
        assert_eq!(h_dec[0].message, "Reclaimed 420 MB");

        let res = OptimizationResult {
            timestamp_secs: 1700000001,
            reclaimed_kb: 420 * 1024,
            compressed_kb: 650 * 1024,
            swap_used_kb: 180 * 1024,
            pressure_before: MemoryPressureLevel::Elevated,
            pressure_after: MemoryPressureLevel::Normal,
            summary: "Done".into(),
        };
        let r_wire = serialize_opt_result(&res);
        let r_dec = deserialize_opt_result(&r_wire).expect("opt result deserialize");
        assert_eq!(r_dec.reclaimed_kb, 420 * 1024);
        assert_eq!(r_dec.compressed_kb, 650 * 1024);

        let c_wire = serialize_config(&Config::default());
        assert!(deserialize_config(&c_wire).is_some());
    }
}
