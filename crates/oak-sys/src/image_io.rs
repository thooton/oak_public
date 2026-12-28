//! Headless image decoding, scaling, and JSON content-block encoding.

use base64::Engine;
use image::{DynamicImage, ImageFormat, imageops::FilterType};
use serde_json::{Value, json};
use std::io::Cursor;
use std::path::Path;

/// Longest edge the API uses without scaling.
pub const MAX_EDGE: u32 = 1568;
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
        json!({"type": "image", "media_type": self.media_type, "data": self.data})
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
pub fn encode(img: &DynamicImage, prefer_jpeg: bool) -> Result<Image, String> {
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

/// A picture Oak drew itself (a sheet of thumbnails), as a JPEG.
pub fn encode_jpeg(img: &DynamicImage) -> Result<Image, String> {
    encode(img, true)
}

/// Dimensions `from_bytes` / `shrink` scales an image of `(w, h)` to (longest edge <= `MAX_EDGE`).
pub fn scaled_size(w: u32, h: u32) -> (u32, u32) {
    if w.max(h) <= MAX_EDGE {
        return (w, h);
    }
    let scale = MAX_EDGE as f64 / w.max(h) as f64;
    (
        ((w as f64 * scale).round() as u32).max(1),
        ((h as f64 * scale).round() as u32).max(1),
    )
}

pub fn shrink(img: DynamicImage) -> DynamicImage {
    let (w, h) = (img.width(), img.height());
    let (nw, nh) = scaled_size(w, h);
    if (nw, nh) == (w, h) {
        return img;
    }
    img.resize(nw, nh, FilterType::Lanczos3)
}

/// An image file's bytes, ready to send.
pub fn from_bytes(bytes: &[u8]) -> Result<Image, String> {
    let format = image::guess_format(bytes).map_err(|_| "not an image Oak can read".to_string())?;
    let img = image::load_from_memory_with_format(bytes, format)
        .map_err(|e| format!("couldn't read the image: {e}"))?;
    if let Some(mt) = media_type(format)
        && img.width().max(img.height()) <= MAX_EDGE
        && bytes.len() <= MAX_BYTES
    {
        return Ok(Image { media_type: mt, data: b64(bytes), width: img.width(), height: img.height() });
    }
    encode(&shrink(img), format == ImageFormat::Jpeg)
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
    let note = format!(
        "Image {} ({}x{} as sent, {} bytes on disk)",
        path.display(),
        img.width,
        img.height,
        bytes.len()
    );
    Ok(vec![json!({"type": "text", "text": note}), img.block()])
}
