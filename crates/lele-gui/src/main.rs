mod app_icons;
mod cleaner;
mod containers;
mod cpu_monitor;
mod db_studio;
mod disk_doctor;
mod graph;
mod ipc_client;
mod sys_info;
mod theme;
mod tray;

use crate::graph::{GraphHistory, GraphPoint, TimeRange};
use crate::theme::{DARK_CSS, LIGHT_CSS};
use gtk4::prelude::*;
use gtk4::{
    glib, Align, Application, ApplicationWindow, Box as GtkBox, Button, CheckButton, DropDown,
    Entry, Label, ListBox, Orientation, ProgressBar, Scale, ScrolledWindow, SearchEntry,
    Stack, Switch,
};
use lele_common::{
    format_bytes, format_kb, Config, MemoryPressureLevel, OptimizationMode, ProcessCategory,
    ProcessInfo, ProcessPriority,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

const APP_ID: &str = "org.leleram.Manager";

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn format_rel_time(ts: u64) -> String {
    if ts == 0 {
        return "Never".to_string();
    }
    let now = now_secs();
    if now >= ts {
        let d = now - ts;
        if d < 60 {
            format!("{}s ago", d)
        } else if d < 3600 {
            format!("{}m ago", d / 60)
        } else {
            format!("{}h ago", d / 3600)
        }
    } else {
        format!("in {}s", ts - now)
    }
}

pub fn run_daemon(args: &[&str]) -> Result<String, String> {
    let bin = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("lele-ramd")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| std::path::PathBuf::from("lele-ramd"));
    std::process::Command::new(bin)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .map_err(|e| e.to_string())
}

pub fn poll_ui(ms: u64, mut f: Box<dyn FnMut() -> bool>) {
    glib::timeout_add_local(std::time::Duration::from_millis(ms), move || {
        if f() {
            glib::ControlFlow::Continue
        } else {
            glib::ControlFlow::Break
        }
    });
}

pub fn log_line(msg: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("/tmp/lele-ram.log")
    {
        let _ = writeln!(f, "[{}] {}", now_secs(), msg);
    }
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        let pay = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(|s| s.as_str()))
            .unwrap_or("panic");
        if let Some(l) = info.location() {
            log_line(&format!("PANIC {}:{}: {}", l.file(), l.line(), pay));
        } else {
            log_line(&format!("PANIC: {}", pay));
        }
    }));
    log_line("lele-ram GUI started");
    let app = Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_ui);
    app.run();
}

fn ensure_daemon_running() {
    if ipc_client::fetch_status().is_ok() {
        return;
    }
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("lele-ramd")))
        .filter(|p| p.exists());
    let bin = sibling
        .as_deref()
        .unwrap_or_else(|| std::path::Path::new("lele-ramd"));
    let _ = std::process::Command::new(bin)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

