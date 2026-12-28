//! Pictures that move: an animated GIF or WebP playing, looping, for Home's
//! wallpaper (`wallpaper`) and for those a conversation shows
//! (`images::show_file`).
//!
//! A `Player` decodes its frames on a thread of its own, two ahead of the
//! screen, and each is shown when its time comes, reusing one texture. While
//! it isn't drawn the thread waits on the full queue, doing nothing; it ends
//! with the player, or after a still picture's one frame.

use eframe::egui;
use image::{AnimationDecoder, ImageFormat};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::time::{Duration, Instant};

/// The shortest time a frame stays (a GIF may say 0).
const MIN_DELAY: Duration = Duration::from_millis(20);

/// Where a player's picture is.
pub(crate) enum Source {
    File(PathBuf),
    Data(Vec<u8>),
}

struct Frame {
    image: egui::ColorImage,
    delay: Duration,
}

/// A picture playing.
pub(crate) struct Player {
    frames: Receiver<Frame>,
    texture: Option<egui::TextureHandle>,
    /// Drawn pixelated when scaled up, when this wide or narrower (pixel art).
    pixel_art_w: usize,
    /// When the frame shown has been up long enough.
    next: Instant,
    /// No more frames will come (a still picture, or one that couldn't be read).
    done: bool,
}

impl Player {
    /// Plays `source`, its frames shrunk to `max_edge` on their longer side
    /// when larger.
    pub(crate) fn new(source: Source, max_edge: u32, pixel_art_w: usize) -> Player {
        let (tx, rx) = sync_channel(2);
        let _ = std::thread::Builder::new().name("animation".into()).spawn(move || {
            let data = match source {
                Source::File(path) => std::fs::read(path).unwrap_or_default(),
                Source::Data(data) => data,
            };
            decode(&data, max_edge, &tx);
        });
        Player { frames: rx, texture: None, pixel_art_w, next: Instant::now(), done: false }
    }

    /// The frame to show now, and asks for the frame that shows the next.
    /// None until the first frame is decoded, and for good when the picture
    /// can't be read (`failed`).
    pub(crate) fn frame(&mut self, ctx: &egui::Context) -> Option<&egui::TextureHandle> {
        let now = Instant::now();
        while !self.done && now >= self.next {
            match self.frames.try_recv() {
                Ok(f) => {
                    let options = if f.image.size[0] <= self.pixel_art_w { egui::TextureOptions::NEAREST } else { egui::TextureOptions::LINEAR };
                    match &mut self.texture {
                        Some(t) => t.set(f.image, options),
                        None => self.texture = Some(ctx.load_texture("animation", f.image, options)),
                    }
                    // Keeps to the file's timing; after a wait (it wasn't
                    // on screen) it starts again from now.
                    self.next = self.next.max(now - Duration::from_millis(250)) + f.delay;
                }
                Err(TryRecvError::Empty) => {
                    // The decoder is behind: look again shortly.
                    ctx.request_repaint_after(Duration::from_millis(10));
                    return self.texture.as_ref();
                }
                Err(TryRecvError::Disconnected) => self.done = true,
            }
        }
        if !self.done {
            ctx.request_repaint_after(self.next.saturating_duration_since(now));
        }
        self.texture.as_ref()
    }

    /// The picture can't be read: no frame came, and none will.
    pub(crate) fn failed(&self) -> bool {
        self.done && self.texture.is_none()
    }
}

/// Decodes `data`'s frames into `out`, over and over, until the player is
/// gone; a still picture's one frame, once.
fn decode(data: &[u8], max_edge: u32, out: &SyncSender<Frame>) {
    let format = image::guess_format(data).ok();
    loop {
        let mut sent = 0;
        let mut send = |mut rgba: image::RgbaImage, delay: Duration| {
            let (w, h) = rgba.dimensions();
            let long = w.max(h);
            if long > max_edge {
                let to = |v: u32| ((v as u64 * max_edge as u64 / long as u64) as u32).max(1);
                rgba = image::imageops::resize(&rgba, to(w), to(h), image::imageops::FilterType::Triangle);
            }
            let size = [rgba.width() as usize, rgba.height() as usize];
            let image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            sent += 1;
            out.send(Frame { image, delay: delay.max(MIN_DELAY) }).is_ok()
        };
        let frames = match format {
            Some(ImageFormat::Gif) => image::codecs::gif::GifDecoder::new(Cursor::new(data)).map(|d| Some(d.into_frames())),
            Some(ImageFormat::WebP) => image::codecs::webp::WebPDecoder::new(Cursor::new(data)).map(|d| d.has_animation().then(|| d.into_frames())),
            _ => Ok(None),
        };
        match frames {
            Ok(Some(frames)) => {
                for f in frames {
                    let Ok(f) = f else { break };
                    let (num, den) = f.delay().numer_denom_ms();
                    let delay = Duration::from_micros(num as u64 * 1000 / den.max(1) as u64);
                    if !send(f.into_buffer(), delay) {
                        return;
                    }
                }
            }
            Ok(None) => {
                if let Ok(img) = image::load_from_memory(data) {
                    send(img.to_rgba8(), Duration::ZERO);
                }
                return;
            }
            Err(_) => return,
        }
        // One frame (or none) is a still picture: nothing to loop.
        if sent <= 1 {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An animated GIF plays its frames in turn and loops, shrunk to what is
    /// asked; a still PNG gives one frame and the thread ends.
    #[test]
    fn frames_play_and_loop() {
        let mut gif = vec![];
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut gif);
            enc.set_repeat(image::codecs::gif::Repeat::Infinite).unwrap();
            for c in [[255u8, 0, 0, 255], [0, 0, 255, 255]] {
                let img = image::RgbaImage::from_pixel(8, 4, image::Rgba(c));
                enc.encode_frame(image::Frame::from_parts(img, 0, 0, image::Delay::from_numer_denom_ms(50, 1))).unwrap();
            }
        }
        let (tx, rx) = sync_channel(8);
        std::thread::spawn(move || decode(&gif, 4, &tx));
        let firsts: Vec<_> = (0..5).map(|_| rx.recv().unwrap()).map(|f| (f.image.size, f.image.pixels[0].r())).collect();
        assert_eq!(firsts, [255, 0, 255, 0, 255].map(|r| ([4, 2], r)));
        drop(rx);

        let mut png = Cursor::new(vec![]);
        image::RgbaImage::from_pixel(3, 3, image::Rgba([1, 2, 3, 255])).write_to(&mut png, ImageFormat::Png).unwrap();
        let (tx, rx) = sync_channel(8);
        decode(png.get_ref(), 100, &tx);
        drop(tx);
        assert_eq!(rx.iter().count(), 1);
    }
}
