//! Runtime-loaded `libdbus-1.so.3` wrapper for notifications, tray, and portals.
use super::sys::DynLib;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::process::{Command, Stdio};
use std::ptr;

pub(crate) type DBusConnection = c_void;
pub(crate) type DBusMessage = c_void;
pub(crate) type DBusBool = c_uint;

pub(crate) const DBUS_BUS_SESSION: c_int = 0;
pub(crate) const DBUS_HANDLER_RESULT_HANDLED: c_int = 0;
pub(crate) const DBUS_HANDLER_RESULT_NOT_YET_HANDLED: c_int = 1;
pub(crate) const DBUS_DISPATCH_DATA_REMAINS: c_int = 0;
pub(crate) const DBUS_NAME_FLAG_DO_NOT_QUEUE: c_uint = 0x4;

pub(crate) const DBUS_TYPE_INVALID: c_int = 0;
pub(crate) const DBUS_TYPE_BOOLEAN: c_int = b'b' as c_int;
pub(crate) const DBUS_TYPE_INT32: c_int = b'i' as c_int;
pub(crate) const DBUS_TYPE_UINT32: c_int = b'u' as c_int;
pub(crate) const DBUS_TYPE_STRING: c_int = b's' as c_int;
pub(crate) const DBUS_TYPE_OBJECT_PATH: c_int = b'o' as c_int;
pub(crate) const DBUS_TYPE_ARRAY: c_int = b'a' as c_int;
pub(crate) const DBUS_TYPE_STRUCT: c_int = b'r' as c_int;
pub(crate) const DBUS_TYPE_VARIANT: c_int = b'v' as c_int;
pub(crate) const DBUS_TYPE_DICT_ENTRY: c_int = b'e' as c_int;

pub(crate) const DBUS_MESSAGE_TYPE_METHOD_CALL: c_int = 1;
pub(crate) const DBUS_MESSAGE_TYPE_SIGNAL: c_int = 4;

/// Generously sized opaque buffer for libdbus `DBusError` (accessed only via C API).
#[repr(C, align(8))]
pub(crate) struct DBusError {
    _buf: [u64; 8],
}

impl DBusError {
    pub(crate) fn new(api: &DBusApi) -> Self {
        let mut err = Self { _buf: [0; 8] };
        // SAFETY: err is aligned and large enough for libdbus DBusError.
        unsafe {
            (api.error_init)(&mut err);
        }
        err
    }

    pub(crate) fn is_set(&self, api: &DBusApi) -> bool {
        // SAFETY: self was initialized with dbus_error_init.
        unsafe { (api.error_is_set)(self) != 0 }
    }

    pub(crate) fn free(&mut self, api: &DBusApi) {
        // SAFETY: self was initialized with dbus_error_init.
        unsafe {
            (api.error_free)(self);
        }
    }
}

/// Generously sized opaque buffer for libdbus `DBusMessageIter`.
#[repr(C, align(8))]
#[derive(Clone, Copy)]
pub(crate) struct DBusMessageIter {
    _buf: [u64; 16],
}

impl DBusMessageIter {
    pub(crate) fn zeroed() -> Self {
        Self { _buf: [0; 16] }
    }
}

pub(crate) type DBusHandleMessageFn =
    unsafe extern "C" fn(*mut DBusConnection, *mut DBusMessage, *mut c_void) -> c_int;
type DBusFreeFn = unsafe extern "C" fn(*mut c_void);

type ErrorInitFn = unsafe extern "C" fn(*mut DBusError);
type ErrorFreeFn = unsafe extern "C" fn(*mut DBusError);
type ErrorIsSetFn = unsafe extern "C" fn(*const DBusError) -> DBusBool;
type BusGetPrivateFn = unsafe extern "C" fn(c_int, *mut DBusError) -> *mut DBusConnection;
type BusRequestNameFn =
    unsafe extern "C" fn(*mut DBusConnection, *const c_char, c_uint, *mut DBusError) -> c_int;
