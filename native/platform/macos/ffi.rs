//! Safe Rust bindings over the native Objective-C macOS bridge (`bridge.m`).
use std::ffi::{c_char, c_void, CString};
use std::ptr;

#[repr(i32)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StatusIcon {
    Idle = 0,
    Listening = 1,
    Working = 2,
    Paused = 3,
    Warning = 4,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OverlayAction {
    Copy,
    Retry,
    Dismiss,
}

impl OverlayAction {
    pub fn from_raw(raw: i32) -> Option<Self> {
        match raw {
            1 => Some(Self::Copy),
            2 => Some(Self::Retry),
            3 => Some(Self::Dismiss),
            _ => None,
        }
    }
}

#[repr(C)]
pub struct Callbacks {
    pub ctx: *mut c_void,
    pub on_hotkey: Option<extern "C" fn(*mut c_void)>,
    pub on_escape: Option<extern "C" fn(*mut c_void)>,
    pub on_wake: Option<extern "C" fn(*mut c_void)>,
    pub on_tick: Option<extern "C" fn(*mut c_void)>,
    pub on_menu_open: Option<extern "C" fn(*mut c_void, *mut c_void)>,
    pub on_menu_action: Option<extern "C" fn(*mut c_void, i32, i32)>,
    pub on_overlay_action: Option<extern "C" fn(*mut c_void, i32)>,
    pub on_shortcut_captured: Option<extern "C" fn(*mut c_void, u16, u8)>,
    pub on_terminate: Option<extern "C" fn(*mut c_void)>,
}

/// Borrowed handle to an `NSMenu` passed during `menuNeedsUpdate:`.
#[derive(Clone, Copy)]
pub struct MenuHandle(*mut c_void);

impl MenuHandle {
    /// Wrap a raw `NSMenu` pointer provided by the Objective-C `on_menu_open` callback.
    pub fn from_raw(raw: *mut c_void) -> Self {
        Self(raw)
    }

    pub fn add_item(self, title: &str, kind: i32, index: i32, checked: bool, enabled: bool) {
        if self.0.is_null() {
            return;
        }
        let title = to_cstring(title);
        // SAFETY: self.0 is a live NSMenu pointer owned by AppKit during menuNeedsUpdate:,
        // and title is a valid NUL-terminated UTF-8 string.
        unsafe {
            dicta_macos_menu_add_item(self.0, title.as_ptr(), kind, index, checked, enabled);
        }
    }

    pub fn add_separator(self) {
        if self.0.is_null() {
            return;
        }
        // SAFETY: self.0 is a live NSMenu pointer owned by AppKit during menuNeedsUpdate:.
        unsafe {
            dicta_macos_menu_add_separator(self.0);
        }
    }

    pub fn add_submenu(self, title: &str) -> Self {
        if self.0.is_null() {
            return Self(ptr::null_mut());
        }
        let title = to_cstring(title);
        // SAFETY: self.0 is a live NSMenu pointer; the returned submenu is retained by the
        // parent menu item for the duration of menuNeedsUpdate:.
        let sub = unsafe { dicta_macos_menu_add_submenu(self.0, title.as_ptr()) };
        Self(sub)
    }
}

/// Owned snapshot of `NSPasteboard.generalPasteboard` taken before synthetic paste.
pub struct PasteboardTransaction {
    snapshot: *mut c_void,
    change_count: i64,
}

impl PasteboardTransaction {
    pub fn prepare(text: &str) -> Option<Self> {
        let text = to_cstring(text);
        let mut snapshot: *mut c_void = ptr::null_mut();
        let mut change_count: i64 = 0;
        // SAFETY: text is NUL-terminated; out pointers are valid writable stack slots.
        let ok = unsafe {
            dicta_macos_pasteboard_prepare(text.as_ptr(), &mut snapshot, &mut change_count)
        };
        if ok && !snapshot.is_null() {
            Some(Self {
                snapshot,
                change_count,
            })
        } else {
            if !snapshot.is_null() {
                // SAFETY: snapshot was retained by bridge.m and not transferred yet.
                unsafe {
                    dicta_macos_pasteboard_free_snapshot(snapshot);
                }
            }
            None
        }
    }

    pub fn restore_if_unchanged(mut self) {
        let snapshot = self.snapshot;
        self.snapshot = ptr::null_mut();
        if !snapshot.is_null() {
            // SAFETY: snapshot was produced by dicta_macos_pasteboard_prepare and is consumed
            // exactly once by dicta_macos_pasteboard_restore_if_unchanged.
            unsafe {
                dicta_macos_pasteboard_restore_if_unchanged(snapshot, self.change_count);
            }
        }
    }
}

