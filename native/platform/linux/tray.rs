//! Native StatusNotifierItem tray, dbusmenu, and optional Wayland GlobalShortcuts portal.
use super::dbus::{
    cstr_opt, DBusApi, DBusConnection, DBusMessage, DBusMessageIter, SessionBus,
    DBUS_HANDLER_RESULT_HANDLED, DBUS_HANDLER_RESULT_NOT_YET_HANDLED,
    DBUS_MESSAGE_TYPE_METHOD_CALL, DBUS_MESSAGE_TYPE_SIGNAL, DBUS_TYPE_ARRAY, DBUS_TYPE_DICT_ENTRY,
    DBUS_TYPE_INVALID, DBUS_TYPE_STRUCT, DBUS_TYPE_VARIANT,
};
use crate::locale::text as tr;
use std::cell::RefCell;
use std::ffi::{c_int, c_void};
use std::ptr;
use std::rc::Rc;

const ID_DICTATE: i32 = 1;
const ID_PAUSE: i32 = 2;
const ID_MIC_MENU: i32 = 3;
const ID_MODEL_MENU: i32 = 4;
const ID_CLEANUP: i32 = 5;
const ID_AUTOSTART: i32 = 6;
const ID_COPY_LAST: i32 = 7;
const ID_SEPARATOR: i32 = 8;
const ID_QUIT: i32 = 9;
const ID_DEFAULT_MIC: i32 = 100;
const ID_MIC_BASE: i32 = 101;
const ID_MODEL_BASE: i32 = 200;

const SNI_INTROSPECT: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN"
"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node>
  <interface name="org.freedesktop.DBus.Properties">
    <method name="Get"><arg name="interface" type="s" direction="in"/><arg name="property" type="s" direction="in"/><arg name="value" type="v" direction="out"/></method>
    <method name="GetAll"><arg name="interface" type="s" direction="in"/><arg name="properties" type="a{sv}" direction="out"/></method>
  </interface>
  <interface name="org.kde.StatusNotifierItem">
    <method name="Activate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="SecondaryActivate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="ContextMenu"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="Scroll"><arg name="delta" type="i" direction="in"/><arg name="orientation" type="s" direction="in"/></method>
    <property name="Category" type="s" access="read"/>
    <property name="Id" type="s" access="read"/>
    <property name="Title" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="IconName" type="s" access="read"/>
    <property name="IconThemePath" type="s" access="read"/>
    <property name="ItemIsMenu" type="b" access="read"/>
    <property name="Menu" type="o" access="read"/>
    <property name="ToolTip" type="(sa(iiay)ss)" access="read"/>
  </interface>
</node>"#;

const MENU_INTROSPECT: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN"
"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node>
  <interface name="org.freedesktop.DBus.Properties">
    <method name="Get"><arg name="interface" type="s" direction="in"/><arg name="property" type="s" direction="in"/><arg name="value" type="v" direction="out"/></method>
    <method name="GetAll"><arg name="interface" type="s" direction="in"/><arg name="properties" type="a{sv}" direction="out"/></method>
  </interface>
  <interface name="com.canonical.dbusmenu">
    <method name="GetLayout"><arg name="parentId" type="i" direction="in"/><arg name="recursionDepth" type="i" direction="in"/><arg name="propertyNames" type="as" direction="in"/><arg name="revision" type="u" direction="out"/><arg name="layout" type="(ia{sv}av)" direction="out"/></method>
    <method name="GetGroupProperties"><arg name="ids" type="ai" direction="in"/><arg name="propertyNames" type="as" direction="in"/><arg name="properties" type="a(ia{sv})" direction="out"/></method>
    <method name="AboutToShow"><arg name="id" type="i" direction="in"/><arg name="needUpdate" type="b" direction="out"/></method>
    <method name="Event"><arg name="id" type="i" direction="in"/><arg name="eventId" type="s" direction="in"/><arg name="data" type="v" direction="in"/><arg name="timestamp" type="u" direction="in"/></method>
    <method name="EventGroup"><arg name="events" type="a(isvu)" direction="in"/><arg name="idErrors" type="ai" direction="out"/></method>
    <property name="Version" type="u" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="TextDirection" type="s" access="read"/>
  </interface>
