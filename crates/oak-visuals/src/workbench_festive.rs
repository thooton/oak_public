//! Winter decorations for the Oak look, from December 1 to January 6.
//! Two reindeer pull Clawd through the stars in a pixel-art sleigh,
//! under warm string lights. Everything is drawn from the clock, behind
//! the page's contents and without taking pointer input.

use crate::workbench_snow_splat::{BLOOD, Splat};
use chrono::Datelike;
use eframe::egui::{Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke, Ui, Vec2, pos2, vec2};
use std::time::Duration;

const CROSSING: f64 = 22.0;
const REST: f64 = 26.0;
const PX: f32 = 2.0;
const WAKE: f32 = 42.0;
/// Where each reindeer starts, in sprite pixels ahead of the sleigh's back.
const TEAM: [f32; 2] = [44.0, 77.0];
const RISE: f32 = 3.0;

/// Facing right. The rider matches the green mascot plugin's
/// `LookingAroundEyesOnly` pose, seated low with a scarf knotted at his side.
const SLEIGH: [&[u8; 39]; 26] = [
    b".......................................",
    b".......................................",
    b".......................................",
    b"............gggggggggggggggg...........",
    b"............gggggggggggggggg...........",
    b"............gggeeggggggggeeg...........",
    b"............gggeeggggggggeeg...........",
    b"........gggggggggggggggggggggggg.......",
    b"........gggggggggggggggggggggggg.......",
    b"........gggggggggggggggggggggggg.......",
    b"........gggggggggggggggggggggggg.......",
    b"..RRRRRR....HHHHHHRRRRRRRRHH........hhh",
    b"..rrrrrrRRrHHHrRRRHHHHHHHHRR.dssssshddd",
    b"....hhhhrrRRRRrrrrrrrrrrrrrrdsddddhddd.",
    b"....ddddhhrrrrrggggggggggggghhhhhhdddd.",
    b"....ddsdddhhhhhhhhhhhhhhhhhhddsssssdd..",
    b"....dddsssssssssssssssssssssssssbsdd...",
    b"....dddssssssssssssssssssssssssbssdd.b.",
    b".....dddsssssssssssssssssssssbbssdd..bB",
    b"......ddssbbbbbbbbbbbbbbbbbbbssdd...bB.",
    b".......dddsssssssssssssssssssddd....bB.",
    b".........ddbddddddddddddddbddd....bbB..",
    b"..B.........b............b......bb.B...",
    b"...BB.bbbbbbbbbbbbbbbbbbbbbbbbbb.bb....",
    b".....BB.....b...........b......bb......",
    b"......bbbbbbbbbbbbbbbbbbbbbbbbb........",
];

const DEER: [&[u8; 27]; 15] = [
    b"..............a......a.a...",
    b"..............a......aaa...",
    b"...........a..a......a.....",
    b"............a..a.....a.....",
    b".............aaaaa.aa......",
    b"..................aaF......",
    b"...............fffFFFFFF...",
    b"mmm..............FffFFeF...",
    b"...m............FrFFFFFmmmk",
    b"....mfFFFFFFFFFFRFFFFFFmmmk",
    b"....fFFFFFFFFFFRrFFFFffffff",
    b"...fFFFFFFFFFFFBrFFFfff....",
    b"...fffFFFFFFFFFRrFFf.......",
    b"...fffffffffffRrmmff.......",
    b"......ffffmmmmRrfff........",
];

/// The three phases of the gallop, tucked under the body starting at row 14.
const LEGS: [[&[u8; 27]; 7]; 3] = [
    [
        b"......fk.........kf........",
        b".....f..k.........kff......",
        b".....f.kk.........k..ff....",
        b"...ffkk............kk..fkk.",
        b"..f.k................k.....",
        b".kk.kk...............kk....",
        b"...........................",
    ],
    [
        b"......f.k........f.........",
        b"......f.k.......k.f........",
        b"......f..k......k.f........",
        b".......f..k...kk..f........",
        b".......f..k..k....f........",
        b"......f..k....kkkk.........",
        b".....kk..kk................",
    ],
    [
        b".......ff.........kff......",
        b".........f..........kff....",
        b"........k.f.........k.f....",
        b".....kkk..f.......kkk.kk...",
        b"........kk.................",
        b"...........................",
        b"...........................",
    ],
];

