use thiserror::Error;

#[derive(Debug, Error)]
pub enum NetPulseError {
    #[error("Database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("CSV export error: {0}")]
    Csv(#[from] csv::Error),

    #[error("HTTP / network error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("Windows networking API error: {0}")]
    WindowsApi(String),

    #[error("Diagnostics error: {0}")]
    Diagnostics(String),

    #[error("Invalid input or configuration: {0}")]
    Validation(String),

    #[error("Updater error: {0}")]
    Updater(String),

    #[error("Migration error at version {version}: {message}")]
    Migration { version: i64, message: String },
}

pub type Result<T> = std::result::Result<T, NetPulseError>;