</node>"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAction {
    Toggle,
    Cancel,
    PauseToggle,
    CleanupToggle,
    AutostartToggle,
    CopyLast,
    SelectMic(Option<String>),
    SelectModel(usize),
    RefreshMics,
    Quit,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ModelMenuItem {
    pub catalog_index: usize,
    pub label: String,
    pub checked: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct TrayState {
    pub icon_name: &'static str,
    pub tooltip: String,
    pub listening: bool,
    pub paused: bool,
    pub model_ready: bool,
    pub cleanup: bool,
    pub autostart: bool,
    pub has_last_text: bool,
    pub selected_mic: Option<String>,
    pub microphones: Vec<String>,
    pub models: Vec<ModelMenuItem>,
}

struct MenuItem {
    id: i32,
    label: String,
    enabled: bool,
    separator: bool,
    toggle_type: Option<&'static str>,
    toggle_state: i32,
    children: Vec<MenuItem>,
}

impl MenuItem {
    fn action(id: i32, label: impl Into<String>, enabled: bool) -> Self {
        Self {
            id,
            label: label.into(),
            enabled,
            separator: false,
            toggle_type: None,
            toggle_state: 0,
            children: Vec::new(),
        }
    }

    fn toggle(id: i32, label: impl Into<String>, kind: &'static str, checked: bool) -> Self {
        Self {
            id,
            label: label.into(),
            enabled: true,
            separator: false,
            toggle_type: Some(kind),
            toggle_state: i32::from(checked),
            children: Vec::new(),
        }
    }

    fn submenu(id: i32, label: impl Into<String>, children: Vec<MenuItem>) -> Self {
        Self {
            id,
            label: label.into(),
            enabled: true,
            separator: false,
            toggle_type: None,
            toggle_state: 0,
            children,
        }
    }

    fn separator(id: i32) -> Self {
        Self {
            id,
            label: String::new(),
            enabled: true,
            separator: true,
            toggle_type: None,
            toggle_state: 0,
            children: Vec::new(),
        }
    }

    fn find(&self, id: i32) -> Option<&MenuItem> {
        if self.id == id {
            return Some(self);
        }
        for child in &self.children {
            if let Some(found) = child.find(id) {
                return Some(found);
            }
        }
        None
    }

    fn collect_all<'a>(&'a self, out: &mut Vec<&'a MenuItem>) {
        out.push(self);
        for child in &self.children {
            child.collect_all(out);
        }
    }
}

struct TrayInner {
    bus: Rc<SessionBus>,
    bus_name: String,
    state: TrayState,
    revision: u32,
    actions: Vec<TrayAction>,
    portal_bound: bool,
    shortcut_hint: String,
}

impl TrayInner {
    fn menu_root(&self) -> MenuItem {
        let mut mic_children = vec![MenuItem::toggle(
            ID_DEFAULT_MIC,
            tr("Predeterminado del sistema", "System default"),
            "radio",
            self.state.selected_mic.is_none(),
        )];
        for (i, name) in self.state.microphones.iter().enumerate() {
            let checked = self.state.selected_mic.as_deref() == Some(name.as_str());
            mic_children.push(MenuItem::toggle(
                ID_MIC_BASE + i as i32,
                name.clone(),
                "radio",
                checked,
            ));
        }

        let model_children: Vec<MenuItem> = self
            .state
            .models
            .iter()
            .enumerate()
            .map(|(i, item)| {
                MenuItem::toggle(
                    ID_MODEL_BASE + i as i32,
                    item.label.clone(),
                    "radio",
                    item.checked,
                )
            })
            .collect();

        let mut items = vec![
            MenuItem::action(
                ID_DICTATE,
                if self.state.listening {
                    tr("Detener dictado", "Stop dictation")
                } else {
                    tr("Iniciar dictado", "Start dictation")
                },
                !self.state.paused && self.state.model_ready,
            ),
            MenuItem::action(
                ID_PAUSE,
                if self.state.paused {
                    tr("Reanudar", "Resume")
                } else {
                    tr("Pausar", "Pause")
                },
                true,
            ),
            MenuItem::submenu(ID_MIC_MENU, tr("Micrófono", "Microphone"), mic_children),
            MenuItem::submenu(ID_MODEL_MENU, tr("Modelos", "Models"), model_children),
            MenuItem::toggle(
                ID_CLEANUP,
                tr("Limpieza básica", "Basic cleanup"),
                "checkmark",
                self.state.cleanup,
            ),
            MenuItem::toggle(
                ID_AUTOSTART,
                tr("Iniciar automáticamente", "Start automatically"),
                "checkmark",
                self.state.autostart,
            ),
        ];
        if self.state.has_last_text {
            items.push(MenuItem::action(
                ID_COPY_LAST,
                tr("Copiar último resultado", "Copy last result"),
                true,
            ));
        }
        items.push(MenuItem::separator(ID_SEPARATOR));
        items.push(MenuItem::action(ID_QUIT, tr("Salir", "Quit"), true));
        MenuItem::submenu(0, "", items)
    }

