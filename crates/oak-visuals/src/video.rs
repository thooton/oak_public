//! Videos a conversation shows (DISPLAY), playing in the chat: the first
//! picture with a play button, and under the pointer (or while paused) a bar
//! to pause, seek, mute and enlarge.
//!
//! A `Player` reads its file on a thread of its own (`work`), a few pictures
//! and half a second of sound ahead. One clock (`State::now`) says where the
//! video is; the pictures and the sound both follow it, each leaving out what
//! came too late. The clock stands still until the first picture after a
//! start or a seek is there. The file is read by Windows (`media_foundation`)
//! or, elsewhere and for what Windows can't read, by FFmpeg (`ffmpeg`).
//!
//! A video no longer drawn (scrolled away, another tab) pauses, and a little
//! later lets go of its file; it then starts again where it was
//! (`rest_unseen`).

mod ffmpeg;
#[cfg(windows)]
mod media_foundation;
#[cfg_attr(not(windows), path = "video/speaker_command.rs")]
mod speaker;
#[cfg(all(test, windows))]
#[allow(dead_code)]
mod speaker_command;

use crate::Theme;
use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, Sense, Stroke, TextureHandle, Ui, pos2, vec2};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The sound's rate and channels, whatever the file's are.
const RATE: u32 = 48_000;
const CHANNELS: usize = 2;
/// Pictures are read at most this large on their longer side.
const MAX_EDGE: u32 = 1920;
/// Read ahead: this many pictures, and this much sound (seconds).
const PICTURES_AHEAD: usize = 4;
const SOUND_AHEAD: f64 = 0.5;
/// Sound this far off the clock (seconds) is put right.
const SOUND_OFF: f64 = 0.08;
/// Pictures this far behind the clock (seconds) make it wait for them: the
/// file is read slower than it plays.
const TOO_SLOW: f64 = 1.0;
/// A video not drawn for this long (seconds) lets go of its file.
const KEEP_UNSEEN: f64 = 10.0;

/// Whether `path` is a video by its name.
pub fn is_video_path(path: &Path) -> bool {
    const EXTENSIONS: [&str; 14] = ["mp4", "m4v", "mov", "webm", "mkv", "avi", "wmv", "asf", "mpg", "mpeg", "ogv", "flv", "3gp", "m2ts"];
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// What a video is like: its size as it is shown, its length in seconds
/// (0: not known) and whether it has sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Info {
    pub size: (u32, u32),
    pub length: f64,
    pub sound: bool,
}

struct Frame {
    /// When it is due, in seconds from the start.
    at: f64,
    image: ColorImage,
}

/// A stretch of sound, its samples by turns for each channel.
struct Sound {
    at: f64,
    samples: Vec<f32>,
}

/// What reading a picture gave.
enum Got {
    Picture(Frame),
    /// One from before what was asked for. (FFmpeg starts where it is asked.)
    #[cfg_attr(not(windows), allow(dead_code))]
    Skipped,
    End,
}

trait Decoder {
    fn info(&self) -> Info;
    /// Goes to `to` seconds, or to somewhere before it.
    fn seek(&mut self, to: f64) -> Result<(), String>;
    /// The next picture; those over before `from` are skipped.
    fn picture(&mut self, from: f64) -> Result<Got, String>;
    /// The next of the sound; None at its end.
    fn sound(&mut self) -> Result<Option<Sound>, String>;
}

/// `w` by `h` shrunk to `max` on the longer side, in even numbers (video
/// scalers want them). None for no size at all.
fn fit(w: u32, h: u32, max: u32) -> Option<(u32, u32)> {
    if w == 0 || h == 0 {
        return None;
    }
    let scale = (max as f64 / w.max(h) as f64).min(1.0);
    let to = |v: u32| (((v as f64 * scale / 2.0).round() as u32) * 2).max(2);
    Some((to(w), to(h)))
}

