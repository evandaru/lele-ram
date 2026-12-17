use lele_common::{format_bytes, format_kb};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

fn read_trim(path: &str) -> String {
    fs::read_to_string(path)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

fn run_out(bin: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        None
    }
}

fn has_bin(bin: &str) -> bool {
    Command::new("which")
        .arg(bin)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn parse_os_release() -> (String, String, String) {
    let txt = read_trim("/etc/os-release");
    let mut name = String::new();
    let mut ver = String::new();
    let mut id = String::new();
    for l in txt.lines() {
        if let Some(v) = l.strip_prefix("PRETTY_NAME=") {
            name = v.trim_matches('"').to_string();
        } else if let Some(v) = l.strip_prefix("VERSION_ID=") {
            ver = v.trim_matches('"').to_string();
        } else if let Some(v) = l.strip_prefix("ID=") {
            id = v.trim_matches('"').to_string();
        }
    }
    (name, ver, id)
}

fn detect_init_system() -> &'static str {
    if Path::new("/run/systemd/system").exists() {
        "systemd"
    } else if Path::new("/run/openrc").exists() || has_bin("rc-service") {
        "OpenRC"
    } else if Path::new("/run/runit").exists() || has_bin("sv") {
        "runit"
    } else if Path::new("/run/s6").exists() || has_bin("s6-svc") {
        "s6"
    } else if has_bin("dinitctl") {
        "dinit"
    } else {
        "Unknown"
    }
}

fn read_meminfo_kb() -> (u64, u64, u64, u64, u64, u64, u64) {
    let txt = read_trim("/proc/meminfo");
    let mut total = 0;
    let mut avail = 0;
    let mut free = 0;
    let mut cached = 0;
    let mut buffers = 0;
    let mut swap_t = 0;
    let mut swap_f = 0;
    for l in txt.lines() {
        let mut p = l.split_whitespace();
        let k = p.next().unwrap_or("");
        let v: u64 = p.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        match k {
            "MemTotal:" => total = v,
            "MemAvailable:" => avail = v,
            "MemFree:" => free = v,
            "Cached:" => cached = v,
            "Buffers:" => buffers = v,
            "SwapTotal:" => swap_t = v,
            "SwapFree:" => swap_f = v,
            _ => {}
        }
    }
    (total, avail, free, cached, buffers, swap_t, swap_f)
}

fn max_cpu_temp_c() -> Option<f32> {
    let mut max_t: Option<f32> = None;
    let Ok(rd) = fs::read_dir("/sys/class/hwmon") else {
        return None;
    };
    for e in rd.flatten() {
        let p = e.path();
        let name = read_trim(&p.join("name").to_string_lossy());
        if matches!(name.as_str(), "k10temp" | "coretemp" | "zenpower" | "acpitz" | "cpu_thermal") {
            if let Ok(files) = fs::read_dir(&p) {
                for f in files.flatten() {
                    let fname = f.file_name().to_string_lossy().to_string();
                    if fname.starts_with("temp") && fname.ends_with("_input") {
                        if let Ok(mc) = read_trim(&f.path().to_string_lossy()).parse::<f32>() {
                            let c = mc / 1000.0;
                            if c > 0.0 && c < 130.0 {
                                max_t = Some(max_t.map_or(c, |m| m.max(c)));
                            }
                        }
                    }
                }
            }
        }
    }
    max_t
}

fn compute_health() -> (u8, Vec<(&'static str, &'static str, String)>) {
    let mut score: i32 = 100;
    let mut findings = Vec::new();
    let (mem_t, mem_a, _, _, _, swap_t, swap_f) = read_meminfo_kb();
    let ram_pct = if mem_t > 0 {
        ((mem_t.saturating_sub(mem_a)) as f64 / mem_t as f64) * 100.0
    } else {
        0.0
    };
    if ram_pct > 90.0 {
        score -= 22;
        findings.push(("CRITICAL", "Memory Pressure High", format!("RAM usage is {:.1}%. Check top memory-consuming processes or enable ZRAM.", ram_pct)));
    } else if ram_pct > 75.0 {
        score -= 10;
        findings.push(("WARNING", "Elevated RAM Usage", format!("RAM usage is {:.1}%. Monitor background apps.", ram_pct)));
    } else {
        findings.push(("OK", "Memory", format!("RAM usage is healthy ({:.1}% used).", ram_pct)));
    }

    if swap_t > 0 {
        let swap_used = swap_t.saturating_sub(swap_f);
        let sw_pct = (swap_used as f64 / swap_t as f64) * 100.0;
        if sw_pct > 60.0 {
            score -= 12;
            findings.push(("WARNING", "Heavy Swap Usage", format!("Swap is {:.1}% used ({}).", sw_pct, format_kb(swap_used))));
        }
    }

    if let Some(t) = max_cpu_temp_c() {
        if t >= 90.0 {
            score -= 25;
            findings.push(("CRITICAL", "CPU Overheating", format!("CPU temperature is {:.1}°C. Check cooling fan & thermal paste.", t)));
        } else if t >= 80.0 {
            score -= 10;
            findings.push(("WARNING", "Warm CPU Temperature", format!("CPU temperature is {:.1}°C under current load.", t)));
        } else {
            findings.push(("OK", "Thermal", format!("CPU temperature is normal ({:.1}°C).", t)));
        }
    }

    // Root disk space
    if let Some(df) = run_out("df", &["-P", "/"]) {
        if let Some(line) = df.lines().nth(1) {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if let Some(pct_s) = cols.get(4) {
                if let Ok(pct) = pct_s.trim_end_matches('%').parse::<u32>() {
                    if pct >= 92 {
                        score -= 20;
                        findings.push(("CRITICAL", "Low Root Disk Space", format!("/ partition is {}% full. Run System Cleaner.", pct)));
                    } else if pct >= 80 {
                        score -= 8;
                        findings.push(("WARNING", "Root Disk Filling Up", format!("/ partition is {}% full.", pct)));
                    } else {
                        findings.push(("OK", "Storage", format!("/ partition usage is healthy ({}%).", pct)));
                    }
                }
            }
        }
    }

    (score.clamp(0, 100) as u8, findings)
}