    fn handle_click(&mut self, id: i32) {
        match id {
            ID_DICTATE => self.actions.push(TrayAction::Toggle),
            ID_PAUSE => self.actions.push(TrayAction::PauseToggle),
            ID_CLEANUP => self.actions.push(TrayAction::CleanupToggle),
            ID_AUTOSTART => self.actions.push(TrayAction::AutostartToggle),
            ID_COPY_LAST => self.actions.push(TrayAction::CopyLast),
            ID_QUIT => self.actions.push(TrayAction::Quit),
            ID_DEFAULT_MIC => self.actions.push(TrayAction::SelectMic(None)),
            n if (ID_MIC_BASE..ID_MODEL_BASE).contains(&n) => {
                let idx = (n - ID_MIC_BASE) as usize;
                if let Some(name) = self.state.microphones.get(idx) {
                    self.actions.push(TrayAction::SelectMic(Some(name.clone())));
                }
            }
            n if n >= ID_MODEL_BASE => {
                let idx = (n - ID_MODEL_BASE) as usize;
                if let Some(item) = self.state.models.get(idx) {
                    self.actions
                        .push(TrayAction::SelectModel(item.catalog_index));
                }
            }
            _ => {}
        }
    }

    fn register_with_watcher(&self) {
        let api = self.bus.api();
        // SAFETY: sending non-blocking RegisterStatusNotifierItem call.
        unsafe {
            let msg = (api.msg_new_method_call)(
                c"org.kde.StatusNotifierWatcher".as_ptr(),
                c"/StatusNotifierWatcher".as_ptr(),
                c"org.kde.StatusNotifierWatcher".as_ptr(),
                c"RegisterStatusNotifierItem".as_ptr(),
            );
            if !msg.is_null() {
                let mut iter = DBusMessageIter::zeroed();
                (api.iter_init_append)(msg, &mut iter);
                api.append_str(&mut iter, &self.bus_name);
                self.bus.send_and_flush(msg);
            }
        }
    }

    fn start_global_shortcuts_portal(&self) {
        let api = self.bus.api();
        // SAFETY: asynchronous CreateSession call to xdg-desktop-portal GlobalShortcuts.
        unsafe {
            let msg = (api.msg_new_method_call)(
                c"org.freedesktop.portal.Desktop".as_ptr(),
                c"/org/freedesktop/portal/desktop".as_ptr(),
                c"org.freedesktop.portal.GlobalShortcuts".as_ptr(),
                c"CreateSession".as_ptr(),
            );
            if msg.is_null() {
                return;
            }
            let mut iter = DBusMessageIter::zeroed();
            (api.iter_init_append)(msg, &mut iter);
            let mut opts = DBusMessageIter::zeroed();
            (api.iter_open_container)(&mut iter, DBUS_TYPE_ARRAY, c"{sv}".as_ptr(), &mut opts);
            api.append_dict_str(&mut opts, "handle_token", "dicta_gs_init");
            api.append_dict_str(&mut opts, "session_handle_token", "dicta_gs_session");
            (api.iter_close_container)(&mut iter, &mut opts);
            self.bus.send_and_flush(msg);
        }
    }

    fn bind_portal_shortcuts(&self, session_handle: &str) {
        let api = self.bus.api();
        // SAFETY: asynchronous BindShortcuts call on the portal session handle.
        unsafe {
            let msg = (api.msg_new_method_call)(
                c"org.freedesktop.portal.Desktop".as_ptr(),
                c"/org/freedesktop/portal/desktop".as_ptr(),
                c"org.freedesktop.portal.GlobalShortcuts".as_ptr(),
                c"BindShortcuts".as_ptr(),
            );
            if msg.is_null() {
                return;
            }
            let mut iter = DBusMessageIter::zeroed();
            (api.iter_init_append)(msg, &mut iter);
            api.append_path(&mut iter, session_handle);

            let mut shortcuts = DBusMessageIter::zeroed();
            (api.iter_open_container)(
                &mut iter,
                DBUS_TYPE_ARRAY,
                c"(sa{sv})".as_ptr(),
                &mut shortcuts,
            );
            for (id, desc, trigger) in [
                (
                    "toggle",
                    "Start or stop dictation",
                    self.shortcut_hint.as_str(),
                ),
                ("cancel", "Cancel dictation", "Escape"),
            ] {
                let mut st = DBusMessageIter::zeroed();
                (api.iter_open_container)(&mut shortcuts, DBUS_TYPE_STRUCT, ptr::null(), &mut st);
                api.append_str(&mut st, id);
                let mut props = DBusMessageIter::zeroed();
                (api.iter_open_container)(&mut st, DBUS_TYPE_ARRAY, c"{sv}".as_ptr(), &mut props);
                api.append_dict_str(&mut props, "description", desc);
                api.append_dict_str(&mut props, "preferred_trigger", trigger);
                (api.iter_close_container)(&mut st, &mut props);
                (api.iter_close_container)(&mut shortcuts, &mut st);
            }
            (api.iter_close_container)(&mut iter, &mut shortcuts);

            api.append_str(&mut iter, "");
            let mut opts = DBusMessageIter::zeroed();
            (api.iter_open_container)(&mut iter, DBUS_TYPE_ARRAY, c"{sv}".as_ptr(), &mut opts);
            api.append_dict_str(&mut opts, "handle_token", "dicta_gs_bind");
            (api.iter_close_container)(&mut iter, &mut opts);
            self.bus.send_and_flush(msg);
        }
    }
}

