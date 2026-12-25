//! The dot scope: a voice as two traces that cross like a braid, on a grid
//! of lights whose glow fades behind them.
//!
//! A port to Rust and egui of the one OpenCode's phone app draws while it
//! dictates (`DotScopeSimulation.swift` and `DotScopeShaders.metal` in
//! github.com/anomalyco/opencode-mobile), with its numbers; left out are
//! what only its calls use, and the soft glow behind its buttons. Its
//! license:
//!
//! MIT License
//!
//! Copyright (c) 2026 Anomaly
//!
//! Permission is hereby granted, free of charge, to any person obtaining a copy
//! of this software and associated documentation files (the "Software"), to deal
//! in the Software without restriction, including without limitation the rights
//! to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
//! copies of the Software, and to permit persons to whom the Software is
//! furnished to do so, subject to the following conditions:
//!
//! The above copyright notice and this permission notice shall be included in all
//! copies or substantial portions of the Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
//! IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
//! FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
//! AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
//! LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
//! OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
//! SOFTWARE.

use eframe::egui::{self, Color32, Pos2, Rect, Ui, pos2, vec2};
use std::f32::consts::TAU;

/// Steps a second, and how many of them make one beam that lights the
/// grid.
const RATE: f32 = 240.0;
const BEAM_EVERY: u32 = 4;
/// Points between two lights.
const PITCH: f32 = 3.5;
/// How much of a voice each trace remembers (steps), so that it rolls
/// along the scope at `ROLL` points a second.
const HISTORY: usize = 512;
const ROLL: f32 = 430.0;
/// The four waves each trace is made of: cycles across the scope, cycles
/// a second and size.
const WAVES: [f32; 4] = [3.3, 5.7, 9.1, 13.7];
const SPEEDS: [f32; 4] = [0.8, 1.25, 1.85, 2.6];
const SIZES: [f32; 4] = [0.55, 0.42, 0.3, 0.2];
/// The slow braid under them, cycles across the scope.
const BRAID: f32 = 2.2;
/// The traces are flat this near the ends, and the lights fade out.
const FLAT: f32 = 46.0;
const FADE: f32 = 24.0;
/// A light fades in two stages: at once, and slower and dimmer.
const HEAD: f32 = 0.15;
const TAIL: f32 = 0.6;
const TAIL_LIGHT: f32 = 0.55;
/// How much a beam that moves fast is dimmer.
const DWELL: f32 = 0.55;
/// Points of a trace for each column of lights.
const SUB: usize = 3;

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// How much of the way there a step of `h` seconds goes, `t` being the
/// time it takes.
fn ease(h: f32, t: f32) -> f32 {
    1.0 - (-h / t).exp()
}

struct Trace {
    level: f32,
    /// Builds up over phrases.
    store: f32,
    energy: f32,
    /// The spectrum the level stands in for, in 16 bands.
    bands: [f32; 16],
    envelope: f32,
    amp: f32,
    amp_speed: f32,
    phases: [f32; 4],
    /// For each step: the size, then each wave's.
    past: Vec<[f32; 5]>,
    head: usize,
    ys: Vec<f32>,
    ys_before: Vec<f32>,
    speed: Vec<f32>,
    light: Vec<f32>,
}

impl Trace {
    fn new(phases: [f32; 4]) -> Trace {
        Trace { level: 0.0, store: 0.0, energy: 0.0, bands: [0.0; 16], envelope: 0.0, amp: 0.0, amp_speed: 0.0, phases, past: vec![[0.0; 5]; HISTORY], head: 0, ys: vec![], ys_before: vec![], speed: vec![], light: vec![] }
    }