fn build_ui(app: &Application) {
    ensure_daemon_running();

    let initial_cfg = ipc_client::fetch_config()
        .unwrap_or_else(|_| Config::load_from_file(&Config::default_config_path()));
    let dark_mode = Rc::new(RefCell::new(initial_cfg.dark_theme));
    let css_provider = gtk4::CssProvider::new();
    apply_theme(&css_provider, *dark_mode.borrow());

    if let Some(display) = gtk4::gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &css_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER,
        );
    }

    let window = ApplicationWindow::builder()
        .application(app)
        .title("Lele RAM")
        .icon_name("lele-ram")
        .default_width(980)
        .default_height(660)
        .build();

    let win_for_tray = window.clone();
    let win_for_menu = window.clone();
    let app_for_stop = app.clone();
    let app_for_menu = app.clone();
    let tray_handle = Rc::new(tray::init_tray_and_notifications(tray::TrayCallbacks {
        on_open: Rc::new(move || {
            win_for_tray.set_visible(true);
            win_for_tray.present();
        }),
        on_clean: Rc::new(|| {
            let _ = ipc_client::trigger_clean_now();
        }),
        on_toggle_auto: Rc::new(|| {
            let next = ipc_client::fetch_config()
                .map(|c| !c.auto_optimize)
                .unwrap_or(false);
            let _ = ipc_client::set_auto_opt(next);
            next
        }),
        on_stop_all: Rc::new(move || {
            stop_daemon_and_exit(&app_for_stop);
        }),
        on_context_menu: Rc::new(move || {
            show_tray_fallback_menu(&app_for_menu, &win_for_menu);
        }),
    }));

    if tray_handle
        .as_ref()
        .as_ref()
        .map(|h| h.tray_registered)
        .unwrap_or(false)
    {
        window.connect_close_request(|w| {
            w.set_visible(false);
            glib::Propagation::Stop
        });
    }

    tray::send_notification(
        tray_handle.as_ref().as_ref(),
        "Lele RAM Active",
        "Memory monitoring is running. Click this notification to open the GUI.",
    );

    let root = GtkBox::new(Orientation::Vertical, 0);

    // Header Bar
    let header = GtkBox::new(Orientation::Horizontal, 12);
    header.add_css_class("header-bar");

    let title_lbl = Label::new(Some("LELE RAM"));
    title_lbl.set_markup("<b>LELE RAM</b>");
    let sub_lbl = Label::new(Some("Adaptive Memory Manager"));
    sub_lbl.add_css_class("muted");

    let spacer = GtkBox::new(Orientation::Horizontal, 0);
    spacer.set_hexpand(true);

    let daemon_lbl = Label::new(Some("Connecting..."));
    daemon_lbl.add_css_class("muted");

    let pressure_pill = Label::new(Some("● NORMAL"));
    pressure_pill.add_css_class("pill-normal");

    let theme_btn = Button::with_label(if *dark_mode.borrow() {
        "Light"
    } else {
        "Dark"
    });

    header.append(&title_lbl);
    header.append(&sub_lbl);
    header.append(&spacer);
    header.append(&daemon_lbl);
    header.append(&pressure_pill);
    header.append(&theme_btn);
    root.append(&header);

    // Body: Sidebar + Stack
    let body = GtkBox::new(Orientation::Horizontal, 0);
    body.set_vexpand(true);

    let sidebar = GtkBox::new(Orientation::Vertical, 6);
    sidebar.add_css_class("sidebar");
    sidebar.set_width_request(175);

    let stack = Stack::new();
    stack.set_hexpand(true);
    stack.set_vexpand(true);

    let nav_items = [
        ("dashboard", "Dashboard", "computer-symbolic"),
        ("processes", "Processes", "view-list-symbolic"),
        ("engine", "Memory Engine", "system-run-symbolic"),
        ("disk_doctor", "Disk Doctor", "drive-harddisk-symbolic"),
        ("containers", "Containers", "applications-system-symbolic"),
        ("cleaner", "System Cleaner", "edit-clear-all-symbolic"),
        ("db_studio", "DB Studio", "network-server-symbolic"),
        ("sys_info", "System Info", "dialog-information-symbolic"),
        ("settings", "Settings", "preferences-system-symbolic"),
    ];
    let containers_page = containers::build_containers_page();
    let sysinfo_page = sys_info::build_sysinfo_page();
    let mut nav_buttons: Vec<(String, Button)> = Vec::new();
    for (i, (id, label, icon)) in nav_items.iter().enumerate() {
        let btn = Button::new();
        let hb = GtkBox::new(Orientation::Horizontal, 8);
        hb.append(&gtk4::Image::from_icon_name(icon));
        hb.append(&Label::new(Some(label)));
        btn.set_child(Some(&hb));
        btn.add_css_class("nav-btn");
        btn.set_halign(Align::Fill);
        if i == 0 {
            btn.add_css_class("active");
        }
        sidebar.append(&btn);
        nav_buttons.push((id.to_string(), btn));
    }

    let nav_btns_rc = Rc::new(nav_buttons);
    for (id, btn) in nav_btns_rc.iter() {
        let stack_c = stack.clone();
        let id_c = id.clone();
        let all_btns = nav_btns_rc.clone();
        let on_cont_activate = containers_page.on_activate.clone();
        let on_sys_activate = sysinfo_page.on_activate.clone();
        btn.connect_clicked(move |_| {
            stack_c.set_visible_child_name(&id_c);
            if id_c == "containers" {
                (on_cont_activate)();
            } else if id_c == "sys_info" {
                (on_sys_activate)();
            }
            for (bid, b) in all_btns.iter() {
                if bid == &id_c {
                    b.add_css_class("active");
                } else {
                    b.remove_css_class("active");
                }
            }
        });
    }

    body.append(&sidebar);
    body.append(&stack);
    root.append(&body);

    // ================= DASHBOARD PAGE =================
    let dash_scroll = ScrolledWindow::new();
    let dash_box = GtkBox::new(Orientation::Vertical, 14);
    dash_box.set_margin_top(16);
    dash_box.set_margin_bottom(16);
    dash_box.set_margin_start(18);
    dash_box.set_margin_end(18);

    // Memory Overview Card
    let overview_card = GtkBox::new(Orientation::Vertical, 10);
    overview_card.add_css_class("card");
    let ov_title = Label::new(Some("MEMORY OVERVIEW"));
    ov_title.add_css_class("card-title");
    ov_title.set_halign(Align::Start);

    let ram_headline = Label::new(Some("0.00 GB / 0.00 GB (0%)"));
    ram_headline.add_css_class("big-metric");
    ram_headline.set_halign(Align::Start);

    let ram_bar = ProgressBar::new();
    ram_bar.set_fraction(0.0);

    let metrics_row = GtkBox::new(Orientation::Horizontal, 24);
    let avail_val = make_stat_col(&metrics_row, "Available");
    let compr_val = make_stat_col(&metrics_row, "Compressed (ZRAM)");
    let swap_val = make_stat_col(&metrics_row, "Swap Used");
    let pressure_val = make_stat_col(&metrics_row, "Memory Pressure");

    overview_card.append(&ov_title);
    overview_card.append(&ram_headline);
    overview_card.append(&ram_bar);
    overview_card.append(&metrics_row);
    dash_box.append(&overview_card);

    // CPU Monitor Card
    let cpu_card = GtkBox::new(Orientation::Vertical, 10);
    cpu_card.add_css_class("card");
    let cpu_title = Label::new(Some("CPU MONITOR"));
    cpu_title.add_css_class("card-title");
    cpu_title.set_halign(Align::Start);

    let cpu_headline = Label::new(Some("0.0 %"));
    cpu_headline.add_css_class("big-metric");
    cpu_headline.set_halign(Align::Start);

    let cpu_bar = ProgressBar::new();
    cpu_bar.set_fraction(0.0);

    let cpu_metrics_row = GtkBox::new(Orientation::Horizontal, 24);
    let cpu_load_val = make_stat_col(&cpu_metrics_row, "Load Avg (1m / 5m / 15m)");
    let cpu_cores_val = make_stat_col(&cpu_metrics_row, "CPU Cores");
    let cpu_temp_val = make_stat_col(&cpu_metrics_row, "CPU Temp");
    let cpu_model_val = make_stat_col(&cpu_metrics_row, "Processor");

    cpu_card.append(&cpu_title);
    cpu_card.append(&cpu_headline);
    cpu_card.append(&cpu_bar);
    cpu_card.append(&cpu_metrics_row);
    dash_box.append(&cpu_card);

    // Live Graph Card
    let graph_card = GtkBox::new(Orientation::Vertical, 10);
    graph_card.add_css_class("card");
    let graph_hdr = GtkBox::new(Orientation::Horizontal, 8);
    let graph_title = Label::new(Some("MEMORY USAGE GRAPH"));
    graph_title.add_css_class("card-title");
    graph_title.set_hexpand(true);
    graph_title.set_halign(Align::Start);
    graph_hdr.append(&graph_title);

    let graph_state = Rc::new(RefCell::new(GraphHistory::new(*dark_mode.borrow())));
    let graph_area = gtk4::DrawingArea::new();
    graph_area.set_content_height(170);
    graph_area.set_hexpand(true);

    {
        let gs = graph_state.clone();
        graph_area.set_draw_func(move |_, cr, w, h| {
            gs.borrow().draw(cr, w, h);
        });
    }

    for (lbl, range) in [
        ("1m", TimeRange::OneMin),
        ("5m", TimeRange::FiveMin),
        ("15m", TimeRange::FifteenMin),
        ("1h", TimeRange::OneHour),
    ] {
        let b = Button::with_label(lbl);
        let gs = graph_state.clone();
        let ga = graph_area.clone();
        b.connect_clicked(move |_| {
            gs.borrow_mut().range = range;
            ga.queue_draw();
        });
        graph_hdr.append(&b);
    }

    let legend = Label::new(Some("Blue: RAM Used   Green: Available   Purple: Compressed   Orange: Swap"));
    legend.add_css_class("muted");
    legend.set_halign(Align::Start);

    graph_card.append(&graph_hdr);
    graph_card.append(&graph_area);
    graph_card.append(&legend);
    dash_box.append(&graph_card);

    // Auto Optimization + Clean Button Row
    let bottom_row = GtkBox::new(Orientation::Horizontal, 14);
    let auto_card = GtkBox::new(Orientation::Vertical, 6);
    auto_card.add_css_class("card");
    auto_card.set_hexpand(true);
    let auto_title = Label::new(Some("AUTOMATIC OPTIMIZATION"));
    auto_title.add_css_class("card-title");
    auto_title.set_halign(Align::Start);
    let auto_status_lbl = Label::new(Some("Enabled · Trigger 80% · Mode: Smart"));
    auto_status_lbl.set_halign(Align::Start);
    let auto_detail_lbl = Label::new(Some("Last: Never · Next eligible: Ready · Engine: Monitoring"));
    auto_detail_lbl.add_css_class("muted");
    auto_detail_lbl.set_halign(Align::Start);
    auto_card.append(&auto_title);
    auto_card.append(&auto_status_lbl);
    auto_card.append(&auto_detail_lbl);

    let clean_btn = Button::with_label("CLEAN MEMORY NOW");
    clean_btn.add_css_class("primary-clean-btn");
    clean_btn.set_valign(Align::Center);

    bottom_row.append(&auto_card);
    bottom_row.append(&clean_btn);
    dash_box.append(&bottom_row);

    // Clean Result Banner (hidden until triggered)
    let result_banner = GtkBox::new(Orientation::Horizontal, 10);
    result_banner.add_css_class("result-banner");
    result_banner.set_visible(false);
    let result_lbl = Label::new(Some(""));
    result_lbl.set_hexpand(true);
    result_lbl.set_halign(Align::Start);
    let dismiss_btn = Button::with_label("Dismiss");
    {
        let rb = result_banner.clone();
        dismiss_btn.connect_clicked(move |_| rb.set_visible(false));
    }
    result_banner.append(&result_lbl);
    result_banner.append(&dismiss_btn);
    dash_box.append(&result_banner);

    dash_scroll.set_child(Some(&dash_box));
    stack.add_named(&dash_scroll, Some("dashboard"));

    // ================= PROCESSES PAGE =================
    let proc_box = GtkBox::new(Orientation::Vertical, 10);
    proc_box.set_margin_top(14);
    proc_box.set_margin_bottom(14);
    proc_box.set_margin_start(16);
    proc_box.set_margin_end(16);

    let proc_toolbar = GtkBox::new(Orientation::Horizontal, 8);
    let search_entry = SearchEntry::new();
    search_entry.set_placeholder_text(Some("Search processes..."));
    search_entry.set_hexpand(true);

    let filter_drop = DropDown::from_strings(&["All", "Active", "Background", "Idle", "Protected"]);
    let sort_drop = DropDown::from_strings(&["Sort: Memory", "Sort: CPU", "Sort: PID", "Sort: Name"]);
    proc_toolbar.append(&search_entry);
    proc_toolbar.append(&filter_drop);
    proc_toolbar.append(&sort_drop);
    proc_box.append(&proc_toolbar);

    let proc_list_scroll = ScrolledWindow::new();
    proc_list_scroll.set_vexpand(true);
    let proc_list = ListBox::new();
    proc_list.add_css_class("card");
    proc_list_scroll.set_child(Some(&proc_list));
    proc_box.append(&proc_list_scroll);
    stack.add_named(&proc_box, Some("processes"));

    // ================= MEMORY ENGINE PAGE =================
    let eng_scroll = ScrolledWindow::new();
    let eng_box = GtkBox::new(Orientation::Vertical, 12);
    eng_box.set_margin_top(16);
    eng_box.set_margin_bottom(16);
    eng_box.set_margin_start(18);
    eng_box.set_margin_end(18);

    let eng_top_card = GtkBox::new(Orientation::Vertical, 8);
    eng_top_card.add_css_class("card");
    let eng_title = Label::new(Some("ENGINE & ZRAM TELEMETRY"));
    eng_title.add_css_class("card-title");
    eng_title.set_halign(Align::Start);
    let eng_psi_lbl = Label::new(Some("PSI: checking..."));
    eng_psi_lbl.set_halign(Align::Start);
    let eng_zram_lbl = Label::new(Some("ZRAM: checking..."));
    eng_zram_lbl.set_halign(Align::Start);
    let eng_swap_lbl = Label::new(Some("Swap Activity: 0.0 pages/s in, 0.0 pages/s out"));
    eng_swap_lbl.set_halign(Align::Start);
    let eng_caps_lbl = Label::new(Some("Capabilities: checking..."));
    eng_caps_lbl.add_css_class("muted");
    eng_caps_lbl.set_halign(Align::Start);
    eng_caps_lbl.set_wrap(true);
    eng_top_card.append(&eng_title);
    eng_top_card.append(&eng_psi_lbl);
    eng_top_card.append(&eng_zram_lbl);
    eng_top_card.append(&eng_swap_lbl);
    eng_top_card.append(&eng_caps_lbl);
    eng_box.append(&eng_top_card);

    let hist_card = GtkBox::new(Orientation::Vertical, 8);
    hist_card.add_css_class("card");
    hist_card.set_vexpand(true);
    let hist_title = Label::new(Some("OPTIMIZATION HISTORY"));
    hist_title.add_css_class("card-title");
    hist_title.set_halign(Align::Start);
    let hist_list = ListBox::new();
    hist_card.append(&hist_title);
    hist_card.append(&hist_list);
    eng_box.append(&hist_card);

    eng_scroll.set_child(Some(&eng_box));
    stack.add_named(&eng_scroll, Some("engine"));

    // ================= DISK DOCTOR PAGE =================
    let disk_scroll = build_disk_doctor_page();
    stack.add_named(&disk_scroll, Some("disk_doctor"));

    // ================= CONTAINERS PAGE =================
    stack.add_named(&containers_page.scroll, Some("containers"));

    // ================= SYSTEM CLEANER PAGE =================
    let cleaner_scroll = cleaner::build_cleaner_page();
    stack.add_named(&cleaner_scroll, Some("cleaner"));

    // ================= DB STUDIO PAGE =================
    let db_page = db_studio::build_db_studio_page();
    stack.add_named(&db_page, Some("db_studio"));

    // ================= SYSTEM INFO PAGE =================
    stack.add_named(&sysinfo_page.root, Some("sys_info"));

    // ================= SETTINGS PAGE =================
    let set_scroll = ScrolledWindow::new();
    let set_box = GtkBox::new(Orientation::Vertical, 12);
    set_box.set_margin_top(16);
    set_box.set_margin_bottom(16);
    set_box.set_margin_start(18);
    set_box.set_margin_end(18);

    // Auto Opt Settings
    let s_auto_card = GtkBox::new(Orientation::Vertical, 10);
    s_auto_card.add_css_class("card");
    let s_auto_title = Label::new(Some("AUTOMATIC OPTIMIZATION"));
    s_auto_title.add_css_class("card-title");
    s_auto_title.set_halign(Align::Start);
    s_auto_card.append(&s_auto_title);

    let auto_switch = Switch::new();
    auto_switch.set_active(initial_cfg.auto_optimize);
    auto_switch.connect_state_set(|_, active| {
        let _ = ipc_client::set_auto_opt(active);
        glib::Propagation::Proceed
    });
    s_auto_card.append(&make_setting_row("Enable Automatic Optimization", &auto_switch));

    let trigger_scale = Scale::with_range(Orientation::Horizontal, 60.0, 95.0, 1.0);
    trigger_scale.set_value(initial_cfg.trigger_threshold_percent as f64);
    trigger_scale.set_draw_value(true);
    trigger_scale.set_width_request(220);
    s_auto_card.append(&make_setting_row("Trigger Threshold (%)", &trigger_scale));

    let recovery_scale = Scale::with_range(Orientation::Horizontal, 40.0, 85.0, 1.0);
    recovery_scale.set_value(initial_cfg.recovery_target_percent as f64);
    recovery_scale.set_draw_value(true);
    recovery_scale.set_width_request(220);
    s_auto_card.append(&make_setting_row("Recovery Target (%)", &recovery_scale));

    let cooldown_entry = Entry::new();
    cooldown_entry.set_text(&initial_cfg.cooldown_secs.to_string());
    cooldown_entry.set_width_chars(6);
    s_auto_card.append(&make_setting_row("Cooldown Duration (sec)", &cooldown_entry));

    let interval_entry = Entry::new();
    interval_entry.set_text(&initial_cfg.monitoring_interval_ms.to_string());
    interval_entry.set_width_chars(6);
    s_auto_card.append(&make_setting_row("Monitoring Interval (ms)", &interval_entry));

    let mode_drop = DropDown::from_strings(&["Smart", "Balanced", "Aggressive"]);
    mode_drop.set_selected(match initial_cfg.mode {
        OptimizationMode::Smart => 0,
        OptimizationMode::Balanced => 1,
        OptimizationMode::Aggressive => 2,
    });
    s_auto_card.append(&make_setting_row("Optimization Mode", &mode_drop));
    set_box.append(&s_auto_card);

    // Compression / ZRAM Settings
    let s_zram_card = GtkBox::new(Orientation::Vertical, 10);
    s_zram_card.add_css_class("card");
    let s_zram_title = Label::new(Some("ZRAM COMPRESSION"));
    s_zram_title.add_css_class("card-title");
    s_zram_title.set_halign(Align::Start);
    s_zram_card.append(&s_zram_title);

    let zram_switch = Switch::new();
    zram_switch.set_active(initial_cfg.zram_enabled);
    s_zram_card.append(&make_setting_row("Enable ZRAM", &zram_switch));

    let algo_drop = DropDown::from_strings(&["lz4", "zstd", "lzo", "lzo-rle"]);
    algo_drop.set_selected(match initial_cfg.zram_algorithm.as_str() {
        "zstd" => 1,
        "lzo" => 2,
        "lzo-rle" => 3,
        _ => 0,
    });
    s_zram_card.append(&make_setting_row("Compression Algorithm", &algo_drop));

    let zram_cap_scale = Scale::with_range(Orientation::Horizontal, 10.0, 100.0, 5.0);
    zram_cap_scale.set_value(initial_cfg.zram_capacity_percent as f64);
    zram_cap_scale.set_draw_value(true);
    zram_cap_scale.set_width_request(220);
    s_zram_card.append(&make_setting_row("ZRAM Capacity (% of RAM)", &zram_cap_scale));

    let apply_zram_btn = Button::with_label("Configure / Apply ZRAM Device");
    let zram_force_chk = CheckButton::with_label("Confirm replacing existing ZRAM if active");
    s_zram_card.append(&zram_force_chk);
    s_zram_card.append(&apply_zram_btn);
    set_box.append(&s_zram_card);

    // Protection & Advanced Settings
    let s_prot_card = GtkBox::new(Orientation::Vertical, 10);
    s_prot_card.add_css_class("card");
    let s_prot_title = Label::new(Some("PROCESS PROTECTION & ADVANCED"));
    s_prot_title.add_css_class("card-title");
    s_prot_title.set_halign(Align::Start);
    s_prot_card.append(&s_prot_title);

    let fg_switch = Switch::new();
    fg_switch.set_active(initial_cfg.protect_foreground);
    s_prot_card.append(&make_setting_row("Protect Foreground Application", &fg_switch));

    let de_switch = Switch::new();
    de_switch.set_active(initial_cfg.protect_desktop_env);
    s_prot_card.append(&make_setting_row("Protect Desktop Environment & System", &de_switch));

    let prot_apps_entry = Entry::new();
    prot_apps_entry.set_text(&initial_cfg.protected_apps.join(", "));
    prot_apps_entry.set_width_chars(28);
    s_prot_card.append(&make_setting_row("Protected Apps (comma-separated)", &prot_apps_entry));

    let swap_scale = Scale::with_range(Orientation::Horizontal, 1.0, 100.0, 1.0);
    swap_scale.set_value(initial_cfg.swappiness as f64);
    swap_scale.set_draw_value(true);
    swap_scale.set_width_request(220);
    s_prot_card.append(&make_setting_row("vm.swappiness", &swap_scale));

    let rate_entry = Entry::new();
    rate_entry.set_text(&initial_cfg.reclaim_rate_limit_mb.to_string());
    rate_entry.set_width_chars(6);
    s_prot_card.append(&make_setting_row("Reclaim Rate Limit (MB)", &rate_entry));

    let psi_drop = DropDown::from_strings(&["Low", "Normal", "High"]);
    psi_drop.set_selected((initial_cfg.psi_sensitivity.saturating_sub(1)).min(2) as u32);
    s_prot_card.append(&make_setting_row("PSI Sensitivity", &psi_drop));

    let save_btn = Button::with_label("Save Settings");
    save_btn.add_css_class("primary-clean-btn");
    let emerg_btn = Button::with_label("Emergency Disable Auto-Optimization");
    emerg_btn.add_css_class("danger-btn");
    let stop_app_btn = Button::with_label("Stop & Exit");
    stop_app_btn.add_css_class("danger-btn");
    stop_app_btn.set_tooltip_text(Some("Stop daemon and run pkill -x lele-ram"));

    let set_btn_row = GtkBox::new(Orientation::Horizontal, 12);
    set_btn_row.append(&save_btn);
    set_btn_row.append(&emerg_btn);
    set_btn_row.append(&stop_app_btn);
    s_prot_card.append(&set_btn_row);
    let set_status_lbl = Label::new(Some(""));
    set_status_lbl.add_css_class("muted");
    set_status_lbl.set_halign(Align::Start);
    s_prot_card.append(&set_status_lbl);
    set_box.append(&s_prot_card);

    set_scroll.set_child(Some(&set_box));
    stack.add_named(&set_scroll, Some("settings"));

    // Theme toggle handler
    {
        let dm = dark_mode.clone();
        let cp = css_provider.clone();
        let gs = graph_state.clone();
        let ga = graph_area.clone();
        let tb = theme_btn.clone();
        theme_btn.connect_clicked(move |_| {
            let mut d = dm.borrow_mut();
            *d = !*d;
            apply_theme(&cp, *d);
            gs.borrow_mut().dark = *d;
            ga.queue_draw();
            tb.set_label(if *d { "Light" } else { "Dark" });
        });
    }

    // Clean Memory Now handler
    {
        let rb = result_banner.clone();
        let rl = result_lbl.clone();
        clean_btn.connect_clicked(move |_| {
            match ipc_client::trigger_clean_now() {
                Ok(res) => {
                    rl.set_text(&format!(
                        "Memory optimization completed — Reclaimed: {} | Compressed: {} | Swap: {} | Pressure: {} → {}",
                        format_kb(res.reclaimed_kb),
                        format_kb(res.compressed_kb),
                        format_kb(res.swap_used_kb),
                        res.pressure_before.as_str(),
                        res.pressure_after.as_str()
                    ));
                    rb.set_visible(true);
                }
                Err(e) => {
                    rl.set_text(&format!("Clean failed: {}", e));
                    rb.set_visible(true);
                }
            }
        });
    }

    // Save Settings handler
    {
        let auto_sw = auto_switch.clone();
        let trig_sc = trigger_scale.clone();
        let rec_sc = recovery_scale.clone();
        let cd_ent = cooldown_entry.clone();
        let int_ent = interval_entry.clone();
        let m_drop = mode_drop.clone();
        let zr_sw = zram_switch.clone();
        let al_drop = algo_drop.clone();
        let zc_sc = zram_cap_scale.clone();
        let fg_sw = fg_switch.clone();
        let de_sw = de_switch.clone();
        let pa_ent = prot_apps_entry.clone();
        let sw_sc = swap_scale.clone();
        let rt_ent = rate_entry.clone();
        let ps_drop = psi_drop.clone();
        let dm = dark_mode.clone();
        let st_lbl = set_status_lbl.clone();

        save_btn.connect_clicked(move |_| {
            let mut cfg = Config::default();
            cfg.auto_optimize = auto_sw.is_active();
            cfg.trigger_threshold_percent = trig_sc.value() as u8;
            cfg.recovery_target_percent = rec_sc.value() as u8;
            cfg.cooldown_secs = cd_ent.text().parse().unwrap_or(30);
            cfg.monitoring_interval_ms = int_ent.text().parse().unwrap_or(2000);
            cfg.mode = match m_drop.selected() {
                1 => OptimizationMode::Balanced,
                2 => OptimizationMode::Aggressive,
                _ => OptimizationMode::Smart,
            };
            cfg.zram_enabled = zr_sw.is_active();
            cfg.zram_algorithm = match al_drop.selected() {
                1 => "zstd",
                2 => "lzo",
                3 => "lzo-rle",
                _ => "lz4",
            }
            .to_string();
            cfg.zram_capacity_percent = zc_sc.value() as u8;
            cfg.protect_foreground = fg_sw.is_active();
            cfg.protect_desktop_env = de_sw.is_active();
            cfg.protected_apps = pa_ent
                .text()
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            cfg.swappiness = sw_sc.value() as u8;
            cfg.reclaim_rate_limit_mb = rt_ent.text().parse().unwrap_or(512);
            cfg.psi_sensitivity = (ps_drop.selected() as u8 + 1).clamp(1, 3);
            cfg.dark_theme = *dm.borrow();
            cfg.clamp_safe();

            match ipc_client::save_config(&cfg) {
                Ok(_) => st_lbl.set_text("Settings saved and applied to daemon."),
                Err(e) => {
                    let _ = cfg.save_to_file(&Config::default_config_path());
                    st_lbl.set_text(&format!("Saved locally (daemon offline: {})", e));
                }
            }
        });
    }

    // Apply ZRAM handler
    {
        let al_drop = algo_drop.clone();
        let zc_sc = zram_cap_scale.clone();
        let force_chk = zram_force_chk.clone();
        let st_lbl = set_status_lbl.clone();
        apply_zram_btn.connect_clicked(move |_| {
            let algo = match al_drop.selected() {
                1 => "zstd",
                2 => "lzo",
                3 => "lzo-rle",
                _ => "lz4",
            };
            let total_mb = ipc_client::fetch_status()
                .map(|s| s.snapshot.mem.total_kb / 1024)
                .unwrap_or(8192);
            let size_mb = (total_mb * (zc_sc.value() as u64)) / 100;
            match ipc_client::setup_zram(size_mb.max(256), algo, force_chk.is_active()) {
                Ok(msg) => st_lbl.set_text(&msg),
                Err(e) => st_lbl.set_text(&format!("ZRAM setup: {}", e)),
            }
        });
    }

    // Emergency Disable handler
    {
        let st_lbl = set_status_lbl.clone();
        let auto_sw = auto_switch.clone();
        emerg_btn.connect_clicked(move |_| {
            let _ = ipc_client::emergency_disable();
            auto_sw.set_active(false);
            st_lbl.set_text("Emergency Disable activated.");
        });
    }

    // Stop & Exit handler in Settings
    {
        let app_c = app.clone();
        stop_app_btn.connect_clicked(move |_| {
            stop_daemon_and_exit(&app_c);
        });
    }

    // Periodic UI refresh timer (2 seconds)
    let latest_procs: Rc<RefCell<Vec<ProcessInfo>>> = Rc::new(RefCell::new(Vec::new()));
    let cpu_mon = Rc::new(RefCell::new(cpu_monitor::CpuMonitor::new()));
    let icon_resolver = Rc::new(RefCell::new(app_icons::IconResolver::new()));
    let expanded_groups: Rc<RefCell<HashSet<String>>> = Rc::new(RefCell::new(HashSet::new()));
    let last_crit_notif = Rc::new(RefCell::new(0u64));
    let tray_for_timer = tray_handle.clone();
    let refresh_ui = {
        let daemon_lbl = daemon_lbl.clone();
        let pressure_pill = pressure_pill.clone();
        let ram_headline = ram_headline.clone();
        let ram_bar = ram_bar.clone();
        let avail_val = avail_val.clone();
        let compr_val = compr_val.clone();
        let swap_val = swap_val.clone();
        let pressure_val = pressure_val.clone();
        let cpu_mon = cpu_mon.clone();
        let cpu_headline = cpu_headline.clone();
        let cpu_bar = cpu_bar.clone();
        let cpu_load_val = cpu_load_val.clone();
        let cpu_cores_val = cpu_cores_val.clone();
        let cpu_temp_val = cpu_temp_val.clone();
        let cpu_model_val = cpu_model_val.clone();
        let icon_resolver = icon_resolver.clone();
        let expanded_groups = expanded_groups.clone();
        let auto_status_lbl = auto_status_lbl.clone();
        let auto_detail_lbl = auto_detail_lbl.clone();
        let graph_state = graph_state.clone();
        let graph_area = graph_area.clone();
        let eng_psi_lbl = eng_psi_lbl.clone();
        let eng_zram_lbl = eng_zram_lbl.clone();
        let eng_swap_lbl = eng_swap_lbl.clone();
        let eng_caps_lbl = eng_caps_lbl.clone();
        let hist_list = hist_list.clone();
        let proc_list = proc_list.clone();
        let search_entry = search_entry.clone();
        let filter_drop = filter_drop.clone();
        let sort_drop = sort_drop.clone();
        let latest_procs = latest_procs.clone();
        let stack = stack.clone();

        move || {
            let cpu = cpu_mon.borrow_mut().sample();
            cpu_headline.set_text(&format!("{:.1} %", cpu.usage_percent));
            cpu_bar.set_fraction((cpu.usage_percent / 100.0).clamp(0.0, 1.0));
            cpu_load_val.set_text(&cpu.load_avg);
            cpu_cores_val.set_text(&format!("{} threads", cpu.cores));
            cpu_temp_val.set_text(
                &cpu.temp_c
                    .map(|t| format!("{} °C", t))
                    .unwrap_or_else(|| "—".to_string()),
            );
            cpu_model_val.set_text(&cpu.model);

            match ipc_client::fetch_status() {
                Ok(st) => {
                    daemon_lbl.set_text("Daemon Connected");
                    let s = &st.snapshot;
                    let used_pct = s.mem.used_percent();
                    ram_headline.set_text(&format!(
                        "{} / {}  ({:.1}%)",
                        format_kb(s.mem.used_kb()),
                        format_kb(s.mem.total_kb),
                        used_pct
                    ));
                    ram_bar.set_fraction((used_pct / 100.0).clamp(0.0, 1.0));
                    avail_val.set_text(&format_kb(s.mem.available_kb));
                    compr_val.set_text(&format_bytes(s.zram.orig_data_size));
                    swap_val.set_text(&format_kb(s.mem.swap_used_kb()));
                    pressure_val.set_text(s.pressure.as_str());

                    pressure_pill.remove_css_class("pill-normal");
                    pressure_pill.remove_css_class("pill-elevated");
                    pressure_pill.remove_css_class("pill-critical");
                    match s.pressure {
                        MemoryPressureLevel::Normal => {
                            pressure_pill.set_text("● NORMAL");
                            pressure_pill.add_css_class("pill-normal");
                        }
                        MemoryPressureLevel::Elevated => {
                            pressure_pill.set_text("● ELEVATED");
                            pressure_pill.add_css_class("pill-elevated");
                        }
                        MemoryPressureLevel::Critical => {
                            pressure_pill.set_text("● CRITICAL");
                            pressure_pill.add_css_class("pill-critical");
                            let now = now_secs();
                            let mut last = last_crit_notif.borrow_mut();
                            if now.saturating_sub(*last) >= 300 {
                                *last = now;
                                tray::send_notification(
                                    tray_for_timer.as_ref().as_ref(),
                                    "Critical Memory — Lele RAM",
                                    "RAM usage is high. Click this notification to open the GUI.",
                                );
                            }
                        }
                    }

                    let total_kb = s.mem.total_kb.max(1) as f64;
                    let avail_pct = (s.mem.available_kb as f64 / total_kb) * 100.0;
                    let compr_pct = ((s.zram.compr_data_size / 1024) as f64 / total_kb) * 100.0;
                    let swap_pct = if s.mem.swap_total_kb > 0 {
                        (s.mem.swap_used_kb() as f64 / s.mem.swap_total_kb as f64) * 100.0
                    } else {
                        0.0
                    };
                    graph_state.borrow_mut().push(GraphPoint {
                        used_pct,
                        avail_pct,
                        compr_pct,
                        swap_pct,
                    });
                    graph_area.queue_draw();

                    auto_status_lbl.set_text(&format!(
                        "{} · Action: {}",
                        if st.engine.auto_enabled {
                            "Enabled"
                        } else {
                            "Disabled"
                        },
                        st.engine.current_action
                    ));
                    auto_detail_lbl.set_text(&format!(
                        "Last: {} · Next eligible: {} · Total runs: {}",
                        format_rel_time(st.engine.last_optimization_secs),
                        if st.engine.next_eligible_secs <= s.timestamp_secs {
                            "Ready".to_string()
                        } else {
                            format_rel_time(st.engine.next_eligible_secs)
                        },
                        st.engine.total_optimizations
                    ));

                    // Update Engine Page
                    if s.psi.available {
                        eng_psi_lbl.set_text(&format!(
                            "PSI Memory — some: avg10={:.2}% avg60={:.2}% | full: avg10={:.2}% avg60={:.2}%",
                            s.psi.some_avg10, s.psi.some_avg60, s.psi.full_avg10, s.psi.full_avg60
                        ));
                    } else {
                        eng_psi_lbl.set_text("PSI Memory: Unavailable (kernel CONFIG_PSI disabled)");
                    }

                    if s.zram.present {
                        eng_zram_lbl.set_text(&format!(
                            "ZRAM ({}, {}) — Orig: {} | Compr: {} | Ratio: {:.2}x | Savings: {}",
                            s.zram.device_name,
                            s.zram.algorithm,
                            format_bytes(s.zram.orig_data_size),
                            format_bytes(s.zram.compr_data_size),
                            s.zram.compression_ratio(),
                            format_bytes(s.zram.savings_bytes())
                        ));
                    } else {
                        eng_zram_lbl.set_text("ZRAM: No active ZRAM device detected");
                    }

                    eng_swap_lbl.set_text(&format!(
                        "Swap Activity: {:.1} pages/s in, {:.1} pages/s out{}",
                        s.pswpin_rate,
                        s.pswpout_rate,
                        if s.swap_thrashing {
                            " [THRASHING DETECTED]"
                        } else {
                            ""
                        }
                    ));

                    let c = &st.caps;
                    eng_caps_lbl.set_text(&format!(
                        "Capabilities — PSI: {} | ZRAM: {} | cgroup v2: {} | memory.reclaim: {} | Privileged Helper: {}",
                        yes_no(c.psi_available),
                        yes_no(c.zram_module_available),
                        yes_no(c.cgroup_v2),
                        yes_no(c.memory_reclaim_supported),
                        yes_no(c.helper_available)
                    ));
                }
                Err(_) => {
                    daemon_lbl.set_text("Daemon Offline (start lele-ramd)");
                }
            }

            let visible = stack.visible_child_name().map(|s| s.to_string());
            if visible.as_deref() == Some("engine") {
                if let Ok(hist) = ipc_client::fetch_history() {
                    clear_listbox(&hist_list);
                    for entry in hist.iter().rev().take(40) {
                        let row_lbl = Label::new(Some(&format!(
                            "{} — {}",
                            format_rel_time(entry.timestamp_secs),
                            entry.message
                        )));
                        row_lbl.set_halign(Align::Start);
                        row_lbl.set_margin_top(4);
                        row_lbl.set_margin_bottom(4);
                        row_lbl.set_margin_start(6);
                        hist_list.append(&row_lbl);
                    }
                }
            }

            if visible.as_deref() == Some("processes") {
                if let Ok(procs) = ipc_client::fetch_processes() {
                    *latest_procs.borrow_mut() = procs;
                    populate_process_list(
                        &proc_list,
                        &latest_procs.borrow(),
                        &search_entry.text(),
                        filter_drop.selected(),
                        sort_drop.selected(),
                        &icon_resolver,
                        &expanded_groups,
                    );
                }
            }
        }
    };

    // Immediate filter/sort/search refresh for Processes
    {
        let lp = latest_procs.clone();
        let pl = proc_list.clone();
        let se = search_entry.clone();
        let fd = filter_drop.clone();
        let sd = sort_drop.clone();
        let ir = icon_resolver.clone();
        let eg = expanded_groups.clone();
        let trigger_proc_refresh = Rc::new(move || {
            populate_process_list(&pl, &lp.borrow(), &se.text(), fd.selected(), sd.selected(), &ir, &eg);
        });
        let t1 = trigger_proc_refresh.clone();
        search_entry.connect_search_changed(move |_| t1());
        let t2 = trigger_proc_refresh.clone();
        filter_drop.connect_selected_notify(move |_| t2());
        let t3 = trigger_proc_refresh.clone();
        sort_drop.connect_selected_notify(move |_| t3());
    }

    refresh_ui();
    glib::timeout_add_local(std::time::Duration::from_secs(2), move || {
        refresh_ui();
        glib::ControlFlow::Continue
    });

    window.set_child(Some(&root));
    window.present();
}