pub struct Tray {
    bus: Rc<SessionBus>,
    inner_ptr: *mut RefCell<TrayInner>,
}

impl Tray {
    pub fn register(
        bus: Rc<SessionBus>,
        initial: TrayState,
        enable_portal_shortcuts: bool,
        shortcut_hint: String,
    ) -> Option<Self> {
        let bus_name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
        if !bus.request_name(&bus_name) {
            return None;
        }
        bus.add_match(
            "type='signal',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.kde.StatusNotifierWatcher'",
        );
        if enable_portal_shortcuts {
            bus.add_match(
                "type='signal',interface='org.freedesktop.portal.GlobalShortcuts',member='Activated'",
            );
            bus.add_match(
                "type='signal',interface='org.freedesktop.portal.Request',member='Response'",
            );
        }

        let inner = Box::new(RefCell::new(TrayInner {
            bus: Rc::clone(&bus),
            bus_name,
            state: initial,
            revision: 1,
            actions: Vec::new(),
            portal_bound: false,
            shortcut_hint,
        }));
        let inner_ptr = Box::into_raw(inner);
        if !bus.add_filter(dbus_filter, inner_ptr.cast()) {
            // SAFETY: filter was not added, so reclaim Box immediately.
            unsafe {
                drop(Box::from_raw(inner_ptr));
            }
            return None;
        }

        // SAFETY: inner_ptr is valid and exclusively owned by Self on this thread.
        unsafe {
            let guard = (*inner_ptr).borrow();
            guard.register_with_watcher();
            if enable_portal_shortcuts {
                guard.start_global_shortcuts_portal();
            }
        }
        Some(Self { bus, inner_ptr })
    }

    pub fn update(&self, next: TrayState) {
        // SAFETY: inner_ptr lives for the lifetime of Self on the main thread.
        let (icon_changed, tip_changed, menu_changed, rev) = unsafe {
            let mut inner = (*self.inner_ptr).borrow_mut();
            let icon_changed = inner.state.icon_name != next.icon_name;
            let tip_changed = inner.state.tooltip != next.tooltip;
            let menu_changed = inner.state != next;
            if menu_changed {
                inner.state = next;
                inner.revision = inner.revision.wrapping_add(1).max(1);
            }
            (icon_changed, tip_changed, menu_changed, inner.revision)
        };
        let api = self.bus.api();
        // SAFETY: emitting standard StatusNotifierItem and dbusmenu signals.
        unsafe {
            if icon_changed {
                let sig = (api.msg_new_signal)(
                    c"/StatusNotifierItem".as_ptr(),
                    c"org.kde.StatusNotifierItem".as_ptr(),
                    c"NewIcon".as_ptr(),
                );
                self.bus.send_and_flush(sig);
            }
            if tip_changed {
                let sig = (api.msg_new_signal)(
                    c"/StatusNotifierItem".as_ptr(),
                    c"org.kde.StatusNotifierItem".as_ptr(),
                    c"NewToolTip".as_ptr(),
                );
                self.bus.send_and_flush(sig);
            }
            if menu_changed {
                let sig = (api.msg_new_signal)(
                    c"/MenuBar".as_ptr(),
                    c"com.canonical.dbusmenu".as_ptr(),
                    c"LayoutUpdated".as_ptr(),
                );
                if !sig.is_null() {
                    let mut iter = DBusMessageIter::zeroed();
                    (api.iter_init_append)(sig, &mut iter);
                    api.append_u32(&mut iter, rev);
                    api.append_i32(&mut iter, 0);
                    self.bus.send_and_flush(sig);
                }
            }
        }
    }

    pub fn take_actions(&self) -> Vec<TrayAction> {
        // SAFETY: inner_ptr is valid on the main thread.
        unsafe { std::mem::take(&mut (*self.inner_ptr).borrow_mut().actions) }
    }

    pub fn portal_bound(&self) -> bool {
        // SAFETY: inner_ptr is valid on the main thread.
        unsafe { (*self.inner_ptr).borrow().portal_bound }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.bus.remove_filter(dbus_filter, self.inner_ptr.cast());
        // SAFETY: filter has been removed so libdbus will never dereference inner_ptr again.
        unsafe {
            drop(Box::from_raw(self.inner_ptr));
        }
    }
}

