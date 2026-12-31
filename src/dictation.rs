//! Dictation: what is said into the microphone, written down on this
//! machine by Hex (`hex`), as it is said. A dictation is a thread (`run`)
//! that hears (`mic`), cuts what it hears at pauses (`listen`) and has each
//! piece written; whoever started it reads `Heard` every frame. The message
//! box's part is `workbench_voice.rs`. Anthropic can write it down in
//! Hex's place, when the user picks that (`claude`). A phone sends what it
//! hears itself (`phone`).

pub(crate) mod claude;
pub(crate) mod hex;
mod listen;
#[cfg_attr(not(any(windows, target_os = "android")), path = "dictation/mic_command.rs")]
mod mic;
pub(crate) mod phone;
pub(crate) mod scope;
#[cfg(target_os = "android")]
pub(crate) mod system;

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

/// The rate Hex hears at.
const RATE: usize = 16_000;
/// What is being said is written again after this much more of it.
const AGAIN: usize = RATE / 2;
/// Hex's service (some of its models take a gigabyte) goes this long after
/// the last dictation.
const KEEP: Duration = Duration::from_secs(15 * 60);

/// A dictation under way, shared with its thread.
#[derive(Default)]
pub(crate) struct Heard {
    /// Asked to end: with the last words written, or at once and with
    /// nothing kept.
    pub(crate) stop: AtomicBool,
    pub(crate) cancel: AtomicBool,
    level: AtomicU32,
    live: Mutex<Live>,
}

/// What it has so far.
#[derive(Clone, Default)]
pub(crate) struct Live {
    /// What was said up to the last pause.
    said: Vec<String>,
    /// And since: these words may still change.
    saying: String,
    /// What it waits for, while there is something (the model downloading).
    pub(crate) note: String,
    /// It ended, by itself or as asked.
    pub(crate) end: Option<Result<(), String>>,
}

impl Live {
    pub(crate) fn words(&self) -> String {
        let all: Vec<&str> = self.said.iter().map(String::as_str).chain([self.saying.as_str()]).filter(|s| !s.is_empty()).collect();
        all.join(" ")
    }
}

impl Heard {
    /// How loud the microphone is, 0 to 1.
    pub(crate) fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    pub(crate) fn live(&self) -> Live {
        self.live.lock().unwrap().clone()
    }

    fn change(&self, ctx: &eframe::egui::Context, f: impl FnOnce(&mut Live)) {
        f(&mut self.live.lock().unwrap());
        ctx.request_repaint();
    }
}

/// How loud speech is, 0 to 1: -48 to -12 dB.
fn note_level(h: &Heard, sum: f32, n: usize) {
    if n > 0 {
        let db = 20.0 * ((sum / n as f32).sqrt() + 1e-6).log10();
        h.level.store(((db + 48.0) / 36.0).clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
}

/// How words are written: Hex's model ("" for the one it has) and
/// language ("" for the model's own choice), and whether "um" is left out.
#[derive(Clone, Default)]
pub(crate) struct How {
    pub(crate) model: String,
    pub(crate) language: String,
    pub(crate) no_fillers: bool,
}

/// Counts the dictations, so an old one's timer leaves a newer one's
/// service alone.
static LAST: AtomicU64 = AtomicU64::new(0);

/// Whether speech can be written down here without a login: by Hex, or on
/// Android by the phone's own recognizer.
pub(crate) fn there() -> bool {
    cfg!(target_os = "android") || hex::exe().is_some()
}

/// Starts listening to the microphone here.
pub(crate) fn start(how: How, ctx: &eframe::egui::Context) -> Arc<Heard> {
    let heard = Arc::new(Heard::default());
    #[cfg(target_os = "android")]
    if how.model != claude::ID {
        let (h, ctx) = (heard.clone(), ctx.clone());
        std::thread::spawn(move || {
            let end = system::run(&h, &how, &ctx);
            h.level.store(0, Ordering::Relaxed);
            h.change(&ctx, |l| l.end = Some(end));
        });
        return heard;
    }
    begin(heard.clone(), how, ctx, |h| {
        #[cfg(target_os = "android")]
        system::allowed(&h)?;
        let mut mic = mic::Mic::open(h)?;
        Ok(move |last| {
            if last {
                mic.close();
            }
            mic.take()
        })
    });
    heard
}

/// Dictates what `open`'s ear hears: each call gives what it heard since,
/// and once told it is the last, it stops listening.
fn begin<E: FnMut(bool) -> Vec<f32>>(h: Arc<Heard>, how: How, ctx: &eframe::egui::Context, open: impl FnOnce(Arc<Heard>) -> Result<E, String> + Send + 'static) {
    let ctx = ctx.clone();
    let n = LAST.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        let end = open(h.clone()).and_then(|hear| run(&h, how, &ctx, hear));
        h.level.store(0, Ordering::Relaxed);
        h.change(&ctx, |l| l.end = Some(end));
        std::thread::sleep(KEEP);
        if LAST.load(Ordering::SeqCst) == n {
            hex::rest();
        }
    });
}

