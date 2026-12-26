//! Snow that lies: what is on the message box and along the foot of the
//! page (`workbench_snow.rs`).
//!
//! This and the two files with it are after the snow of claude.ai's new
//! page, by way of its readable version, seasonal-decor
//! (github.com/GiuseppeBellamacina/seasonal-decor):
//!
//! MIT License. Copyright (c) 2026 Giuseppe Bellamacina. Permission is
//! hereby granted, free of charge, to any person obtaining a copy of this
//! software and associated documentation files (the "Software"), to deal in
//! the Software without restriction, including without limitation the rights
//! to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
//! copies of the Software, and to permit persons to whom the Software is
//! furnished to do so, subject to the following conditions: The above
//! copyright notice and this permission notice shall be included in all
//! copies or substantial portions of the Software. THE SOFTWARE IS PROVIDED
//! "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT
//! NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
//! PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
//! COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
//! WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF
//! OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
//! SOFTWARE.
//!
//! Lengths are points, times seconds. Snow is kept by column, one a point;
//! on the box, `x` is from its left and `z` is up from its top.

use rand::{RngExt, rngs::SmallRng};

/// What the finest snow weighs, a crumb's worth.
const CRUMB: f64 = 1.3;
/// How hard the air pulls at a crumb.
const DRAG: f64 = 1.6;

pub(crate) fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// 0 to 1, always the same for the same two numbers.
pub(crate) fn hash(x: i32, y: i32) -> f64 {
    let h = x.wrapping_mul(374_761_393).wrapping_add(y.wrapping_mul(668_265_263)) as u32;
    let h = (h ^ (h >> 13)).wrapping_mul(0x4bf1_9f61);
    (h ^ (h >> 16)) as f64 / 4_294_967_296.0
}

/// 0 up to `from`, 1 past `to`, smooth between.
pub(crate) fn smooth(from: f64, to: f64, x: f64) -> f64 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Noise along a line, -1 to 1.
pub(crate) fn noise1(x: f64, seed: i32) -> f64 {
    let i = x.floor();
    let a = hash(i as i32, seed);
    (a + (hash(i as i32 + 1, seed) - a) * smooth(0.0, 1.0, x - i)) * 2.0 - 1.0
}

/// Noise over a plane, 0 to 1, the same again every `period`.
pub(crate) fn noise2(x: f64, y: f64, period: i32) -> f64 {
    let (ix, iy) = (x.floor(), y.floor());
    let tx = smooth(0.0, 1.0, x - ix);
    let (i, j) = (ix as i32, iy as i32);
    let row = |j: i32| hash(i % period, j % period) * (1.0 - tx) + hash((i + 1) % period, j % period) * tx;
    let a = row(j);
    a + (row(j + 1) - a) * smooth(0.0, 1.0, y - iy)
}

/// A round shoulder: 0 at 0, 1 from `span` on.
pub(crate) fn shoulder(x: f64, span: f64) -> f64 {
    let t = (x / span).min(1.0);
    (t * (2.0 - t)).max(0.0).sqrt()
}

pub(crate) fn top_of(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::NEG_INFINITY, f64::max)
}

/// The largest of `v`, rounded where two are close.
fn soft_max(v: impl Iterator<Item = f64>, k: f64) -> f64 {
    k * v.map(|v| (v / k).exp()).sum::<f64>().ln()
}

/// One of the drifts along the page's foot: where it is, how high, how wide
/// to either side, and the ridge down its face.
struct Mound {
    at: f64,
    height: f64,
    left: f64,
    right: f64,
    slide: f64,
    wave: f64,
    turn: f64,
    face: f64,
    shade: f64,
    fade: f64,
    ramp: f64,
}