unsafe extern "C" fn dbus_filter(
    _conn: *mut DBusConnection,
    msg: *mut DBusMessage,
    user_data: *mut c_void,
) -> c_int {
    if user_data.is_null() || msg.is_null() {
        return DBUS_HANDLER_RESULT_NOT_YET_HANDLED;
    }
    let cell = &*(user_data as *const RefCell<TrayInner>);
    let Ok(mut inner) = cell.try_borrow_mut() else {
        return DBUS_HANDLER_RESULT_NOT_YET_HANDLED;
    };
    let bus = Rc::clone(&inner.bus);
    let api = bus.api();
    let msg_type = (api.msg_get_type)(msg);
    let path = cstr_opt((api.msg_get_path)(msg)).unwrap_or("");
    let iface = cstr_opt((api.msg_get_interface)(msg)).unwrap_or("");
    let member = cstr_opt((api.msg_get_member)(msg)).unwrap_or("");

    if msg_type == DBUS_MESSAGE_TYPE_SIGNAL {
        if iface == "org.freedesktop.DBus" && member == "NameOwnerChanged" {
            let mut it = DBusMessageIter::zeroed();
            if (api.iter_init)(msg, &mut it) != 0 {
                let name = api.read_str(&mut it);
                let _ = (api.iter_next)(&mut it);
                let _ = (api.iter_next)(&mut it);
                let new_owner = api.read_str(&mut it);
                if name.as_deref() == Some("org.kde.StatusNotifierWatcher")
                    && new_owner.as_deref().is_some_and(|s| !s.is_empty())
                {
                    inner.register_with_watcher();
                }
            }
        } else if iface == "org.freedesktop.portal.GlobalShortcuts" && member == "Activated" {
            let mut it = DBusMessageIter::zeroed();
            if (api.iter_init)(msg, &mut it) != 0 && (api.iter_next)(&mut it) != 0 {
                match api.read_str(&mut it).as_deref() {
                    Some("toggle") => inner.actions.push(TrayAction::Toggle),
                    Some("cancel") => inner.actions.push(TrayAction::Cancel),
                    _ => {}
                }
            }
        } else if iface == "org.freedesktop.portal.Request"
            && member == "Response"
            && path.ends_with("/dicta_gs_init")
        {
            if let Some(session_handle) = parse_portal_session_handle(api, msg) {
                inner.portal_bound = true;
                inner.bind_portal_shortcuts(&session_handle);
            }
        }
        return DBUS_HANDLER_RESULT_NOT_YET_HANDLED;
    }

    if msg_type != DBUS_MESSAGE_TYPE_METHOD_CALL {
        return DBUS_HANDLER_RESULT_NOT_YET_HANDLED;
    }

    if path == "/StatusNotifierItem" {
        return handle_sni(api, &bus, &mut inner, msg, iface, member);
    }
    if path == "/MenuBar" {
        return handle_menu(api, &bus, &mut inner, msg, iface, member);
    }
    DBUS_HANDLER_RESULT_NOT_YET_HANDLED
}

unsafe fn parse_portal_session_handle(api: &DBusApi, msg: *mut DBusMessage) -> Option<String> {
    let mut it = DBusMessageIter::zeroed();
    if (api.iter_init)(msg, &mut it) == 0 {
        return None;
    }
    if api.read_u32(&mut it)? != 0 {
        return None;
    }
    if (api.iter_next)(&mut it) == 0 || (api.iter_get_arg_type)(&mut it) != DBUS_TYPE_ARRAY {
        return None;
    }
    let mut dict = DBusMessageIter::zeroed();
    (api.iter_recurse)(&mut it, &mut dict);
    while (api.iter_get_arg_type)(&mut dict) == DBUS_TYPE_DICT_ENTRY {
        let mut entry = DBusMessageIter::zeroed();
        (api.iter_recurse)(&mut dict, &mut entry);
        let key = api.read_str(&mut entry);
        if key.as_deref() == Some("session_handle")
            && (api.iter_next)(&mut entry) != 0
            && (api.iter_get_arg_type)(&mut entry) == DBUS_TYPE_VARIANT
        {
            let mut var = DBusMessageIter::zeroed();
            (api.iter_recurse)(&mut entry, &mut var);
            return api.read_str(&mut var);
        }
        let _ = (api.iter_next)(&mut dict);
    }
    None
}