fn kv(out: &mut String, k: &str, v: &str) {
    if !v.trim().is_empty() {
        out.push_str(k);
        out.push('\t');
        out.push_str(&v.replace(['\t', '\n'], " "));
        out.push('\n');
    }
}

fn card(out: &mut String, title: &str) {
    out.push_str("@@CARD\t");
    out.push_str(title);
    out.push('\n');
}

fn bar(out: &mut String, label: &str, frac: f64, val: &str) {
    out.push_str(&format!("@@BAR\t{}\t{:.4}\t{}\n", label, frac.clamp(0.0, 1.0), val));
}

fn note(out: &mut String, level: &str, title: &str, body: &str) {
    out.push_str(&format!("@@NOTE\t{}\t{}\t{}\n", level, title, body));
}

pub fn collect_section(sec: &str) -> String {
    let mut o = String::new();
    match sec {
        "overview" => {
            let (os_name, os_ver, _) = parse_os_release();
            let hostname = read_trim("/etc/hostname");
            let kernel = read_trim("/proc/sys/kernel/osrelease");
            let arch = run_out("uname", &["-m"]).unwrap_or_default();
            let uptime_s: f64 = read_trim("/proc/uptime")
                .split_whitespace()
                .next()
                .and_then(|x| x.parse().ok())
                .unwrap_or(0.0);
            let up_h = (uptime_s / 3600.0) as u64;
            let up_m = ((uptime_s % 3600.0) / 60.0) as u64;
            let vendor = read_trim("/sys/class/dmi/id/sys_vendor");
            let model = read_trim("/sys/class/dmi/id/product_name");
            let de = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
            let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();

            let (score, findings) = compute_health();
            card(&mut o, "SYSTEM HEALTH & INTELLIGENCE");
            bar(&mut o, "Overall Health Score", score as f64 / 100.0, &format!("{}/100", score));
            for (lvl, t, b) in findings {
                note(&mut o, lvl, t, &b);
            }

            card(&mut o, "DEVICE & OS OVERVIEW");
            kv(&mut o, "Hostname", &hostname);
            kv(&mut o, "Manufacturer", &vendor);
            kv(&mut o, "Model", &model);
            kv(&mut o, "Operating System", &format!("{} {}", os_name, os_ver));
            kv(&mut o, "Kernel", &kernel);
            kv(&mut o, "Architecture", &arch);
            kv(&mut o, "Init System", detect_init_system());
            kv(&mut o, "Uptime", &format!("{}h {}m", up_h, up_m));
            kv(&mut o, "Desktop / Session", &format!("{} ({})", de, session));

            let (mem_t, mem_a, _, _, _, swap_t, swap_f) = read_meminfo_kb();
            let used = mem_t.saturating_sub(mem_a);
            card(&mut o, "LIVE RESOURCE SUMMARY");
            if mem_t > 0 {
                bar(&mut o, "RAM Usage", used as f64 / mem_t as f64, &format!("{} / {}", format_kb(used), format_kb(mem_t)));
            }
            if swap_t > 0 {
                let su = swap_t.saturating_sub(swap_f);
                bar(&mut o, "Swap Usage", su as f64 / swap_t as f64, &format!("{} / {}", format_kb(su), format_kb(swap_t)));
            }
            if let Some(t) = max_cpu_temp_c() {
                bar(&mut o, "CPU Temperature", (t / 100.0) as f64, &format!("{:.1} °C", t));
            }
        }
        "cpu" => {
            card(&mut o, "PROCESSOR IDENTITY & TOPOLOGY");
            if let Some(lscpu) = run_out("lscpu", &[]) {
                for line in lscpu.lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        let k = k.trim();
                        if !k.eq_ignore_ascii_case("Flags") && !k.starts_with("Vulnerability") {
                            kv(&mut o, k, v.trim());
                        }
                    }
                }
            }
            card(&mut o, "FREQUENCY SCALING & GOVERNOR");
            kv(&mut o, "Governor", &read_trim("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor"));
            kv(&mut o, "Driver", &read_trim("/sys/devices/system/cpu/cpu0/cpufreq/scaling_driver"));
            kv(&mut o, "Load Average", &read_trim("/proc/loadavg"));
            if let Some(t) = max_cpu_temp_c() {
                kv(&mut o, "Package Temperature", &format!("{:.1} °C", t));
            }
        }
        "memory" => {
            let (t, a, f, c, b, st, sf) = read_meminfo_kb();
            let used = t.saturating_sub(a);
            card(&mut o, "PHYSICAL & VIRTUAL MEMORY");
            if t > 0 {
                bar(&mut o, "RAM Used", used as f64 / t as f64, &format!("{} / {}", format_kb(used), format_kb(t)));
            }
            kv(&mut o, "Total RAM", &format_kb(t));
            kv(&mut o, "Available RAM", &format_kb(a));
            kv(&mut o, "Free RAM", &format_kb(f));
            kv(&mut o, "Cached", &format_kb(c));
            kv(&mut o, "Buffers", &format_kb(b));
            kv(&mut o, "Swap Total", &format_kb(st));
            kv(&mut o, "Swap Used", &format_kb(st.saturating_sub(sf)));
            kv(&mut o, "Swappiness", &read_trim("/proc/sys/vm/swappiness"));
            let psi = read_trim("/proc/pressure/memory");
            if !psi.is_empty() {
                kv(&mut o, "Memory PSI", &psi);
            }
        }
        "gpu" => {
            card(&mut o, "GRAPHICS ADAPTERS (PCI)");
            if let Some(lspci) = run_out("lspci", &["-vnn"]) {
                for block in lspci.split("\n\n") {
                    if block.contains("VGA") || block.contains("3D controller") || block.contains("Display") {
                        for line in block.lines().take(6) {
                            kv(&mut o, "GPU", line.trim());
                        }
                    }
                }
            }
            if let Some(glx) = run_out("glxinfo", &["-B"]) {
                card(&mut o, "OPENGL / MESA STACK");
                for l in glx.lines().take(15) {
                    if let Some((k, v)) = l.split_once(':') {
                        kv(&mut o, k.trim(), v.trim());
                    }
                }
            }
            if let Some(nv) = run_out("nvidia-smi", &["--query-gpu=name,driver_version,temperature.gpu,utilization.gpu,memory.used,memory.total", "--format=csv,noheader"]) {
                card(&mut o, "NVIDIA REAL-TIME TELEMETRY");
                kv(&mut o, "nvidia-smi", &nv);
            }
        }
        "storage" => {
            card(&mut o, "BLOCK DEVICES & FILESYSTEMS");
            if let Some(lsblk) = run_out("lsblk", &["-o", "NAME,SIZE,TYPE,FSTYPE,MOUNTPOINT,MODEL"]) {
                for l in lsblk.lines().skip(1) {
                    kv(&mut o, "Device", l.trim());
                }
            }
            card(&mut o, "MOUNTED PARTITIONS USAGE");
            if let Some(df) = run_out("df", &["-hT", "-x", "tmpfs", "-x", "devtmpfs"]) {
                for l in df.lines().skip(1) {
                    kv(&mut o, "Mount", l.trim());
                }
            }
        }
        "sensors" => {
            card(&mut o, "HARDWARE SENSORS (HWMON)");
            if let Ok(rd) = fs::read_dir("/sys/class/hwmon") {
                for e in rd.flatten() {
                    let p = e.path();
                    let chip = read_trim(&p.join("name").to_string_lossy());
                    if let Ok(files) = fs::read_dir(&p) {
                        for f in files.flatten() {
                            let fnm = f.file_name().to_string_lossy().to_string();
                            if fnm.ends_with("_input") {
                                let val_raw = read_trim(&f.path().to_string_lossy());
                                if let Ok(v) = val_raw.parse::<f64>() {
                                    let disp = if fnm.starts_with("temp") {
                                        format!("{:.1} °C", v / 1000.0)
                                    } else if fnm.starts_with("fan") {
                                        format!("{:.0} RPM", v)
                                    } else if fnm.starts_with("in") {
                                        format!("{:.3} V", v / 1000.0)
                                    } else {
                                        val_raw
                                    };
                                    kv(&mut o, &format!("{} / {}", chip, fnm), &disp);
                                }
                            }
                        }
                    }
                }
            }
        }
        "motherboard" => {
            card(&mut o, "MOTHERBOARD & BIOS / UEFI");
            for (lbl, path) in [
                ("Board Vendor", "/sys/class/dmi/id/board_vendor"),
                ("Board Name", "/sys/class/dmi/id/board_name"),
                ("Board Version", "/sys/class/dmi/id/board_version"),
                ("BIOS Vendor", "/sys/class/dmi/id/bios_vendor"),
                ("BIOS Version", "/sys/class/dmi/id/bios_version"),
                ("BIOS Date", "/sys/class/dmi/id/bios_date"),
                ("UEFI Mode", if Path::new("/sys/firmware/efi").exists() { "" } else { "Legacy BIOS" }),
            ] {
                if lbl == "UEFI Mode" {
                    kv(&mut o, lbl, if Path::new("/sys/firmware/efi").exists() { "Enabled (UEFI)" } else { "Legacy BIOS" });
                } else {
                    kv(&mut o, lbl, &read_trim(path));
                }
            }
            kv(&mut o, "TPM Device", if Path::new("/dev/tpm0").exists() || Path::new("/dev/tpmrm0").exists() { "Present" } else { "Not detected" });
        }
        "battery" => {
            card(&mut o, "BATTERY & POWER SUPPLIES");
            let mut found = false;
            if let Ok(rd) = fs::read_dir("/sys/class/power_supply") {
                for e in rd.flatten() {
                    found = true;
                    let p = e.path();
                    let name = e.file_name().to_string_lossy().to_string();
                    let status = read_trim(&p.join("status").to_string_lossy());
                    let cap = read_trim(&p.join("capacity").to_string_lossy());
                    let tech = read_trim(&p.join("technology").to_string_lossy());
                    let cycles = read_trim(&p.join("cycle_count").to_string_lossy());
                    let full = read_trim(&p.join("energy_full").to_string_lossy()).parse::<f64>().ok()
                        .or_else(|| read_trim(&p.join("charge_full").to_string_lossy()).parse::<f64>().ok());
                    let design = read_trim(&p.join("energy_full_design").to_string_lossy()).parse::<f64>().ok()
                        .or_else(|| read_trim(&p.join("charge_full_design").to_string_lossy()).parse::<f64>().ok());
                    if let Ok(pct) = cap.parse::<f64>() {
                        bar(&mut o, &format!("{} ({})", name, status), pct / 100.0, &format!("{}%", cap));
                    } else {
                        kv(&mut o, &name, &read_trim(&p.join("online").to_string_lossy()));
                    }
                    if let (Some(f), Some(d)) = (full, design) {
                        if d > 0.0 {
                            kv(&mut o, &format!("{} Health", name), &format!("{:.1}%", (f / d) * 100.0));
                        }
                    }
                    kv(&mut o, &format!("{} Tech / Cycles", name), &format!("{} / {} cycles", tech, cycles));
                }
            }
            if !found {
                note(&mut o, "OK", "Desktop / AC Only", "No battery detected in /sys/class/power_supply.");
            }
        }
        "display" => {
            card(&mut o, "DISPLAYS & MONITORS");
            if let Some(xr) = run_out("xrandr", &["--current"]) {
                for l in xr.lines().filter(|l| l.contains(" connected") || l.contains('*')) {
                    kv(&mut o, "Display", l.trim());
                }
            } else if let Some(wr) = run_out("wlr-randr", &[]) {
                for l in wr.lines().take(25) {
                    kv(&mut o, "Wayland", l.trim());
                }
            }
        }
        "pci" => {
            card(&mut o, "PCI & PCIe HARDWARE DEVICES");
            if let Some(lspci) = run_out("lspci", &[]) {
                for l in lspci.lines() {
                    if let Some((slot, desc)) = l.split_once(' ') {
                        kv(&mut o, slot, desc);
                    }
                }
            }
        }
        "usb" => {
            card(&mut o, "USB DEVICES TREE");
            if let Some(lsusb) = run_out("lsusb", &[]) {
                for l in lsusb.lines() {
                    if let Some((bus, desc)) = l.split_once(": ") {
                        kv(&mut o, bus, desc);
                    }
                }
            }
        }
        "audio" => {
            card(&mut o, "AUDIO & BLUETOOTH");
            if let Some(ap) = run_out("aplay", &["-l"]) {
                for l in ap.lines().filter(|l| l.starts_with("card ")) {
                    kv(&mut o, "ALSA Card", l);
                }
            }
            if let Some(pa) = run_out("pactl", &["info"]) {
                for l in pa.lines().filter(|l| l.starts_with("Server Name") || l.starts_with("Default Sink") || l.starts_with("Default Source")) {
                    if let Some((k, v)) = l.split_once(':') {
                        kv(&mut o, k.trim(), v.trim());
                    }
                }
            }
            if let Some(bt) = run_out("bluetoothctl", &["devices"]) {
                for l in bt.lines() {
                    kv(&mut o, "Bluetooth", l);
                }
            }
        }
        "network" => {
            card(&mut o, "NETWORK INTERFACES");
            if let Some(ip) = run_out("ip", &["-br", "addr"]) {
                for l in ip.lines() {
                    kv(&mut o, "Interface", l.trim());
                }
            }
            if let Some(route) = run_out("ip", &["route", "show", "default"]) {
                kv(&mut o, "Default Gateway", &route);
            }
            if let Some(iw) = run_out("iw", &["dev"]) {
                for l in iw.lines().filter(|l| l.contains("Interface") || l.contains("ssid") || l.contains("txpower")) {
                    kv(&mut o, "Wi-Fi", l.trim());
                }
            }
            card(&mut o, "ACTIVE SOCKETS SUMMARY");
            if let Some(ss) = run_out("ss", &["-s"]) {
                for l in ss.lines().take(5) {
                    kv(&mut o, "Sockets", l.trim());
                }
            }
        }
        "os_kernel" => {
            let (name, ver, id) = parse_os_release();
            card(&mut o, "OPERATING SYSTEM & KERNEL");
            kv(&mut o, "Distro", &format!("{} {} ({})", name, ver, id));
            kv(&mut o, "Init System", detect_init_system());
            kv(&mut o, "Kernel", &read_trim("/proc/version"));
            kv(&mut o, "Cmdline", &read_trim("/proc/cmdline"));
            kv(&mut o, "Shell", &std::env::var("SHELL").unwrap_or_default());
            kv(&mut o, "Locale", &std::env::var("LANG").unwrap_or_default());
            card(&mut o, "LOADED KERNEL MODULES (TOP 30)");
            for l in read_trim("/proc/modules").lines().take(30) {
                if let Some((m, rest)) = l.split_once(' ') {
                    kv(&mut o, m, rest.split_whitespace().next().unwrap_or(""));
                }
            }
        }
        "services" => {
            card(&mut o, &format!("SERVICES ({})", detect_init_system()));
            let out = run_out("rc-status", &["-a"])
                .or_else(|| run_out("systemctl", &["list-units", "--type=service", "--state=running", "--no-pager", "--no-legend"]))
                .or_else(|| run_out("sv", &["status", "/run/runit/service/*"]));
            if let Some(txt) = out {
                for l in txt.lines().take(40) {
                    kv(&mut o, "Service", l.trim());
                }
            } else {
                kv(&mut o, "Info", "Run service manager CLI to list active daemons.");
            }
        }
        "security" => {
            card(&mut o, "SYSTEM SECURITY & MITIGATIONS");
            kv(&mut o, "ASLR (/proc/sys/kernel/randomize_va_space)", &read_trim("/proc/sys/kernel/randomize_va_space"));
            kv(&mut o, "Kernel Lockdown", &read_trim("/sys/kernel/security/lockdown"));
            kv(&mut o, "AppArmor", if Path::new("/sys/kernel/security/apparmor").exists() { "Active" } else { "Not active" });
            kv(&mut o, "Firewall (ufw/nft)", if has_bin("ufw") { "ufw installed" } else if has_bin("nft") { "nftables installed" } else { "Check iptables" });
            if let Ok(rd) = fs::read_dir("/sys/devices/system/cpu/vulnerabilities") {
                for e in rd.flatten() {
                    let n = e.file_name().to_string_lossy().to_string();
                    kv(&mut o, &format!("CPU {}", n), &read_trim(&e.path().to_string_lossy()));
                }
            }
        }
        "software" => {
            card(&mut o, "DEVELOPMENT TOOLS & RUNTIMES");
            for (name, bin, arg) in [
                ("Git", "git", "--version"),
                ("Rustc", "rustc", "--version"),
                ("Cargo", "cargo", "--version"),
                ("GCC", "gcc", "--version"),
                ("Python", "python3", "--version"),
                ("Node.js", "node", "--version"),
                ("Go", "go", "version"),
                ("Docker", "docker", "--version"),
                ("Podman", "podman", "--version"),
            ] {
                if let Some(v) = run_out(bin, &[arg]) {
                    kv(&mut o, name, v.lines().next().unwrap_or(""));
                }
            }
            card(&mut o, "PACKAGE COUNT");
            if let Some(p) = run_out("pacman", &["-Q"]) {
                kv(&mut o, "Pacman Packages", &p.lines().count().to_string());
            } else if let Some(d) = run_out("dpkg-query", &["-f", ".\n", "-W"]) {
                kv(&mut o, "DPKG Packages", &d.lines().count().to_string());
            }
            if let Some(f) = run_out("flatpak", &["list", "--app"]) {
                kv(&mut o, "Flatpak Apps", &f.lines().count().to_string());
            }
        }
        "logs" => {
            card(&mut o, "RECENT KERNEL / SYSTEM EVENTS");
            if let Some(dm) = run_out("dmesg", &["--level=err,warn", "-T"]) {
                for l in dm.lines().rev().take(30) {
                    kv(&mut o, "dmesg", l);
                }
            } else {
                kv(&mut o, "Note", "dmesg requires elevated permissions on this kernel (dmesg_restrict=1).");
            }
        }
        "benchmark" => {
            card(&mut o, "REAL HARDWARE BENCHMARK");
            let temp_before = max_cpu_temp_c();

            // 1. CPU Single-Core Integer/Hash Compute
            let t0 = Instant::now();
            let mut acc: u64 = 0x1234_5678_9abc_def0;
            for i in 1u64..=25_000_000 {
                acc = acc.wrapping_mul(6364136223846793005).wrapping_add(i);
            }
            let cpu_ms = t0.elapsed().as_millis().max(1);
            let cpu_score = (250_000 / cpu_ms as u64).max(1);
            kv(&mut o, "CPU Single-Core Score", &format!("{} pts ({} ms, chk={})", cpu_score, cpu_ms, acc & 0xff));

            // 2. RAM Sequential Write/Read (32 MB buffer)
            let size = 32 * 1024 * 1024usize;
            let t_w = Instant::now();
            let mut buf = vec![0xA5u8; size];
            for (i, b) in buf.iter_mut().enumerate().step_by(64) {
                *b = (i & 0xFF) as u8;
            }
            let w_sec = t_w.elapsed().as_secs_f64().max(0.0001);
            let t_r = Instant::now();
            let sum: u64 = buf.iter().step_by(64).map(|&b| b as u64).sum();
            let r_sec = t_r.elapsed().as_secs_f64().max(0.0001);
            kv(&mut o, "RAM Write Bandwidth", &format!("{:.1} MB/s", (size as f64 / 1_048_576.0) / w_sec));
            kv(&mut o, "RAM Read Bandwidth", &format!("{:.1} MB/s (sum={})", (size as f64 / 1_048_576.0) / r_sec, sum & 0xff));

            // 3. Disk Sequential Write/Read (16 MB temp file)
            let tmp = std::env::temp_dir().join("lele_bench.tmp");
            let d_size = 16 * 1024 * 1024usize;
            let data = vec![0x5Au8; d_size];
            let td_w = Instant::now();
            let _ = fs::write(&tmp, &data);
            let dw_sec = td_w.elapsed().as_secs_f64().max(0.0001);
            let td_r = Instant::now();
            let _ = fs::read(&tmp);
            let dr_sec = td_r.elapsed().as_secs_f64().max(0.0001);
            let _ = fs::remove_file(&tmp);
            kv(&mut o, "Disk Write (16 MB)", &format!("{:.1} MB/s", (d_size as f64 / 1_048_576.0) / dw_sec));
            kv(&mut o, "Disk Read (16 MB)", &format!("{:.1} MB/s", (d_size as f64 / 1_048_576.0) / dr_sec));

            if let (Some(tb), Some(ta)) = (temp_before, max_cpu_temp_c()) {
                kv(&mut o, "CPU Temp Before -> After", &format!("{:.1}°C -> {:.1}°C", tb, ta));
            }
            let _ = format_bytes(0);
        }
        _ => {}
    }
    o
}

