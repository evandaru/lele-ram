use gtk4::{gio, glib};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

const SNI_XML: &str = r#"
<node>
  <interface name="org.kde.StatusNotifierItem">
    <property name="Category" type="s" access="read"/>
    <property name="Id" type="s" access="read"/>
    <property name="Title" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="IconName" type="s" access="read"/>
    <property name="ItemIsMenu" type="b" access="read"/>
    <property name="Menu" type="o" access="read"/>
    <method name="Activate">
      <arg type="i" name="x" direction="in"/>
      <arg type="i" name="y" direction="in"/>
    </method>
    <method name="SecondaryActivate">
      <arg type="i" name="x" direction="in"/>
      <arg type="i" name="y" direction="in"/>
    </method>
    <method name="ContextMenu">
      <arg type="i" name="x" direction="in"/>
      <arg type="i" name="y" direction="in"/>
    </method>
  </interface>
</node>
"#;

const DBUSMENU_XML: &str = r#"
<node>
  <interface name="com.canonical.dbusmenu">
    <property name="Version" type="u" access="read"/>
    <property name="TextDirection" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <method name="GetLayout">
      <arg type="i" name="parentId" direction="in"/>
      <arg type="i" name="recursionDepth" direction="in"/>
      <arg type="as" name="propertyNames" direction="in"/>
      <arg type="u" name="revision" direction="out"/>
      <arg type="(ia{sv}av)" name="layout" direction="out"/>
    </method>
    <method name="GetGroupProperties">
      <arg type="ai" name="ids" direction="in"/>
      <arg type="as" name="propertyNames" direction="in"/>
      <arg type="a(ia{sv})" name="properties" direction="out"/>
    </method>
    <method name="Event">
      <arg type="i" name="id" direction="in"/>
      <arg type="s" name="eventId" direction="in"/>
      <arg type="v" name="data" direction="in"/>
      <arg type="u" name="timestamp" direction="in"/>
    </method>
    <method name="AboutToShow">
      <arg type="i" name="id" direction="in"/>
      <arg type="b" name="needUpdate" direction="out"/>
    </method>
    <signal name="LayoutUpdated">
      <arg type="u" name="revision"/>
      <arg type="i" name="parent"/>
    </signal>
  </interface>
</node>
"#;

pub struct TrayCallbacks {
    pub on_open: Rc<dyn Fn()>,
    pub on_clean: Rc<dyn Fn()>,
    pub on_toggle_auto: Rc<dyn Fn() -> bool>,
    pub on_stop_all: Rc<dyn Fn()>,
    pub on_context_menu: Rc<dyn Fn()>,
}

pub struct TrayHandle {
    conn: gio::DBusConnection,
    _sni_reg_id: Option<gio::RegistrationId>,
    _menu_reg_id: Option<gio::RegistrationId>,
    _notif_sub_id: Option<gio::SignalSubscriptionId>,
    pub tray_registered: bool,
    last_notif_id: Rc<Cell<u32>>,
}

fn autostart_file_path() -> Option<PathBuf> {
    let config_dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(config_dir.join("autostart").join("lele-ram.desktop"))
}

pub fn is_autostart_enabled() -> bool {
    autostart_file_path().map(|p| p.exists()).unwrap_or(false)
}

pub fn set_autostart_enabled(enabled: bool) {
    let Some(path) = autostart_file_path() else {
        return;
    };
    if enabled {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.to_str().map(String::from))
            .unwrap_or_else(|| "lele-ram".to_string());
        let content = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Lele RAM\n\
             Comment=Intelligent Adaptive Memory Manager for Linux\n\
             Exec={exe}\n\
             Icon=lele-ram\n\
             Terminal=false\n\
             Categories=System;Monitor;Utility;\n\
             X-GNOME-Autostart-enabled=true\n"
        );
        let _ = std::fs::write(path, content);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

