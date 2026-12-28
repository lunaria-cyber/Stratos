//! Downloading big files: several connections at once, each on its own stretch
//! of the file, so that one slow or dead connection does not hold up the rest.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

use crate::catalog::Part;
use crate::net::{self, Phase, Progress, hex, is_safe_url};

const CONNECTIONS: usize = if cfg!(test) { 3 } else { 8 };
/// What one connection fetches before it moves on.
const STRETCH: u64 = if cfg!(test) { 64 * 1024 } else { 16 << 20 };
/// A connection that sends nothing for this long is replaced.
const SILENCE: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 12 });
/// How long a connection is watched before it is called slow.
const WATCH: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 8 });
/// The download is given up when not one byte came in this time.
const PATIENCE: Duration = Duration::from_secs(if cfg!(any(test, feature = "test-endpoints")) { 40 } else { 30 * 60 });
/// How often a part may arrive damaged.
const DAMAGED: u32 = 3;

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

/// Remembers which stretches of an unfinished file are there.
pub fn notes_for(dest: &Path) -> PathBuf {
    let mut name = dest.as_os_str().to_owned();
    name.push(".have");
    name.into()
}

struct Stretch {
    part: usize,
    /// Where it begins in its part, and in the finished file.
    in_part: u64,
    at: u64,
    size: u64,
    have: AtomicU64,
}

impl Stretch {
    fn left(&self) -> u64 {
        self.size - self.have.load(Relaxed)
    }
}

#[derive(Default, Clone)]
struct PartState {
    checked: bool,
    checking: bool,
    damaged: u32,
}

struct Desk {
    taken: Vec<bool>,
    parts: Vec<PartState>,
    failed: Option<anyhow::Error>,
}

enum Job {
    Fetch(usize),
    Check(usize),
    Wait,
    Done,
}

/// How long a slow connection is put up with. It doubles every time one is
/// replaced, so that a line that is simply slow is left in peace, and starts
/// over when the new connection turned out to be faster.
struct Grace {
    wait: Duration,
    /// The speed of the connection that was just given up.
    left: Option<u64>,
}

struct Fetcher<'a> {
    parts: &'a [Part],
    dest: &'a Path,
    progress: &'a Progress,
    stretches: Vec<Stretch>,
    desk: Mutex<Desk>,
    stop: AtomicBool,
    started: Instant,
    /// Milliseconds after `started` when the last byte came in.
    heard: AtomicU64,
    /// Bytes per second of every connection, to tell a slow one from a slow line.
    rates: Vec<AtomicU64>,
}

/// Downloads every part into a single file. Whatever is already there is
/// checked and kept, so an interrupted download goes on where it was.
pub fn download(parts: &[Part], dest: &Path, progress: &Progress) -> Result<()> {
    let total = parts.iter().map(|p| p.size).sum();
    progress.begin(Phase::Downloading, total);
    if let Some(part) = parts.iter().find(|p| !is_safe_url(&p.url)) {
        bail!("refused an address that is not https: {}", part.url);
    }
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(dest)
        .with_context(|| format!("could not write {}", dest.display()))?;

    let fetcher = Fetcher::new(parts, dest, progress, file.metadata()?.len());
    let have = fetcher.stretches.iter().map(|s| s.have.load(Relaxed)).sum();
    progress.skip(have);
    // Written first, because from now on there can be gaps. Without notes a gap
    // would only cost time: the checksum finds it and that part comes again.
    let _ = fetcher.write_notes();

    let workers = CONNECTIONS.min(fetcher.stretches.len().max(1));
    std::thread::scope(|scope| {
        let hands: Vec<_> = (0..workers)
            .map(|n| {
                scope.spawn({
                    let f = &fetcher;
                    move || f.work(n)
                })
            })
            .collect();
        let mut noted = Instant::now();
        while !hands.iter().all(|h| h.is_finished()) {
            std::thread::sleep(Duration::from_millis(if cfg!(test) { 5 } else { 100 }));
            progress.set_stalled(fetcher.quiet() > SILENCE);
            if fetcher.quiet() > PATIENCE {
                fetcher.fail(anyhow::anyhow!("no connection"));
            }
            if noted.elapsed() > Duration::from_secs(2) {
                let _ = fetcher.write_notes();
                noted = Instant::now();
            }
        }
    });
    progress.set_stalled(false);
    let _ = fetcher.write_notes();
    progress.check()?;
    let desk = fetcher.desk.into_inner().unwrap_or_else(|e| e.into_inner());
    if let Some(error) = desk.failed {
        return Err(error);
    }
    if !desk.parts.iter().all(|p| p.checked) {
        bail!("the download stopped before it was complete");
    }
    file.set_len(total)?;
    file.sync_all()?;
    let _ = std::fs::remove_file(notes_for(dest));
    Ok(())
}

