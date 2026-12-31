//! Display server detection from standard Linux desktop environment variables.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayServer {
    X11,
    Wayland { has_xwayland: bool },
}

pub fn detect() -> Option<DisplayServer> {
    let session = std::env::var("XDG_SESSION_TYPE").ok();
    let wayland = std::env::var("WAYLAND_DISPLAY").ok();
    let display = std::env::var("DISPLAY").ok();
    detect_from(session.as_deref(), wayland.as_deref(), display.as_deref())
}

pub fn detect_from(
    xdg_session_type: Option<&str>,
    wayland_display: Option<&str>,
    display: Option<&str>,
) -> Option<DisplayServer> {
    let has_wayland = wayland_display.is_some_and(|v| !v.trim().is_empty());
    let has_x11 = display.is_some_and(|v| !v.trim().is_empty());
    let session = xdg_session_type
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| !v.is_empty());

    match session.as_deref() {
        Some("wayland") if has_wayland => Some(DisplayServer::Wayland {
            has_xwayland: has_x11,
        }),
        Some("x11") if has_x11 => Some(DisplayServer::X11),
        _ => {
            if has_wayland {
                Some(DisplayServer::Wayland {
                    has_xwayland: has_x11,
                })
            } else if has_x11 {
                Some(DisplayServer::X11)
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_x11_wayland_and_headless_sessions() {
        assert_eq!(detect_from(None, None, None), None);
        assert_eq!(detect_from(Some(""), Some("  "), Some("")), None);
        assert_eq!(detect_from(Some("tty"), None, None), None);
        assert_eq!(
            detect_from(Some("x11"), None, Some(":0")),
            Some(DisplayServer::X11)
        );
        assert_eq!(
            detect_from(None, None, Some(":0")),
            Some(DisplayServer::X11)
        );
        assert_eq!(
            detect_from(Some("wayland"), Some("wayland-0"), None),
            Some(DisplayServer::Wayland {
                has_xwayland: false
            })
        );
        assert_eq!(
            detect_from(Some("wayland"), Some("wayland-0"), Some(":0")),
            Some(DisplayServer::Wayland { has_xwayland: true })
        );
        assert_eq!(
            detect_from(None, Some("wayland-1"), Some(":1")),
            Some(DisplayServer::Wayland { has_xwayland: true })
        );
        // Wayland session type without WAYLAND_DISPLAY falls back to X11 if DISPLAY is set.
        assert_eq!(
            detect_from(Some("wayland"), None, Some(":0")),
            Some(DisplayServer::X11)
        );
    }
}
