//! Installing, removing and starting games.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use anyhow::{Context, Result, anyhow, bail};
use zip::ZipArchive;

use crate::catalog::{Game, valid_id, valid_relative};
use crate::config::{Installed, Paths};
use crate::desktop;
use crate::fetch;
use crate::net::{Phase, Progress};
use crate::ui::size;

/// Dropped into every folder Stratos creates. Nothing without it is ever deleted.
const MARKER: &str = ".stratos";
/// Left free, so that installing a game does not fill the disk to the brim.
const SPARE: u64 = 200_000_000;

pub fn install(game: &Game, library: &Path, paths: &Paths, progress: &Progress) -> Result<Installed> {
    game.validate()?;
    fs::create_dir_all(library).with_context(|| format!("could not create {}", library.display()))?;

    let archive = paths.downloads().join(archive_name(game));
    check_space(game, library, &archive)?;
    fetch::download(&game.parts, &archive, progress)?;

    let staging = library.join(format!(".new-{}", game.id));
    remove_ours(&staging)?;
    fs::create_dir_all(&staging)?;
    fs::write(staging.join(MARKER), &game.id)?;

    let unpacked = unpack(&archive, &staging, progress).and_then(|size| {
        if staging.join(&game.exe).is_file() { Ok(size) } else { bail!("the download does not contain {}", game.exe) }
    });
    let size = match unpacked {
        Ok(size) => size,
        Err(error) => {
            // The download itself is sound, so it stays for the next try.
            let _ = remove_ours(&staging);
            return Err(error);
        }
    };

    let dir = library.join(&game.id);
    swap_in(&staging, &dir, &library.join(format!(".old-{}", game.id)))?;
    let _ = fs::remove_file(&archive);

    Ok(Installed { name: game.name.clone(), version: game.version.clone(), dir, exe: game.exe.clone(), size })
}

pub fn archive_name(game: &Game) -> String {
    format!("{}-{}.zip", game.id, game.version)
}

/// Says so up front when the game cannot fit, instead of an hour into the download.
fn check_space(game: &Game, library: &Path, archive: &Path) -> Result<()> {
    let have = fs::metadata(archive).map_or(0, |m| m.len());
    let download = game.download_size().saturating_sub(have);
    let short = |needed: u64, at: &Path| -> Result<()> {
        match desktop::free_space(at) {
            Some(free) if free < needed + SPARE => bail!(
                "there is not enough space. It needs {} free on {}, and there is {}",
                size(needed + SPARE),
                desktop::disk_name(at),
                size(free)
            ),
            _ => Ok(()),
        }
    };
    let downloads = archive.parent().unwrap_or(archive);
    if desktop::disk_name(downloads) == desktop::disk_name(library) {
        short(download + game.installed_size, library)
    } else {
        short(download, downloads)?;
        short(game.installed_size, library)
    }
}

/// Puts the new folder in place of the old one, and puts the old one back if
/// that fails, so a failed update leaves the working version playable.
fn swap_in(staging: &Path, dir: &Path, old: &Path) -> Result<()> {
    remove_ours(old)?;
    let had_old = dir.exists();
    if had_old {
        if !dir.join(MARKER).exists() {
            let _ = remove_ours(staging);
            bail!("{} already exists and was not made by Stratos", dir.display());
        }
        if let Err(error) = fs::rename(dir, old) {
            let _ = remove_ours(staging);
            return Err(error).context("the game's files are in use. Close the game and try again");
        }
    }
    if let Err(error) = fs::rename(staging, dir) {
        if had_old {
            let _ = fs::rename(old, dir);
        }
        let _ = remove_ours(staging);
        return Err(error).context("could not move the game into place");
    }
    let _ = remove_ours(old);
    Ok(())
}