impl<'a> Fetcher<'a> {
    fn new(parts: &'a [Part], dest: &'a Path, progress: &'a Progress, length: u64) -> Self {
        let mut stretches = Vec::new();
        let mut start = 0;
        for (index, part) in parts.iter().enumerate() {
            let mut in_part = 0;
            while in_part < part.size {
                let size = STRETCH.min(part.size - in_part);
                stretches.push(Stretch { part: index, in_part, at: start + in_part, size, have: AtomicU64::new(0) });
                in_part += size;
            }
            start += part.size;
        }
        let noted = read_notes(dest, parts, stretches.len());
        for (index, stretch) in stretches.iter().enumerate() {
            // Versions before 1.5 wrote the file from front to back, without notes.
            let there = length.saturating_sub(stretch.at).min(stretch.size);
            let have = noted.as_ref().map_or(there, |n| n[index].min(there));
            stretch.have.store(have, Relaxed);
        }
        let desk =
            Desk { taken: vec![false; stretches.len()], parts: vec![PartState::default(); parts.len()], failed: None };
        Self {
            parts,
            dest,
            progress,
            stretches,
            desk: Mutex::new(desk),
            stop: AtomicBool::new(false),
            started: Instant::now(),
            heard: AtomicU64::new(0),
            rates: (0..CONNECTIONS).map(|_| AtomicU64::new(0)).collect(),
        }
    }

    fn desk(&self) -> std::sync::MutexGuard<'_, Desk> {
        self.desk.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn hear(&self) {
        self.heard.store(self.started.elapsed().as_millis() as u64, Relaxed);
    }

    fn quiet(&self) -> Duration {
        self.started.elapsed().saturating_sub(Duration::from_millis(self.heard.load(Relaxed)))
    }

    fn over(&self) -> bool {
        self.stop.load(Relaxed) || self.progress.cancelled()
    }

    fn fail(&self, error: anyhow::Error) {
        self.desk().failed.get_or_insert(error);
        self.stop.store(true, Relaxed);
    }

    fn write_notes(&self) -> std::io::Result<()> {
        let have: Vec<String> = self.stretches.iter().map(|s| s.have.load(Relaxed).to_string()).collect();
        let notes = notes_for(self.dest);
        let fresh = notes.with_extension("tmp");
        std::fs::write(&fresh, format!("{}\n{}\n", mark(self.parts), have.join(" ")))?;
        std::fs::rename(fresh, notes)
    }

    fn next(&self) -> Job {
        let mut desk = self.desk();
        if desk.parts.iter().all(|p| p.checked) {
            return Job::Done;
        }
        let mut missing = vec![false; self.parts.len()];
        for stretch in &self.stretches {
            missing[stretch.part] |= stretch.left() > 0;
        }
        if let Some(index) =
            (0..missing.len()).find(|&i| !missing[i] && !desk.parts[i].checked && !desk.parts[i].checking)
        {
            desk.parts[index].checking = true;
            return Job::Check(index);
        }
        match (0..self.stretches.len()).find(|&i| !desk.taken[i] && self.stretches[i].left() > 0) {
            Some(index) => {
                desk.taken[index] = true;
                Job::Fetch(index)
            }
            None => Job::Wait,
        }
    }

