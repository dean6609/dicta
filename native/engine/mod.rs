//! Native catalog engine ownership and cache lifetime.
mod ffi;
mod worker;
pub use ffi::{Backend, Cancellation, Engine, RunOptions};
pub use worker::{Completion, Worker, WorkerOptions};

use std::path::Path;

pub type Result<T> = std::result::Result<T, Error>;
pub const ENGINE_VERSION: &str = "0.6.0";
pub const MODEL_BYTES: u64 = 527_797_280;
pub const MODEL_SHA256: &str = "2afb16bce03e75f2c25aefc3dbc0eaba8734a98a6ddb3bba50147d6b6fcbcd89";
pub const GPU_MODEL_BYTES: u64 = 2_352_361_856;
pub const GPU_MODEL_SHA256: &str =
    "5541edf296d1c2eac72aa299d653ad750dc1161c8986e1a3df560c3f1507d9ca";

#[derive(Debug)]
pub enum Error {
    Cancelled,
    Message(String),
}
impl Error {
    pub fn message(value: impl std::fmt::Display) -> Self {
        Self::Message(value.to_string())
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("Cancelled"),
            Self::Message(message) => f.write_str(message),
        }
    }
}
impl std::error::Error for Error {}

/// Package/smoke validation. Kept separate from measured native load time.
pub fn verify_model(path: &Path) -> Result<()> {
    crate::models::verify(path, crate::models::for_path(path)?.weights())
}
