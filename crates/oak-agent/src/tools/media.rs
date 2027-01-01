//! Multimodal file reading for `READ`: PDF text extraction, Antigravity
//! audio transcription/sound description, and video timestamped contact sheets.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use image::{DynamicImage, Rgba, RgbaImage, imageops::FilterType};
use serde_json::{Value, json};
use std::path::Path;
use std::process::{Command, Stdio};

const AUDIO_EXTENSIONS: [&str; 8] = ["mp3", "wav", "ogg", "m4a", "flac", "opus", "aac", "wma"];
/// Maximum raw audio bytes sent directly without transcoding.
const MAX_RAW_AUDIO: usize = 16 * 1024 * 1024;
/// Default audio window length in seconds (5 minutes).
const DEFAULT_AUDIO_WINDOW: f64 = 300.0;
const MAX_AUDIO_WINDOW: f64 = 1800.0;
const DEFAULT_VIDEO_FRAMES: usize = 12;
const MAX_VIDEO_FRAMES: usize = 24;

pub fn is_audio_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

fn audio_mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "wma" => "audio/x-ms-wma",
        _ => "audio/mpeg",
    }
}

pub fn read_pdf(path: &Path, input: &Value, max_bytes: usize) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let pages = oak_sys::pdf::extract_pages(&bytes)?;
    let offset = input["offset"].as_u64().unwrap_or(1).max(1) as usize;
    let limit = input["limit"].as_u64().unwrap_or(20).max(1) as usize;
    oak_sys::pdf::format_pages(&pages, offset, limit, max_bytes)
}

/// Whether nothing at all is heard in `[start, start + dur]` of a file
/// (false when ffmpeg can't say): the models make up sounds, and even
/// lyrics, for a silent clip.
fn silent(path: &Path, start: f64, dur: f64) -> bool {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-nostdin", "-ss", &format!("{start:.3}"), "-t", &format!("{dur:.3}"), "-i"]).arg(path).args(["-vn", "-af", "volumedetect", "-f", "null", "-"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let Ok(out) = cmd.output() else { return false };
    String::from_utf8_lossy(&out.stderr).lines().find_map(|l| l.split_once("max_volume:")?.1.trim().trim_end_matches("dB").trim().parse::<f64>().ok()).is_some_and(|peak| peak < -70.0)
}

/// How much of a file (seconds) is listened to before and after a part of it.
const LEAD_IN: f64 = 5.0;
const LEAD_OUT: f64 = 2.0;

const SILENT: &str = "(silence: nothing is heard in it)";

/// What is heard in a clip that starts `start` seconds into its file, and
/// who heard it: the words from AI Studio and the sounds from Antigravity,
/// at the same time; all of it from Antigravity without an AI Studio key, or
/// when AI Studio fails. `cut`: the file, and how long a part of it the clip
/// is, when it isn't all of it.
fn hear(mime: &str, bytes: &[u8], start: f64, cut: Option<(&Path, f64)>, note: Option<&str>) -> Result<(String, String), String> {
    use crate::antigravity::side;
    let mut failed = None;
    if crate::aistudio::on() {
        let (words, sounds) = std::thread::scope(|s| {
            let sounds = s.spawn(|| side::describe_sounds(mime, bytes, start));
            // What a cut runs through is misheard, so the words are taken
            // from a clip with some more on both sides.
            let wider = cut.and_then(|(path, len)| {
                let from = (start - LEAD_IN).max(0.0);
                let clip = ffmpeg_audio_slice(path, from, start - from + len + LEAD_OUT).ok()?;
                Some((clip, from, (start, start + len)))
            });
            let words = match &wider {
                Some((clip, from, within)) => crate::aistudio::transcribe("audio/mpeg", clip, *from, Some(*within)),
                None => crate::aistudio::transcribe(mime, bytes, start, None),
            };
            (words, sounds.join().unwrap_or_else(|_| Err("it failed".into())))
        });
        match words {
            Ok(words) => {
                let words = if words.is_empty() { "(none heard)" } else { &words };
                let (sounds, by) = match sounds {
                    Ok((text, by)) => (text, if by == "AI Studio" { by.to_string() } else { format!("AI Studio and {by}") }),
                    Err(e) => (format!("(unavailable: {e})"), "AI Studio".into()),
                };
                return Ok((format!("Words spoken or sung:\n{words}\n\nOther sounds:\n{sounds}"), by));
            }
            Err(e) => failed = Some(e),
        }
    }
    match (side::describe_audio(mime, bytes, start, note), failed) {
        (Ok(text), None) => Ok((text, "Antigravity".into())),
        (Ok(text), Some(e)) => Ok((text, format!("Antigravity, as AI Studio failed: {e}"))),
        (Err(e), None) => Err(e),
        (Err(e), Some(first)) => Err(format!("AI Studio: {first}; Antigravity: {e}")),
    }
}