impl Drop for PasteboardTransaction {
    fn drop(&mut self) {
        let snapshot = self.snapshot;
        self.snapshot = ptr::null_mut();
        if !snapshot.is_null() {
            // SAFETY: snapshot was produced by dicta_macos_pasteboard_prepare and not yet freed.
            unsafe {
                dicta_macos_pasteboard_free_snapshot(snapshot);
            }
        }
    }
}

extern "C" {
    fn dicta_macos_has_gui_session() -> bool;
    fn dicta_macos_preferred_spanish() -> bool;

    fn dicta_macos_init(callbacks: *const Callbacks) -> bool;
    fn dicta_macos_run();
    fn dicta_macos_stop();
    fn dicta_macos_shutdown();

    fn dicta_macos_wake_main();
    fn dicta_macos_set_timer_active(active: bool);

    fn dicta_macos_set_status_bar(state: i32, tooltip: *const c_char);
    fn dicta_macos_open_menu();
    fn dicta_macos_menu_add_item(
        menu_handle: *mut c_void,
        title: *const c_char,
        kind: i32,
        index: i32,
        checked: bool,
        enabled: bool,
    );
    fn dicta_macos_menu_add_separator(menu_handle: *mut c_void);
    fn dicta_macos_menu_add_submenu(menu_handle: *mut c_void, title: *const c_char) -> *mut c_void;

    fn dicta_macos_register_hotkey(vk: u16, mods: u8) -> bool;
    fn dicta_macos_unregister_hotkey();
    fn dicta_macos_set_escape_tap(enabled: bool);

    fn dicta_macos_overlay_hide();
    fn dicta_macos_overlay_listening(levels: *const f32);
    fn dicta_macos_overlay_processing(phase: f32);
    fn dicta_macos_overlay_success();
    fn dicta_macos_overlay_error(
        message: *const c_char,
        has_text: bool,
        copy_label: *const c_char,
        retry_label: *const c_char,
        dismiss_label: *const c_char,
    );

    fn dicta_macos_frontmost_pid() -> i32;
    fn dicta_macos_ax_trusted(prompt: bool) -> bool;
    fn dicta_macos_modifiers_released() -> bool;

    fn dicta_macos_pasteboard_prepare(
        utf8: *const c_char,
        out_snapshot: *mut *mut c_void,
        out_change_count: *mut i64,
    ) -> bool;
    fn dicta_macos_paste_cmd_v() -> bool;
    fn dicta_macos_pasteboard_restore_if_unchanged(
        snapshot: *mut c_void,
        expected_change_count: i64,
    );
    fn dicta_macos_pasteboard_free_snapshot(snapshot: *mut c_void);
    fn dicta_macos_copy_text(utf8: *const c_char) -> bool;

    fn dicta_macos_open_url(url: *const c_char);
    fn dicta_macos_open_shortcut_picker(
        title: *const c_char,
        prompt: *const c_char,
        cancel_label: *const c_char,
    );
}

fn to_cstring(s: &str) -> CString {
    CString::new(s).unwrap_or_else(|_| {
        let cleaned: Vec<u8> = s.bytes().filter(|&b| b != 0).collect();
        CString::new(cleaned).unwrap_or_default()
    })
}

pub fn has_gui_session() -> bool {
    // SAFETY: stateless CoreGraphics session query.
    unsafe { dicta_macos_has_gui_session() }
}

pub fn preferred_spanish() -> bool {
    // SAFETY: stateless NSLocale preferredLanguages query.
    unsafe { dicta_macos_preferred_spanish() }
}

pub fn init(callbacks: &Callbacks) -> bool {
    // SAFETY: callbacks points to a valid Callbacks struct copied by value in bridge.m.
    unsafe { dicta_macos_init(callbacks as *const Callbacks) }
}

pub fn run() {
    // SAFETY: must be invoked on the main thread after init().
    unsafe { dicta_macos_run() }
}

pub fn stop() {
    // SAFETY: dispatches run loop stop asynchronously onto the main queue.
    unsafe { dicta_macos_stop() }
}

pub fn shutdown() {
    // SAFETY: tears down AppKit/Carbon/CGEventTap resources on the main thread after run().
    unsafe { dicta_macos_shutdown() }
}

