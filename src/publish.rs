//! Turning a Godot project, or any finished Windows build, into a game that
//! everyone's launcher can install.
//!
//! The order matters: files are uploaded to a draft release first, the release
//! is made public only when every file has arrived, and the game list changes
//! last. Players therefore never see a half-published version.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use ureq::SendBody;
use zip::write::SimpleFileOptions;

use crate::catalog::{self, CATALOG_PATH, Catalog, Game, Part, Song, valid_id, valid_version};
use crate::config::Paths;
use crate::icon;
use crate::music;
use crate::net::{self, BRANCH, Phase, Progress, REPO, agent, endpoints, friendly};

/// GitHub accepts files up to 2 GiB, so bigger archives are cut below that.
const PART_SIZE: u64 = 1_900_000_000;
const PRESET_PLATFORM: &str = "Windows Desktop";

/// What the publish form holds.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Draft {
    pub source: PathBuf,
    pub id: String,
    pub name: String,
    pub version: String,
    pub tagline: String,
    pub description: String,
    pub notes: String,
    pub cover: Option<PathBuf>,
    /// Replaces the icon of the game's program.
    pub icon: Option<PathBuf>,
    /// `None` leaves the songs that are already published alone.
    pub songs: Option<Vec<PathBuf>>,
    /// Which program starts the game. Empty means "work it out".
    pub exe: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Godot(GodotProject),
    Build { engine: &'static str, programs: Vec<String> },
}

impl Source {
    pub fn engine(&self) -> &str {
        match self {
            Source::Godot(_) => "Godot",
            Source::Build { engine, .. } => engine,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GodotProject {
    pub name: String,
    pub version: String,
    pub description: String,
    /// "4.5"
    pub engine_version: Option<String>,
    pub preset: Option<String>,
    pub has_presets_file: bool,
}

// ---------------------------------------------------------------- reading a folder

pub fn inspect(folder: &Path) -> Result<Source> {
    if !folder.is_dir() {
        bail!("that folder does not exist");
    }
    if folder.join("project.godot").is_file() {
        return Ok(Source::Godot(read_godot_project(folder)?));
    }
    if folder.join("Assets").is_dir() && folder.join("ProjectSettings").is_dir() {
        bail!("this is a Unity project. Build it for Windows in Unity first, then choose the build folder");
    }
    let has_uproject = fs::read_dir(folder)?
        .flatten()
        .any(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("uproject")));
    if has_uproject {
        bail!("this is an Unreal project. Package it for Windows in Unreal first, then choose the packaged folder");
    }
    let programs = find_programs(folder);
    if programs.is_empty() {
        bail!("there is no Godot project or Windows program (.exe) in this folder");
    }
    let engine = if folder.join("UnityPlayer.dll").is_file() {
        "Unity"
    } else if folder.join("Engine").is_dir() {
        "Unreal"
    } else if fs::read_dir(folder)?.flatten().any(|e| e.path().extension().is_some_and(|x| x == "pck")) {
        "Godot"
    } else {
        ""
    };
    Ok(Source::Build { engine, programs })
}

/// Programs at the top of a build folder that could be the game itself.
fn find_programs(folder: &Path) -> Vec<String> {
    let mut found: Vec<(u64, String)> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let lower = name.to_ascii_lowercase();
            let helper = ["unitycrashhandler", "crashreportclient", "ue4prereq", "ueprereq", "vc_redist", "unins"]
                .iter()
                .any(|h| lower.starts_with(h));
            (lower.ends_with(".exe") && !lower.ends_with(".console.exe") && !helper)
                .then(|| (entry.metadata().map_or(0, |m| m.len()), name))
        })
        .collect();
    found.sort_by(|a, b| b.cmp(a));
    found.into_iter().map(|(_, name)| name).collect()
}

/// Reads one `key="value"` setting out of a section of a Godot config file.
fn cfg_value(text: &str, section: &str, key: &str) -> Option<String> {
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            inside = line == format!("[{section}]");
        } else if inside
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == key
        {
            let v = v.trim();
            let v = v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v);
            return Some(v.replace("\\\"", "\""));
        }
    }
    None
}

pub fn read_godot_project(folder: &Path) -> Result<GodotProject> {
    let text = fs::read_to_string(folder.join("project.godot")).context("could not read project.godot")?;
    if !text.lines().any(|l| l.trim() == "config_version=5") {
        bail!(
            "only Godot 4 projects can be exported from here. For older versions, export the game yourself and choose that folder"
        );
    }
    let get = |key| cfg_value(&text, "application", key).unwrap_or_default();
    // config/features=PackedStringArray("4.5", "Forward Plus")
    let engine_version = get("config/features")
        .split('"')
        .find(|s| s.split_once('.').is_some_and(|(a, b)| a.parse::<u8>().is_ok() && b.parse::<u8>().is_ok()))
        .map(str::to_owned);
    let presets = fs::read_to_string(folder.join("export_presets.cfg"));
    Ok(GodotProject {
        name: get("config/name"),
        version: get("config/version"),
        description: get("config/description").replace("\\n", "\n"),
        engine_version,
        preset: presets.as_deref().ok().and_then(windows_preset),
        has_presets_file: presets.is_ok(),
    })
}

