use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptimizationMode {
    Smart,
    Balanced,
    Aggressive,
}

impl OptimizationMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Smart => "Smart",
            Self::Balanced => "Balanced",
            Self::Aggressive => "Aggressive",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "smart" => Some(Self::Smart),
            "balanced" => Some(Self::Balanced),
            "aggressive" => Some(Self::Aggressive),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub auto_optimize: bool,
    pub trigger_threshold_percent: u8,
    pub recovery_target_percent: u8,
    pub cooldown_secs: u64,
    pub monitoring_interval_ms: u64,
    pub mode: OptimizationMode,

    pub zram_enabled: bool,
    pub zram_algorithm: String,
    pub zram_capacity_percent: u8,

    pub protect_foreground: bool,
    pub protect_desktop_env: bool,
    pub protected_apps: Vec<String>,
    pub idle_threshold_secs: u64,

    pub swappiness: u8,
    pub reclaim_rate_limit_mb: u32,
    pub psi_sensitivity: u8, // 1 (Low), 2 (Normal), 3 (High)
    pub log_level: String,
    pub start_minimized: bool,
    pub dark_theme: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            auto_optimize: true,
            trigger_threshold_percent: 80,
            recovery_target_percent: 70,
            cooldown_secs: 30,
            monitoring_interval_ms: 2000,
            mode: OptimizationMode::Smart,

            zram_enabled: true,
            zram_algorithm: "lz4".to_string(),
            zram_capacity_percent: 50,

            protect_foreground: true,
            protect_desktop_env: true,
            protected_apps: vec![
                "xfwm4".to_string(),
                "xfce4-session".to_string(),
                "xfce4-panel".to_string(),
                "Xorg".to_string(),
            ],
            idle_threshold_secs: 120,

            swappiness: 60,
            reclaim_rate_limit_mb: 512,
            psi_sensitivity: 2,
            log_level: "info".to_string(),
            start_minimized: false,
            dark_theme: true,
        }
    }
}