type BusAddMatchFn = unsafe extern "C" fn(*mut DBusConnection, *const c_char, *mut DBusError);
type ConnSetExitOnDisconnectFn = unsafe extern "C" fn(*mut DBusConnection, DBusBool);
type ConnGetUnixFdFn = unsafe extern "C" fn(*mut DBusConnection, *mut c_int) -> DBusBool;
type ConnReadWriteFn = unsafe extern "C" fn(*mut DBusConnection, c_int) -> DBusBool;
type ConnDispatchFn = unsafe extern "C" fn(*mut DBusConnection) -> c_int;
type ConnSendFn = unsafe extern "C" fn(*mut DBusConnection, *mut DBusMessage, *mut u32) -> DBusBool;
type ConnSendWithReplyAndBlockFn = unsafe extern "C" fn(
    *mut DBusConnection,
    *mut DBusMessage,
    c_int,
    *mut DBusError,
) -> *mut DBusMessage;
type ConnFlushFn = unsafe extern "C" fn(*mut DBusConnection);
type ConnCloseFn = unsafe extern "C" fn(*mut DBusConnection);
type ConnUnrefFn = unsafe extern "C" fn(*mut DBusConnection);
type ConnAddFilterFn = unsafe extern "C" fn(
    *mut DBusConnection,
    DBusHandleMessageFn,
    *mut c_void,
    Option<DBusFreeFn>,
) -> DBusBool;
type ConnRemoveFilterFn =
    unsafe extern "C" fn(*mut DBusConnection, DBusHandleMessageFn, *mut c_void);
type MsgNewMethodCallFn = unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    *const c_char,
    *const c_char,
) -> *mut DBusMessage;
type MsgNewMethodReturnFn = unsafe extern "C" fn(*mut DBusMessage) -> *mut DBusMessage;
type MsgNewSignalFn =
    unsafe extern "C" fn(*const c_char, *const c_char, *const c_char) -> *mut DBusMessage;
type MsgUnrefFn = unsafe extern "C" fn(*mut DBusMessage);
type MsgGetTypeFn = unsafe extern "C" fn(*mut DBusMessage) -> c_int;
type MsgGetPathFn = unsafe extern "C" fn(*mut DBusMessage) -> *const c_char;
type MsgGetInterfaceFn = unsafe extern "C" fn(*mut DBusMessage) -> *const c_char;
type MsgGetMemberFn = unsafe extern "C" fn(*mut DBusMessage) -> *const c_char;
type IterInitFn = unsafe extern "C" fn(*mut DBusMessage, *mut DBusMessageIter) -> DBusBool;
type IterInitAppendFn = unsafe extern "C" fn(*mut DBusMessage, *mut DBusMessageIter);
type IterGetArgTypeFn = unsafe extern "C" fn(*mut DBusMessageIter) -> c_int;
type IterNextFn = unsafe extern "C" fn(*mut DBusMessageIter) -> DBusBool;
type IterRecurseFn = unsafe extern "C" fn(*mut DBusMessageIter, *mut DBusMessageIter);
type IterGetBasicFn = unsafe extern "C" fn(*mut DBusMessageIter, *mut c_void);
type IterAppendBasicFn =
    unsafe extern "C" fn(*mut DBusMessageIter, c_int, *const c_void) -> DBusBool;
type IterOpenContainerFn = unsafe extern "C" fn(
    *mut DBusMessageIter,
    c_int,
    *const c_char,
    *mut DBusMessageIter,
) -> DBusBool;
type IterCloseContainerFn =
    unsafe extern "C" fn(*mut DBusMessageIter, *mut DBusMessageIter) -> DBusBool;

pub(crate) struct DBusApi {
    _lib: DynLib,
    pub error_init: ErrorInitFn,
    pub error_free: ErrorFreeFn,
    pub error_is_set: ErrorIsSetFn,
    pub bus_get_private: BusGetPrivateFn,
    pub bus_request_name: BusRequestNameFn,
    pub bus_add_match: BusAddMatchFn,
    pub conn_set_exit_on_disconnect: ConnSetExitOnDisconnectFn,
    pub conn_get_unix_fd: ConnGetUnixFdFn,
    pub conn_read_write: ConnReadWriteFn,
    pub conn_dispatch: ConnDispatchFn,
    pub conn_send: ConnSendFn,
    pub conn_send_with_reply_and_block: ConnSendWithReplyAndBlockFn,
    pub conn_flush: ConnFlushFn,
    pub conn_close: ConnCloseFn,
    pub conn_unref: ConnUnrefFn,
    pub conn_add_filter: ConnAddFilterFn,
    pub conn_remove_filter: ConnRemoveFilterFn,
    pub msg_new_method_call: MsgNewMethodCallFn,
    pub msg_new_method_return: MsgNewMethodReturnFn,
    pub msg_new_signal: MsgNewSignalFn,
    pub msg_unref: MsgUnrefFn,
    pub msg_get_type: MsgGetTypeFn,
    pub msg_get_path: MsgGetPathFn,
    pub msg_get_interface: MsgGetInterfaceFn,
    pub msg_get_member: MsgGetMemberFn,
    pub iter_init: IterInitFn,
    pub iter_init_append: IterInitAppendFn,
    pub iter_get_arg_type: IterGetArgTypeFn,
    pub iter_next: IterNextFn,
    pub iter_recurse: IterRecurseFn,
    pub iter_get_basic: IterGetBasicFn,
    pub iter_append_basic: IterAppendBasicFn,
    pub iter_open_container: IterOpenContainerFn,
    pub iter_close_container: IterCloseContainerFn,
}

