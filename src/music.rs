//! Plays a game's songs behind its page. Runs on its own thread, because the
//! sound system has to be opened and closed on one and the same thread.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};

pub const FORMATS: &[&str] = &["mp3", "m4a", "ogg", "wav", "flac"];
/// Every player downloads the songs, so they should stay reasonable.
pub const LARGEST: u64 = 50_000_000;
pub const MOST: usize = 10;

const TICK: Duration = Duration::from_millis(30);
/// A paused song keeps its place this long. Then the sound device is let go.
const PATIENCE: Duration = Duration::from_secs(60);

enum Command {
    Play { key: String, songs: Vec<PathBuf> },
    Pause,
    Volume(f32),
}

#[derive(Default)]
struct Shared {
    song: AtomicUsize,
    playing: AtomicBool,
    /// There is nothing to play it on.
    mute: AtomicBool,
}

pub struct Music {
    send: Sender<Command>,
    shared: Arc<Shared>,
    /// What was asked for last, so the same thing is not sent on every frame.
    asked: Option<(String, Vec<PathBuf>)>,
    volume: f32,
}

impl Music {
    pub fn start(volume: f32) -> Self {
        let (send, commands) = channel();
        let shared = Arc::new(Shared::default());
        let theirs = shared.clone();
        std::thread::spawn(move || Deck { shared: theirs, volume, ..Deck::new() }.run(&commands));
        Self { send, shared, asked: None, volume }
    }

    /// Fades over to these songs and repeats them. More songs may be added
    /// under the same key without starting over.
    pub fn play(&mut self, key: &str, songs: Vec<PathBuf>) {
        if self.asked.as_ref().is_some_and(|(k, s)| k == key && *s == songs) {
            return;
        }
        self.asked = Some((key.to_owned(), songs.clone()));
        let _ = self.send.send(Command::Play { key: key.to_owned(), songs });
    }

    pub fn pause(&mut self) {
        if self.asked.take().is_some() {
            let _ = self.send.send(Command::Pause);
        }
    }

    pub fn set_volume(&mut self, volume: f32) {
        if (self.volume - volume).abs() > 0.001 {
            self.volume = volume;
            let _ = self.send.send(Command::Volume(volume));
        }
    }

    /// This PC has no working sound device.
    pub fn mute(&self) -> bool {
        self.shared.mute.load(Relaxed)
    }

    /// Which song of the list is playing.
    pub fn now(&self) -> Option<usize> {
        self.shared.playing.load(Relaxed).then(|| self.shared.song.load(Relaxed))
    }
}

/// Makes sure Stratos can really play a file, and returns its length.
pub fn examine(path: &Path) -> Result<Option<Duration>> {
    let file = File::open(path).context("could not open it")?;
    if file.metadata()?.len() > LARGEST {
        bail!("it is over 50 MB. Export it as an MP3 to make it smaller");
    }
    let known =
        path.extension().and_then(|e| e.to_str()).is_some_and(|e| FORMATS.contains(&e.to_ascii_lowercase().as_str()));
    let Some(decoder) = known.then(|| Decoder::try_from(file).ok()).flatten() else {
        bail!("Stratos cannot play it. Use an MP3, M4A, OGG Vorbis, WAV or FLAC file");
    };
    let length = decoder.total_duration();
    if decoder.take(20_000).count() == 0 {
        bail!("there is no sound in it");
    }
    Ok(length)
}

/// "02_deep-signal.mp3" becomes "02 deep-signal".
pub fn title(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().replace('_', " ");
    let clean = stem.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() { "Untitled".into() } else { clean.chars().take(80).collect() }
}

struct Output {
    // Dropped after the player that feeds it.
    player: Player,
    broken: Arc<AtomicBool>,
    _device: MixerDeviceSink,
}

fn open_output() -> Result<Output> {
    let broken = Arc::new(AtomicBool::new(false));
    let flag = broken.clone();
    let mut device = DeviceSinkBuilder::from_default_device()?
        .with_error_callback(move |error| {
            use rodio::cpal::ErrorKind::{DeviceNotAvailable, StreamInvalidated};
            if matches!(error.kind(), DeviceNotAvailable | StreamInvalidated) {
                flag.store(true, Relaxed);
            }
        })
        .open_sink_or_fallback()?;
    device.log_on_drop(false);
    Ok(Output { player: Player::connect_new(device.mixer()), broken, _device: device })
}

struct Deck {
    shared: Arc<Shared>,
    volume: f32,
    /// What should be heard. `None` means silence.
    wanted: Option<(String, Vec<PathBuf>)>,
    /// What is loaded, which lags behind while the old song fades out.
    loaded: Option<(String, Vec<PathBuf>)>,
    index: usize,
    failures: usize,
    gain: f32,
    output: Option<Output>,
    retry: Option<Instant>,
    quiet_since: Option<Instant>,
}