unsafe fn handle_sni(
    api: &DBusApi,
    bus: &SessionBus,
    inner: &mut TrayInner,
    msg: *mut DBusMessage,
    iface: &str,
    member: &str,
) -> c_int {
    if iface == "org.freedesktop.DBus.Introspectable" && member == "Introspect" {
        send_string_reply(api, bus, msg, SNI_INTROSPECT);
        return DBUS_HANDLER_RESULT_HANDLED;
    }
    if iface == "org.freedesktop.DBus.Properties" {
        if member == "Get" {
            let mut it = DBusMessageIter::zeroed();
            if (api.iter_init)(msg, &mut it) != 0 && (api.iter_next)(&mut it) != 0 {
                if let Some(prop) = api.read_str(&mut it) {
                    let reply = (api.msg_new_method_return)(msg);
                    if !reply.is_null() {
                        let mut out = DBusMessageIter::zeroed();
                        (api.iter_init_append)(reply, &mut out);
                        append_sni_property_variant(api, &inner.state, &mut out, &prop);
                        bus.send_and_flush(reply);
                        return DBUS_HANDLER_RESULT_HANDLED;
                    }
                }
            }
        } else if member == "GetAll" {
            let reply = (api.msg_new_method_return)(msg);
            if !reply.is_null() {
                let mut out = DBusMessageIter::zeroed();
                (api.iter_init_append)(reply, &mut out);
                let mut dict = DBusMessageIter::zeroed();
                (api.iter_open_container)(&mut out, DBUS_TYPE_ARRAY, c"{sv}".as_ptr(), &mut dict);
                for prop in [
                    "Category",
                    "Id",
                    "Title",
                    "Status",
                    "IconName",
                    "IconThemePath",
                    "ItemIsMenu",
                    "Menu",
                    "ToolTip",
                ] {
                    let mut entry = DBusMessageIter::zeroed();
                    (api.iter_open_container)(
                        &mut dict,
                        DBUS_TYPE_DICT_ENTRY,
                        ptr::null(),
                        &mut entry,
                    );
                    api.append_str(&mut entry, prop);
                    append_sni_property_variant(api, &inner.state, &mut entry, prop);
                    (api.iter_close_container)(&mut dict, &mut entry);
                }
                (api.iter_close_container)(&mut out, &mut dict);
                bus.send_and_flush(reply);
                return DBUS_HANDLER_RESULT_HANDLED;
            }
        }
    }
    if iface == "org.kde.StatusNotifierItem" {
        match member {
            "Activate" => inner.actions.push(TrayAction::Toggle),
            "SecondaryActivate" => inner.actions.push(TrayAction::PauseToggle),
            "ContextMenu" | "Scroll" => {}
            _ => return DBUS_HANDLER_RESULT_NOT_YET_HANDLED,
        }
        let reply = (api.msg_new_method_return)(msg);
        bus.send_and_flush(reply);
        return DBUS_HANDLER_RESULT_HANDLED;
    }
    DBUS_HANDLER_RESULT_NOT_YET_HANDLED
}

unsafe fn append_sni_property_variant(
    api: &DBusApi,
    state: &TrayState,
    iter: &mut DBusMessageIter,
    prop: &str,
) {
    match prop {
        "Category" => api.append_variant_str(iter, "ApplicationStatus"),
        "Id" => api.append_variant_str(iter, "dicta"),
        "Title" => api.append_variant_str(iter, "Dicta"),
        "Status" => api.append_variant_str(iter, "Active"),
        "IconName" => api.append_variant_str(iter, state.icon_name),
        "IconThemePath" => api.append_variant_str(iter, ""),
        "ItemIsMenu" => api.append_variant_bool(iter, false),
        "Menu" => api.append_variant_path(iter, "/MenuBar"),
        "ToolTip" => {
            let mut var = DBusMessageIter::zeroed();
            (api.iter_open_container)(iter, DBUS_TYPE_VARIANT, c"(sa(iiay)ss)".as_ptr(), &mut var);
            let mut st = DBusMessageIter::zeroed();
            (api.iter_open_container)(&mut var, DBUS_TYPE_STRUCT, ptr::null(), &mut st);
            api.append_str(&mut st, state.icon_name);
            let mut pix = DBusMessageIter::zeroed();
            (api.iter_open_container)(&mut st, DBUS_TYPE_ARRAY, c"(iiay)".as_ptr(), &mut pix);
            (api.iter_close_container)(&mut st, &mut pix);
            api.append_str(&mut st, "Dicta");
            api.append_str(&mut st, &state.tooltip);
            (api.iter_close_container)(&mut var, &mut st);
            (api.iter_close_container)(iter, &mut var);
        }
        _ => api.append_variant_str(iter, ""),
    }
}

