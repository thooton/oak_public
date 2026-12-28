// Images: attachments for messages (pasted, dropped or picked), image files
// opened with READ, and drawing them in the UI. The API takes PNG, JPEG,
// GIF and WebP up to 5 MB, and scales anything over 1568 px on its long
// edge down itself (slower, same cost); OAK does that scaling up front, so
// a 4K screenshot isn't sent and stored at full size.

use crate::animation::{Player, Source};
use base64::Engine;
use eframe::egui::{self, ColorImage, TextureHandle, Ui};
use image::{DynamicImage, ImageFormat, imageops::FilterType};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

/// Longest edge the API uses without scaling.
const MAX_EDGE: u32 = 1568;
/// Leaves room under the API's 5 MB limit.
const MAX_BYTES: usize = 3_750_000;

/// An image ready to send: an Oak image block's media type and data.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub media_type: &'static str,
    pub data: String,
    pub width: u32,
    pub height: u32,
}

impl Image {
    /// The content block for a message or a tool result.
    pub fn block(&self) -> Value {
        crate::oak::image(self.media_type, &self.data)
    }
}

fn media_type(f: ImageFormat) -> Option<&'static str> {
    Some(match f {
        ImageFormat::Png => "image/png",
        ImageFormat::Jpeg => "image/jpeg",
        ImageFormat::Gif => "image/gif",
        ImageFormat::WebP => "image/webp",
        _ => return None,
    })
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Encodes a decoded image: PNG (lossless, right for screenshots), or JPEG
/// when the source was a JPEG or the PNG comes out too big.
fn encode(img: &DynamicImage, prefer_jpeg: bool) -> Result<Image, String> {
    let (width, height) = (img.width(), img.height());
    let jpeg = |img: &DynamicImage| -> Result<Vec<u8>, String> {
        let mut out = vec![];
        let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
        img.to_rgb8().write_with_encoder(enc).map_err(|e| e.to_string())?;
        Ok(out)
    };
    if !prefer_jpeg {
        let mut png = Cursor::new(vec![]);
        img.write_to(&mut png, ImageFormat::Png).map_err(|e| e.to_string())?;
        let png = png.into_inner();
        if png.len() <= MAX_BYTES {
            return Ok(Image { media_type: "image/png", data: b64(&png), width, height });
        }
    }
    Ok(Image { media_type: "image/jpeg", data: b64(&jpeg(img)?), width, height })
}

/// A picture Oak drew itself (a sheet of thumbnails), as a JPEG: far
/// smaller than a PNG of photographs.
pub fn encode_jpeg(img: &DynamicImage) -> Result<Image, String> {
    encode(img, true)
}

/// Dimensions `from_bytes` / `shrink` scales an image of `(w, h)` to (longest edge ≤ `MAX_EDGE`).
pub(crate) fn scaled_size(w: u32, h: u32) -> (u32, u32) {
    if w.max(h) <= MAX_EDGE {
        return (w, h);
    }
    let scale = MAX_EDGE as f64 / w.max(h) as f64;
    (((w as f64 * scale).round() as u32).max(1), ((h as f64 * scale).round() as u32).max(1))
}

fn shrink(img: DynamicImage) -> DynamicImage {
    let (w, h) = (img.width(), img.height());
    let (nw, nh) = scaled_size(w, h);
    if (nw, nh) == (w, h) {
        return img;
    }
    img.resize(nw, nh, FilterType::Lanczos3)
}

/// An image file's bytes, ready to send. Kept as they are when the API
/// takes them as they are; otherwise scaled down and re-encoded.
pub fn from_bytes(bytes: &[u8]) -> Result<Image, String> {
    let format = image::guess_format(bytes).map_err(|_| "not an image Oak can read".to_string())?;
    let img = image::load_from_memory_with_format(bytes, format).map_err(|e| format!("couldn't read the image: {e}"))?;
    if let Some(mt) = media_type(format)
        && img.width().max(img.height()) <= MAX_EDGE
        && bytes.len() <= MAX_BYTES
    {
        return Ok(Image { media_type: mt, data: b64(bytes), width: img.width(), height: img.height() });
    }
    encode(&shrink(img), format == ImageFormat::Jpeg)
}

