//! Minimal POSIX and dynamic loader bindings with zero external crate dependencies.
use std::ffi::{c_char, c_int, c_short, c_uint, c_ulong, c_void, CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub const POLLIN: c_short = 0x0001;
const RTLD_NOW: c_int = 2;
const LOCK_EX: c_int = 2;
const LOCK_NB: c_int = 4;
const O_NONBLOCK: c_int = 0o4000;
const O_CLOEXEC: c_int = 0o200_0000;
const SIGINT: c_int = 2;
const SIGTERM: c_int = 15;

#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)] // Fields are read by C poll(2).
pub struct PollFd {
    pub fd: c_int,
    pub events: c_short,
    pub revents: c_short,
}

extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
    #[link_name = "poll"]
    fn posix_poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
    #[link_name = "getuid"]
    fn posix_getuid() -> c_uint;
    #[link_name = "geteuid"]
    fn posix_geteuid() -> c_uint;
    #[link_name = "chmod"]
    fn posix_chmod(path: *const c_char, mode: c_uint) -> c_int;
    fn flock(fd: c_int, operation: c_int) -> c_int;
    fn signal(signum: c_int, handler: extern "C" fn(c_int)) -> usize;
    fn pipe2(fds: *mut c_int, flags: c_int) -> c_int;
    fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
    fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
    fn close(fd: c_int) -> c_int;
}

/// RAII wrapper around a runtime-loaded shared library (`dlopen`/`dlclose`).
pub struct DynLib {
    handle: *mut c_void,
}

// SAFETY: dlopen handles are process-global opaque pointers safe to move and share.
unsafe impl Send for DynLib {}
// SAFETY: symbol lookup via dlsym is safe across threads.
unsafe impl Sync for DynLib {}

impl DynLib {
    pub fn open(name: &str) -> Option<Self> {
        let c_name = CString::new(name).ok()?;
        // SAFETY: c_name is NUL-terminated; RTLD_NOW resolves symbols immediately.
        let handle = unsafe { dlopen(c_name.as_ptr(), RTLD_NOW) };
        if handle.is_null() {
            None
        } else {
            Some(Self { handle })
        }
    }

    /// Resolve a symbol from this shared library and interpret it as `T`.
    ///
    /// # Safety
    /// `T` must be a function pointer type matching the exact C ABI of `name`.
    pub unsafe fn symbol<T: Copy>(&self, name: &CStr) -> Option<T> {
        let ptr = dlsym(self.handle, name.as_ptr());
        if ptr.is_null() {
            None
        } else {
            Some(std::mem::transmute_copy::<*mut c_void, T>(&ptr))
        }
    }
}

impl Drop for DynLib {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: handle came from dlopen and is closed exactly once on drop.
            unsafe {
                dlclose(self.handle);
            }
        }
    }
}

/// Non-blocking self-pipe used to wake the main `poll(2)` loop from worker threads or signals.
pub struct WakePipe {
    read_fd: c_int,
    write_fd: c_int,
}

impl WakePipe {
    pub fn new() -> std::io::Result<Self> {
        let mut fds = [-1_i32; 2];
        // SAFETY: fds points to a 2-element c_int array; O_NONBLOCK | O_CLOEXEC avoids races.
        let rc = unsafe { pipe2(fds.as_mut_ptr(), O_NONBLOCK | O_CLOEXEC) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self {
            read_fd: fds[0],
            write_fd: fds[1],
        })
    }

    pub fn read_fd(&self) -> c_int {
        self.read_fd
    }

    pub fn write_fd(&self) -> c_int {
        self.write_fd
    }

    pub fn drain(&self) {
        let mut buf = [0_u8; 64];
        loop {
            // SAFETY: buf is valid writable memory of length 64 and read_fd is open.
            let n = unsafe { read(self.read_fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 {
                break;
            }
        }
    }
}

impl Drop for WakePipe {
    fn drop(&mut self) {
        // SAFETY: both descriptors belong exclusively to this WakePipe.
        unsafe {
            close(self.read_fd);
            close(self.write_fd);
        }
    }
}

/// Write a single wake byte to a non-blocking pipe descriptor. Async-signal-safe.
pub fn wake_fd(fd: c_int) {
    if fd < 0 {
        return;
    }
    let byte = [1_u8];
    // SAFETY: byte is a valid 1-byte buffer; write(2) is async-signal-safe.
    unsafe {
        let _ = write(fd, byte.as_ptr().cast(), 1);
    }
}

pub fn poll(fds: &mut [PollFd], timeout_ms: c_int) -> c_int {
    // SAFETY: fds.as_mut_ptr() is valid for fds.len() PollFd elements.
    unsafe { posix_poll(fds.as_mut_ptr(), fds.len() as c_ulong, timeout_ms) }
}

pub fn getuid() -> u32 {
    // SAFETY: getuid(2) is always safe and cannot fail.
    unsafe { posix_getuid() }
}

pub fn geteuid() -> u32 {
    // SAFETY: geteuid(2) is always safe and cannot fail.
    unsafe { posix_geteuid() }
}

pub fn chmod(path: &Path, mode: u32) -> std::io::Result<()> {
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in path"))?;
    // SAFETY: c_path is NUL-terminated.
    let rc = unsafe { posix_chmod(c_path.as_ptr(), mode) };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

pub fn flock_exclusive_nonblocking(fd: c_int) -> bool {
    // SAFETY: fd is an open file descriptor owned by the caller.
    unsafe { flock(fd, LOCK_EX | LOCK_NB) == 0 }
}

pub fn install_termination_handler(handler: extern "C" fn(c_int)) {
    // SAFETY: handler is an extern "C" async-signal-safe function pointer.
    unsafe {
        signal(SIGINT, handler);
        signal(SIGTERM, handler);
    }
}
