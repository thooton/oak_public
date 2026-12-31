//! Android's own speech recognizer (`Ear.java`), which has the microphone
//! itself and gives words: what writes dictations down there in Hex's place,
//! which is a desktop program.

use super::{Heard, How, listen};
use oak_sys::android::{self as java, Speech};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long its last words are waited for.
const LAST_WORDS: Duration = Duration::from_secs(6);

/// The dictation it writes for; and how it ended.
static NOW: Mutex<Option<(Arc<Heard>, bool)>> = Mutex::new(None);
static END: Mutex<Option<Result<(), String>>> = Mutex::new(None);

pub(super) fn run(h: &Arc<Heard>, how: &How, ctx: &eframe::egui::Context) -> Result<(), String> {
    allowed(h)?;
    *END.lock().unwrap() = None;
    *NOW.lock().unwrap() = Some((h.clone(), how.no_fillers));
    java::call("listen", &how.language);
    let mut stopped: Option<Instant> = None;
    let end = loop {
        if h.cancel.load(Ordering::Acquire) {
            java::call("listen-cancel", "");
            break Ok(());
        }
        if let Some(end) = END.lock().unwrap().take() {
            break end;
        }
        match stopped {
            None if h.stop.load(Ordering::Acquire) => {
                java::call("listen-stop", "");
                stopped = Some(Instant::now());
            }
            Some(at) if at.elapsed() > LAST_WORDS => {
                java::call("listen-cancel", "");
                break Ok(());
            }
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(30));
    };
    *NOW.lock().unwrap() = None;
    // (What was still being said stays as it was last written.)
    ctx.request_repaint();
    end
}

/// Waits for the user to let Oak use the microphone, asked the first time.
pub(super) fn allowed(h: &Heard) -> Result<(), String> {
    const MIC: &str = "android.permission.RECORD_AUDIO";
    let mut may = java::call("may", MIC).is_some();
    let asked = Instant::now();
    while !may && asked.elapsed() < Duration::from_secs(30) && !h.cancel.load(Ordering::Acquire) && !h.stop.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(200));
        may = java::call("has", MIC).is_some();
    }
    if may { Ok(()) } else { Err("Oak may not use the microphone. Allow it in Android's settings for Oak".into()) }
}

/// What the recognizer said, from the window (`android.rs`).
pub(crate) fn heard(said: Speech, ctx: &eframe::egui::Context) {
    let Some((h, no_fillers)) = NOW.lock().unwrap().clone() else { return };
    let clean = |s: String| if no_fillers { listen::without_fillers(&s) } else { s };
    match said {
        Speech::Saying(text) => h.change(ctx, |l| l.saying = clean(text)),
        Speech::Said(text) => h.change(ctx, |l| {
            l.saying.clear();
            let text = clean(text);
            if !text.is_empty() {
                l.said.push(text);
            }
        }),
        Speech::Level(v) => h.level.store(v.to_bits(), Ordering::Relaxed),
        Speech::End(end) => *END.lock().unwrap() = Some(end),
    }
}
