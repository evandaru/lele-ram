use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CheckButton, DrawingArea, Entry, Expander, Label, Orientation,
    ProgressBar, ScrolledWindow, Spinner, Window,
};
use std::cell::RefCell;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct CleanTarget {
    pub category: &'static str,
    pub label: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub default_checked: bool,
    pub note: &'static str,
}

#[derive(Clone, Debug)]
pub struct OrphanDir {
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
}

#[derive(Clone, Debug)]
pub struct ArtifactDir {
    pub kind: &'static str,
    pub path: PathBuf,
    pub size_bytes: u64,
}

#[derive(Clone, Debug)]
pub struct DiskEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size_bytes: u64,
}

pub fn format_bytes(b: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let bf = b as f64;
    if bf >= GB {
        format!("{:.2} GB", bf / GB)
    } else if bf >= MB {
        format!("{:.1} MB", bf / MB)
    } else if bf >= KB {
        format!("{:.0} KB", bf / KB)
    } else {
        format!("{} B", b)
    }
}

fn dir_size(path: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if meta.is_file() {
        return meta.len();
    }
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let Ok(m) = entry.metadata() else {
                continue;
            };
            // Skip symlinks (symlink_metadata check)
            if fs::symlink_metadata(entry.path())
                .map(|sm| sm.file_type().is_symlink())
                .unwrap_or(true)
            {
                continue;
            }
            if m.is_file() {
                total = total.saturating_add(m.len());
            } else if m.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    total
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn safe_remove_contents_or_dir(path: &Path, keep_root: bool) -> Result<u64, String> {
    let size = dir_size(path);
    if !path.exists() {
        return Ok(0);
    }
    if path.is_file() {
        fs::remove_file(path).map_err(|e| format!("{}: {}", path.display(), e))?;
        return Ok(size);
    }
    if keep_root {
        let rd = fs::read_dir(path).map_err(|e| format!("{}: {}", path.display(), e))?;
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir()
                && !fs::symlink_metadata(&p)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false)
            {
                let _ = fs::remove_dir_all(&p);
            } else {
                let _ = fs::remove_file(&p);
            }
        }
    } else {
        fs::remove_dir_all(path).map_err(|e| format!("{}: {}", path.display(), e))?;
    }
    Ok(size)
}

pub fn scan_clean_targets() -> Vec<CleanTarget> {
    let home = home_dir();
    let cache = home.join(".cache");
    let mut targets = Vec::new();

    let mut push_if_nonempty =
        |category: &'static str, label: &str, path: PathBuf, default_checked: bool, note: &'static str| {
            if path.exists() {
                let sz = dir_size(&path);
                if sz > 0 {
                    targets.push(CleanTarget {
                        category,
                        label: label.to_string(),
                        path,
                        size_bytes: sz,
                        default_checked,
                        note,
                    });
                }
            }
        };

    // 1. System & User Junk
    push_if_nonempty(
        "System & User",
        "Thumbnails Cache",
        cache.join("thumbnails"),
        true,
        "Safe to delete; regenerated automatically",
    );
    push_if_nonempty(
        "System & User",
        "Trash Files",
        home.join(".local/share/Trash/files"),
        true,
        "Permanently empties Trash",
    );
    push_if_nonempty(
        "System & User",
        "Mesa / GPU Shader Cache",
        cache.join("mesa_shader_cache"),
        true,
        "Safe; rebuilt by apps on next launch",
    );
    push_if_nonempty(
        "System & User",
        "Mesa Shader Cache (db)",
        cache.join("mesa_shader_cache_db"),
        true,
        "Safe; rebuilt by apps on next launch",
    );
    push_if_nonempty(
        "System & User",
        "NVIDIA GL Cache",
        cache.join("nvidia/GLCache"),
        true,
        "Safe shader cache",
    );
    push_if_nonempty(
        "System & User",
        "Recently Used Files List",
        home.join(".local/share/recently-used.xbel"),
        false,
        "Clears recent file history in GTK apps",
    );

    // 2. Browser Caches (STRICTLY cache-only — NEVER touch Cookies, Login Data, Sessions, key4.db, etc.)
    let chromium_cache_roots = [
        ("Google Chrome", cache.join("google-chrome")),
        ("Chromium", cache.join("chromium")),
        ("Brave", cache.join("BraveSoftware")),
        ("Microsoft Edge", cache.join("microsoft-edge")),
        ("Vivaldi", cache.join("vivaldi")),
    ];
    for (bname, p) in chromium_cache_roots {
        push_if_nonempty(
            "Browser Cache (Safe)",
            &format!("{} Cache (~/.cache)", bname),
            p,
            true,
            "Cache only — passwords, cookies & logins untouched",
        );
    }

    // Chromium profile Code Cache / GPUCache / Cache inside ~/.config
    let chromium_cfg_roots = [
        ("Google Chrome", home.join(".config/google-chrome")),
        ("Chromium", home.join(".config/chromium")),
        ("Brave", home.join(".config/BraveSoftware/Brave-Browser")),
        ("Microsoft Edge", home.join(".config/microsoft-edge")),
    ];
    let safe_subcaches = ["Cache", "Code Cache", "GPUCache", "ShaderCache", "GrShaderCache"];
    for (bname, root) in chromium_cfg_roots {
        if let Ok(rd) = fs::read_dir(&root) {
            for entry in rd.flatten() {
                let prof = entry.path();
                if !prof.is_dir() {
                    continue;
                }
                let pname = entry.file_name().to_string_lossy().to_string();
                if pname == "Default" || pname.starts_with("Profile ") {
                    for sub in safe_subcaches {
                        let sp = prof.join(sub);
                        push_if_nonempty(
                            "Browser Cache (Safe)",
                            &format!("{} ({}) {}", bname, pname, sub),
                            sp,
                            true,
                            "Cache only — passwords, cookies & logins untouched",
                        );
                    }
                }
            }
        }
    }

    push_if_nonempty(
        "Browser Cache (Safe)",
        "Firefox Cache (~/.cache)",
        cache.join("mozilla/firefox"),
        true,
        "Cache only — passwords, cookies & bookmarks untouched",
    );

    // 3. Package & Dev Caches
    let dev_caches = [
        ("yay AUR Cache", cache.join("yay"), false, "AUR build cache"),
        ("paru AUR Cache", cache.join("paru"), false, "AUR build cache"),
        ("pip Cache", cache.join("pip"), true, "Python wheel/http cache"),
        ("uv Cache", cache.join("uv"), true, "Python uv package cache"),
        ("npm Cache", home.join(".npm/_cacache"), true, "Node npm download cache"),
        ("yarn Cache", cache.join("yarn"), true, "Yarn package cache"),
        ("pnpm Store", home.join(".local/share/pnpm/store"), false, "pnpm content-addressable store"),
        ("Cargo Registry Cache", home.join(".cargo/registry/cache"), false, "Rust crate .crate archives"),
        ("Go Build Cache", cache.join("go-build"), true, "Go compiler build cache"),
        ("Gradle Caches", home.join(".gradle/caches"), false, "Gradle dependency/build cache"),
        ("Maven Repository", home.join(".m2/repository"), false, "Maven downloaded JARs"),
        ("Flutter/Pub Cache", home.join(".pub-cache"), false, "Dart/Flutter package cache"),
    ];
    for (lbl, p, def, note) in dev_caches {
        push_if_nonempty("Package & Dev Cache", lbl, p, def, note);
    }

    targets.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    targets
}

