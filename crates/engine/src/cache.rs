//! File-based cache of raw provider responses.
//!
//! One JSON file per request: `<root>/v1/<provider>/<request path>[.<query>].json`,
//! holding `{url, fetched_at, body}`. Writes go to a temp file and are renamed into place,
//! so readers never see a partial entry and concurrent processes are safe.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use jiff::{SignedDuration, Timestamp};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Error, Result};

const LAYOUT_VERSION: &str = "v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub url: String,
    pub fetched_at: Timestamp,
    pub body: serde_json::Value,
}

pub struct Cache {
    /// `<cache_dir>/v1`
    root: PathBuf,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct CacheStatus {
    pub path: String,
    pub providers: Vec<ProviderCacheStatus>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ProviderCacheStatus {
    pub provider: String,
    pub entries: u64,
    pub bytes: u64,
    #[schemars(with = "Option<String>")]
    pub oldest: Option<Timestamp>,
    #[schemars(with = "Option<String>")]
    pub newest: Option<Timestamp>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ClearReport {
    pub path: String,
    pub removed_entries: u64,
    pub removed_bytes: u64,
}

/// How long an entry stays fresh. `season` is the season the request is about
/// (`None` for season-independent requests such as a circuit's history).
///
/// shortcut: past seasons are revalidated monthly rather than per-event age; upgrade to
/// schedule-aware freshness if users hit stale current-season corrections.
pub fn fresh_for(season: Option<u16>, now: Timestamp) -> SignedDuration {
    let current_year = now.to_zoned_datetime(jiff::tz::TimeZone::UTC).year();
    match season {
        Some(s) if i32::from(s) < i32::from(current_year) => SignedDuration::from_hours(24 * 30),
        Some(_) => SignedDuration::from_hours(1),
        None => SignedDuration::from_hours(24),
    }
}

impl Cache {
    pub fn new(cache_dir: &Path) -> Self {
        Cache {
            root: cache_dir.join(LAYOUT_VERSION),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path_for(&self, provider: &str, key: &str) -> PathBuf {
        let (path, query) = key.split_once('?').unwrap_or((key, ""));
        let path = path.trim_end_matches(".json").trim_matches('/');
        let mut out = self.root.join(provider);
        for seg in path.split('/').filter(|s| !s.is_empty()) {
            out.push(sanitize(seg));
        }
        let mut query: Vec<&str> = query.split('&').filter(|q| !q.is_empty()).collect();
        query.sort_unstable();
        let mut file = out
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        for q in query {
            file.push('.');
            file.push_str(&sanitize(q));
        }
        file.push_str(".json");
        out.set_file_name(file);
        out
    }

    /// Returns the cached entry, or `None` on a miss. A corrupt entry counts as a miss.
    pub fn get(&self, provider: &str, key: &str) -> Option<Entry> {
        let path = self.path_for(provider, key);
        let bytes = fs::read(&path).ok()?;
        match serde_json::from_slice(&bytes) {
            Ok(e) => Some(e),
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "ignoring corrupt cache entry");
                None
            }
        }
    }

    pub fn put(&self, provider: &str, key: &str, entry: &Entry) -> Result<()> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let path = self.path_for(provider, key);
        let io = |source| Error::Cache {
            path: path.clone(),
            source,
        };
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(io)?;
        }
        let tmp = path.with_extension(format!(
            "tmp.{}.{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let bytes = serde_json::to_vec(entry).map_err(|e| io(e.into()))?;
        fs::write(&tmp, bytes).map_err(io)?;
        fs::rename(&tmp, &path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            io(e)
        })
    }

    pub fn status(&self) -> CacheStatus {
        let mut providers = Vec::new();
        if let Ok(dirs) = fs::read_dir(&self.root) {
            let mut dirs: Vec<_> = dirs.flatten().filter(|d| d.path().is_dir()).collect();
            dirs.sort_by_key(|d| d.file_name());
            for d in dirs {
                let mut s = ProviderCacheStatus {
                    provider: d.file_name().to_string_lossy().into_owned(),
                    entries: 0,
                    bytes: 0,
                    oldest: None,
                    newest: None,
                };
                walk(&d.path(), &mut |p, len| {
                    s.entries += 1;
                    s.bytes += len;
                    let fetched = fs::read(p)
                        .ok()
                        .and_then(|b| serde_json::from_slice::<Entry>(&b).ok())
                        .map(|e| e.fetched_at);
                    if let Some(t) = fetched {
                        s.oldest = Some(s.oldest.map_or(t, |o| o.min(t)));
                        s.newest = Some(s.newest.map_or(t, |n| n.max(t)));
                    }
                });
                providers.push(s);
            }
        }
        CacheStatus {
            path: self.root.display().to_string(),
            providers,
        }
    }

    /// Deletes cached entries (all providers, or one). Only ever touches `<cache_dir>/v1`.
    pub fn clear(&self, provider: Option<&str>) -> Result<ClearReport> {
        let target = match provider {
            Some(p) => self.root.join(sanitize(p)),
            None => self.root.clone(),
        };
        let mut report = ClearReport {
            path: target.display().to_string(),
            removed_entries: 0,
            removed_bytes: 0,
        };
        if !target.exists() {
            return Ok(report);
        }
        walk(&target, &mut |_, len| {
            report.removed_entries += 1;
            report.removed_bytes += len;
        });
        fs::remove_dir_all(&target).map_err(|source| Error::Cache {
            path: target.clone(),
            source,
        })?;
        Ok(report)
    }
}

fn walk(dir: &Path, f: &mut dyn FnMut(&Path, u64)) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, f);
        } else if p.extension().is_some_and(|x| x == "json") {
            f(&p, e.metadata().map(|m| m.len()).unwrap_or(0));
        }
    }
}

