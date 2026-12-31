//! Linux desktop daemon runtime: IPC client/server, `poll(2)` loop, signals, tray, and X11/Wayland.
use super::{
    application::Application,
    autostart,
    dbus::{Notifier, SessionBus},
    ipc::{self, Command as IpcCommand, Server as IpcServer},
    session_env::{self, DisplayServer},
    sys::{self, PollFd, WakePipe, POLLIN},
    tray::{Tray, TrayAction},
    wayland,
    x11::{X11Event, X11},
};
use crate::{
    config::Config,
    locale::{shortcut, text as tr},
};
use std::ffi::c_int;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::{Duration, Instant};

static SIGNAL_WAKE_FD: AtomicI32 = AtomicI32::new(-1);
static TERMINATE: AtomicBool = AtomicBool::new(false);

extern "C" fn on_termination_signal(_sig: c_int) {
    TERMINATE.store(true, Ordering::Release);
    sys::wake_fd(SIGNAL_WAKE_FD.load(Ordering::Acquire));
}

pub fn should_handle(args: &[String]) -> bool {
    let has_display = session_env::detect().is_some();
    should_handle_with(args, has_display)
}

pub fn should_handle_with(args: &[String], has_display: bool) -> bool {
    let Some(first) = args.first() else {
        return has_display;
    };
    matches!(
        first.as_str(),
        "--daemon"
            | "--tray"
            | "--toggle"
            | "--cancel"
            | "--exit"
            | "--status"
            | "--pause"
            | "--resume"
            | "--copy-last"
            | "--control-report"
    )
}

fn control_command(args: &[String]) -> Option<&'static str> {
    for arg in args {
        match arg.as_str() {
            "--toggle" => return Some("toggle"),
            "--cancel" => return Some("cancel"),
            "--exit" => return Some("exit"),
            "--status" => return Some("status"),
            "--pause" => return Some("pause"),
            "--resume" => return Some("resume"),
            "--copy-last" => return Some("copy-last"),
            _ => {}
        }
    }
    None
}

fn option_path(args: &[String], name: &str) -> Option<PathBuf> {
    args.windows(2)
        .find(|pair| pair[0] == name)
        .map(|pair| PathBuf::from(&pair[1]))
}

