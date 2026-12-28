//! Home's wallpaper: Oak's forest, or a picture from the `wallpapers`
//! folder in Oak's folder (PNG, JPEG, GIF or WebP; an animated GIF or WebP
//! plays, looping), picked on Settings.
//!
//! Settings shows them as a grid of thumbnails (`thumbnail`: each file's
//! first frame, decoded on a thread of its own once). Home and the grid
//! draw them with `home::paint_cover`.
//!
//! A `Player` plays its file (`animation`) until another wallpaper is picked.

use crate::animation;
use eframe::egui;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

/// The files the folder's list offers.
const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];
/// A picture this wide or narrower is drawn pixelated when scaled up
/// (pixel art); a wider one smooth.
const PIXEL_ART_W: usize = 1280;

pub(crate) fn folder() -> PathBuf {
    crate::store::dir().join("wallpapers")
}

/// A file's size and time.
type Stamp = (u64, Option<SystemTime>);

/// A file in the wallpapers folder.
#[derive(Clone)]
pub(crate) struct Wallpaper {
    pub(crate) file: String,
    /// As the list shows it (`display_name`).
    pub(crate) name: String,
    /// Its size and time, so a file replaced gets a new thumbnail.
    stamp: Stamp,
}

/// The folder's pictures, by name. Read again when the last look is older
/// than three seconds.
pub(crate) fn list() -> Vec<Wallpaper> {
    static SEEN: Mutex<Option<(Instant, Vec<Wallpaper>)>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap();
    if let Some((at, list)) = &*seen
        && at.elapsed() < Duration::from_secs(3)
    {
        return list.clone();
    }
    let mut list: Vec<Wallpaper> = std::fs::read_dir(folder())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            let ext = extension(Path::new(&file));
            let meta = e.metadata().ok()?;
            (EXTENSIONS.contains(&ext.as_str()) && meta.is_file()).then(|| Wallpaper { name: display_name(&file), stamp: (meta.len(), meta.modified().ok()), file })
        })
        .collect();
    list.sort_by_key(|w| w.name.to_lowercase());
    *seen = Some((Instant::now(), list.clone()));
    list
}

enum Thumb {
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

/// `w`'s thumbnail: its first frame, at most 480 wide.
/// None while it is decoded (on a thread of its own; a repaint follows)
/// and when the file can't be read.
pub(crate) fn thumbnail(ctx: &egui::Context, w: &Wallpaper) -> Option<egui::TextureHandle> {
    static THUMBS: Mutex<Option<HashMap<String, (Stamp, Thumb)>>> = Mutex::new(None);
    let mut thumbs = THUMBS.lock().unwrap();
    let thumbs = thumbs.get_or_insert_default();
    match thumbs.get(&w.file) {
        Some((stamp, Thumb::Ready(t))) if *stamp == w.stamp => return Some(t.clone()),
        Some((stamp, _)) if *stamp == w.stamp => return None,
        _ => {}
    }
    thumbs.insert(w.file.clone(), (w.stamp, Thumb::Loading));
    let (ctx, file, stamp) = (ctx.clone(), w.file.clone(), w.stamp);
    let _ = std::thread::Builder::new().name("wallpaper-thumbnail".into()).spawn(move || {
        let thumb = match first_frame(&folder().join(&file)) {
            Some((image, options)) => Thumb::Ready(ctx.load_texture(format!("wallpaper-thumbnail-{file}"), image, options)),
            None => Thumb::Failed,
        };
        if let Some(thumbs) = THUMBS.lock().unwrap().as_mut()
            && thumbs.get(&file).is_some_and(|(s, _)| *s == stamp)
        {
            thumbs.insert(file, (stamp, thumb));
        }
        ctx.request_repaint();
    });
    None
}

/// `path`'s first frame, shrunk to 480 wide when wider (pixel art stays as
/// it is, to be drawn sharp).
fn first_frame(path: &Path) -> Option<(egui::ColorImage, egui::TextureOptions)> {
    let img = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let pixel_art = w as usize <= PIXEL_ART_W;
    let mut img = img;
    if w > 480 {
        img = image::imageops::resize(&img, 480, (h * 480 / w).max(1), image::imageops::FilterType::Triangle);
    }
    let size = [img.width() as usize, img.height() as usize];
    let options = if pixel_art { egui::TextureOptions::NEAREST } else { egui::TextureOptions::LINEAR };
    Some((egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()), options))
}

/// A file's name as the list shows it: "twilight-forest.webp" is
/// "Twilight forest".
pub(crate) fn display_name(file: &str) -> String {
    let stem = Path::new(file).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let words = stem.replace(['-', '_'], " ");
    let mut c = words.trim().chars();
    match c.next() {
        Some(first) => first.to_uppercase().chain(c).collect(),
        None => file.to_string(),
    }
}

fn extension(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// A wallpaper file playing (`animation`).
pub(crate) struct Player {
    /// Its file's name in the folder.
    pub(crate) file: String,
    playing: animation::Player,
}

impl Player {
    pub(crate) fn new(file: &str) -> Player {
        let source = animation::Source::File(folder().join(file));
        Player { file: file.to_string(), playing: animation::Player::new(source, u32::MAX, PIXEL_ART_W) }
    }

    /// The frame to show now, and asks for the frame that shows the next.
    /// None until the first frame is decoded, and for good when the file
    /// can't be read (Home then shows the forest).
    pub(crate) fn frame(&mut self, ctx: &egui::Context) -> Option<&egui::TextureHandle> {
        self.playing.frame(ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_files() {
        assert_eq!(display_name("twilight-forest.webp"), "Twilight forest");
        assert_eq!(display_name("rainy_night cabins.gif"), "Rainy night cabins");
        assert_eq!(display_name("x.png"), "X");
    }
}