pub fn read_audio(path: &Path, input: &Value) -> Result<String, String> {
    if !path.is_file() {
        return Err(format!("{}: file not found", path.display()));
    }
    let start = input["start_sec"].as_f64().unwrap_or(0.0).max(0.0);
    let end = input["end_sec"].as_f64().map(|e| e.max(start));
    let want_slice = start > 0.0 || end.is_some();
    let window_len = end.map(|e| (e - start).min(MAX_AUDIO_WINDOW)).unwrap_or(DEFAULT_AUDIO_WINDOW);

    let meta_len = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.len() as usize;
    let (mime, bytes, sliced_note) = if want_slice || meta_len > MAX_RAW_AUDIO {
        match ffmpeg_audio_slice(path, start, window_len) {
            Ok(b) => (
                "audio/mpeg",
                b,
                format!("Window: {} to {} (max {:.0}s)", fmt_time(start), fmt_time(start + window_len), window_len),
            ),
            Err(e) if !want_slice && meta_len <= 18 * 1024 * 1024 => {
                let b = std::fs::read(path).map_err(|io| format!("{}: {io}", path.display()))?;
                (audio_mime(path), b, format!("Full file (ffmpeg unavailable: {e})"))
            }
            Err(e) => {
                return Err(format!(
                    "Couldn't slice/compress audio for {} ({e}). Install ffmpeg on PATH to read ranges or files larger than {} MB.",
                    path.display(),
                    MAX_RAW_AUDIO / (1024 * 1024)
                ));
            }
        }
    } else {
        let b = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        (audio_mime(path), b, "Full clip".to_string())
    };

    let cut = (want_slice || meta_len > MAX_RAW_AUDIO).then_some((path, window_len));
    if silent(path, start, cut.map_or(1e6, |(_, len)| len)) {
        return Ok(format!("Audio: {} ({sliced_note})\n\n{SILENT}", path.display()));
    }
    let (desc, by) = hear(mime, &bytes, start, cut, None)?;
    Ok(format!("Audio: {} ({sliced_note}, via {by})\n\n{desc}", path.display()))
}