fn menu_item_props_dict(id: i32, auto_opt_enabled: bool) -> glib::Variant {
    let dict = glib::VariantDict::new(None);
    dict.insert("visible", true);
    dict.insert("enabled", true);
    match id {
        0 => {
            dict.insert("children-display", "submenu");
        }
        1 => {
            dict.insert("label", "Open Lele RAM");
        }
        2 => {
            dict.insert("label", "Clean RAM Now");
        }
        3 | 6 => {
            dict.insert("type", "separator");
        }
        4 => {
            dict.insert("label", "Auto-Optimization");
            dict.insert("toggle-type", "checkmark");
            dict.insert("toggle-state", if auto_opt_enabled { 1i32 } else { 0i32 });
        }
        5 => {
            dict.insert("label", "Open on Startup");
            dict.insert("toggle-type", "checkmark");
            dict.insert(
                "toggle-state",
                if is_autostart_enabled() { 1i32 } else { 0i32 },
            );
        }
        7 => {
            dict.insert("label", "Stop & Exit");
        }
        _ => {}
    }
    dict.end()
}

fn empty_av() -> glib::Variant {
    glib::Variant::array_from_iter_with_type(
        glib::VariantTy::VARIANT,
        std::iter::empty::<glib::Variant>(),
    )
}

fn build_menu_node(id: i32, auto_opt_enabled: bool, children: glib::Variant) -> glib::Variant {
    glib::Variant::tuple_from_iter([
        glib::Variant::from(id),
        menu_item_props_dict(id, auto_opt_enabled),
        children,
    ])
}

fn build_menu_layout(parent_id: i32, revision: u32, auto_opt_enabled: bool) -> glib::Variant {
    if parent_id != 0 {
        let node = build_menu_node(parent_id, auto_opt_enabled, empty_av());
        return glib::Variant::tuple_from_iter([glib::Variant::from(revision), node]);
    }
    let children_vec: Vec<glib::Variant> = [1, 2, 3, 4, 5, 6, 7]
        .into_iter()
        .map(|id| {
            let child_node = build_menu_node(id, auto_opt_enabled, empty_av());
            glib::Variant::from_variant(&child_node)
        })
        .collect();
    let children =
        glib::Variant::array_from_iter_with_type(glib::VariantTy::VARIANT, children_vec);
    let root_node = build_menu_node(0, auto_opt_enabled, children);
    glib::Variant::tuple_from_iter([glib::Variant::from(revision), root_node])
}