pub fn export_full_report(fmt: &str) -> String {
    let sections = ["overview", "cpu", "memory", "gpu", "storage", "sensors", "motherboard", "battery", "network", "os_kernel", "security", "software"];
    let mut raw = String::new();
    for s in sections {
        raw.push_str(&collect_section(s));
        raw.push('\n');
    }
    match fmt {
        "Markdown" => {
            let mut md = String::from("# Lele RAM — Linux System Intelligence Report\n\n");
            for l in raw.lines() {
                if let Some(t) = l.strip_prefix("@@CARD\t") {
                    md.push_str(&format!("\n## {}\n\n", t));
                } else if let Some(rest) = l.strip_prefix("@@BAR\t") {
                    let c: Vec<&str> = rest.split('\t').collect();
                    if c.len() >= 3 {
                        md.push_str(&format!("- **{}**: {}\n", c[0], c[2]));
                    }
                } else if let Some(rest) = l.strip_prefix("@@NOTE\t") {
                    let c: Vec<&str> = rest.split('\t').collect();
                    if c.len() >= 3 {
                        md.push_str(&format!("- `[{}]` **{}**: {}\n", c[0], c[1], c[2]));
                    }
                } else if let Some((k, v)) = l.split_once('\t') {
                    md.push_str(&format!("- **{}**: `{}`\n", k, v));
                }
            }
            md
        }
        _ => raw,
    }
}

