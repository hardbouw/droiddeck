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
    for (album, dir) in dirs {
        if let Ok(entries) = fs.list(&dir) {
            out.extend(to_items(&album, &entries));
        }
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
pub fn thumbnail(fs: &dyn PhoneFs, cache_dir: &Path, item: &PhotoItem) -> Result<Option<PathBuf>> {
    if item.is_video {
        return Ok(None);
    }
    std::fs::create_dir_all(cache_dir)?;
    let key = thumb_key(&fs.id(), &item.path, item.size, item.mtime);
    let out = cache_dir.join(format!("{key}.jpg"));
    if out.exists() {
        return Ok(Some(out));
    }
    let mut data = Vec::with_capacity(item.size as usize);
    fs.read_to(&item.path, &mut data, &mut |_, _| true)?;
    Ok(make_thumbnail(&data, &out, 320).ok().map(|_| out))
}

pub fn make_thumbnail(data: &[u8], out: &Path, max: u32) -> std::result::Result<(), image::ImageError> {
    let img = image::load_from_memory(data)?;
    let t = img.thumbnail(max, max);
    let rgb = t.to_rgb8();
    let mut f = std::fs::File::create(out)?;
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, 80);
    enc.encode_image(&rgb)?;
    Ok(())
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