/// A pasted image (from the clipboard, already decoded).
pub fn from_color_image(c: &ColorImage) -> Result<Image, String> {
    let [w, h] = c.size;
    let rgba = image::RgbaImage::from_raw(w as u32, h as u32, c.as_raw().to_vec()).ok_or("bad image data")?;
    encode(&shrink(DynamicImage::ImageRgba8(rgba)), false)
}

pub fn is_image_path(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp"))
}

/// READ on an image file: the image itself, for the model to look at.
pub fn read_for_model(path: &Path) -> Result<Vec<Value>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let img = from_bytes(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let note = format!("Image {} ({}x{} as sent, {} bytes on disk)", path.display(), img.width, img.height, bytes.len());
    Ok(vec![json!({"type": "text", "text": note}), img.block()])
}

// ---------------------------------------------------------------- drawing

/// How long a texture is kept after it was last drawn. Opening a
/// conversation measures every part of it, pictures too, so only their
/// sizes are read then; the pixels are decoded once one is on screen, and
/// let go again once it hasn't been for this long.
const KEEP_UNSEEN: f64 = 60.0;

/// An image block's size in pixels (None: it can't be read), and its
/// texture while it is being drawn.
struct Cached {
    size: Option<[usize; 2]>,
    tex: Option<TextureHandle>,
    /// When it was last drawn (egui's time, in seconds).
    used: f64,
}

thread_local! {
    /// By the block's `key`.
    static CACHE: RefCell<HashMap<u64, Cached>> = RefCell::new(HashMap::new());
}

/// The cache key of an image block: its data's hash, or its file's name's
/// (`blobs`: a file is named after what it holds).
fn key(block: &Value) -> u64 {
    match block["data"].as_str() {
        Some(d) => crate::hash_of(d),
        None => crate::hash_of(&("file", block["blob"].as_str().unwrap_or(""))),
    }
}

/// The size of the image in a block: as its file's reference has it, or
/// from its header.
fn read_size(block: &Value) -> Option<[usize; 2]> {
    if let Some([w, h]) = block["_oak_size"].as_array().map(|s| s.iter().map(|v| v.as_u64().unwrap_or(0) as usize).collect::<Vec<_>>()).and_then(|s| <[usize; 2]>::try_from(s).ok())
        && w > 0
        && h > 0
    {
        return Some([w, h]);
    }
    let bytes = crate::blobs::bytes_of(block)?;
    let (w, h) = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok()?;
    Some([w as usize, h as usize])
}

fn decode(ctx: &egui::Context, key: u64, block: &Value) -> Option<TextureHandle> {
    let bytes = crate::blobs::bytes_of(block)?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color = ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture(format!("image-{key}"), color, egui::TextureOptions::LINEAR))
}

/// The size of the image in `block` (hashed to `key`), read once.
fn size(key: u64, block: &Value) -> Option<[usize; 2]> {
    CACHE.with(|c| c.borrow_mut().entry(key).or_insert_with(|| Cached { size: read_size(block), tex: None, used: 0.0 }).size)
}

/// The texture of the image in `block` (hashed to `key`), decoded the
/// first time it is drawn (None if it can't be).
fn texture(ctx: &egui::Context, key: u64, block: &Value) -> Option<TextureHandle> {
    let now = ctx.input(|i| i.time);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let e = c.entry(key).or_insert_with(|| Cached { size: read_size(block), tex: None, used: now });
        e.used = now;
        if e.tex.is_none() && e.size.is_some() {
            e.tex = decode(ctx, key, block);
            // What can't be decoded isn't shown, whatever its header says.
            e.size = e.tex.as_ref().map(|t| t.size());
        }
        e.tex.clone()
    })
}

thread_local! {
    /// A clear pixel, drawn in place of a picture that isn't on screen.
    static CLEAR: RefCell<Option<TextureHandle>> = const { RefCell::new(None) };
}

fn placeholder(ctx: &egui::Context) -> TextureHandle {
    CLEAR.with(|c| c.borrow_mut().get_or_insert_with(|| ctx.load_texture("image-placeholder", ColorImage::filled([1, 1], egui::Color32::TRANSPARENT), egui::TextureOptions::LINEAR)).clone())
}

