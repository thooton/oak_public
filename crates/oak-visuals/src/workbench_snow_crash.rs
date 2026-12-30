//! Hit by enough snowballs (`Splat::HITS`), Clawd's sleigh goes down, as a
//! short film over the New tab: time slows, the reindeer tear loose and
//! bolt, the sleigh spins down burning into the snow on the message box and
//! blows up, and Clawd is thrown clear, to land in the snow head first.
//!
//! It takes no input, and starting to type takes the film's bars and dark
//! away. Everything is in the page's own points; times are the film's own
//! seconds, which don't all last as long (`pace`).

use crate::workbench_festive::{self as festive, Rider};
use crate::workbench_snow_drift::smooth;
use crate::workbench_snow_splat::{BLOOD, Splat};
use eframe::egui::{Color32, Mesh, Painter, Pos2, Rect, Stroke, Vec2, pos2, vec2};
use rand::{RngExt, rngs::SmallRng};
use std::f32::consts::{PI, TAU};

/// When the sleigh starts to fall, hits the snow, when Clawd does, when he
/// starts to sink into it, and the end.
const FALL: f32 = 0.25;
const HIT: f32 = 1.6;
const LAND: f32 = 2.9;
const SINK: f32 = 5.2;
const END: f32 = 5.8;
const GRAVITY: f32 = 760.0;
const MOST_BITS: usize = 1200;

/// What `Crash::step` came to.
pub enum Event {
    /// The sleigh blew up there.
    Blast(Pos2),
    /// Clawd landed there.
    Landed(Pos2),
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Fire,
    Smoke,
    Wood(Color32),
}

/// A square of fire, smoke or sleigh.
struct Bit {
    kind: Kind,
    at: Pos2,
    vel: Vec2,
    size: f32,
    age: f32,
    life: f32,
}

pub struct Crash {
    t: f32,
    rider: Rider,
    /// 1 or -1: where it was going.
    way: f32,
    /// The sleigh's middle when it was hit, and where it comes down.
    from: Pos2,
    to: Pos2,
    /// Where Clawd comes down.
    lands: Pos2,
    bits: Vec<Bit>,
    unlit: f32,
    /// How much of the film's bars and dark there is still, 1 to 0.
    veil: f32,
    typed: bool,
}

fn smooth32(from: f32, to: f32, x: f32) -> f32 {
    smooth(f64::from(from), f64::from(to), f64::from(x)) as f32
}

/// Thrown from `a`, `up` fast, to be at `b` after `total`: where it is
/// after `t`. (What pulls it down is as strong as that takes, so that it
/// stays on the page.)
fn arc(a: Pos2, b: Pos2, up: f32, t: f32, total: f32) -> Pos2 {
    let pull = ((b.y - a.y) / total + up) / total;
    pos2(a.x + (b.x - a.x) * t / total, a.y - up * t + pull * t * t)
}

/// How fast the film goes: slow as the sleigh is hit and as it blows up.
fn pace(t: f32) -> f32 {
    if t < FALL {
        0.2
    } else if (HIT - 0.06..HIT + 0.08).contains(&t) {
        0.3
    } else {
        1.0
    }
}

impl Crash {
    /// `box_x`: the message box's sides, on a page `page` large.
    pub fn new(rider: Rider, box_x: (f32, f32), page: Vec2) -> Crash {
        let way = rider.vx.signum();
        let from = rider.middle();
        let inside = |x: f32, edge: f32| x.clamp(box_x.0 + edge, (box_x.1 - edge).max(box_x.0 + edge));
        let to = inside(from.x + way * 190.0, 70.0);
        // Thrown on ahead, or back when there is no room there.
        let ahead = inside(to + way * 150.0, 30.0);
        let lands = if (ahead - to).abs() < 80.0 { inside(to - way * 150.0, 30.0) } else { ahead };
        Crash { t: 0.0, rider, way, from, to: pos2(to, page.y), lands: pos2(lands, page.y), bits: vec![], unlit: 0.0, veil: 1.0, typed: false }
    }

    pub fn done(&self) -> bool {
        self.t >= END && self.bits.is_empty()
    }

    fn sleigh(&self) -> (Pos2, f32) {
        let hit = |t: f32| self.from + vec2(self.rider.vx * t, 0.0);
        if self.t < FALL {
            return (hit(self.t), self.way * 0.5 * self.t * (self.t * 90.0).sin());
        }
        let (t, total) = (self.t - FALL, HIT - FALL);
        // Once round, and then on its nose.
        (arc(hit(FALL), self.to - vec2(0.0, 12.0), 45.0, t, total), self.way * (TAU + 0.7) * (t / total).powi(2))
    }