fn make_stat_col(parent: &GtkBox, title: &str) -> Label {
    let col = GtkBox::new(Orientation::Vertical, 2);
    let t = Label::new(Some(title));
    t.add_css_class("muted");
    t.set_halign(Align::Start);
    let v = Label::new(Some("—"));
    v.add_css_class("mono-val");
    v.set_halign(Align::Start);
    col.append(&t);
    col.append(&v);
    parent.append(&col);
    v
}

fn make_setting_row(label: &str, widget: &impl IsA<gtk4::Widget>) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 12);
    let lbl = Label::new(Some(label));
    lbl.set_hexpand(true);
    lbl.set_halign(Align::Start);
    row.append(&lbl);
    row.append(widget);
    row
}

fn clear_listbox(lb: &ListBox) {
    while let Some(child) = lb.first_child() {
        lb.remove(&child);
    }
}

struct ProcessGroup {
    name: String,
    items: Vec<ProcessInfo>,
    total_rss_kb: u64,
    total_cpu: f64,
    min_pid: u32,
    category: ProcessCategory,
    priority: ProcessPriority,
}

fn populate_process_list(
    lb: &ListBox,
    procs: &[ProcessInfo],
    query: &str,
    filter_idx: u32,
    sort_idx: u32,
    icon_resolver: &Rc<RefCell<app_icons::IconResolver>>,
    expanded_groups: &Rc<RefCell<HashSet<String>>>,
) {
    clear_listbox(lb);
    let q = query.trim().to_ascii_lowercase();
    let mut grouped: BTreeMap<String, ProcessGroup> = BTreeMap::new();

    for p in procs {
        if !q.is_empty() && !p.name.to_ascii_lowercase().contains(&q) {
            continue;
        }
        let matches_filter = match filter_idx {
            1 => p.category == ProcessCategory::Active,
            2 => p.category == ProcessCategory::Background,
            3 => p.category == ProcessCategory::Idle,
            4 => p.category == ProcessCategory::Protected,
            _ => true,
        };
        if !matches_filter {
            continue;
        }

        let entry = grouped
            .entry(p.name.clone())
            .or_insert_with(|| ProcessGroup {
                name: p.name.clone(),
                items: Vec::new(),
                total_rss_kb: 0,
                total_cpu: 0.0,
                min_pid: p.pid,
                category: p.category,
                priority: p.priority,
            });
        entry.total_rss_kb = entry.total_rss_kb.saturating_add(p.rss_kb);
        entry.total_cpu += p.cpu_percent;
        if p.pid < entry.min_pid {
            entry.min_pid = p.pid;
        }
        if p.category == ProcessCategory::Protected || p.category == ProcessCategory::Active {
            entry.category = p.category;
        }
        if p.priority == ProcessPriority::Protected {
            entry.priority = ProcessPriority::Protected;
        }
        entry.items.push(p.clone());
    }

    let mut groups: Vec<ProcessGroup> = grouped.into_values().collect();
    match sort_idx {
        1 => groups.sort_by(|a, b| {
            b.total_cpu
                .partial_cmp(&a.total_cpu)
                .unwrap_or(std::cmp::Ordering::Equal)
        }),
        2 => groups.sort_by_key(|g| g.min_pid),
        3 => groups.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())),
        _ => groups.sort_by(|a, b| b.total_rss_kb.cmp(&a.total_rss_kb)),
    }

    let mut resolver = icon_resolver.borrow_mut();

    for mut g in groups.into_iter().take(60) {
        g.items.sort_by(|a, b| b.rss_kb.cmp(&a.rss_kb));

        let group_box = GtkBox::new(Orientation::Vertical, 4);
        group_box.set_margin_top(6);
        group_box.set_margin_bottom(6);
        group_box.set_margin_start(8);
        group_box.set_margin_end(8);

        let header = GtkBox::new(Orientation::Horizontal, 10);

        let icon_name = resolver.resolve(&g.name);
        let icon_img = if icon_name.starts_with('/') {
            gtk4::Image::from_file(&icon_name)
        } else {
            gtk4::Image::from_icon_name(&icon_name)
        };
        icon_img.set_pixel_size(24);
        icon_img.set_valign(Align::Center);

        let title_str = if g.items.len() > 1 {
            format!("{} ({} procs)", g.name, g.items.len())
        } else {
            format!("{} (PID {})", g.name, g.min_pid)
        };
        let name_lbl = Label::new(Some(&title_str));
        name_lbl.set_hexpand(true);
        name_lbl.set_halign(Align::Start);

        let mem_lbl = Label::new(Some(&format_kb(g.total_rss_kb)));
        mem_lbl.add_css_class("mono-val");
        mem_lbl.set_width_chars(10);

        let cpu_lbl = Label::new(Some(&format!("{:.1}%", g.total_cpu)));
        cpu_lbl.add_css_class("mono-val");
        cpu_lbl.set_width_chars(7);

        let state_lbl = Label::new(Some(g.category.as_str()));
        state_lbl.set_width_chars(11);

        let prio_drop = DropDown::from_strings(&["Protected", "High", "Normal", "Low"]);
        prio_drop.set_selected(match g.priority {
            ProcessPriority::Protected => 0,
            ProcessPriority::High => 1,
            ProcessPriority::Normal => 2,
            ProcessPriority::Low => 3,
        });
        let pname_prio = g.name.clone();
        prio_drop.connect_selected_notify(move |dd| {
            let prio = match dd.selected() {
                0 => ProcessPriority::Protected,
                1 => ProcessPriority::High,
                3 => ProcessPriority::Low,
                _ => ProcessPriority::Normal,
            };
            let _ = ipc_client::set_process_priority(&pname_prio, prio);
        });

        let is_prot = g.priority == ProcessPriority::Protected;
        let prot_btn = Button::with_label(if is_prot { "Unprotect" } else { "Protect" });
        let pname_prot = g.name.clone();
        prot_btn.connect_clicked(move |_| {
            let _ = ipc_client::protect_app(&pname_prot, !is_prot);
        });

        let pkill_btn = Button::with_label("pkill");
        pkill_btn.add_css_class("danger-btn");
        pkill_btn.set_tooltip_text(Some(&format!("Terminate all '{}' processes (pkill -x)", g.name)));
        let pname_kill = g.name.clone();
        let pids_kill: Vec<u32> = g.items.iter().map(|p| p.pid).collect();
        pkill_btn.connect_clicked(move |b| {
            let ok = std::process::Command::new("pkill")
                .args(["-x", &pname_kill])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !ok {
                for pid in &pids_kill {
                    let _ = std::process::Command::new("kill")
                        .args(["-TERM", &pid.to_string()])
                        .status();
                }
            }
            b.set_sensitive(false);
        });

        header.append(&icon_img);
        header.append(&name_lbl);
        header.append(&mem_lbl);
        header.append(&cpu_lbl);
        header.append(&state_lbl);
        header.append(&prio_drop);
        header.append(&prot_btn);
        header.append(&pkill_btn);
        group_box.append(&header);

        // Expandable per-PID details
        let exp_label = if g.items.len() > 1 {
            format!("Show {} PIDs", g.items.len())
        } else {
            format!("PID {} details", g.min_pid)
        };
        let exp = gtk4::Expander::new(Some(&exp_label));
        exp.set_margin_start(34);
        let is_open = expanded_groups.borrow().contains(&g.name);
        exp.set_expanded(is_open);

        let eg_c = expanded_groups.clone();
        let gname_c = g.name.clone();
        exp.connect_expanded_notify(move |e| {
            let mut set = eg_c.borrow_mut();
            if e.is_expanded() {
                set.insert(gname_c.clone());
            } else {
                set.remove(&gname_c);
            }
        });

        let sub_box = GtkBox::new(Orientation::Vertical, 4);
        sub_box.set_margin_top(4);
        for p in &g.items {
            let prow = GtkBox::new(Orientation::Horizontal, 10);
            let pid_lbl = Label::new(Some(&format!("PID {}", p.pid)));
            pid_lbl.add_css_class("muted");
            pid_lbl.set_hexpand(true);
            pid_lbl.set_halign(Align::Start);

            let pmem = Label::new(Some(&format_kb(p.rss_kb)));
            pmem.add_css_class("mono-val");
            pmem.set_width_chars(10);

            let pcpu = Label::new(Some(&format!("{:.1}%", p.cpu_percent)));
            pcpu.add_css_class("mono-val");
            pcpu.set_width_chars(7);

            let pcat = Label::new(Some(p.category.as_str()));
            pcat.add_css_class("muted");
            pcat.set_width_chars(11);

            let kill_pid_btn = Button::with_label("Kill PID");
            kill_pid_btn.add_css_class("danger-btn");
            let pid_num = p.pid;
            kill_pid_btn.connect_clicked(move |b| {
                let _ = std::process::Command::new("kill")
                    .args(["-TERM", &pid_num.to_string()])
                    .status();
                b.set_sensitive(false);
            });

            prow.append(&pid_lbl);
            prow.append(&pmem);
            prow.append(&pcpu);
            prow.append(&pcat);
            prow.append(&kill_pid_btn);
            sub_box.append(&prow);
        }
        exp.set_child(Some(&sub_box));
        group_box.append(&exp);

        lb.append(&group_box);
    }
}