fn unpack(archive: &Path, into: &Path, progress: &Progress) -> Result<u64> {
    let mut zip = ZipArchive::new(File::open(archive)?).context("the download is not a readable archive")?;
    let mut total = 0;
    for index in 0..zip.len() {
        total += zip.by_index_raw(index)?.size();
    }
    progress.begin(Phase::Unpacking, total);

    let mut buffer = vec![0u8; 256 * 1024];
    let mut written = 0;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let name = entry.name()?.trim_end_matches('/').to_owned();
        if !valid_relative(&name) || entry.is_symlink() {
            bail!("the archive contains an unsafe path: {name}");
        }
        let target = into.join(&name);
        if entry.is_dir() {
            fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = File::create(&target).with_context(|| format!("could not write {}", target.display()))?;
        loop {
            progress.check()?;
            let got = entry.read(&mut buffer).with_context(|| format!("{name} is damaged"))?;
            if got == 0 {
                break;
            }
            out.write_all(&buffer[..got]).with_context(|| format!("could not write {}", target.display()))?;
            written += got as u64;
            progress.add(got as u64);
        }
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&target, fs::Permissions::from_mode(mode & 0o777 | 0o600));
        }
    }
    Ok(written)
}

/// Deletes a folder only if Stratos made it.
fn remove_ours(dir: &Path) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    if !dir.join(MARKER).is_file() {
        bail!("{} was not made by Stratos, so it was left alone", dir.display());
    }
    // The marker goes last, so an interrupted removal can be finished later.
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name() == MARKER {
            continue;
        }
        let path = entry.path();
        if entry.file_type()?.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) }
            .with_context(|| format!("could not delete {}", path.display()))?;
    }
    fs::remove_file(dir.join(MARKER))?;
    fs::remove_dir(dir)?;
    Ok(())
}

pub fn uninstall(id: &str, installed: &Installed) -> Result<()> {
    if !valid_id(id) || installed.dir.file_name().and_then(|n| n.to_str()) != Some(id) {
        bail!("{} does not look like a game folder, so it was left alone", installed.dir.display());
    }
    if !installed.dir.exists() {
        return Ok(());
    }
    // Renaming first fails cleanly while the game is running, before anything is deleted.
    let old = installed.dir.with_file_name(format!(".gone-{id}"));
    remove_ours(&old)?;
    if !installed.dir.join(MARKER).is_file() {
        bail!("{} was not made by Stratos, so it was left alone", installed.dir.display());
    }
    fs::rename(&installed.dir, &old).context("the game's files are in use. Close the game and try again")?;
    remove_ours(&old)
}

/// Clears folders left behind by an update that was cut short. If the machine
/// went down between the two renames, the previous version is put back.
/// Returns the games whose removal was cut short, which is finished here.
pub fn tidy(library: &Path) -> Vec<String> {
    let mut gone = Vec::new();
    let Ok(entries) = fs::read_dir(library) else { return gone };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(id) = name.strip_prefix(".old-") {
            let dir = library.join(id);
            if dir.exists() {
                let _ = remove_ours(&entry.path());
            } else {
                let _ = fs::rename(entry.path(), dir);
            }
        } else if let Some(id) = name.strip_prefix(".gone-") {
            let _ = remove_ours(&entry.path());
            if !library.join(id).exists() {
                gone.push(id.to_owned());
            }
        } else if name.starts_with(".new-") {
            let _ = remove_ours(&entry.path());
        }
    }
    gone
}

pub fn program(installed: &Installed) -> Result<PathBuf> {
    if !valid_relative(&installed.exe) {
        bail!("the saved program path is not valid");
    }
    let path = installed.dir.join(&installed.exe);
    if !path.is_file() {
        bail!("{} is missing. Reinstall the game to repair it", installed.exe);
    }
    Ok(path)
}