fn installed_app_names() -> HashSet<String> {
    let mut set = HashSet::new();

    // 1. Binaries in PATH
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in path_var.split(':') {
            if let Ok(rd) = fs::read_dir(dir) {
                for e in rd.flatten() {
                    set.insert(e.file_name().to_string_lossy().to_lowercase());
                }
            }
        }
    }

    // 2. Desktop files
    let desktop_dirs = [
        PathBuf::from("/usr/share/applications"),
        PathBuf::from("/usr/local/share/applications"),
        home_dir().join(".local/share/applications"),
    ];
    for d in desktop_dirs {
        if let Ok(rd) = fs::read_dir(d) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_lowercase();
                if let Some(stem) = name.strip_suffix(".desktop") {
                    set.insert(stem.to_string());
                    if let Some(last) = stem.split('.').next_back() {
                        set.insert(last.to_string());
                    }
                }
            }
        }
    }

    // 3. Installed packages (Arch/Artix pacman, Debian dpkg, Flatpak)
    for (cmd, args) in [
        ("pacman", &["-Qq"][..]),
        ("dpkg-query", &["-W", "-f=${Package}\n"][..]),
        ("flatpak", &["list", "--app", "--columns=application"][..]),
    ] {
        if let Ok(out) = Command::new(cmd).args(args).output() {
            if out.status.success() {
                for line in String::from_utf8_lossy(&out.stdout).lines() {
                    let l = line.trim().to_lowercase();
                    if !l.is_empty() {
                        set.insert(l.clone());
                        if let Some(last) = l.split('.').next_back() {
                            set.insert(last.to_string());
                        }
                    }
                }
            }
        }
    }

    set
}

pub fn scan_orphaned_leftovers() -> Vec<OrphanDir> {
    let installed = installed_app_names();
    let home = home_dir();

    // Essential system/desktop/user directories that must NEVER be flagged as orphaned
    let whitelist: HashSet<&str> = [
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
    ]
    .into_iter()
    .collect();

    let roots = [
        home.join(".config"),
        home.join(".local/share"),
        home.join(".cache"),
    ];
    let mut orphans = Vec::new();

    for root in roots {
        let Ok(rd) = fs::read_dir(&root) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_lowercase();
            if lower.starts_with('.') || whitelist.contains(lower.as_str()) {
                continue;
            }
            let norm = lower.replace(['-', '_'], "");
            let is_installed = installed.contains(&lower)
                || installed.iter().any(|pkg| {
                    let pnorm = pkg.replace(['-', '_'], "");
                    pnorm == norm || (norm.len() >= 4 && (pnorm.contains(&norm) || norm.contains(&pnorm)))
                });

            if !is_installed {
                let sz = dir_size(&p);
                if sz > 0 {
                    orphans.push(OrphanDir {
                        name,
                        path: p,
                        size_bytes: sz,
                    });
                }
            }
        }
    }

    orphans.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    orphans
}