pub fn wake_main() {
    // SAFETY: thread-safe GCD dispatch_async to the main queue.
    unsafe { dicta_macos_wake_main() }
}

pub fn set_timer_active(active: bool) {
    // SAFETY: schedules or invalidates the main-runloop NSTimer on the main thread.
    unsafe { dicta_macos_set_timer_active(active) }
}

pub fn set_status_bar(icon: StatusIcon, tooltip: &str) {
    let tooltip = to_cstring(tooltip);
    // SAFETY: tooltip is NUL-terminated; called on the main thread.
    unsafe { dicta_macos_set_status_bar(icon as i32, tooltip.as_ptr()) }
}

pub fn open_menu() {
    // SAFETY: clicks the status item button on the main thread.
    unsafe { dicta_macos_open_menu() }
}

pub fn register_hotkey(vk: u16, mods: u8) -> bool {
    // SAFETY: registers the Carbon global hotkey on the main thread.
    unsafe { dicta_macos_register_hotkey(vk, mods) }
}

pub fn unregister_hotkey() {
    // SAFETY: unregisters any active Carbon global hotkey on the main thread.
    unsafe { dicta_macos_unregister_hotkey() }
}

pub fn set_escape_tap_enabled(enabled: bool) {
    // SAFETY: installs or tears down the scoped Escape CGEventTap on the main runloop.
    unsafe { dicta_macos_set_escape_tap(enabled) }
}

pub fn overlay_hide() {
    // SAFETY: hides the floating NSPanel on the main thread.
    unsafe { dicta_macos_overlay_hide() }
}

pub fn overlay_listening(levels: &[f32; 9]) {
    // SAFETY: levels points to 9 contiguous f32 values read synchronously on the main thread.
    unsafe { dicta_macos_overlay_listening(levels.as_ptr()) }
}

pub fn overlay_processing(phase: f32) {
    // SAFETY: updates the floating NSPanel on the main thread.
    unsafe { dicta_macos_overlay_processing(phase) }
}

pub fn overlay_success() {
    // SAFETY: updates the floating NSPanel on the main thread.
    unsafe { dicta_macos_overlay_success() }
}

pub fn overlay_error(
    message: &str,
    has_text: bool,
    copy_label: &str,
    retry_label: &str,
    dismiss_label: &str,
) {
    let message = to_cstring(message);
    let copy_label = to_cstring(copy_label);
    let retry_label = to_cstring(retry_label);
    let dismiss_label = to_cstring(dismiss_label);
    // SAFETY: all string pointers are valid NUL-terminated UTF-8 strings.
    unsafe {
        dicta_macos_overlay_error(
            message.as_ptr(),
            has_text,
            copy_label.as_ptr(),
            retry_label.as_ptr(),
            dismiss_label.as_ptr(),
        );
    }
}

pub fn frontmost_pid() -> i32 {
    // SAFETY: queries NSWorkspace.sharedWorkspace.frontmostApplication.
    unsafe { dicta_macos_frontmost_pid() }
}

pub fn ax_trusted(prompt: bool) -> bool {
    // SAFETY: calls AXIsProcessTrusted / AXIsProcessTrustedWithOptions.
    unsafe { dicta_macos_ax_trusted(prompt) }
}

pub fn modifiers_released() -> bool {
    // SAFETY: stateless HID modifier state query via CGEventSourceFlagsState.
    unsafe { dicta_macos_modifiers_released() }
}

pub fn paste_cmd_v() -> bool {
    // SAFETY: posts synthetic Cmd+V key events via CGEventPost and releases all CGEvents.
    unsafe { dicta_macos_paste_cmd_v() }
}

pub fn copy_text(text: &str) -> bool {
    let text = to_cstring(text);
    // SAFETY: text is a valid NUL-terminated UTF-8 string.
    unsafe { dicta_macos_copy_text(text.as_ptr()) }
}

pub fn open_url(url: &str) {
    let url = to_cstring(url);
    // SAFETY: url is a valid NUL-terminated UTF-8 string.
    unsafe { dicta_macos_open_url(url.as_ptr()) }
}

pub fn open_shortcut_picker(title: &str, prompt: &str, cancel_label: &str) {
    let title = to_cstring(title);
    let prompt = to_cstring(prompt);
    let cancel_label = to_cstring(cancel_label);
    // SAFETY: all string pointers are valid NUL-terminated UTF-8 strings.
    unsafe {
        dicta_macos_open_shortcut_picker(title.as_ptr(), prompt.as_ptr(), cancel_label.as_ptr());
    }
}