fn dir_size_bytes(path: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(meta) = fs::symlink_metadata(path) else { return 0; };
    if meta.file_type().is_symlink() { return 0; }
    if meta.is_file() { return meta.len(); }
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue; };
        for entry in rd.flatten() {
            let p = entry.path();
            if fs::symlink_metadata(&p).map(|m| m.file_type().is_symlink()).unwrap_or(true) {
                continue;
            }
            if let Ok(m) = entry.metadata() {
                if m.is_file() { total = total.saturating_add(m.len()); }
                else if m.is_dir() { stack.push(p); }
            }
        }
    }
    total
}

pub fn scan_orphans_tsv() -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
    let mut set = HashSet::new();
    if let Ok(pv) = std::env::var("PATH") {
        for dir in pv.split(':') {
            if let Ok(rd) = fs::read_dir(dir) {
                for e in rd.flatten() {
                    set.insert(e.file_name().to_string_lossy().to_lowercase());
                }
            }
        }
    }
    for d in [PathBuf::from("/usr/share/applications"), PathBuf::from("/usr/local/share/applications"), home.join(".local/share/applications")] {
        if let Ok(rd) = fs::read_dir(d) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if let Some(stem) = n.strip_suffix(".desktop") {
                    set.insert(stem.to_string());
                    if let Some(last) = stem.split('.').next_back() { set.insert(last.to_string()); }
                }
            }
        }
    }
    for (cmd, args) in [("pacman", &["-Qq"][..]), ("dpkg-query", &["-W", "-f=${Package}\n"][..]), ("flatpak", &["list", "--app", "--columns=application"][..])] {
        if let Some(out) = run_out(cmd, args) {
            for l in out.lines().map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()) {
                set.insert(l.clone());
                if let Some(last) = l.split('.').next_back() { set.insert(last.to_string()); }
            }
        }
    }
    let wl: HashSet<&str> = [
        "gtk-2.0", "gtk-3.0", "gtk-4.0", "dconf", "glib-2.0", "pulse", "pipewire",
        "wireplumber", "fontconfig", "ibus", "fcitx", "fcitx5", "systemd", "autostart",
        "applications", "icons", "themes", "mime", "trash", "containers", "lele-ram",
        "ssh", "gnupg", "pki", "keyrings", "dbus-1", "wayland", "xorg", "xfce4", "kde",
        "plasma", "hypr", "sway", "waybar", "rofi", "fish", "zsh", "bash", "git",
        "cargo", "rustup", "npm", "go", "flutter", "android", "java", "menus", "mimeapps.list",
        "user-dirs.dirs", "user-dirs.locale", "gvfs-metadata", "recently-used.xbel",
        "mesa_shader_cache", "mesa_shader_cache_db", "thumbnails", "flatpak", "snapd",
        "polkit-1", "xdg-desktop-portal", "session", "sessions", "environment.d",
        "procps", "htop", "nvim", "vim", "nano", "pip", "uv", "yarn", "pnpm",
    ].into_iter().collect();

    let mut items: Vec<(String, PathBuf, u64)> = Vec::new();
    for root in [home.join(".config"), home.join(".local/share"), home.join(".cache")] {
        let Ok(rd) = fs::read_dir(&root) else { continue; };
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_dir() { continue; }
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_lowercase();
            if lower.starts_with('.') || wl.contains(lower.as_str()) { continue; }
            let norm = lower.replace(['-', '_'], "");
            let ok = set.contains(&lower) || set.iter().any(|pkg| {
                let pn = pkg.replace(['-', '_'], "");
                pn == norm || (norm.len() >= 4 && (pn.contains(&norm) || norm.contains(&pn)))
            });
            if !ok {
                let sz = dir_size_bytes(&p);
                if sz > 0 { items.push((name, p, sz)); }
            }
        }
    }
    items.sort_by(|a, b| b.2.cmp(&a.2));
    let mut out = String::new();
    for (n, p, sz) in items {
        out.push_str(&format!("{}\t{}\t{}\n", n, p.display(), sz));
    }
    out
}