unsafe fn handle_menu(
    api: &DBusApi,
    bus: &SessionBus,
    inner: &mut TrayInner,
    msg: *mut DBusMessage,
    iface: &str,
    member: &str,
) -> c_int {
    if iface == "org.freedesktop.DBus.Introspectable" && member == "Introspect" {
        send_string_reply(api, bus, msg, MENU_INTROSPECT);
        return DBUS_HANDLER_RESULT_HANDLED;
    }
    if iface == "org.freedesktop.DBus.Properties" {
        if member == "Get" {
            let mut it = DBusMessageIter::zeroed();
            if (api.iter_init)(msg, &mut it) != 0 && (api.iter_next)(&mut it) != 0 {
                if let Some(prop) = api.read_str(&mut it) {
                    let reply = (api.msg_new_method_return)(msg);
                    if !reply.is_null() {
                        let mut out = DBusMessageIter::zeroed();
                        (api.iter_init_append)(reply, &mut out);
                        match prop.as_str() {
                            "Version" => api.append_variant_u32(&mut out, 3),
                            "Status" => api.append_variant_str(&mut out, "normal"),
                            "TextDirection" => api.append_variant_str(&mut out, "ltr"),
                            _ => api.append_variant_str(&mut out, ""),
                        }
                        bus.send_and_flush(reply);
                        return DBUS_HANDLER_RESULT_HANDLED;
                    }
                }
            }
        } else if member == "GetAll" {
            let reply = (api.msg_new_method_return)(msg);
            if !reply.is_null() {
                let mut out = DBusMessageIter::zeroed();
                (api.iter_init_append)(reply, &mut out);
                let mut dict = DBusMessageIter::zeroed();
                (api.iter_open_container)(&mut out, DBUS_TYPE_ARRAY, c"{sv}".as_ptr(), &mut dict);
                let mut ver = DBusMessageIter::zeroed();
                (api.iter_open_container)(&mut dict, DBUS_TYPE_DICT_ENTRY, ptr::null(), &mut ver);
                api.append_str(&mut ver, "Version");
                api.append_variant_u32(&mut ver, 3);
                (api.iter_close_container)(&mut dict, &mut ver);
                api.append_dict_str(&mut dict, "Status", "normal");
                api.append_dict_str(&mut dict, "TextDirection", "ltr");
                (api.iter_close_container)(&mut out, &mut dict);
                bus.send_and_flush(reply);
                return DBUS_HANDLER_RESULT_HANDLED;
            }
        }
    }
    if iface != "com.canonical.dbusmenu" {
        return DBUS_HANDLER_RESULT_NOT_YET_HANDLED;
    }
    match member {
        "GetLayout" => {
            let mut it = DBusMessageIter::zeroed();
            let mut parent_id = 0_i32;
            let mut depth = -1_i32;
            if (api.iter_init)(msg, &mut it) != 0 {
                parent_id = api.read_i32(&mut it).unwrap_or(0);
                if (api.iter_next)(&mut it) != 0 {
                    depth = api.read_i32(&mut it).unwrap_or(-1);
                }
            }
            let root = inner.menu_root();
            let target = root.find(parent_id).unwrap_or(&root);
            let reply = (api.msg_new_method_return)(msg);
            if !reply.is_null() {
                let mut out = DBusMessageIter::zeroed();
                (api.iter_init_append)(reply, &mut out);
                api.append_u32(&mut out, inner.revision);
                append_menu_item(api, &mut out, target, depth);
                bus.send_and_flush(reply);
            }
            DBUS_HANDLER_RESULT_HANDLED
        }
        "GetGroupProperties" => {
            let mut requested = Vec::new();
            let mut it = DBusMessageIter::zeroed();
            if (api.iter_init)(msg, &mut it) != 0
                && (api.iter_get_arg_type)(&mut it) == DBUS_TYPE_ARRAY
            {
                let mut arr = DBusMessageIter::zeroed();
                (api.iter_recurse)(&mut it, &mut arr);
                while (api.iter_get_arg_type)(&mut arr) != DBUS_TYPE_INVALID {
                    if let Some(id) = api.read_i32(&mut arr) {
                        requested.push(id);
                    }
                    let _ = (api.iter_next)(&mut arr);
                }
            }
            let root = inner.menu_root();
            let mut all = Vec::new();
            root.collect_all(&mut all);
            let reply = (api.msg_new_method_return)(msg);
            if !reply.is_null() {
                let mut out = DBusMessageIter::zeroed();
                (api.iter_init_append)(reply, &mut out);
                let mut arr = DBusMessageIter::zeroed();
                (api.iter_open_container)(
                    &mut out,
                    DBUS_TYPE_ARRAY,
                    c"(ia{sv})".as_ptr(),
                    &mut arr,
                );
                for item in all {
                    if requested.is_empty() || requested.contains(&item.id) {
                        let mut st = DBusMessageIter::zeroed();
                        (api.iter_open_container)(&mut arr, DBUS_TYPE_STRUCT, ptr::null(), &mut st);
                        api.append_i32(&mut st, item.id);
                        append_menu_props(api, &mut st, item);
                        (api.iter_close_container)(&mut arr, &mut st);
                    }
                }
                (api.iter_close_container)(&mut out, &mut arr);
                bus.send_and_flush(reply);
            }
            DBUS_HANDLER_RESULT_HANDLED
        }
        "AboutToShow" => {
            let mut it = DBusMessageIter::zeroed();
            if (api.iter_init)(msg, &mut it) != 0 {
                let id = api.read_i32(&mut it).unwrap_or(0);
                if id == 0 || id == ID_MIC_MENU {
                    inner.actions.push(TrayAction::RefreshMics);
                }
            }
            let reply = (api.msg_new_method_return)(msg);
            if !reply.is_null() {
                let mut out = DBusMessageIter::zeroed();
                (api.iter_init_append)(reply, &mut out);
                api.append_bool(&mut out, false);
                bus.send_and_flush(reply);
            }
            DBUS_HANDLER_RESULT_HANDLED
        }
        "Event" => {
            let mut it = DBusMessageIter::zeroed();
            if (api.iter_init)(msg, &mut it) != 0 {
                let id = api.read_i32(&mut it).unwrap_or(-1);
                if (api.iter_next)(&mut it) != 0
                    && api.read_str(&mut it).as_deref() == Some("clicked")
                {
                    inner.handle_click(id);
                }
            }
            let reply = (api.msg_new_method_return)(msg);
            bus.send_and_flush(reply);
            DBUS_HANDLER_RESULT_HANDLED
        }
        "EventGroup" => {
            let mut it = DBusMessageIter::zeroed();
            if (api.iter_init)(msg, &mut it) != 0
                && (api.iter_get_arg_type)(&mut it) == DBUS_TYPE_ARRAY
            {
                let mut arr = DBusMessageIter::zeroed();
                (api.iter_recurse)(&mut it, &mut arr);
                while (api.iter_get_arg_type)(&mut arr) == DBUS_TYPE_STRUCT {
                    let mut st = DBusMessageIter::zeroed();
                    (api.iter_recurse)(&mut arr, &mut st);
                    let id = api.read_i32(&mut st).unwrap_or(-1);
                    if (api.iter_next)(&mut st) != 0
                        && api.read_str(&mut st).as_deref() == Some("clicked")
                    {
                        inner.handle_click(id);
                    }
                    let _ = (api.iter_next)(&mut arr);
                }
            }
            let reply = (api.msg_new_method_return)(msg);
            if !reply.is_null() {
                let mut out = DBusMessageIter::zeroed();
                (api.iter_init_append)(reply, &mut out);
                let mut errs = DBusMessageIter::zeroed();
                (api.iter_open_container)(&mut out, DBUS_TYPE_ARRAY, c"i".as_ptr(), &mut errs);
                (api.iter_close_container)(&mut out, &mut errs);
                bus.send_and_flush(reply);
            }
            DBUS_HANDLER_RESULT_HANDLED
        }
        _ => DBUS_HANDLER_RESULT_NOT_YET_HANDLED,
    }
}

