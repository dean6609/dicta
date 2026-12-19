//! Native catalog engine ownership and cache lifetime.
mod ffi;
mod worker;
pub use ffi::{Backend, Cancellation, Engine};
pub use worker::{Completion, Worker};

use std::path::Path;

pub type Result<T> = std::result::Result<T, Error>;
pub const ENGINE_VERSION: &str = "0.6.0";
pub const MODEL_BYTES: u64 = 740_363_168;
pub const MODEL_SHA256: &str = "007a59761e9258779f189df396b50d12b83bb5b79e66df4b955c230d2f2a0a59";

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