#[rustfmt::skip]
const MOUNDS: [Mound; 6] = [
    Mound { at: 0.04, height: 0.155, left: 0.22, right: 0.135, slide: -0.2, wave: 0.026, turn: 0.034, face: 0.22, shade: 0.95, fade: 0.2, ramp: 0.006 },
    Mound { at: 0.335, height: 0.062, left: 0.13, right: 0.075, slide: 0.9, wave: 0.016, turn: 0.012, face: 0.11, shade: 0.95, fade: 0.1, ramp: 0.007 },
    Mound { at: 0.425, height: 0.037, left: 0.06, right: 0.05, slide: 0.3, wave: 0.008, turn: 0.008, face: 0.17, shade: 0.8, fade: 0.045, ramp: 0.005 },
    Mound { at: 0.56, height: 0.006, left: 0.1, right: 0.1, slide: 3.0, wave: 0.0, turn: 1.0, face: 0.24, shade: 0.45, fade: 0.08, ramp: 0.07 },
    Mound { at: 0.795, height: 0.128, left: 0.115, right: 0.2, slide: 0.72, wave: 0.03, turn: 0.027, face: 0.19, shade: 1.05, fade: 0.26, ramp: 0.005 },
    Mound { at: 0.972, height: 0.19, left: 0.14, right: 0.16, slide: 0.12, wave: -0.017, turn: 0.03, face: 0.13, shade: 0.85, fade: 0.16, ramp: 0.009 },
];

/// How high the snow on a box `width` wide lies at `x`, `n` of the way (0
/// to 1) to all of it.
fn box_height(x: f64, width: f64, n: f64) -> f64 {
    let r = soft_max([(0.13, 0.27, 50.0), (0.43, 0.28, 68.0), (0.79, 0.33, 82.0)].iter().map(|(at, w, h)| h * (1.0 - ((x / width - at) / w).powi(2))), 15.0);
    let h = (r + (44.0 + 4.0 * (x / 41.0 + 0.4).sin() + 4.0 * (x / 97.0 + 2.6).sin() - r) * 0.55 * (1.0 - n)) * n.powf(0.8);
    h * shoulder(x.min(width - 1.0 - x), 12.0 + h * 1.1)
}

/// The same for the page's foot, 1 at the highest or so.
fn ground_height(x: f64, width: f64) -> f64 {
    let s = soft_max(
        MOUNDS.iter().map(|m| {
            let d = x / width - m.at;
            0.85 * m.height * (-(d / if d < 0.0 { m.left } else { m.right }).powi(2)).exp()
        }),
        0.011,
    );
    1.39 * (0.032 + s) / 0.23
}

/// Adds to `out` how dark the drifts' shaded sides are at height `z`.
pub(crate) fn add_ridges(out: &mut [f64], z: f64, depths: &[f64], page: f64) {
    let n = depths.len() as f64;
    for m in &MOUNDS {
        let o = (depths[((m.at * n) as usize).min(depths.len() - 1)] - z).max(0.0) / page;
        let start = n * (m.at + m.wave * (o / m.turn).sin() - m.slide * o);
        let peak = m.shade / (1.0 + (o / m.fade).powi(3));
        let half = n * m.face;
        let ramp = n * m.ramp * (1.0 + o * 9.0);
        let end = n.min(start + half);
        let mut u = start.ceil().max(0.0);
        while u < end {
            let d = 1.0 - (u - start) / half;
            out[u as usize] += peak * d * (0.6 + 0.4 * d) * ((u - start) / ramp).min(1.0);
            u += 1.0;
        }
    }
}

/// Rounds a profile's hollows off: down onto its lower hull, bent by
/// `rates`.
fn round_profile(v: &mut [f64], rates: &[f64]) {
    let n = v.len();
    let mut bias = vec![0.0; n];
    for i in 2..n {
        bias[i] = 2.0 * bias[i - 1] - bias[i - 2] + rates[i - 1];
    }
    let lifted: Vec<f64> = v.iter().zip(&bias).map(|(v, b)| v + b).collect();
    let slope = |a: usize, b: usize| (lifted[b] - lifted[a]) / (b - a) as f64;
    let mut prev = vec![0usize; n];
    for a in 1..n {
        let mut o = a - 1;
        while o > 0 && slope(prev[o], o) > slope(o, a) {
            o = prev[o];
        }
        prev[a] = o;
    }
    let mut a = n.saturating_sub(1);
    while a > 0 {
        let o = prev[a];
        for s in o + 1..a {
            v[s] = lifted[o] + slope(o, a) * (s - o) as f64 - bias[s];
        }
        a = o;
    }
}

