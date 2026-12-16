use crate::engine::MemoryEngine;
use crate::sys::set_socket_permissions;
use lele_common::ipc::{
    serialize_config, serialize_history, serialize_opt_result, serialize_processes, unescape_field,
    StatusPayload,
};
use lele_common::{Config, ProcessPriority};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

pub struct IpcServer {
    listener: UnixListener,
    sock_path: String,
}

impl IpcServer {
    pub fn bind(path: &Path) -> std::io::Result<Self> {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if path.exists() {
            let _ = fs::remove_file(path);
        }
        let listener = UnixListener::bind(path)?;
        listener.set_nonblocking(true)?;
        let sock_str = path.to_string_lossy().into_owned();
        set_socket_permissions(&sock_str, 0o660);
        Ok(Self {
            listener,
            sock_path: sock_str,
        })
    }

    pub fn poll_connections(&self, engine: &mut MemoryEngine) -> bool {
        let mut shutdown = false;
        while let Ok((stream, _)) = self.listener.accept() {
            if handle_client(stream, engine).unwrap_or(false) {
                shutdown = true;
            }
        }
        shutdown
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.sock_path);
    }
}

fn handle_client(mut stream: UnixStream, engine: &mut MemoryEngine) -> std::io::Result<bool> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(false);
    }
    let cmd = line.trim_end_matches(&['\r', '\n'][..]);
    let shutdown = cmd == "SHUTDOWN";
    let resp = dispatch(cmd, engine);
    stream.write_all(resp.as_bytes())?;
    stream.flush()?;
    Ok(shutdown)
}

fn dispatch(cmd: &str, engine: &mut MemoryEngine) -> String {
    if cmd == "PING" {
        return "OK\tPONG\n".to_string();
    }
    if cmd == "SHUTDOWN" {
        engine.log_event("Shutdown requested via IPC");
        return "OK\n".to_string();
    }
    if cmd == "GET_STATUS" {
        let payload = StatusPayload {
            snapshot: engine.snapshot.clone(),
            engine: engine.status.clone(),
            caps: engine.caps.clone(),
        };
        return payload.serialize();
    }
    if cmd == "GET_PROCESSES" {
        return serialize_processes(&engine.processes);
    }
    if cmd == "GET_HISTORY" {
        let slice: Vec<_> = engine.history.iter().cloned().collect();
        return serialize_history(&slice);
    }
    if cmd == "GET_CONFIG" {
        return serialize_config(&engine.config);
    }
    if let Some(body) = cmd.strip_prefix("SET_CONFIG\t") {
        let toml = unescape_field(body);
        let cfg = Config::from_toml_str(&toml);
        engine.apply_config(cfg);
        return "OK\n".to_string();
    }
    if cmd == "CLEAN_NOW" {
        let res = engine.run_optimization();
        return serialize_opt_result(&res);
    }
    if let Some(val) = cmd.strip_prefix("SET_AUTO_OPT\t") {
        let enable = val == "on" || val == "true";
        engine.config.auto_optimize = enable;
        if enable {
            engine.status.emergency_disabled = false;
        }
        engine.status.auto_enabled = enable;
        let _ = engine.config.save_to_file(&Config::default_config_path());
        engine.log_event(format!(
            "Automatic optimization {}",
            if enable { "enabled" } else { "disabled" }
        ));
        return "OK\n".to_string();
    }
    if let Some(rest) = cmd.strip_prefix("SET_PROCESS_PRIORITY\t") {
        if let Some((name, prio_s)) = rest.split_once('\t') {
            if let Some(prio) = ProcessPriority::from_str(prio_s) {
                engine.set_process_priority(&unescape_field(name), prio);
                return "OK\n".to_string();
            }
        }
        return "ERR\tInvalid arguments\n".to_string();
    }
    if let Some(rest) = cmd.strip_prefix("PROTECT_APP\t") {
        if let Some((name, state)) = rest.split_once('\t') {
            let protect = state == "on" || state == "true";
            engine.protect_app(&unescape_field(name), protect);
            return "OK\n".to_string();
        }
        return "ERR\tInvalid arguments\n".to_string();
    }
    if let Some(rest) = cmd.strip_prefix("SETUP_ZRAM\t") {
        let parts: Vec<&str> = rest.split('\t').collect();
        if parts.len() >= 3 {
            if let Ok(size_mb) = parts[0].parse::<u64>() {
                let algo = parts[1];
                let force = parts[2] == "true" || parts[2] == "force";
                return match engine.setup_zram(size_mb, algo, force) {
                    Ok(msg) => format!("OK\t{}\n", msg),
                    Err(e) => format!("ERR\t{}\n", e),
                };
            }
        }
        return "ERR\tInvalid ZRAM arguments\n".to_string();
    }
    if cmd == "EMERGENCY_DISABLE" {
        engine.emergency_disable();
        return "OK\n".to_string();
    }
    "ERR\tUnknown command\n".to_string()
}