const IVORY: Color32 = Color32::from_rgb(236, 221, 183);
const FROST: Color32 = Color32::from_rgb(202, 223, 212);

fn color(c: u8) -> Option<Color32> {
    let (r, g, b) = match c {
        b'g' => (108, 184, 95), // the mascot plugin's body and eyes
        b'e' => (20, 20, 19),
        b'R' => (185, 72, 63), // scarf and harness
        b'r' => (137, 53, 48),
        b'H' => (224, 125, 107),
        b'F' => (193, 140, 91), // reindeer coat, muzzle, antlers, and hooves
        b'f' => (156, 105, 66),
        b'm' => (222, 183, 132),
        b'a' => (202, 175, 130),
        b'k' => (82, 59, 47),
        b'h' => (153, 178, 159), // sleigh's rim, body and interior
        b's' => (60, 84, 70),
        b'd' => (31, 46, 37),
        b'B' => (210, 182, 126), // brass
        b'b' => (149, 125, 80),
        _ => return None,
    };
    Some(Color32::from_rgb(r, g, b))
}

fn season() -> bool {
    let now = chrono::Local::now();
    now.month() == 12 || now.month() == 1 && now.day() <= 6
}

/// A number from 0 to 1 that belongs to `i`.
fn of(i: usize, salt: u32) -> f32 {
    (crate::hash_of(&(i, salt)) % 1009) as f32 / 1009.0
}

/// Where Clawd is on the screen as he flies by, for snowballs to hit.
pub struct Rider {
    /// His sprite's first corner and its pixels, `x` negative facing left.
    origin: Pos2,
    step: Vec2,
    /// How fast he goes to the right, in points a second.
    pub vx: f32,
    /// Which crossing this is, and where the reindeer are.
    pub crossing: f64,
    deer: [Pos2; 2],
}

impl Rider {
    /// The middle of him, in the sprite's pixels.
    pub const MIDDLE: Vec2 = vec2(20.0, 8.0);

    /// What of him shows over the sleigh's side.
    pub fn body(&self) -> Rect {
        let at = |x: f32, y: f32| self.origin + vec2(x, y) * self.step;
        Rect::from_two_pos(at(10.0, 3.0), at(30.0, 13.0))
    }

    /// The same, as seen from `min`.
    pub fn from(self, min: Pos2) -> Rider {
        Rider { origin: self.origin - min.to_vec2(), deer: self.deer.map(|d| d - min.to_vec2()), ..self }
    }

    pub fn cell(&self, at: Pos2) -> Vec2 {
        (at - self.origin) / self.step
    }

    /// The sleigh's middle.
    pub fn middle(&self) -> Pos2 {
        self.origin + vec2(SLEIGH[0].len() as f32, SLEIGH.len() as f32) * 0.5 * self.step
    }

    /// Reindeer `i`'s first corner.
    pub fn deer(&self, i: usize) -> Pos2 {
        self.deer[i]
    }

    /// How large a sprite pixel is.
    pub fn px(&self) -> f32 {
        self.step.y
    }
}

/// Paints it over `area`, with Clawd about `sky` of the way down and what
/// `splat` has on him. Where he is, when he is crossing.
pub fn paint(ui: &Ui, area: Rect, sky: f32, splat: Option<&Splat>) -> Option<Rider> {
    let clip = area.intersect(ui.clip_rect());
    if area.width() < 200.0 || area.height() < 100.0 || !clip.is_positive() || !season() {
        return None;
    }
    let (time, focused) = ui.input(|i| (i.time, i.focused));
    let p = ui.painter().with_clip_rect(clip);
    stars(&p, area, time);
    let rider = sleigh(&p, area, sky, time, splat);
    lights(&p, area);
    if focused {
        ui.ctx().request_repaint_after(Duration::from_millis(if rider.is_some() { 33 } else { 125 }));
    }
    rider
}

