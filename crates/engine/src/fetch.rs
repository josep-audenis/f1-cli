//! Cache-aware fetching, shared by all providers. Implements the network modes and
//! stale-if-error fallback, and records provenance for every document used.

use jiff::Timestamp;
use schemars::JsonSchema;
use serde::Serialize;

use crate::cache::{self, Cache, Entry};
use crate::http::Http;
use crate::{Error, NetworkMode, Result};

/// Where one piece of data came from. Surfaces in JSON output as `meta.sources`.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SourceInfo {
    pub provider: String,
    pub url: String,
    #[schemars(with = "String")]
    pub fetched_at: Timestamp,
    pub from_cache: bool,
    /// True when served from cache past its freshness window (offline, or provider down).
    pub stale: bool,
    pub license: String,
}

pub(crate) struct Fetcher {
    pub provider: &'static str,
    pub license: &'static str,
    pub base_url: String,
    pub http: Http,
    pub cache: Cache,
    pub mode: NetworkMode,
    pub now: Timestamp,
}

impl Fetcher {
    /// `key` is the request path relative to `base_url`, including any query string.
    /// `season` selects the freshness policy.
    pub fn get(
        &self,
        key: &str,
        season: Option<u16>,
        sources: &mut Vec<SourceInfo>,
    ) -> Result<serde_json::Value> {
        let url = format!("{}{}", self.base_url, key);
        let cached = self.cache.get(self.provider, key);
        let is_fresh =
            |e: &Entry| self.now.duration_since(e.fetched_at) < cache::fresh_for(season, self.now);
        let source = |e: &Entry, from_cache: bool| SourceInfo {
            provider: self.provider.to_owned(),
            url: e.url.clone(),
            fetched_at: e.fetched_at,
            from_cache,
            stale: from_cache && !is_fresh(e),
            license: self.license.to_owned(),
        };

        let use_cached = match (&self.mode, &cached) {
            (NetworkMode::Offline, None) => return Err(Error::OfflineMiss { url }),
            (NetworkMode::Offline, Some(_)) => true,
            (NetworkMode::Online, Some(e)) => is_fresh(e),
            _ => false,
        };
        if let (true, Some(e)) = (use_cached, &cached) {
            tracing::debug!(%url, "cache hit");
            sources.push(source(e, true));
            return Ok(e.body.clone());
        }

        match self.http.get_json(&url) {
            Ok(body) => {
                let entry = Entry {
                    url,
                    fetched_at: Timestamp::now(),
                    body,
                };
                if let Err(e) = self.cache.put(self.provider, key, &entry) {
                    tracing::warn!("could not write cache: {e}");
                }
                sources.push(source(&entry, false));
                Ok(entry.body)
            }
            Err(err) => match cached {
                Some(e) => {
                    tracing::warn!("{err}; using cached copy from {}", e.fetched_at);
                    let mut s = source(&e, true);
                    s.stale = true;
                    sources.push(s);
                    Ok(e.body)
                }
                None => Err(err),
            },
        }
    }
}
