//! Single-instance Unix domain socket IPC with flock synchronization on macOS.
use std::ffi::{c_int, c_short, c_uint, c_void};
use std::fs::{DirBuilder, File, OpenOptions, Permissions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::{AsRawFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// macOS `sockaddr_un.sun_path` is 104 bytes including the trailing NUL byte.
const MAX_SUN_PATH_BYTES: usize = 103;
const LOCK_EX: c_int = 2;
const LOCK_NB: c_int = 4;
const POLLIN: c_short = 0x0001;

#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)] // Fields are read by C poll(2).
struct PollFd {
    fd: c_int,
    events: c_short,
    revents: c_short,
}

extern "C" {
    fn getuid() -> c_uint;
    fn geteuid() -> c_uint;
    fn flock(fd: c_int, operation: c_int) -> c_int;
    #[link_name = "poll"]
    fn posix_poll(fds: *mut PollFd, nfds: c_uint, timeout: c_int) -> c_int;
    fn pipe(fds: *mut c_int) -> c_int;
    fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
    fn close(fd: c_int) -> c_int;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Toggle,
    Cancel,
    Pause,
    Resume,
    CopyLast,
    Status,
    Exit,
    Menu,
}

pub fn parse_command(line: &str) -> Option<Command> {
    match line.trim() {
        "toggle" => Some(Command::Toggle),
        "cancel" => Some(Command::Cancel),
        "pause" => Some(Command::Pause),
        "resume" => Some(Command::Resume),
        "copy-last" => Some(Command::CopyLast),
        "status" => Some(Command::Status),
        "exit" => Some(Command::Exit),
        "menu" => Some(Command::Menu),
        _ => None,
    }
}

fn current_uid() -> u32 {
    // SAFETY: getuid(2) is always safe and cannot fail.
    unsafe { getuid() }
}

fn current_euid() -> u32 {
    // SAFETY: geteuid(2) is always safe and cannot fail.
    unsafe { geteuid() }
}

fn flock_exclusive_nonblocking(fd: RawFd) -> bool {
    // SAFETY: fd is an open file descriptor owned by the caller.
    unsafe { flock(fd, LOCK_EX | LOCK_NB) == 0 }
}

fn fits_sun_path(path: &Path) -> bool {
    path.as_os_str().as_bytes().len() <= MAX_SUN_PATH_BYTES
}

/// Resolve a symlink-free base directory (handling macOS `/tmp` -> `/private/tmp` and
/// `/var` -> `/private/var`) and build `base/dicta-<uid>/dicta.sock` within the 104-byte limit.
fn candidate_socket_path(base: &Path, uid: u32) -> Option<PathBuf> {
    if !base.is_absolute() {
        return None;
    }
    let canonical = std::fs::canonicalize(base).ok()?;
    crate::paths::no_link(&canonical).ok()?;
    let meta = std::fs::symlink_metadata(&canonical).ok()?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return None;
    }
    let dir = canonical.join(format!("dicta-{uid}"));
    let sock = dir.join("dicta.sock");
    let lock = dir.join("dicta.lock");
    if fits_sun_path(&sock) && fits_sun_path(&lock) {
        Some(sock)
    } else {
        None
    }
}

pub fn socket_path() -> Result<PathBuf, String> {
    let uid = current_uid();
    if let Some(path) = std::env::var_os("TMPDIR")
        .filter(|v| !v.is_empty())
        .and_then(|tmpdir| candidate_socket_path(Path::new(&tmpdir), uid))
    {
        return Ok(path);
    }
    candidate_socket_path(Path::new("/tmp"), uid)
        .ok_or_else(|| "Could not determine a valid macOS IPC socket path".to_string())
}

fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    crate::paths::no_link(dir).map_err(|e| e.to_string())?;
    match std::fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err("Refusing non-directory IPC folder".into());
            }
            if meta.uid() != current_euid() {
                return Err("IPC folder is owned by another user".into());
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .map_err(|err| format!("Could not create IPC folder: {err}"))?;
        }
        Err(e) => return Err(format!("Could not inspect IPC folder: {e}")),
    }
    std::fs::set_permissions(dir, Permissions::from_mode(0o700))
        .map_err(|e| format!("Could not secure IPC folder: {e}"))?;
    crate::paths::no_link(dir).map_err(|e| e.to_string())
}

pub struct Reply {
    stream: UnixStream,
}

impl Reply {
    pub fn send(mut self, payload: &serde_json::Value) {
        let _ = writeln!(self.stream, "{payload}");
        let _ = self.stream.flush();
    }
}

pub struct Server {
    listener: UnixListener,
    socket_path: PathBuf,
    _lock_file: File,
}

impl Server {
    pub fn bind() -> Result<Self, String> {
        let path = socket_path()?;
        Self::bind_at(path)
    }

    fn bind_at(socket_path: PathBuf) -> Result<Self, String> {
        if !fits_sun_path(&socket_path) {
            return Err("IPC socket path exceeds macOS sun_path limit".into());
        }
        let parent = socket_path
            .parent()
            .ok_or_else(|| "Invalid IPC socket path".to_string())?;
        ensure_private_dir(parent)?;

        let lock_path = parent.join("dicta.lock");
        crate::paths::no_link(&lock_path).map_err(|e| e.to_string())?;
        if is_symlink(&lock_path) {
            return Err("Refusing symlinked IPC lock file".into());
        }
        let lock_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&lock_path)
            .map_err(|e| format!("Could not open IPC lock file: {e}"))?;
        let _ = std::fs::set_permissions(&lock_path, Permissions::from_mode(0o600));
        if !flock_exclusive_nonblocking(lock_file.as_raw_fd()) {
            return Err("Already running".into());
        }