/// Where the pointer is and how it moves, for the snow it throws.
#[derive(Clone, Copy, Default)]
pub(crate) struct Moving {
    pub(crate) x: f64,
    pub(crate) z: f64,
    pub(crate) vx: f64,
    pub(crate) vz: f64,
}

/// A crumb of snow in the air: which of the shapes it is, and its size.
pub(crate) struct Crumb {
    pub(crate) shape: usize,
    pub(crate) size: f64,
    pub(crate) x: f64,
    pub(crate) z: f64,
    vx: f64,
    vz: f64,
}

/// A crumb's shape and size, if it is large enough to see.
fn crumb_look(rng: &mut SmallRng, mass: f64) -> Option<(usize, f64)> {
    (mass >= 2.0).then(|| ((rng.random::<f64>() * 12.0) as usize, mass.sqrt() * 1.55 * 2f64.powf(0.35 * (2.0 * rng.random::<f64>() - 1.0))))
}

/// The loose snow on the message box, a finger deep: what the pointer
/// plows, and what snowballs roll through.
pub(crate) struct Bank {
    pub(crate) width: usize,
    /// The box's own top, which its corners bend down.
    pub(crate) floor: Vec<f64>,
    full: Vec<f64>,
    pub(crate) depth: Vec<f64>,
    mass: Vec<f64>,
    loose: Vec<f64>,
    pub(crate) crumbs: Vec<Crumb>,
    pub(crate) rng: SmallRng,
    unthrown: f64,
    cluster: f64,
    seconds: f64,
}

impl Bank {
    /// For a box `width` wide with round corners, `fill` of the way full.
    pub(crate) fn new(width: f64, corner: f64, fill: f64) -> Bank {
        let width = (width.floor() - 5.0).max(0.0) as usize;
        let edge = |i: usize| i.min(width - 1 - i) as f64;
        let full: Vec<f64> = (0..width)
            .map(|i| {
                let x = i as f64;
                10.0 * (0.72 + 0.16 * (x / 31.0).sin() + 0.09 * (x / 13.0 + 2.0).sin() + 0.03 * (x / 5.3).sin()) * shoulder(edge(i), 26.0)
            })
            .collect();
        let depth: Vec<f64> = full.iter().map(|d| d * fill).collect();
        Bank {
            width,
            floor: (0..width).map(|i| 1.0 - corner + (corner * corner - (corner - 3.0 - edge(i)).max(0.0).powi(2)).max(0.0).sqrt()).collect(),
            full,
            mass: depth.clone(),
            depth,
            loose: vec![0.0; width],
            crumbs: vec![],
            rng: rand::make_rng(),
            unthrown: 0.0,
            cluster: 6.0,
            seconds: 0.0,
        }
    }

    pub(crate) fn fill(&self) -> f64 {
        let full: f64 = self.full.iter().sum();
        (self.depth.iter().sum::<f64>() / if full > 0.0 { full } else { 1.0 }).min(1.0)
    }

    /// The column at `x`, if there is one.
    pub(crate) fn col(&self, x: f64) -> Option<usize> {
        let x = x.round();
        (x >= 0.0 && x < self.width as f64).then_some(x as usize)
    }

    pub(crate) fn depth_at(&self, x: f64) -> f64 {
        self.col(x).map_or(0.0, |c| self.depth[c])
    }

    pub(crate) fn packed(&self, c: usize) -> f64 {
        self.depth[c].min(self.mass[c] / 3.4)
    }

