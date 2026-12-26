//! The board the Oak agent answers on, drawn with `ink.rs`: it hangs from
//! two chains, seen from its left, with Clawd on the phone in the box at
//! the left of a slanted line and what is said at its right. Clawd is a
//! little figure of boxes, seen from the same side, holding the handset of
//! an old black telephone to his ear.

use super::ink::{Color, Ink, P, letter, noise, round, wide};

/// The canvas: the board, with room for the chains above (`HEAD`), of
/// which `HANG` shows while it hangs still.
pub(super) const W: i32 = 296;
pub(super) const H: i32 = 232;
pub(super) const HEAD: f32 = 66.0;
pub(super) const HANG: f32 = 26.0;

const INK: Color = [236, 236, 230, 255];
const DIM: Color = [140, 140, 134, 255];
const FAINT: Color = [58, 58, 56, 255];
const BOARD: Color = [11, 11, 11, 255];
const BLACK: Color = [4, 4, 4, 255];
/// Clawd: his front, the side nearer to us, his top, and his edges.
const GREEN: Color = [108, 184, 95, 255];
const SIDE: Color = [74, 134, 65, 255];
const TOP: Color = [142, 212, 128, 255];
const EDGE: Color = [26, 46, 22, 255];

/// What Clawd is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Mood {
    /// On his way down, and picking up: he waves.
    #[default]
    Hello,
    Listening,
    Thinking,
    Talking,
    Idle,
}

#[derive(Default)]
pub(super) struct Look {
    /// Seconds since it came down.
    pub(super) t: f32,
    pub(super) mood: Mood,
    /// What is written, line by line (`wrap`), and whether it is the
    /// user's own words.
    pub(super) lines: Vec<String>,
    pub(super) yours: bool,
    /// A cursor after the last word: the user types.
    pub(super) typing: bool,
    /// The small line at the bottom.
    pub(super) note: String,
    /// The microphone is on, and how loud it is there, 0 to 1.
    pub(super) mic: bool,
    pub(super) level: f32,
}

/// Lines of text that fit, and their pitch as a share of the board's height.
const LINES: usize = 6;
const PITCH: f32 = 0.106;
const MIC_X: f32 = 263.0;
const MIC_V: f32 = 0.81;
const NOTE_END: f32 = MIC_X - 16.0;

fn mix(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}

/// The board's edges at `x`: the top and the bottom one (both rise to the
/// right, the far end of it).
fn top(x: f32) -> f32 {
    HEAD + 38.0 - 0.125 * (x - 12.0)
}
fn bottom(x: f32) -> f32 {
    HEAD + 156.0 - 0.18 * (x - 8.0)
}
/// Where the slanted line is, `v` of the way down.
fn split(v: f32) -> f32 {
    mix(136.0, 108.0, v)
}
/// The place `v` of the way down the board at `x`.
fn down(x: f32, v: f32) -> f32 {
    mix(top(x), bottom(x), v)
}

/// The room of line `i` of the text: where it starts and how wide it is.
fn room(i: usize) -> (f32, f32, f32) {
    let v = 0.085 + i as f32 * PITCH;
    let from = split(v) + 7.0;
    (v, from, 278.0 - from)
}

/// `s` in lines that fit the board; `other`: `Ink::write`'s.
pub(super) fn wrap(s: &str, other: &dyn Fn(char) -> Option<Vec<u16>>) -> Vec<String> {
    // (As narrow as the narrowest line, so that lines can move up.)
    let w = room(0).2;
    let mut out: Vec<String> = vec![];
    for part in s.split('\n') {
        let mut line = String::new();
        for word in part.split_whitespace() {
            let longer = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if wide(&longer, other) <= w {
                line = longer;
                continue;
            }
            if !line.is_empty() {
                out.push(std::mem::take(&mut line));
            }
            // (A word longer than a line is cut.)
            for c in word.chars() {
                if wide(&line, other) + 7.0 > w {
                    out.push(std::mem::take(&mut line));
                }
                line.push(c);
            }
        }
        if !line.is_empty() {
            out.push(line);
        }
    }
    out
}