/// Lets go of the textures not drawn for `KEEP_UNSEEN` (their sizes stay),
/// and asks for a frame when the next one is due, so a picture left behind
/// while Oak is idle isn't held until the user next touches it. Called
/// every frame.
pub fn forget_unseen(ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    let mut next: Option<f64> = None;
    CACHE.with(|c| {
        for e in c.borrow_mut().values_mut() {
            if e.tex.is_none() {
                continue;
            }
            let at = e.used + KEEP_UNSEEN;
            if at <= now {
                e.tex = None;
            } else {
                next = Some(next.map_or(at, |n: f64| n.min(at)));
            }
        }
    });
    MOVING.with_borrow_mut(|m| {
        for e in m.values_mut().filter(|e| e.player.is_some()) {
            let at = e.used + KEEP_UNSEEN;
            if at <= now {
                e.player = None;
            } else {
                next = Some(next.map_or(at, |n: f64| n.min(at)));
            }
        }
    });
    if let Some(at) = next {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(at - now));
    }
}

/// Stands in for a picture that isn't on screen, so the minimap still draws
/// one there.
pub(crate) fn paint_placeholder(ui: &Ui, rect: egui::Rect) {
    egui::Image::new(&placeholder(ui.ctx())).paint_at(ui, rect);
}

/// A picture of a shown file that may move (`show_file`).
struct Moving {
    size: Option<[usize; 2]>,
    player: Option<Player>,
    /// When it was last drawn, as `Cached::used`.
    used: f64,
}

thread_local! {
    /// By the key `show_file` is given.
    static MOVING: RefCell<HashMap<u64, Moving>> = RefCell::new(HashMap::new());
}

/// Draws the image of a file DISPLAY shows (`tools::display`), as `show`
/// does; an animated GIF or WebP plays. One small enough to be kept whole
/// plays from the conversation; of a larger one the conversation has only a
/// still, shown when the file is gone. `key` tells it from every other.
pub fn show_file(ui: &mut Ui, key: u64, file: &Value, max_h: f32) -> Option<egui::Response> {
    let block = &file["image"];
    let path = Path::new(file["path"].as_str().unwrap_or(""));
    let may_move = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif") || e.eq_ignore_ascii_case("webp"));
    let whole = matches!(block["media_type"].as_str(), Some("image/gif" | "image/webp"));
    if !whole && !may_move(path) {
        return show(ui, block, max_h);
    }
    let size = MOVING.with_borrow_mut(|m| m.entry(key).or_insert_with(|| Moving { size: read_size(block), player: None, used: 0.0 }).size);
    let Some(size) = size else { return show(ui, block, max_h) };
    let playing = |ctx: &egui::Context| {
        MOVING.with_borrow_mut(|m| {
            let m = m.get_mut(&key)?;
            m.used = ctx.input(|i| i.time);
            let player = m.player.get_or_insert_with(|| {
                let source = if whole { Source::Data(crate::blobs::bytes_of(block).unwrap_or_default()) } else { Source::File(path.to_path_buf()) };
                Player::new(source, MAX_EDGE, 0)
            });
            let tex = player.frame(ctx).cloned();
            Some((tex, player.failed()))
        })
    };
    let mut failed = false;
    let (rect, resp, seen) = place(ui, size, max_h);
    if seen || resp.clicked() {
        match playing(ui.ctx()) {
            Some((Some(tex), _)) => {
                egui::Image::new(&tex).paint_at(ui, rect);
                if resp.clicked() {
                    open_viewer(ui.ctx(), block, tex, Some(path));
                }
            }
            Some((None, false)) => {}
            _ => failed = true,
        }
    } else {
        paint_placeholder(ui, rect);
    }
    if failed && let Some(tex) = texture(ui.ctx(), self::key(block), block) {
        egui::Image::new(&tex).paint_at(ui, rect);
        if resp.clicked() {
            open_viewer(ui.ctx(), block, tex, None);
        }
    }
    Some(hint(resp, size))
}