fn stars(p: &Painter, area: Rect, time: f64) {
    let depth = (area.height() * 0.42).clamp(48.0, 230.0);
    let count = (area.width() * depth / 15_000.0).clamp(4.0, 32.0) as usize;
    let band = area.shrink2(vec2(16.0, 0.0));
    let mut mesh = Mesh::default();
    for i in 0..count {
        // Space them across the page instead of letting them bunch up.
        let x = (i as f32 + 0.1 + 0.8 * of(i, 0)) / count as f32;
        let at = pos2(band.left() + x * band.width(), band.top() + 26.0 + of(i, 1) * (depth - 26.0));
        let beat = (time * 0.95 + f64::from(of(i, 2)) * std::f64::consts::TAU).sin() as f32;
        let color = if i % 3 == 0 { IVORY } else { FROST };
        if i % 5 == 0 {
            sparkle(&mut mesh, at, 5.0, color.gamma_multiply(0.24 + 0.13 * beat));
        } else {
            dot(&mut mesh, at, vec2(1.5, 1.5), color.gamma_multiply(0.26 + 0.12 * beat));
        }
    }
    p.add(mesh);
}

/// Shallow bows with small, steady lamps. Keep the large areas of color out
/// of the header: just a thin pine wire and a few warm or frosted pixels.
fn lights(p: &Painter, area: Rect) {
    let spans = ((area.width() - 24.0) / 142.0).round().max(1.0) as usize;
    let span = (area.width() - 24.0) / spans as f32;
    let at = |bow: usize, x: f32| pos2(area.left() + 12.0 + (bow as f32 + x) * span, area.top() + 4.0 + 24.0 * x * (1.0 - x));
    let mut wire = Vec::with_capacity(spans * 16 + 1);
    let mut lamps = Mesh::default();
    wire.push(at(0, 0.0));
    for bow in 0..spans {
        wire.extend((1..=16).map(|i| at(bow, i as f32 / 16.0)));
        for i in 0..4 {
            let at = at(bow, (i as f32 + 0.5) / 4.0);
            let color = if (bow + i) % 3 == 0 { FROST } else { IVORY };
            dot(&mut lamps, at + vec2(0.0, 1.0), vec2(1.0, 2.0), Color32::from_rgb(87, 114, 92));
            dot(&mut lamps, at + vec2(0.0, 3.0), vec2(2.0, 2.0), color.gamma_multiply(0.76));
            dot(&mut lamps, at + vec2(0.0, 4.5), vec2(1.0, 1.0), color.gamma_multiply(0.52));
        }
    }
    p.add(Shape::line(wire.clone(), Stroke::new(2.0, Color32::from_black_alpha(128))));
    p.add(Shape::line(wire, Stroke::new(0.8, Color32::from_rgb(68, 91, 74))));
    p.add(lamps);
}

fn dot(mesh: &mut Mesh, at: Pos2, size: Vec2, color: Color32) {
    mesh.add_colored_rect(Rect::from_center_size(at, size), color);
}

fn sparkle(mesh: &mut Mesh, at: Pos2, size: f32, color: Color32) {
    // The bars touch but don't overlap, so the center isn't blended twice.
    dot(mesh, at, vec2(1.0, size), color);
    let arm = (size - 1.0) * 0.5;
    let offset = vec2((arm + 1.0) * 0.5, 0.0);
    dot(mesh, at - offset, vec2(arm, 1.0), color);
    dot(mesh, at + offset, vec2(arm, 1.0), color);
}

/// Place a sprite on the snapped grid. `step.x` is negative when facing left.
fn sprite<const W: usize>(mesh: &mut Mesh, rows: &[&[u8; W]], origin: Pos2, step: Vec2, ink: impl Fn(usize, usize, u8) -> Option<Color32>) {
    for (y, cells) in rows.iter().enumerate() {
        for (x, &cell) in cells.iter().enumerate() {
            if let Some(color) = ink(x, y, cell) {
                let at = origin + vec2(x as f32 * step.x, y as f32 * step.y);
                mesh.add_colored_rect(Rect::from_two_pos(at, at + step), color);
            }
        }
    }
}

