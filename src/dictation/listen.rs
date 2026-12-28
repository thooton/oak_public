//! What is being said now: the sound since the last pause, and where it
//! ends.

use super::RATE;

/// Loudness is judged this much at a time (20 ms).
const FRAME: usize = RATE / 50;
/// The quietest thing taken for a voice.
const VOICE: f32 = 0.0055;
/// It ends at a pause this long; once it is `LONG` a shorter one does.
const PAUSE: usize = RATE * 12 / 10;
const SHORT_PAUSE: usize = RATE * 6 / 10;
const LONG: usize = RATE * 6;
/// Hex takes 30 seconds at once: talking on without a pause is cut before
/// that, at the quietest place after `CUT_FROM`.
const LONGEST: usize = RATE * 24;
const CUT_FROM: usize = RATE * 14;
/// How much quiet stays round the words.
const EDGE: usize = RATE * 4 / 10;

fn loudness(s: &[f32]) -> f32 {
    (s.iter().map(|v| v * v).sum::<f32>() / s.len().max(1) as f32).sqrt()
}

/// Anything louder than a quiet room is in `s`.
pub(super) fn heard(s: &[f32]) -> bool {
    s.chunks(FRAME * 2).any(|c| loudness(c) > 0.004)
}

#[derive(Default)]
pub(super) struct Utterance {
    pub(super) samples: Vec<f32>,
    judged: usize,
    /// Where the last of the voice ends, once there was one.
    voice: Option<usize>,
    /// How loud the room is without a voice.
    room: Option<f32>,
}

impl Utterance {
    pub(super) fn push(&mut self, more: &[f32]) {
        self.samples.extend_from_slice(more);
        while let Some(frame) = self.samples.get(self.judged..self.judged + FRAME) {
            let loud = loudness(frame);
            let room = self.room.unwrap_or(loud.min(VOICE / 3.0));
            // (A voice that has begun is followed down to its soft ends.)
            let least = if self.voice.is_some() { (VOICE * 0.8).max(room * 2.2) } else { VOICE.max(room * 3.0) };
            self.judged += FRAME;
            if loud > least {
                self.voice = Some(self.judged);
            }
            // The room is as quiet as it gets, and creeps up only while
            // nobody speaks.
            self.room = Some(if loud < room {
                loud
            } else if loud > least {
                room
            } else {
                (room + (loud - room) * 0.01).min(VOICE)
            });
        }
        // Quiet before the first word isn't kept.
        if self.voice.is_none() && self.samples.len() > RATE {
            let drop = (self.samples.len() - EDGE) / FRAME * FRAME;
            self.samples.drain(..drop);
            self.judged = self.judged.saturating_sub(drop);
        }
    }

    pub(super) fn voiced(&self) -> bool {
        self.voice.is_some()
    }

    /// Where it ends, if it does by now; `last`, there is no more to come.
    pub(super) fn ends(&self, last: bool) -> Option<usize> {
        let len = self.samples.len();
        if last {
            return (len > 0).then_some(len);
        }
        let quiet = len - self.voice?;
        if quiet >= PAUSE || (quiet >= SHORT_PAUSE && len >= LONG) {
            return Some((len - quiet + EDGE).min(len));
        }
        if len < LONGEST {
            return None;
        }
        let step = RATE / 10;
        let calm = |&at: &usize| loudness(&self.samples[at..at + step]);
        (CUT_FROM..LONGEST - step).step_by(step).min_by(|a, b| calm(a).total_cmp(&calm(b))).map(|at| at + step / 2)
    }

    /// Takes what comes before `at`; the rest begins the next.
    pub(super) fn split(&mut self, at: usize) -> Vec<f32> {
        let rest = self.samples.split_off(at);
        let done = std::mem::take(&mut self.samples);
        *self = Utterance { room: self.room, ..Default::default() };
        self.push(&rest);
        done
    }
}

/// Keeps the words on screen from flickering while they are said: what two
/// writings in a row agree on stays until the piece is written for good.
#[derive(Default)]
pub(super) struct Steady {
    sure: Vec<String>,
    before: Vec<String>,
}

impl Steady {
    pub(super) fn next(&mut self, text: &str) -> String {
        let words: Vec<String> = text.split_whitespace().map(String::from).collect();
        let n = self.sure.len();
        let same = words.iter().skip(n).zip(self.before.iter().skip(n)).take_while(|(a, b)| a == b).count();
        // (All but the last of them: the word at the end may still grow.)
        self.sure.extend(words.iter().skip(n).take(same.saturating_sub(1)).cloned());
        let shown: Vec<&str> = self.sure.iter().chain(words.iter().skip(self.sure.len())).map(String::as_str).collect();
        let shown = shown.join(" ");
        self.before = words;
        shown
    }
}

/// `text` without "um", "uh" and the like, the next word taking a dropped
/// one's capital.
pub(super) fn without_fillers(text: &str) -> String {
    let bare = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    let mut out: Vec<String> = vec![];
    let mut capital = false;
    for w in text.split_whitespace() {
        if matches!(bare(w).as_str(), "um" | "umm" | "uh" | "uhh" | "uhm" | "erm" | "er" | "hmm") {
            capital |= w.starts_with(char::is_uppercase);
            // A sentence it ended still ends.
            if let (Some(end), Some(last)) = (w.chars().last().filter(|c| ".?!".contains(*c)), out.last_mut())
                && !last.ends_with(['.', '?', '!'])
            {
                *last = format!("{}{end}", last.trim_end_matches(','));
                capital = true;
            }
            continue;
        }
        let mut c = w.chars();
        out.push(match c.next() {
            Some(first) if std::mem::take(&mut capital) => first.to_uppercase().chain(c).collect(),
            _ => w.to_string(),
        });
    }
    out.join(" ")
}
