use thiserror::Error;

/// Unified error type across NexusMesh crates.
#[derive(Debug, Error)]
pub enum NexusError {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("database error: {0}")]
    Database(String),

    #[error("cryptography error: {0}")]
    Crypto(String),

    #[error("network error: {0}")]
    Network(String),

    #[error("virtual filesystem error: {0}")]
    Vfs(String),

    #[error("permission denied: {0}")]
    PermissionDenied(String),

    #[error("pairing failed: {0}")]
    PairingFailed(String),

    #[error("entity not found: {0}")]
    NotFound(String),

    #[error("sync conflict detected on {path}")]
    SyncConflict { path: String },

    #[error("storage quota exceeded for pool {pool_id}: requested {requested} bytes, available {available} bytes")]
    QuotaExceeded {
        pool_id: String,
        requested: u64,
        available: u64,
    },

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

pub type NexusResult<T> = Result<T, NexusError>;