/// The sleigh, when it is crossing. It takes the same route back after a rest.
fn sleigh(p: &Painter, area: Rect, sky: f32, time: f64, splat: Option<&Splat>) -> Option<Rider> {
    let cycle = CROSSING + REST;
    let since = time.rem_euclid(cycle);
    let crossing = (time / cycle).floor();
    if since >= CROSSING || splat.is_some_and(|s| s.is_down(crossing)) {
        return None;
    }
    let right = crossing.rem_euclid(2.0) == 0.0;
    let scale = p.ctx().pixels_per_point();
    let px = (PX * scale).round().max(1.0) / scale;
    let snap = |x: f32| (x * scale).round() / scale;
    let width = (TEAM[1] + DEER[0].len() as f32) * px;
    let height = SLEIGH.len() as f32 * px;
    let route = area.width() + width + WAKE + 2.0 * px;
    let along = -width - px + route * (since / CROSSING) as f32;
    let x = snap(if right { area.left() + along } else { area.right() - along });
    let bob = |t: f64| (t * 1.65).sin() as f32 * 3.5;
    let high = 24.0 + RISE * px;
    let sky_y = (area.height() * sky).clamp(high, (area.height() - height - 6.0).max(high));
    let y = area.top() + sky_y;
    let at = |dx: f32, y: f32| pos2(if right { x + dx } else { x - dx }, y);
    let mut mesh = Mesh::default();
    for i in 0..10 {
        let age = (since * 0.9 + f64::from(of(i, 3))).fract() as f32;
        let at = at(-WAKE * age, y + height - 8.0 + bob(time - f64::from(age)) + 7.0 * of(i, 4));
        let color = FROST.gamma_multiply(0.48 * (1.0 - age));
        if i % 4 == 0 {
            sparkle(&mut mesh, at, 3.0, color);
        } else {
            dot(&mut mesh, at, vec2(1.5, 1.5), color);
        }
    }
    let smokes = splat.map_or(0.0, Splat::smokes);
    for i in (0..24).filter(|_| smokes > 0.0) {
        let age = (since * 0.7 + f64::from(of(i, 5))).fract() as f32;
        let from = at((12.0 - 40.0 * age) * px, y + height * 0.6 + 8.0 * of(i, 6) - 46.0 * age);
        let color = if i % 4 == 0 && age < 0.3 { Color32::from_rgb(240, 124, 38) } else { Color32::from_gray(92) };
        dot(&mut mesh, from, Vec2::splat(px * (1.5 + 2.5 * age)), color.gamma_multiply(0.3 + 0.5 * smokes).gamma_multiply(1.0 - age));
    }
    let step = vec2(if right { px } else { -px }, px);
    let top = snap(y + bob(time - 0.36) + splat.map_or(0.0, |s| s.sway(time)));
    let deer_top = [snap(y + bob(time - 0.18)), snap(y - RISE * px + bob(time))];
    let harness = |i: usize| at((TEAM[i] + 15.0) * px, deer_top[i] + 12.0 * px);
    let rein = Stroke::new(1.0, Color32::from_rgb(164, 137, 98));
    p.line_segment([at(37.0 * px, top + 12.0 * px), harness(0)], rein);
    p.line_segment([harness(0), harness(1)], rein);

    let blink = (since + 1.2).rem_euclid(4.1) < 0.14 || splat.is_some_and(|s| s.winces(time));
    let rider = Rider { origin: at(0.0, top), step, vx: route / CROSSING as f32 * if right { 1.0 } else { -1.0 }, crossing, deer: [0, 1].map(|i| at(TEAM[i] * px, deer_top[i])) };
    sprite(&mut mesh, &SLEIGH, rider.origin, step, |x, y, cell| stained(x, y, cell, blink, time, splat));
    let stride = (time * 7.0).floor() as usize;
    for (i, at) in rider.deer.into_iter().enumerate() {
        reindeer(&mut mesh, i, at, step, stride);
    }
    p.add(mesh);
    Some(rider)
}

/// The sleigh's pixel `cell` at (`x`, `y`), with what `splat` has on it.
fn stained(x: usize, y: usize, cell: u8, shut: bool, time: f64, splat: Option<&Splat>) -> Option<Color32> {
    let clean = color(if shut && cell == b'e' && y == 5 { b'g' } else { cell })?;
    // (His eyes stay clear of it.)
    let red = splat.filter(|_| cell != b'e').map_or(0.0, |s| s.red(x, y, time));
    Some(clean.lerp_to_gamma(BLOOD, red))
}