unsafe fn send_string_reply(api: &DBusApi, bus: &SessionBus, msg: *mut DBusMessage, text: &str) {
    let reply = (api.msg_new_method_return)(msg);
    if !reply.is_null() {
        let mut out = DBusMessageIter::zeroed();
        (api.iter_init_append)(reply, &mut out);
        api.append_str(&mut out, text);
        bus.send_and_flush(reply);
    }
}

unsafe fn append_menu_props(api: &DBusApi, iter: &mut DBusMessageIter, item: &MenuItem) {
    let mut dict = DBusMessageIter::zeroed();
    (api.iter_open_container)(iter, DBUS_TYPE_ARRAY, c"{sv}".as_ptr(), &mut dict);
    if item.separator {
        api.append_dict_str(&mut dict, "type", "separator");
    } else {
        if !item.label.is_empty() {
            api.append_dict_str(&mut dict, "label", &item.label);
        }
        api.append_dict_bool(&mut dict, "enabled", item.enabled);
        api.append_dict_bool(&mut dict, "visible", true);
        if let Some(kind) = item.toggle_type {
            api.append_dict_str(&mut dict, "toggle-type", kind);
            api.append_dict_i32(&mut dict, "toggle-state", item.toggle_state);
        }
        if !item.children.is_empty() {
            api.append_dict_str(&mut dict, "children-display", "submenu");
        }
    }
    (api.iter_close_container)(iter, &mut dict);
}

unsafe fn append_menu_item(api: &DBusApi, iter: &mut DBusMessageIter, item: &MenuItem, depth: i32) {
    let mut st = DBusMessageIter::zeroed();
    (api.iter_open_container)(iter, DBUS_TYPE_STRUCT, ptr::null(), &mut st);
    api.append_i32(&mut st, item.id);
    append_menu_props(api, &mut st, item);
    let mut children = DBusMessageIter::zeroed();
    (api.iter_open_container)(&mut st, DBUS_TYPE_ARRAY, c"v".as_ptr(), &mut children);
    if depth != 0 {
        let next_depth = if depth > 0 { depth - 1 } else { -1 };
        for child in &item.children {
            let mut var = DBusMessageIter::zeroed();
            (api.iter_open_container)(
                &mut children,
                DBUS_TYPE_VARIANT,
                c"(ia{sv}av)".as_ptr(),
                &mut var,
            );
            append_menu_item(api, &mut var, child, next_depth);
            (api.iter_close_container)(&mut children, &mut var);
        }
    }
    (api.iter_close_container)(&mut st, &mut children);
    (api.iter_close_container)(iter, &mut st);
}
