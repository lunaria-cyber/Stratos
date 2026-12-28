//! Where Stratos keeps things, and the two small files it remembers between runs.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    pub fn locate() -> Result<Self> {
        #[cfg(feature = "test-endpoints")]
        if let Ok(home) = std::env::var("STRATOS_HOME") {
            return Self::at(PathBuf::from(home));
        }
        let base = dirs::data_local_dir().context("could not find your local app data folder")?;
        Self::at(base.join("Stratos"))
    }

    pub fn at(root: PathBuf) -> Result<Self> {
        let paths = Self { root };
        for dir in [paths.downloads(), paths.cache(), paths.songs(), paths.work()] {
            fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
        }
        Ok(paths)
    }

    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.json")
    }
    pub fn state(&self) -> PathBuf {
        self.root.join("library.json")
    }
    pub fn lock(&self) -> PathBuf {
        self.root.join("stratos.lock")
    }
    pub fn avatar(&self) -> PathBuf {
        self.root.join("avatar.png")
    }
    pub fn games(&self) -> PathBuf {
        self.root.join("games")
    }
    pub fn downloads(&self) -> PathBuf {
        self.root.join("downloads")
    }
    pub fn cache(&self) -> PathBuf {
        self.root.join("cache")
    }
    pub fn songs(&self) -> PathBuf {
        self.cache().join("songs")
    }
    /// Scratch space for exports and archives made while publishing.
    pub fn work(&self) -> PathBuf {
        self.root.join("work")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Where games are installed. `None` means the default folder.
    pub library_dir: Option<PathBuf>,
    pub auto_update_launcher: bool,
    pub auto_update_games: bool,
    pub minimize_while_playing: bool,
    pub reduce_motion: bool,
    pub music: bool,
    /// 0 to 1.
    pub volume: f32,
    pub developer: bool,
    pub discord: Option<crate::discord::Profile>,
    pub godot_path: Option<PathBuf>,
    /// The publish form for each game, so an update only needs a new version number.
    pub drafts: Vec<crate::publish::Draft>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            library_dir: None,
            auto_update_launcher: true,
            auto_update_games: true,
            minimize_while_playing: true,
            reduce_motion: false,
            music: true,
            volume: 0.6,
            developer: false,
            discord: None,
            godot_path: None,
            drafts: Vec::new(),
        }
    }
}

impl Settings {
    pub fn library(&self, paths: &Paths) -> PathBuf {
        self.library_dir.clone().unwrap_or_else(|| paths.games())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Installed {
    pub name: String,
    pub version: String,
    pub dir: PathBuf,
    pub exe: String,
    pub size: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct PlayRecord {
    pub seconds: u64,
    /// Unix time.
    pub last_played: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Library {
    pub installed: BTreeMap<String, Installed>,
    /// Installs that were asked for and are not finished, so they go on after
    /// Stratos was closed.
    pub wanted: Vec<String>,
    /// Kept after a game is removed, so reinstalling does not reset playtime.
    pub played: BTreeMap<String, PlayRecord>,
}

/// Reads a JSON file. A missing file gives the default; a damaged one is set
/// aside as `*.bad` so nothing the person had is silently overwritten.
pub fn load<T: Default + for<'de> Deserialize<'de>>(path: &Path) -> T {
    let Ok(text) = fs::read_to_string(path) else {
        return T::default();
    };
    match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(_) => {
            let _ = fs::rename(path, path.with_extension("json.bad"));
            T::default()
        }
    }
}

/// Writes through a temporary file, so a crash never leaves half a file behind.
pub fn save<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    let mut file = fs::File::create(&tmp).with_context(|| format!("could not write {}", tmp.display()))?;
    file.write_all(&serde_json::to_vec_pretty(value)?)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path).with_context(|| format!("could not write {}", path.display()))?;
    Ok(())
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_file_is_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.json");
        fs::write(&path, "{ not json").unwrap();
        let library: Library = load(&path);
        assert_eq!(library, Library::default());
        assert!(dir.path().join("library.json.bad").exists());
    }

    #[test]
    fn old_settings_files_gain_new_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, r#"{"auto_update_games":false}"#).unwrap();
        let settings: Settings = load(&path);
        assert!(!settings.auto_update_games);
        assert!(settings.auto_update_launcher);
    }

    #[test]
    fn save_replaces_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = Settings::default();
        save(&path, &settings).unwrap();
        settings.developer = true;
        save(&path, &settings).unwrap();
        assert_eq!(load::<Settings>(&path), settings);
    }
}