pub fn scan_project_artifacts(root: &Path, max_depth: usize) -> Vec<ArtifactDir> {
    let artifact_names: &[&str] = &[
        "node_modules",
        "target",
        ".venv",
        "__pycache__",
        ".dart_tool",
        ".next",
        ".nuxt",
        ".gradle",
    ];
    let mut results = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];

    while let Some((dir, depth)) = stack.pop() {
        if depth > max_depth {
            continue;
        }
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_dir()
                || fs::symlink_metadata(&p)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(true)
            {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(&kind) = artifact_names.iter().find(|&&k| k == name) {
                let sz = dir_size(&p);
                if sz > 1024 * 100 {
                    results.push(ArtifactDir {
                        kind,
                        path: p,
                        size_bytes: sz,
                    });
                }
                continue; // Do not recurse inside node_modules/target
            }
            // Skip hidden system dirs except when explicitly inside a project
            if name.starts_with('.') || name == "Trash" {
                continue;
            }
            stack.push((p, depth + 1));
        }
    }

    results.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    results
}

pub fn analyze_directory(dir: &Path) -> Vec<DiskEntry> {
    let mut entries = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return entries;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if fs::symlink_metadata(&p)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(true)
        {
            continue;
        }
        let is_dir = p.is_dir();
        let sz = if is_dir {
            dir_size(&p)
        } else {
            entry.metadata().map(|m| m.len()).unwrap_or(0)
        };
        entries.push(DiskEntry {
            name: entry.file_name().to_string_lossy().to_string(),
            path: p,
            is_dir,
            size_bytes: sz,
        });
    }
    entries.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    entries
}

fn clean_system_admin() -> Result<String, String> {
    let mut cmds = Vec::new();
    if Path::new("/var/cache/pacman/pkg").exists() {
        cmds.push("pacman -Sc --noconfirm || true");
    }
    if Path::new("/var/cache/apt/archives").exists() {
        cmds.push("apt-get clean || true");
    }
    if Command::new("which")
        .arg("journalctl")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
    {
        cmds.push("journalctl --vacuum-time=7d || true");
    }
    if cmds.is_empty() {
        return Ok("No system package caches found.".to_string());
    }
    let script = cmds.join("; ");
    let out = Command::new("pkexec")
        .args(["sh", "-c", &script])
        .output()
        .map_err(|e| format!("Failed to run pkexec: {}", e))?;
    if out.status.success() {
        Ok("System package & log caches cleaned.".to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

#[derive(Clone)]
struct LoadingUi {
    spinner: Spinner,
    bar: ProgressBar,
}

impl LoadingUi {
    fn start(&self) {
        self.spinner.set_visible(true);
        self.spinner.start();
        self.bar.set_visible(true);
    }

    fn pulse(&self) {
        self.bar.pulse();
    }

    fn stop(&self) {
        self.spinner.stop();
        self.spinner.set_visible(false);
        self.bar.set_visible(false);
    }
}

fn spawn_bg<T: Send + 'static>(
    loader: LoadingUi,
    work: impl FnOnce() -> T + Send + 'static,
    on_done: impl FnOnce(T) + 'static,
) {
    loader.start();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let res = work();
        let _ = tx.send(res);
    });
    let mut cb = Some(on_done);
    glib::timeout_add_local(Duration::from_millis(80), move || {
        if let Ok(res) = rx.try_recv() {
            loader.stop();
            if let Some(f) = cb.take() {
                f(res);
            }
            glib::ControlFlow::Break
        } else {
            loader.pulse();
            glib::ControlFlow::Continue
        }
    });
}

fn confirm_delete(title: &str, body: &str, on_confirm: impl Fn() + 'static) {
    let win = Window::builder()
        .title(title)
        .default_width(400)
        .build();
    let vbox = GtkBox::new(Orientation::Vertical, 12);
    vbox.set_margin_top(16);
    vbox.set_margin_bottom(16);
    vbox.set_margin_start(16);
    vbox.set_margin_end(16);
    let lbl = Label::new(Some(body));
    lbl.set_wrap(true);
    lbl.set_xalign(0.0);

    let btns = GtkBox::new(Orientation::Horizontal, 8);
    btns.set_halign(Align::End);
    let cancel = Button::with_label("Cancel");
    let win_c = win.clone();
    cancel.connect_clicked(move |_| win_c.close());

    let ok = Button::with_label("Delete Permanently");
    ok.add_css_class("danger-btn");
    let win_ok = win.clone();
    ok.connect_clicked(move |_| {
        win_ok.close();
        on_confirm();
    });
    btns.append(&cancel);
    btns.append(&ok);
    vbox.append(&lbl);
    vbox.append(&btns);
    win.set_child(Some(&vbox));
    win.present();
}

