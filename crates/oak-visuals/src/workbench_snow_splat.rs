//! A snowball thrown at Clawd as he flies by in his sleigh (with both
//! `Settings::snow` and `Settings::festive`, on New tabs) splatters red, as
//! the mascot plugin's Clawd does when he is banged into a wall: a splotch
//! runs down him, and drops fly off and stain the snow they land on.
//!
//! Drops and stains are in the page's own points, spots in the sleigh's
//! sprite pixels, so that they stay on him.

use crate::workbench_festive::Rider;
use eframe::egui::{Color32, Mesh, Painter, Pos2, Rect, Vec2, vec2};
use rand::{RngExt, rngs::SmallRng};
use std::collections::HashMap;
use std::f32::consts::TAU;

/// The mascot plugin's red.
pub const BLOOD: Color32 = Color32::from_rgb(170, 8, 16);
/// How long it stays, in seconds, the last `FADE` of it fading.
const STAYS: f64 = 10.0;
const FADE: f64 = 2.5;
const GRAVITY: f32 = 900.0;
const WINCE: f64 = 0.5;

struct Drop {
    at: Pos2,
    vel: Vec2,
    size: f32,
    born: f64,
    life: f32,
}

/// Where a drop landed on the snow: it stays on top as that rises or goes.
struct Stain {
    x: f32,
    size: f32,
    born: f64,
}

/// A splotch on him: its pixels, and how long after `born` each shows.
struct Spot {
    cells: HashMap<(i32, i32), f32>,
    born: f64,
}

impl Spot {
    fn put(&mut self, x: f32, y: f32, delay: f32) {
        let d = self.cells.entry((x.floor() as i32, y.floor() as i32)).or_insert(delay);
        *d = d.min(delay);
    }

    /// A blob with a ragged edge.
    fn blob(&mut self, c: Vec2, r: f32, rng: &mut SmallRng) {
        let n = r.ceil() as i32;
        for y in -n..=n {
            for x in -n..=n {
                let d = vec2(x as f32, y as f32).length() / r;
                if d < 0.7 || d < 1.0 && rng.random::<f32>() < 0.55 {
                    self.put(c.x + x as f32, c.y + y as f32, 0.0);
                }
            }
        }
    }
}

/// How much of what came to be `age` ago still shows.
fn fading(age: f64) -> f32 {
    ((STAYS - age) / FADE).clamp(0.0, 1.0) as f32
}

#[derive(Default)]
pub struct Splat {
    drops: Vec<Drop>,
    stains: Vec<Stain>,
    spots: Vec<Spot>,
    /// When he was last hit, and how far that knocks the sleigh.
    knock: Option<(f64, f32)>,
    /// How often he was hit since the sleigh last went down.
    hits: usize,
    /// The crossing on which it did: it is gone for the rest of that.
    down: Option<f64>,
}

impl Splat {
    /// This many bring the sleigh down.
    pub const HITS: usize = 5;

    /// Whether the sleigh has had enough: then it is gone from the sky till
    /// its next crossing.
    pub fn downs(&mut self, rider: &Rider) -> bool {
        let down = self.hits >= Self::HITS;
        if down {
            (self.hits, self.down) = (0, Some(rider.crossing));
        }
        down
    }

    pub fn is_down(&self, crossing: f64) -> bool {
        self.down == Some(crossing)
    }

    /// How badly the sleigh smokes, 0 to 1.
    pub fn smokes(&self) -> f32 {
        self.hits.saturating_sub(2) as f32 / (Self::HITS - 3) as f32
    }

    /// Drops fly up from `at`, all round.
    pub fn gush(&mut self, at: Pos2, many: usize, size: f32, now: f64, rng: &mut SmallRng) {
        for _ in 0..many {
            let vel = Vec2::angled(-TAU / 4.0 + (rng.random::<f32>() - 0.5) * 2.8) * (90.0 + 380.0 * rng.random::<f32>());
            self.drops.push(Drop { at, vel, size: size * (1.0 + rng.random::<f32>()), born: now, life: 1.0 + rng.random::<f32>() });
        }
    }