impl DBusApi {
    fn load() -> Option<Self> {
        let lib = DynLib::open("libdbus-1.so.3")?;
        // SAFETY: all symbol signatures match libdbus-1's public C ABI.
        unsafe {
            Some(Self {
                error_init: lib.symbol(c"dbus_error_init")?,
                error_free: lib.symbol(c"dbus_error_free")?,
                error_is_set: lib.symbol(c"dbus_error_is_set")?,
                bus_get_private: lib.symbol(c"dbus_bus_get_private")?,
                bus_request_name: lib.symbol(c"dbus_bus_request_name")?,
                bus_add_match: lib.symbol(c"dbus_bus_add_match")?,
                conn_set_exit_on_disconnect: lib
                    .symbol(c"dbus_connection_set_exit_on_disconnect")?,
                conn_get_unix_fd: lib.symbol(c"dbus_connection_get_unix_fd")?,
                conn_read_write: lib.symbol(c"dbus_connection_read_write")?,
                conn_dispatch: lib.symbol(c"dbus_connection_dispatch")?,
                conn_send: lib.symbol(c"dbus_connection_send")?,
                conn_send_with_reply_and_block: lib
                    .symbol(c"dbus_connection_send_with_reply_and_block")?,
                conn_flush: lib.symbol(c"dbus_connection_flush")?,
                conn_close: lib.symbol(c"dbus_connection_close")?,
                conn_unref: lib.symbol(c"dbus_connection_unref")?,
                conn_add_filter: lib.symbol(c"dbus_connection_add_filter")?,
                conn_remove_filter: lib.symbol(c"dbus_connection_remove_filter")?,
                msg_new_method_call: lib.symbol(c"dbus_message_new_method_call")?,
                msg_new_method_return: lib.symbol(c"dbus_message_new_method_return")?,
                msg_new_signal: lib.symbol(c"dbus_message_new_signal")?,
                msg_unref: lib.symbol(c"dbus_message_unref")?,
                msg_get_type: lib.symbol(c"dbus_message_get_type")?,
                msg_get_path: lib.symbol(c"dbus_message_get_path")?,
                msg_get_interface: lib.symbol(c"dbus_message_get_interface")?,
                msg_get_member: lib.symbol(c"dbus_message_get_member")?,
                iter_init: lib.symbol(c"dbus_message_iter_init")?,
                iter_init_append: lib.symbol(c"dbus_message_iter_init_append")?,
                iter_get_arg_type: lib.symbol(c"dbus_message_iter_get_arg_type")?,
                iter_next: lib.symbol(c"dbus_message_iter_next")?,
                iter_recurse: lib.symbol(c"dbus_message_iter_recurse")?,
                iter_get_basic: lib.symbol(c"dbus_message_iter_get_basic")?,
                iter_append_basic: lib.symbol(c"dbus_message_iter_append_basic")?,
                iter_open_container: lib.symbol(c"dbus_message_iter_open_container")?,
                iter_close_container: lib.symbol(c"dbus_message_iter_close_container")?,
                _lib: lib,
            })
        }
    }

    pub(crate) unsafe fn append_str(&self, iter: &mut DBusMessageIter, val: &str) {
        let c = CString::new(val).unwrap_or_default();
        let ptr = c.as_ptr();
        (self.iter_append_basic)(
            iter,
            DBUS_TYPE_STRING,
            (&ptr as *const *const c_char).cast(),
        );
    }

    pub(crate) unsafe fn append_path(&self, iter: &mut DBusMessageIter, val: &str) {
        let c = CString::new(val).unwrap_or_default();
        let ptr = c.as_ptr();
        (self.iter_append_basic)(
            iter,
            DBUS_TYPE_OBJECT_PATH,
            (&ptr as *const *const c_char).cast(),
        );
    }

