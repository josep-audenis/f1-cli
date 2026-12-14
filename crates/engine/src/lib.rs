//! Data engine for the `f1` CLI.
//!
//! Fetches Formula 1 data from public providers (Jolpica F1, OpenF1), caches raw
//! responses locally and returns provider-independent domain types with provenance.
//! The engine never formats output or touches the terminal; consumers (the CLI, a future
//! MCP server or SDK) are thin adapters over [`Engine`].
//!
//! Data obtained through this crate is licensed by its providers (Jolpica F1 and
//! OpenF1: CC BY-NC-SA 4.0, non-commercial use).

pub mod analysis;
pub mod cache;
mod engine;
mod error;
mod fetch;
mod http;
pub mod model;
mod providers;
pub mod replay;
pub mod resolve;

pub use engine::{
    Engine, EngineConfig, EventSel, How, NetworkMode, Resolution, SeasonSel, Sourced,
};
pub use error::Error;
pub use fetch::SourceInfo;
pub use providers::jolpica::{LICENSE as JOLPICA_LICENSE, PROVIDER as JOLPICA};
pub use providers::openf1::{LICENSE as OPENF1_LICENSE, PROVIDER as OPENF1};

pub type Result<T, E = Error> = std::result::Result<T, E>;