pub fn read_video(path: &Path, input: &Value) -> Result<Vec<Value>, String> {
    if !path.is_file() {
        return Err(format!("{}: file not found", path.display()));
    }
    let start = input["start_sec"].as_f64().unwrap_or(0.0).max(0.0);
    let end = input["end_sec"].as_f64().map(|e| e.max(start));
    let info_probe = oak_visuals::video::probe(path)?;
    let duration = info_probe.length;
    let span = match (end, duration > 0.0) {
        (Some(e), true) => (e.min(duration) - start).max(0.0),
        (Some(e), false) => (e - start).max(0.0),
        (None, true) => (duration - start).max(0.0),
        (None, false) => 0.0,
    };
    let count = if let Some(fps) = input["fps"].as_f64().filter(|f| *f > 0.0) {
        if span > 0.0 {
            ((span * fps).ceil() as usize).clamp(1, MAX_VIDEO_FRAMES)
        } else {
            DEFAULT_VIDEO_FRAMES
        }
    } else {
        input["frames"].as_u64().map(|n| (n as usize).clamp(1, MAX_VIDEO_FRAMES)).unwrap_or(DEFAULT_VIDEO_FRAMES)
    };

    let (info, frames) = oak_visuals::video::sample_frames(path, start, end, count)?;
    let sheet_img = render_video_sheet(&frames)?;
    let encoded = crate::images::encode_jpeg(&DynamicImage::ImageRgba8(sheet_img))?;

    let stamps: Vec<String> = frames.iter().map(|(t, _)| fmt_time(*t)).collect();
    let dur_str = if info.length > 0.0 { fmt_time(info.length) } else { "unknown".into() };
    let mut text = format!(
        "Video: {} ({}x{}, duration {dur_str}, sound: {})\nShowing {} frame{} at timestamps: {}\n(Pass start_sec, end_sec, frames (1-{MAX_VIDEO_FRAMES}) or fps to inspect a specific segment{})",
        path.display(),
        info.size.0,
        info.size.1,
        if info.sound { "yes" } else { "no" },
        frames.len(),
        crate::plural(frames.len()),
        stamps.join(", "),
        if info.sound { "; pass audio=true for a timestamped speech & sound description" } else { "" },
    );

    if input["audio"].as_bool() == Some(true) {
        if !info.sound {
            text.push_str("\n\nAudio: this video has no audio track.");
        } else {
            let audio_len = if span > 0.0 { span.min(MAX_AUDIO_WINDOW) } else { DEFAULT_AUDIO_WINDOW };
            if silent(path, start, audio_len) {
                text.push_str(&format!("\n\nAudio track ({} to {}): {SILENT}", fmt_time(start), fmt_time(start + audio_len)));
                return Ok(vec![json!({"type": "text", "text": text}), encoded.block()]);
            }
            match ffmpeg_audio_slice(path, start, audio_len)
                .and_then(|bytes| hear("audio/mpeg", &bytes, start, Some((path, audio_len)), Some("Extracted from a video file.")))
            {
                Ok((desc, by)) => {
                    text.push_str(&format!("\n\nAudio track ({} to {}, via {by}):\n{desc}", fmt_time(start), fmt_time(start + audio_len)));
                }
                Err(e) => {
                    text.push_str(&format!("\n\nAudio track unavailable: {e}"));
                }
            }
        }
    }

    Ok(vec![json!({"type": "text", "text": text}), encoded.block()])
}

