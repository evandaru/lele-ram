mod engine;
mod ipc_server;
mod monitor;
mod processes;
mod reclaim;
mod sys;
mod sysinfo_engine;

use crate::engine::MemoryEngine;
use crate::ipc_server::IpcServer;
use lele_common::{format_bytes, format_kb, Config};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "lele-ramd — Intelligent Adaptive Memory Manager Daemon\n\
             Usage:\n\
               lele-ramd [--daemon]   Run background monitoring daemon\n\
               lele-ramd --status     Print current memory & capability diagnostics\n\
               lele-ramd --clean      Run a single memory optimization pass\n\
               lele-ramd --check      Check kernel capabilities and exit"
        );
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--sysinfo") {
        let sec = args.get(pos + 1).map(|s| s.as_str()).unwrap_or("overview");
        print!("{}", sysinfo_engine::collect_section(sec));
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--sysinfo-export") {
        let fmt = args.get(pos + 1).map(|s| s.as_str()).unwrap_or("Markdown");
        print!("{}", sysinfo_engine::export_full_report(fmt));
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--orm-scan") {
        let dir = args.get(pos + 1).map(|s| s.as_str()).unwrap_or(".");
        print!("{}", sysinfo_engine::scan_orm_project_txt(std::path::Path::new(dir)));
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--containers") {
        let bin = args.get(pos + 1).map(|s| s.as_str()).unwrap_or("podman");
        print!("{}", sysinfo_engine::containers_tsv(bin));
        return;
    }
    if args.iter().any(|a| a == "--clean-scan") {
        print!("{}", sysinfo_engine::scan_clean_targets_tsv());
        return;
    }
    if args.iter().any(|a| a == "--orphans") {
        print!("{}", sysinfo_engine::scan_orphans_tsv());
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--artifacts") {
        let dir = args.get(pos + 1).map(|s| s.as_str()).unwrap_or(".");
        print!("{}", sysinfo_engine::scan_artifacts_tsv(std::path::Path::new(dir), 5));
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--analyze") {
        let dir = args.get(pos + 1).map(|s| s.as_str()).unwrap_or(".");
        print!("{}", sysinfo_engine::analyze_dir_tsv(std::path::Path::new(dir)));
        return;
    }

    let cfg = Config::load_from_file(&Config::default_config_path());

    if args.iter().any(|a| a == "--check") {
        let caps = monitor::detect_capabilities();
        println!("Kernel Capabilities:");
        println!("  PSI (/proc/pressure/memory): {}", caps.psi_available);
        println!("  ZRAM module available:       {}", caps.zram_module_available);
        println!("  ZRAM device present:         {}", caps.zram_device_present);
        println!("  cgroup v2:                   {}", caps.cgroup_v2);
        println!("  memory.reclaim supported:    {}", caps.memory_reclaim_supported);
        println!("  vm.swappiness writable:      {}", caps.swappiness_writable);
        println!("  lele-ram-helper installed:   {}", caps.helper_available);
        return;
    }

    let mut engine = MemoryEngine::new(cfg);

    if args.iter().any(|a| a == "--status") {
        let s = &engine.snapshot;
        println!(
            "RAM: {} / {} ({:.1}% used, {} available)",
            format_kb(s.mem.used_kb()),
            format_kb(s.mem.total_kb),
            s.mem.used_percent(),
            format_kb(s.mem.available_kb)
        );
        println!("Pressure: {}", s.pressure.as_str());
        if s.psi.available {
            println!(
                "PSI: some avg10={:.2}% full avg10={:.2}%",
                s.psi.some_avg10, s.psi.full_avg10
            );
        }
        if s.zram.present {
            println!(
                "ZRAM ({}): orig={} compr={} ratio={:.2}x",
                s.zram.algorithm,
                format_bytes(s.zram.orig_data_size),
                format_bytes(s.zram.compr_data_size),
                s.zram.compression_ratio()
            );
        } else {
            println!("ZRAM: not active");
        }
        println!("Tracked processes: {}", engine.processes.len());
        return;
    }

    if args.iter().any(|a| a == "--clean") {
        let res = engine.run_optimization();
        println!("{}", res.summary);
        return;
    }

    run_daemon(engine);
}

fn run_daemon(mut engine: MemoryEngine) {
    let sock_path = Config::default_socket_path();
    let server = match IpcServer::bind(&sock_path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("lele-ramd: failed to bind socket {:?}: {}", sock_path, e);
            std::process::exit(1);
        }
    };

    let mut last_tick = Instant::now();

    loop {
        if server.poll_connections(&mut engine) {
            break;
        }

        let interval = Duration::from_millis(engine.config.monitoring_interval_ms);
        if last_tick.elapsed() >= interval {
            engine.tick();
            last_tick = Instant::now();
        }

        std::thread::sleep(Duration::from_millis(120));
    }
}