fn windows_preset(text: &str) -> Option<String> {
    (0..64).find_map(|i| {
        let section = format!("preset.{i}");
        (cfg_value(text, &section, "platform")? == PRESET_PLATFORM).then(|| cfg_value(text, &section, "name")).flatten()
    })
}

// ---------------------------------------------------------------- finding Godot

/// Looks in the places people usually keep Godot. Newest version first.
pub fn find_godot() -> Vec<PathBuf> {
    let mut places: Vec<(PathBuf, usize)> =
        std::env::var_os("PATH").map(|path| std::env::split_paths(&path).map(|p| (p, 0)).collect()).unwrap_or_default();
    for dir in [dirs::download_dir(), dirs::desktop_dir(), dirs::document_dir()].into_iter().flatten() {
        places.push((dir, 2));
    }
    if let Some(home) = dirs::home_dir() {
        places.push((home.join("scoop").join("apps").join("godot"), 2));
        places.push((home.join("Godot"), 2));
    }
    if let Some(local) = dirs::data_local_dir() {
        places.push((local.join("Programs"), 2));
        places.push((local.join("Microsoft\\WinGet\\Packages"), 2));
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(dir) = std::env::var_os(var).map(PathBuf::from) {
            places.push((dir.join("Godot"), 2));
            places.push((dir.join("Steam\\steamapps\\common\\Godot Engine"), 1));
        }
    }
    let mut found = Vec::new();
    for (dir, depth) in places {
        scan_for_godot(&dir, depth, &mut found);
    }
    found.sort_by_key(|p: &PathBuf| std::cmp::Reverse(p.file_name().map(|n| n.to_ascii_lowercase())));
    found.dedup();
    found
}

fn scan_for_godot(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten().take(4000) {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            if depth > 0 && !name.starts_with('.') && name != "node_modules" {
                scan_for_godot(&path, depth - 1, found);
            }
        } else if name.starts_with("godot")
            && !name.contains("console")
            && !name.contains("setup")
            && (name.ends_with(".exe") || (cfg!(not(windows)) && !name.contains(".zip") && !name.contains(".pck")))
            && entry.metadata().is_ok_and(|m| m.len() > 20_000_000)
        {
            found.push(path);
        }
    }
}

fn quiet(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // no console window
    }
    command
}

/// "4.5" from "4.5.1.stable.official.876b29033"
fn minor(version: &str) -> Option<(u32, u32)> {
    let mut numbers = version.trim().split('.').map(str::parse::<u32>);
    Some((numbers.next()?.ok()?, numbers.next()?.ok()?))
}

fn strip_ansi(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else if !c.is_control() {
            out.push(c);
        }
    }
    out
}

// ---------------------------------------------------------------- exporting

const DEFAULT_PRESET: &str = r#"[preset.0]

name="Windows Desktop"
platform="Windows Desktop"
runnable=true
export_filter="all_resources"
include_filter=""
exclude_filter=""
export_path=""

[preset.0.options]

binary_format/embed_pck=false
"#;

pub type Log<'a> = &'a dyn Fn(String);