    /// `top`: how far down the page the snow is at an `x`.
    pub fn step(&mut self, dt: f32, typing: bool, page: Vec2, top: impl Fn(f32) -> Option<f32>, rng: &mut SmallRng) -> Option<Event> {
        self.typed |= typing;
        if self.typed {
            self.veil = (self.veil - dt * 4.0).max(0.0);
        }
        let dt = dt.min(0.05) * pace(self.t);
        let was = self.t;
        self.t += dt;
        let floor = |x: f32| top(x).unwrap_or(page.y - 4.0);
        if was < HIT {
            self.to.y = floor(self.to.x);
        }
        if self.t < SINK {
            self.lands.y = floor(self.lands.x);
        }

        for b in &mut self.bits {
            b.age += dt;
            match b.kind {
                Kind::Fire => b.vel = b.vel * (1.0 - 2.6 * dt) - vec2(0.0, 90.0 * dt),
                Kind::Smoke => {
                    b.vel = b.vel * (1.0 - 1.8 * dt) - vec2(0.0, 50.0 * dt);
                    b.size += 5.0 * dt;
                }
                Kind::Wood(_) => b.vel.y += GRAVITY * dt,
            }
            let y0 = b.at.y;
            b.at += b.vel * dt;
            if let Some(y) = top(b.at.x).filter(|y| b.kind != Kind::Smoke && y0 <= *y + 1.0 && b.at.y > *y) {
                b.at.y = y;
                b.vel = if b.vel.y > 120.0 { vec2(b.vel.x * 0.5, b.vel.y * -0.35) } else { Vec2::ZERO };
            }
        }
        self.bits.retain(|b| b.age < b.life);

        if self.t < HIT {
            // It burns, more and more.
            let (at, _) = self.sleigh();
            self.unlit += dt * (170.0 + 60.0 * self.t);
            while self.unlit >= 1.0 {
                self.unlit -= 1.0;
                let by = Vec2::angled(rng.random::<f32>() * TAU) * rng.random::<f32>() * 16.0;
                let kind = if rng.random::<f32>() < 0.55 { Kind::Fire } else { Kind::Smoke };
                self.add(kind, at + by, by * 1.5, rng);
            }
        }
        if was < HIT && self.t >= HIT {
            self.blow_up(rng);
            return Some(Event::Blast(self.to));
        }
        (was < LAND && self.t >= LAND).then_some(Event::Landed(self.lands))
    }

    fn add(&mut self, kind: Kind, at: Pos2, vel: Vec2, rng: &mut SmallRng) {
        if self.bits.len() >= MOST_BITS {
            return;
        }
        let r = rng.random::<f32>();
        let (size, life) = match kind {
            Kind::Fire => (3.0 + 5.0 * r, 0.3 + 0.6 * rng.random::<f32>()),
            Kind::Smoke => (4.0 + 6.0 * r, 0.8 + 1.2 * rng.random::<f32>()),
            Kind::Wood(_) => (self.rider.px() * (1.0 + r), 1.6 + 1.8 * rng.random::<f32>()),
        };
        self.bits.push(Bit { kind, at, vel, size, age: 0.0, life });
    }

    fn blow_up(&mut self, rng: &mut SmallRng) {
        let (at, angle) = self.sleigh();
        // (Out and up: what is under it is the message box.)
        let up = |rng: &mut SmallRng, wide: f32| Vec2::angled(-PI / 2.0 + (rng.random::<f32>() - 0.5) * wide);
        for (offset, color) in festive::splinters() {
            let from = at + festive::turned(offset * vec2(self.way, 1.0) * self.rider.px(), angle);
            let vel = up(rng, 2.9) * (110.0 + 430.0 * rng.random::<f32>());
            self.add(Kind::Wood(color), from, vel, rng);
        }
        for _ in 0..170 {
            let vel = up(rng, 3.6) * (30.0 + 480.0 * rng.random::<f32>().powi(2));
            self.add(Kind::Fire, at, vel, rng);
        }
        for _ in 0..70 {
            let vel = up(rng, 3.4) * (20.0 + 190.0 * rng.random::<f32>());
            self.add(Kind::Smoke, at, vel, rng);
        }
    }

    /// How far the blast shakes the page now.
    pub fn quake(&self) -> Vec2 {
        let t = self.t - HIT;
        if !(0.0..0.7).contains(&t) {
            return Vec2::ZERO;
        }
        let far = 9.0 * (1.0 - t / 0.7).powi(2);
        vec2((t * 71.0).sin() * far, (t * 89.0 + 1.0).sin() * far).round()
    }

