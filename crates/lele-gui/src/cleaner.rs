use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CheckButton, DrawingArea, Entry, Expander, Label, Orientation,
    ProgressBar, ScrolledWindow, Spinner, Window,
};
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc;

#[derive(Clone, Debug)]
pub struct CleanTarget {
    pub category: String,
    pub label: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub default_checked: bool,
    pub note: String,
}

#[derive(Clone, Debug)]
pub struct OrphanDir {
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
}

#[derive(Clone, Debug)]
pub struct ArtifactDir {
    pub kind: String,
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

pub use lele_common::format_bytes;

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn safe_remove_contents_or_dir(path: &Path, keep_root: bool) -> Result<u64, String> {
    if !path.exists() {
        return Ok(0);
    }
    if path.is_file() {
        let sz = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        fs::remove_file(path).map_err(|e| format!("{}: {}", path.display(), e))?;
        return Ok(sz);
    }
    let mut freed = 0u64;
    let mut stack = vec![(path.to_path_buf(), keep_root)];
    while let Some((dir, keep)) = stack.pop() {
        if let Ok(rd) = fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path();
                if fs::symlink_metadata(&p).map(|m| m.file_type().is_symlink()).unwrap_or(true) {
                    let _ = fs::remove_file(&p);
                } else if p.is_dir() {
                    stack.push((p, false));
                } else {
                    freed = freed.saturating_add(e.metadata().map(|m| m.len()).unwrap_or(0));
                    let _ = fs::remove_file(&p);
                }
            }
        }
        if !keep {
            let _ = fs::remove_dir_all(&dir);
        }
    }
    Ok(freed)
}

pub fn scan_clean_targets() -> Vec<CleanTarget> {
    let Ok(out) = crate::run_daemon(&["--clean-scan"]) else {
        return Vec::new();
    };
    let mut targets = Vec::new();
    for line in out.lines() {
        let mut it = line.splitn(6, '\t');
        if let (Some(cat), Some(lbl), Some(p), Some(sz), Some(def), Some(note)) =
            (it.next(), it.next(), it.next(), it.next(), it.next(), it.next())
        {
            if let Ok(bytes) = sz.parse::<u64>() {
                targets.push(CleanTarget {
                    category: cat.to_string(),
                    label: lbl.to_string(),
                    path: PathBuf::from(p),
                    size_bytes: bytes,
                    default_checked: def == "1",
                    note: note.to_string(),
                });
            }
        }
    }
    targets
}

pub fn scan_orphaned_leftovers() -> Vec<OrphanDir> {
    let Ok(out) = crate::run_daemon(&["--orphans"]) else {
        return Vec::new();
    };
    let mut orphans = Vec::new();
    for line in out.lines() {
        let mut it = line.splitn(3, '\t');
        if let (Some(n), Some(p), Some(sz)) = (it.next(), it.next(), it.next()) {
            if let Ok(bytes) = sz.parse::<u64>() {
                orphans.push(OrphanDir {
                    name: n.to_string(),
                    path: PathBuf::from(p),
                    size_bytes: bytes,
                });
            }
        }
    }
    orphans
}

pub fn scan_project_artifacts(root: &Path, _max_depth: usize) -> Vec<ArtifactDir> {
    let Ok(out) = crate::run_daemon(&["--artifacts", &root.to_string_lossy()]) else {
        return Vec::new();
    };
    let mut results = Vec::new();
    for line in out.lines() {
        let mut it = line.splitn(3, '\t');
        if let (Some(k), Some(p), Some(sz)) = (it.next(), it.next(), it.next()) {
            if let Ok(bytes) = sz.parse::<u64>() {
                results.push(ArtifactDir {
                    kind: k.to_string(),
                    path: PathBuf::from(p),
                    size_bytes: bytes,
                });
            }
        }
    }
    results
}

pub fn analyze_directory(dir: &Path) -> Vec<DiskEntry> {
    let Ok(out) = crate::run_daemon(&["--analyze", &dir.to_string_lossy()]) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for line in out.lines() {
        let mut it = line.splitn(4, '\t');
        if let (Some(n), Some(p), Some(d), Some(sz)) = (it.next(), it.next(), it.next(), it.next()) {
            if let Ok(bytes) = sz.parse::<u64>() {
                entries.push(DiskEntry {
                    name: n.to_string(),
                    path: PathBuf::from(p),
                    is_dir: d == "1",
                    size_bytes: bytes,
                });
            }
        }
    }
    entries
}

fn clean_system_admin() -> Result<String, String> {
    let out = Command::new("pkexec")
        .args(["sh", "-c", "pacman -Sc --noconfirm 2>/dev/null || apt-get clean 2>/dev/null || true; journalctl --vacuum-time=7d 2>/dev/null || true"])
        .stdin(Stdio::null())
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

fn spawn_bg_boxed<T: Send + 'static>(
    loader: LoadingUi,
    work: Box<dyn FnOnce() -> T + Send>,
    on_done: Box<dyn FnOnce(T)>,
) {
    loader.start();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let res = work();
        let _ = tx.send(res);
    });
    let mut cb = Some(on_done);
    crate::poll_ui(
        80,
        Box::new(move || {
            if let Ok(res) = rx.try_recv() {
                loader.stop();
                if let Some(f) = cb.take() {
                    f(res);
                }
                false
            } else {
                loader.pulse();
                true
            }
        }),
    );
}

#[inline(always)]
fn spawn_bg<T: Send + 'static>(
    loader: LoadingUi,
    work: impl FnOnce() -> T + Send + 'static,
    on_done: impl FnOnce(T) + 'static,
) {
    spawn_bg_boxed(loader, Box::new(work), Box::new(on_done));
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