fn export_godot(
    godot: &Path,
    project_dir: &Path,
    project: &GodotProject,
    exe: &Path,
    progress: &Progress,
    log: Log,
) -> Result<()> {
    let version = quiet(godot).arg("--version").output().context("could not start Godot")?;
    let version = String::from_utf8_lossy(&version.stdout).trim().to_owned();
    // Opening a project with a different Godot rewrites the project, so stop first.
    if let Some(wanted) = &project.engine_version
        && minor(wanted) != minor(&version)
    {
        bail!(
            "this project is made with Godot {wanted}, but the chosen editor is {version}. Choose the matching editor in Settings"
        );
    }

    let preset = match (&project.preset, project.has_presets_file) {
        (Some(preset), _) => preset.clone(),
        (None, true) => bail!(
            "this project has export presets, but none for Windows. In Godot, open Project > Export and add Windows Desktop"
        ),
        (None, false) => {
            fs::write(project_dir.join("export_presets.cfg"), DEFAULT_PRESET)?;
            log("added a Windows Desktop export preset to the project".into());
            PRESET_PLATFORM.to_owned()
        }
    };

    progress.begin(Phase::Exporting, 100);
    log(format!("exporting with Godot {version}"));
    let mut child = quiet(godot)
        .arg("--headless")
        .arg("--path")
        .arg(project_dir)
        .arg("--export-release")
        .arg(&preset)
        .arg(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("could not start Godot")?;

    let (send, lines) = std::sync::mpsc::channel::<(bool, String)>();
    let out = child.stdout.take().context("no output")?;
    let err = child.stderr.take().context("no output")?;
    let send_err = send.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
            let _ = send.send((false, String::from_utf8_lossy(&line).into_owned()));
        }
    });
    std::thread::spawn(move || {
        for line in BufReader::new(err).split(b'\n').map_while(Result::ok) {
            let _ = send_err.send((true, String::from_utf8_lossy(&line).into_owned()));
        }
    });

    let mut errors: Vec<String> = Vec::new();
    loop {
        if progress.cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(net::Cancelled.into());
        }
        match lines.recv_timeout(std::time::Duration::from_millis(200)) {
            Ok((is_err, line)) => {
                let line = strip_ansi(&line);
                let line = line.trim();
                if let Some(percent) = line.strip_prefix('[').and_then(|l| l.split_once('%')) {
                    progress.set(percent.0.trim().parse().unwrap_or(0));
                } else if is_err && !line.is_empty() && !line.starts_with("at:") {
                    errors.push(line.trim_start_matches("ERROR: ").to_owned());
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let status = child.wait()?;
    if errors.iter().any(|e| e.contains("No export template found")) {
        bail!(
            "Godot is missing its export templates. In Godot, open Editor > Manage Export Templates and install them"
        );
    }
    if !status.success() || !exe.is_file() {
        for line in errors.iter().take(12) {
            log(format!("godot: {line}"));
        }
        bail!("Godot could not export the game. Its messages are in the log");
    }
    if !errors.is_empty() {
        log(format!("Godot reported {} warning lines, the first: {}", errors.len(), errors[0]));
    }
    Ok(())
}

// ---------------------------------------------------------------- packing

/// Files engines write next to a build that players should not receive.
fn is_leftover(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".pdb")
        || lower.ends_with(".console.exe")
        || lower.ends_with("_donotship")
        || lower.ends_with("_butdontshipitwithyourgame")
        || lower.starts_with("manifest_debugfiles")
        || lower == ".stratos"
        || lower == ".git"
        || lower == ".ds_store"
        || lower == "thumbs.db"
}

fn collect(root: &Path, dir: &Path, files: &mut Vec<(PathBuf, String, u64)>) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<std::io::Result<_>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().into_string().map_err(|n| anyhow!("{} has an unusable name", n.display()))?;
        if is_leftover(&name) {
            continue;
        }
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect(root, &path, files)?;
        } else if kind.is_file() {
            let relative = path.strip_prefix(root)?.to_string_lossy().replace('\\', "/");
            files.push((path, relative, entry.metadata()?.len()));
        }
    }
    Ok(())
}

/// A file that goes into the archive in place of the one in the folder.
struct Swap {
    name: String,
    file: PathBuf,
}

/// Makes copies of the game's programs with a new icon. The build folder
/// itself is never changed.
fn swap_icons(folder: &Path, exe: &str, picture: &image::RgbaImage, work: &Path, log: Log) -> Result<Vec<Swap>> {
    let mut files = Vec::new();
    collect(folder, folder, &mut files)?;
    let mut swaps = Vec::new();
    for (path, name, _) in files {
        // An Unreal game starts a second program, and that one owns the window.
        if name != exe && !name.to_ascii_lowercase().ends_with("-win64-shipping.exe") {
            continue;
        }
        let file = work.join(format!("icon-{}.exe", swaps.len()));
        let signed =
            icon::apply(&path, picture, &file).with_context(|| format!("could not change the icon of {name}"))?;
        if signed {
            log(format!("{name} was signed. The signature is left out, because it does not cover the new icon"));
        }
        swaps.push(Swap { name, file });
    }
    Ok(swaps)
}

/// Returns the unpacked size.
fn pack(folder: &Path, archive: &Path, swaps: &[Swap], progress: &Progress) -> Result<u64> {
    let mut files = Vec::new();
    collect(folder, folder, &mut files)?;
    for (path, name, size) in &mut files {
        if let Some(swap) = swaps.iter().find(|s| s.name == *name) {
            path.clone_from(&swap.file);
            *size = fs::metadata(path)?.len();
        }
    }
    let total = files.iter().map(|f| f.2).sum();
    progress.begin(Phase::Packing, total);
    let mut zip = zip::ZipWriter::new(File::create(archive)?);
    let mut buffer = vec![0u8; 256 * 1024];
    for (path, name, size) in files {
        let options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .large_file(size > 0xFFFF_0000);
        zip.start_file(name, options)?;
        let mut file = File::open(&path).with_context(|| format!("could not read {}", path.display()))?;
        loop {
            progress.check()?;
            let got = file.read(&mut buffer)?;
            if got == 0 {
                break;
            }
            zip.write_all(&buffer[..got])?;
            progress.add(got as u64);
        }
    }
    zip.finish()?.sync_all()?;
    Ok(total)
}

#[derive(Debug, PartialEq)]
struct Slice {
    start: u64,
    size: u64,
    sha256: String,
}

fn slices(archive: &Path, limit: u64) -> Result<Vec<Slice>> {
    let mut file = File::open(archive)?;
    let total = file.metadata()?.len();
    let mut out = Vec::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut start = 0;
    while start < total {
        let size = limit.min(total - start);
        let mut hasher = Sha256::new();
        let mut left = size;
        while left > 0 {
            let want = left.min(buffer.len() as u64) as usize;
            file.read_exact(&mut buffer[..want])?;
            hasher.update(&buffer[..want]);
            left -= want as u64;
        }
        out.push(Slice { start, size, sha256: net::hex(&hasher.finalize()) });
        start += size;
    }
    Ok(out)
}

