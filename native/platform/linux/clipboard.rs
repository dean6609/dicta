//! X11 clipboard paste transaction with snapshot/restore and non-destructive ownership.
use super::sys::{self, DynLib, PollFd, POLLIN};
use super::x11::{
    Atom, Display, Time, Window, XEvent, XSelectionEvent, CURRENT_TIME, PROP_MODE_REPLACE,
    SELECTION_CLEAR, SELECTION_NOTIFY, SELECTION_REQUEST, XA_ATOM, XA_STRING,
};
use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::ptr;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, Sender},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MAX_SNAPSHOT_BYTES: usize = 8 * 1024 * 1024;

type XOpenDisplayFn = unsafe extern "C" fn(*const c_char) -> *mut Display;
type XCloseDisplayFn = unsafe extern "C" fn(*mut Display) -> c_int;
type XConnectionNumberFn = unsafe extern "C" fn(*mut Display) -> c_int;
type XDefaultRootWindowFn = unsafe extern "C" fn(*mut Display) -> Window;
type XInternAtomFn = unsafe extern "C" fn(*mut Display, *const c_char, c_int) -> Atom;
type XCreateSimpleWindowFn = unsafe extern "C" fn(
    *mut Display,
    Window,
    c_int,
    c_int,
    c_uint,
    c_uint,
    c_uint,
    c_ulong,
    c_ulong,
) -> Window;
type XDestroyWindowFn = unsafe extern "C" fn(*mut Display, Window) -> c_int;
type XGetSelectionOwnerFn = unsafe extern "C" fn(*mut Display, Atom) -> Window;
type XSetSelectionOwnerFn = unsafe extern "C" fn(*mut Display, Atom, Window, Time) -> c_int;
type XConvertSelectionFn =
    unsafe extern "C" fn(*mut Display, Atom, Atom, Atom, Window, Time) -> c_int;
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
type XChangePropertyFn =
    unsafe extern "C" fn(*mut Display, Window, Atom, Atom, c_int, c_int, *const u8, c_int) -> c_int;
type XDeletePropertyFn = unsafe extern "C" fn(*mut Display, Window, Atom) -> c_int;
type XSendEventFn = unsafe extern "C" fn(*mut Display, Window, c_int, c_long, *mut XEvent) -> c_int;
type XFreeFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XPendingFn = unsafe extern "C" fn(*mut Display) -> c_int;
type XNextEventFn = unsafe extern "C" fn(*mut Display, *mut XEvent) -> c_int;
type XFlushFn = unsafe extern "C" fn(*mut Display) -> c_int;

struct ClipApi {
    _lib: DynLib,
    open_display: XOpenDisplayFn,
    close_display: XCloseDisplayFn,
    connection_number: XConnectionNumberFn,
    default_root_window: XDefaultRootWindowFn,
    intern_atom: XInternAtomFn,
    create_simple_window: XCreateSimpleWindowFn,
    destroy_window: XDestroyWindowFn,
    get_selection_owner: XGetSelectionOwnerFn,
    set_selection_owner: XSetSelectionOwnerFn,
    convert_selection: XConvertSelectionFn,
    get_window_property: XGetWindowPropertyFn,
    change_property: XChangePropertyFn,
    delete_property: XDeletePropertyFn,
    send_event: XSendEventFn,
    free: XFreeFn,
    pending: XPendingFn,
    next_event: XNextEventFn,
    flush: XFlushFn,
}

impl ClipApi {
    fn load() -> Option<Self> {
        let lib = DynLib::open("libX11.so.6")?;
        // SAFETY: symbol signatures match libX11's C ABI.
        unsafe {
            Some(Self {
                open_display: lib.symbol(c"XOpenDisplay")?,
                close_display: lib.symbol(c"XCloseDisplay")?,
                connection_number: lib.symbol(c"XConnectionNumber")?,
                default_root_window: lib.symbol(c"XDefaultRootWindow")?,
                intern_atom: lib.symbol(c"XInternAtom")?,
                create_simple_window: lib.symbol(c"XCreateSimpleWindow")?,
                destroy_window: lib.symbol(c"XDestroyWindow")?,
                get_selection_owner: lib.symbol(c"XGetSelectionOwner")?,
                set_selection_owner: lib.symbol(c"XSetSelectionOwner")?,
                convert_selection: lib.symbol(c"XConvertSelection")?,
                get_window_property: lib.symbol(c"XGetWindowProperty")?,
                change_property: lib.symbol(c"XChangeProperty")?,
                delete_property: lib.symbol(c"XDeleteProperty")?,
                send_event: lib.symbol(c"XSendEvent")?,
                free: lib.symbol(c"XFree")?,
                pending: lib.symbol(c"XPending")?,
                next_event: lib.symbol(c"XNextEvent")?,
                flush: lib.symbol(c"XFlush")?,
                _lib: lib,
            })
        }
    }
}

