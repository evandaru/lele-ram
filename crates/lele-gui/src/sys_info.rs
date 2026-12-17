use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, Label, Orientation, Paned, ProgressBar, ScrolledWindow, Spinner,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;

const SECTIONS: &[(&str, &str)] = &[
    ("-- GENERAL --", ""),
    ("Overview & Health", "overview"),
    ("Processor (CPU)", "cpu"),
    ("Memory & RAM", "memory"),
    ("Graphics (GPU)", "gpu"),
    ("Storage & Disks", "storage"),
    ("-- HARDWARE --", ""),
    ("Sensors & Thermal", "sensors"),
    ("Motherboard & BIOS", "motherboard"),
    ("Battery & Power", "battery"),
    ("Display & Monitor", "display"),
    ("PCI Devices", "pci"),
    ("USB Devices", "usb"),
    ("Audio & Bluetooth", "audio"),
    ("-- SYSTEM --", ""),
    ("Network & Wi-Fi", "network"),
    ("OS, Kernel & Modules", "os_kernel"),
    ("Services & Init", "services"),
    ("Security & Mitigations", "security"),
    ("Software & Dev Env", "software"),
    ("Kernel Logs", "logs"),
    ("-- TOOLS --", ""),
    ("Real Benchmark", "benchmark"),
];

fn run_sysinfo(arg1: &str, arg2: &str) -> String {
    crate::run_daemon(&[arg1, arg2])
        .unwrap_or_else(|e| format!("@@CARD\tERROR\nError\tFailed to run lele-ramd: {}", e))
}

fn render_cards(container: &GtkBox, raw: &str) {
    while let Some(c) = container.first_child() {
        container.remove(&c);
    }
    let mut cur_card: Option<GtkBox> = None;

    for line in raw.lines() {
        if let Some(title) = line.strip_prefix("@@CARD\t") {
            let card = GtkBox::new(Orientation::Vertical, 8);
            card.add_css_class("card");
            let lbl = Label::new(Some(title));
            lbl.add_css_class("card-title");
            lbl.set_xalign(0.0);
            card.append(&lbl);
            container.append(&card);
            cur_card = Some(card);
        } else if let Some(rest) = line.strip_prefix("@@BAR\t") {
            let mut it = rest.splitn(3, '\t');
            if let (Some(c0), Some(c1), Some(c2)) = (it.next(), it.next(), it.next()) {
                if let Some(card) = &cur_card {
                    let row = GtkBox::new(Orientation::Horizontal, 10);
                    let kl = Label::new(Some(c0));
                    kl.set_xalign(0.0);
                    kl.set_hexpand(true);
                    let pb = ProgressBar::new();
                    pb.set_fraction(c1.parse::<f64>().unwrap_or(0.0).clamp(0.0, 1.0));
                    pb.set_width_request(150);
                    pb.set_valign(Align::Center);
                    let vl = Label::new(Some(c2));
                    vl.add_css_class("mono-val");
                    row.append(&kl);
                    row.append(&pb);
                    row.append(&vl);
                    card.append(&row);
                }
            }
        } else if let Some(rest) = line.strip_prefix("@@NOTE\t") {
            let mut it = rest.splitn(3, '\t');
            if let (Some(c0), Some(c1), Some(c2)) = (it.next(), it.next(), it.next()) {
                if let Some(card) = &cur_card {
                    let row = GtkBox::new(Orientation::Horizontal, 8);
                    let pill = Label::new(Some(c0));
                    pill.add_css_class(match c0 {
                        "CRITICAL" => "pill-critical",
                        "WARNING" => "pill-elevated",
                        _ => "pill-normal",
                    });
                    let mut m = String::from(c1);
                    m.push_str(": ");
                    m.push_str(c2);
                    let msg = Label::new(Some(&m));
                    msg.set_wrap(true);
                    msg.set_xalign(0.0);
                    msg.set_hexpand(true);
                    row.append(&pill);
                    row.append(&msg);
                    card.append(&row);
                }
            }
        } else if let Some((k, v)) = line.split_once('\t') {
            if let Some(card) = &cur_card {
                let row = GtkBox::new(Orientation::Horizontal, 10);
                let kl = Label::new(Some(k));
                kl.add_css_class("muted");
                kl.set_xalign(0.0);
                kl.set_width_chars(24);
                let vl = Label::new(Some(v));
                vl.add_css_class("mono-val");
                vl.set_xalign(1.0);
                vl.set_hexpand(true);
                vl.set_wrap(true);
                vl.set_selectable(true);
                row.append(&kl);
                row.append(&vl);
                card.append(&row);
            }
        }
    }
}

pub struct SysInfoPage {
    pub root: GtkBox,
    pub on_activate: Rc<dyn Fn()>,
}