pub fn scan_artifacts_tsv(root: &Path, max_depth: usize) -> String {
    let names = ["node_modules", "target", ".venv", "__pycache__", ".dart_tool", ".next", ".nuxt", ".gradle"];
    let mut results: Vec<(&str, PathBuf, u64)> = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > max_depth { continue; }
        let Ok(rd) = fs::read_dir(&dir) else { continue; };
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_dir() || fs::symlink_metadata(&p).map(|m| m.file_type().is_symlink()).unwrap_or(true) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(&k) = names.iter().find(|&&k| k == name) {
                let sz = dir_size_bytes(&p);
                if sz > 102_400 { results.push((k, p, sz)); }
                continue;
            }
            if name.starts_with('.') || name == "Trash" { continue; }
            stack.push((p, depth + 1));
        }
    }
    results.sort_by(|a, b| b.2.cmp(&a.2));
    let mut out = String::new();
    for (k, p, sz) in results {
        out.push_str(&format!("{}\t{}\t{}\n", k, p.display(), sz));
    }
    out
}

pub fn analyze_dir_tsv(dir: &Path) -> String {
    let mut entries: Vec<(String, PathBuf, bool, u64)> = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else { return String::new(); };
    for entry in rd.flatten() {
        let p = entry.path();
        if fs::symlink_metadata(&p).map(|m| m.file_type().is_symlink()).unwrap_or(true) {
            continue;
        }
        let is_dir = p.is_dir();
        let sz = if is_dir { dir_size_bytes(&p) } else { entry.metadata().map(|m| m.len()).unwrap_or(0) };
        entries.push((entry.file_name().to_string_lossy().to_string(), p, is_dir, sz));
    }
    entries.sort_by(|a, b| b.3.cmp(&a.3));
    let mut out = String::new();
    for (n, p, d, sz) in entries.into_iter().take(50) {
        out.push_str(&format!("{}\t{}\t{}\t{}\n", n, p.display(), if d { 1 } else { 0 }, sz));
    }
    out
}