/// Room for a picture of `size` at most `max_h` tall (and as wide as there
/// is), and whether it is on screen.
fn place(ui: &mut Ui, size: [usize; 2], max_h: f32) -> (egui::Rect, egui::Response, bool) {
    let [w, h] = size.map(|v| v as f32);
    let scale = (max_h / h).min(ui.available_width() / w).min(1.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w * scale, h * scale), egui::Sense::click());
    let seen = ui.is_rect_visible(rect) && ui.ctx().content_rect().intersects(rect);
    (rect, resp, seen)
}

/// What the pointer over a picture says.
fn hint(resp: egui::Response, [w, h]: [usize; 2]) -> egui::Response {
    resp.on_hover_text(format!("{w}×{h}, click to view")).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Draws an image block at most `max_h` tall (and as wide as there is
/// room). Clicking it opens it in the in-app viewer (`viewer`). Its pixels
/// are only decoded when it is on screen.
pub fn show(ui: &mut Ui, block: &Value, max_h: f32) -> Option<egui::Response> {
    let key = key(block);
    let Some(size) = size(key, block) else {
        ui.label(egui::RichText::new("[image that couldn't be shown]").small());
        return None;
    };
    let (rect, resp, seen) = place(ui, size, max_h);
    if (seen || resp.clicked())
        && let Some(tex) = texture(ui.ctx(), key, block)
    {
        egui::Image::new(&tex).paint_at(ui, rect);
        if resp.clicked() {
            open_viewer(ui.ctx(), block, tex, None);
        }
    } else if !seen {
        // Off screen (measured for the list, or clipped): a clear stand-in
        // in its place, so the minimap still draws a picture there.
        paint_placeholder(ui, rect);
    }
    Some(hint(resp, size))
}

// ------------------------------------------------------------ the viewer
//
// A clicked image opens over everything, in a frame well inside the
// window, with the rest dimmed. Zooming works as the Zoom mods of
// Geometry Dash do it: each wheel notch scales by 1.1 around the pointer
// (the image point under it stays put), never below the fitted size, and
// the view is clamped so the image always fills the frame. The frame
// itself never changes size: zooming happens inside it. Dragging with the
// right mouse button pans.

/// The open viewer: the image, how far it is zoomed (1 = fitted to the
/// frame) and where its center is, relative to the frame's center.
#[derive(Clone)]
struct Viewer {
    tex: TextureHandle,
    block: Value,
    /// Its file, when what is shown is that and not the block (`show_file`).
    path: Option<PathBuf>,
    zoom: f32,
    offset: egui::Vec2,
}

fn viewer_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("image-viewer", ctx.viewport_id()))
}

/// The scale step of one wheel notch, as in the Zoom mod.
const ZOOM_STEP: f32 = 1.1;
/// A wheel notch, in points of scroll (egui's line scroll speed).
const NOTCH: f32 = 40.0;

/// The closest zoom: one image pixel at most this many screen pixels.
const MAX_PIXEL: f32 = 32.0;
/// How far a click (or, zooming with the wheel, a double click) zooms in.
const CLICK_ZOOM: f32 = 2.5;

/// How the viewer zooms (Settings, IMAGE ZOOM).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomMode {
    /// The wheel zooms around the pointer (the Zoom mod's way).
    Scroll,
    /// A left click zooms in a set step, the next back out; a left drag
    /// pans (Claude Code's way).
    Click,
}

fn open_viewer(ctx: &egui::Context, block: &Value, tex: TextureHandle, path: Option<&Path>) {
    let id = viewer_id(ctx);
    ctx.data_mut(|d| d.insert_temp(id, Viewer { tex, block: block.clone(), path: path.map(Path::to_path_buf), zoom: 1.0, offset: egui::Vec2::ZERO }));
}

/// Keeps the zoomed image covering the frame (no empty edges).
fn clamp_offset(offset: egui::Vec2, frame: egui::Vec2, zoom: f32) -> egui::Vec2 {
    let limit = (frame * zoom - frame) * 0.5;
    egui::vec2(offset.x.clamp(-limit.x, limit.x), offset.y.clamp(-limit.y, limit.y))
}

