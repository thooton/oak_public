//! A small canvas for the board's hand-drawn look (`art.rs`): strokes that
//! never run quite straight and move a little from drawing to drawing,
//! whole pixels, and lettering of its own.

pub(super) type P = (f32, f32);
pub(super) type Color = [u8; 4];

pub(super) struct Ink {
    pub(super) w: i32,
    pub(super) h: i32,
    pub(super) px: Vec<Color>,
    /// Which drawing this is: the strokes differ a little between them.
    pub(super) take: u32,
    /// How far the whole is turned (down per pixel right of `mid`) and
    /// moved right.
    pub(super) turn: f32,
    pub(super) sway: f32,
    pub(super) mid: f32,
    left_of: Option<(P, P)>,
}

/// -1 to 1, the same for the same three numbers.
pub(super) fn noise(a: u32, b: u32, c: u32) -> f32 {
    let mut h = a.wrapping_mul(0x9e37_79b1) ^ b.wrapping_mul(0x85eb_ca77) ^ c.wrapping_mul(0xc2b2_ae3d);
    h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
    h = (h ^ (h >> 12)).wrapping_mul(0x297a_2d39);
    ((h ^ (h >> 15)) & 0xffff) as f32 / 32767.5 - 1.0
}

impl Ink {
    pub(super) fn new(w: i32, h: i32) -> Ink {
        Ink { w, h, px: vec![[0; 4]; (w * h) as usize], take: 0, turn: 0.0, sway: 0.0, mid: w as f32 / 2.0, left_of: None }
    }

    pub(super) fn clear(&mut self) {
        self.px.fill([0; 4]);
    }

    pub(super) fn at(&self, p: P) -> P {
        (p.0 + self.sway, p.1 + (p.0 - self.mid) * self.turn)
    }

    /// Draw only to the left of the line from `top` to `bottom`. Transform
    /// the clip along with the strokes so it follows the board's swing.
    pub(super) fn clip_left(&mut self, top: P, bottom: P, draw: impl FnOnce(&mut Self)) {
        let clip = (self.at(top), self.at(bottom));
        let previous = self.left_of.replace(clip);
        draw(self);
        self.left_of = previous;
    }

    fn put(&mut self, x: i32, y: i32, c: Color) {
        if let Some(((ax, ay), (bx, by))) = self.left_of
            && (x as f32 - ax) * (by - ay) >= (y as f32 - ay) * (bx - ax)
        {
            return;
        }
        if (0..self.w).contains(&x) && (0..self.h).contains(&y) {
            self.px[(y * self.w + x) as usize] = c;
        }
    }

    pub(super) fn dot(&mut self, p: P, c: Color) {
        let (x, y) = self.at(p);
        self.put(x.round() as i32, y.round() as i32, c);
    }

    /// A line of whole pixels.
    fn run(&mut self, a: P, b: P, c: Color) {
        let ((x0, y0), (x1, y1)) = (self.at(a), self.at(b));
        let n = (x1 - x0).abs().max((y1 - y0).abs()).round().max(1.0) as i32;
        for i in 0..=n {
            let k = i as f32 / n as f32;
            self.put((x0 + (x1 - x0) * k).round() as i32, (y0 + (y1 - y0) * k).round() as i32, c);
        }
    }

    /// One pencil stroke from `a` to `b`: it wanders up to `by` pixels.
    pub(super) fn stroke(&mut self, a: P, b: P, c: Color, by: f32) {
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        let n = (len / 13.0).round().max(1.0) as u32;
        let id = (a.0 * 7.0 + a.1 * 131.0 + b.0 * 17.0 + b.1 * 37.0) as i32 as u32;
        let (nx, ny) = if len > 0.0 { (-(b.1 - a.1) / len, (b.0 - a.0) / len) } else { (0.0, 0.0) };
        let place = |i: u32| {
            let k = i as f32 / n as f32;
            let ends = if i == 0 || i == n { 0.35 } else { 1.0 };
            let off = (noise(id, i, 1) * 0.65 + noise(id, i, self.take + 2) * 0.45) * by * ends;
            (a.0 + (b.0 - a.0) * k + nx * off, a.1 + (b.1 - a.1) * k + ny * off)
        };
        let points: Vec<P> = (0..=n).map(place).collect();
        for w in points.windows(2) {
            self.run(w[0], w[1], c);
        }
    }