/// Opens `path` with whatever can read it, and its first picture.
fn open(path: &Path) -> Result<(Box<dyn Decoder>, Frame), String> {
    fn first(mut d: impl Decoder + 'static) -> Result<(Box<dyn Decoder>, Frame), String> {
        match d.picture(f64::NEG_INFINITY)? {
            Got::Picture(f) => Ok((Box::new(d), f)),
            _ => Err("it has no pictures".into()),
        }
    }
    std::fs::File::open(path).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    match media_foundation::Reader::open(path, MAX_EDGE).and_then(|r| Ok((r.mute, first(r)?))) {
        Ok((false, d)) => Ok(d),
        // (Its sound only FFmpeg may know; without FFmpeg it plays in silence.)
        Ok((true, d)) => ffmpeg::Reader::open(path, MAX_EDGE).and_then(first).or(Ok(d)),
        Err(e) => ffmpeg::Reader::open(path, MAX_EDGE).and_then(first).map_err(|f| format!("{e}; {f}")),
    }
    #[cfg(not(windows))]
    ffmpeg::Reader::open(path, MAX_EDGE).and_then(first)
}

/// What the video at `path` is like; an error when it can't be played here.
pub fn probe(path: &Path) -> Result<Info, String> {
    let path = path.to_path_buf();
    // (On a thread of its own: Windows' reader sets its thread up for COM.)
    std::thread::spawn(move || open(&path).map(|(d, _)| d.info())).join().unwrap_or_else(|_| Err("reading it failed".into()))
}

/// Samples up to `count` evenly spaced frames from `path` across
/// `[start_sec, end_sec]` (defaulting to the full video length when known).
/// Runs on a dedicated thread so Windows Media Foundation COM init stays isolated.
pub fn sample_frames(
    path: &Path,
    start_sec: f64,
    end_sec: Option<f64>,
    count: usize,
) -> Result<(Info, Vec<(f64, image::DynamicImage)>), String> {
    let path = path.to_path_buf();
    let count = count.clamp(1, 24);
    std::thread::spawn(move || {
        let (mut decoder, first) = open(&path)?;
        let info = decoder.info();
        let start = start_sec.max(0.0);
        let duration = if info.length > 0.0 { info.length } else { 0.0 };
        if duration > 0.0 && start >= duration {
            return Err(format!("The video is {duration:.1} seconds long: there is nothing at {start:.1}."));
        }
        let end = match end_sec {
            Some(e) if duration > 0.0 => e.min(duration).max(start),
            Some(e) => e.max(start),
            None if duration > 0.0 => duration,
            None => start,
        };
        let to_dyn = |img: ColorImage| -> image::DynamicImage {
            let [w, h] = img.size;
            let mut rgba = Vec::with_capacity(w * h * 4);
            for p in img.pixels {
                rgba.extend_from_slice(&p.to_srgba_unmultiplied());
            }
            let buf = image::RgbaImage::from_raw(w as u32, h as u32, rgba)
                .unwrap_or_else(|| image::RgbaImage::new(w.max(1) as u32, h.max(1) as u32));
            image::DynamicImage::ImageRgba8(buf)
        };
        let targets: Vec<f64> = if count == 1 || end <= start + 0.05 {
            vec![start]
        } else {
            // Leave a tiny margin before the exact end so seek lands on a real frame.
            let span = (end - start).max(0.0);
            let effective_end = if end >= duration && duration > 0.5 { (end - 0.15).max(start) } else { end };
            let eff_span = (effective_end - start).max(0.0).min(span);
            (0..count).map(|i| start + eff_span * (i as f64) / ((count - 1) as f64)).collect()
        };
        let mut frames: Vec<(f64, image::DynamicImage)> = Vec::with_capacity(targets.len());
        let mut first_opt = Some(first);
        for target in targets {
            if let Some(f) = first_opt.take()
                && target <= f.at + 0.15
            {
                frames.push((f.at.max(0.0), to_dyn(f.image)));
                continue;
            }
            // A seek lands on the keyframe before `target`, often seconds
            // early: read on from there to the picture that is due. (From
            // just before it, reading on is quicker than going back.)
            if frames.last().is_none_or(|(at, _)| target - at > 1.0) {
                let _ = decoder.seek(target);
            }
            let got = loop {
                match decoder.picture(target) {
                    Ok(Got::Skipped) => {}
                    got => break got,
                }
            };
            match got {
                Ok(Got::Picture(f)) => {
                    if frames.last().is_some_and(|(prev, _)| (f.at - *prev).abs() < 0.02) {
                        continue;
                    }
                    frames.push((f.at.max(0.0), to_dyn(f.image)));
                }
                _ => break,
            }
        }
        if frames.is_empty()
            && let Some(f) = first_opt
        {
            frames.push((f.at.max(0.0), to_dyn(f.image)));
        }
        if frames.is_empty() {
            return Err("Couldn't decode any frames from this video.".into());
        }
        Ok((info, frames))
    })
    .join()
    .unwrap_or_else(|_| Err("video frame sampling panicked".into()))
}

