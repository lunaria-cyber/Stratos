//! Everything that talks to the network.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use sha2::{Digest, Sha256};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig};

use crate::catalog::Part;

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

/// Trying again cannot help: the file is gone, or this PC cannot store it.
#[derive(Debug)]
struct Hopeless(String);
impl std::fmt::Display for Hopeless {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Hopeless {}

fn cannot_store(error: std::io::Error) -> anyhow::Error {
    Hopeless(format!("the download could not be saved: {error}")).into()
}

/// How often something is tried before giving up. With the waits in between,
/// the connection can be gone for about half an hour.
pub const PATIENCE: u64 = 35;

/// Seconds to wait before the next try.
pub fn pause(attempt: u64) -> u64 {
    if cfg!(any(test, feature = "test-endpoints")) { 1 } else { (attempt * 5).min(60) }
}

/// Downloads every part, one after another, into a single file. Whatever is
/// already in the file is checked and kept, so an interrupted download resumes.
pub fn download(parts: &[Part], dest: &Path, progress: &Progress) -> Result<()> {
    progress.begin(Phase::Downloading, parts.iter().map(|p| p.size).sum());
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(dest)
        .with_context(|| format!("could not write {}", dest.display()))?;

    let mut start = 0;
    for part in parts {
        let mut attempt = 0;
        let mut best = 0;
        loop {
            progress.check()?;
            let error = match fetch_part(part, &mut file, start, progress) {
                Ok(()) => break,
                Err(error) if progress.cancelled() || error.is::<Hopeless>() => return Err(error),
                Err(error) => error,
            };
            // Getting further counts as a fresh start, however often it drops.
            let have = file.metadata()?.len();
            if have > best {
                best = have;
                attempt = 0;
            }
            attempt += 1;
            if attempt >= PATIENCE {
                return Err(error);
            }
            progress.set_stalled(true);
            for _ in 0..pause(attempt) * 10 {
                progress.check()?;
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        start += part.size;
    }
    progress.set_stalled(false);
    file.set_len(start)?;
    file.sync_all()?;
    Ok(())
}

fn fetch_part(part: &Part, file: &mut File, start: u64, progress: &Progress) -> Result<()> {
    if !is_safe_url(&part.url) {
        bail!("refused an address that is not https: {}", part.url);
    }
    let mut have = file.metadata()?.len().saturating_sub(start).min(part.size);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];

    file.seek(SeekFrom::Start(start))?;
    let mut left = have;
    while left > 0 {
        progress.check()?;
        let want = left.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..want])?;
        hasher.update(&buffer[..want]);
        left -= want as u64;
        progress.set(start + have - left);
    }

    // What was there already says nothing about the speed.
    progress.skipped.store(start + have, Ordering::Relaxed);
    if have < part.size {
        let mut request = agent().get(&part.url).header("accept-encoding", "identity");
        if have > 0 {
            request = request.header("range", format!("bytes={have}-"));
        }
        let response = request.call().map_err(friendly)?;
        match response.status().as_u16() {
            206 if have > 0 => {}
            200 => {
                have = 0;
                hasher = Sha256::new();
            }
            416 => {
                file.set_len(start)?;
                bail!("the download has to start again");
            }
            404 | 410 => return Err(Hopeless("the download is missing from the server".into()).into()),
            code => bail!("the server answered {code}"),
        }
        file.set_len(start + have).map_err(cannot_store)?;
        file.seek(SeekFrom::Start(start + have))?;
        progress.set(start + have);
        progress.set_stalled(false);

        let mut body = response.into_body().into_with_config().limit(u64::MAX).reader();
        while have < part.size {
            progress.check()?;
            let want = (part.size - have).min(buffer.len() as u64) as usize;
            let got = body.read(&mut buffer[..want]).context("the connection dropped")?;
            if got == 0 {
                bail!("the connection dropped");
            }
            file.write_all(&buffer[..got]).map_err(cannot_store)?;
            hasher.update(&buffer[..got]);
            have += got as u64;
            progress.add(got as u64);
        }
    }

    if hex(&hasher.finalize()) != part.sha256.to_ascii_lowercase() {
        file.set_len(start)?;
        bail!("the download does not match its checksum, so it was thrown away");
    }
    Ok(())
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
                let mut from = 0;
                for line in lines.map_while(Result::ok).take_while(|l| !l.is_empty()) {
                    let line = line.to_ascii_lowercase();
                    if let Some(range) = line.strip_prefix("range: bytes=") {
                        from = range.trim_end_matches('-').parse().unwrap();
                    }
                }
                let first = !log.lock().unwrap().iter().any(|h: &String| h.starts_with(&path));
                log.lock().unwrap().push(format!("{path}@{from}"));
                let Some(body) = files.get(&path) else {
                    let _ =
                        stream.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
                    continue;
                };
                let status = if from > 0 { "206 Partial Content" } else { "200 OK" };
                let slice = &body[from..];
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
    use std::collections::HashMap;

    fn part(server: &str, path: &str, body: &[u8]) -> Part {
        Part { url: format!("{server}{path}"), size: body.len() as u64, sha256: hex(&Sha256::digest(body)) }
    }

    #[test]
    fn joins_parts_and_resumes_after_a_dropped_connection() {
        let a: Vec<u8> = (0..700_000u32).map(|i| (i * 7) as u8).collect();
        let b: Vec<u8> = (0..300_000u32).map(|i| (i * 13) as u8).collect();
        let files = HashMap::from([("/a".to_owned(), a.clone()), ("/b".to_owned(), b.clone())]);
        let server = testserver::serve(files, Some(100_000));
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("game.zip");
        let parts = [part(&server.url, "/a", &a), part(&server.url, "/b", &b)];
        download(&parts, &dest, &Progress::default()).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), [a, b].concat());
        let hits = server.hits.lock().unwrap().clone();
        assert!(hits.iter().any(|h| h.starts_with("/a@") && h != "/a@0"), "never resumed: {hits:?}");
    }

    #[test]
    fn finished_file_is_not_downloaded_again() {
        let a = vec![5u8; 50_000];
        let server = testserver::serve(HashMap::new(), None);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("game.zip");
        std::fs::write(&dest, &a).unwrap();
        download(&[part(&server.url, "/a", &a)], &dest, &Progress::default()).unwrap();
        assert!(server.hits.lock().unwrap().is_empty());
    }

    #[test]
    fn a_missing_file_is_reported_at_once() {
        let server = testserver::serve(HashMap::new(), None);
        let dir = tempfile::tempdir().unwrap();
        let started = std::time::Instant::now();
        let parts = [part(&server.url, "/gone", b"x")];
        let error = download(&parts, &dir.path().join("g.zip"), &Progress::default()).unwrap_err();
        assert!(error.to_string().contains("missing"));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn altered_download_is_rejected() {
        let good = vec![1u8; 10_000];
        let bad = vec![2u8; 10_000];
        let server = testserver::serve(HashMap::from([("/a".to_owned(), bad)]), None);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("game.zip");
        let mut file = OpenOptions::new().create(true).truncate(true).read(true).write(true).open(&dest).unwrap();
        let error = fetch_part(&part(&server.url, "/a", &good), &mut file, 0, &Progress::default()).unwrap_err();
        assert!(error.to_string().contains("checksum"));
        assert_eq!(file.metadata().unwrap().len(), 0);
    }

    #[test]
    fn plain_http_is_refused() {
        assert!(!is_safe_url("http://example.com/x"));
        assert!(!is_safe_url("file:///etc/passwd"));
        assert!(is_safe_url("https://github.com/x"));
    }
}