pub fn run(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let report = args.iter().any(|arg| arg == "--control-report");
    if let Some(cmd) = control_command(args) {
        return run_control(cmd, report);
    }

    let _ = crate::paths::migrate_legacy_data();
    let ipc_server = match IpcServer::bind() {
        Ok(server) => server,
        Err(error) if error == "Already running" => {
            if report {
                println!("{}", serde_json::json!({"instance": true}));
            }
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };

    let Some(display_server) = session_env::detect() else {
        return Err(
            "No X11 or Wayland display session found (DISPLAY and WAYLAND_DISPLAY are unset). Use 'dicta --record' in a terminal."
                .into(),
        );
    };

    let wake = WakePipe::new()?;
    TERMINATE.store(false, Ordering::Release);
    SIGNAL_WAKE_FD.store(wake.write_fd(), Ordering::Release);
    sys::install_termination_handler(on_termination_signal);

    let config = Config::load()?;
    let wayland_tools = wayland::detect_tools();
    let notifier = Notifier::new(wayland_tools.notify_send);
    let bus = SessionBus::connect().map(Rc::new);

    let (mut x11, hotkey_warning) = match display_server {
        DisplayServer::X11 => match X11::connect(&config) {
            Ok((handle, warn)) => (Some(handle), warn),
            Err(error) => (None, Some(error)),
        },
        DisplayServer::Wayland { .. } => (None, None),
    };

    let mut app = Application::new(
        config,
        display_server,
        wake.write_fd(),
        option_path(args, "--model"),
        wayland_tools,
    );

    let enable_portal = matches!(display_server, DisplayServer::Wayland { .. });
    let shortcut_hint = portal_trigger(&app.config);
    let tray = bus.as_ref().and_then(|session_bus| {
        Tray::register(
            Rc::clone(session_bus),
            app.tray_state(),
            enable_portal,
            shortcut_hint,
        )
    });

    if let Some(warning) = hotkey_warning {
        notifier.notify(
            bus.as_deref(),
            0,
            "Dicta",
            &format!(
                "{} ({warning})",
                tr(
                    "Atajo global no disponible; usa la bandeja o `dicta --toggle`.",
                    "Global shortcut unavailable; use the tray or `dicta --toggle`."
                )
            ),
            5000,
        );
    }

    if !app.has_model() {
        notifier.notify(
            bus.as_deref(),
            0,
            "Dicta",
            tr(
                "No hay ningún modelo descargado. Elige uno en Modelos en la bandeja o ejecuta: dicta --download-model",
                "No speech model downloaded yet. Pick one from the tray under Models or run: dicta --download-model",
            ),
            6000,
        );
    }

    let mut wayland_hint_at = if matches!(display_server, DisplayServer::Wayland { .. }) {
        if tray.is_some() {
            Some(Instant::now() + Duration::from_millis(700))
        } else {
            notify_wayland_shortcut(bus.as_deref(), &notifier);
            None
        }
    } else {
        None
    };

    let mut last_tray_state = app.tray_state();
    let mut quit = false;

    while !quit && !TERMINATE.load(Ordering::Acquire) {
        let mut fds = Vec::with_capacity(4);
        fds.push(PollFd {
            fd: ipc_server.as_raw_fd(),
            events: POLLIN,
            revents: 0,
        });
        fds.push(PollFd {
            fd: wake.read_fd(),
            events: POLLIN,
            revents: 0,
        });
        let x11_idx = x11.as_ref().map(|x| {
            let idx = fds.len();
            fds.push(PollFd {
                fd: x.fd(),
                events: POLLIN,
                revents: 0,
            });
            idx
        });
        let dbus_idx = bus.as_ref().map(|b| {
            let idx = fds.len();
            fds.push(PollFd {
                fd: b.fd(),
                events: POLLIN,
                revents: 0,
            });
            idx
        });

        let timeout_ms = if app.needs_fast_poll() {
            33
        } else if let Some(at) = wayland_hint_at {
            at.saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(1, 700) as c_int
        } else {
            -1
        };

        let _ = sys::poll(&mut fds, timeout_ms);
        if TERMINATE.load(Ordering::Acquire) {
            break;
        }
        if fds[1].revents & POLLIN != 0 {
            wake.drain();
        }

        if fds[0].revents & POLLIN != 0 {
            while let Some((cmd, reply)) = ipc_server.accept_command() {
                match cmd {
                    IpcCommand::Toggle => {
                        app.toggle(x11.as_mut(), bus.as_deref(), &notifier);
                        reply.send(&app.status_json());
                    }
                    IpcCommand::Cancel => {
                        app.cancel(x11.as_mut());
                        reply.send(&app.status_json());
                    }
                    IpcCommand::Pause => {
                        app.set_paused(true, x11.as_mut());
                        reply.send(&app.status_json());
                    }
                    IpcCommand::Resume => {
                        app.set_paused(false, x11.as_mut());
                        reply.send(&app.status_json());
                    }
                    IpcCommand::CopyLast => match app.copy_last(bus.as_deref(), &notifier) {
                        Ok(()) => reply.send(&serde_json::json!({"ok": true})),
                        Err(error) => reply.send(&serde_json::json!({"ok": false, "error": error})),
                    },
                    IpcCommand::Status => {
                        reply.send(&app.status_json());
                    }
                    IpcCommand::Exit => {
                        reply.send(&serde_json::json!({"ok": true, "exiting": true}));
                        quit = true;
                        break;
                    }
                }
            }
        }

        if let (Some(idx), Some(x)) = (x11_idx, x11.as_mut()) {
            if fds[idx].revents & POLLIN != 0 {
                let events = x.poll_events();
                for event in events {
                    match event {
                        X11Event::Toggle => {
                            app.toggle(Some(x), bus.as_deref(), &notifier);
                        }
                        X11Event::Cancel => {
                            app.cancel(Some(x));
                        }
                    }
                }
            }
        }

        if let (Some(idx), Some(session_bus)) = (dbus_idx, bus.as_deref()) {
            if fds[idx].revents & POLLIN != 0 {
                session_bus.dispatch();
            }
        }

        if let Some(tray_handle) = &tray {
            for action in tray_handle.take_actions() {
                match action {
                    TrayAction::Toggle => app.toggle(x11.as_mut(), bus.as_deref(), &notifier),
                    TrayAction::Cancel => app.cancel(x11.as_mut()),
                    TrayAction::PauseToggle => app.set_paused(!app.paused, x11.as_mut()),
                    TrayAction::CleanupToggle => app.toggle_cleanup(bus.as_deref(), &notifier),
                    TrayAction::AutostartToggle => {
                        if let Err(error) = autostart::set_enabled(!autostart::enabled()) {
                            notifier.notify(
                                bus.as_deref(),
                                0,
                                "Dicta",
                                &format!(
                                    "{} {error}",
                                    tr(
                                        "No se pudo cambiar el inicio automático:",
                                        "Could not update autostart:"
                                    )
                                ),
                                4000,
                            );
                        }
                    }
                    TrayAction::CopyLast => {
                        let _ = app.copy_last(bus.as_deref(), &notifier);
                    }
                    TrayAction::SelectMic(mic) => {
                        app.select_microphone(mic, x11.as_mut(), bus.as_deref(), &notifier);
                    }
                    TrayAction::SelectModel(index) => {
                        app.select_model(index, x11.as_mut(), bus.as_deref(), &notifier);
                    }
                    TrayAction::RefreshMics => app.refresh_microphones(),
                    TrayAction::Quit => quit = true,
                }
            }
        }

        if let Some(at) = wayland_hint_at {
            if Instant::now() >= at {
                wayland_hint_at = None;
                if !tray.as_ref().is_some_and(Tray::portal_bound) {
                    notify_wayland_shortcut(bus.as_deref(), &notifier);
                }
            }
        }

        app.poll_events(x11.as_mut(), bus.as_deref(), &notifier);

        if let Some(tray_handle) = &tray {
            let next_state = app.tray_state();
            if next_state != last_tray_state {
                tray_handle.update(next_state.clone());
                last_tray_state = next_state;
            }
        }
    }

    SIGNAL_WAKE_FD.store(-1, Ordering::Release);
    app.cancel(x11.as_mut());
    drop(app);
    drop(tray);
    drop(x11);
    drop(ipc_server);
    drop(wake);
    Ok(())
}

fn run_control(cmd: &str, report: bool) -> Result<(), Box<dyn std::error::Error>> {
    match ipc::send_command(cmd) {
        Ok(reply) => {
            if cmd == "status" || report {
                println!("{reply}");
            }
            Ok(())
        }
        Err(_) if matches!(cmd, "exit" | "cancel") => {
            if report {
                println!("{}", serde_json::json!({"ok": false, "running": false}));
            }
            Ok(())
        }
        Err(_) if cmd == "status" || report => {
            println!("{}", serde_json::json!({"ok": false, "running": false}));
            if cmd == "status" {
                Err("Dicta is not running".into())
            } else {
                Ok(())
            }
        }
        Err(_) => Err("Dicta is not running. Start it with: dicta --daemon".into()),
    }
}

fn notify_wayland_shortcut(bus: Option<&SessionBus>, notifier: &Notifier) {
    notifier.notify(
        bus,
        0,
        "Dicta",
        tr(
            "En Wayland, asigna un atajo del sistema a `dicta --toggle` (y `dicta --cancel`).",
            "On Wayland, bind a desktop shortcut to `dicta --toggle` (and `dicta --cancel`).",
        ),
        6000,
    );
}

fn portal_trigger(config: &Config) -> String {
    let key = match config.key {
        0x20 => "space".to_string(),
        0x09 => "Tab".to_string(),
        0x0D => "Return".to_string(),
        _ => shortcut(config.key, 0),
    };
    let mut parts = Vec::new();
    if config.modifiers & 2 != 0 {
        parts.push("CTRL");
    }
    if config.modifiers & 4 != 0 {
        parts.push("ALT");
    }
    if config.modifiers & 1 != 0 {
        parts.push("SHIFT");
    }
    parts.push(&key);
    parts.join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_desktop_flags_and_preserves_headless_usage() {
        let s = |vals: &[&str]| vals.iter().map(|v| (*v).to_string()).collect::<Vec<_>>();
        assert!(!should_handle_with(&s(&[]), false));
        assert!(should_handle_with(&s(&[]), true));
        for flag in [
            "--daemon",
            "--tray",
            "--toggle",
            "--cancel",
            "--exit",
            "--status",
            "--pause",
            "--resume",
            "--copy-last",
            "--control-report",
        ] {
            assert!(should_handle_with(&s(&[flag]), false), "{flag}");
        }
        for flag in ["--help", "-h", "--unknown", "--record", "model.gguf"] {
            assert!(!should_handle_with(&s(&[flag]), true), "{flag}");
        }
    }
}
