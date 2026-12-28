//! Puts a picture into a Windows program as its icon.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use editpe::{Image, ResourceData, ResourceDirectory, ResourceEntry, ResourceEntryName, ResourceTable};
use image::RgbaImage;
use image::imageops::FilterType;

const SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];
const KIND_ICON: u32 = 3;
const KIND_GROUP: u32 = 14;
const ENGLISH: u32 = 1033;
/// The whole program is held in memory while it is changed.
const LARGEST: u64 = 1_500_000_000;

/// Reads the picture and centres it on a transparent square.
pub fn open(path: &Path) -> Result<RgbaImage> {
    let picture = image::ImageReader::open(path)
        .context("could not open the icon")?
        .with_guessed_format()?
        .decode()
        .context("the icon must be a PNG, JPG, WebP or ICO image")?
        .to_rgba8();
    let side = picture.width().max(picture.height());
    if side < 16 {
        bail!("the icon is too small. Use an image of at least 256 by 256");
    }
    let mut square = RgbaImage::new(side, side);
    let (x, y) = ((side - picture.width()) / 2, (side - picture.height()) / 2);
    image::imageops::overlay(&mut square, &picture, i64::from(x), i64::from(y));
    Ok(square)
}

/// Resizes without letting the colour hidden under transparent pixels bleed
/// into the edges.
fn scaled(picture: &RgbaImage, side: u32) -> RgbaImage {
    let mut solid = picture.clone();
    for p in solid.pixels_mut() {
        let a = u32::from(p[3]);
        for c in 0..3 {
            p[c] = ((u32::from(p[c]) * a + 127) / 255) as u8;
        }
    }
    let filter = if picture.width() < side { FilterType::CatmullRom } else { FilterType::Lanczos3 };
    let mut out = image::imageops::resize(&solid, side, side, filter);
    for p in out.pixels_mut() {
        let a = u32::from(p[3]);
        for c in 0..3 {
            p[c] = (u32::from(p[c]) * 255 + a / 2).checked_div(a).unwrap_or(0).min(255) as u8;
        }
    }
    out
}