pub fn launch(installed: &Installed) -> Result<Child> {
    let path = program(installed)?;
    Command::new(&path).current_dir(path.parent().unwrap_or(&installed.dir)).spawn().map_err(|error| {
        match error.raw_os_error() {
            // ERROR_ELEVATION_REQUIRED
            Some(740) => anyhow!("it asks for administrator rights. Open its folder and start it from there"),
            _ => anyhow!("Windows would not start {}: {error}", installed.exe),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Part;
    use crate::net::testserver;
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use zip::write::SimpleFileOptions;

    fn archive(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, body) in files {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    struct Bench {
        _dir: tempfile::TempDir,
        paths: Paths,
        library: PathBuf,
    }

    fn bench() -> Bench {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path().join("data")).unwrap();
        let library = dir.path().join("games");
        Bench { _dir: dir, paths, library }
    }

    fn game(version: &str, zip: Vec<u8>) -> Game {
        let part = Part { url: String::new(), size: zip.len() as u64, sha256: crate::net::hex(&Sha256::digest(&zip)) };
        let server = testserver::serve(HashMap::from([("/g.zip".to_owned(), zip)]), None);
        Game {
            id: "demo".into(),
            name: "Demo".into(),
            version: version.into(),
            exe: "demo.exe".into(),
            parts: vec![Part { url: format!("{}/g.zip", server.url), ..part }],
            ..Default::default()
        }
    }

    #[test]
    fn install_update_uninstall() {
        let b = bench();
        let one = game("1.0", archive(&[("demo.exe", "one"), ("data/gone.txt", "x")]));
        let installed = install(&one, &b.library, &b.paths, &Progress::default()).unwrap();
        assert_eq!(fs::read_to_string(program(&installed).unwrap()).unwrap(), "one");

        let two = game("2.0", archive(&[("demo.exe", "two")]));
        let installed = install(&two, &b.library, &b.paths, &Progress::default()).unwrap();
        assert_eq!(fs::read_to_string(program(&installed).unwrap()).unwrap(), "two");
        assert!(!installed.dir.join("data/gone.txt").exists());
        assert_eq!(fs::read_dir(b.paths.downloads()).unwrap().count(), 0);

        uninstall("demo", &installed).unwrap();
        assert_eq!(fs::read_dir(&b.library).unwrap().count(), 0);
    }

    #[test]
    fn failed_update_keeps_the_old_version() {
        let b = bench();
        let one = game("1.0", archive(&[("demo.exe", "one")]));
        let installed = install(&one, &b.library, &b.paths, &Progress::default()).unwrap();
        let broken = game("2.0", archive(&[("wrong.exe", "two")]));
        assert!(install(&broken, &b.library, &b.paths, &Progress::default()).is_err());
        assert_eq!(fs::read_to_string(program(&installed).unwrap()).unwrap(), "one");
        assert_eq!(fs::read_dir(&b.library).unwrap().count(), 1);
    }

    #[test]
    fn archive_cannot_write_outside_its_folder() {
        let b = bench();
        let evil = game("1.0", archive(&[("demo.exe", "x"), ("../../escaped.txt", "x")]));
        assert!(install(&evil, &b.library, &b.paths, &Progress::default()).is_err());
        assert!(!b.library.parent().unwrap().join("escaped.txt").exists());
    }

    #[test]
    fn folders_stratos_did_not_make_are_left_alone() {
        let b = bench();
        let mine = b.library.join("demo");
        fs::create_dir_all(&mine).unwrap();
        fs::write(mine.join("thesis.txt"), "important").unwrap();
        let one = game("1.0", archive(&[("demo.exe", "one")]));
        assert!(install(&one, &b.library, &b.paths, &Progress::default()).is_err());
        let fake =
            Installed { name: "Demo".into(), version: "1".into(), dir: mine.clone(), exe: "demo.exe".into(), size: 0 };
        assert!(uninstall("demo", &fake).is_err());
        assert!(mine.join("thesis.txt").exists());
    }

    #[test]
    fn a_game_that_cannot_fit_is_refused_before_downloading() {
        let b = bench();
        let mut huge = game("1.0", archive(&[("demo.exe", "one")]));
        huge.installed_size = u64::MAX / 4;
        if desktop::free_space(&b.paths.root).is_some() {
            let error = install(&huge, &b.library, &b.paths, &Progress::default()).unwrap_err();
            assert!(error.to_string().contains("not enough space"), "{error}");
        }
    }

    #[test]
    fn interrupted_removal_is_finished_and_not_undone() {
        let b = bench();
        let one = game("1.0", archive(&[("demo.exe", "one")]));
        let installed = install(&one, &b.library, &b.paths, &Progress::default()).unwrap();
        fs::rename(&installed.dir, b.library.join(".gone-demo")).unwrap();
        assert_eq!(tidy(&b.library), ["demo"]);
        assert_eq!(fs::read_dir(&b.library).unwrap().count(), 0);
    }

    #[test]
    fn interrupted_update_is_rolled_back() {
        let b = bench();
        let one = game("1.0", archive(&[("demo.exe", "one")]));
        let installed = install(&one, &b.library, &b.paths, &Progress::default()).unwrap();
        fs::rename(&installed.dir, b.library.join(".old-demo")).unwrap();
        tidy(&b.library);
        assert_eq!(fs::read_to_string(program(&installed).unwrap()).unwrap(), "one");
    }
}
