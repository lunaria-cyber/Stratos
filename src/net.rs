//! Everything that talks to the network.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig};

pub const REPO: &str = "lunaria-cyber/Stratos";
pub const BRANCH: &str = "main";

pub struct Endpoints {
    pub raw: String,
    pub api: String,
    pub uploads: String,
    pub web: String,
    pub discord: String,
    pub discord_cdn: String,
}

pub fn endpoints() -> &'static Endpoints {
    static CELL: OnceLock<Endpoints> = OnceLock::new();
    CELL.get_or_init(|| {
        #[cfg(feature = "test-endpoints")]
        if let Ok(server) = std::env::var("STRATOS_TEST_SERVER") {
            return Endpoints {
                raw: format!("{server}/raw"),
                api: format!("{server}/api"),
                uploads: format!("{server}/uploads"),
                web: format!("{server}/web"),
                discord: format!("{server}/discord"),
                discord_cdn: format!("{server}/cdn"),
            };
        }
        Endpoints {
            raw: "https://raw.githubusercontent.com".into(),
            api: "https://api.github.com".into(),
            uploads: "https://uploads.github.com".into(),
            web: "https://github.com".into(),
            discord: "https://discord.com".into(),
            discord_cdn: "https://cdn.discordapp.com".into(),
        }
    })
}

/// Only encrypted addresses are ever downloaded from or run.
pub fn is_safe_url(url: &str) -> bool {
    url.starts_with("https://") || (cfg!(any(test, feature = "test-endpoints")) && url.starts_with("http://127.0.0.1"))
}

pub fn agent() -> &'static Agent {
    static CELL: OnceLock<Agent> = OnceLock::new();
    CELL.get_or_init(|| {
        Agent::config_builder()
            .https_only(!cfg!(any(test, feature = "test-endpoints")))
            .http_status_as_error(false)
            .user_agent(concat!("Stratos/", env!("CARGO_PKG_VERSION")))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_per_read(Some(Duration::from_secs(45)))
            .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
            .build()
            .new_agent()
    })
}

/// Fetches a small file. `Ok(None)` means the server says it does not exist.
pub fn get_small(url: &str, limit: u64) -> Result<Option<Vec<u8>>> {
    if !is_safe_url(url) {
        bail!("refused an address that is not https: {url}");
    }
    let mut response = agent().get(url).call().map_err(friendly)?;
    match response.status().as_u16() {
        200 => Ok(Some(response.body_mut().with_config().limit(limit).read_to_vec()?)),
        404 => Ok(None),
        code => bail!("the server answered {code}"),
    }
}

pub fn friendly(error: ureq::Error) -> anyhow::Error {
    match error {
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => anyhow!("no connection"),
        ureq::Error::Timeout(_) => anyhow!("the connection timed out"),
        other => {
            let text = other.to_string();
            if text.contains("certificate") {
                anyhow!(
                    "the secure connection was refused. Check that this PC's date and time are right, and that no antivirus or proxy is reading secure connections"
                )
            } else if matches!(other, ureq::Error::Io(_)) {
                anyhow!("no connection ({})", text.trim_start_matches("io: "))
            } else {
                anyhow!("{text}")
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    Waiting = 0,
    Downloading = 1,
    Unpacking = 2,
    Exporting = 3,
    Packing = 4,
    Uploading = 5,
}

/// Shared between a worker thread and the window.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    phase: AtomicU8,
    /// The part of `done` that did not have to be sent. It says nothing about speed.
    pub skipped: AtomicU64,
    /// The connection is gone and is being tried again.
    stalled: AtomicBool,
    cancel: AtomicBool,
}

impl Progress {
    pub fn begin(&self, phase: Phase, total: u64) {
        self.done.store(0, Ordering::Relaxed);
        self.skipped.store(0, Ordering::Relaxed);
        self.total.store(total, Ordering::Relaxed);
        self.phase.store(phase as u8, Ordering::Relaxed);
    }
    pub fn phase(&self) -> Phase {
        match self.phase.load(Ordering::Relaxed) {
            1 => Phase::Downloading,
            2 => Phase::Unpacking,
            3 => Phase::Exporting,
            4 => Phase::Packing,
            5 => Phase::Uploading,
            _ => Phase::Waiting,
        }
    }
    pub fn add(&self, bytes: u64) {
        self.done.fetch_add(bytes, Ordering::Relaxed);
    }
    pub fn skip(&self, bytes: u64) {
        self.skipped.fetch_add(bytes, Ordering::Relaxed);
        self.add(bytes);
    }
    pub fn set(&self, bytes: u64) {
        self.done.store(bytes, Ordering::Relaxed);
    }
    pub fn fraction(&self) -> f32 {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 {
            return 0.0;
        }
        (self.done.load(Ordering::Relaxed) as f64 / total as f64).clamp(0.0, 1.0) as f32
    }
    pub fn stalled(&self) -> bool {
        self.stalled.load(Ordering::Relaxed)
    }
    pub fn set_stalled(&self, stalled: bool) {
        self.stalled.store(stalled, Ordering::Relaxed);
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    pub fn check(&self) -> Result<()> {
        if self.cancelled() { Err(Cancelled.into()) } else { Ok(()) }
    }
}

#[derive(Debug)]
pub struct Cancelled;
impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}
impl std::error::Error for Cancelled {}

/// How often something is tried before giving up. With the waits in between,
/// the connection can be gone for about half an hour.
pub const PATIENCE: u64 = 35;

/// Seconds to wait before the next try.
pub fn pause(attempt: u64) -> u64 {
    if cfg!(any(test, feature = "test-endpoints")) { 1 } else { (attempt * 5).min(60) }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
pub mod testserver {
    //! A tiny file server with range support, for download tests.
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    pub struct Server {
        pub url: String,
        pub hits: Arc<Mutex<Vec<String>>>,
    }

    /// `drop_after`: close the first connection for each path after this many bytes.
    pub fn serve(files: HashMap<String, Vec<u8>>, drop_after: Option<usize>) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(Mutex::new(Vec::new()));
        let log = hits.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let path = lines.next().unwrap().unwrap().split(' ').nth(1).unwrap().to_owned();
                let (mut from, mut to) = (0, usize::MAX);
                for line in lines.map_while(Result::ok).take_while(|l| !l.is_empty()) {
                    let line = line.to_ascii_lowercase();
                    if let Some((a, b)) = line.strip_prefix("range: bytes=").and_then(|r| r.split_once('-')) {
                        from = a.parse().unwrap();
                        to = b.parse().unwrap_or(usize::MAX);
                    }
                }
                let first = !log.lock().unwrap().iter().any(|h: &String| h.starts_with(&path));
                log.lock().unwrap().push(format!("{path}@{from}"));
                let Some(body) = files.get(&path) else {
                    let _ =
                        stream.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
                    continue;
                };
                let ranged = from > 0 || to < usize::MAX;
                let status = if ranged { "206 Partial Content" } else { "200 OK" };
                let slice = &body[from..to.saturating_add(1).min(body.len())];
                let _ =
                    write!(stream, "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", slice.len());
                let end = drop_after.filter(|_| first).unwrap_or(slice.len()).min(slice.len());
                let _ = stream.write_all(&slice[..end]);
            }
        });
        Server { url, hits }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_http_is_refused() {
        assert!(!is_safe_url("http://example.com/x"));
        assert!(!is_safe_url("file:///etc/passwd"));
        assert!(is_safe_url("https://github.com/x"));
    }
}