impl Deck {
    fn new() -> Self {
        Self {
            shared: Arc::default(),
            volume: 0.5,
            wanted: None,
            loaded: None,
            index: 0,
            failures: 0,
            gain: 0.0,
            output: None,
            retry: None,
            quiet_since: None,
        }
    }

    fn run(mut self, commands: &Receiver<Command>) {
        loop {
            let resting = self.output.is_none() && self.wanted.is_none();
            let next = if resting {
                commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                commands.recv_timeout(TICK)
            };
            match next {
                Ok(Command::Play { key, songs }) => {
                    if let Some((loaded, list)) = &mut self.loaded
                        && *loaded == key
                    {
                        // Same place, perhaps with more songs. Keep playing.
                        list.clone_from(&songs);
                    }
                    self.wanted = (!songs.is_empty()).then_some((key, songs));
                }
                Ok(Command::Pause) => self.wanted = None,
                Ok(Command::Volume(volume)) => self.volume = volume,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.tick();
        }
    }

    fn tick(&mut self) {
        let step = TICK.as_secs_f32();
        let same = match (&self.wanted, &self.loaded) {
            (Some((a, _)), Some((b, _))) => a == b,
            _ => false,
        };
        self.gain = if same { (self.gain + step / 1.4).min(1.0) } else { (self.gain - step / 0.45).max(0.0) };

        if !same && self.gain == 0.0 {
            match self.wanted.clone() {
                Some(wanted) => {
                    self.loaded = Some(wanted);
                    (self.index, self.failures) = (0, 0);
                    if let Some(output) = &self.output {
                        output.player.stop();
                    }
                }
                None => return self.rest(),
            }
        }
        self.quiet_since = None;

        if self.output.as_ref().is_some_and(|o| o.broken.load(Relaxed)) {
            // Headphones were unplugged, or the default device changed.
            self.output = None;
        }
        if self.output.is_none() {
            if self.retry.is_some_and(|at| at.elapsed() < Duration::from_secs(5)) {
                return;
            }
            self.output = open_output().ok();
            self.retry = self.output.is_none().then(Instant::now);
            self.shared.mute.store(self.output.is_none(), Relaxed);
        }
        let (Some(output), Some((_, songs))) = (&self.output, &self.loaded) else {
            self.shared.playing.store(false, Relaxed);
            return;
        };
        if output.player.is_paused() {
            output.player.play();
        }
        if output.player.empty() && !songs.is_empty() && self.failures < songs.len() {
            let at = self.index % songs.len();
            match File::open(&songs[at]).ok().and_then(|f| Decoder::try_from(f).ok()) {
                Some(song) => {
                    output.player.append(song);
                    self.shared.song.store(at, Relaxed);
                    self.failures = 0;
                }
                None => self.failures += 1,
            }
            self.index = at + 1;
        }
        // Loudness is heard on a curve, so a straight fade would sound abrupt.
        output.player.set_volume((self.gain * self.volume).powi(2));
        self.shared.playing.store(same && !output.player.empty(), Relaxed);
    }

    fn rest(&mut self) {
        self.shared.playing.store(false, Relaxed);
        if let Some(output) = &self.output {
            output.player.pause();
            if self.quiet_since.get_or_insert_with(Instant::now).elapsed() > PATIENCE {
                self.output = None;
                self.loaded = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One second of a quiet tone.
    pub fn wav() -> Vec<u8> {
        let samples: Vec<u8> =
            (0..22_050i32).flat_map(|i| (((f64::from(i) * 0.12).sin() * 6000.0) as i16).to_le_bytes()).collect();
        let mut out = b"RIFF".to_vec();
        out.extend((36 + samples.len() as u32).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend([1, 0, 1, 0]);
        out.extend(22_050u32.to_le_bytes());
        out.extend(44_100u32.to_le_bytes());
        out.extend([2, 0, 16, 0]);
        out.extend(b"data");
        out.extend((samples.len() as u32).to_le_bytes());
        out.extend(samples);
        out
    }

    #[test]
    fn real_sound_passes_and_anything_else_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("song.wav");
        std::fs::write(&good, wav()).unwrap();
        assert_eq!(examine(&good).unwrap().map(|d| d.as_secs()), Some(1));

        let fake = dir.path().join("fake.mp3");
        std::fs::write(&fake, "this is not music").unwrap();
        assert!(examine(&fake).is_err());

        let odd = dir.path().join("song.exe");
        std::fs::write(&odd, wav()).unwrap();
        assert!(examine(&odd).is_err());
    }

    #[test]
    fn titles() {
        assert_eq!(title(Path::new("/x/02_deep__signal.mp3")), "02 deep signal");
        assert_eq!(title(Path::new("___.mp3")), "Untitled");
    }
}