pub fn build_cleaner_page() -> ScrolledWindow {
    let scroll = ScrolledWindow::new();
    let root = GtkBox::new(Orientation::Vertical, 12);
    root.set_margin_top(16);
    root.set_margin_bottom(16);
    root.set_margin_start(18);
    root.set_margin_end(18);

    // Header Card
    let hdr_card = GtkBox::new(Orientation::Vertical, 8);
    hdr_card.add_css_class("card");
    let hdr_top = GtkBox::new(Orientation::Horizontal, 10);
    let title = Label::new(Some("ALL-IN-ONE SYSTEM CLEANER & DISK ANALYZER"));
    title.add_css_class("card-title");
    title.set_hexpand(true);
    title.set_xalign(0.0);
    hdr_top.append(&title);

    let sys_admin_btn = Button::with_label("Clean System Pkg Cache (Admin)");
    let scan_all_btn = Button::with_label("Scan System & Leftovers");
    scan_all_btn.add_css_class("primary-clean-btn");
    hdr_top.append(&sys_admin_btn);
    hdr_top.append(&scan_all_btn);

    let status_row = GtkBox::new(Orientation::Horizontal, 8);
    let spinner = Spinner::new();
    spinner.set_visible(false);
    let status_lbl = Label::new(Some(
        "Browser cleaning is cache-only: passwords, cookies, and login sessions are never touched.",
    ));
    status_lbl.add_css_class("muted");
    status_lbl.set_xalign(0.0);
    status_lbl.set_wrap(true);
    status_lbl.set_hexpand(true);
    status_row.append(&spinner);
    status_row.append(&status_lbl);

    let loading_bar = ProgressBar::new();
    loading_bar.set_visible(false);
    loading_bar.set_pulse_step(0.08);

    let loader = LoadingUi {
        spinner,
        bar: loading_bar.clone(),
    };

    hdr_card.append(&hdr_top);
    hdr_card.append(&status_row);
    hdr_card.append(&loading_bar);
    root.append(&hdr_card);

    // 1. DEEP CLEAN SECTION (Mole `clean`)
    let clean_exp = Expander::new(Some("1. DEEP CLEAN (SYSTEM, BROWSER & DEV CACHES)"));
    clean_exp.set_expanded(true);
    let clean_card = GtkBox::new(Orientation::Vertical, 8);
    clean_card.add_css_class("card");
    let clean_list = GtkBox::new(Orientation::Vertical, 6);
    let clean_bar = GtkBox::new(Orientation::Horizontal, 8);
    let clean_total_lbl = Label::new(Some("Click 'Scan System & Leftovers' to inspect caches."));
    clean_total_lbl.add_css_class("muted");
    clean_total_lbl.set_hexpand(true);
    clean_total_lbl.set_xalign(0.0);
    let clean_exec_btn = Button::with_label("Clean Selected");
    clean_exec_btn.add_css_class("danger-btn");
    clean_exec_btn.set_sensitive(false);
    clean_bar.append(&clean_total_lbl);
    clean_bar.append(&clean_exec_btn);
    clean_card.append(&clean_bar);
    clean_card.append(&clean_list);
    clean_exp.set_child(Some(&clean_card));
    root.append(&clean_exp);

    // 2. ORPHANED APP LEFTOVERS SECTION (Mole `uninstall` / leftover remover)
    let orphan_exp = Expander::new(Some("2. ORPHANED APP LEFTOVERS (UNINSTALLED APP FOLDERS)"));
    orphan_exp.set_expanded(true);
    let orphan_card = GtkBox::new(Orientation::Vertical, 8);
    orphan_card.add_css_class("card");
    let orphan_bar = GtkBox::new(Orientation::Horizontal, 8);
    let orphan_lbl = Label::new(Some(
        "Folders in ~/.config, ~/.local/share, ~/.cache with no matching installed app (unchecked by default for safety).",
    ));
    orphan_lbl.add_css_class("muted");
    orphan_lbl.set_hexpand(true);
    orphan_lbl.set_xalign(0.0);
    orphan_lbl.set_wrap(true);
    let orphan_del_btn = Button::with_label("Delete Selected Leftovers");
    orphan_del_btn.add_css_class("danger-btn");
    orphan_del_btn.set_sensitive(false);
    orphan_bar.append(&orphan_lbl);
    orphan_bar.append(&orphan_del_btn);
    let orphan_list = GtkBox::new(Orientation::Vertical, 6);
    orphan_card.append(&orphan_bar);
    orphan_card.append(&orphan_list);
    orphan_exp.set_child(Some(&orphan_card));
    root.append(&orphan_exp);

    // 3. PROJECT BUILD ARTIFACTS (node_modules, target, .venv, etc.)
    let art_exp = Expander::new(Some("3. PROJECT BUILD ARTIFACTS (node_modules, target, .venv)"));
    art_exp.set_expanded(false);
    let art_card = GtkBox::new(Orientation::Vertical, 8);
    art_card.add_css_class("card");
    let art_bar = GtkBox::new(Orientation::Horizontal, 8);
    let art_path = Entry::new();
    art_path.set_text(&home_dir().to_string_lossy());
    art_path.set_hexpand(true);
    let art_scan_btn = Button::with_label("Scan Projects");
    let art_del_btn = Button::with_label("Purge Selected");
    art_del_btn.add_css_class("danger-btn");
    art_del_btn.set_sensitive(false);
    art_bar.append(&art_path);
    art_bar.append(&art_scan_btn);
    art_bar.append(&art_del_btn);
    let art_list = GtkBox::new(Orientation::Vertical, 6);
    art_card.append(&art_bar);
    art_card.append(&art_list);
    art_exp.set_child(Some(&art_card));
    root.append(&art_exp);

    // 4. WINDIRSTAT-STYLE DISK SPACE ANALYZER
    let disk_exp = Expander::new(Some("4. DISK SPACE ANALYZER (WINDIRSTAT VIEW)"));
    disk_exp.set_expanded(true);
    let disk_card = GtkBox::new(Orientation::Vertical, 10);
    disk_card.add_css_class("card");
    let disk_bar = GtkBox::new(Orientation::Horizontal, 8);
    let disk_path_entry = Entry::new();
    disk_path_entry.set_text(&home_dir().to_string_lossy());
    disk_path_entry.set_hexpand(true);
    let up_btn = Button::with_label("Up");
    let analyze_btn = Button::with_label("Analyze");
    analyze_btn.add_css_class("primary-clean-btn");
    disk_bar.append(&up_btn);
    disk_bar.append(&disk_path_entry);
    disk_bar.append(&analyze_btn);

    let treemap_area = DrawingArea::new();
    treemap_area.set_content_height(52);
    treemap_area.set_hexpand(true);

    let disk_list = GtkBox::new(Orientation::Vertical, 6);
    disk_card.append(&disk_bar);
    disk_card.append(&treemap_area);
    disk_card.append(&disk_list);
    disk_exp.set_child(Some(&disk_card));
    root.append(&disk_exp);

    // State
    let clean_checks: Rc<RefCell<Vec<(CheckButton, CleanTarget)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let orphan_checks: Rc<RefCell<Vec<(CheckButton, OrphanDir)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let art_checks: Rc<RefCell<Vec<(CheckButton, ArtifactDir)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let disk_entries: Rc<RefCell<Vec<DiskEntry>>> = Rc::new(RefCell::new(Vec::new()));

    // Treemap proportional bar draw
    {
        let de_c = disk_entries.clone();
        treemap_area.set_draw_func(move |_, cr, w, h| {
            let entries = de_c.borrow();
            let total: u64 = entries.iter().map(|e| e.size_bytes).sum();
            if total == 0 {
                return;
            }
            let palette = [
                (0.04, 0.52, 1.0),
                (0.19, 0.82, 0.35),
                (1.0, 0.62, 0.04),
                (0.75, 0.35, 0.95),
                (1.0, 0.27, 0.23),
                (0.35, 0.78, 0.98),
                (0.60, 0.64, 0.70),
            ];
            let mut x = 0.0;
            let wf = w as f64;
            let hf = h as f64;
            for (i, e) in entries.iter().take(12).enumerate() {
                let frac = e.size_bytes as f64 / total as f64;
                let bw = (frac * wf).max(2.0);
                let (r, g, b) = palette[i % palette.len()];
                cr.set_source_rgb(r, g, b);
                let _ = cr.rectangle(x, 2.0, bw - 1.0, hf - 4.0);
                let _ = cr.fill();
                x += bw;
                if x >= wf {
                    break;
                }
            }
        });
    }

    // System Admin Clean button
    {
        let st = status_lbl.clone();
        let btn = sys_admin_btn.clone();
        let ld = loader.clone();
        sys_admin_btn.connect_clicked(move |_| {
            btn.set_sensitive(false);
            st.set_text("Cleaning system package caches (waiting for pkexec authentication)...");
            let st_done = st.clone();
            let btn_done = btn.clone();
            spawn_bg(ld.clone(), clean_system_admin, move |res| {
                btn_done.set_sensitive(true);
                match res {
                    Ok(msg) => st_done.set_text(&msg),
                    Err(e) => st_done.set_text(&format!("Admin clean failed: {}", e)),
                }
            });
        });
    }

    // Scan System & Leftovers button
    {
        let st = status_lbl.clone();
        let btn = scan_all_btn.clone();
        let ld = loader.clone();
        let cl_list = clean_list.clone();
        let cl_checks = clean_checks.clone();
        let cl_total = clean_total_lbl.clone();
        let cl_btn = clean_exec_btn.clone();
        let or_list = orphan_list.clone();
        let or_checks = orphan_checks.clone();
        let or_btn = orphan_del_btn.clone();

        scan_all_btn.connect_clicked(move |_| {
            btn.set_sensitive(false);
            btn.set_label("Scanning...");
            st.set_text("Scanning caches, browser residuals, and orphaned app folders...");
            let st_done = st.clone();
            let btn_done = btn.clone();
            let cl_list_c = cl_list.clone();
            let cl_checks_c = cl_checks.clone();
            let cl_total_c = cl_total.clone();
            let cl_btn_c = cl_btn.clone();
            let or_list_c = or_list.clone();
            let or_checks_c = or_checks.clone();
            let or_btn_c = or_btn.clone();

            spawn_bg(
                ld.clone(),
                || (scan_clean_targets(), scan_orphaned_leftovers()),
                move |(targets, orphans)| {
                    btn_done.set_sensitive(true);
                    btn_done.set_label("Scan System & Leftovers");

                    // Populate Deep Clean
                    while let Some(ch) = cl_list_c.first_child() {
                        cl_list_c.remove(&ch);
                    }
                    cl_checks_c.borrow_mut().clear();
                    let total_clean: u64 = targets.iter().map(|t| t.size_bytes).sum();
                    cl_total_c.set_text(&format!(
                        "Found {} items ({} reclaimable)",
                        targets.len(),
                        format_bytes(total_clean)
                    ));
                    cl_btn_c.set_sensitive(!targets.is_empty());

                    for t in targets {
                        let row = GtkBox::new(Orientation::Horizontal, 8);
                        let chk = CheckButton::with_label(&format!(
                            "[{}] {} — {}",
                            t.category,
                            t.label,
                            format_bytes(t.size_bytes)
                        ));
                        chk.set_active(t.default_checked);
                        chk.set_hexpand(true);
                        chk.set_tooltip_text(Some(&format!("{}\n{}", t.path.display(), t.note)));
                        row.append(&chk);
                        cl_list_c.append(&row);
                        cl_checks_c.borrow_mut().push((chk, t));
                    }

                    // Populate Orphans
                    while let Some(ch) = or_list_c.first_child() {
                        or_list_c.remove(&ch);
                    }
                    or_checks_c.borrow_mut().clear();
                    or_btn_c.set_sensitive(!orphans.is_empty());

                    if orphans.is_empty() {
                        let empty = Label::new(Some("No orphaned app folders detected."));
                        empty.add_css_class("muted");
                        empty.set_xalign(0.0);
                        or_list_c.append(&empty);
                    } else {
                        for o in orphans {
                            let row = GtkBox::new(Orientation::Horizontal, 8);
                            let chk = CheckButton::with_label(&format!(
                                "{} ({}) — {}",
                                o.name,
                                format_bytes(o.size_bytes),
                                o.path.display()
                            ));
                            chk.set_active(false);
                            chk.set_hexpand(true);
                            let open_btn = Button::with_label("Open");
                            let p_open = o.path.clone();
                            open_btn.connect_clicked(move |_| {
                                let _ = Command::new("xdg-open").arg(&p_open).spawn();
                            });
                            row.append(&chk);
                            row.append(&open_btn);
                            or_list_c.append(&row);
                            or_checks_c.borrow_mut().push((chk, o));
                        }
                    }

                    st_done.set_text("Scan complete.");
                },
            );
        });
    }

    // Clean Selected Caches
    {
        let cl_checks = clean_checks.clone();
        let st = status_lbl.clone();
        let scan_btn_c = scan_all_btn.clone();
        let ld = loader.clone();
        clean_exec_btn.connect_clicked(move |_| {
            let selected: Vec<CleanTarget> = cl_checks
                .borrow()
                .iter()
                .filter(|(c, _)| c.is_active())
                .map(|(_, t)| t.clone())
                .collect();
            if selected.is_empty() {
                st.set_text("No cache items selected.");
                return;
            }
            let total: u64 = selected.iter().map(|t| t.size_bytes).sum();
            let st_c = st.clone();
            let sb_c = scan_btn_c.clone();
            let ld_c = ld.clone();
            confirm_delete(
                "Confirm Deep Clean",
                &format!(
                    "Delete {} selected cache items ({})? Passwords, cookies, and login sessions are untouched.",
                    selected.len(),
                    format_bytes(total)
                ),
                move || {
                    let sel = selected.clone();
                    let st_done = st_c.clone();
                    let sb_done = sb_c.clone();
                    st_c.set_text("Cleaning selected caches...");
                    spawn_bg(
                        ld_c.clone(),
                        move || {
                            let mut freed = 0u64;
                            for t in sel {
                                let keep_root = t.path.ends_with("Trash/files");
                                if let Ok(sz) = safe_remove_contents_or_dir(&t.path, keep_root) {
                                    freed += sz;
                                }
                            }
                            freed
                        },
                        move |freed| {
                            st_done.set_text(&format!("Freed {} of cache space!", format_bytes(freed)));
                            sb_done.emit_clicked();
                        },
                    );
                },
            );
        });
    }

    // Delete Selected Leftovers
    {
        let or_checks = orphan_checks.clone();
        let st = status_lbl.clone();
        let scan_btn_c = scan_all_btn.clone();
        let ld = loader.clone();
        orphan_del_btn.connect_clicked(move |_| {
            let selected: Vec<OrphanDir> = or_checks
                .borrow()
                .iter()
                .filter(|(c, _)| c.is_active())
                .map(|(_, o)| o.clone())
                .collect();
            if selected.is_empty() {
                st.set_text("No orphaned folders selected.");
                return;
            }
            let total: u64 = selected.iter().map(|o| o.size_bytes).sum();
            let st_c = st.clone();
            let sb_c = scan_btn_c.clone();
            let ld_c = ld.clone();
            confirm_delete(
                "Delete Orphaned App Folders",
                &format!(
                    "Permanently delete {} selected folders ({})? Make sure you no longer need their configs/data.",
                    selected.len(),
                    format_bytes(total)
                ),
                move || {
                    let sel = selected.clone();
                    let st_done = st_c.clone();
                    let sb_done = sb_c.clone();
                    spawn_bg(
                        ld_c.clone(),
                        move || {
                            let mut freed = 0u64;
                            for o in sel {
                                if let Ok(sz) = safe_remove_contents_or_dir(&o.path, false) {
                                    freed += sz;
                                }
                            }
                            freed
                        },
                        move |freed| {
                            st_done.set_text(&format!(
                                "Removed orphaned leftovers, freed {}!",
                                format_bytes(freed)
                            ));
                            sb_done.emit_clicked();
                        },
                    );
                },
            );
        });
    }

    // Scan & Purge Project Artifacts
    {
        let ap = art_path.clone();
        let al = art_list.clone();
        let ac = art_checks.clone();
        let adb = art_del_btn.clone();
        let st = status_lbl.clone();
        let btn = art_scan_btn.clone();
        let ld = loader.clone();
        art_scan_btn.connect_clicked(move |_| {
            let p = PathBuf::from(ap.text().trim());
            if !p.is_dir() {
                st.set_text("Invalid project directory path.");
                return;
            }
            btn.set_sensitive(false);
            btn.set_label("Scanning...");
            st.set_text(&format!("Scanning {} for build artifacts...", p.display()));
            let al_c = al.clone();
            let ac_c = ac.clone();
            let adb_c = adb.clone();
            let st_done = st.clone();
            let btn_done = btn.clone();

            spawn_bg(
                ld.clone(),
                move || scan_project_artifacts(&p, 5),
                move |items| {
                    btn_done.set_sensitive(true);
                    btn_done.set_label("Scan Projects");
                    while let Some(ch) = al_c.first_child() {
                        al_c.remove(&ch);
                    }
                    ac_c.borrow_mut().clear();
                    adb_c.set_sensitive(!items.is_empty());

                    if items.is_empty() {
                        let empty = Label::new(Some("No heavy build artifacts found."));
                        empty.add_css_class("muted");
                        empty.set_xalign(0.0);
                        al_c.append(&empty);
                    } else {
                        for it in items {
                            let row = GtkBox::new(Orientation::Horizontal, 8);
                            let chk = CheckButton::with_label(&format!(
                                "[{}] {} — {}",
                                it.kind,
                                format_bytes(it.size_bytes),
                                it.path.display()
                            ));
                            chk.set_active(false);
                            chk.set_hexpand(true);
                            row.append(&chk);
                            al_c.append(&row);
                            ac_c.borrow_mut().push((chk, it));
                        }
                    }
                    st_done.set_text("Project artifact scan complete.");
                },
            );
        });
    }
    {
        let ac = art_checks.clone();
        let st = status_lbl.clone();
        let asb = art_scan_btn.clone();
        let ld = loader.clone();
        art_del_btn.connect_clicked(move |_| {
            let selected: Vec<ArtifactDir> = ac
                .borrow()
                .iter()
                .filter(|(c, _)| c.is_active())
                .map(|(_, a)| a.clone())
                .collect();
            if selected.is_empty() {
                return;
            }
            let total: u64 = selected.iter().map(|a| a.size_bytes).sum();
            let st_c = st.clone();
            let asb_c = asb.clone();
            let ld_c = ld.clone();
            confirm_delete(
                "Purge Project Artifacts",
                &format!(
                    "Delete {} build artifact folders ({})?",
                    selected.len(),
                    format_bytes(total)
                ),
                move || {
                    let sel = selected.clone();
                    let st_done = st_c.clone();
                    let asb_done = asb_c.clone();
                    spawn_bg(
                        ld_c.clone(),
                        move || {
                            let mut freed = 0u64;
                            for a in sel {
                                if let Ok(sz) = safe_remove_contents_or_dir(&a.path, false) {
                                    freed += sz;
                                }
                            }
                            freed
                        },
                        move |freed| {
                            st_done.set_text(&format!("Purged {} of build artifacts!", format_bytes(freed)));
                            asb_done.emit_clicked();
                        },
                    );
                },
            );
        });
    }

    // Disk Space Analyzer (WinDirStat-style)
    let run_analyze: Rc<dyn Fn()>;
    {
        let dpe = disk_path_entry.clone();
        let dl = disk_list.clone();
        let de = disk_entries.clone();
        let tm = treemap_area.clone();
        let st = status_lbl.clone();
        let ab = analyze_btn.clone();
        let ld = loader.clone();

        let holder: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let holder_c = holder.clone();

        let impl_fn = Rc::new(move || {
            let p = PathBuf::from(dpe.text().trim());
            if !p.is_dir() {
                st.set_text("Invalid directory path to analyze.");
                return;
            }
            ab.set_sensitive(false);
            ab.set_label("Analyzing...");
            st.set_text(&format!("Analyzing {}...", p.display()));
            let dl_c = dl.clone();
            let de_c = de.clone();
            let tm_c = tm.clone();
            let st_done = st.clone();
            let ab_done = ab.clone();
            let dpe_c = dpe.clone();
            let h_c = holder_c.clone();

            spawn_bg(
                ld.clone(),
                move || analyze_directory(&p),
                move |entries| {
                    ab_done.set_sensitive(true);
                    ab_done.set_label("Analyze");
                    let total: u64 = entries.iter().map(|e| e.size_bytes).sum();
                    *de_c.borrow_mut() = entries.clone();
                    tm_c.queue_draw();

                    while let Some(ch) = dl_c.first_child() {
                        dl_c.remove(&ch);
                    }
                    for e in entries.into_iter().take(50) {
                        let row = GtkBox::new(Orientation::Horizontal, 8);
                        let kind = if e.is_dir { "[DIR]" } else { "[FILE]" };
                        let lbl = Label::new(Some(&format!("{} {}", kind, e.name)));
                        lbl.add_css_class("mono-val");
                        lbl.set_hexpand(true);
                        lbl.set_xalign(0.0);
                        lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);

                        let frac = if total > 0 {
                            e.size_bytes as f64 / total as f64
                        } else {
                            0.0
                        };
                        let pbar = ProgressBar::new();
                        pbar.set_fraction(frac.clamp(0.0, 1.0));
                        pbar.set_width_request(110);
                        pbar.set_valign(Align::Center);

                        let sz_lbl = Label::new(Some(&format!(
                            "{} ({:.1}%)",
                            format_bytes(e.size_bytes),
                            frac * 100.0
                        )));
                        sz_lbl.add_css_class("muted");
                        sz_lbl.set_width_chars(16);
                        sz_lbl.set_xalign(1.0);

                        row.append(&lbl);
                        row.append(&pbar);
                        row.append(&sz_lbl);

                        if e.is_dir {
                            let drill_btn = Button::with_label("Open Dir");
                            let p_drill = e.path.clone();
                            let dpe_in = dpe_c.clone();
                            let h_in = h_c.clone();
                            drill_btn.connect_clicked(move |_| {
                                dpe_in.set_text(&p_drill.to_string_lossy());
                                if let Some(f) = &*h_in.borrow() {
                                    f();
                                }
                            });
                            row.append(&drill_btn);
                        }

                        let fm_btn = Button::with_label("File Manager");
                        let fm_target = if e.is_dir {
                            e.path.clone()
                        } else {
                            e.path.parent().unwrap_or(&e.path).to_path_buf()
                        };
                        fm_btn.connect_clicked(move |_| {
                            let _ = Command::new("xdg-open").arg(&fm_target).spawn();
                        });
                        row.append(&fm_btn);
                        dl_c.append(&row);
                    }
                    st_done.set_text(&format!("Analyzed directory — Total: {}", format_bytes(total)));
                },
            );
        });

        *holder.borrow_mut() = Some(impl_fn.clone());
        run_analyze = impl_fn;
    }

    {
        let ra = run_analyze.clone();
        analyze_btn.connect_clicked(move |_| ra());
    }
    {
        let dpe = disk_path_entry.clone();
        let ra = run_analyze.clone();
        up_btn.connect_clicked(move |_| {
            let cur = PathBuf::from(dpe.text().trim());
            if let Some(parent) = cur.parent() {
                dpe.set_text(&parent.to_string_lossy());
                ra();
            }
        });
    }

    scroll.set_child(Some(&root));
    scroll
}
