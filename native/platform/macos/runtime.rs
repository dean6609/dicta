//! macOS desktop daemon runtime: IPC routing, background IPC listener, and AppKit run loop.
use super::{
    application::Application,
    ffi::{self, Callbacks, MenuHandle},
    ipc::{self, Command as IpcCommand, Reply as IpcReply, Server as IpcServer, StopSignal},
};
use crate::{config::Config, locale::text as tr};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

type IpcQueue = Arc<Mutex<VecDeque<(IpcCommand, IpcReply)>>>;

struct RuntimeContext {
    app: RefCell<Application>,
    ipc_queue: IpcQueue,
}

impl RuntimeContext {
    fn drain_ipc(&self) {
        let mut pending = Vec::new();
        if let Ok(mut queue) = self.ipc_queue.lock() {
            while let Some(item) = queue.pop_front() {
                pending.push(item);
            }
        }
        if pending.is_empty() {
            return;
        }
        let mut open_menu = false;
        {
            let Ok(mut app) = self.app.try_borrow_mut() else {
                return;
            };
            for (cmd, reply) in pending {
                match cmd {
                    IpcCommand::Toggle => {
                        app.toggle();
                        reply.send(&app.status_json());
                    }
                    IpcCommand::Cancel => {
                        app.cancel();
                        reply.send(&app.status_json());
                    }
                    IpcCommand::Pause => {
                        app.set_paused(true);
                        reply.send(&app.status_json());
                    }
                    IpcCommand::Resume => {
                        app.set_paused(false);
                        reply.send(&app.status_json());
                    }
                    IpcCommand::CopyLast => match app.copy_last() {
                        Ok(()) => reply.send(&serde_json::json!({"ok": true})),
                        Err(error) => reply.send(&serde_json::json!({"ok": false, "error": error})),
                    },
                    IpcCommand::Status => {
                        reply.send(&app.status_json());
                    }
                    IpcCommand::Menu => {
                        reply.send(&serde_json::json!({"ok": true}));
                        open_menu = true;
                    }
                    IpcCommand::Exit => {
                        reply.send(&serde_json::json!({"ok": true, "exiting": true}));
                        ffi::stop();
                        break;
                    }
                }
            }
        }
        if open_menu {
            ffi::open_menu();
        }
    }
}

unsafe fn context<'a>(raw: *mut c_void) -> Option<&'a RuntimeContext> {
    raw.cast::<RuntimeContext>().as_ref()
}

extern "C" fn on_hotkey(ctx: *mut c_void) {
    // SAFETY: ctx is a live RuntimeContext owned by run() for the entire AppKit run loop.
    if let Some(rt) = unsafe { context(ctx) } {
        if let Ok(mut app) = rt.app.try_borrow_mut() {
            app.toggle();
        }
    }
}

extern "C" fn on_escape(ctx: *mut c_void) {
    // SAFETY: ctx is a live RuntimeContext owned by run() for the entire AppKit run loop.
    if let Some(rt) = unsafe { context(ctx) } {
        if let Ok(mut app) = rt.app.try_borrow_mut() {
            app.cancel();
        }
    }
}

extern "C" fn on_wake(ctx: *mut c_void) {
    // SAFETY: ctx is a live RuntimeContext owned by run() for the entire AppKit run loop.
    if let Some(rt) = unsafe { context(ctx) } {
        rt.drain_ipc();
        if let Ok(mut app) = rt.app.try_borrow_mut() {
            app.poll_events();
        }
    }
}

extern "C" fn on_tick(ctx: *mut c_void) {
    // SAFETY: ctx is a live RuntimeContext owned by run() for the entire AppKit run loop.
    if let Some(rt) = unsafe { context(ctx) } {
        if let Ok(mut app) = rt.app.try_borrow_mut() {
            app.tick();
        }
    }
}

extern "C" fn on_menu_open(ctx: *mut c_void, menu: *mut c_void) {
    // SAFETY: ctx is a live RuntimeContext owned by run() for the entire AppKit run loop.
    if let Some(rt) = unsafe { context(ctx) } {
        if let Ok(app) = rt.app.try_borrow() {
            app.populate_menu(MenuHandle::from_raw(menu));
        }
    }
}

extern "C" fn on_menu_action(ctx: *mut c_void, kind: i32, index: i32) {
    // SAFETY: ctx is a live RuntimeContext owned by run() for the entire AppKit run loop.
    if let Some(rt) = unsafe { context(ctx) } {
        if let Ok(mut app) = rt.app.try_borrow_mut() {
            app.handle_menu_action(kind, index);
        }
    }
}