/// Registers StatusNotifierItem + DBusMenu on the session D-Bus and subscribes
/// to desktop notification click actions.
pub fn init_tray_and_notifications(callbacks: TrayCallbacks) -> Option<TrayHandle> {
    let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    let last_notif_id = Rc::new(Cell::new(0u32));
    let menu_rev = Rc::new(Cell::new(1u32));

    let mut sni_reg_id = None;
    let mut menu_reg_id = None;
    let mut tray_registered = false;

    if let Ok(node_info) = gio::DBusNodeInfo::for_xml(SNI_XML) {
        if let Some(iface_info) = node_info.lookup_interface("org.kde.StatusNotifierItem") {
            let act_cb = callbacks.on_open.clone();
            let ctx_cb = callbacks.on_context_menu.clone();
            if let Ok(id) = conn
                .register_object("/StatusNotifierItem", &iface_info)
                .method_call(move |_conn, _sender, _obj_path, _iface, method, _params, invocation| {
                    match method {
                        "Activate" | "SecondaryActivate" => {
                            let cb = act_cb.clone();
                            glib::idle_add_local_once(move || cb());
                        }
                        "ContextMenu" => {
                            let cb = ctx_cb.clone();
                            glib::idle_add_local_once(move || cb());
                        }
                        _ => {}
                    }
                    invocation.return_value(None);
                })
                .property(|_conn, _sender, _obj_path, _iface, prop| match prop {
                    "Category" => glib::Variant::from("SystemServices"),
                    "Id" => glib::Variant::from("lele-ram"),
                    "Title" => glib::Variant::from("Lele RAM"),
                    "Status" => glib::Variant::from("Active"),
                    "IconName" => glib::Variant::from("lele-ram"),
                    "ItemIsMenu" => glib::Variant::from(false),
                    "Menu" => glib::Variant::from(
                        glib::variant::ObjectPath::try_from("/MenuBar").unwrap(),
                    ),
                    _ => glib::Variant::from(""),
                })
                .build()
            {
                sni_reg_id = Some(id);
            }
        }
    }

    if let Ok(menu_node) = gio::DBusNodeInfo::for_xml(DBUSMENU_XML) {
        if let Some(menu_iface) = menu_node.lookup_interface("com.canonical.dbusmenu") {
            let rev_c = menu_rev.clone();
            let auto_state = Rc::new(Cell::new(true));
            let open_cb = callbacks.on_open.clone();
            let clean_cb = callbacks.on_clean.clone();
            let toggle_auto_cb = callbacks.on_toggle_auto.clone();
            let stop_all_cb = callbacks.on_stop_all.clone();

            if let Ok(id) = conn
                .register_object("/MenuBar", &menu_iface)
                .method_call(move |c, _sender, _obj_path, _iface, method, params, invocation| {
                    match method {
                        "AboutToShow" => {
                            invocation.return_value(Some(&(true,).into()));
                        }
                        "GetLayout" => {
                            let parent_id = params.child_value(0).get::<i32>().unwrap_or(0);
                            let reply = build_menu_layout(parent_id, rev_c.get(), auto_state.get());
                            invocation.return_value(Some(&reply));
                        }
                        "GetGroupProperties" => {
                            let ids: Vec<i32> = params.child_value(0).get().unwrap_or_default();
                            let entries: Vec<glib::Variant> = ids
                                .into_iter()
                                .map(|i| {
                                    glib::Variant::tuple_from_iter([
                                        glib::Variant::from(i),
                                        menu_item_props_dict(i, auto_state.get()),
                                    ])
                                })
                                .collect();
                            let arr = glib::Variant::array_from_iter_with_type(
                                glib::VariantTy::new("(ia{sv})").unwrap(),
                                entries,
                            );
                            let reply = glib::Variant::tuple_from_iter([arr]);
                            invocation.return_value(Some(&reply));
                        }
                        "Event" => {
                            let item_id = params.child_value(0).get::<i32>().unwrap_or(0);
                            let event_id = params.child_value(1).get::<String>().unwrap_or_default();
                            if event_id == "clicked" || event_id == "activate" {
                                match item_id {
                                    1 => {
                                        let cb = open_cb.clone();
                                        glib::idle_add_local_once(move || cb());
                                    }
                                    2 => {
                                        let cb = clean_cb.clone();
                                        glib::idle_add_local_once(move || cb());
                                    }
                                    4 => {
                                        let new_val = (toggle_auto_cb)();
                                        auto_state.set(new_val);
                                        let next_rev = rev_c.get().wrapping_add(1);
                                        rev_c.set(next_rev);
                                        let _ = c.emit_signal(
                                            None,
                                            "/MenuBar",
                                            "com.canonical.dbusmenu",
                                            "LayoutUpdated",
                                            Some(&(next_rev, 0i32).into()),
                                        );
                                    }
                                    5 => {
                                        set_autostart_enabled(!is_autostart_enabled());
                                        let next_rev = rev_c.get().wrapping_add(1);
                                        rev_c.set(next_rev);
                                        let _ = c.emit_signal(
                                            None,
                                            "/MenuBar",
                                            "com.canonical.dbusmenu",
                                            "LayoutUpdated",
                                            Some(&(next_rev, 0i32).into()),
                                        );
                                    }
                                    7 => {
                                        let cb = stop_all_cb.clone();
                                        glib::idle_add_local_once(move || cb());
                                    }
                                    _ => {}
                                }
                            }
                            invocation.return_value(None);
                        }
                        _ => invocation.return_value(None),
                    }
                })
                .property(|_conn, _sender, _obj_path, _iface, prop| match prop {
                    "Version" => glib::Variant::from(3u32),
                    "TextDirection" => glib::Variant::from("ltr"),
                    "Status" => glib::Variant::from("normal"),
                    _ => glib::Variant::from(""),
                })
                .build()
            {
                menu_reg_id = Some(id);
            }
        }
    }

    if let Some(unique) = conn.unique_name() {
        let res = conn.call_sync(
            Some("org.kde.StatusNotifierWatcher"),
            "/StatusNotifierWatcher",
            "org.kde.StatusNotifierWatcher",
            "RegisterStatusNotifierItem",
            Some(&glib::Variant::tuple_from_iter([glib::Variant::from(
                unique.as_str(),
            )])),
            None,
            gio::DBusCallFlags::NONE,
            300,
            gio::Cancellable::NONE,
        );
        tray_registered = res.is_ok();
    }

    let notif_cb = callbacks.on_open;
    let tracked_id = last_notif_id.clone();
    let notif_sub_id = conn.signal_subscribe(
        Some("org.freedesktop.Notifications"),
        Some("org.freedesktop.Notifications"),
        Some("ActionInvoked"),
        Some("/org/freedesktop/Notifications"),
        None,
        gio::DBusSignalFlags::NONE,
        move |_conn, _sender, _path, _iface, _signal, params| {
            if let Some(nid) = params.child_value(0).get::<u32>() {
                let action = params.child_value(1).get::<String>().unwrap_or_default();
                if nid == tracked_id.get() && (action == "default" || action == "open") {
                    let cb = notif_cb.clone();
                    glib::idle_add_local_once(move || cb());
                }
            }
        },
    );

    Some(TrayHandle {
        conn,
        _sni_reg_id: sni_reg_id,
        _menu_reg_id: menu_reg_id,
        _notif_sub_id: Some(notif_sub_id),
        tray_registered,
        last_notif_id,
    })
}

