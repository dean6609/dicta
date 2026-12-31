//! Native Linux desktop integration (X11 and Wayland).
mod application;
mod autostart;
mod clipboard;
mod dbus;
mod ipc;
mod runtime;
mod session_env;
mod sys;
mod tray;
mod wayland;
mod x11;

pub use runtime::{run, should_handle};