    pub fn paint(&self, p: &Painter, area: Rect, now: f64, splat: &Splat) {
        let t = self.t;
        let veil = self.veil * smooth32(0.0, 0.07, t) * (1.0 - smooth32(SINK, END, t));
        let dark = veil * (1.0 - 0.5 * smooth32(HIT, HIT + 0.3, t)) * (1.0 - smooth32(LAND, SINK, t));
        p.rect_filled(area, 0.0, Color32::from_black_alpha((125.0 * dark) as u8));

        // The camera goes in on the hit, and back out for the fall.
        let near = smooth32(0.0, 0.1, t) * (1.0 - smooth32(0.3, 0.9, t));
        let (sleigh, angle) = self.sleigh();
        let zoom = 1.0 + 0.9 * near;
        let to = |q: Pos2| area.min + sleigh.to_vec2() + (q - sleigh) * zoom + vec2(0.0, 0.07 * area.height() * near);
        let step = vec2(self.way, 1.0) * self.rider.px() * zoom;

        let mut mesh = Mesh::default();
        let mut bits = |only: fn(Kind) -> bool| {
            for b in self.bits.iter().filter(|b| only(b.kind)) {
                let k = b.age / b.life;
                let (color, size) = match b.kind {
                    Kind::Fire => {
                        let hot = [(255, 246, 205), (255, 203, 82), (240, 124, 38), (176, 46, 22), (84, 34, 26)];
                        let (r, g, b_) = hot[((k * 5.0) as usize).min(4)];
                        (Color32::from_rgb(r, g, b_).gamma_multiply(1.0 - k.powi(4)), b.size * (1.0 - 0.6 * k))
                    }
                    Kind::Smoke => (Color32::from_gray(74).gamma_multiply(0.55 * (1.0 - k)), b.size),
                    Kind::Wood(c) => (c.gamma_multiply(((1.0 - k) * 4.0).min(1.0)), b.size),
                };
                mesh.add_colored_rect(Rect::from_center_size(to(b.at), Vec2::splat(size * zoom)), color);
            }
        };
        bits(|k| k == Kind::Smoke);
        bits(|k| k != Kind::Smoke);
        if t < 1.8 {
            // Off they go, the lead one first.
            festive::paint_bolting(&mut mesh, step, now, |i| {
                let run = self.way * t * t * (330.0 + 90.0 * i as f32);
                to(self.rider.deer(i) + vec2(self.rider.vx * t + run, -t * t * (95.0 + 40.0 * i as f32)))
            });
        }
        if t < HIT {
            festive::paint_wreck(&mut mesh, to(sleigh), step, angle, now, splat);
        } else {
            self.paint_clawd(&mut mesh, area.min, area.height());
        }
        p.add(mesh);

        let blast = t - HIT;
        if blast >= 0.0 {
            let at = area.min + self.to.to_vec2();
            let ring = (blast / 0.55).min(1.0);
            if ring < 1.0 {
                let color = Color32::from_rgb(255, 226, 170).gamma_multiply(0.7 * (1.0 - ring));
                p.circle_stroke(at, 14.0 + 270.0 * ring.sqrt(), Stroke::new(7.0 * (1.0 - ring) + 1.0, color));
            }
            let flash = (1.0 - blast / 0.22).max(0.0);
            p.rect_filled(area, 0.0, Color32::from_rgb(255, 240, 214).gamma_multiply(0.6 * flash));
        }
        let bar = (area.height() * 0.09 * veil).round();
        if bar > 0.0 {
            p.rect_filled(Rect::from_min_max(area.min, pos2(area.right(), area.top() + bar)), 0.0, Color32::BLACK);
            p.rect_filled(Rect::from_min_max(pos2(area.left(), area.bottom() - bar), area.max), 0.0, Color32::BLACK);
        }
    }

    /// Clawd through the air, and then stuck in the snow, kicking.
    fn paint_clawd(&self, mesh: &mut Mesh, min: Pos2, height: f32) {
        let t = self.t;
        if t >= END {
            return;
        }
        let px = self.rider.px() * 2.0;
        // Stuck, his head and arms are under the snow.
        let stuck = self.lands + vec2(0.0, 0.7 * px);
        let (at, angle) = if t < LAND {
            let k = (t - HIT) / (LAND - HIT);
            let from = self.to - vec2(0.0, 20.0);
            // As high as there is room for under the film's upper bar.
            let rise = (from.y - 0.09 * height - 26.0).clamp(20.0, 190.0);
            (arc(from, stuck, 4.0 * rise / (LAND - HIT), t - HIT, LAND - HIT), self.way * PI * 3.0 * k)
        } else {
            let kick = (t * 19.0).sin() * 0.09 * (1.0 - smooth32(SINK - 0.5, SINK, t));
            (stuck + vec2(0.0, 5.5 * px * smooth32(SINK, END, t)), PI + kick)
        };
        let under = if t >= LAND { self.lands.y } else { f32::INFINITY };
        let kicks = (t * 9.0) as usize;
        festive::paint_thrown(mesh, min + at.to_vec2(), px, angle, min.y + under, kicks, BLOOD);
    }
}
