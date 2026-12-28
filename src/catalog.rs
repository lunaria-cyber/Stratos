//! The list of games, kept as one JSON file in the repository.

use std::fs;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::config::Paths;
use crate::{music, net};

pub const CATALOG_PATH: &str = "catalog/catalog.json";
pub const SCHEMA: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Catalog {
    pub schema: u32,
    /// Unix time of the last change. GitHub can hand out an older copy for a
    /// few minutes, and this is how the launcher tells.
    #[serde(default)]
    pub updated: u64,
    #[serde(default)]
    pub games: Vec<Game>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self { schema: SCHEMA, updated: 0, games: Vec::new() }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Game {
    /// Lowercase letters, digits and dashes. Also the folder name.
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tagline: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub engine: String,
    /// `2026-12-27`
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub released: String,
    /// What changed in this version.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
    /// What is seen behind the game's page. Empty means the cover.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub backdrop: String,
    /// Played behind the game's page.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub songs: Vec<Song>,
    /// The program to start, relative to the game's folder.
    pub exe: String,
    /// Size on disk once unpacked.
    #[serde(default)]
    pub installed_size: u64,
    /// A zip, cut into pieces when it is too big for one GitHub upload.
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Song {
    pub title: String,
    #[serde(flatten)]
    pub file: Part,
}

impl Song {
    pub fn valid(&self) -> bool {
        self.file.valid() && self.file.size <= music::LARGEST && self.extension().is_some()
    }

    pub fn extension(&self) -> Option<&'static str> {
        let end = self.file.url.rsplit('.').next()?;
        music::FORMATS.iter().find(|f| **f == end).copied()
    }

    /// Named after its contents, so an unchanged song is never fetched twice.
    pub fn cache_name(&self) -> String {
        format!("{}.{}", self.file.sha256, self.extension().unwrap_or("bin"))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Part {
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

impl Part {
    pub fn valid(&self) -> bool {
        net::is_safe_url(&self.url)
            && self.sha256.len() == 64
            && self.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            && self.size > 0
    }
}

impl Game {
    pub fn download_size(&self) -> u64 {
        self.parts.iter().map(|p| p.size).sum()
    }

    pub fn validate(&self) -> Result<()> {
        if !valid_id(&self.id) {
            bail!("\"{}\" is not a valid game id", self.id);
        }
        if self.name.trim().is_empty() {
            bail!("{} has no name", self.id);
        }
        if !valid_version(&self.version) {
            bail!("{} has an unusable version number", self.id);
        }
        if !valid_relative(&self.exe) {
            bail!("{} points at a program outside its own folder", self.id);
        }
        if self.parts.is_empty() {
            bail!("{} has nothing to download", self.id);
        }
        for part in &self.parts {
            if !part.valid() {
                bail!("{} has a broken download entry", self.id);
            }
        }
        Ok(())
    }
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 48
        && !id.starts_with('-')
        && !id.ends_with('-')
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !matches!(id, "con" | "prn" | "aux" | "nul")
        && !(id.len() == 4 && (id.starts_with("com") || id.starts_with("lpt")))
}

/// Versions end up in tags and file names, so only a plain set of characters.
pub fn valid_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 32
        && version.starts_with(|c: char| c.is_ascii_digit())
        && !version.contains("..")
        && !version.ends_with('.')
        && version.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// True for a forward path that cannot climb out of the folder it is joined to.
pub fn valid_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains([':', '\0'])
        && !path.starts_with(['/', '\\'])
        && path.split(['/', '\\']).all(|piece| !piece.is_empty() && piece != "." && piece != "..")
}

/// "Void Purge: Reborn" becomes "void-purge-reborn".
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() && c != '\'' {
            out.push('-');
        }
    }
    out.truncate(48);
    out.trim_matches('-').to_owned()
}

/// Entries that fail validation are left out and reported, so that one bad
/// entry never hides the rest of the library.
pub fn parse(bytes: &[u8]) -> Result<(Catalog, Vec<String>)> {
    #[derive(Deserialize)]
    struct Loose {
        schema: u32,
        #[serde(default)]
        updated: u64,
        #[serde(default)]
        games: Vec<serde_json::Value>,
    }
    let loose: Loose = serde_json::from_slice(bytes).context("the game list could not be read")?;
    if loose.schema > SCHEMA {
        bail!("the game list needs a newer version of Stratos");
    }
    let mut problems = Vec::new();
    let mut games: Vec<Game> = Vec::new();
    for value in loose.games {
        match serde_json::from_value::<Game>(value).map_err(anyhow::Error::from).and_then(|g| g.validate().map(|()| g))
        {
            Ok(game) if games.iter().any(|g| g.id == game.id) => problems.push(format!("{} is listed twice", game.id)),
            Ok(mut game) => {
                // A bad song costs the song, not the game.
                game.songs.retain(Song::valid);
                game.songs.truncate(music::MOST);
                games.push(game);
            }
            Err(error) => problems.push(error.to_string()),
        }
    }
    Ok((Catalog { schema: loose.schema, updated: loose.updated, games }, problems))
}

pub fn fetch(paths: &Paths) -> Result<(Catalog, Vec<String>)> {
    let url = format!("{}/{}/{}/{CATALOG_PATH}", net::endpoints().raw, net::REPO, net::BRANCH);
    let bytes = net::get_small(&url, 8 << 20)?.context("the game list is missing from the server")?;
    let parsed = parse(&bytes)?;
    let _ = fs::write(paths.cache().join("catalog.json"), &bytes);
    Ok(parsed)
}

/// The last list that was fetched, for starting without a connection.
pub fn cached(paths: &Paths) -> Catalog {
    fs::read(paths.cache().join("catalog.json"))
        .ok()
        .and_then(|bytes| parse(&bytes).ok())
        .map(|(catalog, _)| catalog)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slug("Void Purge: Reborn!"), "void-purge-reborn");
        assert_eq!(slug("  Luna's Game  "), "lunas-game");
        assert_eq!(slug("日本"), "");
        assert!(valid_id(&slug(&"a b".repeat(60))));
    }

    #[test]
    fn paths_cannot_escape() {
        for bad in ["../x.exe", "a/../../x", "C:\\x.exe", "/bin/sh", "\\\\host\\x", "", "a//b"] {
            assert!(!valid_relative(bad), "{bad}");
        }
        assert!(valid_relative("Game.exe"));
        assert!(valid_relative("Game/Binaries/Win64/Game.exe"));
    }

    #[test]
    fn versions() {
        for ok in ["1", "1.0", "0.3.1", "2.0-beta.1"] {
            assert!(valid_version(ok), "{ok}");
        }
        for bad in ["", "v1", "1..2", "1/2", "1 2", "1."] {
            assert!(!valid_version(bad), "{bad}");
        }
    }

    #[test]
    fn a_bad_entry_does_not_hide_good_ones() {
        let sha = "0".repeat(64);
        let text = format!(
            r#"{{"schema":1,"games":[
                {{"id":"good","name":"Good","version":"1.0","exe":"g.exe","parts":[{{"url":"https://x/y","size":1,"sha256":"{sha}"}}]}},
                {{"id":"evil","name":"Evil","version":"1.0","exe":"../../cmd.exe","parts":[{{"url":"https://x/y","size":1,"sha256":"{sha}"}}]}},
                {{"id":"plain","name":"Plain","version":"1.0","exe":"g.exe","parts":[{{"url":"http://x/y","size":1,"sha256":"{sha}"}}]}},
                {{"nonsense":true}}
            ]}}"#
        );
        let (catalog, problems) = parse(text.as_bytes()).unwrap();
        assert_eq!(catalog.games.len(), 1);
        assert_eq!(problems.len(), 3);
    }

    #[test]
    fn a_bad_song_does_not_cost_the_game() {
        let sha = "a".repeat(64);
        let song = |url: &str| format!(r#"{{"title":"T","url":"{url}","size":9,"sha256":"{sha}"}}"#);
        let text = format!(
            r#"{{"schema":1,"games":[{{"id":"g","name":"G","version":"1","exe":"g.exe",
                "parts":[{{"url":"https://x/y","size":1,"sha256":"{sha}"}}],
                "songs":[{},{},{}]}}]}}"#,
            song("https://x/a.mp3"),
            song("http://x/b.mp3"),
            song("https://x/c.exe")
        );
        let (catalog, problems) = parse(text.as_bytes()).unwrap();
        assert!(problems.is_empty());
        assert_eq!(catalog.games[0].songs.len(), 1);
        assert_eq!(catalog.games[0].songs[0].cache_name(), format!("{sha}.mp3"));
    }

    #[test]
    fn lists_without_a_date_count_as_oldest() {
        assert_eq!(parse(br#"{"schema":1,"games":[]}"#).unwrap().0.updated, 0);
        assert_eq!(parse(br#"{"schema":1,"updated":9,"games":[]}"#).unwrap().0.updated, 9);
    }

    #[test]
    fn newer_schema_is_refused() {
        assert!(parse(br#"{"schema":99,"games":[]}"#).is_err());
    }
}
