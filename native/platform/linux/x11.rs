//! Runtime-loaded X11 hotkey grab, focus inspection, and XTest paste injection.
use super::sys::DynLib;
use crate::config::Config;
use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::ptr;
use std::sync::atomic::{AtomicU8, Ordering};

pub(crate) type Display = c_void;
pub(crate) type Window = c_ulong;
pub(crate) type Atom = c_ulong;
pub(crate) type KeySym = c_ulong;
pub(crate) type Time = c_ulong;

const KEY_PRESS: c_int = 2;
const KEY_RELEASE: c_int = 3;
pub(crate) const SELECTION_CLEAR: c_int = 29;
pub(crate) const SELECTION_REQUEST: c_int = 30;
pub(crate) const SELECTION_NOTIFY: c_int = 31;

const GRAB_MODE_ASYNC: c_int = 1;
const SHIFT_MASK: c_uint = 1 << 0;
const LOCK_MASK: c_uint = 1 << 1;
const CONTROL_MASK: c_uint = 1 << 2;
const MOD1_MASK: c_uint = 1 << 3;
const MOD2_MASK: c_uint = 1 << 4;
const MOD_CHECK_MASK: c_uint = SHIFT_MASK | CONTROL_MASK | MOD1_MASK;
const LOCK_VARIANTS: [c_uint; 4] = [0, LOCK_MASK, MOD2_MASK, LOCK_MASK | MOD2_MASK];

pub(crate) const PROP_MODE_REPLACE: c_int = 0;
pub(crate) const XA_ATOM: Atom = 4;
pub(crate) const XA_STRING: Atom = 31;
const XA_WM_CLASS: Atom = 67;
const ANY_PROPERTY_TYPE: Atom = 0;
pub(crate) const CURRENT_TIME: Time = 0;

const XK_ESCAPE: KeySym = 0xff1b;
const XK_SHIFT_L: KeySym = 0xffe1;
const XK_SHIFT_R: KeySym = 0xffe2;
const XK_CONTROL_L: KeySym = 0xffe3;
const XK_CONTROL_R: KeySym = 0xffe4;
const XK_ALT_L: KeySym = 0xffe9;
const XK_ALT_R: KeySym = 0xffea;
const XK_SUPER_L: KeySym = 0xffeb;
const XK_SUPER_R: KeySym = 0xffec;
const XK_V: KeySym = 0x0076;

const BAD_ACCESS: u8 = 10;

#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)] // Matches Xlib XKeyEvent C ABI layout.
pub(crate) struct XKeyEvent {
    pub type_: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: *mut Display,
    pub window: Window,
    pub root: Window,
    pub subwindow: Window,
    pub time: Time,
    pub x: c_int,
    pub y: c_int,
    pub x_root: c_int,
    pub y_root: c_int,
    pub state: c_uint,
    pub keycode: c_uint,
    pub same_screen: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)] // Matches Xlib XSelectionRequestEvent C ABI layout.
pub(crate) struct XSelectionRequestEvent {
    pub type_: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: *mut Display,
    pub owner: Window,
    pub requestor: Window,
    pub selection: Atom,
    pub target: Atom,
    pub property: Atom,
    pub time: Time,
}

#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)] // Matches Xlib XSelectionClearEvent C ABI layout.
pub(crate) struct XSelectionClearEvent {
    pub type_: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: *mut Display,
    pub window: Window,
    pub selection: Atom,
    pub time: Time,
}

#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)] // Matches Xlib XSelectionEvent C ABI layout.
pub(crate) struct XSelectionEvent {
    pub type_: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: *mut Display,
    pub requestor: Window,
    pub selection: Atom,
    pub target: Atom,
    pub property: Atom,
    pub time: Time,
}

#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)] // Matches Xlib XEvent C ABI union size and layout.
pub(crate) union XEvent {
    pub type_: c_int,
    pub key: XKeyEvent,
    pub selection_request: XSelectionRequestEvent,
    pub selection_clear: XSelectionClearEvent,
    pub selection: XSelectionEvent,
    pub pad: [c_long; 24],
}

#[repr(C)]
#[allow(dead_code)] // Matches Xlib XErrorEvent C ABI layout.
struct XErrorEvent {
    type_: c_int,
    display: *mut Display,
    resourceid: c_ulong,
    serial: c_ulong,
    error_code: u8,
    request_code: u8,
    minor_code: u8,
}