    /// The columns within `half` of `mid`.
    pub(crate) fn around(&self, mid: f64, half: f64) -> std::ops::Range<usize> {
        let end = (mid + half).min(self.width as f64).ceil().max(0.0) as usize;
        let start = (mid - half).ceil().max(0.0) as usize;
        start.min(end)..end
    }

    /// Cuts a column down to `to`; the mass that went.
    pub(crate) fn cut(&mut self, c: usize, to: f64, loose: f64) -> f64 {
        let amount = self.depth[c] - to.max(0.0);
        if amount <= 0.0 {
            return 0.0;
        }
        let mass = self.mass[c] * amount / self.depth[c];
        self.depth[c] -= amount;
        self.mass[c] -= mass;
        self.loose[c] = self.loose[c].max(loose);
        mass
    }

    /// Presses a column down to `to`, or as far as it goes; by how much.
    pub(crate) fn pack(&mut self, c: usize, to: f64) -> f64 {
        let amount = (self.depth[c] - to.max(self.packed(c))).max(0.0);
        self.depth[c] -= amount;
        amount
    }

    pub(crate) fn add(&mut self, c: usize, depth: f64, density: f64) {
        self.depth[c] += depth;
        self.mass[c] += depth * density;
    }

    /// Drops `mass` of snow in a heap.
    pub(crate) fn heap(&mut self, mass: f64, mid: f64, half: f64, density: f64) {
        let unit = mass * 15.0 / (16.0 * half * density);
        for c in self.around(mid, half) {
            self.add(c, unit * (1.0 - ((c as f64 - mid) / half).powi(2)).powi(2), density);
        }
    }

    /// Throws `mass` of snow up in crumbs.
    pub(crate) fn spray(&mut self, mass: f64, from: Moving, spread: f64, speed: f64) {
        self.unthrown += mass * 0.14;
        while self.unthrown >= self.cluster * CRUMB {
            let (angle, r) = (self.rng.random::<f64>() * std::f64::consts::TAU, self.rng.random::<f64>().sqrt());
            let (ax, az) = (angle.cos() * r, angle.sin() * r);
            let vx = from.vx * (0.5 + self.rng.random::<f64>() * 0.6) + ax * speed;
            let vz = from.vz * (0.4 + self.rng.random::<f64>() * 0.8) + az * speed;
            if let Some((shape, size)) = crumb_look(&mut self.rng, self.cluster.min(2500.0 - self.crumbs.len() as f64)) {
                self.crumbs.push(Crumb { shape, size, x: from.x + ax * spread, z: from.z + az * spread, vx: vx * 0.32, vz: vz * 0.32 });
            }
            self.unthrown -= self.cluster * CRUMB;
            self.cluster = (2.0 + self.rng.random::<f64>().powi(2) * 13.0).floor();
        }
    }

    /// Moves the crumbs in the air, which the hand pulls along.
    pub(crate) fn step_crumbs(&mut self, dt: f64, hand: Moving) {
        self.seconds += dt;
        let swirl = DRAG * (self.seconds * 2.4).sin();
        let mut crumbs = std::mem::take(&mut self.crumbs);
        crumbs.retain_mut(|c| {
            let z0 = c.z;
            let pull = (1.0 - ((c.x - hand.x).powi(2) + (z0 - hand.z).powi(2)) / 3600.0).max(0.0) / 2.0;
            c.vx += (hand.vx * pull + swirl - c.vx) * DRAG * dt;
            c.vz += ((hand.vz * pull - c.vz) * DRAG - 780.0) * dt;
            c.x += c.vx * dt;
            c.z += c.vz * dt;
            if let Some(col) = self.col(c.x) {
                if z0 < self.floor[col] - 8.0 {
                    // It fell past an end: it stays outside the box.
                    c.x = if col < self.width / 2 { -4.0 } else { self.width as f64 + 3.0 };
                    c.vx *= -0.2;
                } else if c.vz < 0.0 && c.z < self.floor[col] + self.depth[col] {
                    self.heap(CRUMB * 0.6, (col as f64).clamp(11.0, (self.width as f64 - 12.0).max(11.0)), 9.0, 1.0);
                    return false;
                }
            }
            c.z > -110.0
        });
        self.crumbs = crumbs;
    }

