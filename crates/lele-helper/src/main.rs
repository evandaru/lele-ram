use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::process::Command;

const PROTECTED_CGROUPS: &[&str] = &[
    "openrc.elogind",
    "openrc.dbus",
    "openrc.lightdm",
    "openrc.NetworkManager",
    "openrc.connmand",
    "openrc.udev",
    "init.scope",
    "system.slice",
];

fn log_priv(msg: &str) {
    let line = format!("[lele-ram-helper] {}\n", msg);
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open("/var/log/lele-ram-helper.log")
    {
        let _ = f.write_all(line.as_bytes());
    }
    eprint!("{}", line);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("Usage: lele-ram-helper <reclaim-cgroup|setup-zram|set-swappiness> ...");
        std::process::exit(2);
    }

    let res = match args[1].as_str() {
        "reclaim-cgroup" => {
            if args.len() != 4 {
                Err("Usage: lele-ram-helper reclaim-cgroup <rel_path> <bytes>".to_string())
            } else {
                cmd_reclaim_cgroup(&args[2], &args[3])
            }
        }
        "setup-zram" => {
            if args.len() < 4 || args.len() > 5 {
                Err("Usage: lele-ram-helper setup-zram <bytes> <algo> [--force]".to_string())
            } else {
                let force = args.get(4).map(|s| s == "--force").unwrap_or(false);
                cmd_setup_zram(&args[2], &args[3], force)
            }
        }
        "set-swappiness" => {
            if args.len() != 3 {
                Err("Usage: lele-ram-helper set-swappiness <1..100>".to_string())
            } else {
                cmd_set_swappiness(&args[2])
            }
        }
        _ => Err("Unknown subcommand".to_string()),
    };

    if let Err(e) = res {
        eprintln!("Error: {}", e);
        std::process::exit(1);
    }
}

fn cmd_reclaim_cgroup(rel_path: &str, bytes_str: &str) -> Result<(), String> {
    let rel = rel_path.trim_start_matches('/');
    if rel.is_empty() || rel.contains("..") || rel.contains('\0') {
        return Err("Invalid cgroup path".to_string());
    }
    if PROTECTED_CGROUPS.iter().any(|p| rel.starts_with(p)) {
        return Err("Refusing to reclaim protected system cgroup".to_string());
    }
    let bytes: u64 = bytes_str
        .parse()
        .map_err(|_| "Invalid byte count".to_string())?;
    if bytes == 0 || bytes > 4 * 1024 * 1024 * 1024 {
        return Err("Byte count out of safe range".to_string());
    }

    let path = Path::new("/sys/fs/cgroup").join(rel).join("memory.reclaim");
    if !path.exists() {
        return Err("Target cgroup memory.reclaim does not exist".to_string());
    }
    fs::write(&path, format!("{}\n", bytes))
        .map_err(|e| format!("Failed to write memory.reclaim: {}", e))?;
    log_priv(&format!("reclaim-cgroup {} ({} bytes)", rel, bytes));
    Ok(())
}

fn cmd_set_swappiness(val_str: &str) -> Result<(), String> {
    let val: u8 = val_str
        .parse()
        .map_err(|_| "Invalid swappiness value".to_string())?;
    if val < 1 || val > 100 {
        return Err("Swappiness must be between 1 and 100".to_string());
    }
    fs::write("/proc/sys/vm/swappiness", format!("{}\n", val))
        .map_err(|e| format!("Failed to write vm.swappiness: {}", e))?;
    log_priv(&format!("set-swappiness {}", val));
    Ok(())
}

fn cmd_setup_zram(bytes_str: &str, algo: &str, force: bool) -> Result<(), String> {
    let bytes: u64 = bytes_str
        .parse()
        .map_err(|_| "Invalid ZRAM size".to_string())?;
    if bytes < 64 * 1024 * 1024 || bytes > 64 * 1024 * 1024 * 1024 {
        return Err("ZRAM size must be between 64 MB and 64 GB".to_string());
    }
    if !matches!(algo, "lz4" | "zstd" | "lzo" | "lzo-rle") {
        return Err("Unsupported compression algorithm".to_string());
    }

    let zram_base = Path::new("/sys/block/zram0");
    if !zram_base.exists() {
        let _ = Command::new("modprobe").arg("zram").status();
    }
    if !zram_base.exists() {
        return Err("ZRAM device /sys/block/zram0 not available".to_string());
    }

    let current_size: u64 = fs::read_to_string(zram_base.join("disksize"))
        .unwrap_or_default()
        .trim()
        .parse()
        .unwrap_or(0);

    if current_size > 0 && !force {
        return Err(
            "Existing ZRAM device is active; explicit confirmation (--force) required".to_string(),
        );
    }

    if current_size > 0 {
        let _ = Command::new("swapoff").arg("/dev/zram0").status();
        fs::write(zram_base.join("reset"), "1\n")
            .map_err(|e| format!("Failed to reset zram0: {}", e))?;
    }

    let _ = fs::write(zram_base.join("comp_algorithm"), format!("{}\n", algo));
    fs::write(zram_base.join("disksize"), format!("{}\n", bytes))
        .map_err(|e| format!("Failed to set zram0 disksize: {}", e))?;

    let mkswap = Command::new("mkswap")
        .arg("/dev/zram0")
        .status()
        .map_err(|e| format!("mkswap failed: {}", e))?;
    if !mkswap.success() {
        return Err("mkswap /dev/zram0 failed".to_string());
    }

    let swapon = Command::new("swapon")
        .args(["-p", "100", "/dev/zram0"])
        .status()
        .map_err(|e| format!("swapon failed: {}", e))?;
    if !swapon.success() {
        return Err("swapon /dev/zram0 failed".to_string());
    }

    log_priv(&format!(
        "setup-zram /dev/zram0 size={}MB algo={}",
        bytes / (1024 * 1024),
        algo
    ));
    Ok(())
}