    fn work(&self, me: usize) {
        let mut file = match OpenOptions::new().read(true).write(true).open(self.dest) {
            Ok(file) => file,
            Err(error) => return self.fail(cannot_store(error)),
        };
        let mut troubles = 0;
        let mut grace = Grace { wait: WATCH, left: None };
        while !self.over() {
            match self.next() {
                Job::Done => return,
                Job::Wait => std::thread::sleep(Duration::from_millis(50)),
                Job::Check(index) => {
                    if let Err(error) = self.check(index, &mut file)
                        && !self.over()
                    {
                        return self.fail(error);
                    }
                }
                Job::Fetch(index) => {
                    let before = self.stretches[index].left();
                    let outcome = self.fetch(index, &mut file, me, &mut grace);
                    self.rates[me].store(0, Relaxed);
                    self.desk().taken[index] = false;
                    match outcome {
                        Ok(()) => troubles = 0,
                        Err(error) if error.is::<Hopeless>() => return self.fail(error),
                        Err(_) => {
                            troubles = if self.stretches[index].left() < before { 1 } else { troubles + 1 };
                            self.rest(troubles);
                        }
                    }
                }
            }
        }
    }

    fn rest(&self, troubles: u32) {
        let seconds = if cfg!(any(test, feature = "test-endpoints")) { 1 } else { 1 << troubles.min(5) };
        for _ in 0..seconds * 10 {
            if self.over() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Gets what is missing of one stretch. Ending early is fine: what came is
    /// kept, and the rest goes back on the pile.
    fn fetch(&self, index: usize, file: &mut File, me: usize, grace: &mut Grace) -> Result<()> {
        let stretch = &self.stretches[index];
        let part = &self.parts[stretch.part];
        let have = stretch.have.load(Relaxed);
        let from = stretch.in_part + have;
        let to = stretch.in_part + stretch.size - 1;

        let mut request = net::agent().get(&part.url).header("accept-encoding", "identity");
        if part.size > stretch.size || from > 0 {
            request = request.header("range", format!("bytes={from}-{to}"));
        }
        let request = request.config().timeout_per_read(Some(SILENCE)).build();
        let response = request.call().map_err(net::friendly)?;
        let mut skip = 0;
        match response.status().as_u16() {
            206 => {}
            // The whole part, from a server that cannot start in the middle.
            200 => skip = from,
            404 | 410 => return Err(Hopeless("the download is missing from the server".into()).into()),
            code => bail!("the server answered {code}"),
        }

        file.seek(SeekFrom::Start(stretch.at + have))?;
        let mut body = response.into_body().into_with_config().limit(u64::MAX).reader();
        let mut buffer = vec![0u8; 128 * 1024];
        let opened = Instant::now();
        let (mut since, mut got_since, mut best) = (opened, 0u64, 0u64);
        while stretch.left() > 0 {
            if self.over() {
                return Ok(());
            }
            let want = (skip + stretch.left()).min(buffer.len() as u64) as usize;
            let got = body.read(&mut buffer[..want]).context("the connection dropped")?;
            if got == 0 {
                bail!("the connection dropped");
            }
            self.hear();
            let past = skip.min(got as u64) as usize;
            skip -= past as u64;
            file.write_all(&buffer[past..got]).map_err(cannot_store)?;
            stretch.have.fetch_add((got - past) as u64, Relaxed);
            self.progress.add((got - past) as u64);

            got_since += got as u64;
            let elapsed = since.elapsed();
            if elapsed >= WATCH {
                let rate = (got_since as f64 / elapsed.as_secs_f64()) as u64;
                self.rates[me].store(rate, Relaxed);
                best = best.max(rate);
                if grace.left.take().is_some_and(|left| rate > left.saturating_mul(2)) {
                    grace.wait = WATCH;
                }
                let others = self.rates.iter().map(|r| r.load(Relaxed)).max().unwrap_or(0);
                if rate < best.max(others) / 5 && opened.elapsed() >= grace.wait && skip == 0 {
                    // It has fallen far behind. A new connection usually has not.
                    grace.wait = (grace.wait * 2).min(Duration::from_secs(300));
                    grace.left = Some(rate);
                    return Ok(());
                }
                since = Instant::now();
                got_since = 0;
            }
        }
        Ok(())
    }

    fn check(&self, index: usize, file: &mut File) -> Result<()> {
        let part = &self.parts[index];
        let start: u64 = self.parts[..index].iter().map(|p| p.size).sum();
        file.seek(SeekFrom::Start(start))?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; 1 << 20];
        let mut left = part.size;
        while left > 0 {
            if self.over() {
                return Ok(());
            }
            let want = left.min(buffer.len() as u64) as usize;
            file.read_exact(&mut buffer[..want]).context("the download could not be read back")?;
            hasher.update(&buffer[..want]);
            left -= want as u64;
            // Reading back is work too, not silence.
            self.hear();
        }
        let sound = hex(&hasher.finalize()) == part.sha256.to_ascii_lowercase();
        let mut desk = self.desk();
        let state = &mut desk.parts[index];
        state.checking = false;
        state.checked = sound;
        if !sound {
            state.damaged += 1;
            if state.damaged >= DAMAGED {
                drop(desk);
                self.throw_away(index);
                bail!("the download does not match its checksum, so it was thrown away");
            }
            drop(desk);
            self.throw_away(index);
        }
        Ok(())
    }

    fn throw_away(&self, index: usize) {
        for stretch in self.stretches.iter().filter(|s| s.part == index) {
            let had = stretch.have.swap(0, Relaxed);
            self.progress.done.fetch_sub(had, Relaxed);
        }
    }
}

/// Ties the notes to exactly this download.
fn mark(parts: &[Part]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.sha256.to_ascii_lowercase());
        hasher.update(part.size.to_le_bytes());
    }
    format!("{} {STRETCH}", hex(&hasher.finalize()))
}