/// The model, made ready while the user already speaks.
struct Ready {
    at: hex::Endpoint,
    model: String,
    language: String,
}

fn get_ready(how: &How, h: &Heard, ctx: &eframe::egui::Context) -> Result<Ready, String> {
    let at = hex::endpoint()?;
    let models = hex::models(&at)?;
    let model = hex::pick(&models, &how.model);
    let info = models.iter().find(|m| m.id == model);
    let language = hex::language(info, &how.language);
    hex::prepare(&at, &model, &language, |p| h.change(ctx, |l| l.note = p))?;
    h.change(ctx, |l| l.note.clear());
    Ok(Ready { at, model, language })
}

fn run(h: &Arc<Heard>, how: How, ctx: &eframe::egui::Context, mut hear: impl FnMut(bool) -> Vec<f32>) -> Result<(), String> {
    if how.model == claude::ID {
        let language = how.language.clone();
        return claude::run(h, &how, ctx, hear, move || claude::open(&language));
    }
    let (tx, rx) = mpsc::channel();
    {
        let (h, how, ctx) = (h.clone(), how.clone(), ctx.clone());
        std::thread::spawn(move || tx.send(get_ready(&how, &h, &ctx)));
    }
    let mut ready: Option<Ready> = None;
    let mut now = listen::Utterance::default();
    let mut steady = listen::Steady::default();
    // How much of what is being said was written already.
    let mut written = 0;
    let clean = |s: String| if how.no_fillers { listen::without_fillers(&s) } else { s };
    loop {
        if h.cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        let last = h.stop.load(Ordering::Acquire);
        now.push(&hear(last));
        if ready.is_none() {
            match rx.recv_timeout(Duration::from_millis(if last { 100 } else { 30 })) {
                Ok(r) => ready = Some(r?),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err("Hex stopped before it was ready".into()),
            }
        }
        // (Said before the model is ready, it waits and is written after.)
        let Some(r) = &ready else { continue };
        while let Some(at) = now.ends(last) {
            let piece = now.split(at);
            let text = if listen::heard(&piece) { clean(write(r, &piece)?) } else { String::new() };
            (steady, written) = (Default::default(), 0);
            h.change(ctx, |l| {
                l.saying.clear();
                if !text.is_empty() {
                    l.said.push(text);
                }
            });
            if h.cancel.load(Ordering::Acquire) {
                return Ok(());
            }
        }
        if last {
            return Ok(());
        }
        if now.voiced() && now.samples.len() >= written + AGAIN {
            written = now.samples.len();
            let text = steady.next(&clean(write(r, &now.samples)?));
            h.change(ctx, |l| l.saying = text);
        } else {
            std::thread::sleep(Duration::from_millis(30));
        }
    }
}

fn write(r: &Ready, samples: &[f32]) -> Result<String, String> {
    hex::transcribe(&r.at, &r.model, &r.language, wav(samples))
}

/// 16 kHz mono 16-bit WAV.
fn wav(samples: &[f32]) -> Vec<u8> {
    let bytes = samples.len() as u32 * 2;
    let rate = RATE as u32;
    let mut w = vec![];
    w.extend(b"RIFF");
    w.extend((36 + bytes).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    w.extend([1u16, 1].iter().flat_map(|v| v.to_le_bytes()));
    w.extend([rate, rate * 2].iter().flat_map(|v| v.to_le_bytes()));
    w.extend([2u16, 16].iter().flat_map(|v| v.to_le_bytes()));
    w.extend(b"data");
    w.extend(bytes.to_le_bytes());
    w.extend(samples.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()));
    w
}

/// `OAK_HEAR=word cargo test dictates_live -- --ignored`: installs Hex if it
/// isn't there, writes down what the default microphone hears until it has
/// heard the word.
#[cfg(test)]
#[test]
#[ignore = "needs a microphone, and downloads Hex's model"]
fn dictates_live() {
    let word = std::env::var("OAK_HEAR").expect("OAK_HEAR: a word that will be said").to_lowercase();
    if hex::exe().is_none() {
        hex::install().unwrap();
    }
    let heard = start(How::default(), &eframe::egui::Context::default());
    let since = std::time::Instant::now();
    let said = loop {
        let l = heard.live();
        let said = format!("{} {}", l.said.join(" "), l.saying);
        assert!(l.end.is_none(), "it ended: {:?}, having heard {said:?}", l.end);
        if said.to_lowercase().contains(&word) {
            break said;
        }
        assert!(since.elapsed() < Duration::from_secs(900), "not heard: {said:?} ({})", l.note);
        std::thread::sleep(Duration::from_millis(200));
    };
    heard.stop.store(true, Ordering::Release);
    println!("heard: {said}");
    hex::rest();
}