    fn step(&mut self, raw: f32, time: f32, live: f32) {
        let h = 1.0 / RATE;
        self.level += (raw - self.level) * ease(h, if raw > self.level { 0.035 } else { 0.095 });
        self.store += (1.75 * self.level * self.level - self.store / 1.8) * h;
        self.energy = 1.0 - (-self.store * 1.45).exp();
        for (j, band) in self.bands.iter_mut().enumerate() {
            let j = j as f32;
            let x = raw * (0.55 + 0.45 * (j * 0.9 + time * 7.0 + (time * 3.1 + j).sin()).sin());
            *band += (x - *band) * ease(h, if x > *band { 0.025 } else { 0.14 });
        }
        self.envelope += (self.level - self.envelope) * ease(h, if self.level > self.envelope { 0.022 } else { 0.15 });
        // A struck spring: a little past the mark, then back.
        let (w, z) = (TAU * 6.5, 0.52);
        self.amp_speed += (-w * w * (self.amp - self.envelope) - 2.0 * z * w * self.amp_speed) * h;
        self.amp += self.amp_speed * h;
        let go = 0.6 + 1.1 * (self.envelope * 1.6).min(1.0);
        for (p, s) in self.phases.iter_mut().zip(SPEEDS) {
            *p = (*p + h * TAU * s * go) % TAU;
        }
        let groups: Vec<f32> = self.bands.chunks(4).map(|c| c.iter().sum::<f32>() / 4.0).collect();
        let mean = groups.iter().sum::<f32>() / 4.0;
        let a = self.amp.max(0.0) * live;
        let of = |c: usize| a * SIZES[c] * (0.35 + 0.65 * (groups[c] / (mean + 0.06)).min(2.0));
        self.past[self.head] = [a, of(0), of(1), of(2), of(3)];
        self.head = (self.head + 1) % HISTORY;
    }

    /// Its sizes `delay` seconds ago.
    fn at(&self, delay: f32) -> [f32; 5] {
        let d = (delay * RATE).min((HISTORY - 2) as f32);
        let (i, k) = (d as usize, d.fract());
        let a = (self.head + 2 * HISTORY - 1 - i) % HISTORY;
        let (a, b) = (self.past[a], self.past[(a + HISTORY - 1) % HISTORY]);
        std::array::from_fn(|c| lerp(a[c], b[c], k))
    }
}

/// The grid of lights in a rectangle, in pixels.
#[derive(Clone, Copy, PartialEq)]
struct Grid {
    cols: usize,
    rows: usize,
    pitch: f32,
    left: f32,
    top: f32,
}

impl Grid {
    fn of(w: f32, h: f32, ppp: f32) -> Grid {
        let pitch = (PITCH * ppp).round().max(3.0);
        // (Odd, so a flat trace is on one row.)
        let rows = ((h / pitch) as usize).max(3);
        let rows = rows - (rows + 1) % 2;
        let cols = ((w / pitch) as usize).max(2);
        Grid { cols, rows, pitch, left: ((w - cols as f32 * pitch) / 2.0).floor(), top: ((h - rows as f32 * pitch) / 2.0).floor() }
    }
}

pub(crate) struct Scope {
    traces: [Trace; 2],
    braid: f32,
    time: f32,
    steps: u32,
    live: f32,
    owed: f32,
    drawn: Option<f64>,
    grid: Option<Grid>,
    head: Vec<[f32; 2]>,
    tail: Vec<[f32; 2]>,
    /// How each trace lights each light, and how fresh that is.
    lit: Vec<[f32; 3]>,
    sprite: Option<egui::TextureHandle>,
}

impl Default for Scope {
    fn default() -> Scope {
        Scope {
            traces: [Trace::new([0.1, 1.7, 3.3, 4.6]), Trace::new([2.4, 0.6, 5.1, 1.9])],
            braid: 0.0,
            time: 0.0,
            steps: 0,
            live: 0.0,
            owed: 0.0,
            drawn: None,
            grid: None,
            head: vec![],
            tail: vec![],
            lit: vec![],
            sprite: None,
        }
    }
}