    /// Lets loose snow slide to where it is lower. Whether any did.
    pub(crate) fn slump(&mut self, dt: f64) -> bool {
        let Some(first) = self.loose.iter().position(|v| *v > 0.0) else { return false };
        let last = self.loose.iter().rposition(|v| *v > 0.0).unwrap_or(first);
        for v in &mut self.loose[first..=last] {
            *v = (*v - dt * 4.0).max(0.0);
        }
        for _ in 0..(dt * 240.0).round() as usize {
            for i in first.saturating_sub(1).max(1)..=last.min(self.width.saturating_sub(3)) {
                let s = self.loose[i].max(self.loose[i + 1]);
                let (hi, lo) = if self.depth[i] > self.depth[i + 1] { (i, i + 1) } else { (i + 1, i) };
                let flow = (self.depth[hi] - self.depth[lo]) * 0.2 * s;
                if flow > 0.05 {
                    self.loose[lo] = self.loose[lo].max(s * 0.9);
                }
                let mass = self.cut(hi, self.depth[hi] - flow, 0.0);
                self.mass[lo] += mass;
                self.depth[lo] += flow;
            }
        }
        true
    }

    /// The snow that falls fills it again.
    pub(crate) fn build_up(&mut self, dt: f64) {
        let k = 1.0 - (-dt / 38.0).exp();
        for c in 0..self.width {
            self.add(c, (self.full[c] - self.depth[c]).max(0.0) * k, 1.0);
        }
    }
}

/// How many steps a column's growth is kept in.
const STAGES: usize = 32;

/// Snow that grows over minutes, which the pointer digs into: each column
/// goes through its stages, and what is dug takes it back some.
pub(crate) struct Field {
    pub(crate) width: usize,
    pub(crate) depth: Vec<f64>,
    fall: Vec<f64>,
    cut_to: Vec<f64>,
    stage: Vec<f64>,
    scale: Vec<f64>,
    by_stage: Vec<[f64; STAGES + 1]>,
}

impl Field {
    /// `height` is a column's at a stage, 0 to 1. What lies in `prev`
    /// stays, for the new width.
    fn new(width: usize, height: impl Fn(usize, f64) -> f64, prev: Option<&Field>) -> Field {
        let prev = prev.filter(|p| p.width > 0);
        let old = |c: usize| prev.map_or(0.0, |p| c as f64 * p.width as f64 / width as f64);
        let by_stage = (0..width)
            .map(|c| {
                let mut steps = [0.0; STAGES + 1];
                for r in 1..=STAGES {
                    steps[r] = height(c, r as f64 / STAGES as f64).max(steps[r - 1] + 1e-4);
                }
                steps
            })
            .collect();
        let mut f = Field {
            width,
            depth: vec![0.0; width],
            fall: vec![0.0; width],
            cut_to: vec![f64::INFINITY; width],
            stage: (0..width)
                .map(|c| {
                    let at = old(c);
                    let lo = prev.map_or(0.0, |p| p.stage[at as usize]);
                    lerp(lo, prev.and_then(|p| p.stage.get(at as usize + 1).copied()).unwrap_or(lo), at.fract())
                })
                .collect(),
            scale: (0..width).map(|c| prev.map_or(1.0, |p| p.scale[old(c) as usize])).collect(),
            by_stage,
        };
        f.round_dug();
        f.grow(0.0);
        f
    }

    /// The highest it gets from column `a` to `b`.
    fn peak(&self, a: usize, b: usize) -> f64 {
        self.by_stage[a.min(self.width)..b.clamp(a.min(self.width), self.width)].iter().map(|s| s[STAGES]).fold(1.0, f64::max)
    }

