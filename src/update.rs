//! Keeping the launcher itself up to date.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use semver::Version;
use serde::{Deserialize, Serialize};

use crate::catalog::Part;
use crate::config::Paths;
use crate::net::{self, Progress};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// `stratos.json`, attached to every launcher release.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Manifest {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(flatten)]
    pub file: Part,
}

/// Looks at the newest launcher release. `None` means this one is current.
pub fn check() -> Result<Option<Manifest>> {
    let url = format!("{}/{}/releases/latest/download/stratos.json", net::endpoints().web, net::REPO);
    let Some(bytes) = net::get_small(&url, 1 << 20)? else {
        return Ok(None);
    };
    let manifest: Manifest = serde_json::from_slice(&bytes).context("the update information could not be read")?;
    Ok(is_newer(&manifest.version, CURRENT).then_some(manifest))
}

fn is_newer(offered: &str, current: &str) -> bool {
    match (Version::parse(offered), Version::parse(current)) {
        (Ok(offered), Ok(current)) => offered > current,
        _ => false,
    }
}

/// Downloads the new launcher, checks it, and swaps it in for the running one.
/// The new version takes over the next time Stratos starts.
pub fn apply(manifest: &Manifest, paths: &Paths, progress: &Progress) -> Result<()> {
    // Rebuilt from the parsed version, because the text goes into a file name.
    let version = Version::parse(&manifest.version)?;
    let file = paths.downloads().join(format!("Stratos-{version}.exe"));
    crate::fetch::download(std::slice::from_ref(&manifest.file), &file, progress)?;
    if cfg!(windows) && !looks_like_program(&file)? {
        let _ = fs::remove_file(&file);
        bail!("the update is not a Windows program");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755))?;
    }
    let program = std::env::current_exe()?;
    swap(&file, &program)
        .context("could not replace the launcher file. Move Stratos out of a protected folder and try again")?;
    let _ = fs::remove_file(&file);
    Ok(())
}

fn set_aside(program: &Path) -> PathBuf {
    program.with_extension("old")
}

/// A running program cannot be overwritten, but it can be renamed.
fn swap(new: &Path, program: &Path) -> Result<()> {
    let (old, fresh) = (set_aside(program), program.with_extension("new"));
    let _ = fs::remove_file(&old);
    // Copied next to it first, so that only two quick renames are left.
    fs::copy(new, &fresh)?;
    let swapped = fs::rename(program, &old).and_then(|()| {
        fs::rename(&fresh, program).inspect_err(|_| {
            let _ = fs::rename(&old, program);
        })
    });
    if swapped.is_err() {
        let _ = fs::remove_file(&fresh);
    }
    Ok(swapped?)
}

/// Removes the version that the last update set aside.
pub fn tidy(program: &Path) {
    let old = set_aside(program);
    if old.is_file() && looks_like_program(&old).unwrap_or(false) {
        let _ = fs::remove_file(old);
    }
}

fn looks_like_program(path: &Path) -> Result<bool> {
    use std::io::Read;
    let mut magic = [0u8; 2];
    fs::File::open(path)?.read_exact(&mut magic)?;
    Ok(&magic == b"MZ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_newer_versions_count() {
        assert!(is_newer("1.0.1", "1.0.0"));
        assert!(is_newer("1.10.0", "1.9.0"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("0.9.0", "1.0.0"));
        assert!(!is_newer("garbage", "1.0.0"));
    }

    #[test]
    fn the_new_version_takes_the_place_of_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let (new, program) = (dir.path().join("download"), dir.path().join("Stratos.exe"));
        fs::write(&new, "MZ new").unwrap();
        fs::write(&program, "MZ old").unwrap();
        swap(&new, &program).unwrap();
        assert_eq!(fs::read_to_string(&program).unwrap(), "MZ new");
        tidy(&program);
        fs::remove_file(new).unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);

        // Nothing is lost when the download is not there.
        assert!(swap(&dir.path().join("gone"), &program).is_err());
        assert_eq!(fs::read_to_string(&program).unwrap(), "MZ new");
    }

    #[test]
    fn manifest_shape() {
        let text = r#"{"version":"1.2.3","notes":"n","url":"https://x/Stratos.exe","size":5,"sha256":"ab"}"#;
        let manifest: Manifest = serde_json::from_str(text).unwrap();
        assert_eq!(manifest.file.size, 5);
    }
}