pub(super) fn draw(ink: &mut Ink, l: &Look, other: &dyn Fn(char) -> Option<Vec<u16>>) {
    ink.clear();
    let (a, b, c, d) = ((12.0, top(12.0)), (284.0, top(284.0)), (287.0, bottom(287.0)), (8.0, bottom(8.0)));
    for x in [66.0, 236.0] {
        chain(ink, x);
    }
    // A dark rim, so that it stands out from whatever is behind it.
    ink.fill(&[(a.0 - 3.0, a.1 - 3.0), (b.0 + 3.0, b.1 - 3.0), (c.0 + 3.0, c.1 + 3.0), (d.0 - 3.0, d.1 + 3.0)], BLACK);
    ink.fill(&[a, b, c, d], BOARD);
    let (s0, s1) = ((split(0.0), top(split(0.0))), (split(1.0), bottom(split(1.0))));
    // Shading in the corners.
    ink.hatch(&[a, (a.0 + 34.0, top(a.0 + 34.0)), (a.0 - 2.0, a.1 + 40.0)], 4, FAINT);
    ink.hatch(&[c, (c.0 - 1.0, c.1 - 34.0), (c.0 - 46.0, bottom(c.0 - 46.0))], 5, FAINT);
    ink.hatch(&[s1, (s1.0 - 34.0, bottom(s1.0 - 34.0)), (split(0.72), down(split(0.72), 0.72))], 4, FAINT);
    // The floor Clawd stands on.
    ink.stroke((11.0, down(11.0, 0.86)), (split(0.86) - 2.0, down(split(0.86), 0.86)), FAINT, 1.0);
    ink.clip_left(s0, s1, |ink| clawd(ink, l));
    ink.line(s0, s1, INK);
    for (p, q) in [(a, b), (b, c), (c, d), (d, a)] {
        ink.line(p, q, INK);
    }
    // The bolts the chains hold it by.
    for x in [66.0, 236.0] {
        let m = (x, top(x) + 5.0);
        ink.fill(&round(m, 2.6, 2.6), BOARD);
        ink.oval(m, 2.6, 2.6, INK, 0.4);
    }
    words(ink, l, other);
    microphone(ink, l);
}

fn chain(ink: &mut Ink, x: f32) {
    let end = top(x) + 2.0;
    let mut y = end;
    let mut i = 0;
    while y > -8.0 {
        if i % 2 == 0 {
            let link = round((x, y - 4.0), 2.6, 4.6);
            ink.lines(&link, true, BLACK, 1.6);
            ink.lines(&link, true, INK, 0.5);
            y -= 7.0;
        } else {
            ink.stroke((x - 1.0, y + 1.0), (x - 1.0, y - 5.0), BLACK, 0.0);
            ink.stroke((x + 1.0, y + 1.0), (x + 1.0, y - 5.0), BLACK, 0.0);
            ink.stroke((x, y + 1.0), (x, y - 5.0), INK, 0.3);
            y -= 4.0;
        }
        i += 1;
    }
}

fn words(ink: &mut Ink, l: &Look, other: &dyn Fn(char) -> Option<Vec<u16>>) {
    let from = l.lines.len().saturating_sub(LINES);
    let color = if l.yours { DIM } else { INK };
    let mut end = (room(0).1, room(0).0);
    for (i, line) in l.lines[from..].iter().enumerate() {
        let (v, x, _) = room(i);
        end = (ink.write(line, x, |x| down(x, v), color, other), v);
    }
    if l.typing && (l.t * 1.8) as i32 % 2 == 0 {
        for dx in 0..4 {
            for dy in 0..8 {
                ink.dot((end.0 + 1.0 + dx as f32, down(end.0, end.1) + dy as f32), color);
            }
        }
    }
    if !l.note.is_empty() {
        let v = 0.865;
        let x = split(v) + 7.0;
        let width = NOTE_END - x;
        let note = fit_note(&l.note, width, other);
        ink.write(&note, x, |x| down(x, v), DIM, other);
    }
}

/// Keep the status line clear of the microphone, using actual glyph widths.
fn fit_note(s: &str, width: f32, other: &dyn Fn(char) -> Option<Vec<u16>>) -> String {
    if wide(s, other) <= width {
        return s.to_string();
    }
    let mut left = width - wide("...", other);
    let mut end = 0;
    for (i, c) in s.char_indices() {
        left -= letter(c, other).len() as f32 + 1.0;
        if left < 0.0 {
            break;
        }
        end = i + c.len_utf8();
    }
    format!("{}...", s[..end].trim_end())
}

/// The microphone's center in canvas pixels, for its button.
pub(super) fn mic_center(ink: &Ink) -> P {
    ink.at((MIC_X, down(MIC_X, MIC_V) + 1.0))
}