/// Keeps cache paths portable: lowercase ASCII alphanumerics plus `-_=,`.
fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'a'..='z' | '0'..='9' | '-' | '_' | '=' => c,
            'A'..='Z' => c.to_ascii_lowercase(),
            _ => '_',
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("f1cli-cache-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn readable_paths_with_sorted_query() {
        let c = Cache::new(Path::new("/c"));
        let p = c.path_for("jolpica", "2025/5/results.json?offset=0&limit=100");
        let expected: PathBuf = [
            "/c",
            "v1",
            "jolpica",
            "2025",
            "5",
            "results.limit=100.offset=0.json",
        ]
        .iter()
        .collect();
        assert_eq!(p, expected);
        // traversal attempts stay inside the provider dir
        let p = c.path_for("jolpica", "../../etc/passwd");
        assert!(p.starts_with(Path::new("/c/v1/jolpica")));
        assert!(!p.components().any(|c| c == std::path::Component::ParentDir));
    }

    #[test]
    fn put_get_status_clear() {
        let dir = tmp_dir("roundtrip");
        let c = Cache::new(&dir);
        assert!(c.get("jolpica", "2025/races.json").is_none());
        let e = Entry {
            url: "u".into(),
            fetched_at: "2026-01-01T00:00:00Z".parse().unwrap(),
            body: serde_json::json!({"a": 1}),
        };
        c.put("jolpica", "2025/races.json", &e).unwrap();
        c.put("jolpica", "2025/races.json", &e).unwrap(); // overwrite works
        assert_eq!(c.get("jolpica", "2025/races.json").unwrap().body["a"], 1);
        let s = c.status();
        assert_eq!(s.providers.len(), 1);
        assert_eq!(s.providers[0].entries, 1);
        assert_eq!(s.providers[0].oldest, Some(e.fetched_at));
        let r = c.clear(None).unwrap();
        assert_eq!(r.removed_entries, 1);
        assert!(c.get("jolpica", "2025/races.json").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_entry_is_a_miss() {
        let dir = tmp_dir("corrupt");
        let c = Cache::new(&dir);
        let p = c.path_for("jolpica", "x.json");
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, b"{not json").unwrap();
        assert!(c.get("jolpica", "x.json").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn freshness_policy() {
        let now: Timestamp = "2026-06-01T00:00:00Z".parse().unwrap();
        assert_eq!(fresh_for(Some(2025), now), SignedDuration::from_hours(720));
        assert_eq!(fresh_for(Some(2026), now), SignedDuration::from_hours(1));
        assert_eq!(fresh_for(None, now), SignedDuration::from_hours(24));
    }
}
