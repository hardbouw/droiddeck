//! Photos quick import: DCIM + Screenshots browser with cached thumbnails.
//! Import only ever copies from the phone; nothing is deleted there.

use crate::error::Result;
use crate::files::{FileEntry, PhoneFs};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PhotoItem {
    pub path: String,
    pub name: String,
    pub album: String,
    pub size: u64,
    pub mtime: i64,
    pub is_video: bool,
}

/// Folders scanned, relative to internal storage. Samsung saves screenshots in DCIM/Screenshots.
pub const PHOTO_DIRS: &[(&str, &str)] = &[
    ("Camera", "/storage/emulated/0/DCIM/Camera"),
    ("Screenshots", "/storage/emulated/0/DCIM/Screenshots"),
    ("Screenshots", "/storage/emulated/0/Pictures/Screenshots"),
    ("Screen recordings", "/storage/emulated/0/DCIM/Screen recordings"),
    // PH10: other places photos and videos land.
    ("Pictures", "/storage/emulated/0/Pictures"),
    ("WhatsApp", "/storage/emulated/0/Android/media/com.whatsapp/WhatsApp/Media/WhatsApp Images"),
    ("WhatsApp", "/storage/emulated/0/Android/media/com.whatsapp/WhatsApp/Media/WhatsApp Video"),
    ("Download", "/storage/emulated/0/Download"),
    ("Movies", "/storage/emulated/0/Movies"),
];

pub fn is_image(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [".jpg", ".jpeg", ".png", ".webp", ".heic", ".heif", ".gif", ".dng"].iter().any(|e| n.ends_with(e))
}

pub fn is_video(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [".mp4", ".mov", ".3gp", ".mkv", ".webm"].iter().any(|e| n.ends_with(e))
}

pub fn to_items(album: &str, entries: &[FileEntry]) -> Vec<PhotoItem> {
    entries
        .iter()
        .filter(|e| !e.is_dir && !e.name.starts_with('.') && (is_image(&e.name) || is_video(&e.name)))
        .map(|e| PhotoItem {
            path: e.path.clone(),
            name: e.name.clone(),
            album: album.to_string(),
            size: e.size,
            mtime: e.mtime,
            is_video: is_video(&e.name),
        })
        .collect()
}

/// List photos/videos, newest first. Extra SD-card DCIM folders can be given.
pub fn list_photos(fs: &dyn PhoneFs, extra_dirs: &[(String, String)]) -> Result<Vec<PhotoItem>> {
    let mut out = Vec::new();
    let mut dirs: Vec<(String, String)> = PHOTO_DIRS.iter().map(|(a, p)| (a.to_string(), p.to_string())).collect();
    dirs.extend(extra_dirs.iter().cloned());
    let mut read_any = false;
    let mut last_err = None;
    for (album, dir) in dirs {
        match fs.list(&dir) {
            Ok(entries) => {
                read_any = true;
                out.extend(to_items(&album, &entries));
            }
            Err(e) => last_err = Some(e),
        }
    }
    // PH6: say why the gallery is empty instead of showing nothing.
    if !read_any {
        let why = last_err.map(|e| e.to_string()).unwrap_or_default();
        return Err(crate::error::CoreError::device(format!("No photo folder could be read on this phone (DCIM/Camera and the others). {why}")));
    }
    out.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.name.cmp(&b.name)));
    out.dedup_by(|a, b| a.path == b.path);
    Ok(out)
}

pub fn thumb_key(device: &str, item_path: &str, size: u64, mtime: i64) -> String {
    let mut h = Sha256::new();
    h.update(device.as_bytes());
    h.update(item_path.as_bytes());
    h.update(size.to_le_bytes());
    h.update(mtime.to_le_bytes());
    hex::encode(&h.finalize()[..12])
}

/// Make (or reuse) a 320px JPEG thumbnail for a photo. Returns None for videos /
/// formats the decoder can't read (HEIC); the UI shows an icon instead.
/// For a JPEG only the first 256 KB are read when they hold the camera's own
/// preview (PH8); the picture is turned upright from its EXIF orientation (PH3).
pub fn thumbnail(fs: &dyn PhoneFs, cache_dir: &Path, item: &PhotoItem) -> Result<Option<PathBuf>> {
    if item.is_video {
        return Ok(None);
    }
    std::fs::create_dir_all(cache_dir)?;
    // "o": thumbnails made after orientation was applied (PH3); older ones are rebuilt.
    let key = thumb_key(&fs.id(), &item.path, item.size, item.mtime);
    let out = cache_dir.join(format!("{key}o.jpg"));
    if out.exists() {
        return Ok(Some(out));
    }
    let lower = item.name.to_ascii_lowercase();
    if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        let head = read_head(fs, &item.path, 256 * 1024);
        if let Some((thumb, orientation)) = exif_preview(&head) {
            if thumb_from(thumb, orientation, &out, 320).is_ok() {
                return Ok(Some(out));
            }
        }
    }
    // C20: don't pull huge images (panoramas, RAW) into memory for a thumbnail.
    if item.size > 64 * 1024 * 1024 {
        return Ok(None);
    }
    let mut data = Vec::with_capacity(item.size as usize);
    fs.read_to(&item.path, &mut data, &mut |_, _| true)?;
    Ok(make_thumbnail(&data, &out, 320).ok().map(|_| out))
}

