//! Native macOS desktop integration (menu bar, Carbon global shortcut, floating overlay, safe paste).
mod application;
mod autostart;
mod ffi;
mod ipc;
mod runtime;

pub use runtime::{run, should_handle};

pub fn preferred_language_is_spanish() -> bool {
    ffi::preferred_spanish()
}