/// One size of the icon. The largest is a PNG, the others are the plain bitmaps
/// that every part of Windows understands.
fn frame(picture: &RgbaImage, side: u32) -> Result<Vec<u8>> {
    let pixels = scaled(picture, side);
    if side >= 256 {
        let mut png = std::io::Cursor::new(Vec::new());
        pixels.write_to(&mut png, image::ImageFormat::Png)?;
        let mut png = png.into_inner();
        // Readers stop at the end mark, so this only keeps what follows in line.
        png.resize(png.len().next_multiple_of(4), 0);
        return Ok(png);
    }
    let mask_row = side.div_ceil(32) * 4;
    let mut out = Vec::new();
    out.extend(40u32.to_le_bytes());
    out.extend(side.to_le_bytes());
    out.extend((side * 2).to_le_bytes()); // colours, then the mask
    out.extend(1u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.extend((side * side * 4 + mask_row * side).to_le_bytes());
    out.extend([0u8; 16]);
    for y in (0..side).rev() {
        for x in 0..side {
            let [r, g, b, a] = pixels.get_pixel(x, y).0;
            out.extend([b, g, r, a]);
        }
    }
    for y in (0..side).rev() {
        let mut row = vec![0u8; mask_row as usize];
        for x in 0..side {
            if pixels.get_pixel(x, y)[3] == 0 {
                row[x as usize / 8] |= 0x80 >> (x % 8);
            }
        }
        out.extend(row);
    }
    Ok(out)
}

fn table(entry: Option<&ResourceEntry>) -> ResourceTable {
    entry.and_then(ResourceEntry::as_table).cloned().unwrap_or_default()
}

fn leaf(data: Vec<u8>, language: ResourceEntryName) -> ResourceEntry {
    let mut resource = ResourceData::default();
    resource.set_data(data);
    let mut languages = ResourceTable::default();
    languages.insert(language, ResourceEntry::Data(resource));
    ResourceEntry::Table(languages)
}

/// The numbers of the pictures that a group of icons is made of.
fn members(group: &ResourceEntry) -> Vec<u32> {
    let languages = table(Some(group));
    let mut out = Vec::new();
    for language in languages.entries() {
        let Some(data) = languages.get(language).and_then(ResourceEntry::as_data) else { continue };
        out.extend(
            data.data()
                .get(6..)
                .unwrap_or_default()
                .as_chunks::<14>()
                .0
                .iter()
                .map(|e| u32::from(e[12]) | u32::from(e[13]) << 8),
        );
    }
    out
}

/// Exchanges the icon that Windows shows for the program, and leaves every
/// other resource as it is.
fn exchange(resources: &mut ResourceDirectory, picture: &RgbaImage) -> Result<()> {
    let root = resources.root_mut();
    let mut icons = table(root.get(ResourceEntryName::ID(KIND_ICON)));
    let mut groups = table(root.get(ResourceEntryName::ID(KIND_GROUP)));

    // Windows shows the first group. Keeping its name means that the program
    // itself also finds the new icon when it looks for its own.
    let first = groups.entries().first().map(|n| (*n).clone());
    let name = first.clone().unwrap_or(ResourceEntryName::ID(1));
    let mut language = ResourceEntryName::ID(ENGLISH);
    if let Some(old) = first.as_ref().and_then(|n| groups.get(n)) {
        if let Some(l) = old.as_table().and_then(|t| t.entries().first().map(|l| (*l).clone())) {
            language = l;
        }
        let kept: Vec<u32> = groups
            .entries()
            .into_iter()
            .filter(|n| **n != name)
            .filter_map(|n| groups.get(n))
            .flat_map(members)
            .collect();
        for id in members(old) {
            if !kept.contains(&id) {
                icons.remove(ResourceEntryName::ID(id));
            }
        }
    }

    let mut icons = sorted(&icons);
    let last = icons.entries().last().map_or(0, |n| if let ResourceEntryName::ID(id) = n { *id } else { 0 });
    let mut id = last + 1;
    groups.insert(name.clone(), leaf(Vec::new(), language.clone()));
    root.insert(ResourceEntryName::ID(KIND_GROUP), ResourceEntry::Table(groups.clone()));

    // Windows wants icons on a four-byte boundary. Everything is stored back to
    // back, so a few filler bytes go in front when what comes before is uneven.
    let before = root.strings_size()
        + icons.data_size()
        + root
            .entries()
            .into_iter()
            .filter(|n| !matches!(n, ResourceEntryName::ID(id) if *id >= KIND_ICON))
            .filter_map(|n| root.get(n))
            .map(ResourceEntry::data_size)
            .sum::<u32>();
    if !before.is_multiple_of(4) {
        icons.insert(ResourceEntryName::ID(id), leaf(vec![0; 4 - before as usize % 4], language.clone()));
        id += 1;
    }

    let mut directory = Vec::new();
    directory.extend([0u8, 0, 1, 0]);
    directory.extend((SIZES.len() as u16).to_le_bytes());
    for side in SIZES {
        let data = frame(picture, side)?;
        // 256 is written as 0.
        directory.extend([side as u8, side as u8, 0, 0, 1, 0, 32, 0]);
        directory.extend((data.len() as u32).to_le_bytes());
        directory.extend((id as u16).to_le_bytes());
        icons.insert(ResourceEntryName::ID(id), leaf(data, language.clone()));
        id += 1;
    }
    if id > u32::from(u16::MAX) {
        bail!("the program has too many icons");
    }
    groups.insert(name, leaf(directory, language));

    root.insert(ResourceEntryName::ID(KIND_ICON), ResourceEntry::Table(icons));
    root.insert(ResourceEntryName::ID(KIND_GROUP), ResourceEntry::Table(groups));
    let ordered = sorted(root);
    *root = ordered;
    Ok(())
}

/// Windows looks resources up by halving, so numbers have to be in order.
/// Names come first and keep the order they had.
fn sorted(from: &ResourceTable) -> ResourceTable {
    let mut names = from.entries();
    names.sort_by_key(|n| if let ResourceEntryName::ID(id) = n { u64::from(*id) + 1 } else { 0 });
    let mut out = ResourceTable::default();
    for name in names {
        if let Some(entry) = from.get(name) {
            out.insert(name.clone(), entry.clone());
        }
    }
    out
}

/// A changed program no longer matches its signature, and a wrong signature
/// is worse than none. Returns true if there was one.
fn unsign(program: &mut Vec<u8>) -> bool {
    let word = |at: usize| program.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let Some(header) = word(0x3C) else { return false };
    let wide = program.get(header + 24..header + 26) == Some(&[0x0B, 0x02]);
    // The fifth data directory. Unlike the others it holds a file position.
    let entry = header + 24 + if wide { 112 } else { 96 } + 4 * 8;
    let (Some(start), Some(size)) = (word(entry), word(entry + 4)) else { return false };
    if start == 0 || size == 0 {
        return false;
    }
    program[entry..entry + 8].fill(0);
    if start + size == program.len() {
        program.truncate(start);
    }
    true
}

/// Writes a copy of `program` with the new icon to `to`. The original is only
/// read. Returns true if a signature had to be left out.
pub fn apply(program: &Path, picture: &RgbaImage, to: &Path) -> Result<bool> {
    let size = fs::metadata(program)?.len();
    if size > LARGEST {
        bail!(
            "the program is {}, too big for a new icon. In Godot, turn off Embed PCK in the export settings",
            crate::ui::size(size)
        );
    }
    let mut bytes = fs::read(program)?;
    let signed = unsign(&mut bytes);
    let mut image = Image::parse(bytes).context("the program could not be read")?;
    let mut resources = image.resource_directory().cloned().unwrap_or_default();
    exchange(&mut resources, picture)?;
    image.set_resource_directory(resources).context("there is no room for a new icon in the program")?;

    // Read back before it goes out to anyone.
    let check = Image::parse(image.data()).context("the changed program could not be read back")?;
    let groups = check.resource_directory().map(|r| table(r.root().get(ResourceEntryName::ID(KIND_GROUP))));
    let shown = groups.as_ref().and_then(|g| g.entries().first().and_then(|n| g.get(*n)).map(|g| members(g).len()));
    if shown != Some(SIZES.len()) {
        bail!("the icon did not end up in the program");
    }
    fs::write(to, image.data())?;
    Ok(signed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn picture() -> RgbaImage {
        RgbaImage::from_fn(300, 300, |x, _| if x < 150 { Rgba([200, 10, 20, 255]) } else { Rgba([0, 0, 0, 0]) })
    }

    #[test]
    fn small_sizes_are_complete_bitmaps() {
        let data = frame(&picture(), 24).unwrap();
        // Header, 32-bit colours, then a mask padded to whole words.
        assert_eq!(data.len(), 40 + 24 * 24 * 4 + 4 * 24);
        assert_eq!(&data[40..44], [20, 10, 200, 255]);
        let mask = &data[data.len() - 4..];
        assert_eq!((mask[0], mask[2], mask[3]), (0x00, 0xFF, 0x00));
        assert!(frame(&picture(), 256).unwrap().starts_with(b"\x89PNG"));
    }

    #[test]
    fn see_through_edges_keep_their_colour() {
        for p in scaled(&picture(), 48).pixels().filter(|p| p[3] > 40) {
            assert!(p[0] > 180 && p[1] < 30, "{p:?}");
        }
    }

    #[test]
    fn oblong_pictures_are_centred() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wide.png");
        RgbaImage::from_pixel(80, 40, Rgba([9, 9, 9, 255])).save(&path).unwrap();
        let square = open(&path).unwrap();
        assert_eq!(square.dimensions(), (80, 80));
        assert_eq!((square.get_pixel(40, 5)[3], square.get_pixel(40, 40)[3]), (0, 255));
    }

    #[test]
    fn a_signature_is_taken_off() {
        let mut program = vec![0u8; 600];
        program[0x3C] = 0x80;
        program[0x80 + 24..0x80 + 26].copy_from_slice(&[0x0B, 0x02]);
        let entry = 0x80 + 24 + 112 + 32;
        program[entry..entry + 4].copy_from_slice(&500u32.to_le_bytes());
        program[entry + 4..entry + 8].copy_from_slice(&100u32.to_le_bytes());
        assert!(unsign(&mut program));
        assert_eq!(program.len(), 500);
        assert!(!unsign(&mut program));
        assert!(!unsign(&mut b"MZ".to_vec()));
    }

    /// Changes this very test program and checks that Windows still runs it.
    #[cfg(windows)]
    #[test]
    fn a_changed_program_still_runs() {
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("changed.exe");
        apply(&std::env::current_exe().unwrap(), &picture(), &to).unwrap();
        // Twice, because an update starts from a program that has an icon.
        let again = dir.path().join("again.exe");
        apply(&to, &picture(), &again).unwrap();
        let output = std::process::Command::new(&again).arg("--list").output().unwrap();
        assert!(String::from_utf8_lossy(&output.stdout).contains("a_changed_program_still_runs"));

        // And Windows finds the icon, large and small.
        use windows::Win32::UI::Shell::ExtractIconExW;
        use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};
        let (mut large, mut small) = (HICON::default(), HICON::default());
        let path = windows::core::HSTRING::from(again.as_os_str());
        let found = unsafe { ExtractIconExW(&path, 0, Some(&mut large), Some(&mut small), 1) };
        assert_eq!(found, 2);
        assert!(!large.is_invalid() && !small.is_invalid());
        unsafe {
            let _ = DestroyIcon(large);
            let _ = DestroyIcon(small);
        }
    }
}