/// The first `limit` bytes of a phone file (a little more: whole chunks).
fn read_head(fs: &dyn PhoneFs, path: &str, limit: usize) -> Vec<u8> {
    let mut data = Vec::with_capacity(limit + 64 * 1024);
    let _ = fs.read_to(path, &mut data, &mut |done, _| done < limit as u64);
    data
}

/// The JPEG preview embedded in a photo's EXIF block and the photo's
/// orientation (1–8), if the start of the file holds both.
pub fn exif_preview(jpeg: &[u8]) -> Option<(&[u8], u8)> {
    let tiff = exif_tiff(jpeg)?;
    let le = match tiff.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |o: usize| tiff.get(o..o + 2).map(|b| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
    let u32_at = |o: usize| tiff.get(o..o + 4).map(|b| if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) });
    let ifd0 = u32_at(4)? as usize;
    let n0 = u16_at(ifd0)? as usize;
    let mut orientation = 1u8;
    for i in 0..n0 {
        let e = ifd0 + 2 + i * 12;
        if u16_at(e)? == 0x0112 {
            orientation = u16_at(e + 8)? as u8;
        }
    }
    let ifd1 = u32_at(ifd0 + 2 + n0 * 12)? as usize;
    if ifd1 == 0 {
        return None;
    }
    let n1 = u16_at(ifd1)? as usize;
    let (mut off, mut len) = (0usize, 0usize);
    for i in 0..n1 {
        let e = ifd1 + 2 + i * 12;
        match u16_at(e)? {
            0x0201 => off = u32_at(e + 8)? as usize,
            0x0202 => len = u32_at(e + 8)? as usize,
            _ => {}
        }
    }
    let thumb = tiff.get(off..off.checked_add(len)?)?;
    (len > 100 && thumb.starts_with(&[0xFF, 0xD8])).then_some((thumb, orientation))
}

/// The TIFF block of a JPEG's EXIF (APP1) segment.
fn exif_tiff(jpeg: &[u8]) -> Option<&[u8]> {
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut i = 2;
    while i + 4 <= jpeg.len() {
        if jpeg[i] != 0xFF {
            return None;
        }
        let marker = jpeg[i + 1];
        let len = u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]) as usize;
        if marker == 0xE1 && jpeg.get(i + 4..i + 10) == Some(b"Exif\0\0") {
            return jpeg.get(i + 10..i + 2 + len);
        }
        if marker == 0xDA {
            return None; // image data: no EXIF before it
        }
        i += 2 + len;
    }
    None
}

fn thumb_from(data: &[u8], orientation: u8, out: &Path, max: u32) -> std::result::Result<(), image::ImageError> {
    let mut img = image::load_from_memory(data)?;
    if let Some(o) = image::metadata::Orientation::from_exif(orientation) {
        img.apply_orientation(o);
    }
    save_thumb(img, out, max)
}

pub fn make_thumbnail(data: &[u8], out: &Path, max: u32) -> std::result::Result<(), image::ImageError> {
    use image::ImageDecoder;
    let mut decoder = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format()?.into_decoder()?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    save_thumb(img, out, max)
}

fn save_thumb(img: image::DynamicImage, out: &Path, max: u32) -> std::result::Result<(), image::ImageError> {
    let t = img.thumbnail(max, max);
    let rgb = t.to_rgb8();
    let mut f = std::fs::File::create(out)?;
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, 80);
    enc.encode_image(&rgb)?;
    Ok(())
}

/// Copy the full photo/video into `cache_dir` (reused while unchanged) and
/// return its local path, for the gallery viewer.
pub fn cached_original(fs: &dyn PhoneFs, cache_dir: &Path, item: &PhotoItem) -> Result<PathBuf> {
    std::fs::create_dir_all(cache_dir)?;
    let key = thumb_key(&fs.id(), &item.path, item.size, item.mtime);
    let ext = item.name.rsplit('.').next().unwrap_or("bin").to_ascii_lowercase();
    let out = cache_dir.join(format!("{key}.{ext}"));
    if std::fs::metadata(&out).map(|m| m.len() == item.size).unwrap_or(false) {
        return Ok(out);
    }
    let part = crate::transfers::part_path(&out);
    let mut f = std::fs::File::create(&part)?;
    if let Err(e) = fs.read_to(&item.path, &mut f, &mut |_, _| true) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    drop(f);
    std::fs::rename(&part, &out)?;
    // Never the file just fetched, even when it alone is over the limit (PH1).
    prune_cache(cache_dir, 2 * 1024 * 1024 * 1024, &out);
    Ok(out)
}