/// Shrinks the cover to what the launcher shows.
fn prepare_cover(from: &Path, to: &Path) -> Result<()> {
    let image = image::ImageReader::open(from)
        .context("could not open the cover image")?
        .with_guessed_format()?
        .decode()
        .context("the cover must be a PNG, JPG or WebP image")?;
    let image = if image.width() > 1600 || image.height() > 1600 {
        image.resize(1600, 1600, image::imageops::FilterType::Lanczos3)
    } else {
        image
    };
    let mut out = File::create(to)?;
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88).encode_image(&image.to_rgb8())?;
    Ok(())
}

// ---------------------------------------------------------------- GitHub

/// A cover or song on its way to a release.
struct Media {
    file: PathBuf,
    /// Holds a piece of the checksum, so a changed file gets a new address.
    name: String,
    size: u64,
    sha256: String,
    /// Empty for the cover.
    title: String,
}

impl Media {
    fn new(file: PathBuf, kind: &str, title: String) -> Result<Self> {
        let extension = file.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        let whole = slices(&file, u64::MAX)?.pop().with_context(|| format!("{} is empty", file.display()))?;
        let name = format!("{kind}-{}.{extension}", &whole.sha256[..12]);
        Ok(Self { file, name, size: whole.size, sha256: whole.sha256, title })
    }
}

/// Checks the cover and songs before anything is sent.
fn gather_media(draft: &Draft, work: &Path) -> Result<Vec<Media>> {
    let mut media = Vec::new();
    if let Some(from) = &draft.cover {
        let to = work.join("cover.jpg");
        prepare_cover(from, &to)?;
        media.push(Media::new(to, "cover", String::new())?);
    }
    for path in draft.songs.iter().flatten().take(music::MOST) {
        let title = music::title(path);
        if !path.is_file() {
            bail!("the song \"{title}\" is no longer in its folder. Take it off the list or choose it again");
        }
        music::examine(path).with_context(|| format!("the song \"{title}\" cannot be used"))?;
        let song = Media::new(path.clone(), "song", title)?;
        if !media.iter().any(|m: &Media| m.name == song.name) {
            media.push(song);
        }
    }
    Ok(media)
}

/// The cover's address and the songs. `None` leaves what is published alone.
type Page = (Option<String>, Option<Vec<Song>>);

/// Uploads what the release does not have yet.
fn send_media(
    github: &GitHub,
    release: u64,
    tag: &str,
    media: &[Media],
    draft: &Draft,
    progress: &Progress,
) -> Result<Page> {
    let (_, there) = github.get(&format!("/releases/{release}/assets?per_page=100"))?;
    let mut cover = None;
    let mut songs = Vec::new();
    for item in media {
        let found = there.as_array().into_iter().flatten().find(|a| a["name"] == item.name.as_str());
        let done = found.is_some_and(|a| a["size"].as_u64() == Some(item.size) && a["state"] == "uploaded");
        if done {
            progress.add(item.size);
        } else {
            if found.is_some() {
                github.drop_partial(release, &item.name)?;
            }
            let whole = Slice { start: 0, size: item.size, sha256: String::new() };
            github.upload(release, &item.name, &item.file, &whole, progress)?;
        }
        let url = asset_url(tag, &item.name);
        if item.title.is_empty() {
            cover = Some(url);
        } else {
            let file = Part { url, size: item.size, sha256: item.sha256.clone() };
            songs.push(Song { title: item.title.clone(), file });
        }
    }
    Ok((cover, draft.songs.is_some().then_some(songs)))
}

fn asset_url(tag: &str, name: &str) -> String {
    format!("{}/{REPO}/releases/download/{tag}/{name}", endpoints().web)
}

struct GitHub<'a> {
    token: &'a str,
}