// ---------------------------------------------------------------- playing

struct State {
    /// Asked to play. It does once `ready`: a picture from where it is has
    /// been read.
    playing: bool,
    ready: bool,
    /// The speakers are open (or there is nothing for them to play): it
    /// waits for that too.
    heard: bool,
    /// Where it is (seconds), and since when it has been running from there.
    at: f64,
    since: Option<Instant>,
    /// Where the thread is to go next.
    seek: Option<f64>,
    pictures: VecDeque<Frame>,
    /// Show the next picture whenever it is due: the first from a new place.
    fresh: bool,
    sound: VecDeque<f32>,
    /// When the first of `sound` is due.
    sound_at: f64,
    muted: bool,
    /// When the last picture read is due, and whether there are no more.
    last: f64,
    pictures_end: bool,
    sound_end: bool,
    info: Option<Info>,
    failed: Option<String>,
    close: bool,
}

impl State {
    fn now(&self) -> f64 {
        self.at + self.since.map_or(0.0, |s| s.elapsed().as_secs_f64())
    }

    /// Lets the clock run, or stops it, as `playing` and `ready` say.
    fn run(&mut self) {
        if self.playing && self.ready && self.heard {
            self.since.get_or_insert_with(Instant::now);
        } else {
            self.at = self.now();
            self.since = None;
        }
    }

    fn go_to(&mut self, to: f64) {
        self.at = to;
        self.since = None;
        self.seek = Some(to);
        self.ready = false;
        self.fresh = true;
        self.pictures.clear();
        self.sound.clear();
        (self.pictures_end, self.sound_end) = (false, false);
    }

    /// Where it ends, once that is known.
    fn end(&self) -> Option<f64> {
        match self.info {
            Some(i) if i.length > 0.0 => Some(i.length),
            _ => self.pictures_end.then_some(self.last),
        }
    }

    /// The sound due now, into `out`; what is late is left out, and what is
    /// early waits.
    fn fill(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        if self.since.is_none() {
            return;
        }
        let (now, rate) = (self.now(), RATE as f64);
        if now - self.sound_at > SOUND_OFF {
            let late = (((now - self.sound_at) * rate) as usize).min(self.sound.len() / CHANNELS);
            self.sound.drain(..late * CHANNELS);
            self.sound_at += late as f64 / rate;
        }
        if self.sound_at - now > SOUND_OFF {
            return;
        }
        let n = out.len().min(self.sound.len()) / CHANNELS * CHANNELS;
        for (to, s) in out.iter_mut().zip(self.sound.drain(..n)) {
            *to = if self.muted { 0.0 } else { s };
        }
        self.sound_at += (n / CHANNELS) as f64 / rate;
    }
}