    /// A line gone over twice, as one does by hand: the second time a
    /// little off it, and not all the way.
    pub(super) fn line(&mut self, a: P, b: P, c: Color) {
        self.stroke(a, b, c, 1.0);
        let id = (a.0 + b.1 * 3.0) as i32 as u32;
        let on = |k: f32| (a.0 + (b.0 - a.0) * k + noise(id, 5, 0) * 1.2, a.1 + (b.1 - a.1) * k + noise(id, 6, 0) * 1.2);
        let (from, to) = (noise(id, 7, 0) * 0.12 + 0.12, 0.86 + noise(id, 8, 0) * 0.12);
        self.stroke(on(from), on(to), c, 1.5);
    }

    pub(super) fn lines(&mut self, of: &[P], closed: bool, c: Color, by: f32) {
        for w in of.windows(2) {
            self.stroke(w[0], w[1], c, by);
        }
        if closed && let (Some(a), Some(b)) = (of.last(), of.first()) {
            self.stroke(*a, *b, c, by);
        }
    }

    /// The pixels inside `of`, row by row: `f` gets each row and its ends.
    fn rows(&self, of: &[P], mut f: impl FnMut(i32, i32, i32)) {
        let of: Vec<P> = of.iter().map(|p| self.at(*p)).collect();
        let (top, bottom) = of.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.1), b.max(p.1)));
        for y in top.floor() as i32..=bottom.ceil() as i32 {
            let mid = y as f32 + 0.01;
            let mut xs: Vec<f32> = vec![];
            for i in 0..of.len() {
                let (a, b) = (of[i], of[(i + 1) % of.len()]);
                if (a.1 <= mid) != (b.1 <= mid) {
                    xs.push(a.0 + (b.0 - a.0) * (mid - a.1) / (b.1 - a.1));
                }
            }
            xs.sort_by(f32::total_cmp);
            for pair in xs.chunks_exact(2) {
                f(y, pair[0].round() as i32, pair[1].round() as i32);
            }
        }
    }

    pub(super) fn fill(&mut self, of: &[P], c: Color) {
        let mut runs = vec![];
        self.rows(of, |y, a, b| runs.push((y, a, b)));
        for (y, a, b) in runs {
            (a..=b).for_each(|x| self.put(x, y, c));
        }
    }

    /// Slanted pencil lines `gap` pixels apart inside `of`.
    pub(super) fn hatch(&mut self, of: &[P], gap: i32, c: Color) {
        let mut runs = vec![];
        self.rows(of, |y, a, b| runs.push((y, a, b)));
        let slip = (self.take as i32) % 2;
        for (y, a, b) in runs {
            for x in a..=b {
                let k = (x + y + slip).rem_euclid(gap);
                // (Each line stops and starts somewhere.)
                if k == 0 && noise(((x + y) / gap) as u32, (y / 9) as u32, 3) > -0.55 {
                    self.put(x, y, c);
                }
            }
        }
    }

    pub(super) fn oval(&mut self, m: P, rx: f32, ry: f32, c: Color, by: f32) {
        let of: Vec<P> = round(m, rx, ry);
        self.lines(&of, true, c, by);
    }

    pub(super) fn arc(&mut self, m: P, r: f32, from: f32, to: f32, c: Color) {
        let of: Vec<P> = (0..=6).map(|i| from + (to - from) * i as f32 / 6.0).map(|a| (m.0 + a.cos() * r, m.1 + a.sin() * r)).collect();
        self.lines(&of, false, c, 0.5);
    }

    /// Writes `s` from `x` on; `y` says how high each column's top is, so
    /// the line follows whatever it is written on. `other` gives letters
    /// the lettering doesn't have. Returns where it ended.
    pub(super) fn write(&mut self, s: &str, x: f32, y: impl Fn(f32) -> f32, c: Color, other: &dyn Fn(char) -> Option<Vec<u16>>) -> f32 {
        let mut at = x;
        for (i, ch) in s.chars().enumerate() {
            // (By hand: no two letters stand quite alike.)
            let hop = if noise(i as u32, ch as u32, 11) > 0.72 { 1.0 } else { 0.0 };
            let columns = letter(ch, other);
            for (k, bits) in columns.iter().enumerate() {
                let x = at + k as f32;
                let top = y(x) - hop;
                for row in 0..12 {
                    if bits >> row & 1 == 1 {
                        self.dot((x, top + row as f32), c);
                    }
                }
            }
            at += columns.len() as f32 + 1.0;
        }
        at
    }
}