pub fn scan_clean_targets_tsv() -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
    let cache = home.join(".cache");
    let mut targets: Vec<(&str, String, PathBuf, u64, bool, &str)> = Vec::new();
    let mut push = |cat: &'static str, lbl: String, p: PathBuf, def: bool, note: &'static str| {
        if p.exists() {
            let sz = dir_size_bytes(&p);
            if sz > 0 { targets.push((cat, lbl, p, sz, def, note)); }
        }
    };
    push("System & User", "Thumbnails Cache".into(), cache.join("thumbnails"), true, "Safe to delete");
    push("System & User", "Trash Files".into(), home.join(".local/share/Trash/files"), true, "Permanently empties Trash");
    push("System & User", "Mesa / GPU Shader Cache".into(), cache.join("mesa_shader_cache"), true, "Rebuilt on next launch");
    push("System & User", "Mesa Shader Cache (db)".into(), cache.join("mesa_shader_cache_db"), true, "Rebuilt on next launch");
    push("System & User", "NVIDIA GL Cache".into(), cache.join("nvidia/GLCache"), true, "Safe shader cache");
    push("System & User", "Recently Used Files".into(), home.join(".local/share/recently-used.xbel"), false, "Clears GTK recent history");

    for (bn, p) in [("Google Chrome", cache.join("google-chrome")), ("Chromium", cache.join("chromium")), ("Brave", cache.join("BraveSoftware")), ("Edge", cache.join("microsoft-edge")), ("Vivaldi", cache.join("vivaldi"))] {
        push("Browser Cache (Safe)", format!("{} Cache (~/.cache)", bn), p, true, "Cache only — passwords & logins untouched");
    }
    for (bn, root) in [("Google Chrome", home.join(".config/google-chrome")), ("Chromium", home.join(".config/chromium")), ("Brave", home.join(".config/BraveSoftware/Brave-Browser")), ("Edge", home.join(".config/microsoft-edge"))] {
        if let Ok(rd) = fs::read_dir(&root) {
            for e in rd.flatten() {
                let prof = e.path();
                if !prof.is_dir() { continue; }
                let pn = e.file_name().to_string_lossy().to_string();
                if pn == "Default" || pn.starts_with("Profile ") {
                    for sub in ["Cache", "Code Cache", "GPUCache", "ShaderCache", "GrShaderCache"] {
                        push("Browser Cache (Safe)", format!("{} ({}) {}", bn, pn, sub), prof.join(sub), true, "Cache only — passwords & logins untouched");
                    }
                }
            }
        }
    }
    push("Browser Cache (Safe)", "Firefox Cache (~/.cache)".into(), cache.join("mozilla/firefox"), true, "Cache only — passwords & logins untouched");

    for (lbl, p, def, note) in [
        ("yay AUR Cache", cache.join("yay"), false, "AUR build cache"),
        ("paru AUR Cache", cache.join("paru"), false, "AUR build cache"),
        ("pip Cache", cache.join("pip"), true, "Python pip cache"),
        ("uv Cache", cache.join("uv"), true, "Python uv cache"),
        ("npm Cache", home.join(".npm/_cacache"), true, "Node npm cache"),
        ("yarn Cache", cache.join("yarn"), true, "Yarn cache"),
        ("pnpm Store", home.join(".local/share/pnpm/store"), false, "pnpm store"),
        ("Cargo Registry Cache", home.join(".cargo/registry/cache"), false, "Rust .crate cache"),
        ("Go Build Cache", cache.join("go-build"), true, "Go build cache"),
        ("Gradle Caches", home.join(".gradle/caches"), false, "Gradle cache"),
        ("Maven Repository", home.join(".m2/repository"), false, "Maven JARs"),
        ("Flutter/Pub Cache", home.join(".pub-cache"), false, "Dart/Flutter cache"),
    ] {
        push("Package & Dev Cache", lbl.into(), p, def, note);
    }
    targets.sort_by(|a, b| b.3.cmp(&a.3));
    let mut out = String::new();
    for (cat, lbl, p, sz, def, note) in targets {
        out.push_str(&format!("{}\t{}\t{}\t{}\t{}\t{}\n", cat, lbl, p.display(), sz, if def { 1 } else { 0 }, note));
    }
    out
}