extern "C" fn on_overlay_action(ctx: *mut c_void, action: i32) {
    // SAFETY: ctx is a live RuntimeContext owned by run() for the entire AppKit run loop.
    if let Some(rt) = unsafe { context(ctx) } {
        if let Ok(mut app) = rt.app.try_borrow_mut() {
            app.handle_overlay_action(action);
        }
    }
}

extern "C" fn on_shortcut_captured(ctx: *mut c_void, vk: u16, mods: u8) {
    // SAFETY: ctx is a live RuntimeContext owned by run() for the entire AppKit run loop.
    if let Some(rt) = unsafe { context(ctx) } {
        if let Ok(mut app) = rt.app.try_borrow_mut() {
            app.handle_shortcut_captured(vk, mods);
        }
    }
}

extern "C" fn on_terminate(ctx: *mut c_void) {
    // SAFETY: ctx is a live RuntimeContext owned by run() for the entire AppKit run loop.
    if let Some(rt) = unsafe { context(ctx) } {
        if let Ok(mut app) = rt.app.try_borrow_mut() {
            app.cancel();
        }
    }
}

pub fn should_handle(args: &[String]) -> bool {
    let has_gui = if args.is_empty() {
        ffi::has_gui_session()
    } else {
        false
    };
    should_handle_with(args, has_gui)
}

pub fn should_handle_with(args: &[String], has_gui: bool) -> bool {
    let Some(first) = args.first() else {
        return has_gui;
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
            | "--menu"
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
            "--menu" => return Some("menu"),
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

    if !ffi::has_gui_session() {
        return Err("No macOS graphical session found. Use 'dicta --record' in a terminal.".into());
    }

    let config = Config::load()?;
    let ipc_queue: IpcQueue = Arc::new(Mutex::new(VecDeque::new()));
    let rt = Box::new(RuntimeContext {
        app: RefCell::new(Application::new(config, option_path(args, "--model"))),
        ipc_queue: Arc::clone(&ipc_queue),
    });
    let rt_ptr = (&*rt) as *const RuntimeContext as *mut c_void;

    let callbacks = Callbacks {
        ctx: rt_ptr,
        on_hotkey: Some(on_hotkey),
        on_escape: Some(on_escape),
        on_wake: Some(on_wake),
        on_tick: Some(on_tick),
        on_menu_open: Some(on_menu_open),
        on_menu_action: Some(on_menu_action),
        on_overlay_action: Some(on_overlay_action),
        on_shortcut_captured: Some(on_shortcut_captured),
        on_terminate: Some(on_terminate),
    };

    if !ffi::init(&callbacks) {
        return Err("Could not initialize macOS status bar application".into());
    }

    let stop_signal = Arc::new(StopSignal::new()?);
    let stop_fd = stop_signal.read_fd();
    let listener_fd = ipc_server.as_raw_fd();
    let queue_for_thread = Arc::clone(&ipc_queue);
    let ipc_thread = thread::spawn(move || {
        while ipc::wait_readable(listener_fd, stop_fd) {
            while let Some(item) = ipc_server.accept_command() {
                if let Ok(mut queue) = queue_for_thread.lock() {
                    queue.push_back(item);
                }
                ffi::wake_main();
            }
        }
        drop(ipc_server);
    });

    {
        let mut app = rt.app.borrow_mut();
        let hotkey_ok = app.register_configured_hotkey();
        app.sync_ui();
        if !app.has_model() {
            app.show_startup_notice(tr(
                "No hay ningún modelo descargado. Elige uno en Modelos en la barra de menú o ejecuta: dicta --download-model",
                "No speech model downloaded yet. Pick one under Models in the menu bar or run: dicta --download-model",
            ));
        } else if !hotkey_ok {
            app.show_startup_notice(tr(
                "El atajo global está ocupado. Cámbialo desde la barra de menú o usa `dicta --toggle`.",
                "Global shortcut is unavailable. Change it in the menu bar or use `dicta --toggle`.",
            ));
        }
    }

    ffi::run();

    stop_signal.trigger();
    let _ = ipc_thread.join();
    ffi::shutdown();
    drop(rt);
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
            "--menu",
            "--control-report",
        ] {
            assert!(should_handle_with(&s(&[flag]), false), "{flag}");
        }
        for flag in [
            "--help",
            "-h",
            "--unknown",
            "--record",
            "--download-model",
            "model.gguf",
        ] {
            assert!(!should_handle_with(&s(&[flag]), true), "{flag}");
        }
    }
}