impl Config {
    pub fn default_config_path() -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("lele-ram/config.toml");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.is_empty() {
                return PathBuf::from(home).join(".config/lele-ram/config.toml");
            }
        }
        PathBuf::from("/etc/lele-ram/config.toml")
    }

    pub fn default_socket_path() -> PathBuf {
        if let Ok(sock) = std::env::var("LELE_RAM_SOCKET") {
            if !sock.is_empty() {
                return PathBuf::from(sock);
            }
        }
        let sys_sock = PathBuf::from("/run/lele-ram/lele-ram.sock");
        if sys_sock.exists() {
            return sys_sock;
        }
        if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("lele-ram.sock");
            }
        }
        PathBuf::from("/tmp/lele-ram.sock")
    }

    pub fn clamp_safe(&mut self) {
        self.trigger_threshold_percent = self.trigger_threshold_percent.clamp(50, 96);
        self.recovery_target_percent = self
            .recovery_target_percent
            .clamp(40, self.trigger_threshold_percent.saturating_sub(2).max(40));
        self.cooldown_secs = self.cooldown_secs.clamp(5, 600);
        self.monitoring_interval_ms = self.monitoring_interval_ms.clamp(500, 10000);
        self.zram_capacity_percent = self.zram_capacity_percent.clamp(10, 100);
        self.swappiness = self.swappiness.clamp(1, 100);
        self.reclaim_rate_limit_mb = self.reclaim_rate_limit_mb.clamp(32, 4096);
        self.psi_sensitivity = self.psi_sensitivity.clamp(1, 3);
        self.idle_threshold_secs = self.idle_threshold_secs.clamp(15, 3600);
        if !matches!(
            self.zram_algorithm.as_str(),
            "lz4" | "zstd" | "lzo" | "lzo-rle"
        ) {
            self.zram_algorithm = "lz4".to_string();
        }
    }

    pub fn load_from_file(path: &Path) -> Self {
        let Ok(content) = fs::read_to_string(path) else {
            return Self::default();
        };
        let mut cfg = Self::from_toml_str(&content);
        cfg.clamp_safe();
        cfg
    }

    pub fn save_to_file(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, self.to_toml_string())
    }

    pub fn to_toml_string(&self) -> String {
        let apps = self
            .protected_apps
            .iter()
            .map(|a| format!("\"{}\"", a.replace('"', "")))
            .collect::<Vec<_>>()
            .join(", ");

        format!(
            "[optimization]\n\
             auto_optimize = {}\n\
             trigger_threshold_percent = {}\n\
             recovery_target_percent = {}\n\
             cooldown_secs = {}\n\
             monitoring_interval_ms = {}\n\
             mode = \"{}\"\n\n\
             [compression]\n\
             zram_enabled = {}\n\
             zram_algorithm = \"{}\"\n\
             zram_capacity_percent = {}\n\n\
             [protection]\n\
             protect_foreground = {}\n\
             protect_desktop_env = {}\n\
             protected_apps = [{}]\n\
             idle_threshold_secs = {}\n\n\
             [advanced]\n\
             swappiness = {}\n\
             reclaim_rate_limit_mb = {}\n\
             psi_sensitivity = {}\n\
             log_level = \"{}\"\n\
             start_minimized = {}\n\
             dark_theme = {}\n",
            self.auto_optimize,
            self.trigger_threshold_percent,
            self.recovery_target_percent,
            self.cooldown_secs,
            self.monitoring_interval_ms,
            self.mode.as_str(),
            self.zram_enabled,
            self.zram_algorithm,
            self.zram_capacity_percent,
            self.protect_foreground,
            self.protect_desktop_env,
            apps,
            self.idle_threshold_secs,
            self.swappiness,
            self.reclaim_rate_limit_mb,
            self.psi_sensitivity,
            self.log_level,
            self.start_minimized,
            self.dark_theme
        )
    }

    pub fn from_toml_str(input: &str) -> Self {
        let mut cfg = Self::default();
        for raw_line in input.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() || line.starts_with('[') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim();
            match key {
                "auto_optimize" => {
                    if let Ok(b) = val.parse() {
                        cfg.auto_optimize = b;
                    }
                }
                "trigger_threshold_percent" => {
                    if let Ok(n) = val.parse() {
                        cfg.trigger_threshold_percent = n;
                    }
                }
                "recovery_target_percent" => {
                    if let Ok(n) = val.parse() {
                        cfg.recovery_target_percent = n;
                    }
                }
                "cooldown_secs" => {
                    if let Ok(n) = val.parse() {
                        cfg.cooldown_secs = n;
                    }
                }
                "monitoring_interval_ms" => {
                    if let Ok(n) = val.parse() {
                        cfg.monitoring_interval_ms = n;
                    }
                }
                "mode" => {
                    if let Some(m) = OptimizationMode::from_str(unquote(val)) {
                        cfg.mode = m;
                    }
                }
                "zram_enabled" => {
                    if let Ok(b) = val.parse() {
                        cfg.zram_enabled = b;
                    }
                }
                "zram_algorithm" => {
                    cfg.zram_algorithm = unquote(val).to_string();
                }
                "zram_capacity_percent" => {
                    if let Ok(n) = val.parse() {
                        cfg.zram_capacity_percent = n;
                    }
                }
                "protect_foreground" => {
                    if let Ok(b) = val.parse() {
                        cfg.protect_foreground = b;
                    }
                }
                "protect_desktop_env" => {
                    if let Ok(b) = val.parse() {
                        cfg.protect_desktop_env = b;
                    }
                }
                "protected_apps" => {
                    let inner = val.trim_start_matches('[').trim_end_matches(']');
                    cfg.protected_apps = inner
                        .split(',')
                        .map(|s| unquote(s.trim()).to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                }
                "idle_threshold_secs" => {
                    if let Ok(n) = val.parse() {
                        cfg.idle_threshold_secs = n;
                    }
                }
                "swappiness" => {
                    if let Ok(n) = val.parse() {
                        cfg.swappiness = n;
                    }
                }
                "reclaim_rate_limit_mb" => {
                    if let Ok(n) = val.parse() {
                        cfg.reclaim_rate_limit_mb = n;
                    }
                }
                "psi_sensitivity" => {
                    if let Ok(n) = val.parse() {
                        cfg.psi_sensitivity = n;
                    }
                }
                "log_level" => {
                    cfg.log_level = unquote(val).to_string();
                }
                "start_minimized" => {
                    if let Ok(b) = val.parse() {
                        cfg.start_minimized = b;
                    }
                }
                "dark_theme" => {
                    if let Ok(b) = val.parse() {
                        cfg.dark_theme = b;
                    }
                }
                _ => {}
            }
        }
        cfg.clamp_safe();
        cfg
    }
}

fn unquote(s: &str) -> &str {
    s.trim().trim_matches('"').trim_matches('\'')
}