impl GitHub<'_> {
    fn url(&self, path: &str) -> String {
        format!("{}/repos/{REPO}{path}", endpoints().api)
    }

    fn read(mut response: ureq::http::Response<ureq::Body>) -> Result<(u16, Value)> {
        let status = response.status().as_u16();
        let text = response.body_mut().with_config().limit(32 << 20).read_to_string().unwrap_or_default();
        Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
    }

    fn get(&self, path: &str) -> Result<(u16, Value)> {
        Self::read(
            agent()
                .get(self.url(path))
                .header("authorization", format!("Bearer {}", self.token))
                .header("accept", "application/vnd.github+json")
                .call()
                .map_err(friendly)?,
        )
    }

    fn send(&self, method: &str, path: &str, body: &Value) -> Result<(u16, Value)> {
        let request = match method {
            "PATCH" => agent().patch(self.url(path)),
            "PUT" => agent().put(self.url(path)),
            _ => agent().post(self.url(path)),
        };
        Self::read(
            request
                .header("authorization", format!("Bearer {}", self.token))
                .header("accept", "application/vnd.github+json")
                .send_json(body)
                .map_err(friendly)?,
        )
    }

    fn delete(&self, path: &str) -> Result<u16> {
        let response = agent()
            .delete(self.url(path))
            .header("authorization", format!("Bearer {}", self.token))
            .call()
            .map_err(friendly)?;
        Ok(response.status().as_u16())
    }

    fn upload(&self, release: u64, name: &str, file: &Path, slice: &Slice, progress: &Progress) -> Result<()> {
        struct Counted<'a> {
            inner: std::io::Take<File>,
            progress: &'a Progress,
        }
        impl Read for Counted<'_> {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                if self.progress.cancelled() {
                    return Err(std::io::Error::other("cancelled"));
                }
                let got = self.inner.read(buffer)?;
                self.progress.add(got as u64);
                Ok(got)
            }
        }
        let before = progress.done.load(std::sync::atomic::Ordering::Relaxed);
        let mut last = anyhow!("upload failed");
        for attempt in 0..3 {
            progress.check()?;
            progress.set(before);
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_secs(2 * attempt));
                self.drop_partial(release, name)?;
            }
            let mut handle = File::open(file)?;
            handle.seek(SeekFrom::Start(slice.start))?;
            let mut body = Counted { inner: handle.take(slice.size), progress };
            let sent = agent()
                .post(format!("{}/repos/{REPO}/releases/{release}/assets?name={name}", endpoints().uploads))
                .header("authorization", format!("Bearer {}", self.token))
                .header("content-type", "application/octet-stream")
                .header("content-length", slice.size.to_string())
                .send(SendBody::from_reader(&mut body))
                .map_err(friendly)
                .and_then(Self::read);
            progress.check()?;
            match sent {
                Ok((201, _)) => return Ok(()),
                Ok((status, answer)) => last = refusal(status, &answer, "upload a file"),
                Err(error) => last = error,
            }
        }
        Err(last).with_context(|| format!("could not upload {name}"))
    }

    /// A cut-off upload can leave an unfinished file with the same name.
    fn drop_partial(&self, release: u64, name: &str) -> Result<()> {
        let (_, assets) = self.get(&format!("/releases/{release}/assets?per_page=100"))?;
        for asset in assets.as_array().into_iter().flatten() {
            if asset["name"] == name
                && let Some(id) = asset["id"].as_u64()
            {
                self.delete(&format!("/releases/assets/{id}"))?;
            }
        }
        Ok(())
    }

    fn catalog(&self) -> Result<(Catalog, Option<String>)> {
        let (status, file) = self.get(&format!("/contents/{CATALOG_PATH}?ref={BRANCH}"))?;
        match status {
            200 => {
                let encoded: String = file["content"].as_str().unwrap_or_default().split_whitespace().collect();
                let bytes = base64::engine::general_purpose::STANDARD.decode(encoded)?;
                // Strict on purpose: never write back a list that lost entries.
                let catalog = serde_json::from_slice(&bytes).context("the game list on GitHub could not be read")?;
                Ok((catalog, file["sha"].as_str().map(str::to_owned)))
            }
            404 => Ok((Catalog::default(), None)),
            code => Err(refusal(code, &file, "read the game list")),
        }
    }

    /// Reads the list, changes it, and writes it back. If someone else changed
    /// it in between, GitHub refuses the write and the change is made again.
    fn edit_catalog(&self, message: &str, change: &dyn Fn(&mut Catalog)) -> Result<u64> {
        for _ in 0..4 {
            let (mut catalog, sha) = self.catalog()?;
            change(&mut catalog);
            catalog.updated = crate::config::now().max(catalog.updated + 1);
            let mut text = serde_json::to_string_pretty(&catalog)?;
            text.push('\n');
            let mut body = json!({
                "message": message,
                "branch": BRANCH,
                "content": base64::engine::general_purpose::STANDARD.encode(text),
            });
            if let Some(sha) = sha {
                body["sha"] = json!(sha);
            }
            match self.send("PUT", &format!("/contents/{CATALOG_PATH}"), &body)? {
                (200 | 201, _) => return Ok(catalog.updated),
                (409 | 422, _) => std::thread::sleep(std::time::Duration::from_secs(1)),
                (code, answer) => return Err(refusal(code, &answer, "change the game list")),
            }
        }
        bail!("the game list kept changing. Try again in a minute")
    }
}

fn refusal(status: u16, answer: &Value, what: &str) -> anyhow::Error {
    match status {
        401 => anyhow!("GitHub did not accept the token. It may have expired. Add a new one in Settings"),
        403 | 404 => {
            anyhow!("the GitHub token is not allowed to {what}. It needs \"Contents: Read and write\" on {REPO}")
        }
        _ => {
            let message = answer["message"].as_str().unwrap_or("no reason given");
            anyhow!("GitHub would not {what}: {message} ({status})")
        }
    }
}