        crate::paths::no_link(&socket_path).map_err(|e| e.to_string())?;
        if let Ok(meta) = std::fs::symlink_metadata(&socket_path) {
            if meta.file_type().is_symlink() {
                return Err("Refusing symlinked IPC socket".into());
            }
            std::fs::remove_file(&socket_path)
                .map_err(|e| format!("Could not remove stale socket: {e}"))?;
        }
        let listener =
            UnixListener::bind(&socket_path).map_err(|e| format!("Could not bind socket: {e}"))?;
        let _ = std::fs::set_permissions(&socket_path, Permissions::from_mode(0o600));
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("Could not configure IPC socket: {e}"))?;

        Ok(Self {
            listener,
            socket_path,
            _lock_file: lock_file,
        })
    }

    pub fn as_raw_fd(&self) -> RawFd {
        self.listener.as_raw_fd()
    }

    pub fn accept_command(&self) -> Option<(Command, Reply)> {
        let (stream, _) = self.listener.accept().ok()?;
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
        let mut reader = BufReader::new(stream.try_clone().ok()?.take(256));
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            return None;
        }
        match parse_command(&line) {
            Some(cmd) => Some((cmd, Reply { stream })),
            None => {
                Reply { stream }
                    .send(&serde_json::json!({"ok": false, "error": "unknown command"}));
                None
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if !is_symlink(&self.socket_path) {
            let _ = std::fs::remove_file(&self.socket_path);
        }
    }
}

/// Pipe pair used to interrupt the background IPC acceptor thread immediately on exit.
pub struct StopSignal {
    read_fd: RawFd,
    write_fd: RawFd,
}

impl StopSignal {
    pub fn new() -> std::io::Result<Self> {
        let mut fds = [-1_i32; 2];
        // SAFETY: fds points to a writable 2-element c_int array.
        if unsafe { pipe(fds.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self {
            read_fd: fds[0],
            write_fd: fds[1],
        })
    }

    pub fn read_fd(&self) -> RawFd {
        self.read_fd
    }

    pub fn trigger(&self) {
        let byte = [1_u8];
        // SAFETY: write_fd is an open pipe descriptor and byte is a valid 1-byte buffer.
        unsafe {
            let _ = write(self.write_fd, byte.as_ptr().cast(), 1);
        }
    }
}

impl Drop for StopSignal {
    fn drop(&mut self) {
        // SAFETY: both descriptors are exclusively owned by this StopSignal.
        unsafe {
            close(self.read_fd);
            close(self.write_fd);
        }
    }
}

/// Wait until either the IPC socket has an incoming connection or `stop_fd` becomes readable.
/// Returns `true` if a connection is ready, or `false` when stop was signaled.
pub fn wait_readable(listener_fd: RawFd, stop_fd: RawFd) -> bool {
    let mut fds = [
        PollFd {
            fd: listener_fd,
            events: POLLIN,
            revents: 0,
        },
        PollFd {
            fd: stop_fd,
            events: POLLIN,
            revents: 0,
        },
    ];
    loop {
        // SAFETY: fds points to 2 valid PollFd entries.
        let rc = unsafe { posix_poll(fds.as_mut_ptr(), fds.len() as c_uint, -1) };
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return false;
        }
        if fds[1].revents & POLLIN != 0 {
            return false;
        }
        if fds[0].revents & POLLIN != 0 {
            return true;
        }
    }
}

pub fn send_command(cmd: &str) -> Result<String, String> {
    let path = socket_path()?;
    send_command_to(&path, cmd)
}

fn send_command_to(path: &Path, cmd: &str) -> Result<String, String> {
    crate::paths::no_link(path).map_err(|e| e.to_string())?;
    if is_symlink(path) {
        return Err("Refusing symlinked IPC socket".into());
    }
    let mut stream = UnixStream::connect(path).map_err(|e| e.to_string())?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    writeln!(stream, "{cmd}").map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(stream.take(4096));
    let mut reply = String::new();
    reader.read_line(&mut reply).map_err(|e| e.to_string())?;
    Ok(reply.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_ipc_commands() {
        assert_eq!(parse_command("toggle\n"), Some(Command::Toggle));
        assert_eq!(parse_command("  cancel \r\n"), Some(Command::Cancel));
        assert_eq!(parse_command("pause"), Some(Command::Pause));
        assert_eq!(parse_command("resume"), Some(Command::Resume));
        assert_eq!(parse_command("copy-last\n"), Some(Command::CopyLast));
        assert_eq!(parse_command("status"), Some(Command::Status));
        assert_eq!(parse_command("exit"), Some(Command::Exit));
        assert_eq!(parse_command("menu\n"), Some(Command::Menu));
        assert_eq!(parse_command(""), None);
        assert_eq!(parse_command("unknown"), None);
    }

    #[test]
    fn socket_path_respects_macos_sun_path_limit() {
        let path = socket_path().unwrap();
        assert!(fits_sun_path(&path), "path too long: {}", path.display());
        assert_eq!(
            path.file_name().and_then(|s| s.to_str()),
            Some("dicta.sock")
        );
    }

    #[test]
    fn round_trips_ipc_command_and_enforces_single_instance() {
        let base = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let dir = base.join(format!(
            "dicta-mac-ipc-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let sock = dir.join("dicta.sock");
        let server = Server::bind_at(sock.clone()).unwrap();
        assert!(Server::bind_at(sock.clone()).is_err());

        let client_sock = sock.clone();
        let handle = std::thread::spawn(move || send_command_to(&client_sock, "status").unwrap());
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        let received = loop {
            if let Some((cmd, reply)) = server.accept_command() {
                reply.send(&serde_json::json!({"ok": true, "phase": "idle"}));
                break cmd;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(received, Command::Status);
        let response = handle.join().unwrap();
        assert!(response.contains(r#""phase":"idle""#));
        drop(server);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