fn show_tray_fallback_menu(app: &Application, main_win: &ApplicationWindow) {
    let menu_win = gtk4::Window::builder()
        .application(app)
        .title("Lele RAM Menu")
        .decorated(false)
        .resizable(false)
        .default_width(220)
        .build();
    let vbox = GtkBox::new(Orientation::Vertical, 4);
    vbox.add_css_class("card");

    let open_btn = Button::with_label("Open Lele RAM");
    let mw = menu_win.clone();
    let main_c = main_win.clone();
    open_btn.connect_clicked(move |_| {
        main_c.set_visible(true);
        main_c.present();
        mw.close();
    });

    let clean_btn = Button::with_label("Clean RAM Now");
    let mw = menu_win.clone();
    clean_btn.connect_clicked(move |_| {
        let _ = ipc_client::trigger_clean_now();
        mw.close();
    });

    let auto_on = ipc_client::fetch_config()
        .map(|c| c.auto_optimize)
        .unwrap_or(true);
    let auto_btn = Button::with_label(if auto_on {
        "✓ Auto-Optimization"
    } else {
        "  Auto-Optimization"
    });
    let mw = menu_win.clone();
    auto_btn.connect_clicked(move |_| {
        let next = ipc_client::fetch_config()
            .map(|c| !c.auto_optimize)
            .unwrap_or(false);
        let _ = ipc_client::set_auto_opt(next);
        mw.close();
    });

    let startup_on = tray::is_autostart_enabled();
    let startup_btn = Button::with_label(if startup_on {
        "✓ Open on Startup"
    } else {
        "  Open on Startup"
    });
    let mw = menu_win.clone();
    startup_btn.connect_clicked(move |_| {
        tray::set_autostart_enabled(!tray::is_autostart_enabled());
        mw.close();
    });

    let stop_btn = Button::with_label("Stop & Exit");
    stop_btn.add_css_class("danger-btn");
    let mw = menu_win.clone();
    let app_c = app.clone();
    stop_btn.connect_clicked(move |_| {
        mw.close();
        stop_daemon_and_exit(&app_c);
    });

    let close_btn = Button::with_label("Close Menu");
    let mw = menu_win.clone();
    close_btn.connect_clicked(move |_| mw.close());

    for b in [
        &open_btn,
        &clean_btn,
        &auto_btn,
        &startup_btn,
        &stop_btn,
        &close_btn,
    ] {
        vbox.append(b);
    }

    menu_win.set_child(Some(&vbox));
    menu_win.present();
}

