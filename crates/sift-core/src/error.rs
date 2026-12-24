use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("config error: {0}")]
    Config(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("database error: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("invalid hotkey \"{binding}\": {reason}")]
    InvalidHotkey { binding: String, reason: String },
    #[error("provider error: {0}")]
    Provider(String),
    #[error("extraction error: {0}")]
    Extract(String),
}

pub type CoreResult<T> = Result<T, CoreError>;