/// `None` when there are no notes. Notes about something else count as nothing there.
fn read_notes(dest: &Path, parts: &[Part], count: usize) -> Option<Vec<u64>> {
    let text = std::fs::read_to_string(notes_for(dest)).ok()?;
    let mut lines = text.lines();
    let same = lines.next() == Some(&mark(parts));
    let have: Vec<u64> = lines.next().unwrap_or_default().split(' ').filter_map(|n| n.parse().ok()).collect();
    Some(if same && have.len() == count { have } else { vec![0; count] })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::testserver;
    use std::collections::HashMap;

    fn part(server: &str, path: &str, body: &[u8]) -> Part {
        Part { url: format!("{server}{path}"), size: body.len() as u64, sha256: hex(&Sha256::digest(body)) }
    }

    fn noise(length: u32, step: u32) -> Vec<u8> {
        (0..length).map(|i| (i.wrapping_mul(step) >> 3) as u8).collect()
    }

    #[test]
    fn joins_parts_and_resumes_after_a_dropped_connection() {
        let (a, b) = (noise(700_000, 7), noise(300_000, 13));
        let files = HashMap::from([("/a".to_owned(), a.clone()), ("/b".to_owned(), b.clone())]);
        let server = testserver::serve(files, Some(30_000));
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("game.zip");
        let parts = [part(&server.url, "/a", &a), part(&server.url, "/b", &b)];
        let progress = Progress::default();
        download(&parts, &dest, &progress).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), [a, b].concat());
        assert_eq!(progress.done.load(Relaxed), 1_000_000);
        // Nothing but the finished file is left.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        let hits = server.hits.lock().unwrap().clone();
        assert!(hits.iter().any(|h| h.starts_with("/a@") && !h.ends_with("@0")), "{hits:?}");
    }

    #[test]
    fn goes_on_from_a_file_that_an_older_version_began() {
        let a = noise(500_000, 11);
        let server = testserver::serve(HashMap::from([("/a".to_owned(), a.clone())]), None);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("game.zip");
        std::fs::write(&dest, &a[..300_000]).unwrap();
        download(&[part(&server.url, "/a", &a)], &dest, &Progress::default()).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), a);
        let hits = server.hits.lock().unwrap().clone();
        assert!(hits.contains(&"/a@300000".to_owned()), "{hits:?}");
        assert!(hits.iter().all(|h| h[3..].parse::<u64>().unwrap() >= 300_000), "{hits:?}");
    }

    #[test]
    fn a_gap_in_an_unfinished_file_is_filled() {
        let a = noise(300_000, 5);
        let server = testserver::serve(HashMap::from([("/a".to_owned(), a.clone())]), None);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("game.zip");
        let parts = [part(&server.url, "/a", &a)];
        let mut broken = a.clone();
        broken[STRETCH as usize..2 * STRETCH as usize].fill(0);
        std::fs::write(&dest, &broken).unwrap();
        let mut have = [STRETCH; 5];
        have[1] = 0;
        have[4] = 300_000 - 4 * STRETCH;
        let have: Vec<String> = have.iter().map(u64::to_string).collect();
        std::fs::write(notes_for(&dest), format!("{}\n{}\n", mark(&parts), have.join(" "))).unwrap();
        download(&parts, &dest, &Progress::default()).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), a);
        assert_eq!(*server.hits.lock().unwrap(), [format!("/a@{STRETCH}")]);
    }

    #[test]
    fn damage_in_what_was_there_is_repaired() {
        let a = noise(200_000, 3);
        let server = testserver::serve(HashMap::from([("/a".to_owned(), a.clone())]), None);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("game.zip");
        std::fs::write(&dest, vec![9u8; 200_000]).unwrap();
        let progress = Progress::default();
        download(&[part(&server.url, "/a", &a)], &dest, &progress).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), a);
        assert_eq!(progress.done.load(Relaxed), 200_000);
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
        let started = Instant::now();
        let parts = [part(&server.url, "/gone", b"x")];
        let error = download(&parts, &dir.path().join("g.zip"), &Progress::default()).unwrap_err();
        assert!(error.to_string().contains("missing"));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn altered_download_is_rejected() {
        let server = testserver::serve(HashMap::from([("/a".to_owned(), vec![2u8; 100_000])]), None);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("game.zip");
        let error = download(&[part(&server.url, "/a", &[1u8; 100_000])], &dest, &Progress::default()).unwrap_err();
        assert!(error.to_string().contains("checksum"), "{error}");
    }

    #[test]
    fn a_dead_connection_does_not_hold_up_the_rest() {
        use std::io::{BufRead, BufReader};
        let a = noise(600_000, 17);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let body = a.clone();
        std::thread::spawn(move || {
            for (n, stream) in listener.incoming().enumerate() {
                let mut stream = stream.unwrap();
                let body = body.clone();
                std::thread::spawn(move || {
                    let mut range = (0, body.len() - 1);
                    for line in BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok) {
                        if let Some(r) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                            let (from, to) = r.split_once('-').unwrap();
                            range = (from.parse().unwrap(), to.parse().unwrap());
                        }
                        if line.is_empty() {
                            break;
                        }
                    }
                    let slice = &body[range.0..=range.1];
                    write!(
                        stream,
                        "HTTP/1.1 206 Partial Content\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        slice.len()
                    )
                    .unwrap();
                    if n == 0 {
                        // Sends a little, then goes silent without hanging up.
                        stream.write_all(&slice[..1000]).unwrap();
                        std::thread::sleep(Duration::from_secs(30));
                    }
                    let _ = stream.write_all(slice);
                });
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("game.zip");
        let started = Instant::now();
        download(&[part(&url, "/a", &a)], &dest, &Progress::default()).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), a);
        assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    }

    #[test]
    fn stops_when_cancelled_and_keeps_what_came() {
        let a = noise(400_000, 19);
        let server = testserver::serve(HashMap::from([("/a".to_owned(), a.clone())]), None);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("game.zip");
        let progress = Progress::default();
        progress.cancel();
        let error = download(&[part(&server.url, "/a", &a)], &dest, &progress).unwrap_err();
        assert!(error.is::<net::Cancelled>());
        assert!(notes_for(&dest).is_file());
    }
}