/// Keep the gallery cache under `max_bytes` by deleting the oldest files.
/// `keep` and files still being downloaded are never deleted.
pub fn prune_cache(dir: &Path, max_bytes: u64, keep: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let md = e.metadata().ok()?;
            let p = e.path();
            let busy = p == keep || p.to_string_lossy().ends_with(".droiddeck-part");
            (md.is_file() && !busy).then(|| (md.modified().unwrap_or(std::time::UNIX_EPOCH), md.len(), p))
        })
        .collect();
    let kept = std::fs::metadata(keep).map(|m| m.len()).unwrap_or(0);
    let mut total: u64 = files.iter().map(|f| f.1).sum::<u64>() + kept;
    files.sort_by_key(|f| f.0);
    for (_, len, p) in files {
        if total <= max_bytes {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            total -= len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_media() {
        let e = |n: &str, d: bool| FileEntry { name: n.into(), path: format!("/x/{n}"), is_dir: d, is_symlink: false, size: 1, mtime: 1, mode: 0 };
        let items = to_items("Camera", &[e("a.jpg", false), e("b.MP4", false), e(".pending-1.jpg", false), e("c.txt", false), e("d", true)]);
        assert_eq!(items.len(), 2);
        assert!(items[1].is_video);
    }

    /// A JPEG whose EXIF holds orientation 6 and a tiny embedded preview.
    fn jpeg_with_preview() -> Vec<u8> {
        let mut preview = Vec::new();
        image::DynamicImage::new_rgb8(8, 4).write_to(&mut std::io::Cursor::new(&mut preview), image::ImageFormat::Jpeg).unwrap();
        // TIFF (little endian): IFD0 with Orientation, IFD1 with the preview's offset and length.
        let mut t: Vec<u8> = b"II*\0".to_vec();
        t.extend(8u32.to_le_bytes());
        t.extend(1u16.to_le_bytes());
        t.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
        let ifd1 = 8 + 2 + 12 + 4;
        t.extend((ifd1 as u32).to_le_bytes());
        t.extend(2u16.to_le_bytes());
        let data_at = ifd1 + 2 + 24 + 4;
        t.extend([0x01, 0x02, 4, 0, 1, 0, 0, 0]);
        t.extend((data_at as u32).to_le_bytes());
        t.extend([0x02, 0x02, 4, 0, 1, 0, 0, 0]);
        t.extend((preview.len() as u32).to_le_bytes());
        t.extend(0u32.to_le_bytes());
        t.extend(&preview);
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend(&t);
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE1];
        j.extend(((app1.len() + 2) as u16).to_be_bytes());
        j.extend(app1);
        j.extend([0xFF, 0xDA, 0, 2]);
        j
    }

    #[test]
    fn exif_preview_and_orientation() {
        let j = jpeg_with_preview();
        let (thumb, o) = exif_preview(&j).expect("preview");
        assert_eq!(o, 6);
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("t.jpg");
        thumb_from(thumb, o, &out, 320).unwrap();
        // 8×4 (landscape) turned a quarter: portrait (PH3).
        let img = image::open(&out).unwrap();
        assert_eq!(img.height(), img.width() * 2);
        assert!(exif_preview(b"not a jpeg").is_none());
    }

    #[test]
    fn prune_keeps_the_new_file() {
        let d = tempfile::tempdir().unwrap();
        let old = d.path().join("old.jpg");
        let big = d.path().join("big.mp4");
        let part = d.path().join("next.mp4.droiddeck-part");
        std::fs::write(&old, vec![0u8; 10]).unwrap();
        std::fs::write(&part, vec![0u8; 10]).unwrap();
        std::fs::write(&big, vec![0u8; 100]).unwrap();
        prune_cache(d.path(), 50, &big);
        assert!(big.exists(), "the file just fetched survives (PH1)");
        assert!(part.exists(), "a download in progress survives");
        assert!(!old.exists());
    }

    #[test]
    fn original_cached_once() {
        use crate::files::MemFs;
        let tmp = tempfile::tempdir().unwrap();
        let mem = MemFs::default();
        mem.mkdir("/DCIM").unwrap();
        mem.write_from("/DCIM/a.jpg", &mut &b"jpegdata"[..], None, 0, &mut |_, _| true).unwrap();
        let item = PhotoItem { path: "/DCIM/a.jpg".into(), name: "a.jpg".into(), album: "Camera".into(), size: 8, mtime: 1_700_000_000, is_video: false };
        let p1 = cached_original(&mem, tmp.path(), &item).unwrap();
        assert_eq!(std::fs::read(&p1).unwrap(), b"jpegdata");
        mem.delete("/DCIM/a.jpg").unwrap();
        // served from the cache without touching the phone
        assert_eq!(cached_original(&mem, tmp.path(), &item).unwrap(), p1);
    }

    #[test]
    fn thumbnail_from_png() {
        let tmp = tempfile::tempdir().unwrap();
        let img = image::RgbImage::from_pixel(800, 400, image::Rgb([200, 10, 10]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(img).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let out = tmp.path().join("t.jpg");
        make_thumbnail(&png, &out, 320).unwrap();
        let t = image::open(&out).unwrap();
        assert_eq!(t.width(), 320);
        assert_eq!(t.height(), 160);
    }
}