pub(super) fn round(m: P, rx: f32, ry: f32) -> Vec<P> {
    let n = ((rx + ry) * 1.1).clamp(8.0, 40.0) as i32;
    (0..n).map(|i| i as f32 / n as f32 * std::f32::consts::TAU).map(|a| (m.0 + a.cos() * rx, m.1 + a.sin() * ry)).collect()
}

/// The lettering, from space to ~: five columns a letter, the lowest bit
/// on top.
const LETTERS: [[u8; 5]; 95] = [
    [0, 0, 0, 0, 0], [0, 0, 0x5f, 0, 0], [0, 7, 0, 7, 0], [0x14, 0x7f, 0x14, 0x7f, 0x14], [0x24, 0x2a, 0x7f, 0x2a, 0x12], [0x23, 0x13, 8, 0x64, 0x62], [0x36, 0x49, 0x56, 0x20, 0x50], [0, 4, 3, 0, 0],
    [0, 0x1c, 0x22, 0x41, 0], [0, 0x41, 0x22, 0x1c, 0], [0x2a, 0x1c, 0x7f, 0x1c, 0x2a], [8, 8, 0x3e, 8, 8], [0, 0x80, 0x60, 0, 0], [0, 8, 8, 8, 0], [0, 0, 0x60, 0x60, 0], [0x20, 0x10, 8, 4, 2],
    [0x3e, 0x51, 0x49, 0x45, 0x3e], [0, 0x42, 0x7f, 0x40, 0], [0x72, 0x49, 0x49, 0x49, 0x46], [0x21, 0x41, 0x49, 0x4d, 0x33], [0x18, 0x14, 0x12, 0x7f, 0x10], [0x27, 0x45, 0x45, 0x45, 0x39], [0x3c, 0x4a, 0x49, 0x49, 0x31], [0x41, 0x21, 0x11, 9, 7],
    [0x36, 0x49, 0x49, 0x49, 0x36], [0x46, 0x49, 0x49, 0x29, 0x1e], [0, 0, 0x36, 0x36, 0], [0, 0x80, 0x76, 0, 0], [0, 8, 0x14, 0x22, 0x41], [0x14, 0x14, 0x14, 0x14, 0x14], [0, 0x41, 0x22, 0x14, 8], [2, 1, 0x59, 9, 6],
    [0x3e, 0x41, 0x5d, 0x59, 0x4e], [0x7c, 0x12, 0x11, 0x12, 0x7c], [0x7f, 0x49, 0x49, 0x49, 0x36], [0x3e, 0x41, 0x41, 0x41, 0x22], [0x7f, 0x41, 0x41, 0x41, 0x3e], [0x7f, 0x49, 0x49, 0x49, 0x41], [0x7f, 9, 9, 9, 1], [0x3e, 0x41, 0x41, 0x51, 0x73],
    [0x7f, 8, 8, 8, 0x7f], [0, 0x41, 0x7f, 0x41, 0], [0x20, 0x40, 0x41, 0x3f, 1], [0x7f, 8, 0x14, 0x22, 0x41], [0x7f, 0x40, 0x40, 0x40, 0x40], [0x7f, 2, 0x1c, 2, 0x7f], [0x7f, 4, 8, 0x10, 0x7f], [0x3e, 0x41, 0x41, 0x41, 0x3e],
    [0x7f, 9, 9, 9, 6], [0x3e, 0x41, 0x51, 0x21, 0x5e], [0x7f, 9, 0x19, 0x29, 0x46], [0x26, 0x49, 0x49, 0x49, 0x32], [3, 1, 0x7f, 1, 3], [0x3f, 0x40, 0x40, 0x40, 0x3f], [0x1f, 0x20, 0x40, 0x20, 0x1f], [0x3f, 0x40, 0x38, 0x40, 0x3f],
    [0x63, 0x14, 8, 0x14, 0x63], [3, 4, 0x78, 4, 3], [0x61, 0x59, 0x49, 0x4d, 0x43], [0, 0x7f, 0x41, 0x41, 0], [2, 4, 8, 0x10, 0x20], [0, 0x41, 0x41, 0x7f, 0], [4, 2, 1, 2, 4], [0x40, 0x40, 0x40, 0x40, 0x40],
    [0, 3, 4, 0, 0], [0x20, 0x54, 0x54, 0x78, 0x40], [0x7f, 0x28, 0x44, 0x44, 0x38], [0x38, 0x44, 0x44, 0x44, 0x28], [0x38, 0x44, 0x44, 0x28, 0x7f], [0x38, 0x54, 0x54, 0x54, 0x18], [0, 8, 0x7e, 9, 2], [0x18, 0xa4, 0xa4, 0x9c, 0x78],
    [0x7f, 8, 4, 4, 0x78], [0, 0x44, 0x7d, 0x40, 0], [0x40, 0x80, 0x84, 0x7d, 0], [0x7f, 0x10, 0x28, 0x44, 0], [0, 0x41, 0x7f, 0x40, 0], [0x7c, 4, 0x78, 4, 0x78], [0x7c, 8, 4, 4, 0x78], [0x38, 0x44, 0x44, 0x44, 0x38],
    [0xfc, 0x18, 0x24, 0x24, 0x18], [0x18, 0x24, 0x24, 0x18, 0xfc], [0x7c, 8, 4, 4, 8], [0x48, 0x54, 0x54, 0x54, 0x24], [4, 4, 0x3f, 0x44, 0x24], [0x3c, 0x40, 0x40, 0x20, 0x7c], [0x1c, 0x20, 0x40, 0x20, 0x1c], [0x3c, 0x40, 0x30, 0x40, 0x3c],
    [0x44, 0x28, 0x10, 0x28, 0x44], [0x4c, 0x90, 0x90, 0x90, 0x7c], [0x44, 0x64, 0x54, 0x4c, 0x44], [0, 8, 0x36, 0x41, 0], [0, 0, 0x77, 0, 0], [0, 0x41, 0x36, 8, 0], [2, 1, 2, 4, 2],
];

