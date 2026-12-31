//! Single-instance Unix domain socket IPC with flock synchronization.
use super::sys;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::io::{AsRawFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Toggle,
    Cancel,
    Pause,
    Resume,
    CopyLast,
    Status,
    Exit,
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
        _ => None,
    }
}

pub fn socket_path() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        let dir = PathBuf::from(dir);
        if dir.is_absolute() && crate::paths::no_link(&dir).is_ok() {
            if let Ok(meta) = std::fs::symlink_metadata(&dir) {
                if !meta.file_type().is_symlink() && meta.is_dir() && meta.uid() == sys::geteuid() {
                    return Ok(dir.join("dicta.sock"));
                }
            }
        }
    }
    Ok(PathBuf::from(format!("/tmp/dicta-{}.sock", sys::getuid())))
}

fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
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
        let lock_path = socket_path.with_extension("sock.lock");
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
        let _ = sys::chmod(&lock_path, 0o600);
        if !sys::flock_exclusive_nonblocking(lock_file.as_raw_fd()) {
            return Err("Already running".into());
        }
        if let Ok(meta) = std::fs::symlink_metadata(&socket_path) {
            if meta.file_type().is_symlink() {
                return Err("Refusing symlinked IPC socket".into());
            }
            std::fs::remove_file(&socket_path)
                .map_err(|e| format!("Could not remove stale socket: {e}"))?;
        }
        let listener =
            UnixListener::bind(&socket_path).map_err(|e| format!("Could not bind socket: {e}"))?;
        let _ = sys::chmod(&socket_path, 0o600);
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

pub fn send_command(cmd: &str) -> Result<String, String> {
    let path = socket_path()?;
    send_command_to(&path, cmd)
}

fn send_command_to(path: &Path, cmd: &str) -> Result<String, String> {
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
        assert_eq!(parse_command(""), None);
        assert_eq!(parse_command("unknown"), None);
    }

    #[test]
    fn round_trips_ipc_command_and_enforces_single_instance() {
        let dir = std::env::temp_dir().join(format!(
            "dicta-ipc-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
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