fn reindeer(mesh: &mut Mesh, i: usize, at: Pos2, step: Vec2, stride: usize) {
    sprite(mesh, &LEGS[(stride + i) % LEGS.len()], at + vec2(0.0, 14.0 * step.y), step, |_, _, cell| color(cell));
    // The lead reindeer has a little red nose.
    sprite(mesh, &DEER, at, step, |_, _, cell| color(if i == 1 && cell == b'k' { b'R' } else { cell }));
}

/// Clawd out of his sleigh, two of its pixels to one of these.
const CLAWD: [&[u8; 12]; 8] = [
    b"..gggggggg..",
    b"..geggggeg..",
    b"gggggggggggg",
    b"ggRRRRRRRRgg",
    b"..ggggggHR..",
    b"..ggggggHR..",
    b"..g.g..g.g..",
    b"..g.g..g.g..",
];

pub(crate) fn turned(v: Vec2, angle: f32) -> Vec2 {
    let (s, c) = angle.sin_cos();
    vec2(v.x * c - v.y * s, v.x * s + v.y * c)
}

/// Place a sprite by its middle, turned by `angle`.
fn sprite_turned<const W: usize>(mesh: &mut Mesh, rows: &[&[u8; W]], mid: Pos2, step: Vec2, angle: f32, ink: impl Fn(usize, usize, u8, Pos2) -> Option<Color32>) {
    let half = vec2(W as f32, rows.len() as f32) * 0.5;
    let at = |x: f32, y: f32| mid + turned((vec2(x, y) - half) * step, angle);
    for (y, cells) in rows.iter().enumerate() {
        for (x, &cell) in cells.iter().enumerate() {
            let (l, t) = (x as f32, y as f32);
            if let Some(color) = ink(x, y, cell, at(l + 0.5, t + 0.5)) {
                let n = mesh.vertices.len() as u32;
                for corner in [at(l, t), at(l + 1.0, t), at(l + 1.0, t + 1.0), at(l, t + 1.0)] {
                    mesh.colored_vertex(corner, color);
                }
                mesh.add_triangle(n, n + 1, n + 2);
                mesh.add_triangle(n, n + 2, n + 3);
            }
        }
    }
}

/// The reindeer running loose, each with its first corner at `at`.
pub(crate) fn paint_bolting(mesh: &mut Mesh, step: Vec2, time: f64, at: impl Fn(usize) -> Pos2) {
    for i in 0..TEAM.len() {
        reindeer(mesh, i, at(i), step, (time * 13.0) as usize);
    }
}

/// The sleigh without them, its middle at `mid`, Clawd in it with his eyes shut.
pub(crate) fn paint_wreck(mesh: &mut Mesh, mid: Pos2, step: Vec2, angle: f32, time: f64, splat: &Splat) {
    sprite_turned(mesh, &SLEIGH, mid, step, angle, |x, y, cell, _| stained(x, y, cell, true, time, Some(splat)));
}

/// Clawd thrown out of it, bloody, as far as he is above `under`; his legs
/// kick by `kicks`.
pub(crate) fn paint_thrown(mesh: &mut Mesh, mid: Pos2, px: f32, angle: f32, under: f32, kicks: usize, blood: Color32) {
    sprite_turned(mesh, &CLAWD, mid, vec2(px, px), angle, |x, y, cell, at| {
        if at.y > under || y == 7 && (x / 2 + kicks) % 2 == 0 {
            return None;
        }
        let red = if cell == b'g' && of(x + y * 12, 7) < 0.3 { 0.9 } else { 0.0 };
        Some(color(cell)?.lerp_to_gamma(blood, red))
    });
}

/// What the sleigh breaks into: how far from its middle each piece is, in
/// its pixels, and its color.
pub(crate) fn splinters() -> impl Iterator<Item = (Vec2, Color32)> {
    let half = vec2(SLEIGH[0].len() as f32, SLEIGH.len() as f32) * 0.5;
    let cells = SLEIGH.iter().enumerate().flat_map(|(y, row)| row.iter().enumerate().map(move |(x, c)| (x, y, *c)));
    cells.filter(|(x, y, c)| (x + y) % 2 == 0 && !matches!(c, b'g' | b'e')).filter_map(move |(x, y, c)| Some((vec2(x as f32, y as f32) - half, color(c)?)))
}
