use crate::config::Config;
use crate::types::{
    Capabilities, EngineStatus, HistoryEntry, MemoryPressureLevel, MemorySnapshot,
    OptimizationResult, ProcessCategory, ProcessInfo, ProcessPriority,
};

pub fn escape_field(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('|', "\\p")
}

pub fn unescape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('p') => out.push('|'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[derive(Debug, Clone)]
pub struct StatusPayload {
    pub snapshot: MemorySnapshot,
    pub engine: EngineStatus,
    pub caps: Capabilities,
}

impl StatusPayload {
    pub fn serialize(&self) -> String {
        let s = &self.snapshot;
        let m = &s.mem;
        let p = &s.psi;
        let z = &s.zram;
        let e = &self.engine;
        let c = &self.caps;
        let algos = z.available_algos.join(",");

        format!(
            "OK\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.2}\t{:.2}\t{:.2}\t{}\t{:.2}\t{:.2}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.2}\t{:.2}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            s.timestamp_secs,
            m.total_kb,
            m.free_kb,
            m.available_kb,
            m.buffers_kb,
            m.cached_kb,
            m.sreclaimable_kb,
            m.shmem_kb,
            m.active_anon_kb,
            m.inactive_anon_kb,
            m.active_file_kb,
            m.inactive_file_kb,
            m.swap_total_kb,
            m.swap_free_kb,
            p.available,
            p.some_avg10,
            p.some_avg60,
            p.full_avg10,
            p.some_total_us,
            p.full_avg60,
            p.full_avg300,
            z.present,
            escape_field(&z.device_name),
            escape_field(&z.algorithm),
            escape_field(&algos),
            z.disksize_bytes,
            z.orig_data_size,
            z.compr_data_size,
            z.mem_used_total,
            z.same_pages,
            z.pages_compacted,
            z.is_swap_active,
            s.pressure.as_str(),
            s.pswpin_rate,
            s.pswpout_rate,
            s.swap_thrashing,
            e.auto_enabled,
            e.emergency_disabled,
            escape_field(&e.current_action),
            e.last_optimization_secs,
            e.next_eligible_secs,
            e.total_optimizations,
            e.last_reclaimed_kb,
            e.last_compressed_kb,
            c.psi_available,
            c.zram_module_available,
            c.zram_device_present,
            c.cgroup_v2,
            c.memory_reclaim_supported,
            c.swappiness_writable,
            c.helper_available,
        )
    }

    pub fn deserialize(line: &str) -> Option<Self> {
        let parts: Vec<&str> = line.trim_end_matches('\n').split('\t').collect();
        if parts.first() != Some(&"OK") || parts.len() < 52 {
            return None;
        }
        let mut iter = parts.iter().skip(1);
        macro_rules! next {
            () => {{
                *iter.next()?
            }};
        }

        let mut out = StatusPayload {
            snapshot: MemorySnapshot::default(),
            engine: EngineStatus::default(),
            caps: Capabilities::default(),
        };

        out.snapshot.timestamp_secs = next!().parse().ok()?;
        out.snapshot.mem.total_kb = next!().parse().ok()?;
        out.snapshot.mem.free_kb = next!().parse().ok()?;
        out.snapshot.mem.available_kb = next!().parse().ok()?;
        out.snapshot.mem.buffers_kb = next!().parse().ok()?;
        out.snapshot.mem.cached_kb = next!().parse().ok()?;
        out.snapshot.mem.sreclaimable_kb = next!().parse().ok()?;
        out.snapshot.mem.shmem_kb = next!().parse().ok()?;
        out.snapshot.mem.active_anon_kb = next!().parse().ok()?;
        out.snapshot.mem.inactive_anon_kb = next!().parse().ok()?;
        out.snapshot.mem.active_file_kb = next!().parse().ok()?;
        out.snapshot.mem.inactive_file_kb = next!().parse().ok()?;
        out.snapshot.mem.swap_total_kb = next!().parse().ok()?;
        out.snapshot.mem.swap_free_kb = next!().parse().ok()?;

        out.snapshot.psi.available = next!().parse().ok()?;
        out.snapshot.psi.some_avg10 = next!().parse().ok()?;
        out.snapshot.psi.some_avg60 = next!().parse().ok()?;
        out.snapshot.psi.full_avg10 = next!().parse().ok()?;
        out.snapshot.psi.some_total_us = next!().parse().ok()?;
        out.snapshot.psi.full_avg60 = next!().parse().ok()?;
        out.snapshot.psi.full_avg300 = next!().parse().ok()?;

        out.snapshot.zram.present = next!().parse().ok()?;
        out.snapshot.zram.device_name = unescape_field(next!());
        out.snapshot.zram.algorithm = unescape_field(next!());
        let algos = unescape_field(next!());
        out.snapshot.zram.available_algos = algos
            .split(',')
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
        out.snapshot.zram.disksize_bytes = next!().parse().ok()?;
        out.snapshot.zram.orig_data_size = next!().parse().ok()?;
        out.snapshot.zram.compr_data_size = next!().parse().ok()?;
        out.snapshot.zram.mem_used_total = next!().parse().ok()?;
        out.snapshot.zram.same_pages = next!().parse().ok()?;
        out.snapshot.zram.pages_compacted = next!().parse().ok()?;
        out.snapshot.zram.is_swap_active = next!().parse().ok()?;

        out.snapshot.pressure = MemoryPressureLevel::from_str(next!())?;
        out.snapshot.pswpin_rate = next!().parse().ok()?;
        out.snapshot.pswpout_rate = next!().parse().ok()?;
        out.snapshot.swap_thrashing = next!().parse().ok()?;

        out.engine.auto_enabled = next!().parse().ok()?;
        out.engine.emergency_disabled = next!().parse().ok()?;
        out.engine.current_action = unescape_field(next!());
        out.engine.last_optimization_secs = next!().parse().ok()?;
        out.engine.next_eligible_secs = next!().parse().ok()?;
        out.engine.total_optimizations = next!().parse().ok()?;
        out.engine.last_reclaimed_kb = next!().parse().ok()?;
        out.engine.last_compressed_kb = next!().parse().ok()?;

        out.caps.psi_available = next!().parse().ok()?;
        out.caps.zram_module_available = next!().parse().ok()?;
        out.caps.zram_device_present = next!().parse().ok()?;
        out.caps.cgroup_v2 = next!().parse().ok()?;
        out.caps.memory_reclaim_supported = next!().parse().ok()?;
        out.caps.swappiness_writable = next!().parse().ok()?;
        out.caps.helper_available = next!().parse().ok()?;

        Some(out)
    }
}

pub fn serialize_processes(procs: &[ProcessInfo]) -> String {
    let mut out = String::from("OK");
    for p in procs {
        out.push('\t');
        out.push_str(&format!(
            "{}|{}|{}|{:.1}|{}|{}|{}|{}|{}",
            p.pid,
            escape_field(&p.name),
            p.rss_kb,
            p.cpu_percent,
            p.category.as_str(),
            p.priority.as_str(),
            p.idle_secs,
            escape_field(&p.cgroup),
            p.is_foreground
        ));
    }
    out.push('\n');
    out
}

pub fn deserialize_processes(line: &str) -> Option<Vec<ProcessInfo>> {
    let mut parts = line.trim_end_matches('\n').split('\t');
    if parts.next() != Some("OK") {
        return None;
    }
    let mut list = Vec::new();
    for item in parts {
        if item.is_empty() {
            continue;
        }
        let cols: Vec<&str> = item.split('|').collect();
        if cols.len() < 9 {
            continue;
        }
        let pid = cols[0].parse().ok()?;
        let name = unescape_field(cols[1]);
        let rss_kb = cols[2].parse().ok()?;
        let cpu_percent = cols[3].parse().ok()?;
        let category = ProcessCategory::from_str(cols[4])?;
        let priority = ProcessPriority::from_str(cols[5])?;
        let idle_secs = cols[6].parse().ok()?;
        let cgroup = unescape_field(cols[7]);
        let is_foreground = cols[8].parse().ok()?;
        list.push(ProcessInfo {
            pid,
            name,
            rss_kb,
            cpu_percent,
            category,
            priority,
            idle_secs,
            cgroup,
            is_foreground,
        });
    }
    Some(list)
}

pub fn serialize_history(entries: &[HistoryEntry]) -> String {
    let mut out = String::from("OK");
    for e in entries {
        out.push('\t');
        out.push_str(&format!(
            "{}|{}",
            e.timestamp_secs,
            escape_field(&e.message)
        ));
    }
    out.push('\n');
    out
}

pub fn deserialize_history(line: &str) -> Option<Vec<HistoryEntry>> {
    let mut parts = line.trim_end_matches('\n').split('\t');
    if parts.next() != Some("OK") {
        return None;
    }
    let mut list = Vec::new();
    for item in parts {
        if let Some((ts, msg)) = item.split_once('|') {
            if let Ok(timestamp_secs) = ts.parse() {
                list.push(HistoryEntry {
                    timestamp_secs,
                    message: unescape_field(msg),
                });
            }
        }
    }
    Some(list)
}

pub fn serialize_opt_result(r: &OptimizationResult) -> String {
    format!(
        "OK\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
        r.timestamp_secs,
        r.reclaimed_kb,
        r.compressed_kb,
        r.swap_used_kb,
        r.pressure_before.as_str(),
        r.pressure_after.as_str(),
        escape_field(&r.summary)
    )
}

pub fn deserialize_opt_result(line: &str) -> Option<OptimizationResult> {
    let cols: Vec<&str> = line.trim_end_matches('\n').split('\t').collect();
    if cols.first() != Some(&"OK") || cols.len() < 8 {
        return None;
    }
    Some(OptimizationResult {
        timestamp_secs: cols[1].parse().ok()?,
        reclaimed_kb: cols[2].parse().ok()?,
        compressed_kb: cols[3].parse().ok()?,
        swap_used_kb: cols[4].parse().ok()?,
        pressure_before: MemoryPressureLevel::from_str(cols[5])?,
        pressure_after: MemoryPressureLevel::from_str(cols[6])?,
        summary: unescape_field(cols[7]),
    })
}

pub fn serialize_config(cfg: &Config) -> String {
    format!("OK\t{}\n", escape_field(&cfg.to_toml_string()))
}

pub fn deserialize_config(line: &str) -> Option<Config> {
    let (head, body) = line.trim_end_matches('\n').split_once('\t')?;
    if head != "OK" {
        return None;
    }
    Some(Config::from_toml_str(&unescape_field(body)))
}