/// A letter as the lettering has it: accents and typographic marks as the
/// plain ones.
fn plain(ch: char) -> char {
    match ch {
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{201c}' | '\u{201d}' | '«' | '»' => '"',
        '\u{2013}' | '\u{2014}' | '\u{2011}' | '−' => '-',
        '\u{a0}' | '\n' | '\t' => ' ',
        '•' | '·' => '*',
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        'É' | 'È' | 'Ê' => 'E',
        'Á' | 'À' | 'Â' | 'Ä' | 'Å' => 'A',
        'Ó' | 'Ö' | 'Ø' => 'O',
        'Ü' | 'Ú' => 'U',
        _ => ch,
    }
}

/// The columns of `ch`, without the empty ones at its sides.
pub(super) fn letter(ch: char, other: &dyn Fn(char) -> Option<Vec<u16>>) -> Vec<u16> {
    let c = plain(ch);
    if c == ' ' {
        return vec![0; 3];
    }
    let Some(columns) = (c as usize).checked_sub(32).and_then(|i| LETTERS.get(i)) else {
        return other(ch).unwrap_or_else(|| letter('?', other));
    };
    let from = columns.iter().position(|c| *c != 0).unwrap_or(0);
    let to = columns.iter().rposition(|c| *c != 0).unwrap_or(4);
    columns[from..=to].iter().map(|c| *c as u16).collect()
}

pub(super) fn wide(s: &str, other: &dyn Fn(char) -> Option<Vec<u16>>) -> f32 {
    s.chars().map(|c| letter(c, other).len() as f32 + 1.0).sum()
}
