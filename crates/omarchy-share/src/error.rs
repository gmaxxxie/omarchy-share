use std::io;

/// Unified error type for Omarchy Share.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] io::Error),

    #[error("config: {0}")]
    Config(String),

    #[error("toml: {0}")]
    Toml(#[from] toml::de::Error),

    #[error("jsonrpc: {0}")]
    Json(#[from] serde_json::Error),

    #[error("deskflow: {0}")]
    Deskflow(String),

    #[error("ipc: {0}")]
    Ipc(String),

    #[error("not found: {0}")]
    NotFound(String),
}

impl From<toml::ser::Error> for Error {
    fn from(e: toml::ser::Error) -> Self {
        Error::Config(format!("serialize: {e}"))
    }
}

pub type Result<T> = std::result::Result<T, Error>;