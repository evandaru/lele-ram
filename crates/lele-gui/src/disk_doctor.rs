use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone)]
pub struct SmartAttribute {
    pub id: u16,
    pub name: String,
    pub value: u16,
    pub worst: u16,
    pub thresh: u16,
    pub raw_value: String,
    pub raw_num: u64,
    pub when_failed: String,
}

#[derive(Debug, Clone)]
pub struct PartitionInfo {
    pub name: String,
    pub size_bytes: u64,
    pub fstype: String,
    pub mountpoint: String,
    pub used_percent: Option<u8>,
}

#[derive(Debug, Clone)]
pub struct DiskInfo {
    pub index: usize,
    pub device: String,
    pub model: String,
    pub serial: String,
    pub revision: String,
    pub size_bytes: u64,
    pub media_type: String,
    pub interface: String,
    pub temperature_c: Option<i32>,
    pub highest_temp_c: Option<i32>,
    pub health_percent: Option<u8>,
    pub performance_percent: Option<u8>,
    pub power_on_hours: Option<u64>,
    pub power_cycles: Option<u64>,
    pub est_lifetime_days: Option<u64>,
    pub est_lifetime_more_than_1000: bool,
    pub total_written_bytes: Option<u64>,
    pub total_read_bytes: Option<u64>,
    pub smart_passed: Option<bool>,
    pub status_lines: Vec<String>,
    pub smart_attrs: Vec<SmartAttribute>,
    pub partitions: Vec<PartitionInfo>,
    pub io_read_bytes: u64,
    pub io_write_bytes: u64,
    pub smart_scanned: bool,
    pub smart_error: Option<String>,
}

impl DiskInfo {
    pub fn size_mb(&self) -> u64 {
        self.size_bytes / (1024 * 1024)
    }

    pub fn format_size_human(&self) -> String {
        let gb = self.size_bytes as f64 / 1_000_000_000.0;
        if gb >= 1000.0 {
            format!("{} MB ({:.2} TB)", self.size_mb(), gb / 1000.0)
        } else {
            format!("{} MB ({:.1} GB)", self.size_mb(), gb)
        }
    }

    pub fn format_power_on_time(&self) -> String {
        match self.power_on_hours {
            Some(h) => format!("{} days, {} hours", h / 24, h % 24),
            None => "Scan S.M.A.R.T. to view".to_string(),
        }
    }

    pub fn format_est_lifetime(&self) -> String {
        if self.est_lifetime_more_than_1000 {
            return "more than 1000 days".to_string();
        }
        match self.est_lifetime_days {
            Some(d) => format!("{} days", d),
            None => "Scan S.M.A.R.T. to view".to_string(),
        }
    }
}

pub fn format_tb_gb(bytes: u64) -> String {
    let tb = bytes as f64 / (1024.0 * 1024.0 * 1024.0 * 1024.0);
    if tb >= 1.0 {
        format!("{:.2} TB", tb)
    } else {
        let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        format!("{:.2} GB", gb)
    }
}