struct Shared {
    state: Mutex<State>,
    /// The state changed in a way the thread waits for.
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The thread of a player: keeps it supplied until it is closed.
fn work(path: &Path, shared: &Arc<Shared>, ctx: &egui::Context) {
    let (mut decoder, first) = match open(path) {
        Ok(d) => d,
        Err(e) => {
            shared.lock().failed = Some(e);
            ctx.request_repaint();
            return;
        }
    };
    let info = decoder.info();
    {
        let mut s = shared.lock();
        s.info = Some(info);
        s.sound_end = !info.sound;
        s.heard = !info.sound;
        if s.seek.is_none() {
            s.last = first.at;
            s.pictures.push_back(first);
            s.ready = true;
            s.run();
        }
    }
    ctx.request_repaint();
    let mut speaker = None;
    // Pictures over before this are skipped: a seek lands before its target.
    let mut from = f64::NEG_INFINITY;
    loop {
        let (seek, playing, sound) = {
            let mut s = shared.lock();
            loop {
                if s.close {
                    return;
                }
                let now = s.now();
                while s.since.is_some() && s.pictures.get(1).is_some_and(|p| p.at <= now) {
                    s.pictures.pop_front();
                }
                let sound = !s.sound_end && s.sound.len() < (SOUND_AHEAD * RATE as f64) as usize * CHANNELS;
                let picture = !s.pictures_end && s.pictures.len() < PICTURES_AHEAD;
                if s.seek.is_some() || sound || picture || s.playing == speaker.is_none() && info.sound {
                    break (s.seek.take(), s.playing, sound);
                }
                s = if s.playing { shared.wake.wait_timeout(s, Duration::from_millis(10)).map(|(s, _)| s).unwrap_or_else(|e| e.into_inner().0) } else { shared.wake.wait(s).unwrap_or_else(|e| e.into_inner()) };
            }
        };
        if let Some(to) = seek {
            from = to;
            if decoder.seek(to).is_err() {
                let mut s = shared.lock();
                (s.pictures_end, s.sound_end) = (true, true);
            }
            continue;
        }
        if !playing {
            if speaker.take().is_some() {
                shared.lock().heard = false;
            }
        } else if speaker.is_none() && info.sound {
            let to = shared.clone();
            // Without one (no device), it plays in silence.
            speaker = Some(speaker::Speaker::open(move |out| to.lock().fill(out)));
            let mut s = shared.lock();
            s.heard = true;
            s.run();
            drop(s);
            ctx.request_repaint();
        }
        if sound {
            let got = decoder.sound().ok().flatten();
            let mut s = shared.lock();
            match got {
                _ if s.seek.is_some() => {}
                Some(got) if got.at + ((got.samples.len() / CHANNELS) as f64 / RATE as f64) <= from => {}
                Some(got) => {
                    if s.sound.is_empty() {
                        s.sound_at = got.at;
                    }
                    s.sound.extend(got.samples);
                }
                None => s.sound_end = true,
            }
            // Sound first: it is quickly read, and a gap in it is worse than
            // a late picture.
            if !s.sound_end && s.sound.len() < (SOUND_AHEAD / 2.0 * RATE as f64) as usize * CHANNELS {
                continue;
            }
        }
        let enough = {
            let s = shared.lock();
            s.pictures_end || s.pictures.len() >= PICTURES_AHEAD
        };
        if enough {
            continue;
        }
        let got = decoder.picture(from);
        let mut s = shared.lock();
        match got {
            _ if s.seek.is_some() => {}
            Ok(Got::Skipped) => {}
            Ok(Got::Picture(p)) => {
                if s.since.is_some() && p.at < s.now() - TOO_SLOW {
                    s.at = p.at;
                    s.since = Some(Instant::now());
                }
                s.last = p.at;
                s.pictures.push_back(p);
                if !s.ready {
                    s.ready = true;
                    s.run();
                    drop(s);
                    ctx.request_repaint();
                }
            }
            Ok(Got::End) | Err(_) => {
                s.pictures_end = true;
                // (Nothing left to show from here: only sound, or the end.)
                s.ready = true;
                s.run();
            }
        }
    }
}

struct Player {
    shared: Arc<Shared>,
    texture: Option<TextureHandle>,
}

impl Player {
    fn new(ctx: &egui::Context, path: &Path, at: f64, muted: bool) -> Player {
        let state = State {
            playing: false,
            ready: false,
            heard: false,
            at,
            since: None,
            seek: (at > 0.0).then_some(at),
            pictures: VecDeque::new(),
            fresh: true,
            sound: VecDeque::new(),
            sound_at: 0.0,
            muted,
            last: 0.0,
            pictures_end: false,
            sound_end: false,
            info: None,
            failed: None,
            close: false,
        };
        let shared = Arc::new(Shared { state: Mutex::new(state), wake: Condvar::new() });
        let (path, to, ctx) = (path.to_path_buf(), shared.clone(), ctx.clone());
        let _ = std::thread::Builder::new().name("video".into()).spawn(move || work(&path, &to, &ctx));
        Player { shared, texture: None }
    }

    /// Changes the state, and has the thread see it.
    fn change(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.shared.lock());
        self.shared.wake.notify_all();
    }

    fn toggle(&self) {
        self.change(|s| {
            s.playing = !s.playing;
            if s.playing && s.end().is_some_and(|e| s.now() >= e - 0.05) {
                s.go_to(0.0);
            }
            s.run();
        });
    }

    fn seek(&self, to: f64) {
        self.change(|s| {
            // (A little before the end, where there is still a picture.)
            let to = s.end().map_or(to, |e| to.min(e - 0.1)).max(0.0);
            s.go_to(to);
        });
    }