/// Zooms by `factor` around `anchor` (relative to the frame's center), so
/// the image point under it stays where it is; the zoom stays within
/// 1..=`max`. Returns the new zoom and offset.
fn zoom_at(zoom: f32, offset: egui::Vec2, anchor: egui::Vec2, factor: f32, max: f32, frame: egui::Vec2) -> (f32, egui::Vec2) {
    let new = (zoom * factor).clamp(1.0, max.max(1.0));
    let offset = anchor + (offset - anchor) * (new / zoom);
    (new, clamp_offset(offset, frame, new))
}

/// The viewer's colors, from the app's theme.
pub struct ViewerStyle {
    pub ink: egui::Color32,
    pub ink3: egui::Color32,
    pub line: egui::Color32,
    pub panel: egui::Color32,
}

/// Draws the viewer when an image is open, over everything below `top`
/// (the window's title bar stays usable). Escape, the X or a click beside
/// the image closes it. Call it before the rest of the frame's UI, so it
/// gets the Escape key first.
pub fn viewer(ctx: &egui::Context, top: f32, style: &ViewerStyle, mode: ZoomMode) {
    let id = viewer_id(ctx);
    let Some(mut v) = ctx.data(|d| d.get_temp::<Viewer>(id)) else { return };
    let mut close = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    let screen = ctx.content_rect();
    let area = egui::Rect::from_min_max(egui::pos2(screen.left(), screen.top() + top), screen.max);
    let ppp = ctx.pixels_per_point();
    let [iw, ih] = v.tex.size().map(|s| s as f32);
    let margin = egui::vec2((area.width() * 0.08).max(48.0), (area.height() * 0.08).max(48.0));
    let mut room = area.shrink2(margin);
    room.max.y -= 24.0; // room for the caption
    let native = egui::vec2(iw, ih) / ppp;
    let frame = egui::Rect::from_center_size(room.center(), native * (room.width() / native.x).min(room.height() / native.y).clamp(0.0, 1.0));
    let max_zoom = MAX_PIXEL * iw / (frame.width() * ppp);
    egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(area.min).show(ctx, |ui| {
        let (rect, resp) = ui.allocate_exact_size(area.size(), egui::Sense::click_and_drag());
        let p = ui.painter();
        p.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(200));
        close |= v.steer(ui, &resp, frame, max_zoom, mode);
        p.rect_filled(frame, 0.0, style.panel);
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        p.with_clip_rect(frame).image(v.tex.id(), egui::Rect::from_center_size(frame.center() + v.offset, frame.size() * v.zoom), uv, egui::Color32::WHITE);
        p.rect_stroke(frame, 0.0, egui::Stroke::new(1.0, style.line), egui::StrokeKind::Outside);
        let how = match mode {
            ZoomMode::Scroll => "scroll to zoom, right-drag to pan, double-click to zoom",
            ZoomMode::Click => "click to zoom, drag to pan",
        };
        let caption = format!("{}×{}, {:.0}%, {how}", iw as u32, ih as u32, frame.width() * v.zoom / iw * ppp * 100.0);
        caption_row(ui, frame, caption, style, &v.block, v.path.as_deref());
        close |= close_button(ui, rect, style);
    });
    ctx.data_mut(|d| {
        if close {
            d.remove::<Viewer>(id);
        } else {
            d.insert_temp(id, v);
        }
    });
}