fn run_bin(bin: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(bin).args(args).stdin(Stdio::null()).output().ok()?;
    if out.status.success() { Some(String::from_utf8_lossy(&out.stdout).to_string()) } else { None }
}

fn label_val(labels: &str, key: &str) -> String {
    let cl = labels.strip_prefix("map[").and_then(|s| s.strip_suffix(']')).unwrap_or(labels);
    let eq = format!("{}=", key);
    let co = format!("{}:", key);
    for t in cl.split([',', ' ']).map(|x| x.trim()) {
        if let Some(v) = t.strip_prefix(&eq).or_else(|| t.strip_prefix(&co)) {
            return v.to_string();
        }
    }
    String::new()
}

pub fn containers_tsv(bin: &str) -> String {
    let mut out = String::new();
    let Some(ps) = run_bin(bin, &["ps", "-a", "--no-trunc=false", "--format", "{{.ID}}\t{{.Image}}\t{{.Names}}\t{{.State}}\t{{.Status}}\t{{.Ports}}\t{{.Labels}}"]) else {
        return format!("@@ERR\tFailed to run {} ps\n", bin);
    };
    let mut stats_map: Vec<(String, String, String)> = Vec::new();
    if ps.lines().any(|l| l.split('\t').nth(3).map(|s| s.trim().eq_ignore_ascii_case("running")).unwrap_or(false)) {
        if let Some(st) = run_bin(bin, &["stats", "--no-stream", "--format", "{{.ID}}\t{{.CPUPerc}}\t{{.MemUsage}}"]) {
            for l in st.lines() {
                let c: Vec<&str> = l.splitn(3, '\t').collect();
                if c.len() == 3 {
                    stats_map.push((c[0].trim().into(), c[1].trim().into(), c[2].trim().into()));
                }
            }
        }
    }
    for l in ps.lines().filter(|l| !l.trim().is_empty()) {
        let c: Vec<&str> = l.splitn(7, '\t').collect();
        if c.len() < 5 { continue; }
        let id = c[0].trim();
        let labels = c.get(6).copied().unwrap_or("");
        let proj = label_val(labels, "com.docker.compose.project");
        let dir = label_val(labels, "com.docker.compose.project.working_dir");
        let (cpu, mem) = stats_map.iter().find(|s| id.starts_with(&s.0) || s.0.starts_with(id)).map(|s| (s.1.as_str(), s.2.as_str())).unwrap_or(("", ""));
        out.push_str(&format!("@@C\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", id, c[1].trim(), c[2].trim(), c[3].trim(), c[4].trim(), c.get(5).copied().unwrap_or("").trim(), proj, dir, cpu, mem));
    }
    if let Some(imgs) = run_bin(bin, &["images", "--format", "{{.Repository}}\t{{.Tag}}\t{{.ID}}\t{{.Size}}\t{{.CreatedSince}}"]) {
        for l in imgs.lines().filter(|l| !l.trim().is_empty()) {
            out.push_str(&format!("@@I\t{}\n", l));
        }
    }
    if let Some(nets) = run_bin(bin, &["network", "ls", "--format", "{{.ID}}\t{{.Name}}\t{{.Driver}}\t{{.Scope}}"]) {
        for l in nets.lines().filter(|l| !l.trim().is_empty()) {
            out.push_str(&format!("@@N\t{}\n", l));
        }
    }
    if let Some(vols) = run_bin(bin, &["volume", "ls", "--format", "{{.Name}}\t{{.Driver}}\t{{.Mountpoint}}"]) {
        for l in vols.lines().filter(|l| !l.trim().is_empty()) {
            out.push_str(&format!("@@V\t{}\n", l));
        }
    }
    if let Some(df) = run_bin(bin, &["system", "df"]) {
        for l in df.lines() {
            out.push_str(&format!("@@DF\t{}\n", l));
        }
    }
    out
}

