//! Data engine for the `f1` CLI.
//!
//! Fetches Formula 1 data from public providers (currently Jolpica F1), caches raw
//! responses locally and returns provider-independent domain types with provenance.
//! The engine never formats output or touches the terminal; consumers (the CLI, a future
//! MCP server or SDK) are thin adapters over [`Engine`].
//!
//! Data obtained through this crate is licensed by its providers (Jolpica F1:
//! CC BY-NC-SA 4.0, non-commercial use).

pub mod cache;
mod engine;
mod error;
mod fetch;
mod http;
pub mod model;
mod providers;
pub mod resolve;

pub use engine::{
    Engine, EngineConfig, EventSel, How, NetworkMode, Resolution, SeasonSel, Sourced,
};
pub use error::Error;
pub use fetch::SourceInfo;
pub use providers::jolpica::{LICENSE as JOLPICA_LICENSE, PROVIDER as JOLPICA};

pub type Result<T, E = Error> = std::result::Result<T, E>;