struct Atoms {
    clipboard: Atom,
    targets: Atom,
    utf8: Atom,
    string: Atom,
    text_plain_utf8: Atom,
    snapshot_prop: Atom,
    incr: Atom,
    clipboard_manager: Atom,
    save_targets: Atom,
}

impl Atoms {
    unsafe fn intern(api: &ClipApi, dpy: *mut Display) -> Self {
        Self {
            clipboard: (api.intern_atom)(dpy, c"CLIPBOARD".as_ptr(), 0),
            targets: (api.intern_atom)(dpy, c"TARGETS".as_ptr(), 0),
            utf8: (api.intern_atom)(dpy, c"UTF8_STRING".as_ptr(), 0),
            string: XA_STRING,
            text_plain_utf8: (api.intern_atom)(dpy, c"text/plain;charset=utf-8".as_ptr(), 0),
            snapshot_prop: (api.intern_atom)(dpy, c"_DICTA_CLIP_SNAPSHOT".as_ptr(), 0),
            incr: (api.intern_atom)(dpy, c"INCR".as_ptr(), 0),
            clipboard_manager: (api.intern_atom)(dpy, c"CLIPBOARD_MANAGER".as_ptr(), 0),
            save_targets: (api.intern_atom)(dpy, c"SAVE_TARGETS".as_ptr(), 0),
        }
    }
}

struct Flags {
    cancelled: AtomicBool,
    failed: AtomicBool,
    injected: Mutex<Option<Instant>>,
}

pub struct Outcome {
    pub result: Result<(), String>,
    pub received_at: Option<Instant>,
}

pub struct Paste {
    pub published: Receiver<Result<(), String>>,
    pub outcomes: Receiver<Outcome>,
    flags: Arc<Flags>,
    thread: Option<JoinHandle<()>>,
}

impl Paste {
    pub fn start(text: String, wake_fd: c_int) -> Self {
        let flags = Arc::new(Flags {
            cancelled: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            injected: Mutex::new(None),
        });
        let worker_flags = Arc::clone(&flags);
        let (ready_tx, published) = mpsc::channel();
        let (outcome_tx, outcomes) = mpsc::channel();
        let thread = thread::spawn(move || {
            if let Err(error) =
                run_paste_thread(text, worker_flags, &ready_tx, &outcome_tx, wake_fd)
            {
                let _ = ready_tx.send(Err(error.clone()));
                let _ = outcome_tx.send(Outcome {
                    result: Err(error),
                    received_at: None,
                });
                sys::wake_fd(wake_fd);
            }
        });
        Self {
            published,
            outcomes,
            flags,
            thread: Some(thread),
        }
    }

    pub fn mark_injected(&self) {
        if let Ok(mut guard) = self.flags.injected.lock() {
            *guard = Some(Instant::now());
        }
    }

    pub fn mark_failed(&self) {
        self.flags.failed.store(true, Ordering::Release);
    }

    pub fn cancel(&self) {
        self.flags.cancelled.store(true, Ordering::Release);
    }
}