/// Extracts `[start, start + dur]` audio from any audio or video file as a
/// compact mono 64 kbps MP3 in memory via `ffmpeg`.
fn ffmpeg_audio_slice(path: &Path, start: f64, dur: f64) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-nostdin"]);
    if start > 0.0 {
        cmd.args(["-ss", &format!("{start:.3}")]);
    }
    cmd.arg("-i").arg(path);
    if dur > 0.0 {
        cmd.args(["-t", &format!("{dur:.3}")]);
    }
    cmd.args(["-vn", "-ac", "1", "-ar", "24000", "-b:a", "64k", "-f", "mp3", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| format!("ffmpeg not found or failed to start: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { format!("ffmpeg exited with {}", out.status) } else { err });
    }
    if out.stdout.is_empty() {
        return Err("ffmpeg produced empty audio output".into());
    }
    Ok(out.stdout)
}

fn fmt_time(sec: f64) -> String {
    // (Rounded first: 1.97 is 0:02, not 0:01.)
    let tenths = (sec.max(0.0) * 10.0).round() as u64;
    let (total, frac) = (tenths / 10, tenths % 10);
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else if frac > 0 && total < 600 {
        format!("{m}:{s:02}.{frac}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Renders a 4-column contact sheet of video frames, each labeled underneath
/// with its timestamp in Oak's colors.
fn render_video_sheet(frames: &[(f64, DynamicImage)]) -> Result<RgbaImage, String> {
    const COLS: usize = 4;
    const TILE_W: u32 = 360;
    const GAP: u32 = 10;
    const MARGIN: u32 = 12;
    const LABEL_H: u32 = 24;

    let cols = frames.len().clamp(1, COLS);
    let rows = frames.len().div_ceil(cols);
    let first = &frames[0].1;
    let aspect = (first.width().max(1) as f32 / first.height().max(1) as f32).clamp(0.4, 3.0);
    let tile_h = ((TILE_W as f32 / aspect).round() as u32).clamp(120, 420);

    let width = 2 * MARGIN + cols as u32 * (TILE_W + GAP) - GAP;
    let height = 2 * MARGIN + rows as u32 * (tile_h + LABEL_H + GAP) - GAP;

    let t = oak_sdk::theme::Theme::oak();
    let rgb = |c: eframe::egui::Color32| [c.r(), c.g(), c.b()];
    let ground = rgb(t.bg);
    let tile_bg = rgb(t.panel2);
    let ink = rgb(t.accent);

    let font = FontRef::try_from_slice(crate::markdown::PLEX_BOLD).map_err(|_| "Oak's font couldn't be read".to_string())?;
    let mut out = RgbaImage::from_pixel(width, height, Rgba([ground[0], ground[1], ground[2], 255]));

    for (idx, (ts, frame)) in frames.iter().enumerate() {
        let col = (idx % cols) as u32;
        let row = (idx / cols) as u32;
        let x0 = MARGIN + col * (TILE_W + GAP);
        let y0 = MARGIN + row * (tile_h + LABEL_H + GAP);

        let mut tile = RgbaImage::from_pixel(TILE_W, tile_h, Rgba([tile_bg[0], tile_bg[1], tile_bg[2], 255]));
        let resized = frame.resize(TILE_W, tile_h, FilterType::Triangle).to_rgba8();
        let dx = (TILE_W - resized.width().min(TILE_W)) / 2;
        let dy = (tile_h - resized.height().min(tile_h)) / 2;
        image::imageops::overlay(&mut tile, &resized, dx as i64, dy as i64);
        image::imageops::overlay(&mut out, &tile, x0 as i64, y0 as i64);

        let label = format!("#{}  {}", idx + 1, fmt_time(*ts));
        draw_text(&mut out, &font, 16.0, x0 as f32 + 4.0, (y0 + tile_h) as f32 + 18.0, &label, ink);
    }
    Ok(out)
}

fn draw_text(img: &mut RgbaImage, font: &FontRef, size: f32, x: f32, baseline: f32, text: &str, ink: [u8; 3]) {
    let scaled = font.as_scaled(PxScale::from(size));
    let (mut pen, mut before) = (x, None);
    for c in text.chars() {
        let id = scaled.glyph_id(c);
        pen += before.map_or(0.0, |b| scaled.kern(b, id));
        if let Some(outline) = scaled.outline_glyph(id.with_scale_and_position(size, point(pen, baseline))) {
            let bounds = outline.px_bounds();
            outline.draw(|gx, gy, cover| {
                let (px, py) = (bounds.min.x as i64 + gx as i64, bounds.min.y as i64 + gy as i64);
                if px >= 0 && py >= 0 && px < img.width() as i64 && py < img.height() as i64 {
                    let pixel = img.get_pixel_mut(px as u32, py as u32);
                    let cov = cover.clamp(0.0, 1.0);
                    for k in 0..3 {
                        pixel[k] = (pixel[k] as f32 + (ink[k] as f32 - pixel[k] as f32) * cov).round() as u8;
                    }
                    pixel[3] = 255;
                }
            });
        }
        pen += scaled.h_advance(id);
        before = Some(id);
    }
}
