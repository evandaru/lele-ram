use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

pub struct IconResolver {
    desktop_icons: HashMap<String, String>,
    cache: HashMap<String, String>,
}

impl IconResolver {
    pub fn new() -> Self {
        let mut desktop_icons = HashMap::new();
        for dir in desktop_search_dirs() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                    continue;
                }
                if let Ok(content) = fs::read_to_string(&path) {
                    let mut icon: Option<String> = None;
                    let mut exec_bin: Option<String> = None;
                    let mut wm_class: Option<String> = None;
                    for line in content.lines() {
                        let line = line.trim();
                        if let Some(v) = line.strip_prefix("Icon=") {
                            if !v.is_empty() {
                                icon = Some(v.trim().to_string());
                            }
                        } else if let Some(v) = line.strip_prefix("Exec=") {
                            if let Some(bin) = v.split_whitespace().next() {
                                let base = PathBuf::from(bin)
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or(bin)
                                    .to_ascii_lowercase();
                                if !base.is_empty() {
                                    exec_bin = Some(base);
                                }
                            }
                        } else if let Some(v) = line.strip_prefix("StartupWMClass=") {
                            if !v.is_empty() {
                                wm_class = Some(v.trim().to_ascii_lowercase());
                            }
                        }
                    }
                    if let Some(ic) = icon {
                        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                            desktop_icons
                                .entry(stem.to_ascii_lowercase())
                                .or_insert_with(|| ic.clone());
                        }
                        if let Some(eb) = exec_bin {
                            desktop_icons.entry(eb).or_insert_with(|| ic.clone());
                        }
                        if let Some(wm) = wm_class {
                            desktop_icons.entry(wm).or_insert_with(|| ic.clone());
                        }
                    }
                }
            }
        }

        Self {
            desktop_icons,
            cache: HashMap::new(),
        }
    }

    pub fn resolve(&mut self, proc_name: &str) -> String {
        let key = proc_name.to_ascii_lowercase();
        if let Some(cached) = self.cache.get(&key) {
            return cached.clone();
        }

        let theme = gtk4::gdk::Display::default().map(|d| gtk4::IconTheme::for_display(&d));
        let has_icon = |name: &str| -> bool {
            if name.starts_with('/') {
                return std::path::Path::new(name).exists();
            }
            theme.as_ref().map(|t| t.has_icon(name)).unwrap_or(false)
        };

        let mut candidates: Vec<String> = Vec::new();
        if let Some(ic) = self.desktop_icons.get(&key) {
            candidates.push(ic.clone());
        }
        // Prefix match for 15-char truncated Linux comm names (e.g. "telegram-deskto")
        if key.len() >= 6 {
            for (dk, ic) in &self.desktop_icons {
                if dk.starts_with(&key) || key.starts_with(dk) {
                    candidates.push(ic.clone());
                }
            }
        }

        // Common Linux app aliases
        match key.as_str() {
            "brave" | "brave-browser" => {
                candidates.extend([
                    "brave-browser".into(),
                    "brave-desktop".into(),
                    "brave".into(),
                ]);
            }
            s if s.starts_with("telegram") => {
                candidates.extend(["telegram".into(), "telegram-desktop".into()]);
            }
            s if s.starts_with("android-studio") || s == "studio.sh" => {
                candidates.extend(["android-studio".into(), "jetbrains-studio".into()]);
            }
            s if s.starts_with("antigravity") || s == "agy" => {
                candidates.extend(["antigravity".into(), "antigravity-ide".into()]);
            }
            "code" | "code-oss" => {
                candidates.extend(["visual-studio-code".into(), "vscode".into(), "code".into()]);
            }
            "firefox" | "firefox-bin" => candidates.push("firefox".into()),
            "chromium" => candidates.push("chromium".into()),
            "lele-ram" | "lele-ramd" => candidates.push("lele-ram".into()),
            "xfce4-terminal" | "alacritty" | "kitty" | "bash" | "zsh" | "fish" => {
                candidates.extend([key.clone(), "utilities-terminal".into()]);
            }
            _ => {}
        }
        candidates.push(key.clone());

        let chosen = candidates
            .into_iter()
            .find(|c| has_icon(c))
            .unwrap_or_else(|| "application-x-executable".to_string());

        self.cache.insert(key, chosen.clone());
        chosen
    }
}

fn desktop_search_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/usr/share/applications"),
        PathBuf::from("/usr/local/share/applications"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/applications"));
    }
    dirs
}