impl Viewer {
    /// Zooms and pans the image shown in `frame` as the pointer says
    /// (`resp` is the whole viewer's), setting the cursor to match. True
    /// when a click beside the image asks to close.
    fn steer(&mut self, ui: &Ui, resp: &egui::Response, frame: egui::Rect, max_zoom: f32, mode: ZoomMode) -> bool {
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let over_image = pointer.is_some_and(|p| frame.contains(p));
        if mode == ZoomMode::Scroll {
            // Zoom with the wheel (or a pinch / Ctrl+wheel) around the pointer.
            let factor = wheel_factor(ui);
            if factor != 1.0 {
                let at = pointer.map(|p| frame.clamp(p)).unwrap_or(frame.center());
                (self.zoom, self.offset) = zoom_at(self.zoom, self.offset, at - frame.center(), factor, max_zoom, frame.size());
            }
        }
        // Pan 1:1 with the pointer: with the right mouse button when the
        // wheel zooms; when clicks do, as in Claude Code, everything is the
        // left one (a drag pans, a click without one toggles the zoom).
        let pan_button = match mode {
            ZoomMode::Scroll => egui::PointerButton::Secondary,
            ZoomMode::Click => egui::PointerButton::Primary,
        };
        if resp.dragged_by(pan_button) {
            self.offset = clamp_offset(self.offset + resp.drag_delta(), frame.size(), self.zoom);
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if over_image && mode == ZoomMode::Click {
            ui.ctx().set_cursor_icon(if self.zoom > 1.0 { egui::CursorIcon::ZoomOut } else { egui::CursorIcon::ZoomIn });
        } else if over_image && self.zoom > 1.0 {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        let on_image = resp.interact_pointer_pos().is_some_and(|p| frame.contains(p));
        let toggle = match mode {
            // A click on the image zooms in a set step there, the next back out.
            ZoomMode::Click => resp.clicked() && on_image,
            // A double click on the image zooms in there, or back out.
            ZoomMode::Scroll => resp.double_clicked() && on_image,
        };
        if !toggle {
            return resp.clicked() && !on_image;
        }
        let anchor = resp.interact_pointer_pos().unwrap() - frame.center();
        let factor = if self.zoom > 1.0 { 1.0 / self.zoom } else { CLICK_ZOOM };
        (self.zoom, self.offset) = zoom_at(self.zoom, self.offset, anchor, factor, max_zoom, frame.size());
        false
    }
}

/// This frame's wheel notches and pinch as a zoom factor (Ctrl+wheel is
/// egui's own zoom, so it comes in as the pinch).
fn wheel_factor(ui: &Ui) -> f32 {
    let (notches, pinch) = ui.input(|i| (i.raw.events.iter().map(|e| match e {
        egui::Event::MouseWheel { unit, delta, modifiers, .. } if !modifiers.command => match unit {
            egui::MouseWheelUnit::Line => delta.y,
            egui::MouseWheelUnit::Point => delta.y / NOTCH,
            egui::MouseWheelUnit::Page => delta.y * 3.0,
        },
        _ => 0.0,
    }).sum::<f32>(), i.zoom_delta()));
    ZOOM_STEP.powf(notches) * pinch
}

/// The caption under the image in `frame` (size, zoom and how to use
/// it), and the button opening the image in the system viewer.
fn caption_row(ui: &Ui, frame: egui::Rect, caption: String, style: &ViewerStyle, block: &Value, path: Option<&Path>) {
    let p = ui.painter();
    let font = egui::FontId::proportional(12.0);
    let y = frame.bottom() + 16.0;
    p.text(egui::pos2(frame.left(), y), egui::Align2::LEFT_CENTER, caption, font.clone(), style.ink3);
    let ext = p.layout_no_wrap("Open externally".into(), font.clone(), style.ink3);
    let ext_rect = egui::Rect::from_min_size(egui::pos2(frame.right() - ext.size().x, y - ext.size().y / 2.0), ext.size());
    let ext_resp = ui.interact(ext_rect, viewer_id(ui.ctx()).with("external"), egui::Sense::click());
    let ext_color = if ext_resp.hovered() { style.ink } else { style.ink3 };
    p.text(ext_rect.left_center(), egui::Align2::LEFT_CENTER, "Open externally", font, ext_color);
    if ext_resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ext_resp.on_hover_text("Open in image viewer").clicked() {
        match path.filter(|p| p.exists()) {
            Some(p) => drop(open::that(p)),
            None => open_externally(block),
        }
    }
}

/// The X in the corner of `rect`; true when clicked.
fn close_button(ui: &Ui, rect: egui::Rect, style: &ViewerStyle) -> bool {
    let p = ui.painter();
    let x_rect = egui::Rect::from_center_size(egui::pos2(rect.right() - 32.0, rect.top() + 32.0), egui::vec2(36.0, 36.0));
    let x_resp = ui.interact(x_rect, viewer_id(ui.ctx()).with("close"), egui::Sense::click());
    let lit = x_resp.hovered();
    p.circle_filled(x_rect.center(), 18.0, if lit { egui::Color32::from_white_alpha(40) } else { egui::Color32::from_white_alpha(16) });
    let (c, s) = (x_rect.center(), 6.5);
    let stroke = egui::Stroke::new(1.8, if lit { style.ink } else { style.ink3.gamma_multiply(1.4) });
    p.line_segment([c + egui::vec2(-s, -s), c + egui::vec2(s, s)], stroke);
    p.line_segment([c + egui::vec2(-s, s), c + egui::vec2(s, -s)], stroke);
    if lit {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    x_resp.on_hover_text("Close (Esc)").clicked()
}

/// Writes the image to a temp file and opens it with the default viewer.
fn open_externally(block: &Value) {
    let Some(bytes) = crate::blobs::bytes_of(block) else { return };
    let ext = ext_of(block);
    let path = crate::temp_dir().join(format!("oak-image-{:x}.{ext}", crate::hash_of(&bytes)));
    if std::fs::write(&path, &bytes).is_ok() {
        let _ = open::that(&path);
    }
}

/// An image block's file extension, by its media type.
fn ext_of(block: &Value) -> &'static str {
    match block["media_type"].as_str() {
        Some("image/jpeg") => "jpg",
        Some("image/gif") => "gif",
        Some("image/webp") => "webp",
        _ => "png",
    }
}

// ---------------------------------------------------------------- copies
//
// Each image the user sends in a message is also written to a file in
// `image-temp/` under Oak's data folder, and the model is told its path in a
// text block right after the image (marked `COPY_KEY`), so it can copy the
// picture into its work. The file is deleted a minute after it was written;
// a sweep at start deletes those a closed Oak left behind.

/// Marks the text block that tells the model where an image's copy is
/// (its value: the copy's file name).
pub const COPY_KEY: &str = "_oak_image_copy";
/// How long a copy is kept.
const COPY_LIFE: std::time::Duration = std::time::Duration::from_secs(60);

fn copies_dir() -> std::path::PathBuf {
    crate::store::dir().join("image-temp")
}

/// Whether `b` is the note about an image's copy (`with_copies`).
pub fn is_copy_note(b: &Value) -> bool {
    b.get(COPY_KEY).is_some()
}

/// A user message's attachments as they go into the conversation: each
/// image followed by a note with the path of a copy of it, deleted a minute
/// later. Notes already there (a reverted message sent again) are replaced.
pub fn with_copies(blocks: Vec<Value>) -> Vec<Value> {
    if !blocks.iter().any(|b| b["type"] == "image" || is_copy_note(b)) {
        return blocks;
    }
    with_copies_in(&copies_dir(), blocks, COPY_LIFE)
}

fn with_copies_in(dir: &Path, blocks: Vec<Value>, life: std::time::Duration) -> Vec<Value> {
    let mut out = Vec::with_capacity(blocks.len() * 2);
    for b in blocks {
        if is_copy_note(&b) {
            continue;
        }
        let copy = (b["type"] == "image").then(|| save_copy(dir, &b, life));
        out.push(b);
        match copy {
            Some(Ok(path)) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let mut note = crate::oak::text(&format!(
                    "[image saved at {}, deleted in {}: copy it to your scratchpad to keep it]",
                    path.display(),
                    life_text(life)
                ));
                note[COPY_KEY] = json!(name);
                out.push(note);
            }
            Some(Err(e)) => eprintln!("oak: couldn't save a copy of an image: {e}"),
            None => {}
        }
    }
    out
}

fn life_text(life: std::time::Duration) -> String {
    match life.as_secs() {
        60 => "1 minute".into(),
        s if s >= 60 && s % 60 == 0 => format!("{} minutes", s / 60),
        s => format!("{s} seconds"),
    }
}

/// Writes an image block's bytes to a new file in `dir`, deleted after `life`.
fn save_copy(dir: &Path, b: &Value, life: std::time::Duration) -> Result<std::path::PathBuf, String> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let bytes = crate::blobs::bytes_of(b).ok_or("its data couldn't be read")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let name = format!(
        "image-{}-{}-{}.{}",
        crate::api::now_ms(),
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed),
        ext_of(b)
    );
    let path = dir.join(name);
    std::fs::write(&path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let gone = path.clone();
    std::thread::spawn(move || {
        std::thread::sleep(life);
        let _ = std::fs::remove_file(gone);
    });
    Ok(path)
}