pub fn build_sysinfo_page() -> SysInfoPage {
    let root = GtkBox::new(Orientation::Vertical, 10);
    root.set_margin_top(12);
    root.set_margin_bottom(12);
    root.set_margin_start(14);
    root.set_margin_end(14);

    let active_sec = Rc::new(RefCell::new("overview".to_string()));
    let loaded_once = Rc::new(RefCell::new(false));

    // Top Header
    let hdr = GtkBox::new(Orientation::Vertical, 6);
    hdr.add_css_class("card");
    let top_row = GtkBox::new(Orientation::Horizontal, 8);
    let title = Label::new(Some("LINUX SYSTEM INTELLIGENCE"));
    title.add_css_class("card-title");
    title.set_hexpand(true);
    title.set_xalign(0.0);
    let sp = Spinner::new();
    sp.set_visible(false);
    let status_lbl = Label::new(Some("Ready"));
    status_lbl.add_css_class("muted");
    let export_btn = Button::with_label("Export Report (.md)");
    let refresh_btn = Button::with_label("Refresh");
    refresh_btn.add_css_class("primary-clean-btn");
    top_row.append(&title);
    top_row.append(&sp);
    top_row.append(&status_lbl);
    top_row.append(&export_btn);
    top_row.append(&refresh_btn);
    let pbar = ProgressBar::new();
    pbar.set_visible(false);
    hdr.append(&top_row);
    hdr.append(&pbar);
    root.append(&hdr);

    // Paned Sidebar + Content
    let paned = Paned::new(Orientation::Horizontal);
    paned.set_vexpand(true);
    paned.set_position(205);

    let side_sc = ScrolledWindow::new();
    let side_box = GtkBox::new(Orientation::Vertical, 3);
    side_box.add_css_class("card");
    side_sc.set_child(Some(&side_box));

    let content_sc = ScrolledWindow::new();
    content_sc.set_vexpand(true);
    content_sc.set_hexpand(true);
    let content_box = GtkBox::new(Orientation::Vertical, 10);
    content_box.set_margin_start(8);
    content_sc.set_child(Some(&content_box));

    paned.set_start_child(Some(&side_sc));
    paned.set_end_child(Some(&content_sc));
    root.append(&paned);

    let load_sec: Rc<dyn Fn(String)> = {
        let cb = content_box.clone();
        let st = status_lbl.clone();
        let sp_c = sp.clone();
        let pb_c = pbar.clone();
        Rc::new(move |sec: String| {
            sp_c.set_visible(true);
            sp_c.start();
            pb_c.set_visible(true);
            st.set_text("Collecting system data...");
            let (tx, rx) = mpsc::channel();
            let sec_bg = sec.clone();
            std::thread::spawn(move || {
                let _ = tx.send(run_sysinfo("--sysinfo", &sec_bg));
            });
            let cb_in = cb.clone();
            let st_in = st.clone();
            let sp_in = sp_c.clone();
            let pb_in = pb_c.clone();
            crate::poll_ui(
                70,
                Box::new(move || {
                    if let Ok(raw) = rx.try_recv() {
                        sp_in.stop();
                        sp_in.set_visible(false);
                        pb_in.set_visible(false);
                        st_in.set_text("Updated");
                        render_cards(&cb_in, &raw);
                        false
                    } else {
                        pb_in.pulse();
                        true
                    }
                }),
            );
        })
    };

    for &(label, sec) in SECTIONS {
        if sec.is_empty() {
            let hl = Label::new(Some(label));
            hl.add_css_class("card-title");
            hl.set_xalign(0.0);
            hl.set_margin_top(6);
            side_box.append(&hl);
        } else {
            let b = Button::with_label(label);
            b.add_css_class("nav-btn");
            b.set_halign(Align::Fill);
            let ls = load_sec.clone();
            let a_sec = active_sec.clone();
            b.connect_clicked(move |_| {
                *a_sec.borrow_mut() = sec.to_string();
                ls(sec.to_string());
            });
            side_box.append(&b);
        }
    }

    {
        let ls = load_sec.clone();
        let a_sec = active_sec.clone();
        refresh_btn.connect_clicked(move |_| ls(a_sec.borrow().clone()));
    }
    {
        let st = status_lbl.clone();
        export_btn.connect_clicked(move |_| {
            let md = run_sysinfo("--sysinfo-export", "Markdown");
            let path = std::env::var_os("HOME")
                .map(|h| std::path::PathBuf::from(h).join("lele-sysinfo-report.md"))
                .unwrap_or_else(|| std::path::PathBuf::from("/tmp/lele-sysinfo-report.md"));
            match std::fs::write(&path, md) {
                Ok(_) => st.set_text("Report saved to ~/lele-sysinfo-report.md"),
                Err(_) => st.set_text("Failed to export report"),
            }
        });
    }

    let on_activate: Rc<dyn Fn()> = Rc::new(move || {
        if !*loaded_once.borrow() {
            *loaded_once.borrow_mut() = true;
            load_sec("overview".to_string());
        }
    });

    SysInfoPage { root, on_activate }
}