type XErrorHandler = unsafe extern "C" fn(*mut Display, *mut XErrorEvent) -> c_int;

static LAST_X11_ERROR: AtomicU8 = AtomicU8::new(0);

unsafe extern "C" fn non_aborting_error_handler(
    _display: *mut Display,
    error: *mut XErrorEvent,
) -> c_int {
    if !error.is_null() {
        LAST_X11_ERROR.store((*error).error_code, Ordering::SeqCst);
    }
    0
}

type XOpenDisplayFn = unsafe extern "C" fn(*const c_char) -> *mut Display;
type XCloseDisplayFn = unsafe extern "C" fn(*mut Display) -> c_int;
type XConnectionNumberFn = unsafe extern "C" fn(*mut Display) -> c_int;
type XDefaultRootWindowFn = unsafe extern "C" fn(*mut Display) -> Window;
type XKeysymToKeycodeFn = unsafe extern "C" fn(*mut Display, KeySym) -> u8;
type XGrabKeyFn =
    unsafe extern "C" fn(*mut Display, c_int, c_uint, Window, c_int, c_int, c_int) -> c_int;
type XUngrabKeyFn = unsafe extern "C" fn(*mut Display, c_int, c_uint, Window) -> c_int;
type XSyncFn = unsafe extern "C" fn(*mut Display, c_int) -> c_int;
type XFlushFn = unsafe extern "C" fn(*mut Display) -> c_int;
type XPendingFn = unsafe extern "C" fn(*mut Display) -> c_int;
type XNextEventFn = unsafe extern "C" fn(*mut Display, *mut XEvent) -> c_int;
type XPeekEventFn = unsafe extern "C" fn(*mut Display, *mut XEvent) -> c_int;
type XGetInputFocusFn = unsafe extern "C" fn(*mut Display, *mut Window, *mut c_int) -> c_int;
type XQueryTreeFn = unsafe extern "C" fn(
    *mut Display,
    Window,
    *mut Window,
    *mut Window,
    *mut *mut Window,
    *mut c_uint,
) -> c_int;
type XGetWindowPropertyFn = unsafe extern "C" fn(
    *mut Display,
    Window,
    Atom,
    c_long,
    c_long,
    c_int,
    Atom,
    *mut Atom,
    *mut c_int,
    *mut c_ulong,
    *mut c_ulong,
    *mut *mut u8,
) -> c_int;
type XFreeFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XQueryKeymapFn = unsafe extern "C" fn(*mut Display, *mut u8) -> c_int;
type XSetErrorHandlerFn = unsafe extern "C" fn(Option<XErrorHandler>) -> Option<XErrorHandler>;
type XTestFakeKeyEventFn = unsafe extern "C" fn(*mut Display, c_uint, c_int, c_ulong) -> c_int;

struct X11Api {
    _lib: DynLib,
    open_display: XOpenDisplayFn,
    close_display: XCloseDisplayFn,
    connection_number: XConnectionNumberFn,
    default_root_window: XDefaultRootWindowFn,
    keysym_to_keycode: XKeysymToKeycodeFn,
    grab_key: XGrabKeyFn,
    ungrab_key: XUngrabKeyFn,
    sync: XSyncFn,
    flush: XFlushFn,
    pending: XPendingFn,
    next_event: XNextEventFn,
    peek_event: XPeekEventFn,
    get_input_focus: XGetInputFocusFn,
    query_tree: XQueryTreeFn,
    get_window_property: XGetWindowPropertyFn,
    free: XFreeFn,
    query_keymap: XQueryKeymapFn,
    set_error_handler: XSetErrorHandlerFn,
}

impl X11Api {
    fn load() -> Option<Self> {
        let lib = DynLib::open("libX11.so.6")?;
        // SAFETY: each symbol signature matches libX11's C ABI.
        unsafe {
            Some(Self {
                open_display: lib.symbol(c"XOpenDisplay")?,
                close_display: lib.symbol(c"XCloseDisplay")?,
                connection_number: lib.symbol(c"XConnectionNumber")?,
                default_root_window: lib.symbol(c"XDefaultRootWindow")?,
                keysym_to_keycode: lib.symbol(c"XKeysymToKeycode")?,
                grab_key: lib.symbol(c"XGrabKey")?,
                ungrab_key: lib.symbol(c"XUngrabKey")?,
                sync: lib.symbol(c"XSync")?,
                flush: lib.symbol(c"XFlush")?,
                pending: lib.symbol(c"XPending")?,
                next_event: lib.symbol(c"XNextEvent")?,
                peek_event: lib.symbol(c"XPeekEvent")?,
                get_input_focus: lib.symbol(c"XGetInputFocus")?,
                query_tree: lib.symbol(c"XQueryTree")?,
                get_window_property: lib.symbol(c"XGetWindowProperty")?,
                free: lib.symbol(c"XFree")?,
                query_keymap: lib.symbol(c"XQueryKeymap")?,
                set_error_handler: lib.symbol(c"XSetErrorHandler")?,
                _lib: lib,
            })
        }
    }
}