    /// Puts the picture due now in the texture, and asks for the frame that
    /// shows the next.
    fn tick(&mut self, ctx: &egui::Context) {
        let mut s = self.shared.lock();
        let now = s.now();
        let mut due = None;
        while s.pictures.front().is_some_and(|p| s.fresh || p.at <= now + 0.002) {
            due = s.pictures.pop_front();
            s.fresh = false;
        }
        if s.playing && s.end().is_some_and(|e| now >= e) {
            s.playing = false;
            s.run();
            s.at = s.end().unwrap_or(now);
        }
        if s.playing {
            let next = match s.pictures.front() {
                Some(p) if s.since.is_some() => p.at - now,
                _ if !s.pictures_end => 0.01,
                _ => 0.1,
            };
            ctx.request_repaint_after(Duration::from_secs_f64(next.clamp(0.0, 0.1)));
        }
        drop(s);
        self.shared.wake.notify_all();
        if let Some(p) = due {
            match &mut self.texture {
                Some(t) => t.set(p.image, egui::TextureOptions::LINEAR),
                None => self.texture = Some(ctx.load_texture("video", p.image, egui::TextureOptions::LINEAR)),
            }
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.change(|s| s.close = true);
    }
}

// ---------------------------------------------------------------- drawing

/// A video of the conversations shown, by its key.
struct Shown {
    path: PathBuf,
    size: egui::Vec2,
    player: Option<Player>,
    /// Where it was, and whether it was muted, when its player was let go.
    at: f64,
    muted: bool,
    /// The frame and the time it was last drawn.
    frame: u64,
    time: f64,
}

#[derive(Default)]
struct Videos {
    shown: HashMap<u64, Shown>,
    /// The one drawn over everything.
    enlarged: Option<u64>,
}

thread_local! {
    static VIDEOS: RefCell<Videos> = RefCell::default();
}

/// Draws the video of a shown file (`tools::display`'s, with `video`), at
/// most `max_h` tall. `key` tells it from every other.
pub fn show(ui: &mut Ui, t: &Theme, key: u64, file: &Value, max_h: f32) {
    let side = |i: usize| file["video"]["size"][i].as_f64().unwrap_or(0.0).max(1.0) as f32;
    let size = vec2(side(0), side(1));
    let room = ui.available_width();
    let scale = (max_h / size.y).min(room / size.x).min(1.0);
    // (Never too small for its controls.)
    let (rect, _) = ui.allocate_exact_size((size * scale).max(vec2(room.min(260.0), 120.0)), Sense::hover());
    if !(ui.is_rect_visible(rect) && ui.ctx().content_rect().intersects(rect)) {
        crate::paint_placeholder(ui, rect);
        return;
    }
    let id = ui.scope_id().with(("video", key));
    VIDEOS.with_borrow_mut(|v| {
        let covered = v.enlarged == Some(key);
        let shown = v.shown.entry(key).or_insert_with(|| Shown { path: file["path"].as_str().unwrap_or("").into(), size, player: None, at: 0.0, muted: false, frame: 0, time: 0.0 });
        if shown.draw(ui, t, rect, id, covered, false) {
            v.enlarged = Some(key);
            ui.ctx().request_repaint();
        }
    });
}

/// Draws the enlarged video, when there is one, over everything below `top`
/// (the title bar stays usable). Escape, its button or a click beside it
/// puts it back; Space plays and pauses. Call it before the rest of the
/// frame's UI, so it gets the keys first.
pub fn enlarged(ctx: &egui::Context, top: f32, t: &Theme) {
    VIDEOS.with_borrow_mut(|v| {
        let Some(shown) = v.enlarged.and_then(|k| v.shown.get_mut(&k)) else { return };
        let mut close = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let space = ctx.input_mut(|i| {
            i.events.retain(|e| !matches!(e, egui::Event::Text(s) if s == " "));
            i.consume_key(egui::Modifiers::NONE, egui::Key::Space)
        });
        if space && let Some(p) = &shown.player {
            p.toggle();
        }
        let screen = ctx.content_rect();
        let area = Rect::from_min_max(pos2(screen.left(), screen.top() + top), screen.max);
        let room = area.shrink2(vec2((area.width() * 0.04).max(16.0), (area.height() * 0.04).max(16.0)));
        let rect = Rect::from_center_size(room.center(), shown.size * (room.width() / shown.size.x).min(room.height() / shown.size.y));
        let id = egui::Id::unique(("video-enlarged", ctx.viewport_id()));
        egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(area.min).show(ctx, |ui| {
            let (all, beside) = ui.allocate_exact_size(area.size(), Sense::click_and_drag());
            ui.painter().rect_filled(all, 0.0, Color32::from_black_alpha(215));
            close |= shown.draw(ui, t, rect, id.with("player"), false, true);
            close |= beside.clicked();
        });
        if close {
            v.enlarged = None;
            ctx.request_repaint();
        }
    });
}

/// Pauses the videos that weren't drawn in the last frame, and lets go of
/// those not drawn for a while. Called every frame, after `enlarged`.
pub fn rest_unseen(ctx: &egui::Context) {
    let (frame, now) = (ctx.cumulative_frame_nr(), ctx.input(|i| i.time));
    VIDEOS.with_borrow_mut(|v| {
        for s in v.shown.values_mut().filter(|s| s.frame + 1 < frame) {
            let Some(p) = &s.player else { continue };
            let left = s.time + KEEP_UNSEEN - now;
            let (at, muted, playing) = {
                let s = p.shared.lock();
                (s.now(), s.muted, s.playing)
            };
            if playing {
                p.toggle();
            }
            if left <= 0.0 {
                (s.at, s.muted, s.player) = (at, muted, None);
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(left));
            }
        }
    });
}