/// Deletes the copies a closed Oak left behind (older than their life), in
/// the background.
pub fn sweep_copies() {
    std::thread::spawn(|| sweep_in(&copies_dir(), COPY_LIFE));
}

fn sweep_in(dir: &Path, life: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let stale = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_none_or(|age| age >= life);
        if stale && e.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = DynamicImage::ImageRgba8(image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x % 256) as u8, (y % 256) as u8, 90, 255])));
        let mut out = Cursor::new(vec![]);
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn big_images_are_scaled_to_the_api_size() {
        let img = from_bytes(&png(3840, 2160)).unwrap();
        assert_eq!((img.width, img.height), (1568, 882));
        let pasted = ColorImage::from_rgba_unmultiplied([2000, 1000], &vec![200u8; 2000 * 1000 * 4]);
        let img = from_color_image(&pasted).unwrap();
        assert_eq!((img.media_type, img.width, img.height), ("image/png", 1568, 784));
    }

    #[test]
    fn image_copies_are_saved_noted_and_deleted() {
        let dir = crate::temp_dir().join(format!("oak-copies-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let life = std::time::Duration::from_millis(300);
        let img = from_bytes(&png(4, 4)).unwrap().block();
        let old_note = json!({"type": "text", "text": "old", COPY_KEY: "x.png"});
        let blocks = vec![img.clone(), old_note, crate::oak::text("hi")];
        let out = with_copies_in(&dir, blocks, life);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0], img);
        assert!(is_copy_note(&out[1]) && out[2]["text"] == "hi");
        let text = out[1]["text"].as_str().unwrap();
        assert!(text.ends_with("deleted in 0 seconds: copy it to your scratchpad to keep it]"), "{text}");
        let path = dir.join(out[1][COPY_KEY].as_str().unwrap());
        assert!(text.contains(&path.display().to_string()));
        assert_eq!(std::fs::read(&path).unwrap(), crate::blobs::bytes_of(&img).unwrap());
        std::thread::sleep(life * 3);
        assert!(!path.exists());
        // The sweep deletes what is older than the life, and keeps the rest.
        std::fs::write(dir.join("stale.png"), b"x").unwrap();
        std::thread::sleep(life * 2);
        std::fs::write(dir.join("fresh.png"), b"x").unwrap();
        sweep_in(&dir, life);
        assert!(!dir.join("stale.png").exists() && dir.join("fresh.png").exists());
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(life_text(COPY_LIFE), "1 minute");
    }

    /// A picture not drawn for `KEEP_UNSEEN` is let go, and egui is asked
    /// for a frame when it is due (so it goes while Oak is idle too).
    #[test]
    fn unseen_pictures_are_let_go_and_egui_is_woken_for_it() {
        let ctx = egui::Context::default();
        let block = from_bytes(&png(8, 8)).unwrap().block();
        let held = || CACHE.with(|c| c.borrow().values().filter(|e| e.tex.is_some()).count());
        let mut time = 0.0;
        let mut frame = |show_it: bool, dt: f64| {
            time += dt;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))),
                time: Some(time),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                if show_it {
                    show(ui, &block, 100.0);
                }
                forget_unseen(ui.ctx());
            });
            out.textures_delta.clear();
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        frame(false, 0.5); // (the first frames settle fonts and layout)
        frame(true, 0.5);
        assert_eq!(held(), 1, "drawn once");
        let delay = frame(false, 1.0);
        assert!(
            delay > std::time::Duration::from_secs(30) && delay <= std::time::Duration::from_secs(KEEP_UNSEEN as u64),
            "a frame is asked for when the texture is due: {delay:?}"
        );
        frame(false, KEEP_UNSEEN - 2.0);
        assert_eq!(held(), 1, "kept until KEEP_UNSEEN after it was last drawn");
        frame(false, 2.0);
        assert_eq!(held(), 0, "let go once not drawn for KEEP_UNSEEN");
    }
}