fn stop_daemon_and_exit(app: &Application) {
    let _ = ipc_client::shutdown_daemon();
    let _ = std::process::Command::new("pkill")
        .args(["-TERM", "-x", "lele-ramd"])
        .status();
    let _ = std::process::Command::new("killall")
        .args(["-q", "lele-ramd"])
        .status();
    app.quit();
    let _ = std::process::Command::new("pkill")
        .args(["-x", "lele-ram"])
        .status();
    std::process::exit(0);
}

fn apply_theme(provider: &gtk4::CssProvider, dark: bool) {
    if let Some(settings) = gtk4::Settings::default() {
        settings.set_gtk_application_prefer_dark_theme(dark);
    }
    provider.load_from_data(if dark { DARK_CSS } else { LIGHT_CSS });
}

fn yes_no(b: bool) -> &'static str {
    if b { "Yes" } else { "No" }
}

fn build_disk_doctor_page() -> ScrolledWindow {
    let scroll = ScrolledWindow::new();
    let root_box = GtkBox::new(Orientation::Vertical, 12);
    root_box.set_margin_top(16);
    root_box.set_margin_bottom(16);
    root_box.set_margin_start(18);
    root_box.set_margin_end(18);

    // Header & Action Card
    let hdr_card = GtkBox::new(Orientation::Vertical, 10);
    hdr_card.add_css_class("card");

    let top_row = GtkBox::new(Orientation::Horizontal, 10);
    let title_col = GtkBox::new(Orientation::Vertical, 2);
    title_col.set_hexpand(true);
    let title_lbl = Label::new(Some("DISK DOCTOR — STORAGE HEALTH & S.M.A.R.T."));
    title_lbl.add_css_class("card-title");
    title_lbl.set_halign(Align::Start);
    let status_lbl = Label::new(Some("Scanning physical drives..."));
    status_lbl.add_css_class("muted");
    status_lbl.set_halign(Align::Start);
    status_lbl.set_wrap(true);
    title_col.append(&title_lbl);
    title_col.append(&status_lbl);

    let refresh_btn = Button::with_label("Refresh");
    let scan_btn = Button::with_label("Scan S.M.A.R.T. (Admin)");
    scan_btn.add_css_class("primary-clean-btn");
    let export_btn = Button::with_label("Export Report");

    top_row.append(&title_col);
    top_row.append(&refresh_btn);
    top_row.append(&export_btn);
    top_row.append(&scan_btn);
    hdr_card.append(&top_row);

    // Summary Metrics Row
    let sum_row = GtkBox::new(Orientation::Horizontal, 24);
    sum_row.set_homogeneous(true);
    let sum_drives = make_stat_col(&sum_row, "Drives Detected");
    let sum_health = make_stat_col(&sum_row, "Lowest Health");
    let sum_temp = make_stat_col(&sum_row, "Hottest Drive");
    let sum_cap = make_stat_col(&sum_row, "Total Capacity");
    hdr_card.append(&sum_row);

    root_box.append(&hdr_card);

    let disks_box = GtkBox::new(Orientation::Vertical, 12);
    root_box.append(&disks_box);

    let state: Rc<RefCell<Vec<disk_doctor::DiskInfo>>> =
        Rc::new(RefCell::new(disk_doctor::discover_disks()));

    let update_ui = {
        let state_c = state.clone();
        let disks_box_c = disks_box.clone();
        let status_c = status_lbl.clone();
        let s_drives = sum_drives.clone();
        let s_health = sum_health.clone();
        let s_temp = sum_temp.clone();
        let s_cap = sum_cap.clone();
        Rc::new(move || {
            let disks = state_c.borrow();
            s_drives.set_text(&format!("{}", disks.len()));
            let total_bytes: u64 = disks.iter().map(|d| d.size_bytes).sum();
            s_cap.set_text(&disk_doctor::format_tb_gb(total_bytes));

            let min_h = disks.iter().filter_map(|d| d.health_percent).min();
            s_health.set_text(&min_h.map(|h| format!("{} %", h)).unwrap_or_else(|| "—".into()));

            let max_t = disks.iter().filter_map(|d| d.temperature_c).max();
            s_temp.set_text(&max_t.map(|t| format!("{} °C", t)).unwrap_or_else(|| "—".into()));

            let any_scanned = disks.iter().any(|d| d.smart_scanned);
            if let Some(err) = disks.iter().find_map(|d| d.smart_error.clone()) {
                status_c.set_text(&format!("S.M.A.R.T. scan error: {}", err));
            } else if any_scanned {
                status_c.set_text(&format!(
                    "{} drive(s) — S.M.A.R.T. diagnostics active",
                    disks.len()
                ));
            } else {
                status_c.set_text(&format!(
                    "{} drive(s) detected — Click \"Scan S.M.A.R.T. (Admin)\" for health, temperature & wear details",
                    disks.len()
                ));
            }

            render_disk_cards(&disks_box_c, &disks, &status_c);
        })
    };

    update_ui();

    // Refresh button
    {
        let state_c = state.clone();
        let upd = update_ui.clone();
        refresh_btn.connect_clicked(move |_| {
            let fresh = disk_doctor::discover_disks();
            let prev = state_c.borrow().clone();
            let merged: Vec<disk_doctor::DiskInfo> = fresh
                .into_iter()
                .map(|mut d| {
                    if let Some(old) = prev.iter().find(|o| o.device == d.device && o.smart_scanned)
                    {
                        d.temperature_c = old.temperature_c;
                        d.highest_temp_c = old.highest_temp_c;
                        d.health_percent = old.health_percent;
                        d.performance_percent = old.performance_percent;
                        d.power_on_hours = old.power_on_hours;
                        d.power_cycles = old.power_cycles;
                        d.est_lifetime_days = old.est_lifetime_days;
                        d.est_lifetime_more_than_1000 = old.est_lifetime_more_than_1000;
                        d.total_written_bytes = old.total_written_bytes;
                        d.total_read_bytes = old.total_read_bytes;
                        d.smart_passed = old.smart_passed;
                        d.status_lines = old.status_lines.clone();
                        d.smart_attrs = old.smart_attrs.clone();
                        d.smart_scanned = true;
                    }
                    d
                })
                .collect();
            *state_c.borrow_mut() = merged;
            upd();
        });
    }

    // Scan S.M.A.R.T. (Admin) button — runs in background thread so UI stays responsive
    {
        let state_c = state.clone();
        let upd = update_ui.clone();
        let status_c = status_lbl.clone();
        let btn_c = scan_btn.clone();
        scan_btn.connect_clicked(move |_| {
            btn_c.set_sensitive(false);
            status_c.set_text("Running S.M.A.R.T. scan (waiting for authentication if prompted)...");
            let current = disk_doctor::discover_disks();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let scanned = disk_doctor::scan_smart_all(current);
                let _ = tx.send(scanned);
            });

            let state_cb = state_c.clone();
            let upd_cb = upd.clone();
            let btn_cb = btn_c.clone();
            glib::timeout_add_local(std::time::Duration::from_millis(120), move || {
                if let Ok(scanned) = rx.try_recv() {
                    *state_cb.borrow_mut() = scanned;
                    upd_cb();
                    btn_cb.set_sensitive(true);
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
        });
    }

    // Export Report button
    {
        let state_c = state.clone();
        let status_c = status_lbl.clone();
        export_btn.connect_clicked(move |_| {
            let report = disk_doctor::generate_text_report(&state_c.borrow());
            let path = std::env::var_os("HOME")
                .map(|h| std::path::PathBuf::from(h).join("lele-disk-report.txt"))
                .unwrap_or_else(|| std::path::PathBuf::from("/tmp/lele-disk-report.txt"));
            match std::fs::write(&path, report) {
                Ok(_) => status_c.set_text(&format!("Report saved to {}", path.display())),
                Err(e) => status_c.set_text(&format!("Failed to export report: {}", e)),
            }
        });
    }

    scroll.set_child(Some(&root_box));
    scroll
}

fn render_disk_cards(container: &GtkBox, disks: &[disk_doctor::DiskInfo], status_lbl: &Label) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }

    if disks.is_empty() {
        let empty_card = GtkBox::new(Orientation::Vertical, 6);
        empty_card.add_css_class("card");
        let lbl = Label::new(Some("No physical disks detected."));
        lbl.add_css_class("muted");
        empty_card.append(&lbl);
        container.append(&empty_card);
        return;
    }

    for d in disks {
        let card = GtkBox::new(Orientation::Vertical, 10);
        card.add_css_class("card");

        // Header row: Device + Model + Media badge + Health pill
        let top = GtkBox::new(Orientation::Horizontal, 10);
        let dev_lbl = Label::new(None);
        dev_lbl.set_markup(&format!("<b>HDD Device {}: {}</b>", d.index, glib::markup_escape_text(&d.device)));
        dev_lbl.set_halign(Align::Start);

        let type_pill = Label::new(Some(&d.media_type));
        type_pill.add_css_class("pill-normal");

        let model_lbl = Label::new(Some(&d.model));
        model_lbl.add_css_class("muted");
        model_lbl.set_hexpand(true);
        model_lbl.set_halign(Align::Start);

        let health_pill = match d.health_percent {
            Some(h) if h >= 80 => {
                let p = Label::new(Some(&format!("{}% PERFECT", h)));
                p.add_css_class("pill-normal");
                p
            }
            Some(h) if h >= 40 => {
                let p = Label::new(Some(&format!("{}% FAIR", h)));
                p.add_css_class("pill-elevated");
                p
            }
            Some(h) => {
                let p = Label::new(Some(&format!("{}% CRITICAL", h)));
                p.add_css_class("pill-critical");
                p
            }
            None => {
                let p = Label::new(Some("NOT SCANNED"));
                p.add_css_class("pill-elevated");
                p
            }
        };

        top.append(&dev_lbl);
        top.append(&type_pill);
        top.append(&model_lbl);
        top.append(&health_pill);
        card.append(&top);

        // Health & Performance bars
        let bars_row = GtkBox::new(Orientation::Horizontal, 16);
        bars_row.set_homogeneous(true);

        let h_col = GtkBox::new(Orientation::Vertical, 4);
        let h_lbl = Label::new(Some(&format!(
            "Health: {}",
            d.health_percent
                .map(|h| format!("{} %", h))
                .unwrap_or_else(|| "—".into())
        )));
        h_lbl.add_css_class("muted");
        h_lbl.set_halign(Align::Start);
        let h_bar = ProgressBar::new();
        h_bar.set_fraction(d.health_percent.unwrap_or(0) as f64 / 100.0);
        h_col.append(&h_lbl);
        h_col.append(&h_bar);

        let p_col = GtkBox::new(Orientation::Vertical, 4);
        let p_lbl = Label::new(Some(&format!(
            "Performance: {}",
            d.performance_percent
                .map(|p| format!("{} %", p))
                .unwrap_or_else(|| "—".into())
        )));
        p_lbl.add_css_class("muted");
        p_lbl.set_halign(Align::Start);
        let p_bar = ProgressBar::new();
        p_bar.set_fraction(d.performance_percent.unwrap_or(0) as f64 / 100.0);
        p_col.append(&p_lbl);
        p_col.append(&p_bar);

        bars_row.append(&h_col);
        bars_row.append(&p_col);
        card.append(&bars_row);

        // Key-Value Grids (HDSentinel fields)
        let grid1 = GtkBox::new(Orientation::Horizontal, 18);
        grid1.set_homogeneous(true);
        make_stat_col(&grid1, "Model ID").set_text(&d.model);
        make_stat_col(&grid1, "Serial No").set_text(&d.serial);
        make_stat_col(&grid1, "Firmware Revision").set_text(&d.revision);
        make_stat_col(&grid1, "Size").set_text(&d.format_size_human());
        card.append(&grid1);

        let grid2 = GtkBox::new(Orientation::Horizontal, 18);
        grid2.set_homogeneous(true);
        make_stat_col(&grid2, "Interface").set_text(&d.interface);
        let temp_txt = match (d.temperature_c, d.highest_temp_c) {
            (Some(t), Some(ht)) => format!("{} °C (Max {} °C)", t, ht),
            (Some(t), None) => format!("{} °C", t),
            _ => "—".to_string(),
        };
        make_stat_col(&grid2, "Temperature").set_text(&temp_txt);
        make_stat_col(&grid2, "Power On Time").set_text(&d.format_power_on_time());
        make_stat_col(&grid2, "Est. Lifetime").set_text(&d.format_est_lifetime());
        card.append(&grid2);

        let grid3 = GtkBox::new(Orientation::Horizontal, 18);
        grid3.set_homogeneous(true);
        let written_txt = d
            .total_written_bytes
            .map(disk_doctor::format_tb_gb)
            .unwrap_or_else(|| "—".to_string());
        make_stat_col(&grid3, "Total Written (SMART)").set_text(&written_txt);
        let cycles_txt = d
            .power_cycles
            .map(|c| c.to_string())
            .unwrap_or_else(|| "—".to_string());
        make_stat_col(&grid3, "Power Cycles").set_text(&cycles_txt);
        make_stat_col(&grid3, "Session I/O Read")
            .set_text(&disk_doctor::format_tb_gb(d.io_read_bytes));
        make_stat_col(&grid3, "Session I/O Write")
            .set_text(&disk_doctor::format_tb_gb(d.io_write_bytes));
        card.append(&grid3);

        // Diagnostic Verdict
        let verdict_box = GtkBox::new(Orientation::Vertical, 2);
        for line in &d.status_lines {
            let l = Label::new(Some(line));
            l.add_css_class("muted");
            l.set_halign(Align::Start);
            l.set_wrap(true);
            verdict_box.append(&l);
        }
        card.append(&verdict_box);

        // Self-test action row
        let act_row = GtkBox::new(Orientation::Horizontal, 10);
        let selftest_btn = Button::with_label("Run Short Self-Test (Admin)");
        let dev_c = d.device.clone();
        let st_lbl = status_lbl.clone();
        selftest_btn.connect_clicked(move |b| {
            b.set_sensitive(false);
            st_lbl.set_text(&format!("Starting short S.M.A.R.T. self-test on {}...", dev_c));
            let dev_bg = dev_c.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let res = disk_doctor::run_short_selftest(&dev_bg);
                let _ = tx.send(res);
            });
            let st_cb = st_lbl.clone();
            let b_cb = b.clone();
            glib::timeout_add_local(std::time::Duration::from_millis(120), move || {
                if let Ok(res) = rx.try_recv() {
                    match res {
                        Ok(msg) => st_cb.set_text(&msg),
                        Err(e) => st_cb.set_text(&format!("Self-test error: {}", e)),
                    }
                    b_cb.set_sensitive(true);
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
        });
        act_row.append(&selftest_btn);
        card.append(&act_row);

        // Partitions Expander
        if !d.partitions.is_empty() {
            let part_exp = gtk4::Expander::new(Some(&format!(
                "Partitions & Mounts ({})",
                d.partitions.len()
            )));
            let p_list = GtkBox::new(Orientation::Vertical, 6);
            p_list.set_margin_top(6);
            for p in &d.partitions {
                let prow = GtkBox::new(Orientation::Horizontal, 12);
                let pname = Label::new(Some(&format!("/dev/{}", p.name)));
                pname.add_css_class("mono-val");
                pname.set_width_chars(12);
                pname.set_halign(Align::Start);

                let pfs = Label::new(Some(if p.fstype.is_empty() {
                    "-"
                } else {
                    &p.fstype
                }));
                pfs.add_css_class("muted");
                pfs.set_width_chars(8);

                let pmnt = Label::new(Some(if p.mountpoint.is_empty() {
                    "(unmounted)"
                } else {
                    &p.mountpoint
                }));
                pmnt.set_hexpand(true);
                pmnt.set_halign(Align::Start);

                let psize = Label::new(Some(&disk_doctor::format_tb_gb(p.size_bytes)));
                psize.add_css_class("mono-val");

                let puse = Label::new(Some(
                    &p.used_percent
                        .map(|u| format!("{}% used", u))
                        .unwrap_or_else(|| "".into()),
                ));
                puse.add_css_class("muted");

                prow.append(&pname);
                prow.append(&pfs);
                prow.append(&pmnt);
                prow.append(&psize);
                prow.append(&puse);
                p_list.append(&prow);
            }
            part_exp.set_child(Some(&p_list));
            card.append(&part_exp);
        }

        // SMART Attributes Table Expander
        if !d.smart_attrs.is_empty() {
            let smart_exp = gtk4::Expander::new(Some(&format!(
                "S.M.A.R.T. Attributes ({})",
                d.smart_attrs.len()
            )));
            let attr_box = GtkBox::new(Orientation::Vertical, 4);
            attr_box.set_margin_top(6);

            let hdr = Label::new(Some(&format!(
                "{:<4} {:<28} {:>5} {:>5} {:>6}  {}",
                "ID#", "ATTRIBUTE", "VAL", "WORST", "THRESH", "RAW VALUE"
            )));
            hdr.add_css_class("mono-val");
            hdr.set_halign(Align::Start);
            attr_box.append(&hdr);

            for a in &d.smart_attrs {
                let row_txt = format!(
                    "{:<4} {:<28} {:>5} {:>5} {:>6}  {}",
                    a.id,
                    a.name.chars().take(28).collect::<String>(),
                    a.value,
                    a.worst,
                    a.thresh,
                    a.raw_value
                );
                let l = Label::new(Some(&row_txt));
                l.add_css_class("mono-val");
                l.set_halign(Align::Start);
                if a.when_failed != "-" {
                    l.add_css_class("pill-critical");
                }
                attr_box.append(&l);
            }
            smart_exp.set_child(Some(&attr_box));
            card.append(&smart_exp);
        }

        container.append(&card);
    }
}
