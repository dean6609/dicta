//! Wayland clipboard and optional paste injection using standard runtime tools.
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

const MAX_CLIPBOARD_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default)]
pub struct WaylandTools {
    pub wl_copy: bool,
    pub wl_paste: bool,
    pub wtype: bool,
    pub ydotool: bool,
    pub notify_send: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaylandInsertOutcome {
    Pasted,
    CopiedOnly,
}

pub fn find_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if let Ok(meta) = std::fs::metadata(&candidate) {
            if meta.is_file() && (meta.permissions().mode() & 0o111) != 0 {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn detect_tools() -> WaylandTools {
    WaylandTools {
        wl_copy: find_in_path("wl-copy").is_some(),
        wl_paste: find_in_path("wl-paste").is_some(),
        wtype: find_in_path("wtype").is_some(),
        ydotool: find_in_path("ydotool").is_some(),
        notify_send: find_in_path("notify-send").is_some(),
    }
}

pub fn is_restricted_compositor() -> bool {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();
    is_restricted_desktop(desktop.as_deref())
}

pub fn is_restricted_desktop(xdg_current_desktop: Option<&str>) -> bool {
    let Some(raw) = xdg_current_desktop else {
        return false;
    };
    raw.split(':').any(|part| {
        let lower = part.trim().to_ascii_lowercase();
        lower.contains("gnome") || lower.contains("kde") || lower.contains("plasma")
    })
}

/// Copy text strictly via stdin so transcripts never appear in `/proc/<pid>/cmdline`.
pub fn copy_text(text: &str) -> Result<(), String> {
    copy_bytes(text.as_bytes())
}

fn copy_bytes(bytes: &[u8]) -> Result<(), String> {
    let mut child = Command::new("wl-copy")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not run wl-copy: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(bytes)
            .map_err(|e| format!("Could not write to wl-copy: {e}"))?;
    }
    let status = child.wait().map_err(|e| format!("wl-copy failed: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("wl-copy exited with {status}"))
    }
}

fn read_clipboard_capped(max_bytes: usize) -> Option<Vec<u8>> {
    let mut child = Command::new("wl-paste")
        .arg("--no-newline")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let mut buf = Vec::new();
    let read_ok = stdout
        .take((max_bytes + 1) as u64)
        .read_to_end(&mut buf)
        .is_ok();
    let status = child.wait().ok()?;
    if read_ok && status.success() && buf.len() <= max_bytes {
        Some(buf)
    } else {
        None
    }
}

fn inject_paste(tools: &WaylandTools) -> bool {
    if tools.wtype && !is_restricted_compositor() {
        let status = Command::new("wtype")
            .args(["-M", "ctrl", "-k", "v", "-m", "ctrl"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if status.is_ok_and(|s| s.success()) {
            return true;
        }
    }
    if tools.ydotool {
        // Linux evdev keycodes: KEY_LEFTCTRL = 29, KEY_V = 47.
        let status = Command::new("ydotool")
            .args(["key", "29:1", "47:1", "47:0", "29:0"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if status.is_ok_and(|s| s.success()) {
            return true;
        }
    }
    false
}

/// Copy text to the Wayland clipboard and inject Ctrl+V when a supported tool is available.
/// Always runs on a worker thread so the main `poll(2)` loop never blocks.
pub fn insert_text(text: &str, tools: &WaylandTools) -> Result<WaylandInsertOutcome, String> {
    if !tools.wl_copy {
        return Err("wl-copy not found; install wl-clipboard".into());
    }
    let snapshot = if tools.wl_paste {
        read_clipboard_capped(MAX_CLIPBOARD_BYTES)
    } else {
        None
    };
    copy_text(text)?;

    if !inject_paste(tools) {
        return Ok(WaylandInsertOutcome::CopiedOnly);
    }

    std::thread::sleep(Duration::from_millis(350));
    if let Some(original) = snapshot {
        if tools.wl_paste {
            let current = read_clipboard_capped(text.len().saturating_add(64));
            if current.as_deref() == Some(text.as_bytes()) {
                let _ = copy_bytes(&original);
            }
        }
    }
    Ok(WaylandInsertOutcome::Pasted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_restricted_wayland_compositors() {
        assert!(is_restricted_desktop(Some("GNOME")));
        assert!(is_restricted_desktop(Some("ubuntu:GNOME")));
        assert!(is_restricted_desktop(Some("KDE")));
        assert!(is_restricted_desktop(Some("plasma")));
        assert!(!is_restricted_desktop(Some("sway")));
        assert!(!is_restricted_desktop(Some("Hyprland")));
        assert!(!is_restricted_desktop(None));
    }
}