    /// Moves each column's share of its height to `target`: at once to
    /// less, over `tau` to more.
    fn scale_toward(&mut self, target: impl Fn(usize) -> f64, dt: f64, tau: f64) {
        let (fast, slow) = (1.0 - (-dt / 0.04).exp(), 1.0 - (-dt / tau).exp());
        let mut changed = false;
        for c in 0..self.width {
            let d = target(c).clamp(1e-4, 1.0) - self.scale[c];
            changed |= d > self.scale[c] * 0.02;
            self.scale[c] += d * if d < 0.0 { fast } else { slow };
        }
        if changed {
            self.round_dug();
        }
    }

    /// Each column goes `rate` of the way to its full height.
    fn grow(&mut self, rate: f64) {
        for c in 0..self.width {
            self.stage[c] += (STAGES as f64 - self.stage[c]) * rate;
            let s = (self.stage[c].max(0.0) as usize).min(STAGES - 1);
            let by = &self.by_stage[c];
            self.depth[c] = self.scale[c] * (by[s] + (by[s + 1] - by[s]) * (self.stage[c] - s as f64));
        }
    }

    /// The pointer goes through between columns `left` and `right`, `depth`
    /// up from the ground.
    fn dig(&mut self, left: f64, right: f64, depth: f64) {
        let n = self.width as f64;
        let (a, b) = ((left - 14.0).clamp(0.0, n) as usize, (right + 14.0).clamp(0.0, n) as usize);
        if depth < -14.0 || !self.depth[a.min(b)..b].iter().any(|d| *d > (depth - 12.0).max(0.5)) {
            return;
        }
        for c in 0..self.width {
            let x = c as f64;
            let out = (left - 10.0 - x).max(x - right - 10.0).max(0.0);
            let to = (depth - 26.0).max(0.0) + 1.5 * (out.hypot(9.0) - 9.0);
            if to < self.depth[c] {
                self.cut_to[c] = self.cut_to[c].min(to);
            }
        }
    }

    /// Keeps what a stack of balls stands on.
    pub(crate) fn spare(&mut self, mid: f64, half: f64, depth: f64) {
        for (c, to) in self.cut_to.iter_mut().enumerate() {
            *to = to.max(depth - 0.9 * ((c as f64 - mid).abs() - half).max(0.0));
        }
    }

    /// What was dug under falls in. Gives `on_fall` the column, how much
    /// fell, how deep it was, and how far it still goes.
    fn cave_in(&mut self, dt: f64, mut on_fall: impl FnMut(usize, f64, f64, f64)) {
        let Some(first) = self.cut_to.iter().position(|v| v.is_finite()) else { return };
        let last = self.cut_to.iter().rposition(|v| v.is_finite()).unwrap_or(first);
        for c in first..=last {
            let gap = self.depth[c] - self.cut_to[c];
            self.fall[c] += 4200.0 * dt;
            let drop = gap.min((170.0 + self.fall[c]) * dt);
            if drop > 0.0 {
                on_fall(c, drop, self.depth[c], gap * 0.7);
                self.depth[c] -= drop;
            }
            if drop >= gap {
                self.cut_to[c] = f64::INFINITY;
                self.fall[c] = 0.0;
            }
        }
        let end = (self.width - 1).min(last + 50);
        let d = &mut self.depth;
        for _ in 0..144 {
            for c in first.saturating_sub(50).max(1)..end {
                d[c] = d[c].min((d[c - 1] + d[c + 1]) / 2.0 + 0.012);
            }
        }
        for c in 0..self.width {
            self.lower(c, self.depth[c]);
        }
    }

    /// Takes up to `amount` off a column; how much it was.
    pub(crate) fn take(&mut self, c: usize, amount: f64) -> f64 {
        let amount = amount.min(self.depth[c]);
        if amount <= 0.0 {
            return 0.0;
        }
        self.lower(c, self.depth[c] - amount);
        amount
    }

    pub(crate) fn add(&mut self, c: usize, amount: f64) {
        let room = self.by_stage[c][STAGES] * self.scale[c] - self.depth[c];
        self.stage[c] = STAGES as f64;
        self.lower(c, self.depth[c] + room.min(amount * (room / 20.0).min(1.0)));
    }

