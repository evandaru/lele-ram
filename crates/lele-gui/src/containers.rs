use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CheckButton, DropDown, Entry, Expander, Label, Orientation,
    ScrolledWindow, StringList, TextView, Window, WrapMode,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RuntimeKind {
    Podman,
    Docker,
}

impl RuntimeKind {
    pub fn bin(&self) -> &'static str {
        match self {
            RuntimeKind::Podman => "podman",
            RuntimeKind::Docker => "docker",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            RuntimeKind::Podman => "Podman",
            RuntimeKind::Docker => "Docker",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ContainerInfo {
    pub id: String,
    pub image: String,
    pub name: String,
    pub state: String,
    pub status: String,
    pub ports: String,
    pub compose_project: String,
    pub compose_dir: String,
    pub cpu_perc: String,
    pub mem_usage: String,
}

#[derive(Clone, Debug)]
pub struct ImageInfo {
    pub repo: String,
    pub tag: String,
    pub id: String,
    pub size: String,
    pub created: String,
}

#[derive(Clone, Debug)]
pub struct NetworkInfo {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub scope: String,
}

#[derive(Clone, Debug)]
pub struct VolumeInfo {
    pub name: String,
    pub driver: String,
    pub mountpoint: String,
}

#[derive(Clone, Debug, Default)]
pub struct ContainerSnapshot {
    pub containers: Vec<ContainerInfo>,
    pub images: Vec<ImageInfo>,
    pub networks: Vec<NetworkInfo>,
    pub volumes: Vec<VolumeInfo>,
    pub system_df: String,
    pub error: Option<String>,
}

pub fn detect_runtimes() -> Vec<RuntimeKind> {
    let mut found = Vec::new();
    for rt in [RuntimeKind::Podman, RuntimeKind::Docker] {
        if Command::new("which")
            .arg(rt.bin())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
        {
            found.push(rt);
        }
    }
    found
}

fn run_cli(bin: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(bin)
        .args(args)
        .output()
        .map_err(|e| format!("Failed to run {}: {}", bin, e))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Err(if err.is_empty() { stdout } else { err })
    }
}

fn extract_label(labels: &str, key: &str) -> String {
    // Handles both `k=v,k2=v2` (Docker) and `map[k:v k2:v2]` (Podman)
    let cleaned = labels
        .strip_prefix("map[")
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(labels);
    let eq_prefix = format!("{}=", key);
    let colon_prefix = format!("{}:", key);
    for token in cleaned.split([',', ' ']) {
        let t = token.trim();
        if let Some(val) = t.strip_prefix(&eq_prefix) {
            return val.to_string();
        }
        if let Some(val) = t.strip_prefix(&colon_prefix) {
            return val.to_string();
        }
    }
    String::new()
}

pub fn fetch_snapshot(rt: RuntimeKind) -> ContainerSnapshot {
    let bin = rt.bin();
    let mut snap = ContainerSnapshot::default();

    // 1. Containers
    match run_cli(
        bin,
        &[
            "ps",
            "-a",
            "--no-trunc=false",
            "--format",
            "{{.ID}}\t{{.Image}}\t{{.Names}}\t{{.State}}\t{{.Status}}\t{{.Ports}}\t{{.Labels}}",
        ],
    ) {
        Ok(out) => {
            let mut has_running = false;
            for line in out.lines().filter(|l| !l.trim().is_empty()) {
                let cols: Vec<&str> = line.splitn(7, '\t').collect();
                if cols.len() < 5 {
                    continue;
                }
                let state = cols[3].trim().to_string();
                if state.eq_ignore_ascii_case("running") {
                    has_running = true;
                }
                let labels = cols.get(6).copied().unwrap_or("");
                snap.containers.push(ContainerInfo {
                    id: cols[0].trim().to_string(),
                    image: cols[1].trim().to_string(),
                    name: cols[2].trim().to_string(),
                    state,
                    status: cols[4].trim().to_string(),
                    ports: cols.get(5).copied().unwrap_or("").trim().to_string(),
                    compose_project: extract_label(labels, "com.docker.compose.project"),
                    compose_dir: extract_label(labels, "com.docker.compose.project.working_dir"),
                    cpu_perc: String::new(),
                    mem_usage: String::new(),
                });
            }

            // Only query stats if there is at least one running container
            if has_running {
                if let Ok(stats_out) = run_cli(
                    bin,
                    &[
                        "stats",
                        "--no-stream",
                        "--format",
                        "{{.ID}}\t{{.CPUPerc}}\t{{.MemUsage}}",
                    ],
                ) {
                    for line in stats_out.lines().filter(|l| !l.trim().is_empty()) {
                        let cols: Vec<&str> = line.splitn(3, '\t').collect();
                        if cols.len() == 3 {
                            let sid = cols[0].trim();
                            for c in &mut snap.containers {
                                if c.id.starts_with(sid) || sid.starts_with(&c.id) {
                                    c.cpu_perc = cols[1].trim().to_string();
                                    c.mem_usage = cols[2].trim().to_string();
                                }
                            }
                        }
                    }
                }
            }
        }
        Err(e) => {
            snap.error = Some(e);
            return snap;
        }
    }

    // 2. Images
    if let Ok(out) = run_cli(
        bin,
        &[
            "images",
            "--format",
            "{{.Repository}}\t{{.Tag}}\t{{.ID}}\t{{.Size}}\t{{.CreatedSince}}",
        ],
    ) {
        for line in out.lines().filter(|l| !l.trim().is_empty()) {
            let cols: Vec<&str> = line.splitn(5, '\t').collect();
            if cols.len() >= 4 {
                snap.images.push(ImageInfo {
                    repo: cols[0].trim().to_string(),
                    tag: cols[1].trim().to_string(),
                    id: cols[2].trim().to_string(),
                    size: cols[3].trim().to_string(),
                    created: cols.get(4).copied().unwrap_or("").trim().to_string(),
                });
            }
        }
    }

    // 3. Networks
    if let Ok(out) = run_cli(
        bin,
        &[
            "network",
            "ls",
            "--format",
            "{{.ID}}\t{{.Name}}\t{{.Driver}}\t{{.Scope}}",
        ],
    ) {
        for line in out.lines().filter(|l| !l.trim().is_empty()) {
            let cols: Vec<&str> = line.splitn(4, '\t').collect();
            if cols.len() >= 3 {
                snap.networks.push(NetworkInfo {
                    id: cols[0].trim().to_string(),
                    name: cols[1].trim().to_string(),
                    driver: cols[2].trim().to_string(),
                    scope: cols.get(3).copied().unwrap_or("").trim().to_string(),
                });
            }
        }
    }

    // 4. Volumes
    if let Ok(out) = run_cli(
        bin,
        &[
            "volume",
            "ls",
            "--format",
            "{{.Name}}\t{{.Driver}}\t{{.Mountpoint}}",
        ],
    ) {
        for line in out.lines().filter(|l| !l.trim().is_empty()) {
            let cols: Vec<&str> = line.splitn(3, '\t').collect();
            if !cols.is_empty() {
                snap.volumes.push(VolumeInfo {
                    name: cols[0].trim().to_string(),
                    driver: cols.get(1).copied().unwrap_or("local").trim().to_string(),
                    mountpoint: cols.get(2).copied().unwrap_or("").trim().to_string(),
                });
            }
        }
    }

    // 5. System df (compact summary)
    if let Ok(out) = run_cli(bin, &["system", "df"]) {
        snap.system_df = out.trim().to_string();
    }

    snap
}

fn spawn_bg<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    on_done: impl FnOnce(T) + 'static,
) {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let res = work();
        let _ = tx.send(res);
    });
    let mut cb = Some(on_done);
    glib::timeout_add_local(Duration::from_millis(80), move || {
        if let Ok(res) = rx.try_recv() {
            if let Some(f) = cb.take() {
                f(res);
            }
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

fn open_shell_in_terminal(bin: &str, container_id: &str) -> Result<(), String> {
    let shell_cmd = format!(
        "{} exec -it {} sh -c 'command -v bash >/dev/null 2>&1 && exec bash || exec sh'",
        bin, container_id
    );
    let terms: &[(&str, &[&str])] = &[
        ("x-terminal-emulator", &["-e", "sh", "-c"]),
        ("kitty", &["sh", "-c"]),
        ("alacritty", &["-e", "sh", "-c"]),
        ("foot", &["sh", "-c"]),
        ("wezterm", &["start", "--", "sh", "-c"]),
        ("gnome-terminal", &["--", "sh", "-c"]),
        ("konsole", &["-e", "sh", "-c"]),
        ("xfce4-terminal", &["-e", "sh", "-c"]),
        ("xterm", &["-e", "sh", "-c"]),
    ];
    for (term, prefix) in terms {
        if Command::new("which")
            .arg(term)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
        {
            let mut cmd = Command::new(term);
            cmd.args(*prefix).arg(&shell_cmd);
            cmd.spawn()
                .map_err(|e| format!("Failed to launch {}: {}", term, e))?;
            return Ok(());
        }
    }
    Err("No terminal emulator found (tried kitty, alacritty, foot, gnome-terminal, konsole, xfce4-terminal, xterm)".to_string())
}

fn show_text_modal(title: &str, initial_text: &str, refresh_fn: Option<Rc<dyn Fn() -> String>>) {
    let win = Window::builder()
        .title(title)
        .default_width(780)
        .default_height(520)
        .build();

    let vbox = GtkBox::new(Orientation::Vertical, 10);
    vbox.set_margin_top(12);
    vbox.set_margin_bottom(12);
    vbox.set_margin_start(12);
    vbox.set_margin_end(12);

    let top = GtkBox::new(Orientation::Horizontal, 8);
    let lbl = Label::new(Some(title));
    lbl.add_css_class("card-title");
    lbl.set_hexpand(true);
    lbl.set_xalign(0.0);
    top.append(&lbl);

    let tv = TextView::new();
    tv.set_editable(false);
    tv.set_monospace(true);
    tv.set_wrap_mode(WrapMode::WordChar);
    tv.buffer().set_text(initial_text);

    if let Some(rf) = refresh_fn {
        let rbtn = Button::with_label("Refresh");
        let tv_c = tv.clone();
        rbtn.connect_clicked(move |_| {
            let txt = rf();
            tv_c.buffer().set_text(&txt);
        });
        top.append(&rbtn);
    }

    let copy_btn = Button::with_label("Copy");
    let tv_copy = tv.clone();
    copy_btn.connect_clicked(move |_| {
        let buf = tv_copy.buffer();
        let text = buf.text(&buf.start_iter(), &buf.end_iter(), false);
        if let Some(display) = gtk4::gdk::Display::default() {
            display.clipboard().set_text(&text);
        }
    });
    top.append(&copy_btn);

    let close_btn = Button::with_label("Close");
    let win_c = win.clone();
    close_btn.connect_clicked(move |_| win_c.close());
    top.append(&close_btn);

    let sc = ScrolledWindow::new();
    sc.set_vexpand(true);
    sc.set_child(Some(&tv));

    vbox.append(&top);
    vbox.append(&sc);
    win.set_child(Some(&vbox));
    win.present();
}

fn show_input_modal(
    title: &str,
    fields: &[(&str, &str, bool)],
    submit_label: &str,
    on_submit: impl Fn(Vec<String>) + 'static,
) {
    let win = Window::builder()
        .title(title)
        .default_width(440)
        .build();

    let vbox = GtkBox::new(Orientation::Vertical, 10);
    vbox.set_margin_top(16);
    vbox.set_margin_bottom(16);
    vbox.set_margin_start(16);
    vbox.set_margin_end(16);

    let mut entries = Vec::new();
    for (label, placeholder, is_secret) in fields {
        let row = GtkBox::new(Orientation::Vertical, 4);
        let l = Label::new(Some(label));
        l.add_css_class("muted");
        l.set_xalign(0.0);
        let e = Entry::new();
        e.set_placeholder_text(Some(placeholder));
        if *is_secret {
            e.set_visibility(false);
        }
        row.append(&l);
        row.append(&e);
        vbox.append(&row);
        entries.push(e);
    }

    let btns = GtkBox::new(Orientation::Horizontal, 8);
    btns.set_halign(Align::End);
    let cancel = Button::with_label("Cancel");
    let win_c = win.clone();
    cancel.connect_clicked(move |_| win_c.close());

    let ok = Button::with_label(submit_label);
    ok.add_css_class("primary-clean-btn");
    let win_ok = win.clone();
    ok.connect_clicked(move |_| {
        let vals: Vec<String> = entries.iter().map(|e| e.text().to_string()).collect();
        win_ok.close();
        on_submit(vals);
    });

    btns.append(&cancel);
    btns.append(&ok);
    vbox.append(&btns);
    win.set_child(Some(&vbox));
    win.present();
}

pub struct ContainersPage {
    pub scroll: ScrolledWindow,
    pub on_activate: Rc<dyn Fn()>,
}

pub fn build_containers_page() -> ContainersPage {
    let scroll = ScrolledWindow::new();
    let root = GtkBox::new(Orientation::Vertical, 12);
    root.set_margin_top(16);
    root.set_margin_bottom(16);
    root.set_margin_start(18);
    root.set_margin_end(18);

    let runtimes = Rc::new(detect_runtimes());
    let active_rt = Rc::new(RefCell::new(
        runtimes.first().copied().unwrap_or(RuntimeKind::Podman),
    ));
    let loaded_once = Rc::new(RefCell::new(false));
    let snapshot: Rc<RefCell<ContainerSnapshot>> =
        Rc::new(RefCell::new(ContainerSnapshot::default()));

    // Header Bar
    let header_card = GtkBox::new(Orientation::Vertical, 8);
    header_card.add_css_class("card");

    let top_row = GtkBox::new(Orientation::Horizontal, 10);
    let title = Label::new(Some("CONTAINERS (DOCKER / PODMAN)"));
    title.add_css_class("card-title");
    title.set_hexpand(true);
    title.set_xalign(0.0);
    top_row.append(&title);

    if runtimes.len() > 1 {
        let items: Vec<&str> = runtimes.iter().map(|r| r.label()).collect();
        let dd = DropDown::new(Some(StringList::new(&items)), gtk4::Expression::NONE);
        let rt_c = active_rt.clone();
        let rts_c = runtimes.clone();
        dd.connect_selected_notify(move |d| {
            let idx = d.selected() as usize;
            if let Some(rt) = rts_c.get(idx) {
                *rt_c.borrow_mut() = *rt;
            }
        });
        top_row.append(&dd);
    } else if let Some(rt) = runtimes.first() {
        let badge = Label::new(Some(rt.label()));
        badge.add_css_class("pill-normal");
        top_row.append(&badge);
    } else {
        let badge = Label::new(Some("No Runtime"));
        badge.add_css_class("pill-critical");
        top_row.append(&badge);
    }

    let search_entry = Entry::new();
    search_entry.set_placeholder_text(Some("Filter containers, images, volumes..."));
    search_entry.set_width_chars(24);
    top_row.append(&search_entry);

    let run_btn = Button::with_label("+ Run");
    let pull_btn = Button::with_label("Pull Image");
    let prune_btn = Button::with_label("System Prune");
    let refresh_btn = Button::with_label("Refresh");
    refresh_btn.add_css_class("primary-clean-btn");

    top_row.append(&run_btn);
    top_row.append(&pull_btn);
    top_row.append(&prune_btn);
    top_row.append(&refresh_btn);

    let status_lbl = Label::new(Some("Lazy-loaded: open this tab or click Refresh to query runtime."));
    status_lbl.add_css_class("muted");
    status_lbl.set_xalign(0.0);
    status_lbl.set_wrap(true);

    header_card.append(&top_row);
    header_card.append(&status_lbl);
    root.append(&header_card);

    // Sections container (VS Code Explorer-style collapsible sections)
    let sections_box = GtkBox::new(Orientation::Vertical, 10);
    root.append(&sections_box);

    let render_ui: Rc<dyn Fn()>;
    let do_refresh: Rc<dyn Fn()>;

    {
        let sections_c = sections_box.clone();
        let snap_c = snapshot.clone();
        let rt_c = active_rt.clone();
        let status_c = status_lbl.clone();
        let search_c = search_entry.clone();
        let rts_c = runtimes.clone();

        // Forward declaration via RefCell to allow callbacks inside render to trigger refresh
        let refresh_holder: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let rh_render = refresh_holder.clone();

        let render_impl = Rc::new(move || {
            while let Some(child) = sections_c.first_child() {
                sections_c.remove(&child);
            }
            if rts_c.is_empty() {
                let card = GtkBox::new(Orientation::Vertical, 6);
                card.add_css_class("card");
                let msg = Label::new(Some(
                    "Neither `podman` nor `docker` was found in PATH.\nInstall podman or docker to manage containers, images, networks, and volumes.",
                ));
                msg.set_xalign(0.0);
                msg.set_wrap(true);
                card.append(&msg);
                sections_c.append(&card);
                return;
            }

            let snap = snap_c.borrow();
            let rt = *rt_c.borrow();
            let bin = rt.bin();
            let filter = search_c.text().trim().to_lowercase();
            let trigger_refresh = rh_render.borrow().clone();

            let exec_action: Rc<dyn Fn(String, Vec<String>)> = {
                let st = status_c.clone();
                let tr = trigger_refresh.clone();
                Rc::new(move |desc: String, args: Vec<String>| {
                    let st_cb = st.clone();
                    let tr_cb = tr.clone();
                    st.set_text(&format!("Running: {}...", desc));
                    spawn_bg(
                        move || {
                            let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
                            run_cli(bin, &arg_refs)
                        },
                        move |res| {
                            match res {
                                Ok(_) => st_cb.set_text(&format!("Done: {}", desc)),
                                Err(e) => st_cb.set_text(&format!("Error ({}): {}", desc, e)),
                            }
                            if let Some(rf) = &tr_cb {
                                rf();
                            }
                        },
                    );
                })
            };

            // 1. CONTAINERS SECTION
            let filtered_containers: Vec<&ContainerInfo> = snap
                .containers
                .iter()
                .filter(|c| {
                    filter.is_empty()
                        || c.name.to_lowercase().contains(&filter)
                        || c.image.to_lowercase().contains(&filter)
                        || c.compose_project.to_lowercase().contains(&filter)
                })
                .collect();

            let cont_exp = Expander::new(Some(&format!(
                "CONTAINERS ({})",
                filtered_containers.len()
            )));
            cont_exp.set_expanded(true);
            let cont_card = GtkBox::new(Orientation::Vertical, 8);
            cont_card.add_css_class("card");

            if filtered_containers.is_empty() {
                let empty = Label::new(Some("No containers found."));
                empty.add_css_class("muted");
                empty.set_xalign(0.0);
                cont_card.append(&empty);
            } else {
                // Group by compose project (like VS Code `lms-go` group)
                let mut groups: BTreeMap<String, Vec<&ContainerInfo>> = BTreeMap::new();
                for c in filtered_containers {
                    let key = if c.compose_project.is_empty() {
                        "Standalone Containers".to_string()
                    } else {
                        c.compose_project.clone()
                    };
                    groups.entry(key).or_default().push(c);
                }

                for (group_name, items) in groups {
                    let is_compose = group_name != "Standalone Containers";
                    let grp_exp = Expander::new(Some(&format!(
                        "{} ({})",
                        group_name,
                        items.len()
                    )));
                    grp_exp.set_expanded(true);
                    let grp_box = GtkBox::new(Orientation::Vertical, 6);
                    grp_box.set_margin_start(14);
                    grp_box.set_margin_top(4);

                    if is_compose {
                        let gbar = GtkBox::new(Orientation::Horizontal, 6);
                        let ids: Vec<String> = items.iter().map(|c| c.id.clone()).collect();
                        let start_all = Button::with_label("Start All");
                        let stop_all = Button::with_label("Stop All");
                        let restart_all = Button::with_label("Restart All");

                        {
                            let ea = exec_action.clone();
                            let ids_c = ids.clone();
                            let gn = group_name.clone();
                            start_all.connect_clicked(move |_| {
                                let mut args = vec!["start".to_string()];
                                args.extend(ids_c.clone());
                                ea(format!("Start project {}", gn), args);
                            });
                        }
                        {
                            let ea = exec_action.clone();
                            let ids_c = ids.clone();
                            let gn = group_name.clone();
                            stop_all.connect_clicked(move |_| {
                                let mut args = vec!["stop".to_string()];
                                args.extend(ids_c.clone());
                                ea(format!("Stop project {}", gn), args);
                            });
                        }
                        {
                            let ea = exec_action.clone();
                            let ids_c = ids.clone();
                            let gn = group_name.clone();
                            restart_all.connect_clicked(move |_| {
                                let mut args = vec!["restart".to_string()];
                                args.extend(ids_c.clone());
                                ea(format!("Restart project {}", gn), args);
                            });
                        }
                        gbar.append(&start_all);
                        gbar.append(&stop_all);
                        gbar.append(&restart_all);

                        if let Some(dir) = items.iter().find(|c| !c.compose_dir.is_empty()).map(|c| c.compose_dir.clone()) {
                            let down_btn = Button::with_label("Compose Down");
                            down_btn.add_css_class("danger-btn");
                            let st = status_c.clone();
                            let tr = trigger_refresh.clone();
                            let gn = group_name.clone();
                            down_btn.connect_clicked(move |_| {
                                let dir_c = dir.clone();
                                let gn_c = gn.clone();
                                st.set_text(&format!("Running compose down for {}...", gn_c));
                                let st_done = st.clone();
                                let tr_done = tr.clone();
                                spawn_bg(
                                    move || {
                                        let compose_bin = if bin == "podman" { "podman-compose" } else { "docker" };
                                        let args: &[&str] = if bin == "podman" {
                                            &["down"]
                                        } else {
                                            &["compose", "down"]
                                        };
                                        let out = Command::new(compose_bin)
                                            .args(args)
                                            .current_dir(&dir_c)
                                            .output()
                                            .map_err(|e| e.to_string())?;
                                        if out.status.success() {
                                            Ok(())
                                        } else {
                                            Err(String::from_utf8_lossy(&out.stderr).to_string())
                                        }
                                    },
                                    move |res| {
                                        match res {
                                            Ok(_) => st_done.set_text("Compose down complete."),
                                            Err(e) => st_done.set_text(&format!("Compose down error: {}", e)),
                                        }
                                        if let Some(rf) = &tr_done {
                                            rf();
                                        }
                                    },
                                );
                            });
                            gbar.append(&down_btn);
                        }
                        grp_box.append(&gbar);
                    }

                    for c in items {
                        let row = GtkBox::new(Orientation::Horizontal, 8);
                        let is_running = c.state.eq_ignore_ascii_case("running");
                        let is_paused = c.state.eq_ignore_ascii_case("paused");

                        let state_pill = Label::new(Some(if is_running {
                            "RUN"
                        } else if is_paused {
                            "PAUSE"
                        } else {
                            "EXIT"
                        }));
                        state_pill.add_css_class(if is_running {
                            "pill-normal"
                        } else if is_paused {
                            "pill-elevated"
                        } else {
                            "pill-critical"
                        });
                        row.append(&state_pill);

                        let info_col = GtkBox::new(Orientation::Vertical, 2);
                        info_col.set_hexpand(true);
                        let name_lbl = Label::new(Some(&format!("{}  ({})", c.name, c.image)));
                        name_lbl.add_css_class("mono-val");
                        name_lbl.set_xalign(0.0);
                        name_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);

                        let mut sub_parts = vec![c.status.clone()];
                        if !c.ports.is_empty() {
                            sub_parts.push(c.ports.clone());
                        }
                        if !c.cpu_perc.is_empty() {
                            sub_parts.push(format!("CPU {} | Mem {}", c.cpu_perc, c.mem_usage));
                        }
                        let sub_lbl = Label::new(Some(&sub_parts.join("  •  ")));
                        sub_lbl.add_css_class("muted");
                        sub_lbl.set_xalign(0.0);
                        sub_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);

                        info_col.append(&name_lbl);
                        info_col.append(&sub_lbl);
                        row.append(&info_col);

                        // Actions
                        let toggle_btn = Button::with_label(if is_running { "Stop" } else { "Start" });
                        {
                            let ea = exec_action.clone();
                            let id = c.id.clone();
                            let name = c.name.clone();
                            let cmd = if is_running { "stop" } else { "start" };
                            toggle_btn.connect_clicked(move |_| {
                                ea(
                                    format!("{} {}", cmd, name),
                                    vec![cmd.to_string(), id.clone()],
                                );
                            });
                        }
                        row.append(&toggle_btn);

                        let restart_btn = Button::with_label("Restart");
                        {
                            let ea = exec_action.clone();
                            let id = c.id.clone();
                            let name = c.name.clone();
                            restart_btn.connect_clicked(move |_| {
                                ea(format!("restart {}", name), vec!["restart".to_string(), id.clone()]);
                            });
                        }
                        row.append(&restart_btn);

                        if is_running || is_paused {
                            let pause_btn = Button::with_label(if is_paused { "Unpause" } else { "Pause" });
                            let ea = exec_action.clone();
                            let id = c.id.clone();
                            let name = c.name.clone();
                            let cmd = if is_paused { "unpause" } else { "pause" };
                            pause_btn.connect_clicked(move |_| {
                                ea(
                                    format!("{} {}", cmd, name),
                                    vec![cmd.to_string(), id.clone()],
                                );
                            });
                            row.append(&pause_btn);
                        }

                        let logs_btn = Button::with_label("Logs");
                        {
                            let id = c.id.clone();
                            let name = c.name.clone();
                            logs_btn.connect_clicked(move |_| {
                                let id_c = id.clone();
                                let name_c = name.clone();
                                let initial = run_cli(bin, &["logs", "--tail", "300", &id_c])
                                    .unwrap_or_else(|e| e);
                                let rf: Rc<dyn Fn() -> String> = Rc::new(move || {
                                    run_cli(bin, &["logs", "--tail", "300", &id_c])
                                        .unwrap_or_else(|e| e)
                                });
                                show_text_modal(&format!("Logs: {}", name_c), &initial, Some(rf));
                            });
                        }
                        row.append(&logs_btn);

                        if is_running {
                            let shell_btn = Button::with_label("Shell");
                            let id = c.id.clone();
                            let st = status_c.clone();
                            shell_btn.connect_clicked(move |_| {
                                if let Err(e) = open_shell_in_terminal(bin, &id) {
                                    st.set_text(&e);
                                }
                            });
                            row.append(&shell_btn);
                        }

                        let insp_btn = Button::with_label("Inspect");
                        {
                            let id = c.id.clone();
                            let name = c.name.clone();
                            insp_btn.connect_clicked(move |_| {
                                let txt = run_cli(bin, &["inspect", &id]).unwrap_or_else(|e| e);
                                show_text_modal(&format!("Inspect: {}", name), &txt, None);
                            });
                        }
                        row.append(&insp_btn);

                        let rm_btn = Button::with_label("Remove");
                        rm_btn.add_css_class("danger-btn");
                        {
                            let ea = exec_action.clone();
                            let id = c.id.clone();
                            let name = c.name.clone();
                            rm_btn.connect_clicked(move |_| {
                                ea(
                                    format!("remove {}", name),
                                    vec!["rm".to_string(), "-f".to_string(), id.clone()],
                                );
                            });
                        }
                        row.append(&rm_btn);

                        grp_box.append(&row);
                    }

                    grp_exp.set_child(Some(&grp_box));
                    cont_card.append(&grp_exp);
                }
            }
            cont_exp.set_child(Some(&cont_card));
            sections_c.append(&cont_exp);

            // 2. IMAGES SECTION (grouped by repository like VS Code)
            let filtered_images: Vec<&ImageInfo> = snap
                .images
                .iter()
                .filter(|img| {
                    filter.is_empty()
                        || img.repo.to_lowercase().contains(&filter)
                        || img.tag.to_lowercase().contains(&filter)
                })
                .collect();

            let img_exp = Expander::new(Some(&format!("IMAGES ({})", filtered_images.len())));
            img_exp.set_expanded(true);
            let img_card = GtkBox::new(Orientation::Vertical, 8);
            img_card.add_css_class("card");

            let img_bar = GtkBox::new(Orientation::Horizontal, 8);
            let prune_img_btn = Button::with_label("Prune Unused Images");
            {
                let ea = exec_action.clone();
                prune_img_btn.connect_clicked(move |_| {
                    ea(
                        "prune images".to_string(),
                        vec!["image".to_string(), "prune".to_string(), "-f".to_string()],
                    );
                });
            }
            img_bar.append(&prune_img_btn);
            img_card.append(&img_bar);

            if filtered_images.is_empty() {
                let empty = Label::new(Some("No images found."));
                empty.add_css_class("muted");
                empty.set_xalign(0.0);
                img_card.append(&empty);
            } else {
                let mut repo_groups: BTreeMap<String, Vec<&ImageInfo>> = BTreeMap::new();
                for img in filtered_images {
                    repo_groups.entry(img.repo.clone()).or_default().push(img);
                }
                for (repo, tags) in repo_groups {
                    let rexp = Expander::new(Some(&format!("{} ({})", repo, tags.len())));
                    rexp.set_expanded(false);
                    let rbox = GtkBox::new(Orientation::Vertical, 6);
                    rbox.set_margin_start(14);
                    rbox.set_margin_top(4);

                    for img in tags {
                        let row = GtkBox::new(Orientation::Horizontal, 8);
                        let lbl = Label::new(Some(&format!(
                            ":{}   •   {}   •   {}   •   {}",
                            img.tag, img.size, img.created, img.id
                        )));
                        lbl.add_css_class("mono-val");
                        lbl.set_hexpand(true);
                        lbl.set_xalign(0.0);
                        lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                        row.append(&lbl);

                        let run_img_btn = Button::with_label("Run");
                        {
                            let ea = exec_action.clone();
                            let full = format!("{}:{}", img.repo, img.tag);
                            run_img_btn.connect_clicked(move |_| {
                                let full_c = full.clone();
                                let ea_c = ea.clone();
                                show_input_modal(
                                    &format!("Run Image: {}", full_c),
                                    &[
                                        ("Container Name (optional)", "e.g. my-app", false),
                                        ("Port Mapping (optional)", "e.g. 8080:80", false),
                                        ("Env Vars (optional, comma-sep)", "e.g. KEY=VAL,FOO=BAR", false),
                                    ],
                                    "Run Detached",
                                    move |vals| {
                                        let mut args = vec!["run".to_string(), "-d".to_string()];
                                        if !vals[0].trim().is_empty() {
                                            args.push("--name".to_string());
                                            args.push(vals[0].trim().to_string());
                                        }
                                        if !vals[1].trim().is_empty() {
                                            args.push("-p".to_string());
                                            args.push(vals[1].trim().to_string());
                                        }
                                        for env in vals[2].split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
                                            args.push("-e".to_string());
                                            args.push(env.to_string());
                                        }
                                        args.push(full_c.clone());
                                        ea_c(format!("run {}", full_c), args);
                                    },
                                );
                            });
                        }
                        row.append(&run_img_btn);

                        let insp_btn = Button::with_label("Inspect");
                        {
                            let id = img.id.clone();
                            let full = format!("{}:{}", img.repo, img.tag);
                            insp_btn.connect_clicked(move |_| {
                                let txt = run_cli(bin, &["image", "inspect", &id]).unwrap_or_else(|e| e);
                                show_text_modal(&format!("Image Inspect: {}", full), &txt, None);
                            });
                        }
                        row.append(&insp_btn);

                        let rmi_btn = Button::with_label("Remove");
                        rmi_btn.add_css_class("danger-btn");
                        {
                            let ea = exec_action.clone();
                            let id = img.id.clone();
                            let full = format!("{}:{}", img.repo, img.tag);
                            rmi_btn.connect_clicked(move |_| {
                                ea(format!("rmi {}", full), vec!["rmi".to_string(), id.clone()]);
                            });
                        }
                        row.append(&rmi_btn);

                        rbox.append(&row);
                    }
                    rexp.set_child(Some(&rbox));
                    img_card.append(&rexp);
                }
            }
            img_exp.set_child(Some(&img_card));
            sections_c.append(&img_exp);

            // 3. REGISTRIES SECTION
            let reg_exp = Expander::new(Some("REGISTRIES"));
            reg_exp.set_expanded(false);
            let reg_card = GtkBox::new(Orientation::Vertical, 8);
            reg_card.add_css_class("card");
            let reg_bar = GtkBox::new(Orientation::Horizontal, 8);

            let login_btn = Button::with_label("Connect / Login Registry...");
            {
                let st = status_c.clone();
                login_btn.connect_clicked(move |_| {
                    let st_c = st.clone();
                    show_input_modal(
                        "Connect / Login Registry",
                        &[
                            ("Registry URL", "docker.io / ghcr.io", false),
                            ("Username", "username", false),
                            ("Password / Token", "token", true),
                        ],
                        "Login",
                        move |vals| {
                            let reg = vals[0].trim().to_string();
                            let user = vals[1].trim().to_string();
                            let pass = vals[2].clone();
                            let st_done = st_c.clone();
                            st_c.set_text(&format!("Logging in to {}...", reg));
                            spawn_bg(
                                move || {
                                    let mut child = Command::new(bin)
                                        .args(["login", "-u", &user, "--password-stdin", &reg])
                                        .stdin(Stdio::piped())
                                        .stdout(Stdio::piped())
                                        .stderr(Stdio::piped())
                                        .spawn()
                                        .map_err(|e| e.to_string())?;
                                    if let Some(mut stdin) = child.stdin.take() {
                                        let _ = stdin.write_all(pass.as_bytes());
                                    }
                                    let out = child.wait_with_output().map_err(|e| e.to_string())?;
                                    if out.status.success() {
                                        Ok(())
                                    } else {
                                        Err(String::from_utf8_lossy(&out.stderr).to_string())
                                    }
                                },
                                move |res| match res {
                                    Ok(_) => st_done.set_text("Registry login succeeded."),
                                    Err(e) => st_done.set_text(&format!("Login failed: {}", e)),
                                },
                            );
                        },
                    );
                });
            }
            reg_bar.append(&login_btn);

            let logout_btn = Button::with_label("Logout Registry...");
            {
                let ea = exec_action.clone();
                logout_btn.connect_clicked(move |_| {
                    let ea_c = ea.clone();
                    show_input_modal(
                        "Logout Registry",
                        &[("Registry URL", "docker.io / ghcr.io", false)],
                        "Logout",
                        move |vals| {
                            let reg = vals[0].trim().to_string();
                            if !reg.is_empty() {
                                ea_c(format!("logout {}", reg), vec!["logout".to_string(), reg]);
                            }
                        },
                    );
                });
            }
            reg_bar.append(&logout_btn);

            let search_reg_btn = Button::with_label("Search Registry...");
            {
                search_reg_btn.connect_clicked(move |_| {
                    show_input_modal(
                        "Search Container Registry",
                        &[("Query", "e.g. postgres, nginx, redis", false)],
                        "Search",
                        move |vals| {
                            let q = vals[0].trim().to_string();
                            if !q.is_empty() {
                                let out = run_cli(bin, &["search", "--limit", "25", &q])
                                    .unwrap_or_else(|e| e);
                                show_text_modal(&format!("Search Results: {}", q), &out, None);
                            }
                        },
                    );
                });
            }
            reg_bar.append(&search_reg_btn);
            reg_card.append(&reg_bar);
            reg_exp.set_child(Some(&reg_card));
            sections_c.append(&reg_exp);

            // 4. NETWORKS SECTION
            let filtered_nets: Vec<&NetworkInfo> = snap
                .networks
                .iter()
                .filter(|n| filter.is_empty() || n.name.to_lowercase().contains(&filter))
                .collect();
            let net_exp = Expander::new(Some(&format!("NETWORKS ({})", filtered_nets.len())));
            net_exp.set_expanded(true);
            let net_card = GtkBox::new(Orientation::Vertical, 8);
            net_card.add_css_class("card");

            let net_bar = GtkBox::new(Orientation::Horizontal, 8);
            let create_net_btn = Button::with_label("+ Create Network");
            {
                let ea = exec_action.clone();
                create_net_btn.connect_clicked(move |_| {
                    let ea_c = ea.clone();
                    show_input_modal(
                        "Create Network",
                        &[
                            ("Network Name", "e.g. my-net", false),
                            ("Driver (optional)", "bridge", false),
                        ],
                        "Create",
                        move |vals| {
                            let name = vals[0].trim().to_string();
                            if name.is_empty() {
                                return;
                            }
                            let mut args = vec!["network".to_string(), "create".to_string()];
                            if !vals[1].trim().is_empty() {
                                args.push("--driver".to_string());
                                args.push(vals[1].trim().to_string());
                            }
                            args.push(name.clone());
                            ea_c(format!("create network {}", name), args);
                        },
                    );
                });
            }
            let prune_net_btn = Button::with_label("Prune Unused");
            {
                let ea = exec_action.clone();
                prune_net_btn.connect_clicked(move |_| {
                    ea(
                        "prune networks".to_string(),
                        vec!["network".to_string(), "prune".to_string(), "-f".to_string()],
                    );
                });
            }
            net_bar.append(&create_net_btn);
            net_bar.append(&prune_net_btn);
            net_card.append(&net_bar);

            for n in filtered_nets {
                let row = GtkBox::new(Orientation::Horizontal, 8);
                let lbl = Label::new(Some(&format!(
                    "{}   ({} / {})   •   {}",
                    n.name, n.driver, n.scope, n.id
                )));
                lbl.add_css_class("mono-val");
                lbl.set_hexpand(true);
                lbl.set_xalign(0.0);
                row.append(&lbl);

                let insp_btn = Button::with_label("Inspect");
                {
                    let name = n.name.clone();
                    insp_btn.connect_clicked(move |_| {
                        let txt = run_cli(bin, &["network", "inspect", &name]).unwrap_or_else(|e| e);
                        show_text_modal(&format!("Network: {}", name), &txt, None);
                    });
                }
                row.append(&insp_btn);

                let rm_btn = Button::with_label("Remove");
                rm_btn.add_css_class("danger-btn");
                {
                    let ea = exec_action.clone();
                    let name = n.name.clone();
                    rm_btn.connect_clicked(move |_| {
                        ea(
                            format!("rm network {}", name),
                            vec!["network".to_string(), "rm".to_string(), name.clone()],
                        );
                    });
                }
                row.append(&rm_btn);
                net_card.append(&row);
            }
            net_exp.set_child(Some(&net_card));
            sections_c.append(&net_exp);

            // 5. VOLUMES SECTION
            let filtered_vols: Vec<&VolumeInfo> = snap
                .volumes
                .iter()
                .filter(|v| filter.is_empty() || v.name.to_lowercase().contains(&filter))
                .collect();
            let vol_exp = Expander::new(Some(&format!("VOLUMES ({})", filtered_vols.len())));
            vol_exp.set_expanded(true);
            let vol_card = GtkBox::new(Orientation::Vertical, 8);
            vol_card.add_css_class("card");

            let vol_bar = GtkBox::new(Orientation::Horizontal, 8);
            let create_vol_btn = Button::with_label("+ Create Volume");
            {
                let ea = exec_action.clone();
                create_vol_btn.connect_clicked(move |_| {
                    let ea_c = ea.clone();
                    show_input_modal(
                        "Create Volume",
                        &[("Volume Name", "e.g. pgdata", false)],
                        "Create",
                        move |vals| {
                            let name = vals[0].trim().to_string();
                            if !name.is_empty() {
                                ea_c(
                                    format!("create volume {}", name),
                                    vec!["volume".to_string(), "create".to_string(), name],
                                );
                            }
                        },
                    );
                });
            }
            let prune_vol_btn = Button::with_label("Prune Unused");
            {
                let ea = exec_action.clone();
                prune_vol_btn.connect_clicked(move |_| {
                    ea(
                        "prune volumes".to_string(),
                        vec!["volume".to_string(), "prune".to_string(), "-f".to_string()],
                    );
                });
            }
            vol_bar.append(&create_vol_btn);
            vol_bar.append(&prune_vol_btn);
            vol_card.append(&vol_bar);

            for v in filtered_vols {
                let row = GtkBox::new(Orientation::Horizontal, 8);
                let lbl = Label::new(Some(&format!("{}   ({})", v.name, v.driver)));
                if !v.mountpoint.is_empty() {
                    lbl.set_tooltip_text(Some(&v.mountpoint));
                }
                lbl.add_css_class("mono-val");
                lbl.set_hexpand(true);
                lbl.set_xalign(0.0);
                lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                row.append(&lbl);

                let insp_btn = Button::with_label("Inspect");
                {
                    let name = v.name.clone();
                    insp_btn.connect_clicked(move |_| {
                        let txt = run_cli(bin, &["volume", "inspect", &name]).unwrap_or_else(|e| e);
                        show_text_modal(&format!("Volume: {}", name), &txt, None);
                    });
                }
                row.append(&insp_btn);

                let rm_btn = Button::with_label("Remove");
                rm_btn.add_css_class("danger-btn");
                {
                    let ea = exec_action.clone();
                    let name = v.name.clone();
                    rm_btn.connect_clicked(move |_| {
                        ea(
                            format!("rm volume {}", name),
                            vec!["volume".to_string(), "rm".to_string(), name.clone()],
                        );
                    });
                }
                row.append(&rm_btn);
                vol_card.append(&row);
            }
            vol_exp.set_child(Some(&vol_card));
            sections_c.append(&vol_exp);

            // 6. SYSTEM DISK USAGE
            if !snap.system_df.is_empty() {
                let sys_exp = Expander::new(Some("SYSTEM DISK USAGE"));
                sys_exp.set_expanded(false);
                let sys_card = GtkBox::new(Orientation::Vertical, 6);
                sys_card.add_css_class("card");
                let df_lbl = Label::new(Some(&snap.system_df));
                df_lbl.add_css_class("mono-val");
                df_lbl.set_xalign(0.0);
                df_lbl.set_selectable(true);
                sys_card.append(&df_lbl);
                sys_exp.set_child(Some(&sys_card));
                sections_c.append(&sys_exp);
            }
        });

        render_ui = render_impl.clone();

        let rt_r = active_rt.clone();
        let snap_r = snapshot.clone();
        let status_r = status_lbl.clone();
        let btn_r = refresh_btn.clone();
        let rts_r = runtimes.clone();
        let render_r = render_ui.clone();

        let refresh_impl = Rc::new(move || {
            if rts_r.is_empty() {
                render_r();
                return;
            }
            let rt = *rt_r.borrow();
            btn_r.set_sensitive(false);
            status_r.set_text(&format!("Querying {}...", rt.label()));

            let snap_done = snap_r.clone();
            let status_done = status_r.clone();
            let btn_done = btn_r.clone();
            let render_done = render_r.clone();
            spawn_bg(
                move || fetch_snapshot(rt),
                move |new_snap| {
                    if let Some(err) = &new_snap.error {
                        status_done.set_text(&format!("{} error: {}", rt.label(), err));
                    } else {
                        status_done.set_text(&format!(
                            "{}: {} containers, {} images, {} networks, {} volumes",
                            rt.label(),
                            new_snap.containers.len(),
                            new_snap.images.len(),
                            new_snap.networks.len(),
                            new_snap.volumes.len()
                        ));
                    }
                    *snap_done.borrow_mut() = new_snap;
                    btn_done.set_sensitive(true);
                    render_done();
                },
            );
        });

        *refresh_holder.borrow_mut() = Some(refresh_impl.clone());
        do_refresh = refresh_impl;
    }

    // Wire top buttons
    {
        let dr = do_refresh.clone();
        refresh_btn.connect_clicked(move |_| dr());
    }
    {
        let ru = render_ui.clone();
        search_entry.connect_changed(move |_| ru());
    }
    {
        let rt_c = active_rt.clone();
        let st_c = status_lbl.clone();
        let dr = do_refresh.clone();
        run_btn.connect_clicked(move |_| {
            let bin = rt_c.borrow().bin();
            let st_done = st_c.clone();
            let dr_c = dr.clone();
            show_input_modal(
                "Run New Container",
                &[
                    ("Image (required)", "e.g. nginx:alpine", false),
                    ("Container Name (optional)", "e.g. web", false),
                    ("Ports (optional)", "e.g. 8080:80", false),
                    ("Volume (optional)", "e.g. myvol:/data", false),
                ],
                "Run",
                move |vals| {
                    let img = vals[0].trim().to_string();
                    if img.is_empty() {
                        return;
                    }
                    let mut args = vec!["run".to_string(), "-d".to_string()];
                    if !vals[1].trim().is_empty() {
                        args.push("--name".to_string());
                        args.push(vals[1].trim().to_string());
                    }
                    if !vals[2].trim().is_empty() {
                        args.push("-p".to_string());
                        args.push(vals[2].trim().to_string());
                    }
                    if !vals[3].trim().is_empty() {
                        args.push("-v".to_string());
                        args.push(vals[3].trim().to_string());
                    }
                    args.push(img.clone());
                    st_done.set_text(&format!("Running {}...", img));
                    let st_cb = st_done.clone();
                    let dr_cb = dr_c.clone();
                    spawn_bg(
                        move || {
                            let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
                            run_cli(bin, &refs)
                        },
                        move |res| {
                            match res {
                                Ok(_) => st_cb.set_text("Container started."),
                                Err(e) => st_cb.set_text(&format!("Run failed: {}", e)),
                            }
                            dr_cb();
                        },
                    );
                },
            );
        });
    }
    {
        let rt_c = active_rt.clone();
        let st_c = status_lbl.clone();
        let dr = do_refresh.clone();
        pull_btn.connect_clicked(move |_| {
            let bin = rt_c.borrow().bin();
            let st_done = st_c.clone();
            let dr_c = dr.clone();
            show_input_modal(
                "Pull Image",
                &[("Image:Tag", "e.g. postgres:16-alpine", false)],
                "Pull",
                move |vals| {
                    let img = vals[0].trim().to_string();
                    if img.is_empty() {
                        return;
                    }
                    st_done.set_text(&format!("Pulling {}...", img));
                    let st_cb = st_done.clone();
                    let dr_cb = dr_c.clone();
                    spawn_bg(
                        move || run_cli(bin, &["pull", &img]),
                        move |res| {
                            match res {
                                Ok(_) => st_cb.set_text("Image pulled."),
                                Err(e) => st_cb.set_text(&format!("Pull failed: {}", e)),
                            }
                            dr_cb();
                        },
                    );
                },
            );
        });
    }
    {
        let rt_c = active_rt.clone();
        let st_c = status_lbl.clone();
        let dr = do_refresh.clone();
        prune_btn.connect_clicked(move |_| {
            let bin = rt_c.borrow().bin();
            let win = Window::builder()
                .title("System Prune")
                .default_width(380)
                .build();
            let vbox = GtkBox::new(Orientation::Vertical, 10);
            vbox.set_margin_top(16);
            vbox.set_margin_bottom(16);
            vbox.set_margin_start(16);
            vbox.set_margin_end(16);
            let msg = Label::new(Some(
                "Remove all stopped containers, unused networks, and dangling images?",
            ));
            msg.set_wrap(true);
            msg.set_xalign(0.0);
            let vol_chk = CheckButton::with_label("Also prune unused volumes (--volumes)");
            let btns = GtkBox::new(Orientation::Horizontal, 8);
            btns.set_halign(Align::End);
            let cancel = Button::with_label("Cancel");
            let win_c = win.clone();
            cancel.connect_clicked(move |_| win_c.close());
            let ok = Button::with_label("Prune");
            ok.add_css_class("danger-btn");
            let win_ok = win.clone();
            let st_done = st_c.clone();
            let dr_c = dr.clone();
            let vol_chk_c = vol_chk.clone();
            ok.connect_clicked(move |_| {
                let with_vols = vol_chk_c.is_active();
                win_ok.close();
                st_done.set_text("Running system prune...");
                let st_cb = st_done.clone();
                let dr_cb = dr_c.clone();
                spawn_bg(
                    move || {
                        if with_vols {
                            run_cli(bin, &["system", "prune", "-f", "--volumes"])
                        } else {
                            run_cli(bin, &["system", "prune", "-f"])
                        }
                    },
                    move |res| {
                        match res {
                            Ok(_) => st_cb.set_text("System prune completed."),
                            Err(e) => st_cb.set_text(&format!("Prune error: {}", e)),
                        }
                        dr_cb();
                    },
                );
            });
            btns.append(&cancel);
            btns.append(&ok);
            vbox.append(&msg);
            vbox.append(&vol_chk);
            vbox.append(&btns);
            win.set_child(Some(&vbox));
            win.present();
        });
    }

    let on_activate: Rc<dyn Fn()> = Rc::new(move || {
        if !*loaded_once.borrow() {
            *loaded_once.borrow_mut() = true;
            do_refresh();
        }
    });

    scroll.set_child(Some(&root));
    ContainersPage {
        scroll,
        on_activate,
    }
}