impl Drop for Paste {
    fn drop(&mut self) {
        self.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Keeps copied text served on the X11 CLIPBOARD until another app takes ownership or Dicta exits.
pub struct CopyOwner {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl CopyOwner {
    pub fn start(text: String) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread = thread::spawn(move || {
            run_copy_owner(text, worker_stop, ready_tx);
        });
        ready_rx
            .recv_timeout(Duration::from_secs(1))
            .map_err(|_| "X11 clipboard copy timed out".to_string())??;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for CopyOwner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run_paste_thread(
    text: String,
    flags: Arc<Flags>,
    ready_tx: &Sender<Result<(), String>>,
    outcome_tx: &Sender<Outcome>,
    wake_fd: c_int,
) -> Result<(), String> {
    let api = ClipApi::load().ok_or_else(|| "libX11.so.6 unavailable".to_string())?;
    // SAFETY: dedicated Display connection owned exclusively by this thread.
    let dpy = unsafe { (api.open_display)(ptr::null()) };
    if dpy.is_null() {
        return Err("Could not open X11 display for clipboard".into());
    }
    let result = (|| {
        // SAFETY: dpy is open; window is destroyed before XCloseDisplay.
        unsafe {
            let root = (api.default_root_window)(dpy);
            let win = (api.create_simple_window)(dpy, root, 0, 0, 1, 1, 0, 0, 0);
            if win == 0 {
                return Err("Could not create X11 clipboard owner window".into());
            }
            let atoms = Atoms::intern(&api, dpy);
            let fd = (api.connection_number)(dpy);
            let snapshot = capture_snapshot(&api, dpy, win, fd, &atoms);

            (api.set_selection_owner)(dpy, atoms.clipboard, win, CURRENT_TIME);
            (api.flush)(dpy);
            if (api.get_selection_owner)(dpy, atoms.clipboard) != win {
                (api.destroy_window)(dpy, win);
                return Err("Could not acquire X11 CLIPBOARD ownership".into());
            }

            let _ = ready_tx.send(Ok(()));
            sys::wake_fd(wake_fd);

            let started = Instant::now();
            let mut lost = false;
            let mut receipt: Option<Instant> = None;

            loop {
                let mut pfd = [PollFd {
                    fd,
                    events: POLLIN,
                    revents: 0,
                }];
                let _ = sys::poll(&mut pfd, 25);

                while (api.pending)(dpy) > 0 {
                    let mut ev: XEvent = std::mem::zeroed();
                    (api.next_event)(dpy, &mut ev);
                    if ev.type_ == SELECTION_CLEAR
                        && ev.selection_clear.selection == atoms.clipboard
                    {
                        lost = true;
                    } else if ev.type_ == SELECTION_REQUEST {
                        let served = serve_selection(
                            &api,
                            dpy,
                            &atoms,
                            ev.selection_request,
                            text.as_bytes(),
                        );
                        if served {
                            receipt = Some(Instant::now());
                        }
                    }
                }

                let injected = flags.injected.lock().ok().and_then(|v| *v);
                let confirmed = receipt.filter(|at| injected.is_some_and(|start| *at >= start));
                let cancelled = flags.cancelled.load(Ordering::Acquire);
                let failed = flags.failed.load(Ordering::Acquire);
                let deadline = if failed {
                    Duration::from_millis(500)
                } else {
                    Duration::from_secs(3)
                };

                if cancelled
                    || lost
                    || confirmed.is_some_and(|at| at.elapsed() >= Duration::from_millis(200))
                    || started.elapsed() >= deadline
                {
                    if !lost && (api.get_selection_owner)(dpy, atoms.clipboard) == win {
                        if let Some(orig) = &snapshot {
                            handoff_snapshot(&api, dpy, win, fd, &atoms, orig);
                        }
                    }
                    (api.destroy_window)(dpy, win);

                    let outcome_result = if cancelled {
                        Err("Cancelled".into())
                    } else if failed {
                        Err("X11 paste injection failed".into())
                    } else if confirmed.is_none() {
                        Err("Paste could not be confirmed; text is available to copy".into())
                    } else {
                        Ok(())
                    };
                    let _ = outcome_tx.send(Outcome {
                        result: outcome_result,
                        received_at: confirmed,
                    });
                    sys::wake_fd(wake_fd);
                    break;
                }
            }
            Ok(())
        }
    })();
    // SAFETY: dpy is valid and closed before api._lib drops.
    unsafe {
        (api.close_display)(dpy);
    }
    result
}

fn run_copy_owner(text: String, stop: Arc<AtomicBool>, ready_tx: Sender<Result<(), String>>) {
    let Some(api) = ClipApi::load() else {
        let _ = ready_tx.send(Err("libX11.so.6 unavailable".into()));
        return;
    };
    // SAFETY: dedicated Display connection owned by this thread.
    let dpy = unsafe { (api.open_display)(ptr::null()) };
    if dpy.is_null() {
        let _ = ready_tx.send(Err("Could not open X11 display".into()));
        return;
    }
    // SAFETY: dpy is open for the duration of this block.
    unsafe {
        let root = (api.default_root_window)(dpy);
        let win = (api.create_simple_window)(dpy, root, 0, 0, 1, 1, 0, 0, 0);
        if win == 0 {
            let _ = ready_tx.send(Err("Could not create X11 clipboard window".into()));
            (api.close_display)(dpy);
            return;
        }
        let atoms = Atoms::intern(&api, dpy);
        let fd = (api.connection_number)(dpy);
        (api.set_selection_owner)(dpy, atoms.clipboard, win, CURRENT_TIME);
        (api.flush)(dpy);
        if (api.get_selection_owner)(dpy, atoms.clipboard) != win {
            (api.destroy_window)(dpy, win);
            (api.close_display)(dpy);
            let _ = ready_tx.send(Err("Could not own X11 CLIPBOARD".into()));
            return;
        }
        let _ = ready_tx.send(Ok(()));

        while !stop.load(Ordering::Acquire) {
            let mut pfd = [PollFd {
                fd,
                events: POLLIN,
                revents: 0,
            }];
            let _ = sys::poll(&mut pfd, 100);
            let mut lost = false;
            while (api.pending)(dpy) > 0 {
                let mut ev: XEvent = std::mem::zeroed();
                (api.next_event)(dpy, &mut ev);
                if ev.type_ == SELECTION_CLEAR && ev.selection_clear.selection == atoms.clipboard {
                    lost = true;
                } else if ev.type_ == SELECTION_REQUEST {
                    let _ =
                        serve_selection(&api, dpy, &atoms, ev.selection_request, text.as_bytes());
                }
            }
            if lost {
                break;
            }
        }
        if (api.get_selection_owner)(dpy, atoms.clipboard) == win {
            handoff_snapshot(&api, dpy, win, fd, &atoms, text.as_bytes());
        }
        (api.destroy_window)(dpy, win);
        (api.close_display)(dpy);
    }
}

unsafe fn capture_snapshot(
    api: &ClipApi,
    dpy: *mut Display,
    win: Window,
    fd: c_int,
    atoms: &Atoms,
) -> Option<Vec<u8>> {
    if (api.get_selection_owner)(dpy, atoms.clipboard) == 0 {
        return None;
    }
    for target in [atoms.utf8, atoms.string] {
        if let Some(bytes) = request_selection(api, dpy, win, fd, atoms, target) {
            return Some(bytes);
        }
    }
    None
}

unsafe fn request_selection(
    api: &ClipApi,
    dpy: *mut Display,
    win: Window,
    fd: c_int,
    atoms: &Atoms,
    target: Atom,
) -> Option<Vec<u8>> {
    (api.delete_property)(dpy, win, atoms.snapshot_prop);
    (api.convert_selection)(
        dpy,
        atoms.clipboard,
        target,
        atoms.snapshot_prop,
        win,
        CURRENT_TIME,
    );
    (api.flush)(dpy);

    let deadline = Instant::now() + Duration::from_millis(200);
    while Instant::now() < deadline {
        let remaining = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(50) as c_int;
        let mut pfd = [PollFd {
            fd,
            events: POLLIN,
            revents: 0,
        }];
        let _ = sys::poll(&mut pfd, remaining.max(1));
        while (api.pending)(dpy) > 0 {
            let mut ev: XEvent = std::mem::zeroed();
            (api.next_event)(dpy, &mut ev);
            if ev.type_ != SELECTION_NOTIFY {
                continue;
            }
            let prop = ev.selection.property;
            if prop == 0 {
                return None;
            }
            let mut actual_type: Atom = 0;
            let mut actual_format: c_int = 0;
            let mut nitems: c_ulong = 0;
            let mut bytes_after: c_ulong = 0;
            let mut data: *mut u8 = ptr::null_mut();
            let max_words = (MAX_SNAPSHOT_BYTES / 4) as c_long;
            let status = (api.get_window_property)(
                dpy,
                win,
                prop,
                0,
                max_words,
                1,
                0,
                &mut actual_type,
                &mut actual_format,
                &mut nitems,
                &mut bytes_after,
                &mut data,
            );
            let result = if status == 0
                && !data.is_null()
                && actual_type != atoms.incr
                && actual_format == 8
                && bytes_after == 0
                && (nitems as usize) <= MAX_SNAPSHOT_BYTES
            {
                Some(std::slice::from_raw_parts(data, nitems as usize).to_vec())
            } else {
                None
            };
            if !data.is_null() {
                (api.free)(data.cast());
            }
            return result;
        }
    }
    None
}

unsafe fn serve_selection(
    api: &ClipApi,
    dpy: *mut Display,
    atoms: &Atoms,
    req: super::x11::XSelectionRequestEvent,
    payload: &[u8],
) -> bool {
    let mut reply = XSelectionEvent {
        type_: SELECTION_NOTIFY,
        serial: 0,
        send_event: 1,
        display: dpy,
        requestor: req.requestor,
        selection: req.selection,
        target: req.target,
        property: 0,
        time: req.time,
    };
    let mut served_text = false;
    if req.selection == atoms.clipboard {
        let prop = if req.property == 0 {
            req.target
        } else {
            req.property
        };
        if req.target == atoms.targets {
            let list: [Atom; 4] = [
                atoms.targets,
                atoms.utf8,
                atoms.string,
                atoms.text_plain_utf8,
            ];
            (api.change_property)(
                dpy,
                req.requestor,
                prop,
                XA_ATOM,
                32,
                PROP_MODE_REPLACE,
                list.as_ptr().cast(),
                list.len() as c_int,
            );
            reply.property = prop;
        } else if req.target == atoms.utf8
            || req.target == atoms.string
            || req.target == atoms.text_plain_utf8
        {
            (api.change_property)(
                dpy,
                req.requestor,
                prop,
                req.target,
                8,
                PROP_MODE_REPLACE,
                payload.as_ptr(),
                payload.len().min(c_int::MAX as usize) as c_int,
            );
            reply.property = prop;
            served_text = true;
        }
    }
    let mut ev = XEvent { selection: reply };
    (api.send_event)(dpy, req.requestor, 0, 0, &mut ev);
    (api.flush)(dpy);
    served_text
}

/// If a CLIPBOARD_MANAGER is present, hand off `payload` via SAVE_TARGETS before closing.
unsafe fn handoff_snapshot(
    api: &ClipApi,
    dpy: *mut Display,
    win: Window,
    fd: c_int,
    atoms: &Atoms,
    payload: &[u8],
) {
    if (api.get_selection_owner)(dpy, atoms.clipboard_manager) == 0 {
        return;
    }
    let list: [Atom; 3] = [atoms.utf8, atoms.string, atoms.text_plain_utf8];
    (api.change_property)(
        dpy,
        win,
        atoms.snapshot_prop,
        XA_ATOM,
        32,
        PROP_MODE_REPLACE,
        list.as_ptr().cast(),
        list.len() as c_int,
    );
    (api.convert_selection)(
        dpy,
        atoms.clipboard_manager,
        atoms.save_targets,
        atoms.snapshot_prop,
        win,
        CURRENT_TIME,
    );
    (api.flush)(dpy);

    let deadline = Instant::now() + Duration::from_millis(250);
    while Instant::now() < deadline {
        let mut pfd = [PollFd {
            fd,
            events: POLLIN,
            revents: 0,
        }];
        let _ = sys::poll(&mut pfd, 25);
        while (api.pending)(dpy) > 0 {
            let mut ev: XEvent = std::mem::zeroed();
            (api.next_event)(dpy, &mut ev);
            if ev.type_ == SELECTION_REQUEST {
                let _ = serve_selection(api, dpy, atoms, ev.selection_request, payload);
            } else if ev.type_ == SELECTION_NOTIFY || ev.type_ == SELECTION_CLEAR {
                return;
            }
        }
    }
}