    fn round_dug(&mut self) {
        let rates: Vec<f64> = self.by_stage.iter().zip(&self.scale).map(|(s, k)| 32.0 / (s[STAGES] * k * 24.0)).collect();
        round_profile(&mut self.stage, &rates);
    }

    /// Sets a column's depth, and the stage that goes with it.
    fn lower(&mut self, c: usize, depth: f64) {
        let by = &self.by_stage[c];
        let scaled = depth / self.scale[c];
        let mut s = (self.stage[c].max(0.0) as usize).min(STAGES - 1);
        while s > 0 && by[s] > scaled {
            s -= 1;
        }
        self.stage[c] = s as f64 + (scaled - by[s]).max(0.0) / (by[s + 1] - by[s]);
        self.depth[c] = depth;
    }
}

/// A grain the pointer threw up, in the page's own points.
pub(crate) struct Grain {
    pub(crate) shape: usize,
    pub(crate) size: f64,
    pub(crate) x: f64,
    pub(crate) y: f64,
    vx: f64,
    vy: f64,
    drag: f64,
    pub(crate) left: f64,
}

/// The room the page leaves the snow.
#[derive(Clone, Copy, Default)]
pub(crate) struct Room {
    /// Over the box, and beside `over`, what stands right above it: from
    /// and to where, and how much is free there.
    pub(crate) above: f64,
    pub(crate) over: Option<(f64, f64, f64)>,
    /// Between the page's last thing and its foot.
    pub(crate) below: f64,
}

/// The snow on the box, along the page's foot, and in the air between.
pub(crate) struct Pile {
    pub(crate) on_box: Field,
    pub(crate) ground: Field,
    ground_depth: f64,
    pub(crate) grains: Vec<Grain>,
    rng: SmallRng,
    hand: Moving,
    hand_at: f64,
    unthrown: f64,
}

impl Pile {
    pub(crate) fn new() -> Pile {
        let none = || Field::new(0, |_, _| 0.0, None);
        Pile { on_box: none(), ground: none(), ground_depth: 0.0, grains: vec![], rng: rand::make_rng(), hand: Moving::default(), hand_at: 0.0, unthrown: 0.0 }
    }

    pub(crate) fn fit_box(&mut self, width: usize) {
        self.on_box = Field::new(width, |c, stage| box_height(c as f64, width as f64, stage), Some(&self.on_box));
    }

    pub(crate) fn fit_ground(&mut self, width: usize, page: f64) {
        let depth = (page * 0.23).round();
        if width != self.ground.width || depth != self.ground_depth {
            self.ground_depth = depth;
            let heights: Vec<f64> = (0..width).map(|c| ground_height(c as f64, width as f64)).collect();
            self.ground = Field::new(width, |c, stage| depth * heights[c] * stage, Some(&self.ground));
        }
    }

    /// Neither grows over what is on the page.
    pub(crate) fn keep_within(&mut self, room: Room, dt: f64, typing: bool) {
        let f = &mut self.on_box;
        let high = (room.above - 20.0) / f.peak(0, f.width);
        let (a, b, low) = room.over.map_or((0.0, 0.0, high), |(a, b, free)| (a, b, (free / f.peak(a.max(0.0) as usize, b.max(0.0) as usize)).min(high)));
        f.scale_toward(|c| low + (high.min(1.0) - low) * smooth(0.0, 110.0, (a - c as f64).max(c as f64 - b)), dt, 10.0);
        let g = &mut self.ground;
        let cap = if room.below < 24.0 { 0.0 } else { ((room.below - 12.0) / g.peak(0, g.width)).min(1.0) };
        g.scale_toward(|_| cap, dt, if typing { f64::INFINITY } else { 20.0 });
    }