    pub(crate) unsafe fn append_u32(&self, iter: &mut DBusMessageIter, val: u32) {
        (self.iter_append_basic)(iter, DBUS_TYPE_UINT32, (&val as *const u32).cast());
    }

    pub(crate) unsafe fn append_i32(&self, iter: &mut DBusMessageIter, val: i32) {
        (self.iter_append_basic)(iter, DBUS_TYPE_INT32, (&val as *const i32).cast());
    }

    pub(crate) unsafe fn append_bool(&self, iter: &mut DBusMessageIter, val: bool) {
        let v: DBusBool = u32::from(val);
        (self.iter_append_basic)(iter, DBUS_TYPE_BOOLEAN, (&v as *const DBusBool).cast());
    }

    pub(crate) unsafe fn append_variant_str(&self, iter: &mut DBusMessageIter, val: &str) {
        let mut sub = DBusMessageIter::zeroed();
        (self.iter_open_container)(iter, DBUS_TYPE_VARIANT, c"s".as_ptr(), &mut sub);
        self.append_str(&mut sub, val);
        (self.iter_close_container)(iter, &mut sub);
    }

    pub(crate) unsafe fn append_variant_path(&self, iter: &mut DBusMessageIter, val: &str) {
        let mut sub = DBusMessageIter::zeroed();
        (self.iter_open_container)(iter, DBUS_TYPE_VARIANT, c"o".as_ptr(), &mut sub);
        self.append_path(&mut sub, val);
        (self.iter_close_container)(iter, &mut sub);
    }

    pub(crate) unsafe fn append_variant_bool(&self, iter: &mut DBusMessageIter, val: bool) {
        let mut sub = DBusMessageIter::zeroed();
        (self.iter_open_container)(iter, DBUS_TYPE_VARIANT, c"b".as_ptr(), &mut sub);
        self.append_bool(&mut sub, val);
        (self.iter_close_container)(iter, &mut sub);
    }

    pub(crate) unsafe fn append_variant_u32(&self, iter: &mut DBusMessageIter, val: u32) {
        let mut sub = DBusMessageIter::zeroed();
        (self.iter_open_container)(iter, DBUS_TYPE_VARIANT, c"u".as_ptr(), &mut sub);
        self.append_u32(&mut sub, val);
        (self.iter_close_container)(iter, &mut sub);
    }

    pub(crate) unsafe fn append_variant_i32(&self, iter: &mut DBusMessageIter, val: i32) {
        let mut sub = DBusMessageIter::zeroed();
        (self.iter_open_container)(iter, DBUS_TYPE_VARIANT, c"i".as_ptr(), &mut sub);
        self.append_i32(&mut sub, val);
        (self.iter_close_container)(iter, &mut sub);
    }

    pub(crate) unsafe fn append_dict_str(&self, dict: &mut DBusMessageIter, key: &str, val: &str) {
        let mut entry = DBusMessageIter::zeroed();
        (self.iter_open_container)(dict, DBUS_TYPE_DICT_ENTRY, ptr::null(), &mut entry);
        self.append_str(&mut entry, key);
        self.append_variant_str(&mut entry, val);
        (self.iter_close_container)(dict, &mut entry);
    }

    pub(crate) unsafe fn append_dict_bool(&self, dict: &mut DBusMessageIter, key: &str, val: bool) {
        let mut entry = DBusMessageIter::zeroed();
        (self.iter_open_container)(dict, DBUS_TYPE_DICT_ENTRY, ptr::null(), &mut entry);
        self.append_str(&mut entry, key);
        self.append_variant_bool(&mut entry, val);
        (self.iter_close_container)(dict, &mut entry);
    }

    pub(crate) unsafe fn append_dict_i32(&self, dict: &mut DBusMessageIter, key: &str, val: i32) {
        let mut entry = DBusMessageIter::zeroed();
        (self.iter_open_container)(dict, DBUS_TYPE_DICT_ENTRY, ptr::null(), &mut entry);
        self.append_str(&mut entry, key);
        self.append_variant_i32(&mut entry, val);
        (self.iter_close_container)(dict, &mut entry);
    }

