use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryPressureLevel {
    Normal,
    Elevated,
    Critical,
}

impl MemoryPressureLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Elevated => "Elevated",
            Self::Critical => "Critical",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "normal" => Some(Self::Normal),
            "elevated" => Some(Self::Elevated),
            "critical" => Some(Self::Critical),
            _ => None,
        }
    }
}

impl fmt::Display for MemoryPressureLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessCategory {
    Protected,
    Active,
    Background,
    Idle,
}

impl ProcessCategory {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Protected => "Protected",
            Self::Active => "Active",
            Self::Background => "Background",
            Self::Idle => "Idle",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "protected" => Some(Self::Protected),
            "active" => Some(Self::Active),
            "background" => Some(Self::Background),
            "idle" => Some(Self::Idle),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessPriority {
    Protected,
    High,
    Normal,
    Low,
}

impl ProcessPriority {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Protected => "Protected",
            Self::High => "High",
            Self::Normal => "Normal",
            Self::Low => "Low",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "protected" => Some(Self::Protected),
            "high" => Some(Self::High),
            "normal" => Some(Self::Normal),
            "low" => Some(Self::Low),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct MemInfo {
    pub total_kb: u64,
    pub free_kb: u64,
    pub available_kb: u64,
    pub buffers_kb: u64,
    pub cached_kb: u64,
    pub sreclaimable_kb: u64,
    pub shmem_kb: u64,
    pub active_anon_kb: u64,
    pub inactive_anon_kb: u64,
    pub active_file_kb: u64,
    pub inactive_file_kb: u64,
    pub swap_total_kb: u64,
    pub swap_free_kb: u64,
}

impl MemInfo {
    pub fn used_kb(&self) -> u64 {
        self.total_kb.saturating_sub(self.available_kb)
    }

    pub fn used_percent(&self) -> f64 {
        if self.total_kb == 0 {
            0.0
        } else {
            (self.used_kb() as f64 / self.total_kb as f64) * 100.0
        }
    }

    pub fn swap_used_kb(&self) -> u64 {
        self.swap_total_kb.saturating_sub(self.swap_free_kb)
    }

    pub fn anon_kb(&self) -> u64 {
        self.active_anon_kb.saturating_add(self.inactive_anon_kb)
    }

    pub fn reclaimable_file_kb(&self) -> u64 {
        self.inactive_file_kb.saturating_add(self.sreclaimable_kb)
    }
}

#[derive(Debug, Clone, Default)]
pub struct PsiMetrics {
    pub available: bool,
    pub some_avg10: f64,
    pub some_avg60: f64,
    pub some_avg300: f64,
    pub some_total_us: u64,
    pub full_avg10: f64,
    pub full_avg60: f64,
    pub full_avg300: f64,
    pub full_total_us: u64,
}

#[derive(Debug, Clone, Default)]
pub struct VmStat {
    pub pswpin: u64,
    pub pswpout: u64,
    pub pgsteal_kswapd: u64,
    pub pgsteal_direct: u64,
    pub pgscan_kswapd: u64,
    pub pgscan_direct: u64,
}

#[derive(Debug, Clone, Default)]
pub struct ZramStats {
    pub present: bool,
    pub device_name: String,
    pub algorithm: String,
    pub available_algos: Vec<String>,
    pub disksize_bytes: u64,
    pub orig_data_size: u64,
    pub compr_data_size: u64,
    pub mem_used_total: u64,
    pub same_pages: u64,
    pub pages_compacted: u64,
    pub is_swap_active: bool,
}

impl ZramStats {
    pub fn compression_ratio(&self) -> f64 {
        if self.compr_data_size == 0 {
            0.0
        } else {
            self.orig_data_size as f64 / self.compr_data_size as f64
        }
    }

    pub fn savings_bytes(&self) -> u64 {
        self.orig_data_size.saturating_sub(self.mem_used_total)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Capabilities {
    pub psi_available: bool,
    pub zram_module_available: bool,
    pub zram_device_present: bool,
    pub cgroup_v2: bool,
    pub memory_reclaim_supported: bool,
    pub swappiness_writable: bool,
    pub helper_available: bool,
}

#[derive(Debug, Clone)]
pub struct MemorySnapshot {
    pub timestamp_secs: u64,
    pub mem: MemInfo,
    pub psi: PsiMetrics,
    pub zram: ZramStats,
    pub pressure: MemoryPressureLevel,
    pub pswpin_rate: f64,
    pub pswpout_rate: f64,
    pub swap_thrashing: bool,
}

impl Default for MemorySnapshot {
    fn default() -> Self {
        Self {
            timestamp_secs: 0,
            mem: MemInfo::default(),
            psi: PsiMetrics::default(),
            zram: ZramStats::default(),
            pressure: MemoryPressureLevel::Normal,
            pswpin_rate: 0.0,
            pswpout_rate: 0.0,
            swap_thrashing: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct EngineStatus {
    pub auto_enabled: bool,
    pub emergency_disabled: bool,
    pub current_action: String,
    pub last_optimization_secs: u64,
    pub next_eligible_secs: u64,
    pub total_optimizations: u64,
    pub last_reclaimed_kb: u64,
    pub last_compressed_kb: u64,
}

impl Default for EngineStatus {
    fn default() -> Self {
        Self {
            auto_enabled: true,
            emergency_disabled: false,
            current_action: "Monitoring".to_string(),
            last_optimization_secs: 0,
            next_eligible_secs: 0,
            total_optimizations: 0,
            last_reclaimed_kb: 0,
            last_compressed_kb: 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub rss_kb: u64,
    pub cpu_percent: f64,
    pub category: ProcessCategory,
    pub priority: ProcessPriority,
    pub idle_secs: u64,
    pub cgroup: String,
    pub is_foreground: bool,
}

#[derive(Debug, Clone)]
pub struct OptimizationResult {
    pub timestamp_secs: u64,
    pub reclaimed_kb: u64,
    pub compressed_kb: u64,
    pub swap_used_kb: u64,
    pub pressure_before: MemoryPressureLevel,
    pub pressure_after: MemoryPressureLevel,
    pub summary: String,
}

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub timestamp_secs: u64,
    pub message: String,
}

pub fn format_kb(kb: u64) -> String {
    if kb >= 1024 * 1024 {
        format!("{:.2} GB", kb as f64 / (1024.0 * 1024.0))
    } else if kb >= 1024 {
        format!("{:.0} MB", kb as f64 / 1024.0)
    } else {
        format!("{} KB", kb)
    }
}

pub fn format_bytes(bytes: u64) -> String {
    format_kb(bytes / 1024)
}