    /// A ball going `vel` hit him at `at`, `k` (0 to 1) hard. Both he and
    /// `at` are where they are on the page.
    pub fn hit(&mut self, rider: &Rider, at: Pos2, vel: Vec2, k: f32, now: f64, rng: &mut SmallRng) {
        self.hits += 1;
        let ran = |rng: &mut SmallRng, lo: f32, hi: f32| lo + rng.random::<f32>() * (hi - lo);
        self.knock = Some((now, (2.0 + 3.0 * k) * rider.px() * if vel.y < 0.0 { -1.0 } else { 1.0 }));

        // Drops fan out back the way the ball came, fastest in the middle.
        let back = (-vel).angle();
        for _ in 0..18 + (k * 30.0) as usize {
            let spread = rng.random::<f32>() - 0.5;
            let speed = rider.px() * ran(rng, 60.0, 220.0) * (0.7 + k) * (1.0 - spread.abs());
            self.drops.push(Drop {
                at,
                vel: Vec2::angled(back + spread * 2.8) * speed + vec2(rider.vx, 0.0),
                size: rider.px() * [1.0, 1.0, 1.5, 2.0][rng.random_range(0..4)],
                born: now,
                life: ran(rng, 0.9, 1.8),
            });
        }

        // On him, a little in from where it hit, with smaller blobs and
        // specks round it, and drips running down.
        let hit = rider.cell(at);
        let c = hit + (Rider::MIDDLE - hit) * 0.4;
        let r = 3.0 + 2.5 * k;
        let mut spot = Spot { cells: HashMap::new(), born: now };
        spot.blob(c, r, rng);
        for _ in 0..2 + (k * 3.0) as usize {
            let to = c + Vec2::angled(ran(rng, 0.0, TAU)) * ran(rng, r * 0.7, r * 1.4);
            let small = ran(rng, 1.0, 2.2);
            spot.blob(to, small, rng);
        }
        for _ in 0..5 + (k * 5.0) as usize {
            let to = c + Vec2::angled(ran(rng, 0.0, TAU)) * ran(rng, r * 1.2, r * 2.2);
            spot.put(to.x, to.y, 0.0);
        }
        for _ in 0..2 + (k * 2.0) as usize {
            let (x, wait) = (c.x + ran(rng, -r, r) * 0.7, ran(rng, 0.1, 0.4));
            for i in 0..(r + ran(rng, 2.0, 4.0 + 4.0 * k)) as usize {
                spot.put(x, c.y + i as f32, wait + i as f32 * 0.07);
            }
        }
        self.spots.push(spot);
        self.spots.drain(..self.spots.len().saturating_sub(5));
        self.drops.drain(..self.drops.len().saturating_sub(400));
    }

    /// Moves the drops. `top`: how far down the page the snow on the box
    /// is at an `x`, if the box is there. Whether any are in the air.
    pub fn step(&mut self, now: f64, dt: f32, top: impl Fn(f32) -> Option<f32>) -> bool {
        let stains = &mut self.stains;
        self.drops.retain_mut(|d| {
            let from = d.at.y;
            d.vel.y += GRAVITY * dt;
            d.at += d.vel * dt;
            if top(d.at.x).is_some_and(|y| from <= y && d.at.y >= y) {
                stains.push(Stain { x: d.at.x, size: d.size, born: now });
                return false;
            }
            now - d.born < f64::from(d.life)
        });
        self.stains.drain(..self.stains.len().saturating_sub(300));
        self.stains.retain(|s| now - s.born < STAYS);
        self.spots.retain(|s| now - s.born < STAYS);
        !self.drops.is_empty()
    }

    /// Draws what isn't on him, on the page that starts at `min`.
    pub fn paint(&self, p: &Painter, min: Pos2, now: f64, top: impl Fn(f32) -> Option<f32>) {
        let mut mesh = Mesh::default();
        for s in &self.stains {
            if let Some(y) = top(s.x) {
                let r = Rect::from_min_size(min + vec2(s.x - s.size * 0.75, y), vec2(s.size * 1.5, s.size));
                mesh.add_colored_rect(r, BLOOD.gamma_multiply(fading(now - s.born)));
            }
        }
        for d in &self.drops {
            let t = ((now - d.born) as f32 / d.life).clamp(0.0, 1.0);
            mesh.add_colored_rect(Rect::from_center_size(min + d.at.to_vec2(), Vec2::splat(d.size)), BLOOD.gamma_multiply(1.0 - t.powi(3)));
        }
        p.add(mesh);
    }

    /// How red the sleigh's sprite pixel (`x`, `y`) is, 0 to 1.
    pub fn red(&self, x: usize, y: usize, now: f64) -> f32 {
        let cell = (x as i32, y as i32);
        let shows = |s: &&Spot| s.cells.get(&cell).is_some_and(|d| now - s.born >= f64::from(*d));
        self.spots.iter().rev().find(shows).map_or(0.0, |s| fading(now - s.born))
    }

    /// He was just hit: he shuts his eyes.
    pub fn winces(&self, now: f64) -> bool {
        self.knock.is_some_and(|(at, _)| now - at < WINCE)
    }

    /// How far the last hit has the sleigh off its way, in points down.
    pub fn sway(&self, now: f64) -> f32 {
        self.knock.map_or(0.0, |(at, far)| {
            let t = (now - at).max(0.0) as f32;
            far * (-4.0 * t).exp() * (13.0 * t).sin()
        })
    }
}