    /// `at`: how long it has snowed. The ground stays bare for the first
    /// ten minutes.
    pub(crate) fn grow(&mut self, dt: f64, at: f64) {
        self.on_box.grow(1.0 - (-dt / 360.0).exp());
        self.ground.grow(1.0 - (-(at - 600.0).clamp(0.0, dt) / 1080.0).exp());
    }

    /// The pointer goes from `from` to (`x`, `y`) at the time `at`; `pushed`
    /// is where on the box the ball is that it pushes.
    pub(crate) fn dig(&mut self, from: f64, x: f64, y: f64, at: f64, origin: (f64, f64), page: f64, pushed: Option<f64>) {
        let was = self.hand;
        let ms = ((at - self.hand_at) * 1000.0).max(4.0);
        let ease = |v: f64, d: f64| if ms > 200.0 { 0.0 } else { v + ((d / ms * 1000.0).clamp(-1500.0, 1500.0) - v) * (1.0 - (-ms / 30.0).exp()) };
        self.hand = Moving { x, z: y, vx: ease(was.vx, x - was.x), vz: ease(was.vz, y - was.z) };
        self.hand_at = at;
        let (lo, hi) = (from.min(x), from.max(x));
        let (a, b) = (lo - origin.0, hi - origin.0);
        self.on_box.dig(pushed.map_or(a, |p| a.min(p)), pushed.map_or(b, |p| b.max(p)), origin.1 - y + if pushed.is_some() { 14.0 } else { 0.0 });
        self.ground.dig(lo, hi, page - y);
    }

    /// `over_box`: whether a point of the page is behind the message box.
    pub(crate) fn step(&mut self, dt: f64, clock: f64, origin: (f64, f64), page: f64, over_box: impl Fn(f64, f64) -> bool) {
        let h = dt.min(1.0 / 30.0);
        let mut thrown = vec![];
        self.on_box.cave_in(h, |c, amount, depth, spread| thrown.push((amount, origin.0 + c as f64, origin.1 - 7.0 - depth, spread)));
        self.ground.cave_in(h, |c, amount, depth, spread| thrown.push((amount, c as f64, page - depth, spread)));
        for (area, x, y, spread) in thrown {
            self.throw(area, x, y, spread);
        }
        self.grains.retain_mut(|g| {
            g.vx += (34.0 * (g.y / 37.0 + clock * 1.7).sin() - g.vx) * g.drag * h;
            g.vy += ((26.0 * (g.x / 43.0 - clock).sin() - g.vy) * g.drag + 430.0) * h;
            g.x += g.vx * h;
            g.y += g.vy * h;
            g.left -= h;
            g.left > 0.0 && !over_box(g.x, g.y)
        });
    }

    fn throw(&mut self, area: f64, x: f64, from_y: f64, spread: f64) {
        let hand = self.hand;
        let speed = hand.vx.hypot(hand.vz);
        self.unthrown += area * 0.14;
        while self.unthrown > 0.0 && self.grains.len() < 7000 {
            let mass = (1.0 + self.rng.random::<f64>().powi(3) * 12.0).floor();
            let lead = 0.2 + self.rng.random::<f64>() * 0.6;
            let y = from_y + self.rng.random::<f64>() * spread;
            let vx = hand.vx * lead + (x - hand.x) * 1.1 + (self.rng.random::<f64>() - 0.5) * 70.0;
            let vy = hand.vz.min(0.0) * lead - (50.0 + speed * 0.36) * (0.25 + self.rng.random::<f64>() * 0.75);
            if let Some((shape, size)) = crumb_look(&mut self.rng, mass) {
                let drag = if mass < 3.0 { 4.0 + self.rng.random::<f64>() * 4.0 } else { 2.2 + self.rng.random::<f64>() * 0.5 };
                self.grains.push(Grain { shape, size, x, y, vx: vx * 0.32, vy: vy * 0.32, drag, left: 0.32 + self.rng.random::<f64>() * 0.4 + self.rng.random::<f64>() * 0.11 });
            }
            self.unthrown -= mass * 5.0;
        }
        self.unthrown = self.unthrown.min(0.0);
    }
}