impl Scope {
    /// Draws it in `rect`, following a voice as loud as `level` (0 to 1),
    /// its lights `color`, and `bright` where a trace burns.
    pub(crate) fn show(&mut self, ui: &Ui, rect: Rect, level: f32, color: Color32, bright: Color32) {
        let ppp = ui.ctx().pixels_per_point();
        // (On whole pixels, so every light is the same.)
        let min = pos2((rect.left() * ppp).round(), (rect.top() * ppp).round());
        let (w, h) = (rect.width() * ppp, rect.height() * ppp);
        let grid = Grid::of(w, h, ppp);
        if self.grid != Some(grid) {
            self.grid = Some(grid);
            let n = grid.cols * grid.rows;
            (self.head, self.tail, self.lit) = (vec![[0.0; 2]; n], vec![[0.0; 2]; n], vec![[0.0; 3]; n]);
            let samples = (grid.cols - 1) * SUB + 1;
            for t in &mut self.traces {
                for v in [&mut t.ys, &mut t.ys_before, &mut t.speed, &mut t.light] {
                    *v = vec![0.0; samples];
                }
            }
        }
        let now = ui.input(|i| i.time);
        self.owed += self.drawn.replace(now).map_or(0.0, |t| (now - t).clamp(0.0, 0.1) as f32);
        while self.owed >= 1.0 / RATE {
            self.owed -= 1.0 / RATE;
            self.step(level, grid, ppp);
        }
        self.paint(ui, min, grid, ppp, w, h, color, bright);
    }

    fn step(&mut self, level: f32, grid: Grid, ppp: f32) {
        let h = 1.0 / RATE;
        for (k, t) in self.traces.iter_mut().enumerate() {
            t.step(level * [1.0, 0.85][k], self.time, self.live);
        }
        self.live += (1.0 - self.live) * ease(h, 0.55);
        let energy = self.traces[0].energy.max(self.traces[1].energy);
        self.braid = (self.braid + h * TAU * (0.14 + 0.22 * energy)) % TAU;
        self.time += h;
        self.steps += 1;
        if self.steps.is_multiple_of(BEAM_EVERY) {
            self.trace(grid, ppp);
            self.beam(grid);
        }
    }

    /// Where both traces run now, and how bright.
    fn trace(&mut self, grid: Grid, ppp: f32) {
        let width = grid.cols as f32 * grid.pitch / ppp;
        let mid = (grid.rows - 1) as f32 / 2.0;
        let half = mid - 0.55;
        let breath = 0.5 + 0.5 * (self.time * TAU / 5.5).sin();
        let rest = (0.55 + 0.35 * breath) * (0.4 + 0.6 * self.live);
        let hb = BEAM_EVERY as f32 / RATE;
        for (k, t) in self.traces.iter_mut().enumerate() {
            let sign = if k == 0 { 1.0 } else { -1.0 };
            for s in 0..t.ys.len() {
                let x = (s as f32 / SUB as f32 + 0.5) * grid.pitch / ppp;
                // (How far from the end this voice comes from.)
                let own = if k == 0 { x } else { width - x };
                let ends = smooth(0.0, FLAT, x).min(smooth(0.0, FLAT, width - x));
                let reach = 1.0 - 0.8 * smooth(100.0, (width - 16.0).max(101.0), own);
                let past = t.at(own / ROLL);
                let spread: f32 = (0..4).map(|c| past[1 + c] * (TAU * WAVES[c] * own / width - t.phases[c]).sin()).sum();
                let braid = (rest + half * 0.55 * past[0] * reach) * (TAU * BRAID * x / width - self.braid).sin();
                let y = half * ((braid + half * 0.7 * spread * reach) / half).tanh() * ends;
                t.ys[s] = mid - sign * y;
                t.light[s] = (0.3 + 0.7 * (past[0] * 1.8).min(1.0)) * (0.3 + 0.7 * (1.0 - smooth(110.0, (width - 6.0).max(111.0), own))) * (0.45 + 0.55 * ends);
            }
            let last = t.ys.len() - 1;
            for s in 0..=last {
                t.speed[s] += ((t.ys[s] - t.ys_before[s]).abs() / hb - t.speed[s]) * ease(hb, 0.05);
                let slope = (t.ys[(s + 1).min(last)] - t.ys[s.saturating_sub(1)]) * SUB as f32 / 2.0;
                let slow = 1.0 / ((1.0 + t.speed[s] / 22.0) * (1.0 + 0.22 * slope * slope)).sqrt();
                t.light[s] *= 1.0 - DWELL + DWELL * slow;
            }
            t.ys_before.copy_from_slice(&t.ys);
        }
    }

