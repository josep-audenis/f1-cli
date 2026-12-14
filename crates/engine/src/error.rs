use std::path::PathBuf;

/// Every failure the engine can report. Variants are grouped by what the caller should do
/// about them; the CLI maps each group to one exit code.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The request itself is invalid (bad value, unsupported combination).
    #[error("{0}")]
    Usage(String),

    /// A selector ("monza", "VER") matched nothing.
    #[error("no {what} matches \"{query}\"")]
    NotFound { what: &'static str, query: String },

    /// A selector matched more than one thing equally well. Never resolved by guessing.
    #[error("\"{query}\" matches {} {what}s", candidates.len())]
    Ambiguous {
        what: &'static str,
        query: String,
        candidates: Vec<String>,
    },

    /// Network failure, HTTP error, throttling or an unparseable provider response.
    #[error("{provider}: {message}")]
    Provider {
        provider: &'static str,
        message: String,
    },

    /// Offline mode was requested and the data is not cached.
    #[error("offline mode: {url} is not in the cache")]
    OfflineMiss { url: String },

    /// The data does not exist (yet) at any provider, e.g. a race that has not been run.
    #[error("{0}")]
    NotAvailable(String),

    /// Local cache I/O failure.
    #[error("cache error at {}: {source}", path.display())]
    Cache {
        path: PathBuf,
        source: std::io::Error,
    },
}

impl Error {
    /// Stable machine-readable error code (part of the JSON error contract).
    pub fn code(&self) -> &'static str {
        match self {
            Error::Usage(_) => "usage",
            Error::NotFound { .. } => "not_found",
            Error::Ambiguous { .. } => "ambiguous_selector",
            Error::Provider { .. } => "provider_error",
            Error::OfflineMiss { .. } => "offline_cache_miss",
            Error::NotAvailable(_) => "not_available",
            Error::Cache { .. } => "cache_error",
        }
    }

    pub(crate) fn provider(provider: &'static str, message: impl Into<String>) -> Self {
        Error::Provider {
            provider,
            message: message.into(),
        }
    }
}