    pub(crate) unsafe fn read_str(&self, iter: &mut DBusMessageIter) -> Option<String> {
        let kind = (self.iter_get_arg_type)(iter);
        if kind != DBUS_TYPE_STRING && kind != DBUS_TYPE_OBJECT_PATH {
            return None;
        }
        let mut ptr: *const c_char = ptr::null();
        (self.iter_get_basic)(iter, (&mut ptr as *mut *const c_char).cast());
        if ptr.is_null() {
            None
        } else {
            Some(CStr::from_ptr(ptr).to_string_lossy().into_owned())
        }
    }

    pub(crate) unsafe fn read_i32(&self, iter: &mut DBusMessageIter) -> Option<i32> {
        if (self.iter_get_arg_type)(iter) != DBUS_TYPE_INT32 {
            return None;
        }
        let mut val = 0_i32;
        (self.iter_get_basic)(iter, (&mut val as *mut i32).cast());
        Some(val)
    }

    pub(crate) unsafe fn read_u32(&self, iter: &mut DBusMessageIter) -> Option<u32> {
        if (self.iter_get_arg_type)(iter) != DBUS_TYPE_UINT32 {
            return None;
        }
        let mut val = 0_u32;
        (self.iter_get_basic)(iter, (&mut val as *mut u32).cast());
        Some(val)
    }
}

pub(crate) unsafe fn cstr_opt<'a>(ptr: *const c_char) -> Option<&'a str> {
    if ptr.is_null() {
        None
    } else {
        CStr::from_ptr(ptr).to_str().ok()
    }
}

pub struct SessionBus {
    conn: *mut DBusConnection,
    fd: c_int,
    api: DBusApi,
}

impl SessionBus {
    pub fn connect() -> Option<Self> {
        let api = DBusApi::load()?;
        let mut err = DBusError::new(&api);
        // SAFETY: private session connection closed cleanly on Drop; exit-on-disconnect disabled.
        let conn = unsafe { (api.bus_get_private)(DBUS_BUS_SESSION, &mut err) };
        let failed = err.is_set(&api) || conn.is_null();
        err.free(&api);
        if failed {
            if !conn.is_null() {
                // SAFETY: conn came from dbus_bus_get_private.
                unsafe {
                    (api.conn_close)(conn);
                    (api.conn_unref)(conn);
                }
            }
            return None;
        }
        // SAFETY: disable abort-on-disconnect so desktop session restarts never kill Dicta.
        unsafe {
            (api.conn_set_exit_on_disconnect)(conn, 0);
        }
        let mut fd: c_int = -1;
        // SAFETY: conn is valid and open.
        let has_fd = unsafe { (api.conn_get_unix_fd)(conn, &mut fd) != 0 };
        if !has_fd || fd < 0 {
            // SAFETY: conn is valid.
            unsafe {
                (api.conn_close)(conn);
                (api.conn_unref)(conn);
            }
            return None;
        }
        Some(Self { conn, fd, api })
    }

    pub fn fd(&self) -> c_int {
        self.fd
    }

    pub(crate) fn api(&self) -> &DBusApi {
        &self.api
    }

    pub fn dispatch(&self) {
        // SAFETY: conn is open; timeout 0 performs non-blocking I/O.
        unsafe {
            let _ = (self.api.conn_read_write)(self.conn, 0);
            while (self.api.conn_dispatch)(self.conn) == DBUS_DISPATCH_DATA_REMAINS {}
        }
    }

    pub fn request_name(&self, name: &str) -> bool {
        let Ok(c_name) = CString::new(name) else {
            return false;
        };
        let mut err = DBusError::new(&self.api);
        // SAFETY: conn is open and c_name is NUL-terminated.
        let rc = unsafe {
            (self.api.bus_request_name)(
                self.conn,
                c_name.as_ptr(),
                DBUS_NAME_FLAG_DO_NOT_QUEUE,
                &mut err,
            )
        };
        let ok = !err.is_set(&self.api) && rc >= 1;
        err.free(&self.api);
        ok
    }

    pub fn add_match(&self, rule: &str) {
        let Ok(c_rule) = CString::new(rule) else {
            return;
        };
        let mut err = DBusError::new(&self.api);
        // SAFETY: conn is open and c_rule is NUL-terminated.
        unsafe {
            (self.api.bus_add_match)(self.conn, c_rule.as_ptr(), &mut err);
            (self.api.conn_flush)(self.conn);
        }
        err.free(&self.api);
    }

