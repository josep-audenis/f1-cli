//! Blocking HTTP with provider etiquette: versioned User-Agent, client-side rate limit,
//! `Retry-After` on 429, bounded retries on transient failures.

use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::{Error, Result};

const MAX_RETRIES: u32 = 2;
/// Longest `Retry-After` we are willing to sit through before giving up.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(60);

pub struct Http {
    provider: &'static str,
    agent: ureq::Agent,
    /// Minimum spacing between requests; set below the provider's published burst limit.
    min_interval: Duration,
    /// Treat HTTP 404 as an empty JSON array (OpenF1 answers "no results" that way).
    empty_on_404: bool,
    last_request: Mutex<Option<Instant>>,
}

impl Http {
    pub fn new(provider: &'static str, user_agent: &str, min_interval: Duration) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .user_agent(user_agent)
            .build()
            .into();
        Http {
            provider,
            agent,
            min_interval,
            empty_on_404: false,
            last_request: Mutex::new(None),
        }
    }

    pub fn empty_on_404(mut self) -> Self {
        self.empty_on_404 = true;
        self
    }

    // shortcut: limits spacing within one process only; concurrent processes (CLI + MCP)
    // each get their own budget. Upgrade to a cross-process limiter if that bites.
    fn throttle(&self) {
        let mut last = self
            .last_request
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(prev) = *last {
            let elapsed = prev.elapsed();
            if elapsed < self.min_interval {
                std::thread::sleep(self.min_interval - elapsed);
            }
        }
        *last = Some(Instant::now());
    }

    /// GET a JSON document.
    pub fn get_json(&self, url: &str) -> Result<serde_json::Value> {
        let mut attempt = 0;
        loop {
            self.throttle();
            tracing::debug!(%url, attempt, "GET");
            let outcome = self
                .agent
                .get(url)
                .header("Accept", "application/json")
                .call();
            let last = attempt >= MAX_RETRIES;
            let wait = match outcome {
                Ok(mut resp) => {
                    let status = resp.status().as_u16();
                    let body = resp
                        .body_mut()
                        .read_to_string()
                        .map_err(|e| self.err(format!("reading response from {url}: {e}")))?;
                    match status {
                        404 if self.empty_on_404 => return Ok(serde_json::json!([])),
                        200..=299 => {
                            return serde_json::from_str(&body)
                                .map_err(|e| self.err(format!("invalid JSON from {url}: {e}")));
                        }
                        429 => {
                            let retry_after = resp
                                .headers()
                                .get("retry-after")
                                .and_then(|v| v.to_str().ok())
                                .and_then(|v| v.trim().parse::<u64>().ok())
                                .map(Duration::from_secs);
                            match retry_after {
                                Some(d) if d > MAX_RETRY_AFTER || last => {
                                    return Err(self.err(format!(
                                        "rate limited (HTTP 429); retry after {}s",
                                        d.as_secs()
                                    )));
                                }
                                None if last => {
                                    return Err(self.err("rate limited (HTTP 429)"));
                                }
                                Some(d) => d,
                                None => backoff(attempt),
                            }
                        }
                        500..=599 if !last => backoff(attempt),
                        _ => {
                            return Err(
                                self.err(format!("HTTP {status} for {url}: {}", snippet(&body)))
                            );
                        }
                    }
                }
                Err(e) if last => return Err(self.err(format!("request to {url} failed: {e}"))),
                Err(e) => {
                    tracing::debug!(%url, error = %e, "transient failure, retrying");
                    backoff(attempt)
                }
            };
            tracing::warn!(
                provider = self.provider,
                "retrying in {:.1}s",
                wait.as_secs_f32()
            );
            std::thread::sleep(wait);
            attempt += 1;
        }
    }

    fn err(&self, message: impl Into<String>) -> Error {
        Error::provider(self.provider, message)
    }
}

/// 0.5s, 1.5s, ... plus up to 250ms of jitter so parallel clients do not retry in lockstep.
fn backoff(attempt: u32) -> Duration {
    let jitter = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::from(d.subsec_millis()) % 250)
        .unwrap_or(0);
    Duration::from_millis(500 * 3u64.pow(attempt) + jitter)
}

fn snippet(body: &str) -> String {
    let s: String = body.chars().take(200).collect();
    s.replace(['\n', '\r'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex as StdMutex};

    /// Minimal HTTP/1.1 server: serves canned responses in order, records request heads.
    fn serve(responses: Vec<String>) -> (String, Arc<StdMutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(StdMutex::new(Vec::new()));
        let seen2 = seen.clone();
        std::thread::spawn(move || {
            for resp in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    head.push_str(&line);
                }
                seen2.lock().unwrap().push(head);
                stream.write_all(resp.as_bytes()).unwrap();
            }
        });
        (url, seen)
    }

    fn resp(status: &str, headers: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
            body.len()
        )
    }

    fn client() -> Http {
        Http::new("test", "f1cli-test/0.0.0", Duration::from_millis(0))
    }

    #[test]
    fn sends_user_agent_and_parses_json() {
        let (url, seen) = serve(vec![resp("200 OK", "", r#"{"ok":true}"#)]);
        let v = client().get_json(&format!("{url}/x.json")).unwrap();
        assert_eq!(v["ok"], true);
        let head = seen.lock().unwrap()[0].to_lowercase();
        assert!(head.contains("user-agent: f1cli-test/0.0.0"), "{head}");
    }

    #[test]
    fn honours_retry_after_then_succeeds() {
        let (url, seen) = serve(vec![
            resp("429 Too Many Requests", "Retry-After: 1\r\n", ""),
            resp("200 OK", "", "[]"),
        ]);
        let start = Instant::now();
        client().get_json(&format!("{url}/x.json")).unwrap();
        assert!(start.elapsed() >= Duration::from_secs(1));
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[test]
    fn gives_up_on_long_retry_after() {
        let (url, _) = serve(vec![resp(
            "429 Too Many Requests",
            "Retry-After: 3600\r\n",
            "",
        )]);
        let err = client().get_json(&format!("{url}/x.json")).unwrap_err();
        assert!(err.to_string().contains("rate limited"), "{err}");
    }

    #[test]
    fn retries_5xx_and_reports_4xx() {
        let (url, seen) = serve(vec![
            resp("503 Service Unavailable", "", ""),
            resp("400 Bad Request", "", r#"{"detail":"nope"}"#),
        ]);
        let err = client().get_json(&format!("{url}/x.json")).unwrap_err();
        assert!(err.to_string().contains("HTTP 400"), "{err}");
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[test]
    fn not_found_as_empty_when_configured() {
        let (url, _) = serve(vec![
            resp("404 Not Found", "", r#"{"detail":"No results found."}"#),
            resp("404 Not Found", "", ""),
        ]);
        let empty = client()
            .empty_on_404()
            .get_json(&format!("{url}/a"))
            .unwrap();
        assert_eq!(empty, serde_json::json!([]));
        let err = client().get_json(&format!("{url}/b")).unwrap_err();
        assert!(err.to_string().contains("HTTP 404"), "{err}");
    }

    #[test]
    fn throttle_spaces_requests() {
        let http = Http::new("test", "ua", Duration::from_millis(200));
        let start = Instant::now();
        http.throttle();
        http.throttle();
        http.throttle();
        assert!(start.elapsed() >= Duration::from_millis(400));
    }
}