    /// Lights the grid from the traces: each light by the nearest point of
    /// each, over what is left of its glow.
    fn beam(&mut self, grid: Grid) {
        let hb = BEAM_EVERY as f32 / RATE;
        let (head_keep, tail_keep) = ((-hb / HEAD).exp(), (-hb / TAIL).exp());
        let dx = 1.0 / SUB as f32;
        for i in 0..grid.cols {
            let from = i.saturating_sub(3) * SUB;
            let to = ((i + 3) * SUB).min((grid.cols - 1) * SUB);
            for j in 0..grid.rows {
                let n = j * grid.cols + i;
                let (mut now, mut total) = (0.0, 0.0);
                for (k, t) in self.traces.iter().enumerate() {
                    let (mut best, mut near) = (1e9f32, i * SUB);
                    for s in from..to {
                        let dy = t.ys[s + 1] - t.ys[s];
                        let (px, py) = (i as f32 - s as f32 * dx, j as f32 - t.ys[s]);
                        let along = ((px * dx + py * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                        let (ex, ey) = (px - along * dx, py - along * dy);
                        let d = ex * ex + ey * ey;
                        if d < best {
                            (best, near) = (d, s);
                        }
                    }
                    let core = (-best / 0.25).exp();
                    let instant = (core + 0.5 * (-best.sqrt() / 0.8).exp()).min(1.2) * t.light[near];
                    let core = core * t.light[near];
                    self.head[n][k] = (self.head[n][k] * head_keep).max(core);
                    self.tail[n][k] = (self.tail[n][k] * tail_keep).max(core);
                    let light = instant.max(self.head[n][k]).max(TAIL_LIGHT * self.tail[n][k]);
                    self.lit[n][k] = light;
                    now += instant;
                    total += light;
                }
                self.lit[n][2] = (now / total.max(1e-4)).min(1.0);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint(&mut self, ui: &Ui, min: Pos2, grid: Grid, ppp: f32, w: f32, h: f32, color: Color32, bright: Color32) {
        // Every light is this one soft disc, sized and colored.
        let sprite = self.sprite.get_or_insert_with(|| {
            const N: usize = 16;
            let px = (0..N * N).map(|i| {
                let (x, y) = ((i % N) as f32 - 7.5, (i / N) as f32 - 7.5);
                let a = (7.0 - (x * x + y * y).sqrt() + 0.5).clamp(0.0, 1.0);
                Color32::from_white_alpha((a * 255.0) as u8)
            });
            ui.ctx().load_texture("dot-scope", egui::ColorImage::new([N, N], px.collect()), egui::TextureOptions::LINEAR)
        });
        let mut mesh = egui::Mesh::with_texture(sprite.id());
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        for j in 0..grid.rows {
            let y = grid.top + (j as f32 + 0.5) * grid.pitch;
            let off = ((y / h - 0.5).abs() * 2.0).min(1.0);
            let unlit = 0.06 * (1.0 - 0.7 * smooth(0.35, 0.95, off)) * (0.5 + 0.5 * self.live);
            for i in 0..grid.cols {
                let x = grid.left + (i as f32 + 0.5) * grid.pitch;
                let window = smooth(0.0, FADE, x.min(w - x) / ppp);
                let [a, b, fresh] = self.lit[j * grid.cols + i];
                let p = (1.0 - (1.0 - a.min(1.0)) * (1.0 - b.min(1.0))).clamp(1e-5, 1.0);
                let alpha = (unlit + (0.96 - unlit) * p.powf(0.9 * lerp(1.4, 1.0, fresh))) * window;
                if alpha < 0.004 {
                    continue;
                }
                let r = (0.25 + 0.17 * p.powf(0.6)) * lerp(1.0, lerp(0.82, 1.0, fresh), smooth(0.03, 0.2, p)) * grid.pitch;
                let core = (p * p * 1.1).min(0.9) * lerp(0.3, 1.0, fresh);
                let c = oak_sdk::theme::mix(color, bright, core).gamma_multiply(alpha);
                let at = pos2((min.x + x) / ppp, (min.y + y) / ppp);
                mesh.add_rect_with_uv(Rect::from_center_size(at, vec2(2.0, 2.0) * ((r + 0.3) * 8.0 / 7.0) / ppp), uv, c);
            }
        }
        ui.painter().add(mesh);
    }
}