/// Discovers physical disks without requiring root privileges using `lsblk`, `/sys/block`, and `udevadm`.
pub fn discover_disks() -> Vec<DiskInfo> {
    let mut disks = Vec::new();
    let out = Command::new("lsblk")
        .args([
            "-d",
            "-b",
            "-P",
            "-o",
            "NAME,MODEL,SERIAL,REV,SIZE,TRAN,ROTA,TYPE",
        ])
        .output();

    let Ok(out) = out else {
        return disks;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut idx = 0usize;

    for line in text.lines() {
        let fields = parse_lsblk_pairs(line);
        let dev_type = fields.get("TYPE").map(|s| s.as_str()).unwrap_or("");
        let name = fields.get("NAME").cloned().unwrap_or_default();
        if dev_type != "disk"
            || name.is_empty()
            || name.starts_with("zram")
            || name.starts_with("loop")
            || name.starts_with("ram")
            || name.starts_with("dm-")
        {
            continue;
        }

        let device = format!("/dev/{}", name);
        let size_bytes: u64 = fields
            .get("SIZE")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        if size_bytes == 0 {
            continue;
        }

        let mut model = fields.get("MODEL").cloned().unwrap_or_default();
        let mut serial = fields.get("SERIAL").cloned().unwrap_or_default();
        let mut revision = fields.get("REV").cloned().unwrap_or_default();
        let tran = fields.get("TRAN").cloned().unwrap_or_default();
        let rota = fields.get("ROTA").map(|s| s == "1").unwrap_or(false);

        // Enrich with udevadm (non-truncated model/serial)
        let udev = read_udev_props(&device);
        if let Some(m) = udev.get("ID_MODEL").filter(|s| !s.is_empty()) {
            model = m.replace('_', " ");
        }
        if let Some(s) = udev.get("ID_SERIAL_SHORT").filter(|s| !s.is_empty()) {
            serial = s.clone();
        }
        if let Some(r) = udev.get("ID_REVISION").filter(|s| !s.is_empty()) {
            revision = r.clone();
        }

        if model.is_empty() {
            model = read_sysfs_trimmed(&format!("/sys/block/{}/device/model", name))
                .unwrap_or_else(|| name.clone());
        }
        if revision.is_empty() {
            revision = read_sysfs_trimmed(&format!("/sys/block/{}/device/rev", name))
                .unwrap_or_else(|| "-".to_string());
        }
        if serial.is_empty() {
            serial = "-".to_string();
        }

        let media_type = if name.starts_with("nvme") || tran.eq_ignore_ascii_case("nvme") {
            "NVMe".to_string()
        } else if !rota {
            "SSD".to_string()
        } else {
            "HDD".to_string()
        };

        let interface = match tran.to_lowercase().as_str() {
            "sata" => "S-ATA".to_string(),
            "nvme" => "NVMe PCIe".to_string(),
            "usb" => "USB".to_string(),
            "" => "Unknown".to_string(),
            other => other.to_uppercase(),
        };

        let (io_read_bytes, io_write_bytes) = read_block_io_bytes(&name);
        let partitions = read_partitions(&name);

        disks.push(DiskInfo {
            index: idx,
            device,
            model: model.trim().to_string(),
            serial: serial.trim().to_string(),
            revision: revision.trim().to_string(),
            size_bytes,
            media_type,
            interface,
            temperature_c: None,
            highest_temp_c: None,
            health_percent: None,
            performance_percent: None,
            power_on_hours: None,
            power_cycles: None,
            est_lifetime_days: None,
            est_lifetime_more_than_1000: false,
            total_written_bytes: None,
            total_read_bytes: None,
            smart_passed: None,
            status_lines: vec![
                "Basic drive info loaded. Click \"Scan S.M.A.R.T. (Admin)\" for full health, temperature, wear & sector diagnostics.".to_string(),
            ],
            smart_attrs: Vec::new(),
            partitions,
            io_read_bytes,
            io_write_bytes,
            smart_scanned: false,
            smart_error: None,
        });
        idx += 1;
    }

    disks
}

/// Runs `smartctl -a` on all discovered disks. Tries unprivileged first, then `pkexec` once for all drives.
pub fn scan_smart_all(mut disks: Vec<DiskInfo>) -> Vec<DiskInfo> {
    if disks.is_empty() {
        return disks;
    }

    let dev_list: Vec<String> = disks.iter().map(|d| d.device.clone()).collect();

    // Try unprivileged smartctl first (works if user is in `disk` group or running as root)
    let mut outputs: HashMap<String, String> = HashMap::new();
    let mut need_root = false;

    for dev in &dev_list {
        match Command::new("smartctl").args(["-a", dev]).output() {
            Ok(out) => {
                let txt = String::from_utf8_lossy(&out.stdout).into_owned();
                let err = String::from_utf8_lossy(&out.stderr).into_owned();
                if txt.contains("Permission denied") || err.contains("Permission denied") {
                    need_root = true;
                    break;
                }
                if !txt.is_empty() {
                    outputs.insert(dev.clone(), txt);
                }
            }
            Err(_) => {
                need_root = true;
                break;
            }
        }
    }

    if need_root {
        outputs.clear();
        // Run a single pkexec invocation for all devices so user only authenticates once
        let mut script = String::new();
        for dev in &dev_list {
            if is_valid_dev_path(dev) {
                script.push_str(&format!(
                    "echo '===LELE_DEV:{}==='; smartctl -a '{}'; ",
                    dev, dev
                ));
            }
        }
        match Command::new("pkexec").args(["sh", "-c", &script]).output() {
            Ok(out) => {
                let combined = String::from_utf8_lossy(&out.stdout);
                let err = String::from_utf8_lossy(&out.stderr);
                if combined.trim().is_empty() && !err.trim().is_empty() {
                    for d in &mut disks {
                        d.smart_error = Some(err.trim().to_string());
                    }
                    return disks;
                }
                let mut cur_dev: Option<String> = None;
                let mut buf = String::new();
                for line in combined.lines() {
                    if let Some(rest) = line.strip_prefix("===LELE_DEV:") {
                        if let Some(dev) = cur_dev.take() {
                            outputs.insert(dev, std::mem::take(&mut buf));
                        }
                        cur_dev = Some(rest.trim_end_matches("===").to_string());
                    } else {
                        buf.push_str(line);
                        buf.push('\n');
                    }
                }
                if let Some(dev) = cur_dev.take() {
                    outputs.insert(dev, buf);
                }
            }
            Err(e) => {
                for d in &mut disks {
                    d.smart_error = Some(format!("Failed to launch pkexec: {}", e));
                }
                return disks;
            }
        }
    }

    for disk in &mut disks {
        if let Some(raw) = outputs.get(&disk.device) {
            apply_smartctl_output(disk, raw);
        }
    }

    disks
}

/// Runs a short S.M.A.R.T. self-test on a single device via `pkexec`.
pub fn run_short_selftest(device: &str) -> Result<String, String> {
    if !is_valid_dev_path(device) {
        return Err("Invalid device path".to_string());
    }
    let out = Command::new("pkexec")
        .args(["smartctl", "-t", "short", device])
        .output()
        .map_err(|e| format!("Failed to run pkexec: {}", e))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if out.status.success() {
        Ok(if stdout.is_empty() {
            format!("Short S.M.A.R.T. self-test started on {}", device)
        } else {
            stdout
        })
    } else {
        Err(if stderr.is_empty() { stdout } else { stderr })
    }
}

pub fn generate_text_report(disks: &[DiskInfo]) -> String {
    let mut out = String::new();
    out.push_str("Lele RAM — Disk Doctor S.M.A.R.T. Report\n");
    out.push_str("========================================\n\n");
    for d in disks {
        out.push_str(&format!("HDD Device  {}: {}\n", d.index, d.device));
        out.push_str(&format!("HDD Model ID : {}\n", d.model));
        out.push_str(&format!("HDD Serial No: {}\n", d.serial));
        out.push_str(&format!("HDD Revision : {}\n", d.revision));
        out.push_str(&format!("HDD Size     : {}\n", d.format_size_human()));
        out.push_str(&format!("Interface    : {}\n", d.interface));
        if let Some(t) = d.temperature_c {
            out.push_str(&format!("Temperature  : {} °C\n", t));
        }
        if let Some(ht) = d.highest_temp_c {
            out.push_str(&format!("Highest Temp.: {} °C\n", ht));
        }
        if let Some(h) = d.health_percent {
            out.push_str(&format!("Health       : {} %\n", h));
        }
        if let Some(p) = d.performance_percent {
            out.push_str(&format!("Performance  : {} %\n", p));
        }
        out.push_str(&format!("Power on time: {}\n", d.format_power_on_time()));
        out.push_str(&format!("Est. lifetime: {}\n", d.format_est_lifetime()));
        if let Some(w) = d.total_written_bytes {
            out.push_str(&format!("Total written: {}\n", format_tb_gb(w)));
        }
        for line in &d.status_lines {
            out.push_str(&format!("  {}\n", line));
        }
        out.push('\n');
    }
    out
}

pub fn apply_smartctl_output(disk: &mut DiskInfo, raw: &str) {
    disk.smart_scanned = true;
    disk.smart_error = None;
    disk.smart_attrs.clear();

    let mut in_attrs = false;
    let mut is_nvme = disk.media_type == "NVMe";
    let mut sector_size: u64 = 512;

    for line in raw.lines() {
        let trimmed = line.trim();

        if let Some(v) = trimmed.strip_prefix("Device Model:") {
            let m = v.trim();
            if !m.is_empty() {
                disk.model = m.to_string();
            }
        } else if let Some(v) = trimmed.strip_prefix("Model Number:") {
            let m = v.trim();
            if !m.is_empty() {
                disk.model = m.to_string();
            }
            is_nvme = true;
        } else if let Some(v) = trimmed.strip_prefix("Serial Number:") {
            let s = v.trim();
            if !s.is_empty() {
                disk.serial = s.to_string();
            }
        } else if let Some(v) = trimmed.strip_prefix("Firmware Version:") {
            let r = v.trim();
            if !r.is_empty() {
                disk.revision = r.to_string();
            }
        } else if let Some(v) = trimmed.strip_prefix("SATA Version is:") {
            let s = v.trim();
            if s.contains("6.0 Gb/s") || s.contains("6 Gbps") {
                disk.interface = "S-ATA Gen3, 6 Gbps".to_string();
            } else if s.contains("3.0 Gb/s") {
                disk.interface = "S-ATA Gen2, 3 Gbps".to_string();
            } else if !s.is_empty() {
                disk.interface = format!("S-ATA ({})", s);
            }
        } else if let Some(v) = trimmed.strip_prefix("Rotation Rate:") {
            if v.contains("Solid State Device") {
                disk.media_type = "SSD".to_string();
            } else if v.contains("rpm") {
                disk.media_type = "HDD".to_string();
            }
        } else if let Some(v) = trimmed.strip_prefix("Sector Size:") {
            if v.contains("4096 bytes physical") && v.contains("4096 bytes logical") {
                sector_size = 4096;
            }
        } else if trimmed.starts_with("SMART overall-health self-assessment test result:")
            || trimmed.starts_with("SMART Health Status:")
        {
            disk.smart_passed = Some(trimmed.contains("PASSED") || trimmed.contains("OK"));
        }

        // NVMe fields
        if is_nvme {
            if let Some(v) = trimmed.strip_prefix("Temperature:") {
                if let Some(t) = parse_first_i32(v) {
                    disk.temperature_c = Some(t);
                }
            } else if let Some(v) = trimmed.strip_prefix("Power On Hours:") {
                if let Some(h) = parse_first_u64_commas(v) {
                    disk.power_on_hours = Some(h);
                }
            } else if let Some(v) = trimmed.strip_prefix("Power Cycles:") {
                if let Some(c) = parse_first_u64_commas(v) {
                    disk.power_cycles = Some(c);
                }
            } else if let Some(v) = trimmed.strip_prefix("Percentage Used:") {
                if let Some(used) = parse_first_u64_commas(v) {
                    let h = 100u64.saturating_sub(used.min(100)) as u8;
                    disk.health_percent = Some(h);
                }
            } else if let Some(v) = trimmed.strip_prefix("Data Units Written:") {
                if let Some(units) = parse_first_u64_commas(v) {
                    // 1 data unit = 1000 * 512 bytes = 512,000 bytes
                    disk.total_written_bytes = Some(units.saturating_mul(512_000));
                }
            } else if let Some(v) = trimmed.strip_prefix("Data Units Read:") {
                if let Some(units) = parse_first_u64_commas(v) {
                    disk.total_read_bytes = Some(units.saturating_mul(512_000));
                }
            }
        }

        if trimmed.starts_with("ID# ATTRIBUTE_NAME") {
            in_attrs = true;
            continue;
        }
        if in_attrs {
            if trimmed.is_empty() || trimmed.starts_with("SMART Error Log") {
                in_attrs = false;
                continue;
            }
            if let Some(attr) = parse_smart_attr_line(trimmed) {
                disk.smart_attrs.push(attr);
            }
        }
    }

    if !is_nvme {
        compute_ata_metrics(disk, sector_size);
    } else {
        if disk.health_percent.is_none() {
            disk.health_percent = Some(if disk.smart_passed == Some(false) { 0 } else { 100 });
        }
        disk.performance_percent = Some(100);
        compute_lifetime_and_verdict(disk, None);
    }
}

fn compute_ata_metrics(disk: &mut DiskInfo, _sector_size: u64) {
    let mut reallocated: u64 = 0;
    let mut pending: u64 = 0;
    let mut uncorrectable: u64 = 0;
    let mut reported_uncorr: u64 = 0;
    let mut crc_errors: u64 = 0;
    let mut wear_attr: Option<&SmartAttribute> = None;

    for attr in &disk.smart_attrs {
        match attr.id {
            5 => reallocated = attr.raw_num,
            12 => disk.power_cycles = Some(attr.raw_num),
            9 => disk.power_on_hours = Some(attr.raw_num),
            187 => reported_uncorr = attr.raw_num,
            197 => pending = attr.raw_num,
            198 => uncorrectable = attr.raw_num,
            199 => crc_errors = attr.raw_num,
            190 | 194 => {
                // Temperature: raw_value often looks like "41 (Min/Max 20/59)" or "41"
                if disk.temperature_c.is_none() {
                    if let Some((cur, max_t)) = parse_temp_and_max(&attr.raw_value) {
                        disk.temperature_c = Some(cur);
                        if max_t.is_some() {
                            disk.highest_temp_c = max_t;
                        }
                    }
                }
            }
            173 | 177 | 202 | 231 | 233 => {
                if disk.media_type == "SSD" && wear_attr.is_none() {
                    wear_attr = Some(attr);
                }
            }
            241 => {
                // Total_LBAs_Written (usually 512B LBAs, or some SSDs report GiB)
                disk.total_written_bytes = Some(attr.raw_num.saturating_mul(512));
            }
            242 => {
                disk.total_read_bytes = Some(attr.raw_num.saturating_mul(512));
            }
            246 => {
                if disk.total_written_bytes.is_none() {
                    disk.total_written_bytes = Some(attr.raw_num.saturating_mul(512));
                }
            }
            249 => {
                if disk.total_written_bytes.is_none() {
                    disk.total_written_bytes = Some(attr.raw_num.saturating_mul(1024 * 1024 * 1024));
                }
            }
            _ => {}
        }
    }

    // Calculate Health %
    let mut health: i32 = 100;
    let mut wear_reason: Option<String> = None;

    if let Some(wa) = wear_attr {
        // Most SSDs report remaining health in VALUE (0..100)
        let val = (wa.value as i32).clamp(0, 100);
        if val < health {
            health = val;
            wear_reason = Some(format!("#{} {}", wa.id, wa.name.replace('_', " ")));
        }
    }

    if reallocated > 0 {
        health -= (reallocated.min(50) as i32) * 2;
    }
    if pending > 0 {
        health -= (pending.min(30) as i32) * 3;
    }
    if uncorrectable > 0 {
        health -= (uncorrectable.min(30) as i32) * 4;
    }
    if reported_uncorr > 0 {
        health -= reported_uncorr.min(20) as i32;
    }
    if disk.smart_passed == Some(false) {
        health = health.min(10);
    }

    disk.health_percent = Some(health.clamp(0, 100) as u8);

    // Performance %
    let perf = if crc_errors > 10 {
        90
    } else if crc_errors > 0 {
        98
    } else {
        100
    };
    disk.performance_percent = Some(perf);

    compute_lifetime_and_verdict(disk, wear_reason);
}

fn compute_lifetime_and_verdict(disk: &mut DiskInfo, wear_reason: Option<String>) {
    let health = disk.health_percent.unwrap_or(100);
    let mut reallocated = 0u64;
    let mut pending = 0u64;
    let mut uncorrectable = 0u64;
    for a in &disk.smart_attrs {
        match a.id {
            5 => reallocated = a.raw_num,
            197 => pending = a.raw_num,
            198 => uncorrectable = a.raw_num,
            _ => {}
        }
    }

    // Estimated remaining lifetime
    if disk.media_type == "SSD" && health < 100 {
        if let Some(hours) = disk.power_on_hours {
            let days_used = (hours / 24).max(1);
            let used_pct = (100u64.saturating_sub(health as u64)).max(1);
            let est = (days_used * (health as u64)) / used_pct;
            if est > 1000 {
                disk.est_lifetime_more_than_1000 = true;
            } else {
                disk.est_lifetime_days = Some(est.max(1));
            }
        }
    } else if health >= 90 && pending == 0 && uncorrectable == 0 {
        disk.est_lifetime_more_than_1000 = true;
    } else {
        disk.est_lifetime_days = Some((health as u64) * 5);
    }

    let mut lines = Vec::new();
    let kind_label = if disk.media_type == "SSD" || disk.media_type == "NVMe" {
        "solid state disk"
    } else {
        "hard disk"
    };

    if disk.smart_passed == Some(false) || health < 30 {
        lines.push(format!(
            "CRITICAL: The {} health is severely degraded ({}%). Back up your data immediately!",
            kind_label, health
        ));
    } else if pending > 0 || uncorrectable > 0 || reallocated > 0 {
        lines.push(format!(
            "WARNING: {} problematic/weak sectors detected (Reallocated: {}, Pending: {}, Uncorrectable: {}).",
            reallocated + pending + uncorrectable,
            reallocated,
            pending,
            uncorrectable
        ));
    } else {
        lines.push(format!(
            "The status of the {} is PERFECT. Problematic or weak sectors were not found.",
            kind_label
        ));
    }

    if let Some(reason) = wear_reason {
        lines.push(format!(
            "The health is determined by SSD specific S.M.A.R.T. attribute(s): {}",
            reason
        ));
    }

    if let Some(t) = disk.temperature_c {
        if t >= 55 {
            lines.push(format!(
                "Temperature is high ({} °C). Improve airflow/cooling for this drive.",
                t
            ));
        }
    }

    if health < 80 || pending > 0 || reallocated > 0 {
        lines.push("It is recommended to continuously monitor the disk status.".to_string());
    } else {
        lines.push("No actions needed.".to_string());
    }

    disk.status_lines = lines;
}

fn parse_smart_attr_line(line: &str) -> Option<SmartAttribute> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 10 {
        return None;
    }
    let id: u16 = parts[0].parse().ok()?;
    let name = parts[1].to_string();
    let value: u16 = parts[3].parse().ok()?;
    let worst: u16 = parts[4].parse().ok()?;
    let thresh: u16 = parts[5].parse().ok()?;
    let when_failed = parts[8].to_string();
    let raw_value = parts[9..].join(" ");
    let raw_num = parts[9]
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);

    Some(SmartAttribute {
        id,
        name,
        value,
        worst,
        thresh,
        raw_value,
        raw_num,
        when_failed,
    })
}

