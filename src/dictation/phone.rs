//! Dictation from a phone (`remote.rs`): it sends what its own microphone
//! hears, and is answered with the words so far. The rest is as here: Claude
//! or Hex writes them down.
//!
//! The sound is 16 kHz, a byte a sample (mu-law's curve): a quarter of what
//! the samples take here, and no worse to a recognizer.

use super::*;
use std::collections::HashMap;
use std::time::Instant;

/// A phone that says nothing for this long is gone.
const GONE: Duration = Duration::from_secs(30);
/// How long one call waits for the last words; the phone then asks again.
const WAIT: Duration = Duration::from_secs(20);

struct Line {
    heard: Arc<Heard>,
    got: Mutex<Got>,
}

struct Got {
    samples: Vec<f32>,
    /// How much came in all, by which a piece sent twice is known.
    all: usize,
    at: Instant,
}

static LINES: Mutex<Option<HashMap<String, Arc<Line>>>> = Mutex::new(None);

fn sample(b: u8) -> f32 {
    let y = b as i8 as f32 / 127.0;
    y.signum() * (256f32.powf(y.abs()) - 1.0) / 255.0
}

/// Starts dictation `id` (the phone's name for it).
pub(crate) fn start(id: &str, how: How, ctx: &eframe::egui::Context) {
    let line = Arc::new(Line { heard: Arc::default(), got: Mutex::new(Got { samples: vec![], all: 0, at: Instant::now() }) });
    {
        let mut lines = LINES.lock().unwrap();
        let lines = lines.get_or_insert_default();
        // (Kept a while after their end, for an answer that got lost.)
        lines.retain(|_, l| l.got.lock().unwrap().at.elapsed() < GONE * 2);
        lines.insert(id.to_string(), line.clone());
    }
    begin(line.heard.clone(), how, ctx, move |h| {
        Ok(move |last: bool| {
            let mut got = line.got.lock().unwrap();
            if !last && got.at.elapsed() > GONE {
                h.cancel.store(true, Ordering::Release);
            }
            std::mem::take(&mut got.samples)
        })
    });
}

/// Takes what was heard from byte `at` of the dictation on, `last` when
/// there is no more; and says what it has: the words, whether it ended and
/// what went wrong.
pub(crate) fn hear(id: &str, at: usize, sound: &[u8], last: bool) -> Result<(Live, bool), String> {
    let line = LINES.lock().unwrap().as_ref().and_then(|l| l.get(id).cloned()).ok_or("That dictation is over.")?;
    {
        let mut got = line.got.lock().unwrap();
        let had = got.all.checked_sub(at).ok_or("Some of what you said got lost on the way.")?;
        let new = sound.get(had..).unwrap_or_default();
        got.samples.extend(new.iter().map(|&b| sample(b)));
        got.all += new.len();
        got.at = Instant::now();
    }
    if last {
        line.heard.stop.store(true, Ordering::Release);
        let since = Instant::now();
        while line.heard.live().end.is_none() && since.elapsed() < WAIT {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let live = line.heard.live();
    let ended = live.end.is_some();
    Ok((live, ended))
}

/// Drops it.
pub(crate) fn drop_it(id: &str) {
    if let Some(line) = LINES.lock().unwrap().as_mut().and_then(|l| l.remove(id)) {
        line.heard.cancel.store(true, Ordering::Release);
    }
}