/// Checks a token and returns the account name.
pub fn check_token(token: &str) -> Result<String> {
    let github = GitHub { token };
    let (status, repo) = github.get("")?;
    if status != 200 {
        return Err(refusal(status, &repo, "open the repository"));
    }
    if repo["permissions"]["push"] != true {
        return Err(refusal(403, &Value::Null, "publish"));
    }
    let response = agent()
        .get(format!("{}/user", endpoints().api))
        .header("authorization", format!("Bearer {token}"))
        .call()
        .map_err(friendly)?;
    let (_, user) = GitHub::read(response)?;
    Ok(user["login"].as_str().unwrap_or("GitHub").to_owned())
}

// ---------------------------------------------------------------- the whole job

pub fn check_draft(draft: &Draft) -> Result<()> {
    if draft.name.trim().is_empty() {
        bail!("give the game a name");
    }
    if !valid_id(&draft.id) {
        bail!("the id can only use lowercase letters, digits and dashes");
    }
    if !valid_version(&draft.version) {
        bail!("the version should look like 1.0 or 0.3.1");
    }
    Ok(())
}

pub fn publish(
    draft: &Draft,
    token: &str,
    godot: Option<&Path>,
    paths: &Paths,
    progress: &Progress,
    log: Log,
) -> Result<(Game, u64)> {
    check_draft(draft)?;
    let source = inspect(&draft.source)?;
    let github = GitHub { token };
    let tag = format!("{}-v{}", draft.id, draft.version);

    // Everything that could stop the job is checked before the slow part.
    check_token(token)?;
    let (status, _) = github.get(&format!("/releases/tags/{tag}"))?;
    if status == 200 {
        bail!("{} {} is already published. Raise the version number", draft.name, draft.version);
    }

    let work = paths.work().join(&draft.id);
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work)?;
    let result = build_and_send(draft, &source, &github, &tag, godot, &work, progress, log);
    let _ = fs::remove_dir_all(&work);
    result
}

#[allow(clippy::too_many_arguments)]
fn build_and_send(
    draft: &Draft,
    source: &Source,
    github: &GitHub,
    tag: &str,
    godot: Option<&Path>,
    work: &Path,
    progress: &Progress,
    log: Log,
) -> Result<(Game, u64)> {
    // Looked at first, so a bad song or picture does not turn up after a long export.
    let media = gather_media(draft, work)?;
    let picture = draft.icon.as_deref().map(icon::open).transpose()?;
    let (folder, exe) = match source {
        Source::Godot(project) => {
            let godot = godot.context("Godot was not found. Choose the Godot editor in Settings")?;
            let folder = work.join("build");
            fs::create_dir_all(&folder)?;
            let exe = format!("{}.exe", draft.id);
            export_godot(godot, &draft.source, project, &folder.join(&exe), progress, log)?;
            (folder, exe)
        }
        Source::Build { programs, .. } => {
            let exe = if draft.exe.is_empty() { &programs[0] } else { &draft.exe };
            if !programs.contains(exe) {
                bail!("{exe} is not in the build folder any more");
            }
            (draft.source.clone(), exe.clone())
        }
    };

    let swaps = match &picture {
        Some(picture) => {
            log("changing the icon".into());
            swap_icons(&folder, &exe, picture, work, log)?
        }
        None => Vec::new(),
    };

    log("packing files".into());
    let archive = work.join("game.zip");
    let installed_size = pack(&folder, &archive, &swaps, progress)?;
    let pieces = slices(&archive, PART_SIZE)?;

    progress.begin(
        Phase::Uploading,
        pieces.iter().map(|p| p.size).sum::<u64>() + media.iter().map(|m| m.size).sum::<u64>(),
    );
    log(format!("uploading {}", crate::ui::size(progress.total.load(std::sync::atomic::Ordering::Relaxed))));
    let (status, release) = github.send(
        "POST",
        "/releases",
        &json!({
            "tag_name": tag,
            "target_commitish": BRANCH,
            "name": format!("{} {}", draft.name, draft.version),
            "body": draft.notes,
            "draft": true,
            // The launcher finds its own updates through "latest", so games never take that spot.
            "make_latest": "false",
        }),
    )?;
    if status != 201 {
        return Err(refusal(status, &release, "create a release"));
    }
    let release = release["id"].as_u64().context("GitHub did not return a release")?;

    let sent = (|| -> Result<(Vec<Part>, Page)> {
        let mut parts = Vec::new();
        for (index, piece) in pieces.iter().enumerate() {
            let name = if pieces.len() == 1 {
                format!("{}-{}.zip", draft.id, draft.version)
            } else {
                format!("{}-{}.zip.{:03}", draft.id, draft.version, index + 1)
            };
            github.upload(release, &name, &archive, piece, progress)?;
            parts.push(Part { url: asset_url(tag, &name), size: piece.size, sha256: piece.sha256.clone() });
        }
        let page = send_media(github, release, tag, &media, draft, progress)?;
        progress.check()?;
        let (status, answer) = github.send(
            "PATCH",
            &format!("/releases/{release}"),
            &json!({ "draft": false, "make_latest": "false" }),
        )?;
        if status != 200 {
            return Err(refusal(status, &answer, "make the release public"));
        }
        Ok((parts, page))
    })();
    let (parts, (cover, songs)) = match sent {
        Ok(sent) => sent,
        Err(error) => {
            // Leaves nothing behind, so the same version can be tried again.
            let _ = github.delete(&format!("/releases/{release}"));
            return Err(error);
        }
    };

    let game = Game {
        id: draft.id.clone(),
        name: draft.name.trim().to_owned(),
        version: draft.version.clone(),
        tagline: draft.tagline.trim().to_owned(),
        description: draft.description.trim().to_owned(),
        engine: source.engine().to_owned(),
        released: today(),
        notes: draft.notes.trim().to_owned(),
        cover,
        songs: songs.clone().unwrap_or_default(),
        exe,
        installed_size,
        parts,
    };
    game.validate()?;
    log("updating the game list".into());
    let updated = github
        .edit_catalog(&format!("Publish {} {}", game.name, game.version), &|catalog| {
            put(catalog, &game, songs.is_some())
        })
        .context("the files are uploaded, but the game list could not be changed")?;
    Ok((game, updated))
}

