use std::fmt;

/// Error type shared by the whole core and exported through UniFFI.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum CoreError {
    #[error("adb not found: {msg}")]
    AdbMissing { msg: String },
    #[error("adb error: {msg}")]
    Adb { msg: String },
    #[error("device error: {msg}")]
    Device { msg: String },
    #[error("i/o error: {msg}")]
    Io { msg: String },
    #[error("parse error: {msg}")]
    Parse { msg: String },
    #[error("link error: {msg}")]
    Link { msg: String },
    #[error("cancelled")]
    Cancelled,
    #[error("not supported: {msg}")]
    Unsupported { msg: String },
    #[error("database error: {msg}")]
    Db { msg: String },
}

pub type Result<T> = std::result::Result<T, CoreError>;

impl CoreError {
    pub fn adb(m: impl fmt::Display) -> Self {
        CoreError::Adb { msg: m.to_string() }
    }
    pub fn device(m: impl fmt::Display) -> Self {
        CoreError::Device { msg: m.to_string() }
    }
    pub fn parse(m: impl fmt::Display) -> Self {
        CoreError::Parse { msg: m.to_string() }
    }
    pub fn link(m: impl fmt::Display) -> Self {
        CoreError::Link { msg: m.to_string() }
    }
    pub fn unsupported(m: impl fmt::Display) -> Self {
        CoreError::Unsupported { msg: m.to_string() }
    }
}

impl From<std::io::Error> for CoreError {
    fn from(e: std::io::Error) -> Self {
        CoreError::Io { msg: e.to_string() }
    }
}

impl From<rusqlite::Error> for CoreError {
    fn from(e: rusqlite::Error) -> Self {
        CoreError::Db { msg: e.to_string() }
    }
}

impl From<rustls::Error> for CoreError {
    fn from(e: rustls::Error) -> Self {
        CoreError::Link { msg: e.to_string() }
    }
}

impl From<prost::DecodeError> for CoreError {
    fn from(e: prost::DecodeError) -> Self {
        CoreError::Parse { msg: e.to_string() }
    }
}