    pub(crate) fn add_filter(&self, func: DBusHandleMessageFn, user_data: *mut c_void) -> bool {
        // SAFETY: caller removes filter before freeing user_data.
        unsafe { (self.api.conn_add_filter)(self.conn, func, user_data, None) != 0 }
    }

    pub(crate) fn remove_filter(&self, func: DBusHandleMessageFn, user_data: *mut c_void) {
        // SAFETY: matches a prior add_filter call.
        unsafe {
            (self.api.conn_remove_filter)(self.conn, func, user_data);
        }
    }

    pub(crate) fn send_and_flush(&self, msg: *mut DBusMessage) {
        if msg.is_null() {
            return;
        }
        // SAFETY: conn and msg are valid; msg is unreffed after sending.
        unsafe {
            let _ = (self.api.conn_send)(self.conn, msg, ptr::null_mut());
            (self.api.conn_flush)(self.conn);
            (self.api.msg_unref)(msg);
        }
    }

    pub fn notify(
        &self,
        replaces_id: u32,
        summary: &str,
        body: &str,
        timeout_ms: i32,
    ) -> Option<u32> {
        // SAFETY: constructing and sending standard org.freedesktop.Notifications.Notify.
        unsafe {
            let msg = (self.api.msg_new_method_call)(
                c"org.freedesktop.Notifications".as_ptr(),
                c"/org/freedesktop/Notifications".as_ptr(),
                c"org.freedesktop.Notifications".as_ptr(),
                c"Notify".as_ptr(),
            );
            if msg.is_null() {
                return None;
            }
            let mut iter = DBusMessageIter::zeroed();
            (self.api.iter_init_append)(msg, &mut iter);
            self.api.append_str(&mut iter, "Dicta");
            self.api.append_u32(&mut iter, replaces_id);
            self.api.append_str(&mut iter, "audio-input-microphone");
            self.api.append_str(&mut iter, summary);
            self.api.append_str(&mut iter, body);

            let mut actions = DBusMessageIter::zeroed();
            (self.api.iter_open_container)(&mut iter, DBUS_TYPE_ARRAY, c"s".as_ptr(), &mut actions);
            (self.api.iter_close_container)(&mut iter, &mut actions);

            let mut hints = DBusMessageIter::zeroed();
            (self.api.iter_open_container)(
                &mut iter,
                DBUS_TYPE_ARRAY,
                c"{sv}".as_ptr(),
                &mut hints,
            );
            (self.api.iter_close_container)(&mut iter, &mut hints);

            self.api.append_i32(&mut iter, timeout_ms);

            let mut err = DBusError::new(&self.api);
            let reply = (self.api.conn_send_with_reply_and_block)(self.conn, msg, 400, &mut err);
            (self.api.msg_unref)(msg);
            let failed = err.is_set(&self.api) || reply.is_null();
            err.free(&self.api);
            if failed {
                if !reply.is_null() {
                    (self.api.msg_unref)(reply);
                }
                return None;
            }
            let mut reply_iter = DBusMessageIter::zeroed();
            let id = if (self.api.iter_init)(reply, &mut reply_iter) != 0 {
                self.api.read_u32(&mut reply_iter)
            } else {
                None
            };
            (self.api.msg_unref)(reply);
            id
        }
    }
}

impl Drop for SessionBus {
    fn drop(&mut self) {
        if !self.conn.is_null() {
            // SAFETY: close and unref private connection before api._lib drops.
            unsafe {
                (self.api.conn_close)(self.conn);
                (self.api.conn_unref)(self.conn);
            }
            self.conn = ptr::null_mut();
        }
    }
}

/// Desktop notifier using `org.freedesktop.Notifications` with `notify-send` CLI fallback.
pub struct Notifier {
    has_notify_send: bool,
}

impl Notifier {
    pub fn new(has_notify_send: bool) -> Self {
        Self { has_notify_send }
    }

    pub fn notify(
        &self,
        bus: Option<&SessionBus>,
        replaces_id: u32,
        summary: &str,
        body: &str,
        timeout_ms: i32,
    ) -> u32 {
        if let Some(id) = bus.and_then(|b| b.notify(replaces_id, summary, body, timeout_ms)) {
            return id;
        }
        if self.has_notify_send {
            let _ = Command::new("notify-send")
                .args([
                    "-a",
                    "Dicta",
                    "-i",
                    "audio-input-microphone",
                    "--",
                    summary,
                    body,
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
        0
    }
}