pub fn scan_orm_project_txt(dir: &Path) -> String {
    let checks: &[(&str, &str)] = &[
        ("prisma/schema.prisma", "Prisma (JS/TS/Python)"),
        ("drizzle.config.ts", "Drizzle ORM (TS)"),
        ("drizzle.config.js", "Drizzle ORM (JS)"),
        ("ormconfig.json", "TypeORM"),
        ("package.json", "Node.js"),
        ("composer.json", "PHP (Laravel Eloquent / Doctrine)"),
        ("manage.py", "Django ORM (Python)"),
        ("pyproject.toml", "Python (SQLAlchemy / Tortoise)"),
        ("Cargo.toml", "Rust (SQLx / Diesel / SeaORM)"),
        ("diesel.toml", "Rust Diesel"),
        ("go.mod", "Go (GORM / Ent / sqlc)"),
        ("sqlc.yaml", "Go sqlc"),
        ("pom.xml", "Java (Hibernate / JPA / jOOQ)"),
    ];
    let mut r = String::from("ORM Scan:\n\n");
    let mut found = false;
    for (rel, lbl) in checks {
        let p = dir.join(rel);
        if p.exists() {
            found = true;
            r.push_str(&format!("  [OK] {} -> {}\n", lbl, rel));
            if *rel == "prisma/schema.prisma" {
                if let Ok(txt) = fs::read_to_string(&p) {
                    for l in txt.lines().filter(|l| l.trim_start().starts_with("model ")) {
                        r.push_str(&format!("    • {}\n", l.trim()));
                    }
                }
            }
        }
    }
    if !found { r.push_str("  No standard ORM config files found.\n"); }
    r
}