/// At the board's lower right, drawn on it as the words are (narrower and
/// slanted, as the board is seen): lit while it hears, with rings as loud
/// as the voice, which stay clear of the edge.
fn microphone(ink: &mut Ink, l: &Look) {
    // `u` along the board and `v` down it from the microphone's middle.
    let on = |u: f32, v: f32| {
        let x = MIC_X + u * 0.78;
        (x, down(x, MIC_V) + v)
    };
    let ring = |r: f32, from: f32, to: f32| -> Vec<P> { (0..=7).map(|i| from + (to - from) * i as f32 / 7.0).map(|a| on(a.cos() * r, a.sin() * r)).collect() };
    let c = if l.mic { INK } else { DIM };
    let head: Vec<P> = [(-3.6, -6.0), (-1.8, -8.5), (1.8, -8.5), (3.6, -6.0), (3.6, 0.5), (1.8, 3.0), (-1.8, 3.0), (-3.6, 0.5)].map(|(u, v)| on(u, v)).to_vec();
    if l.mic {
        // It fills with the voice.
        let full = 3.0 - 11.0 * l.level.clamp(0.0, 1.0);
        ink.fill(&[(-3.6, full.min(0.5)), (3.6, full.min(0.5)), (3.6, 0.5), (1.8, 3.0), (-1.8, 3.0), (-3.6, 0.5)].map(|(u, v)| on(u, v)), GREEN);
    }
    ink.lines(&head, true, c, 0.2);
    let pi = std::f32::consts::PI;
    ink.lines(&ring(7.0, 0.1, pi - 0.1), false, c, 0.2);
    ink.stroke(on(0.0, 7.0), on(0.0, 11.0), c, 0.0);
    ink.stroke(on(-4.5, 11.0), on(4.5, 11.0), c, 0.0);
    if l.mic {
        for i in 0..3 {
            if l.level * 3.4 > i as f32 + 0.3 {
                let r = 11.0 + i as f32 * 3.6;
                ink.lines(&ring(r, -0.75, 0.55), false, INK, 0.3);
                ink.lines(&ring(r, pi - 0.55, pi + 0.75), false, INK, 0.3);
            }
        }
    }
}

// ---------------------------------------------------------------- Clawd

/// Where he stands and how he is seen: turned `yaw` (we stand to the left
/// of him), a little from above, leaning `lean` over his feet.
struct View {
    at: P,
    size: f32,
    yaw: f32,
    lean: f32,
    /// How far his body is down on his legs, in his own pixels.
    down: f32,
}

impl View {
    /// A point of his: x to the right, y up from his feet, z towards us as
    /// one faces him, in pixels of his picture.
    fn on(&self, x: f32, y: f32, z: f32) -> P {
        let (s, c) = self.lean.sin_cos();
        let (x, y) = (x * c + y * s, y * c - x * s);
        let (s, c) = self.yaw.sin_cos();
        let (x, z) = (x * c + z * s, z * c - x * s);
        let (s, c) = 0.16f32.sin_cos();
        let (y, z) = (y * c - z * s, z * c + y * s);
        let near = 62.0 / (62.0 - z);
        (self.at.0 + x * near * self.size, self.at.1 - y * near * self.size)
    }

    /// A box of his. Project the corners, then ink only the faces whose
    /// winding is clockwise on screen. A far edge never shows through.
    fn solid(&self, ink: &mut Ink, x: (f32, f32), y: (f32, f32), z: (f32, f32)) {
        let (a, b, c, d) = (self.on(x.0, y.1, z.0), self.on(x.1, y.1, z.0), self.on(x.1, y.1, z.1), self.on(x.0, y.1, z.1));
        let (e, f, g, h) = (self.on(x.0, y.0, z.0), self.on(x.1, y.0, z.0), self.on(x.1, y.0, z.1), self.on(x.0, y.0, z.1));
        let faces = [([a, b, c, d], TOP), ([a, d, h, e], SIDE), ([d, c, g, h], GREEN), ([b, a, e, f], SIDE), ([c, b, f, g], SIDE), ([h, g, f, e], SIDE)];
        for (face, color) in faces {
            let [(ax, ay), (bx, by), (cx, cy), _] = face;
            if (bx - ax) * (cy - ay) <= (by - ay) * (cx - ax) {
                continue;
            }
            ink.fill(&face, color);
            if color == SIDE {
                ink.hatch(&face, 4, EDGE);
            }
            ink.lines(&face, true, EDGE, 0.4);
        }
    }
}