/// Sends a clickable desktop notification that opens the GUI when clicked.
pub fn send_notification(handle: Option<&TrayHandle>, summary: &str, body: &str) {
    let Some(h) = handle else {
        return;
    };
    let actions: &[&str] = &["default", "Open Lele RAM"];
    let hints: HashMap<&str, glib::Variant> = HashMap::new();
    let params = glib::Variant::tuple_from_iter([
        glib::Variant::from("Lele RAM"),
        glib::Variant::from(h.last_notif_id.get()),
        glib::Variant::from("lele-ram"),
        glib::Variant::from(summary),
        glib::Variant::from(body),
        glib::Variant::from(actions),
        glib::Variant::from(hints),
        glib::Variant::from(6000i32),
    ]);

    if let Ok(reply) = h.conn.call_sync(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "Notify",
        Some(&params),
        Some(glib::VariantTy::new("(u)").unwrap()),
        gio::DBusCallFlags::NONE,
        500,
        gio::Cancellable::NONE,
    ) {
        if let Some(nid) = reply.child_value(0).get::<u32>() {
            h.last_notif_id.set(nid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dbusmenu_layout_signature_is_valid() {
        let sni = gio::DBusNodeInfo::for_xml(SNI_XML).expect("SNI_XML valid");
        assert!(sni.lookup_interface("org.kde.StatusNotifierItem").is_some());
        let menu = gio::DBusNodeInfo::for_xml(DBUSMENU_XML).expect("DBUSMENU_XML valid");
        assert!(menu.lookup_interface("com.canonical.dbusmenu").is_some());

        let layout = build_menu_layout(0, 1, true);
        assert_eq!(layout.type_().as_str(), "(u(ia{sv}av))");
    }
}
