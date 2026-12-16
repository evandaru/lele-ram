use lele_common::ipc::{
    deserialize_config, deserialize_history, deserialize_opt_result, deserialize_processes,
    escape_field, StatusPayload,
};
use lele_common::{Config, HistoryEntry, OptimizationResult, ProcessInfo, ProcessPriority};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

fn send_cmd(cmd: &str) -> Result<String, String> {
    let sock = Config::default_socket_path();
    let mut stream = UnixStream::connect(&sock)
        .map_err(|e| format!("Daemon not reachable ({:?}): {}", sock, e))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    stream
        .write_all(format!("{}\n", cmd).as_bytes())
        .map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())?;

    let mut reader = BufReader::new(stream);
    let mut resp = String::new();
    reader.read_line(&mut resp).map_err(|e| e.to_string())?;
    if resp.starts_with("ERR\t") {
        return Err(resp.trim_start_matches("ERR\t").trim().to_string());
    }
    Ok(resp)
}

pub fn fetch_status() -> Result<StatusPayload, String> {
    let resp = send_cmd("GET_STATUS")?;
    StatusPayload::deserialize(&resp).ok_or_else(|| "Invalid status response".to_string())
}

pub fn fetch_processes() -> Result<Vec<ProcessInfo>, String> {
    let resp = send_cmd("GET_PROCESSES")?;
    deserialize_processes(&resp).ok_or_else(|| "Invalid processes response".to_string())
}

pub fn fetch_history() -> Result<Vec<HistoryEntry>, String> {
    let resp = send_cmd("GET_HISTORY")?;
    deserialize_history(&resp).ok_or_else(|| "Invalid history response".to_string())
}

pub fn fetch_config() -> Result<Config, String> {
    let resp = send_cmd("GET_CONFIG")?;
    deserialize_config(&resp).ok_or_else(|| "Invalid config response".to_string())
}

pub fn save_config(cfg: &Config) -> Result<(), String> {
    let cmd = format!("SET_CONFIG\t{}", escape_field(&cfg.to_toml_string()));
    send_cmd(&cmd).map(|_| ())
}

pub fn trigger_clean_now() -> Result<OptimizationResult, String> {
    let resp = send_cmd("CLEAN_NOW")?;
    deserialize_opt_result(&resp).ok_or_else(|| "Invalid clean response".to_string())
}

pub fn set_auto_opt(enable: bool) -> Result<(), String> {
    send_cmd(if enable {
        "SET_AUTO_OPT\ton"
    } else {
        "SET_AUTO_OPT\toff"
    })
    .map(|_| ())
}

pub fn set_process_priority(name: &str, prio: ProcessPriority) -> Result<(), String> {
    let cmd = format!(
        "SET_PROCESS_PRIORITY\t{}\t{}",
        escape_field(name),
        prio.as_str()
    );
    send_cmd(&cmd).map(|_| ())
}

pub fn protect_app(name: &str, protect: bool) -> Result<(), String> {
    let cmd = format!(
        "PROTECT_APP\t{}\t{}",
        escape_field(name),
        if protect { "on" } else { "off" }
    );
    send_cmd(&cmd).map(|_| ())
}

pub fn setup_zram(size_mb: u64, algo: &str, force: bool) -> Result<String, String> {
    let cmd = format!("SETUP_ZRAM\t{}\t{}\t{}", size_mb, algo, force);
    send_cmd(&cmd)
}

pub fn emergency_disable() -> Result<(), String> {
    send_cmd("EMERGENCY_DISABLE").map(|_| ())
}

pub fn shutdown_daemon() -> Result<(), String> {
    send_cmd("SHUTDOWN").map(|_| ())
}