fn clawd(ink: &mut Ink, l: &Look) {
    let t = l.t;
    let step = |hz: f32| (t * hz) as i32;
    let talking = l.mood == Mood::Talking;
    let bob = match l.mood {
        Mood::Talking => [0.0, 0.7, 0.2, 0.9][step(9.0).rem_euclid(4) as usize],
        Mood::Hello => [0.0, 0.6][step(5.0).rem_euclid(2) as usize],
        Mood::Listening => l.level * 0.5,
        _ => [0.0, 0.0, 0.3, 0.3][step(2.0).rem_euclid(4) as usize],
    };
    let lean = match l.mood {
        Mood::Listening => -0.07,
        Mood::Thinking => 0.05,
        Mood::Talking => 0.02 * (t * 5.0).sin(),
        _ => -0.02,
    };
    let at = (75.0, down(75.0, 0.87));
    let v = View { at, size: 3.55, yaw: 0.62, lean, down: bob };
    let d = v.down;
    // His shadow.
    ink.hatch(&round((at.0 - 1.0, at.1), 31.0, 5.0), 3, FAINT);
    // His legs, the far ones first; one taps while he thinks.
    for (i, x) in [6.0, 2.0, -4.0, -8.0].into_iter().enumerate() {
        let tap = if l.mood == Mood::Thinking && i == 3 && step(6.0) % 2 == 0 { 0.9 } else { 0.0 };
        v.solid(ink, (x, x + 2.0), (tap, 5.0 - d), (-1.5, 1.5));
    }
    // The far arm: he waves with it as he comes.
    if l.mood == Mood::Hello && t > 0.5 {
        let flick = if step(7.0) % 2 == 0 { 0.0 } else { 1.6 };
        v.solid(ink, (8.0, 12.5), (9.0 - d, 12.5 - d), (1.5, 4.5));
        v.solid(ink, (10.5 + flick, 13.6 + flick), (12.5 - d, 20.0 - d - flick * 0.4), (1.5, 4.5));
    } else if talking && step(3.0) % 3 == 0 {
        v.solid(ink, (8.0, 14.0), (10.0 - d, 13.5 - d), (1.0, 4.5));
    } else {
        v.solid(ink, (8.0, 11.9), (7.5 - d, 11.5 - d), (1.0, 4.5));
    }
    // His body and eyes.
    let (z0, z1) = (-5.0, 5.0);
    v.solid(ink, (-8.0, 8.0), (4.0 - d, 16.0 - d), (z0, z1));
    let blink = (t + 1.3) % 3.7 < 0.13;
    let (ex, ey) = match l.mood {
        Mood::Thinking => (0.9, 0.8),
        Mood::Listening => (0.6, 0.0),
        _ => (0.4, 0.0),
    };
    for x in [-5.6, 4.0] {
        let (lo, hi) = if blink { (12.6, 13.2) } else { (11.8, 14.2) };
        let eye = |x: f32, y: f32| v.on(x + ex, y + ey - d, z1);
        ink.fill(&[eye(x, hi), eye(x + 2.1, hi), eye(x + 2.1, lo), eye(x, lo)], BLACK);
    }
    telephone(ink, (29.0, down(29.0, 0.965)));
    // The handset, at the ear on his near side, and the hand on it.
    let shake = if talking { noise(step(12.0) as u32, 1, 9) * 0.35 } else { 0.0 };
    let ear = v.on(-9.0, 15.6 - d + shake, -1.0);
    let mouth = v.on(-9.0, 5.6 - d + shake, 5.6);
    cord(ink, (18.0, down(29.0, 0.965) - 7.0), mouth, t);
    // A slim arm behind the grip, then the fingers in front of it.
    v.solid(ink, (-13.4, -7.6), (8.2 - d, 10.1 - d), (-0.8, 1.4));
    handset(ink, ear, mouth);
    v.solid(ink, (-13.6, -12.0), (8.6 - d, 10.8 - d), (2.0, 3.4));
    // What goes through it.
    if talking {
        let k = step(9.0) % 3;
        for i in 0..=k {
            let r = 6.0 + i as f32 * 3.5;
            ink.arc((mouth.0 - 1.0, mouth.1 + 2.0), r, 1.9, 2.9, INK);
        }
    }
    if l.mood == Mood::Thinking {
        for i in 0..3 {
            if step(3.0).rem_euclid(4) > i {
                let m = (92.0 + i as f32 * 7.0, down(92.0, 0.12) - i as f32);
                ink.fill(&round(m, 1.8, 1.8), INK);
            }
        }
    }
}

