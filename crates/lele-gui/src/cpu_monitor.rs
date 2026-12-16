use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Default)]
pub struct CpuSnapshot {
    pub usage_percent: f64,
    pub load_avg: String,
    pub cores: usize,
    pub temp_c: Option<i32>,
    pub model: String,
}

pub struct CpuMonitor {
    prev_total: u64,
    prev_idle: u64,
    model: String,
    cores: usize,
}

impl CpuMonitor {
    pub fn new() -> Self {
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        let model = read_cpu_model();
        let (prev_total, prev_idle) = read_proc_stat_totals().unwrap_or((0, 0));
        Self {
            prev_total,
            prev_idle,
            model,
            cores,
        }
    }

    pub fn sample(&mut self) -> CpuSnapshot {
        let mut usage_percent = 0.0;
        if let Some((total, idle)) = read_proc_stat_totals() {
            let dt = total.saturating_sub(self.prev_total);
            let di = idle.saturating_sub(self.prev_idle);
            if dt > 0 {
                usage_percent = ((dt.saturating_sub(di)) as f64 / dt as f64) * 100.0;
            }
            self.prev_total = total;
            self.prev_idle = idle;
        }

        CpuSnapshot {
            usage_percent: usage_percent.clamp(0.0, 100.0),
            load_avg: read_load_avg(),
            cores: self.cores,
            temp_c: read_cpu_temp_c(),
            model: self.model.clone(),
        }
    }
}

fn read_proc_stat_totals() -> Option<(u64, u64)> {
    let content = fs::read_to_string("/proc/stat").ok()?;
    let line = content.lines().next()?;
    let mut parts = line.split_whitespace();
    if parts.next()? != "cpu" {
        return None;
    }
    let vals: Vec<u64> = parts.filter_map(|s| s.parse::<u64>().ok()).collect();
    if vals.len() < 4 {
        return None;
    }
    let idle = vals[3].saturating_add(*vals.get(4).unwrap_or(&0));
    let total: u64 = vals.iter().sum();
    Some((total, idle))
}

fn read_load_avg() -> String {
    let Ok(s) = fs::read_to_string("/proc/loadavg") else {
        return "—".to_string();
    };
    let parts: Vec<&str> = s.split_whitespace().take(3).collect();
    if parts.len() == 3 {
        format!("{} / {} / {}", parts[0], parts[1], parts[2])
    } else {
        "—".to_string()
    }
}

fn read_cpu_model() -> String {
    let Ok(s) = fs::read_to_string("/proc/cpuinfo") else {
        return "Unknown CPU".to_string();
    };
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix("model name") {
            if let Some((_, val)) = rest.split_once(':') {
                let cleaned = val
                    .trim()
                    .replace("(R)", "")
                    .replace("(TM)", "")
                    .replace("CPU ", "");
                return cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
            }
        }
    }
    "Unknown CPU".to_string()
}

fn read_cpu_temp_c() -> Option<i32> {
    if let Ok(entries) = fs::read_dir("/sys/class/hwmon") {
        let mut fallback: Option<i32> = None;
        for entry in entries.flatten() {
            let dir = entry.path();
            let name = fs::read_to_string(dir.join("name"))
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let is_cpu_sensor = matches!(
                name.as_str(),
                "k10temp" | "coretemp" | "zenpower" | "cpu_thermal" | "acpitz"
            );
            if let Some(temp) = read_hwmon_temp(&dir) {
                if name == "k10temp" || name == "coretemp" || name == "zenpower" {
                    return Some(temp);
                }
                if is_cpu_sensor && fallback.is_none() {
                    fallback = Some(temp);
                }
            }
        }
        if fallback.is_some() {
            return fallback;
        }
    }

    let tz = Path::new("/sys/class/thermal/thermal_zone0/temp");
    if let Ok(raw) = fs::read_to_string(tz) {
        if let Ok(mc) = raw.trim().parse::<i32>() {
            return Some(mc / 1000);
        }
    }
    None
}

fn read_hwmon_temp(dir: &Path) -> Option<i32> {
    for idx in 1..=6 {
        let p = dir.join(format!("temp{}_input", idx));
        if let Ok(raw) = fs::read_to_string(p) {
            if let Ok(mc) = raw.trim().parse::<i32>() {
                if mc > 0 && mc < 150_000 {
                    return Some(mc / 1000);
                }
            }
        }
    }
    None
}