fn put(catalog: &mut Catalog, game: &Game, new_songs: bool) {
    match catalog.games.iter_mut().find(|g| g.id == game.id) {
        Some(existing) => {
            let mut game = game.clone();
            // An update without a new cover keeps the old one.
            game.cover = game.cover.or_else(|| existing.cover.clone());
            if !new_songs {
                game.songs.clone_from(&existing.songs);
            }
            *existing = game;
        }
        None => catalog.games.push(game.clone()),
    }
}

/// Changes a live game's page, cover and songs. The game itself stays as it
/// is, so nobody has to download it again.
pub fn save_page(draft: &Draft, token: &str, paths: &Paths, progress: &Progress, log: Log) -> Result<(Game, u64)> {
    check_draft(draft)?;
    check_token(token)?;
    let github = GitHub { token };
    let (catalog, _) = github.catalog()?;
    let live = catalog.games.iter().find(|g| g.id == draft.id).context("this game is not on Stratos any more")?;
    let tag = format!("{}-v{}", live.id, live.version);

    let work = paths.work().join(format!("{}-page", draft.id));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work)?;
    let result = (|| {
        let media = gather_media(draft, &work)?;
        let total: u64 = media.iter().map(|m| m.size).sum();
        progress.begin(Phase::Uploading, total);
        let (cover, songs) = if media.is_empty() {
            (None, draft.songs.is_some().then(Vec::new))
        } else {
            let (status, release) = github.get(&format!("/releases/tags/{tag}"))?;
            if status != 200 {
                bail!("the release {tag} is missing on GitHub. Publish a new version instead");
            }
            let release = release["id"].as_u64().context("GitHub did not return a release")?;
            log(format!("uploading {}", crate::ui::size(total)));
            send_media(&github, release, &tag, &media, draft, progress)?
        };
        progress.check()?;
        let page = |game: &mut Game| {
            draft.name.trim().clone_into(&mut game.name);
            draft.tagline.trim().clone_into(&mut game.tagline);
            draft.description.trim().clone_into(&mut game.description);
            if !draft.notes.trim().is_empty() {
                draft.notes.trim().clone_into(&mut game.notes);
            }
            if cover.is_some() {
                game.cover.clone_from(&cover);
            }
            if let Some(songs) = &songs {
                game.songs.clone_from(songs);
            }
        };
        let updated = github.edit_catalog(&format!("Update the page for {}", draft.name.trim()), &|catalog| {
            catalog.games.iter_mut().filter(|g| g.id == draft.id).for_each(page);
        })?;
        let mut game = live.clone();
        page(&mut game);
        Ok((game, updated))
    })();
    let _ = fs::remove_dir_all(&work);
    result
}

/// Takes a game off the list. Its releases stay on GitHub.
pub fn unpublish(id: &str, token: &str) -> Result<u64> {
    GitHub { token }.edit_catalog(&format!("Remove {id} from the catalog"), &|catalog| {
        catalog.games.retain(|g| g.id != id);
    })
}