fn parse_temp_and_max(raw: &str) -> Option<(i32, Option<i32>)> {
    let cur = parse_first_i32(raw)?;
    let mut max_t = None;
    if let Some(idx) = raw.rfind('/') {
        let after = &raw[idx + 1..];
        let digits: String = after
            .chars()
            .skip_while(|c| !c.is_ascii_digit() && *c != '-')
            .take_while(|c| c.is_ascii_digit() || *c == '-')
            .collect();
        if let Ok(m) = digits.parse::<i32>() {
            max_t = Some(m);
        }
    }
    Some((cur, max_t))
}

fn parse_first_i32(s: &str) -> Option<i32> {
    let token: String = s
        .trim()
        .chars()
        .skip_while(|c| !c.is_ascii_digit() && *c != '-')
        .take_while(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    token.parse().ok()
}

fn parse_first_u64_commas(s: &str) -> Option<u64> {
    let cleaned: String = s
        .trim()
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit() || *c == ',')
        .filter(|c| *c != ',')
        .collect();
    cleaned.parse().ok()
}

fn is_valid_dev_path(dev: &str) -> bool {
    dev.starts_with("/dev/")
        && dev.len() > 5
        && dev[5..]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn parse_lsblk_pairs(line: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut rest = line.trim();
    while !rest.is_empty() {
        let Some(eq) = rest.find('=') else {
            break;
        };
        let key = rest[..eq].trim().to_string();
        rest = &rest[eq + 1..];
        if let Some(after_q) = rest.strip_prefix('"') {
            if let Some(end_q) = after_q.find('"') {
                let val = after_q[..end_q].to_string();
                map.insert(key, val);
                rest = after_q[end_q + 1..].trim_start();
            } else {
                break;
            }
        } else {
            break;
        }
    }
    map
}

fn read_udev_props(device: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(out) = Command::new("udevadm")
        .args(["info", "--query=property", &format!("--name={}", device)])
        .output()
    else {
        return map;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    map
}

fn read_sysfs_trimmed(path: &str) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn read_block_io_bytes(dev_name: &str) -> (u64, u64) {
    let path = format!("/sys/block/{}/stat", dev_name);
    let Ok(content) = fs::read_to_string(path) else {
        return (0, 0);
    };
    let cols: Vec<&str> = content.split_whitespace().collect();
    if cols.len() >= 7 {
        let sectors_read: u64 = cols[2].parse().unwrap_or(0);
        let sectors_written: u64 = cols[6].parse().unwrap_or(0);
        (sectors_read * 512, sectors_written * 512)
    } else {
        (0, 0)
    }
}

fn read_partitions(dev_name: &str) -> Vec<PartitionInfo> {
    let mut parts = Vec::new();
    let Ok(out) = Command::new("lsblk")
        .args([
            "-b",
            "-P",
            "-o",
            "NAME,SIZE,FSTYPE,MOUNTPOINT,FSUSE%,TYPE",
            &format!("/dev/{}", dev_name),
        ])
        .output()
    else {
        return parts;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let fields = parse_lsblk_pairs(line);
        if fields.get("TYPE").map(|s| s.as_str()) != Some("part") {
            continue;
        }
        let name = fields.get("NAME").cloned().unwrap_or_default();
        let size_bytes = fields
            .get("SIZE")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let fstype = fields.get("FSTYPE").cloned().unwrap_or_default();
        let mountpoint = fields.get("MOUNTPOINT").cloned().unwrap_or_default();
        let used_percent = fields
            .get("FSUSE%")
            .and_then(|s| s.trim_end_matches('%').trim().parse::<u8>().ok());
        if !Path::new(&format!("/dev/{}", name)).exists() {
            continue;
        }
        parts.push(PartitionInfo {
            name,
            size_bytes,
            fstype,
            mountpoint,
            used_percent,
        });
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ata_smartctl_sample() {
        let sample = r#"
Device Model:     SAMSUNG MZNLN128HAHQ-000H1
Serial Number:    S3T8NA1K800837
Firmware Version: MVT23H3Q
SATA Version is:  SATA 3.1, 6.0 Gb/s (current: 6.0 Gb/s)
Rotation Rate:    Solid State Device
SMART overall-health self-assessment test result: PASSED

ID# ATTRIBUTE_NAME          FLAG     VALUE WORST THRESH TYPE      UPDATED  WHEN_FAILED RAW_VALUE
  5 Reallocated_Sector_Ct   0x0033   100   100   010    Pre-fail  Always       -       0
  9 Power_On_Hours          0x0032   096   096   000    Old_age   Always       -       19137
 12 Power_Cycle_Count       0x0032   095   095   000    Old_age   Always       -       4120
173 Wear_Leveling_Count     0x0013   059   059   005    Pre-fail  Always       -       832
190 Airflow_Temperature_Cel 0x0032   059   041   000    Old_age   Always       -       41 (Min/Max 18/59)
241 Total_LBAs_Written      0x0032   099   099   000    Old_age   Always       -       148800000000
"#;
        let mut disk = DiskInfo {
            index: 0,
            device: "/dev/sda".to_string(),
            model: String::new(),
            serial: String::new(),
            revision: String::new(),
            size_bytes: 128_035_676_160,
            media_type: "SSD".to_string(),
            interface: "S-ATA".to_string(),
            temperature_c: None,
            highest_temp_c: None,
            health_percent: None,
            performance_percent: None,
            power_on_hours: None,
            power_cycles: None,
            est_lifetime_days: None,
            est_lifetime_more_than_1000: false,
            total_written_bytes: None,
            total_read_bytes: None,
            smart_passed: None,
            status_lines: Vec::new(),
            smart_attrs: Vec::new(),
            partitions: Vec::new(),
            io_read_bytes: 0,
            io_write_bytes: 0,
            smart_scanned: false,
            smart_error: None,
        };
        apply_smartctl_output(&mut disk, sample);
        assert_eq!(disk.model, "SAMSUNG MZNLN128HAHQ-000H1");
        assert_eq!(disk.serial, "S3T8NA1K800837");
        assert_eq!(disk.revision, "MVT23H3Q");
        assert_eq!(disk.interface, "S-ATA Gen3, 6 Gbps");
        assert_eq!(disk.temperature_c, Some(41));
        assert_eq!(disk.highest_temp_c, Some(59));
        assert_eq!(disk.health_percent, Some(59));
        assert_eq!(disk.performance_percent, Some(100));
        assert_eq!(disk.power_on_hours, Some(19137));
        assert_eq!(disk.format_power_on_time(), "797 days, 9 hours");
        assert!(disk.total_written_bytes.is_some());
    }
}