impl Shown {
    /// Draws the video in `rect` with its controls (`covered`: only its
    /// picture, as it plays enlarged). True when its enlarge button (or, for
    /// the enlarged one, the button that puts it back) was clicked.
    fn draw(&mut self, ui: &Ui, t: &Theme, rect: Rect, id: egui::Id, covered: bool, large: bool) -> bool {
        let ctx = ui.ctx();
        (self.frame, self.time) = (ctx.cumulative_frame_nr(), ctx.input(|i| i.time));
        let (path, at, muted) = (&self.path, self.at, self.muted);
        let player = self.player.get_or_insert_with(|| Player::new(ctx, path, at, muted));
        player.tick(ctx);
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        p.rect_filled(rect, 0.0, Color32::BLACK);
        if let Some(tex) = &player.texture {
            let picture = Rect::from_center_size(rect.center(), self.size * (rect.width() / self.size.x).min(rect.height() / self.size.y));
            p.image(tex.id(), picture, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        }
        if !large {
            p.rect_stroke(rect, 0.0, Stroke::new(1.0, t.line), egui::StrokeKind::Inside);
        }
        let (playing, ready, now, end, muted, sound, failed) = {
            let s = player.shared.lock();
            let end = s.end().unwrap_or(0.0);
            (s.playing, s.ready, if end > 0.0 { s.now().min(end) } else { s.now() }, end, s.muted, s.info.is_some_and(|i| i.sound), s.failed.clone())
        };
        if failed.is_some() {
            let text = if self.path.exists() { "This video can't be played here" } else { "This video's file can't be found" };
            p.text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(13.0), Color32::from_gray(170));
            return false;
        }
        // (Nothing to control until it is read.)
        if covered || player.texture.is_none() {
            return false;
        }

        let all = ui.interact(rect, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if all.clicked() {
            player.toggle();
        }
        if !playing && ready {
            let (c, r) = (rect.center(), if large { 36.0 } else { 26.0 });
            p.circle_filled(c, r, Color32::from_black_alpha(if all.hovered() { 200 } else { 150 }));
            play_icon(&p, c, r * 0.42, Color32::WHITE);
        }
        let over = ui.rect_contains_pointer(rect);
        if !over && playing && ctx.dragged_id() != Some(id.with("seek")) {
            return false;
        }

        // The bar: play, the time, the line, sound, enlarge.
        const H: f32 = 34.0;
        let bar = Rect::from_min_max(pos2(rect.left(), rect.bottom() - H), rect.max);
        p.rect_filled(bar, 0.0, Color32::from_black_alpha(160));
        let _ = ui.interact(bar, id.with("bar"), Sense::click());
        let y = bar.center().y;
        let button = |what: &str, x: f32, tip: &str| {
            let r = Rect::from_center_size(pos2(x, y), vec2(28.0, H));
            let resp = ui.interact(r, id.with(what), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let color = if resp.hovered() { Color32::WHITE } else { Color32::from_gray(210) };
            (resp.on_hover_text(tip).clicked(), pos2(x, y), color)
        };
        let (clicked, c, color) = button("play", bar.left() + 18.0, if playing { "Pause" } else { "Play" });
        if playing {
            for x in [-3.0, 3.0] {
                p.rect_filled(Rect::from_center_size(c + vec2(x, 0.0), vec2(3.0, 11.0)), 0.0, color);
            }
        } else {
            play_icon(&p, c, 6.0, color);
        }
        if clicked {
            player.toggle();
        }
        let (resized, c, color) = button("size", bar.right() - 18.0, if large { "Back to the chat (Esc)" } else { "Enlarge" });
        for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            // The corners of a frame, pointing out, or in to put it back.
            let (corner, arm) = if large { (vec2(sx * 2.0, sy * 2.0), 4.0) } else { (vec2(sx * 6.0, sy * 6.0), -4.0) };
            p.line_segment([c + corner, c + corner + vec2(sx * arm, 0.0)], Stroke::new(1.5, color));
            p.line_segment([c + corner, c + corner + vec2(0.0, sy * arm)], Stroke::new(1.5, color));
        }
        let mut right = bar.right() - 36.0;
        if sound {
            let (clicked, c, color) = button("sound", right - 10.0, if muted { "Unmute" } else { "Mute" });
            speaker_icon(&p, c, muted, color);
            if clicked {
                player.change(|s| s.muted = !s.muted);
            }
            right -= 28.0;
        }
        let time = p.text(pos2(bar.left() + 36.0, y), egui::Align2::LEFT_CENTER, format!("{} / {}", clock(now), clock(end)), egui::FontId::proportional(12.0), Color32::from_gray(220));
        let line = Rect::from_min_max(pos2(time.right() + 12.0, y - 1.5), pos2(right - 6.0, y + 1.5));
        if end > 0.0 && line.width() > 24.0 {
            let resp = ui.interact(line.expand2(vec2(4.0, 10.0)), id.with("seek"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let x = line.left() + line.width() * (now / end) as f32;
            p.rect_filled(line, 1.5, Color32::from_white_alpha(70));
            p.rect_filled(Rect::from_min_max(line.min, pos2(x, line.bottom())), 1.5, Color32::WHITE);
            p.circle_filled(pos2(x, y), if resp.hovered() || resp.dragged() { 6.0 } else { 4.0 }, Color32::WHITE);
            // (Held still, a drag asks for nothing new.)
            if (resp.clicked() || resp.drag_started() || resp.dragged() && resp.drag_delta().x != 0.0)
                && let Some(at) = resp.interact_pointer_pos()
            {
                player.seek(((at.x - line.left()) / line.width()).clamp(0.0, 1.0) as f64 * end);
                ctx.request_repaint();
            }
        }
        resized
    }
}

/// "1:05", or "1:02:05" from an hour on.
fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

/// A triangle pointing right, its middle at `c`.
fn play_icon(p: &egui::Painter, c: Pos2, r: f32, color: Color32) {
    let points = vec![c + vec2(-r * 0.7, -r), c + vec2(r, 0.0), c + vec2(-r * 0.7, r)];
    p.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
}

fn speaker_icon(p: &egui::Painter, c: Pos2, muted: bool, color: Color32) {
    p.rect_filled(Rect::from_min_max(c + vec2(-7.0, -2.5), c + vec2(-3.5, 2.5)), 0.0, color);
    p.add(egui::Shape::convex_polygon(vec![c + vec2(-4.0, -2.5), c + vec2(0.0, -6.0), c + vec2(0.0, 6.0), c + vec2(-4.0, 2.5)], color, Stroke::NONE));
    let stroke = Stroke::new(1.5, color);
    if muted {
        p.line_segment([c + vec2(3.0, -3.0), c + vec2(8.0, 3.0)], stroke);
        p.line_segment([c + vec2(3.0, 3.0), c + vec2(8.0, -3.0)], stroke);
        return;
    }
    for r in [4.0, 7.5] {
        let arc = (-4..=4).map(|i| i as f32 / 4.0 * 0.8).map(|a: f32| c + vec2(a.cos() * r, a.sin() * r)).collect();
        p.add(egui::Shape::line(arc, stroke));
    }
}

#[cfg(test)]
mod tests;