pub fn today() -> String {
    let (y, m, d) = civil(crate::config::now() / 86_400);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Days since 1970 to a calendar date (Howard Hinnant's method).
pub fn civil(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + u64::from(month <= 2), month, day)
}

/// Fills an empty form from what the folder says about itself.
pub fn prefill(draft: &mut Draft, source: &Source) {
    let (name, version, description) = match source {
        Source::Godot(p) => (p.name.clone(), p.version.clone(), p.description.clone()),
        Source::Build { programs, .. } => (
            programs.first().map(|p| p.trim_end_matches(".exe").to_owned()).unwrap_or_default(),
            String::new(),
            String::new(),
        ),
    };
    if draft.name.is_empty() {
        draft.name = name;
    }
    if draft.id.is_empty() {
        draft.id = catalog::slug(&draft.name);
    }
    if valid_version(&version) {
        draft.version = version;
    } else if draft.version.is_empty() {
        draft.version = "1.0.0".into();
    }
    if draft.description.is_empty() {
        draft.description = description;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_godot_project() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("project.godot"),
            "config_version=5\n\n[application]\n\nconfig/name=\"Signal \\\"Drift\\\"\"\nconfig/version=\"0.2.0\"\nconfig/features=PackedStringArray(\"4.5\", \"Forward Plus\")\n\n[other]\nconfig/name=\"wrong\"\n",
        )
        .unwrap();
        let Source::Godot(project) = inspect(dir.path()).unwrap() else { panic!() };
        assert_eq!(project.name, "Signal \"Drift\"");
        assert_eq!(project.version, "0.2.0");
        assert_eq!(project.engine_version.as_deref(), Some("4.5"));
        assert_eq!(project.preset, None);
        assert!(!project.has_presets_file);
    }

    #[test]
    fn finds_the_windows_preset_among_others() {
        let text = "[preset.0]\nname=\"Web\"\nplatform=\"Web\"\n[preset.0.options]\nname=\"x\"\n[preset.1]\nname=\"PC\"\nplatform=\"Windows Desktop\"\n";
        assert_eq!(windows_preset(text).as_deref(), Some("PC"));
        assert_eq!(windows_preset(DEFAULT_PRESET).as_deref(), Some("Windows Desktop"));
    }

    #[test]
    fn unity_builds_are_recognised_and_trimmed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for (name, body) in [("Game.exe", "gggg"), ("UnityCrashHandler64.exe", "ccccccccc"), ("UnityPlayer.dll", "p")] {
            fs::write(root.join(name), body).unwrap();
        }
        fs::create_dir_all(root.join("Game_Data/Sub")).unwrap();
        fs::write(root.join("Game_Data/Sub/level0"), "l").unwrap();
        fs::create_dir_all(root.join("Game_BurstDebugInformation_DoNotShip")).unwrap();
        fs::write(root.join("Game_BurstDebugInformation_DoNotShip/x"), "l").unwrap();
        assert_eq!(inspect(root).unwrap(), Source::Build { engine: "Unity", programs: vec!["Game.exe".into()] });

        let mut files = Vec::new();
        collect(root, root, &mut files).unwrap();
        let names: Vec<_> = files.iter().map(|f| f.1.as_str()).collect();
        assert_eq!(names, ["Game.exe", "Game_Data/Sub/level0", "UnityCrashHandler64.exe", "UnityPlayer.dll"]);
    }

    #[test]
    fn unfinished_projects_get_a_useful_answer() {
        let dir = tempfile::tempdir().unwrap();
        assert!(inspect(dir.path()).is_err());
        fs::write(dir.path().join("Thing.uproject"), "").unwrap();
        assert!(inspect(dir.path()).unwrap_err().to_string().contains("Unreal"));
    }

    #[test]
    fn big_archives_are_cut_and_every_byte_is_covered() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.zip");
        fs::write(&file, (0..2500u32).map(|i| i as u8).collect::<Vec<_>>()).unwrap();
        let cut = slices(&file, 1000).unwrap();
        assert_eq!(cut.iter().map(|s| (s.start, s.size)).collect::<Vec<_>>(), [(0, 1000), (1000, 1000), (2000, 500)]);
    }

    #[test]
    fn republishing_replaces_and_keeps_the_cover() {
        let mut catalog = Catalog::default();
        let one = Game {
            id: "a".into(),
            version: "1".into(),
            cover: Some("c".into()),
            songs: vec![Song::default()],
            ..Default::default()
        };
        put(&mut catalog, &one, true);
        put(&mut catalog, &Game { id: "a".into(), version: "2".into(), ..Default::default() }, false);
        assert_eq!(catalog.games[0].songs.len(), 1);
        assert_eq!(catalog.games.len(), 1);
        assert_eq!(catalog.games[0].version, "2");
        assert_eq!(catalog.games[0].cover.as_deref(), Some("c"));
    }

    #[test]
    fn a_swapped_file_is_packed_and_the_build_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let build = dir.path().join("build");
        fs::create_dir_all(&build).unwrap();
        fs::write(build.join("Game.exe"), "old").unwrap();
        fs::write(build.join("data.pck"), "data").unwrap();
        fs::write(dir.path().join("new.exe"), "newer").unwrap();
        let archive = dir.path().join("game.zip");
        let swaps = [Swap { name: "Game.exe".into(), file: dir.path().join("new.exe") }];
        assert_eq!(pack(&build, &archive, &swaps, &Progress::default()).unwrap(), 9);
        let mut zip = zip::ZipArchive::new(File::open(&archive).unwrap()).unwrap();
        let mut packed = String::new();
        zip.by_name("Game.exe").unwrap().read_to_string(&mut packed).unwrap();
        assert_eq!(packed, "newer");
        assert_eq!(fs::read_to_string(build.join("Game.exe")).unwrap(), "old");
    }

    #[test]
    fn dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(19_782), (2024, 2, 29));
        assert_eq!(civil(20_814), (2026, 12, 27));
    }

    #[test]
    fn godot_versions() {
        assert_eq!(minor("4.5.1.stable.official.876b29033"), minor("4.5"));
        assert_ne!(minor("4.6.stable"), minor("4.5"));
        assert_eq!(strip_ansi("\u{1b}[92m[ DONE ]\u{1b}[39m ok"), "[ DONE ] ok");
    }
}