/// The handset from the ear to the mouth: a bowed grip and a cup at each
/// end, turned to his face.
fn handset(ink: &mut Ink, ear: P, mouth: P) {
    let (dx, dy) = (mouth.0 - ear.0, mouth.1 - ear.1);
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let (ux, uy) = (dx / len, dy / len);
    // (Away from his face: to our left.)
    let (nx, ny) = (-uy, ux);
    let on = |k: f32, out: f32| (ear.0 + dx * k + nx * out, ear.1 + dy * k + ny * out);
    let grip: Vec<P> = [(-0.12, 3.0), (-0.06, 8.0), (0.12, 11.5), (0.35, 13.2), (0.65, 13.2), (0.88, 11.5), (1.06, 8.0), (1.12, 3.0), (0.9, 3.5), (0.78, 6.8), (0.62, 8.0), (0.38, 8.0), (0.22, 6.8), (0.1, 3.5)].iter().map(|(k, o)| on(*k, *o)).collect();
    let cup = |k: f32| -> Vec<P> { [(-0.13, 6.0), (0.13, 6.0), (0.19, 0.5), (0.17, -2.0), (-0.17, -2.0), (-0.19, 0.5)].iter().map(|(a, o)| on(k + a, *o)).collect() };
    for part in [grip, cup(0.0), cup(1.0)] {
        ink.fill(&part, BLACK);
        ink.lines(&part, true, INK, 0.3);
    }
    // A shine along the grip.
    ink.stroke(on(0.2, 10.6), on(0.45, 11.6), DIM, 0.2);
}

/// The telephone he took it from: black, with a dial and an empty cradle.
fn telephone(ink: &mut Ink, m: P) {
    let (x, y) = m;
    let body = [(x - 17.0, y + 1.0), (x - 13.0, y - 10.0), (x - 8.0, y - 15.5), (x + 7.0, y - 17.0), (x + 12.0, y - 13.0), (x + 17.0, y - 4.0)];
    ink.fill(&body, BLACK);
    ink.lines(&body, true, INK, 0.4);
    for (dx, dy) in [(-7.5, -15.5), (6.5, -17.0)] {
        let horn = [(x + dx - 2.5, y + dy), (x + dx - 3.5, y + dy - 5.0), (x + dx - 0.5, y + dy - 2.0), (x + dx + 2.5, y + dy - 5.5), (x + dx + 2.5, y + dy)];
        ink.fill(&horn, BLACK);
        ink.lines(&horn, true, INK, 0.2);
    }
    let dial = (x + 0.5, y - 7.2);
    ink.oval(dial, 7.2, 5.6, INK, 0.3);
    for i in 0..9 {
        let a = i as f32 / 9.0 * std::f32::consts::TAU + 0.3;
        ink.dot((dial.0 + a.cos() * 5.0, dial.1 + a.sin() * 3.6), INK);
    }
    ink.oval(dial, 1.6, 1.2, DIM, 0.0);
}

/// The curly cord between them.
fn cord(ink: &mut Ink, a: P, b: P, t: f32) {
    let low = a.1.max(b.1) + 5.0 + (t * 2.1).sin();
    let n = 64;
    let at = |i: i32| {
        let k = i as f32 / n as f32;
        // (Out to the left of him, and up.)
        let (c0, c1) = ((a.0 - 16.0, low), (b.0 - 17.0, b.1 + 14.0));
        let q = 1.0 - k;
        let p = (q * q * q * a.0 + 3.0 * q * q * k * c0.0 + 3.0 * q * k * k * c1.0 + k * k * k * b.0, q * q * q * a.1 + 3.0 * q * q * k * c0.1 + 3.0 * q * k * k * c1.1 + k * k * k * b.1);
        let w = k * std::f32::consts::TAU * 10.0;
        (p.0 + w.cos() * 2.0, p.1 + w.sin() * 2.0)
    };
    let of: Vec<P> = (0..=n).map(at).collect();
    ink.lines(&of, false, DIM, 0.0);
}
