//! Error type for the plugin host.

use std::io;

use thiserror::Error;

/// Errors raised while discovering, spawning or talking to a plugin. A plugin misbehaving is
/// always an `Err`, never a panic or app crash.
#[derive(Debug, Error)]
pub enum PluginError {
    #[error("manifest error: {0}")]
    Manifest(String),

    #[error("plugin `{id}`: {message}")]
    Protocol { id: String, message: String },

    #[error("plugin `{id}` timed out after {timeout_ms}ms")]
    Timeout { id: String, timeout_ms: u64 },

    #[error("plugin `{id}` exited unexpectedly: {message}")]
    Exited { id: String, message: String },

    #[error("plugin `{0}` is disabled")]
    Disabled(String),

    #[error("unknown plugin `{0}`")]
    Unknown(String),

    #[error("io error: {0}")]
    Io(#[from] io::Error),
}

pub type PluginResult<T> = Result<T, PluginError>;