struct XTestApi {
    _lib: DynLib,
    fake_key_event: XTestFakeKeyEventFn,
}

impl XTestApi {
    fn load() -> Option<Self> {
        let lib = DynLib::open("libXtst.so.6")?;
        // SAFETY: symbol signature matches libXtst's XTestFakeKeyEvent C ABI.
        let fake_key_event = unsafe { lib.symbol(c"XTestFakeKeyEvent")? };
        Some(Self {
            _lib: lib,
            fake_key_event,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum X11Event {
    Toggle,
    Cancel,
}

pub fn vk_to_keysym(vk: u16) -> Option<u64> {
    match vk {
        0x20 => Some(0x0020),
        0x09 => Some(0xff09),
        0x0D => Some(0xff0d),
        0x1B => Some(0xff1b),
        0x70..=0x87 => Some(0xffbe + u64::from(vk - 0x70)),
        0x41..=0x5A => Some(0x0061 + u64::from(vk - 0x41)),
        0x30..=0x39 => Some(0x0030 + u64::from(vk - 0x30)),
        _ => None,
    }
}

pub fn modifiers_to_mask(mods: u8) -> u32 {
    let mut mask = 0;
    if mods & 1 != 0 {
        mask |= SHIFT_MASK;
    }
    if mods & 2 != 0 {
        mask |= CONTROL_MASK;
    }
    if mods & 4 != 0 {
        mask |= MOD1_MASK;
    }
    mask
}

pub fn is_terminal_class(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    matches!(
        lower.as_str(),
        "kitty"
            | "alacritty"
            | "foot"
            | "wezterm"
            | "gnome-terminal"
            | "gnome-terminal-server"
            | "konsole"
            | "xterm"
            | "uxterm"
            | "urxvt"
            | "tilix"
            | "xfce4-terminal"
            | "terminator"
            | "st"
            | "st-256color"
            | "ghostty"
            | "rio"
            | "warp"
            | "warpterminal"
    ) || lower.ends_with(".wezterm")
        || lower.ends_with(".ghostty")
        || lower.ends_with(".warp")
        || lower.starts_with("gnome-terminal")
        || lower.starts_with("xfce4-terminal")
}

pub struct X11 {
    display: *mut Display,
    root: Window,
    api: X11Api,
    xtst: Option<XTestApi>,
    hotkey_keycode: c_uint,
    hotkey_mask: c_uint,
    hotkey_grabbed: bool,
    escape_keycode: c_uint,
    escape_grabbed: bool,
    holding_toggle: bool,
    paused: bool,
}

impl X11 {
    pub fn connect(config: &Config) -> Result<(Self, Option<String>), String> {
        let api = X11Api::load().ok_or_else(|| "libX11.so.6 unavailable".to_string())?;
        // SAFETY: passing NULL uses DISPLAY from the environment.
        let display = unsafe { (api.open_display)(ptr::null()) };
        if display.is_null() {
            return Err("Could not open X11 display".into());
        }
        // SAFETY: non-aborting handler prevents BadAccess/BadWindow from calling exit(1).
        unsafe {
            (api.set_error_handler)(Some(non_aborting_error_handler));
        }
        // SAFETY: display is a valid open Display pointer.
        let root = unsafe { (api.default_root_window)(display) };
        let escape_keycode = c_uint::from(unsafe { (api.keysym_to_keycode)(display, XK_ESCAPE) });
        let mut x11 = Self {
            display,
            root,
            api,
            xtst: XTestApi::load(),
            hotkey_keycode: 0,
            hotkey_mask: 0,
            hotkey_grabbed: false,
            escape_keycode,
            escape_grabbed: false,
            holding_toggle: false,
            paused: false,
        };
        let warning = x11.configure_hotkey(config.key, config.modifiers).err();
        Ok((x11, warning))
    }

    pub fn fd(&self) -> c_int {
        // SAFETY: display is open for the lifetime of Self.
        unsafe { (self.api.connection_number)(self.display) }
    }

    pub fn configure_hotkey(&mut self, key: u16, modifiers: u8) -> Result<(), String> {
        self.ungrab_hotkey();
        let keysym = vk_to_keysym(key).ok_or_else(|| "Unsupported X11 shortcut key".to_string())?;
        // SAFETY: display is open.
        let keycode = c_uint::from(unsafe { (self.api.keysym_to_keycode)(self.display, keysym) });
        if keycode == 0 {
            return Err("X11 keyboard map has no keycode for shortcut".into());
        }
        let mask = modifiers_to_mask(modifiers);
        self.hotkey_keycode = keycode;
        self.hotkey_mask = mask;
        if !self.paused {
            self.grab_hotkey()?;
        }
        Ok(())
    }

    fn grab_hotkey(&mut self) -> Result<(), String> {
        if self.hotkey_grabbed || self.hotkey_keycode == 0 {
            return Ok(());
        }
        LAST_X11_ERROR.store(0, Ordering::SeqCst);
        for extra in LOCK_VARIANTS {
            // SAFETY: display and root are valid; non-aborting error handler is installed.
            unsafe {
                (self.api.grab_key)(
                    self.display,
                    self.hotkey_keycode as c_int,
                    self.hotkey_mask | extra,
                    self.root,
                    0,
                    GRAB_MODE_ASYNC,
                    GRAB_MODE_ASYNC,
                );
            }
        }
        // SAFETY: display is valid; XSync flushes and delivers any BadAccess error.
        unsafe {
            (self.api.sync)(self.display, 0);
        }
        if LAST_X11_ERROR.load(Ordering::SeqCst) == BAD_ACCESS {
            self.hotkey_grabbed = true;
            self.ungrab_hotkey();
            return Err("Global shortcut is already grabbed by another application".into());
        }
        self.hotkey_grabbed = true;
        Ok(())
    }

    fn ungrab_hotkey(&mut self) {
        if !self.hotkey_grabbed || self.hotkey_keycode == 0 {
            return;
        }
        for extra in LOCK_VARIANTS {
            // SAFETY: display and root are valid.
            unsafe {
                (self.api.ungrab_key)(
                    self.display,
                    self.hotkey_keycode as c_int,
                    self.hotkey_mask | extra,
                    self.root,
                );
            }
        }
        // SAFETY: display is valid.
        unsafe {
            (self.api.flush)(self.display);
        }
        self.hotkey_grabbed = false;
        self.holding_toggle = false;
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if paused {
            self.ungrab_hotkey();
            self.set_escape_grab(false);
        } else {
            let _ = self.grab_hotkey();
        }
    }

    pub fn set_escape_grab(&mut self, active: bool) {
        if active == self.escape_grabbed || self.escape_keycode == 0 {
            return;
        }
        if active {
            LAST_X11_ERROR.store(0, Ordering::SeqCst);
            for extra in LOCK_VARIANTS {
                // SAFETY: display and root are valid.
                unsafe {
                    (self.api.grab_key)(
                        self.display,
                        self.escape_keycode as c_int,
                        extra,
                        self.root,
                        0,
                        GRAB_MODE_ASYNC,
                        GRAB_MODE_ASYNC,
                    );
                }
            }
            // SAFETY: display is valid.
            unsafe {
                (self.api.sync)(self.display, 0);
            }
            self.escape_grabbed = LAST_X11_ERROR.load(Ordering::SeqCst) != BAD_ACCESS;
        } else {
            for extra in LOCK_VARIANTS {
                // SAFETY: display and root are valid.
                unsafe {
                    (self.api.ungrab_key)(
                        self.display,
                        self.escape_keycode as c_int,
                        extra,
                        self.root,
                    );
                }
            }
            // SAFETY: display is valid.
            unsafe {
                (self.api.flush)(self.display);
            }
            self.escape_grabbed = false;
        }
    }

    pub fn poll_events(&mut self) -> Vec<X11Event> {
        let mut events = Vec::new();
        // SAFETY: display is valid; XEvent is initialized by XNextEvent/XPeekEvent.
        unsafe {
            while (self.api.pending)(self.display) > 0 {
                let mut ev: XEvent = std::mem::zeroed();
                (self.api.next_event)(self.display, &mut ev);
                let kind = ev.type_;
                if kind == KEY_RELEASE {
                    let key = ev.key;
                    if (self.api.pending)(self.display) > 0 {
                        let mut next: XEvent = std::mem::zeroed();
                        (self.api.peek_event)(self.display, &mut next);
                        if next.type_ == KEY_PRESS
                            && next.key.time == key.time
                            && next.key.keycode == key.keycode
                        {
                            // Auto-repeat pair: consume and ignore both.
                            (self.api.next_event)(self.display, &mut next);
                            continue;
                        }
                    }
                    if key.keycode == self.hotkey_keycode {
                        self.holding_toggle = false;
                    }
                } else if kind == KEY_PRESS {
                    let key = ev.key;
                    if self.escape_grabbed && key.keycode == self.escape_keycode {
                        events.push(X11Event::Cancel);
                    } else if !self.paused
                        && key.keycode == self.hotkey_keycode
                        && (key.state & MOD_CHECK_MASK) == self.hotkey_mask
                        && !self.holding_toggle
                    {
                        self.holding_toggle = true;
                        events.push(X11Event::Toggle);
                    }
                }
            }
        }
        events
    }

    pub fn focused_window(&self) -> Window {
        let mut focus: Window = 0;
        let mut revert: c_int = 0;
        // SAFETY: display is valid; out pointers are valid stack locals.
        unsafe {
            (self.api.get_input_focus)(self.display, &mut focus, &mut revert);
        }
        focus
    }

    pub fn is_terminal_window(&self, mut win: Window) -> bool {
        if win == 0 || win == 1 {
            return false;
        }
        for _ in 0..16 {
            if let Some(classes) = self.window_wm_class(win) {
                return classes.iter().any(|c| is_terminal_class(c));
            }
            let mut root: Window = 0;
            let mut parent: Window = 0;
            let mut children: *mut Window = ptr::null_mut();
            let mut nchildren: c_uint = 0;
            // SAFETY: display is valid; children is freed with XFree if non-null.
            let ok = unsafe {
                (self.api.query_tree)(
                    self.display,
                    win,
                    &mut root,
                    &mut parent,
                    &mut children,
                    &mut nchildren,
                )
            };
            if !children.is_null() {
                // SAFETY: children was allocated by XQueryTree.
                unsafe {
                    (self.api.free)(children.cast());
                }
            }
            if ok == 0 || parent == 0 || parent == root {
                break;
            }
            win = parent;
        }
        false
    }

    fn window_wm_class(&self, win: Window) -> Option<Vec<String>> {
        let mut actual_type: Atom = 0;
        let mut actual_format: c_int = 0;
        let mut nitems: c_ulong = 0;
        let mut bytes_after: c_ulong = 0;
        let mut prop: *mut u8 = ptr::null_mut();
        // SAFETY: display is valid; prop is freed with XFree when non-null.
        let status = unsafe {
            (self.api.get_window_property)(
                self.display,
                win,
                XA_WM_CLASS,
                0,
                64,
                0,
                ANY_PROPERTY_TYPE,
                &mut actual_type,
                &mut actual_format,
                &mut nitems,
                &mut bytes_after,
                &mut prop,
            )
        };
        if status != 0 || prop.is_null() || nitems == 0 || actual_format != 8 {
            if !prop.is_null() {
                // SAFETY: prop was allocated by XGetWindowProperty.
                unsafe {
                    (self.api.free)(prop.cast());
                }
            }
            return None;
        }
        // SAFETY: actual_format == 8 so prop points to nitems bytes.
        let bytes = unsafe { std::slice::from_raw_parts(prop, nitems as usize) };
        let names = bytes
            .split(|&b| b == 0)
            .filter(|part| !part.is_empty())
            .map(|part| String::from_utf8_lossy(part).into_owned())
            .collect();
        // SAFETY: prop was allocated by XGetWindowProperty.
        unsafe {
            (self.api.free)(prop.cast());
        }
        Some(names)
    }

    pub fn modifiers_released(&self) -> bool {
        let mut keys = [0_u8; 32];
        // SAFETY: display is valid; keys is a 32-byte keymap buffer.
        unsafe {
            (self.api.query_keymap)(self.display, keys.as_mut_ptr());
        }
        for sym in [
            XK_CONTROL_L,
            XK_CONTROL_R,
            XK_SHIFT_L,
            XK_SHIFT_R,
            XK_ALT_L,
            XK_ALT_R,
            XK_SUPER_L,
            XK_SUPER_R,
        ] {
            // SAFETY: display is valid.
            let kc = unsafe { (self.api.keysym_to_keycode)(self.display, sym) };
            if kc != 0 && (keys[(kc / 8) as usize] & (1 << (kc % 8))) != 0 {
                return false;
            }
        }
        true
    }

    pub fn inject_paste(&self, terminal: bool) -> Result<(), String> {
        let Some(xtst) = &self.xtst else {
            return Err("XTest extension (libXtst.so.6) unavailable".into());
        };
        // SAFETY: display is valid.
        let ctrl =
            c_uint::from(unsafe { (self.api.keysym_to_keycode)(self.display, XK_CONTROL_L) });
        let shift = c_uint::from(unsafe { (self.api.keysym_to_keycode)(self.display, XK_SHIFT_L) });
        let key_v = c_uint::from(unsafe { (self.api.keysym_to_keycode)(self.display, XK_V) });
        if ctrl == 0 || key_v == 0 || (terminal && shift == 0) {
            return Err("Could not resolve X11 keycodes for paste".into());
        }
        // SAFETY: display is valid; always release modifiers in reverse order.
        unsafe {
            let mut ok = (xtst.fake_key_event)(self.display, ctrl, 1, 0) != 0;
            if ok && terminal {
                ok = (xtst.fake_key_event)(self.display, shift, 1, 0) != 0;
            }
            if ok {
                ok = (xtst.fake_key_event)(self.display, key_v, 1, 0) != 0;
                let _ = (xtst.fake_key_event)(self.display, key_v, 0, 0);
            }
            if terminal {
                let _ = (xtst.fake_key_event)(self.display, shift, 0, 0);
            }
            let _ = (xtst.fake_key_event)(self.display, ctrl, 0, 0);
            (self.api.flush)(self.display);
            if !ok {
                return Err("XTest paste injection failed".into());
            }
        }
        Ok(())
    }
}

impl Drop for X11 {
    fn drop(&mut self) {
        self.set_escape_grab(false);
        self.ungrab_hotkey();
        if !self.display.is_null() {
            // SAFETY: display is closed before api._lib drops.
            unsafe {
                (self.api.close_display)(self.display);
            }
            self.display = ptr::null_mut();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_vk_codes_and_modifiers_to_x11() {
        assert_eq!(vk_to_keysym(0x20), Some(0x0020));
        assert_eq!(vk_to_keysym(0x09), Some(0xff09));
        assert_eq!(vk_to_keysym(0x0D), Some(0xff0d));
        assert_eq!(vk_to_keysym(0x1B), Some(0xff1b));
        assert_eq!(vk_to_keysym(0x70), Some(0xffbe));
        assert_eq!(vk_to_keysym(0x87), Some(0xffd5));
        assert_eq!(vk_to_keysym(0x41), Some(0x0061));
        assert_eq!(vk_to_keysym(0x5A), Some(0x007a));
        assert_eq!(vk_to_keysym(0x30), Some(0x0030));
        assert_eq!(vk_to_keysym(0x39), Some(0x0039));
        assert_eq!(vk_to_keysym(0x00), None);

        assert_eq!(modifiers_to_mask(0), 0);
        assert_eq!(modifiers_to_mask(1), SHIFT_MASK);
        assert_eq!(modifiers_to_mask(2), CONTROL_MASK);
        assert_eq!(modifiers_to_mask(4), MOD1_MASK);
        assert_eq!(modifiers_to_mask(7), SHIFT_MASK | CONTROL_MASK | MOD1_MASK);
    }

    #[test]
    fn identifies_common_linux_terminals_without_false_positives() {
        for terminal in [
            "kitty",
            "Alacritty",
            "foot",
            "org.wezfurlong.wezterm",
            "gnome-terminal-server",
            "konsole",
            "XTerm",
            "URxvt",
            "tilix",
            "xfce4-terminal",
            "terminator",
            "st",
            "st-256color",
            "com.mitchellh.ghostty",
            "rio",
            "dev.warp.Warp",
        ] {
            assert!(is_terminal_class(terminal), "{terminal}");
        }
        for app in ["firefox", "code", "gedit", "steam", "rstudio", "slack", ""] {
            assert!(!is_terminal_class(app), "{app}");
        }
    }
}
