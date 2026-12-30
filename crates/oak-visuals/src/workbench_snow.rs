//! Snow on the New tabs (`Settings::snow`), as on claude.ai's new page in
//! winter (after the same source as `workbench_snow_drift.rs`, which has its
//! license): it falls over the page, piles up on the message box over
//! minutes and along the page's foot after ten, and can be played with.
//! Moving the pointer through it digs, through the air stirs it; pushing it
//! along, or picking some up, makes a ball (`workbench_snow_balls.rs`).
//! Left alone for long it turns into a blizzard, and then stops.
//!
//! Each tab owns its simulation. `behind` advances it and paints the drifts
//! behind the page; `over` paints the falling flakes and overhanging snow.

use crate::workbench_festive::Rider;
use crate::workbench_snow_balls::{Ball, FACE_DELAY, Hand, Plop, gap};
use crate::workbench_snow_crash::{Crash, Event as Scene};
use crate::workbench_snow_drift::{Bank, Moving, Pile, Room, add_ridges, hash, lerp, noise1, noise2, shoulder, smooth, top_of};
use crate::workbench_snow_splat::Splat;
use eframe::egui::{self, Color32, ColorImage, CursorIcon, Event, Mesh, Painter, Pos2, Rect, Sense, Shape, Stroke, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2};
use rand::{RngExt, rngs::SmallRng};
use std::collections::HashMap;
use std::f64::consts::TAU;
use std::sync::OnceLock;
use std::time::Duration;

/// The snow's color, and its shade's, and how strong that is.
const BODY: [f64; 3] = [233.0, 233.0, 232.0];
const INK: [f64; 3] = [139.0, 140.0, 142.0];
const INK_ALPHA: f64 = 0.11;
const SPRAY: Color32 = Color32::from_rgb(233, 233, 232);
const COAL: Color32 = Color32::from_rgb(61, 61, 58);
const CARROT: Color32 = Color32::from_rgb(217, 119, 87);
const MOST_FLAKES: f64 = 4000.0;
/// How far a picture of lying snow goes past it on each side.
const EDGE: usize = 30;

struct Flake {
    base: f64,
    y: f64,
    vx: f64,
    vy: f64,
    depth: f64,
    phase: f64,
}

/// A gust the pointer left behind.
struct Gust {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    strength: f64,
}

/// Powder blown off the top of a high bank.
struct Wisp {
    x: f64,
    z: f64,
    vx: f64,
    vz: f64,
    left: f64,
    seed: f64,
}

/// A lump that slides off an end of the box as that grows.
struct Clump {
    x: f64,
    z: f64,
    vx: f64,
    vz: f64,
    radius: f64,
    angle: f64,
    left: f64,
}

/// Where the page's things are.
#[derive(Clone, Copy)]
pub struct Layout {
    /// The message box, and how round its corners are.
    pub card: Rect,
    pub corner: f32,
    /// What stands right over it, which the snow leaves free.
    pub over: Rect,
    /// The top of the page's title: from there down the snow is in front.
    pub title: f32,
    /// Where the page's last thing ends.
    pub end: f32,
}

pub struct Snow {
    layout: Option<Layout>,
    width: f32,
    flakes: Vec<Flake>,
    rng: SmallRng,
    gusts: Vec<Gust>,
    gust_from: Option<(f64, f64, f64)>,
    wisps: Vec<Wisp>,
    clumps: Vec<Clump>,
    shed: (f64, f64),
    hand: Hand,
    /// What the balls that hit Clawd left.
    pub splat: Splat,
    /// His sleigh going down.
    crash: Option<Crash>,
    pile: Pile,
    depths: Vec<f64>,
    /// How long it has snowed, how much of a blizzard it is, and how much
    /// of it shows.
    clock: f64,
    blizzard: f64,
    shown: f64,
    last: f64,
    idle: f64,
    typed: f64,
    pointer: Option<f64>,
    stipple: &'static Stipple,
    sprites: Option<TextureHandle>,
    bank: Sheet,
    ground: Sheet,
    balls: HashMap<u32, (Vec<i32>, TextureHandle)>,
}

impl Default for Snow {
    fn default() -> Self {
        Self::new()
    }
}

impl Snow {
    pub fn new() -> Snow {
        static STIPPLE: OnceLock<Stipple> = OnceLock::new();
        Snow {
            layout: None,
            width: 0.0,
            flakes: vec![],
            rng: rand::make_rng(),
            gusts: vec![],
            gust_from: None,
            wisps: vec![],
            clumps: vec![],
            shed: (f64::NEG_INFINITY, 1.0),
            hand: Hand::new(Bank::new(0.0, 0.0, 0.0)),
            splat: Splat::default(),
            crash: None,
            pile: Pile::new(),
            depths: vec![],
            clock: 0.0,
            blizzard: 0.0,
            shown: 0.0,
            last: f64::NAN,
            idle: 0.0,
            typed: f64::NEG_INFINITY,
            pointer: None,
            stipple: STIPPLE.get_or_init(Stipple::new),
            sprites: None,
            bank: Sheet::default(),
            ground: Sheet::default(),
            balls: HashMap::new(),
        }
    }

    /// Advances the drifts and draws the snow behind the page. Returns the
    /// step for the flakes, which are drawn later, over the message box.
    /// `rider`: Clawd, when he is flying by for the balls to hit.
    pub fn behind(&mut self, ui: &mut Ui, area: Rect, rider: Option<Rider>) -> f64 {
        let Some(at) = self.layout else {
            ui.ctx().request_repaint();
            return 0.0;
        };
        let (now, focused, active, typing) = ui.input(|i| {
            let typing = i.events.iter().any(|e| matches!(e, Event::Text(_) | Event::Paste(_) | Event::Key { pressed: true, .. }));
            (i.time, i.focused, !i.events.is_empty() || i.pointer.is_moving(), typing)
        });
        if self.last.is_nan() {
            (self.last, self.idle) = (now, now);
        }
        // (It went on snowing behind another tab.)
        let gone = (now - self.last).max(0.0);
        let dt = gone.min(0.25);
        self.last = now;
        if gone > 5.0 {
            self.idle = now;
        }
        let long = |idle: f64| ((now - idle - 300.0) / 3300.0).clamp(0.0, 1.0);
        self.blizzard = long(self.idle).max(self.blizzard - dt / 4.0);
        if active {
            self.idle = now;
        }
        if typing {
            self.typed = now;
        }
        let over = now - self.idle > if focused { 7200.0 } else { 180.0 };
        self.shown = (self.shown + if over { -dt } else { dt } / 1.5).clamp(0.0, 1.0);

        // The page's own points from here on, but for the painting.
        let origin = (f64::from(at.card.left() - area.left()) + 3.0, f64::from(at.card.top() - area.top()));
        let (w, h) = (f64::from(area.width()), f64::from(area.height()));
        let side = w.min(h);
        let card = at.card.translate(-area.min.to_vec2());
        let over_box = |x: f64, y: f64| x > f64::from(card.left()) && x < f64::from(card.right()) && y > f64::from(card.top()) && y < f64::from(card.bottom()) + 34.0;
        self.point(ui, area, origin, h, now);

        for g in &mut self.gusts {
            g.strength *= (-dt / 1.05).exp();
        }
        self.gusts.retain(|g| g.strength > 0.03);
        let more = self.gusts.len().saturating_sub(160);
        self.gusts.drain(..more);
        let moved = self.hand.step(dt, f64::from(card.height()), &mut self.pile.on_box);
        if let Some(rider) = rider {
            self.strike(rider.from(area.min), origin, dt.min(1.0 / 30.0), now, area.size());
        }
        self.film(dt, typing, origin, now, area.size());

        self.clock += gone;
        if self.clock > 600.0 {
            self.pile.fit_ground(w.ceil() as usize + 3, side);
        }
        self.hand.bank.build_up(gone);
        let before = self.pile.on_box.depth.clone();
        let over = (f64::from(at.over.left() - at.card.left()) - 3.0, f64::from(at.over.right() - at.card.left()) - 3.0, f64::from(at.card.top() - at.over.bottom()) - 12.0);
        let room = Room { above: origin.1, over: Some(over), below: f64::from(area.bottom() - at.end) };
        self.pile.keep_within(room, gone, now - self.typed < 0.6);
        self.pile.grow(gone, self.clock);
        self.hand.balls.sink(&before, &self.hand.bank, &self.pile.on_box);
        self.pile.step(dt, self.clock, origin, h, over_box);
        self.depths = self.hand.depths(&self.pile.on_box);
        let bleeds = self.splat.step(now, dt as f32, surface(&self.hand.bank, &self.depths, origin));
        self.step_wisps(dt);
        self.step_clumps(dt);
        if self.shown > 0.0 {
            self.sprites.get_or_insert_with(|| ui.ctx().load_texture("snow", sprite_sheet(), TextureOptions::LINEAR));
        }
        self.repaint(ui, side);
        let p = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        self.paint_box(&p, at.card, true);
        if let Some(t) = &self.ground.texture {
            self.ground.paint(&p, t, pos2(area.left() - 1.0, area.bottom()));
        }
        self.paint_grains(&p, area.min);

        let busy = moved && now - self.idle < 5.0 || !self.gusts.is_empty() || !self.pile.grains.is_empty() || !self.clumps.is_empty() || bleeds || self.crash.is_some() || self.hand.balls.holds();
        if busy {
            ui.ctx().request_repaint();
        } else if self.shown > 0.0 {
            ui.ctx().request_repaint_after(Duration::from_millis(30));
        }
        dt
    }

    /// Draws falling flakes over the page without taking pointer input, then
    /// paints the overhanging drift and keeps where everything is.
    pub fn over(&mut self, ui: &Ui, area: Rect, at: Layout, dt: f64) {
        if let Some(sheet) = self.sprites.as_ref().filter(|_| self.shown > 0.0) {
            let mut mesh = Mesh::with_texture(sheet.id());
            self.fall(&mut mesh, area, dt);
            ui.painter().with_clip_rect(area.intersect(ui.clip_rect())).add(mesh);
        }
        let ppp = ui.ctx().pixels_per_point();
        let card = Rect::from_min_max(pos2((at.card.left() * ppp).round() / ppp, (at.card.top() * ppp).round() / ppp), at.card.max);
        let was = self.layout.replace(Layout { card, ..at });
        if self.width != card.width() {
            self.width = card.width();
            let bank = Bank::new(f64::from(card.width()), f64::from(at.corner), self.hand.bank.fill());
            self.pile.fit_box(bank.width);
            self.hand.refit(bank);
        } else if was.is_some_and(|w| card.height() - w.card.height() > 4.0) && self.last - self.shed.0 > 0.4 {
            // It grew by a line: some slides off, now left, now right.
            self.shed = (self.last, -self.shed.1);
            self.shed_clumps(self.shed.1);
            self.hand.balls.wobble_heads(self.shed.1);
        }
        let hung = Rect::from_x_y_ranges(card.x_range(), at.title..=card.top() + 11.0);
        let p = ui.painter().with_clip_rect(hung.intersect(ui.clip_rect()));
        if self.sprites.is_some() {
            self.paint_box(&p, card, false);
            self.paint_grains(&p, area.min);
        }
        let origin = (f64::from(card.left() - area.left()) + 3.0, f64::from(card.top() - area.top()));
        let p = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        self.splat.paint(&p, area.min, self.last, surface(&self.hand.bank, &self.depths, origin));
        if let Some(crash) = &self.crash {
            crash.paint(&p, area, self.last, &self.splat);
        }
    }

    /// How far off its place the page is, as the sleigh blows up.
    pub fn quake(&self) -> Vec2 {
        self.crash.as_ref().map_or(Vec2::ZERO, Crash::quake)
    }

    /// The sleigh goes down: what that does to the snow.
    fn film(&mut self, dt: f64, typing: bool, origin: (f64, f64), now: f64, page: Vec2) {
        let Some(crash) = &mut self.crash else { return };
        let event = crash.step(dt as f32, typing, page, surface(&self.hand.bank, &self.depths, origin), &mut self.rng);
        if crash.done() {
            self.crash = None;
        }
        let (at, blast) = match event {
            Some(Scene::Blast(at)) => (at, true),
            Some(Scene::Landed(at)) => (at, false),
            None => return,
        };
        let (x, z) = (f64::from(at.x) - origin.0, origin.1 - f64::from(at.y));
        let bank = &mut self.hand.bank;
        if blast {
            self.splat.gush(at - vec2(0.0, 8.0), 90, 2.5, now, &mut self.rng);
            self.hand.balls.blast(x, 90.0, bank);
            for c in bank.around(x, 60.0) {
                let left = ((c as f64 - x) / 60.0).powi(2);
                bank.cut(c, bank.depth[c] * left, 0.6);
                self.pile.on_box.take(c, self.pile.on_box.depth[c] * (1.0 - left));
            }
            bank.spray(2600.0, Moving { x, z: z + 6.0, vx: 0.0, vz: 620.0 }, 34.0, 900.0);
        } else {
            self.splat.gush(at - vec2(0.0, 4.0), 14, 2.0, now, &mut self.rng);
            bank.spray(420.0, Moving { x, z: z + 4.0, vx: 0.0, vz: 420.0 }, 14.0, 380.0);
        }
    }

    /// The balls that met Clawd burst on him, and he bleeds: more the
    /// faster and larger they were.
    fn strike(&mut self, rider: Rider, origin: (f64, f64), dt: f64, now: f64, page: Vec2) {
        let body = rider.body();
        let to = |p: Pos2| (f64::from(p.x) - origin.0, origin.1 - f64::from(p.y));
        for b in self.hand.balls.strike(to(body.left_bottom()), to(body.right_top()), dt, &mut self.hand.bank) {
            let at = body.clamp(pos2((origin.0 + b.x) as f32, (origin.1 - b.z) as f32));
            let hard = (b.vx.hypot(b.vz) / 1500.0 + b.radius() / 60.0).min(1.0);
            self.splat.hit(&rider, at, vec2(b.vx as f32, -b.vz as f32), hard as f32, now, &mut self.rng);
        }
        if self.splat.downs(&rider) {
            let left = origin.0 as f32;
            self.crash = Some(Crash::new(rider, (left, left + self.hand.bank.width as f32), page));
        }
    }

    /// Follows the pointer: digs, picks up, lets go.
    fn point(&mut self, ui: &mut Ui, area: Rect, origin: (f64, f64), page: f64, now: f64) {
        let (at, moved, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.delta() != Vec2::ZERO, i.pointer.primary_down()));
        let held = self.hand.balls.holds();
        // (Not through a menu or a window over the page.)
        let here = at.filter(|p| held || area.contains(*p) && ui.ctx().layer_id_at(*p).is_none_or(|l| l == ui.layer_id()));
        if !down {
            self.hand.let_go();
        }
        let Some(at) = here else {
            self.pointer = None;
            return;
        };
        let (x, y) = (f64::from(at.x - area.left()), f64::from(at.y - area.top()));
        if moved || self.pointer.is_none() {
            self.hand.point((x - origin.0, origin.1 - y), self.pointer.is_none());
            self.pile.dig(self.pointer.unwrap_or(x), x, y, now, origin, page, self.hand.balls.pushed_at());
            self.stir(x, y, now);
        }
        self.pointer = Some(x);
        if held || self.hand.can_grab() {
            let resp = ui.interact(area, ui.scope_id().with("snow-hand"), Sense::drag());
            if resp.drag_started() || resp.is_pointer_button_down_on() && !held && ui.input(|i| i.pointer.primary_pressed()) {
                self.hand.grab();
            }
            if resp.hovered() || held {
                ui.ctx().set_cursor_icon(if self.hand.balls.holds() { CursorIcon::Grabbing } else { CursorIcon::Grab });
            }
        }
    }

    /// The pointer stirs the air it goes through.
    fn stir(&mut self, x: f64, y: f64, now: f64) {
        if let Some((x0, y0, at)) = self.gust_from.filter(|g| now - g.2 <= 0.25) {
            let (dx, dy) = (x - x0, y - y0);
            let dist = dx.hypot(dy);
            if dist < 14.0 {
                return;
            }
            let speed = dist / ((now - at) * 1000.0 + 1.0);
            let gain = (0.45 + 0.6 * speed).min(1.25) * (90.0 / dist).min(1.0);
            self.gusts.push(Gust { x, y, vx: dx * gain, vy: dy * gain, strength: 1.0 });
        }
        self.gust_from = Some((x, y, now));
    }

    fn wind(&self, x: f64, y: f64) -> (f64, f64) {
        let (mut a, mut b) = (0.0, 0.0);
        for g in &self.gusts {
            let (dx, dy) = (x - g.x, y - g.y);
            if dx.abs() > 315.0 || dy.abs() > 315.0 {
                continue;
            }
            let near = g.strength * (-(dx * dx + dy * dy) / (2.0 * 105.0 * 105.0)).exp();
            let spin = (g.vx * dy - g.vy * dx) / (105.0 * 105.0);
            a += near * (g.vx - spin * dy);
            b += near * (g.vy + spin * dx);
        }
        let norm = 1f64.hypot(a.hypot(b) / 340.0) / 0.4;
        (a / norm, b / norm)
    }

    /// Moves the flakes and adds them to `mesh`.
    fn fall(&mut self, mesh: &mut Mesh, area: Rect, dt: f64) {
        let (w, h) = (f64::from(area.width()), f64::from(area.height()));
        let calm = (w * h / 11_000.0).clamp(1.0, MOST_FLAKES);
        let count = (calm * (MOST_FLAKES / calm).min(60.0).powf(self.blizzard)).round() as usize;
        let gust = self.blizzard.powi(2) * (62.0 + 24.0 * (self.clock / 2.3).sin());
        // Down to the ground once snow lies there, before that only so far.
        let ground = ((self.clock - 600.0) / 5.0).clamp(0.0, 1.0);
        while self.flakes.len() < count {
            self.flakes.push(Flake { base: self.rng.random::<f64>() * w, y: self.rng.random::<f64>() * h, vx: 0.0, vy: 0.0, depth: self.rng.random::<f64>().powf(1.6), phase: self.rng.random::<f64>() * 7.0 });
        }
        self.flakes.truncate(count);
        let mut flakes = std::mem::take(&mut self.flakes);
        for f in &mut flakes {
            let was = f.y;
            let x = f.base + (self.clock * (0.3 + f.phase * 0.04) + f.phase).sin() * (7.0 + f.depth * 12.0);
            let wind = self.wind(x, was);
            let ease = ((3.5 + f.depth * 2.5) * dt).min(1.0);
            f.vx += (wind.0 + gust * (0.6 + f.depth) - f.vx) * ease;
            f.vy += (wind.1 + 30.0 * self.blizzard - f.vy) * ease;
            f.base = (f.base + f.vx * dt).rem_euclid(w);
            f.y = (was + (15.0 + f.depth * 20.0 + f.vy) * dt).max(-20.0);
            if f.y > h {
                f.base = self.rng.random::<f64>() * w;
                f.y = -4.0;
            } else {
                let near = 0.4 + f.depth * 0.27;
                let alpha = near * self.shown.min(ground + (h - f.y) / (h * 0.4)).min((f.y - 44.0) / 60.0);
                if alpha > 0.0 {
                    let at = area.min + vec2(x as f32, f.y as f32);
                    let color = Color32::WHITE.gamma_multiply(alpha as f32);
                    sprite(mesh, 0, (f.phase / 7.0 * 12.0) as usize, at, 0.92 + f.depth * 0.63, self.clock * (f.phase - 3.5) * 0.2, color);
                }
            }
        }
        self.flakes = flakes;
    }

    fn step_wisps(&mut self, dt: f64) {
        let h = dt.min(0.05);
        let top = top_of(&self.depths);
        let mut rate = if top > 28.0 { h * 18.0 * smooth(-0.3, 1.0, (self.clock * 0.9).sin()) } else { 0.0 };
        while self.rng.random::<f64>() < rate {
            let peak = self.depths.iter().position(|d| *d == top).unwrap_or(0);
            let x = peak.saturating_sub((self.rng.random::<f64>() * 16.0) as usize);
            self.wisps.push(Wisp { x: x as f64, z: self.depths[x] + 1.0, vx: 22.0 + self.rng.random::<f64>() * 36.0, vz: 2.0 + self.rng.random::<f64>() * 12.0, left: 0.6 + self.rng.random::<f64>() * 1.7, seed: self.rng.random::<f64>() });
            rate -= 1.0;
        }
        self.wisps.retain_mut(|s| {
            s.vz -= 13.0 * h;
            s.x += s.vx * h;
            s.z += s.vz * h;
            s.left -= h;
            s.left > 0.0
        });
    }

    fn shed_clumps(&mut self, way: f64) {
        let last = self.depths.len().saturating_sub(1) as f64;
        let edge = if way < 0.0 { 14.0 } else { last - 14.0 };
        let depth = self.depths.get(edge.max(0.0) as usize).copied().unwrap_or(0.0);
        if depth < 0.5 {
            return;
        }
        for (i, unit) in [1.0, 0.7, 0.5, 0.4].into_iter().enumerate() {
            let k = i as f64;
            self.clumps.push(Clump {
                x: edge + way * (8.0 - k * 5.0 - self.rng.random::<f64>() * 2.0),
                z: f64::NEG_INFINITY,
                vx: way * (54.0 - k * 4.0 + self.rng.random::<f64>() * 10.0),
                vz: 0.0,
                radius: unit * (1.8 + 1.4 * smooth(0.0, 10.0, depth)),
                angle: self.rng.random::<f64>() * 6.0,
                left: 1.2 + k * 0.1,
            });
        }
    }

    fn step_clumps(&mut self, dt: f64) {
        let (floor, depths) = (&self.hand.bank.floor, &self.depths);
        self.clumps.retain_mut(|c| {
            let i = c.x.round();
            c.vz -= (300.0 + c.vz * 2.4) * dt;
            c.x += c.vx * dt;
            c.z += c.vz * dt;
            c.angle += c.vx * dt / 6.0;
            if i >= 0.0 && i < depths.len() as f64 {
                c.z = c.z.max(floor[i as usize] + depths[i as usize] + c.radius / 2.0);
            } else {
                c.vx -= c.vx * 2.4 * dt;
            }
            c.left -= dt;
            c.left > 0.0
        });
    }

    /// Paints anew what has changed of the pictures.
    fn repaint(&mut self, ui: &Ui, page: f64) {
        let ctx = ui.ctx();
        self.bank.update(ctx, self.stipple, &self.depths, Some(&self.hand.bank.floor), page);
        self.ground.update(ctx, self.stipple, &self.pile.ground.depth, None, page);
        let balls = &self.hand.balls;
        let falling = balls.plops.iter().filter(|p| p.slumped == 0.0);
        let mut live = vec![];
        for (b, under, rider) in balls.all.iter().map(|b| (b, balls.get(b.on), balls.rider(b.id))).chain(falling.flat_map(|p| (0..p.balls.len()).map(|i| (&p.balls[i], i.checked_sub(1).map(|j| &p.balls[j]), p.balls.get(i + 1))))) {
            live.push(b.id);
            let key = ball_key(b, under, rider);
            let was = self.balls.get(&b.id);
            if was.is_some_and(|w| w.0 == key) {
                continue;
            }
            let image = ball_image(b, under, rider, self.stipple);
            let texture = match self.balls.remove(&b.id) {
                Some((_, mut t)) => {
                    t.set(image, TextureOptions::LINEAR);
                    t
                }
                None => ctx.load_texture("snowball", image, TextureOptions::LINEAR),
            };
            self.balls.insert(b.id, (key, texture));
        }
        self.balls.retain(|id, _| live.contains(id));
    }

    /// The balls, the bank and what is in the air over it; `all`, with what
    /// only shows behind the page's things.
    fn paint_box(&self, p: &Painter, card: Rect, all: bool) {
        let Some(sheet) = &self.sprites else { return };
        let at = |x: f64, z: f64| pos2(card.left() + 3.0 + x as f32, card.top() - z as f32);
        let mut mesh = Mesh::with_texture(sheet.id());
        if all {
            for c in &self.hand.bank.crumbs {
                crumb(&mut mesh, c.shape, at(c.x, c.z), 0.95 * (1.0 + c.z / 110.0).min(1.0) * c.size);
            }
            for c in &self.clumps {
                sprite(&mut mesh, 1, 4, at(c.x, c.z), c.radius * smooth(0.0, 0.5, c.left), c.angle, SPRAY);
            }
        }
        p.add(mesh);
        let balls = &self.hand.balls;
        for plop in &balls.plops {
            if plop.slumped > 0.0 {
                self.paint_slump(p, plop, &at);
            } else {
                for b in &plop.balls {
                    self.paint_ball(p, b, &at);
                }
            }
        }
        let mut order: Vec<&Ball> = balls.all.iter().collect();
        order.sort_by(|a, b| a.z.total_cmp(&b.z));
        for b in order {
            self.paint_ball(p, b, &at);
        }
        for b in &balls.all {
            if let Some(under) = balls.get(b.on).filter(|_| b.head > FACE_DELAY) {
                face(p, b, under, None, &at);
            }
        }
        if let Some(t) = &self.bank.texture {
            self.bank.paint(p, t, pos2(card.left() + 3.0, card.top()));
        }
        for plop in &balls.plops {
            if let Some(i) = plop.balls.iter().position(|b| b.head > FACE_DELAY).filter(|i| *i > 0) {
                face(p, &plop.balls[i], &plop.balls[i - 1], Some(plop), &at);
            }
        }
        if all {
            let mut mesh = Mesh::with_texture(sheet.id());
            for s in &self.wisps {
                let color = SPRAY.gamma_multiply((s.left.min(0.9) * self.shown) as f32);
                sprite(&mut mesh, 0, (s.seed * 12.0) as usize, at(s.x, s.z), 0.54 * 2f64.powf(1.6 * s.seed), s.left * (s.seed - 0.5) * 8.4, color);
            }
            p.add(mesh);
        }
    }

    fn paint_ball(&self, p: &Painter, b: &Ball, at: &impl Fn(f64, f64) -> Pos2) {
        if let Some((_, t)) = self.balls.get(&b.id) {
            let half = t.size_vec2() / 4.0;
            p.image(t.id(), Rect::from_center_size(at(b.x, b.z), half * 2.0), FLIPPED, Color32::WHITE);
        }
    }

    /// A stack on its way from standing to a mound: one shape of both.
    fn paint_slump(&self, p: &Painter, plop: &Plop, at: &impl Fn(f64, f64) -> Pos2) {
        let (bank, field) = (&self.hand.bank, &self.pile.on_box);
        let (mid, width) = (plop.mid, bank.width as f64);
        let low = plop.balls.iter().map(|b| b.z - b.radius()).fold(f64::INFINITY, f64::min);
        let high = plop.balls.iter().map(|b| b.z + b.radius()).fold(f64::NEG_INFINITY, f64::max);
        let t = smooth(0.0, 0.5, plop.slumped);
        let spread = lerp(plop.radius * 2.2, plop.reach * 0.95, t);
        let soften = |v: f64, k: f64| v / (1.0 + (v / k).powi(4)).powf(0.25);
        let foot = lerp(low, low.min(plop.top_at(mid - spread, bank, field)).min(plop.top_at(mid + spread, bank, field)) - 6.0, t);
        let peak = lerp(high, plop.top_at(mid, bank, field) - 3.0, plop.slumped.powf(0.8));
        let color = |x: f64| {
            let k = ((x - mid + spread * 0.2) / (spread * 0.5)).clamp(0.0, 1.0);
            shaded(0.7 * lerp(0.02, INK_ALPHA, k))
        };
        let mut mesh = Mesh::default();
        for i in 0..=80 {
            let k = smooth(0.0, 80.0, f64::from(i));
            let z = lerp(low + 0.01, high - 0.01, k);
            let (mut left, mut right) = (f64::INFINITY, f64::NEG_INFINITY);
            for b in &plop.balls {
                let d = b.radius().powi(2) - (z - b.z).powi(2);
                if d > 0.0 {
                    (left, right) = (left.min(b.x - d.sqrt()), right.max(b.x + d.sqrt()));
                }
            }
            if left > right {
                continue;
            }
            let half = spread * (1.0 - k.powf(0.75)).max(0.0).sqrt();
            let left = lerp(left, mid - soften(half, (mid - 4.0).max(1.0)), t);
            let right = lerp(right, mid + soften(half, (width - mid - 4.0).max(1.0)), t);
            let z = lerp(foot, peak, k);
            // (Its sides are smooth: they fade out over a point.)
            let n = mesh.vertices.len() as u32;
            for (x, c) in [(left - 0.5, Color32::TRANSPARENT), (left + 0.5, color(left)), (right - 0.5, color(right)), (right + 0.5, Color32::TRANSPARENT)] {
                mesh.colored_vertex(at(x, z), c);
            }
            for q in (0..3).filter(|_| n > 0) {
                mesh.add_triangle(n + q - 4, n + q - 3, n + q);
                mesh.add_triangle(n + q - 3, n + q, n + q + 1);
            }
        }
        let clip = p.clip_rect();
        let floor = Rect::from_min_max(clip.min, pos2(clip.right(), at(0.0, 0.0).y));
        p.with_clip_rect(clip.intersect(floor)).add(mesh);
    }

    fn paint_grains(&self, p: &Painter, min: Pos2) {
        let Some(sheet) = &self.sprites else { return };
        let mut mesh = Mesh::with_texture(sheet.id());
        for g in &self.pile.grains {
            crumb(&mut mesh, g.shape, min + vec2(g.x as f32, g.y as f32), (g.left * 3.0).min(1.25) * g.size);
        }
        p.add(mesh);
    }
}

/// How far down the page the top of the snow on the box is, by `x`.
fn surface<'a>(bank: &'a Bank, depths: &'a [f64], origin: (f64, f64)) -> impl Fn(f32) -> Option<f32> + 'a {
    move |x| {
        let c = bank.col(f64::from(x) - origin.0)?;
        Some((origin.1 - bank.floor[c] - depths.get(c)?) as f32)
    }
}

/// A picture made from its foot up, as heights go.
const FLIPPED: Rect = Rect { min: pos2(0.0, 1.0), max: pos2(1.0, 0.0) };

/// The snow's color with `ink` of its shade.
fn shaded(ink: f64) -> Color32 {
    let c = |i: usize| lerp(BODY[i], INK[i], ink).round() as u8;
    Color32::from_rgb(c(0), c(1), c(2))
}

/// The snow's color, `cover` (0 to 1) of a pixel.
fn pixel(cover: f32, ink: f64) -> Color32 {
    let c = shaded(ink);
    let v = |v: u8| (f32::from(v) * cover).round() as u8;
    Color32::from_rgba_premultiplied(v(c.r()), v(c.g()), v(c.b()), (255.0 * cover).round() as u8)
}

/// How much of each pixel a shape covers.
struct Cover {
    w: usize,
    h: usize,
    acc: Vec<f32>,
}

impl Cover {
    fn new(w: usize, h: usize) -> Cover {
        Cover { w, h, acc: vec![0.0; w * h] }
    }

    /// Adds a closed shape; points past the picture stay at its edge.
    fn add(&mut self, points: &[(f32, f32)]) {
        let (w, h) = (self.w as f32 - 2.0, self.h as f32);
        let within = |p: (f32, f32)| (p.0.clamp(0.0, w - 0.01), p.1.clamp(0.0, h));
        for (i, a) in points.iter().enumerate() {
            self.line(within(*a), within(points[(i + 1) % points.len()]));
        }
    }

    /// An edge: each row gets how much of it is right of the edge, as what
    /// it adds from pixel to pixel.
    fn line(&mut self, a: (f32, f32), b: (f32, f32)) {
        if a.1 == b.1 {
            return;
        }
        let (way, a, b) = if a.1 < b.1 { (1.0, a, b) } else { (-1.0, b, a) };
        let slope = (b.0 - a.0) / (b.1 - a.1);
        let mut x = a.0;
        for y in a.1 as usize..(b.1.ceil() as usize).min(self.h) {
            let row = &mut self.acc[y * self.w..(y + 1) * self.w];
            let dy = ((y + 1) as f32).min(b.1) - (y as f32).max(a.1);
            let next = x + slope * dy;
            let d = dy * way;
            let (x0, x1) = if x < next { (x, next) } else { (next, x) };
            let (first, end) = (x0.max(0.0).floor(), x1.ceil());
            let (i, j) = (first as usize, end as usize);
            if j <= i + 1 {
                let mid = 0.5 * (x + next) - first;
                row[i] += d - d * mid;
                row[i + 1] += d * mid;
            } else {
                let s = 1.0 / (x1 - x0);
                let from = x0 - first;
                let a0 = 0.5 * s * (1.0 - from) * (1.0 - from);
                let to = x1 - end + 1.0;
                let am = 0.5 * s * to * to;
                row[i] += d * a0;
                if j == i + 2 {
                    row[i + 1] += d * (1.0 - a0 - am);
                } else {
                    let a1 = s * (1.5 - from);
                    row[i + 1] += d * (a1 - a0);
                    for v in &mut row[i + 2..j - 1] {
                        *v += d * s;
                    }
                    let a2 = a1 + (j - i - 3) as f32 * s;
                    row[j - 1] += d * (1.0 - a2 - am);
                }
                row[j] += d * am;
            }
            x = next;
        }
    }

    fn done(mut self) -> Vec<f32> {
        for row in self.acc.chunks_mut(self.w) {
            let mut sum = 0.0;
            for v in row {
                sum += *v;
                *v = sum.abs().min(1.0);
            }
        }
        self.acc
    }
}

/// The small shapes: a row of flakes, one of crumbs, and a plain cell.
const CELL: usize = 14;
/// How large a shape of 1 is in its cell.
const UNIT: f64 = 4.2;

fn sprite_sheet() -> ColorImage {
    let (w, h) = (CELL * 12, CELL * 3);
    let mut cover = Cover::new(w + 2, h);
    for i in 0..12 {
        let mid = (((i as f64) + 0.5) * CELL as f64, CELL as f64 * 0.5);
        let seed = i as f64;
        let round = |row: f64, r: &dyn Fn(f64) -> f64| -> Vec<(f32, f32)> {
            (0..42)
                .map(|k| {
                    let a = f64::from(k) / 42.0 * TAU;
                    let r = r(a) * UNIT;
                    ((mid.0 + a.cos() * r) as f32, (mid.1 + row * CELL as f64 + a.sin() * r) as f32)
                })
                .collect()
        };
        cover.add(&round(0.0, &|a| 1.0 + 0.26 * (2.0 * a + seed * 9.0).sin() + 0.2 * (seed * 31.0).sin() * (3.0 * a + seed * 17.0).sin()));
        cover.add(&round(1.0, &|a| 1.0 + [2, 3, 5].iter().map(|k| 0.2 / f64::from(*k) * (f64::from(*k) * a + hash(i, *k) * 7.0).sin()).sum::<f64>()));
    }
    cover.add(&[(0.0, CELL as f32 * 2.0), (CELL as f32, CELL as f32 * 2.0), (CELL as f32, h as f32), (0.0, h as f32)]);
    let pixels = cover.done().chunks(w + 2).flat_map(|r| r[..w].iter().map(|c| Color32::WHITE.gamma_multiply(*c)).collect::<Vec<_>>()).collect();
    ColorImage::new([w, h], pixels)
}

/// Adds shape `i` of `row` round `at`.
fn sprite(mesh: &mut Mesh, row: usize, i: usize, at: Pos2, radius: f64, angle: f64, color: Color32) {
    let half = radius as f32 * CELL as f32 / 2.0 / UNIT as f32;
    let (s, c) = (angle as f32).sin_cos();
    let n = mesh.vertices.len() as u32;
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let uv = pos2((i.min(11) as f32 + 0.5 + x * 0.5) / 12.0, (row as f32 + 0.5 + y * 0.5) / 3.0);
        mesh.vertices.push(egui::epaint::Vertex { pos: at + half * vec2(x * c - y * s, x * s + y * c), uv, color });
    }
    mesh.add_triangle(n, n + 1, n + 2);
    mesh.add_triangle(n, n + 2, n + 3);
}

/// A crumb `r` large: a speck when it is small.
fn crumb(mesh: &mut Mesh, shape: usize, at: Pos2, r: f64) {
    if r < 1.5 {
        let uv = Rect::from_center_size(pos2(0.5 / 12.0, 2.5 / 3.0), Vec2::ZERO);
        mesh.add_rect_with_uv(Rect::from_min_size(at, Vec2::splat(r.max(0.0) as f32)), uv, SPRAY);
    } else {
        sprite(mesh, 1, shape, at, r * 0.56, 0.0, SPRAY);
    }
}

/// The grain of the snow's shade: which of a square's points are darker at
/// each strength.
struct Stipple {
    noise: Vec<u8>,
}

impl Stipple {
    fn new() -> Stipple {
        let n = 158.0 / 256.0;
        let noise = (0..65_536).map(|i| (smooth(0.12, 0.88, noise2(f64::from(i % 256) * n, f64::from(i / 256) * n, 158)) * 127.0) as u8).collect();
        Stipple { noise }
    }

    /// How much ink a point gets for the shade `s`, 0 to 1.
    fn ink(&self, x: i32, y: i32, s: f64) -> f64 {
        let n = f64::from(self.noise[((y & 255) * 256 + (x & 255)) as usize]) / 128.0;
        let t = ((s * 128.0).floor().min(127.0) / 128.0 * 3.0).min(1.0);
        INK_ALPHA * ((t - n) * 5.0 + 0.2).clamp(0.0, 1.0)
    }
}

/// The picture of snow that lies, two pixels a point.
#[derive(Default)]
struct Sheet {
    texture: Option<TextureHandle>,
    painted: Vec<f64>,
    size: Vec2,
}

impl Sheet {
    fn paint(&self, p: &Painter, t: &TextureHandle, foot: Pos2) {
        let e = EDGE as f32;
        p.image(t.id(), Rect::from_min_max(pos2(foot.x - e, foot.y + e - self.size.y), pos2(foot.x - e + self.size.x, foot.y + e)), FLIPPED, Color32::WHITE);
    }

    /// Paints it again when it has changed enough to see. `floor`: it is
    /// the box's, whose top that is; else the page's foot, `page` its size.
    fn update(&mut self, ctx: &egui::Context, stipple: &Stipple, depths: &[f64], floor: Option<&Vec<f64>>, page: f64) {
        if !depths.iter().any(|d| *d > 0.15) {
            self.texture = None;
            return;
        }
        let near = if floor.is_some() { 0.15 } else { 0.75 };
        if self.texture.is_some() && depths.len() == self.painted.len() && depths.iter().zip(&self.painted).all(|(a, b)| (a - b).abs() <= near) {
            return;
        }
        self.painted = depths.to_vec();
        let (w, h) = (depths.len() + 2 * EDGE, (((top_of(depths) + 8.0) / 30.0).ceil() as usize + 1) * 30);
        // (On a very wide page, one pixel a point.)
        let res = if 2 * w > ctx.input(|i| i.max_texture_side) { 1 } else { 2 };
        self.size = vec2(w as f32, h as f32);
        let image = lying(stipple, depths, floor, page, w, h, res);
        match &mut self.texture {
            Some(t) => t.set(image, TextureOptions::LINEAR),
            None => self.texture = Some(ctx.load_texture("snow-lies", image, TextureOptions::LINEAR)),
        }
    }
}

/// `v` at `t`, between its numbers.
fn sample(v: &[f64], t: f64) -> f64 {
    let last = v.len() - 1;
    if t <= 0.0 {
        return v[0];
    }
    if t >= last as f64 {
        return v[last];
    }
    let i = t as usize;
    v[i] + (v[i + 1] - v[i]) * (t - i as f64)
}

/// `v` blurred twice, over `n` to each side.
fn blur(v: &[f64], n: usize) -> Vec<f64> {
    let once = |v: &[f64]| -> Vec<f64> {
        let last = v.len() - 1;
        let n = n as isize;
        let at = |i: isize| v[i.clamp(0, last as isize) as usize];
        let mut sum: f64 = (-n..=n).map(at).sum();
        (0..v.len() as isize)
            .map(|i| {
                let mean = sum / (2 * n + 1) as f64;
                sum += at(i + n + 1) - at(i - n);
                mean
            })
            .collect()
    };
    once(&once(v))
}

/// The picture of snow `depths` deep.
fn lying(stipple: &Stipple, depths: &[f64], floor: Option<&Vec<f64>>, page: f64, w: usize, h: usize, res: usize) -> ColorImage {
    let k = res as f32;
    let mut cover = Cover::new(w * res + 2, h * res);
    let edge = EDGE as f32;
    let points: Vec<(f32, f32)> = outline(&ridged(depths, if floor.is_some() { 38.0 } else { 68.4 }), floor).iter().map(|(x, z)| ((*x as f32 + edge) * k, (*z as f32 + edge) * k)).collect();
    cover.add(&points);
    let cover = cover.done();

    let on_box = floor.is_some();
    let last = depths.len() - 1;
    let level = blur(depths, 7);
    let grain = grain(&level, if on_box { 0.0 } else { 0.8 });
    let top: Vec<f64> = if on_box { level.iter().enumerate().map(|(i, v)| v.max(level[i.clamp(26.min(last), last.saturating_sub(26).max(26.min(last)))])).collect() } else { level.clone() };
    let fade: Vec<f64> = (0..h).map(|t| t as f64).map(|t| t * 0.7 + t * t * 0.009 - 17.0 * (t / 13.0).sin() * (-t / 60.0).exp()).collect();
    let jitter: Vec<f64> = (0..w).map(|t| t as f64 / 23.0).map(|u| u.floor() + smooth(0.0, 1.0, u.fract())).collect();
    let row = |y: usize, out: &mut [Color32]| {
        let z = y as f64 - EDGE as f64;
        let mut ridges = vec![];
        if !on_box {
            ridges.resize(depths.len(), 0.0);
            add_ridges(&mut ridges, z, &level, page);
        }
        let noise: Vec<f64> = (0..w / 23 + 2).map(|i| 0.54 * (noise2(i as f64, (z + 99.0) / 13.0, 4096) - 0.5)).collect();
        for x in 0..w {
            let c = x.saturating_sub(EDGE).min(last);
            let covered = |sy: usize, sx: usize| cover[(y * res + sy) * (w * res + 2) + x * res + sx];
            if (0..res).all(|sy| (0..res).all(|sx| covered(sy, sx) == 0.0)) {
                continue;
            }
            let up = (top[c] - z).max(0.0);
            let n = sample(&noise, jitter[x]);
            let lit = sample(&grain, c as f64 + sample(&fade, up) + n * 46.0) / (1.0 + up * up / 4500.0);
            let foot = 1.0 - smooth(-10.0, 4.0 + top[c] * if on_box { 0.42 } else { 0.8 }, z + n * 12.0);
            let ridge = ridges.get(c).copied().unwrap_or(0.0).max(lit);
            let shade = smooth(3.0, 26.0, top[c]) * (0.54 * ridge + 0.16 * foot) + 0.012;
            for sy in 0..res {
                for sx in 0..res {
                    let ink = stipple.ink((x * 2 + sx) as i32, (y * 2 + sy) as i32, shade);
                    out[sy * w * res + x * res + sx] = pixel(covered(sy, sx), ink);
                }
            }
        }
    };
    let line = w * res * res;
    let mut pixels = vec![Color32::TRANSPARENT; line * h];
    // A wide page's takes a while: a few threads share it.
    let share = h.div_ceil(if w * h > 60_000 { 4 } else { 1 });
    std::thread::scope(|s| {
        let mut parts = pixels.chunks_mut(line * share).enumerate();
        let first = parts.next();
        let paint = |i: usize, part: &mut [Color32]| part.chunks_mut(line).enumerate().for_each(|(j, out)| row(i * share + j, out));
        for (i, part) in parts {
            s.spawn(move || paint(i, part));
        }
        if let Some((i, part)) = first {
            paint(i, part);
        }
    });
    ColorImage::new([w * res, h * res], pixels)
}

/// Waves and lumps along the top of the snow.
fn ridged(depths: &[f64], scale: f64) -> Vec<f64> {
    let lumps: Vec<f64> = (0..depths.len())
        .map(|i| {
            let x = i as f64 / scale;
            let p = x + 0.42 * noise1(x / 1.5, 3) + 5.0;
            (0.4 + 0.6 * hash(p.floor() as i32, 11)) * (p.fract() * std::f64::consts::PI).sin().max(0.0).powf(0.8) - 0.42
        })
        .collect();
    let lumps = blur(&lumps, 2);
    depths
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let x = i as f64;
            let grain = 0.7 * noise1(x / 13.0, 21) + 0.3 * noise1(x / 5.5, 22);
            d + (x / 19.0 + 1.4 * (x / 53.0).sin()).sin() * smooth(2.0, 24.0, *d) * (2.0 - 1.5 * smooth(40.0, 70.0, *d)) + lumps[i] * 0.6 * (d / 9.0).tanh() + grain * 0.34 * smooth(0.0, 12.0, *d)
        })
        .collect()
}

/// How much snow `d` deep swells out.
fn swell(d: f64) -> f64 {
    0.55 * smooth(2.5, 12.0, d) + 0.45 * smooth(10.0, 30.0, d)
}

/// The shape of lying snow: over its top and back along its foot, which on
/// the box hangs over the edge.
fn outline(depths: &[f64], floor: Option<&Vec<f64>>) -> Vec<(f64, f64)> {
    let last = depths.len() - 1;
    let level = blur(depths, 9);
    let on = if floor.is_some() { 1.0 } else { 0.0 };
    let (mut front, mut back) = (vec![], vec![]);
    let mut c = 0;
    while c <= last {
        let edge = c.min(last - c) as f64;
        let x = c as f64;
        let side = if x < last as f64 / 2.0 { -1.0 } else { 1.0 };
        let base = floor.map_or(0.0, |f| f[c]);
        let mid = level[if side < 0.0 { 34.min(last) } else { last.saturating_sub(34) }];
        let wave = ((depths[c] / (mid * 1.15 + 1.0)).clamp(0.0, 1.0).powf(0.62) * std::f64::consts::PI).sin();
        let lean = side * on * (1.0 - smooth(0.0, 90.0, edge)) * (3.0 * smooth(3.0, 20.0, mid) + mid * 0.11 * wave);
        let bump = on * swell(mid);
        let at = x + side * 5.5 * bump * (1.0 - smooth(0.0, 46.0, edge));
        let lip = 9.5 * bump * shoulder(edge, 14.0);
        let hang = on * swell(level[c].max(mid * (1.0 - smooth(0.0, 20.0, edge)))) * (5.46 + 1.76 * (x / 21.0 + 1.3 * (x / 67.0).sin() + 1.9).sin() + 1.1 * (x / 47.0 + 2.4).sin());
        front.push((at + lean * 0.26, base + depths[c]));
        back.push((at + lean * 0.06, base - (depths[c] / 2.0).min(1.0) - lip - (hang - lip) * smooth(8.0, 62.0, edge)));
        c += if edge < 24.0 { 1 } else { 2 };
    }
    let inner = back.len().saturating_sub(1).max(1);
    front.extend(back[1..inner].iter().rev());
    if floor.is_some() { subdivide(&subdivide(&front)) } else { front }
}

/// Cuts a shape's corners.
fn subdivide(points: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = Vec::with_capacity(points.len() * 2);
    for (i, p) in points.iter().enumerate() {
        let q = points[(i + 1) % points.len()];
        let ks: &[f64] = if (q.0 - p.0).hypot(q.1 - p.1) > 3.0 { &[0.25, 0.75] } else { &[0.5] };
        out.extend(ks.iter().map(|k| (lerp(p.0, q.0, *k), lerp(p.1, q.1, *k))));
    }
    out
}

/// How shaded each column is: the sides away from the light, going out
/// slowly behind them.
fn grain(level: &[f64], from: f64) -> Vec<f64> {
    let last = level.len() - 1;
    let (mut run, mut v) = (0.0, 0.0f64);
    (0..=last)
        .map(|i| {
            let slope = smooth(-0.02, 0.1, (level[i.saturating_sub(2)] - level[(i + 2).min(last)]) / 4.0 - from);
            run = if slope > 0.5 { run + 1.0 } else { run * 0.9 };
            v = (v * 0.972).max(slope * (0.45 + 0.55 * (-run / 40.0f64).exp()));
            v
        })
        .collect()
}

/// Where a ball is cut off by the one it touches (in its radii from the
/// middle), and how flat it is past that.
fn cut_by(ball: &Ball, other: Option<&Ball>) -> (f64, f64) {
    let Some(o) = other.filter(|_| ball.settled > 0.0 && ball.radius() > 0.0) else { return (-2.0, 1.0) };
    let (r, ro) = (ball.radius(), o.radius());
    let between = (r + ro) * 0.87;
    (((ro * ro - between * between - r * r) / (2.0 * between * r)).min(-0.3), 1.0 - 0.5 * ball.settled)
}

/// What a ball's picture depends on, as finely as it shows.
fn ball_key(b: &Ball, under: Option<&Ball>, rider: Option<&Ball>) -> Vec<i32> {
    let of = |v: f64, k: f64| (v * k).round() as i32;
    let near = |o: Option<&Ball>| o.map_or(0, |o| of(o.radius(), 2.0));
    vec![of(b.radius(), 8.0), of(b.angle.rem_euclid(TAU), 40.0), of(b.flat, 40.0), of(b.settled, 20.0), near(under), near(rider), rider.map_or(0, |r| of(r.settled, 20.0))]
}

/// A ball, two pixels a point, its middle in the picture's.
fn ball_image(b: &Ball, under: Option<&Ball>, rider: Option<&Ball>, stipple: &Stipple) -> ColorImage {
    let r = b.radius();
    let half = (r * 1.75 + 6.0).ceil();
    let size = half as usize * 4;
    let cut = cut_by(b, under);
    let (mut shape, mut rim) = (vec![], vec![]);
    for i in 0..42 {
        let a = f64::from(i) * 0.15;
        let turned = a + b.angle;
        let rr = r * (1.0 + 0.025 * (3.0 * turned).sin() + 0.018 * (5.0 * turned + 1.0).sin());
        let (sin, cos) = a.sin_cos();
        let s = cut.0 * r - sin * rr;
        let x = cos * rr * (1.0 + b.flat * 0.35 * (1.0 - sin));
        let z = sin * rr + s.max(0.0) * (1.0 - cut.1) - b.flat * 2.4 * (1.0 + sin);
        let p = (((x + half) * 2.0) as f32, ((z + half) * 2.0) as f32);
        shape.push(p);
        if s > -0.1 * r {
            rim.push(p);
        }
    }
    let mut body = Cover::new(size + 2, size);
    body.add(&shape);
    let body = body.done();
    let mut line = Cover::new(size + 2, size);
    for p in rim.windows(2) {
        let (a, b) = (egui::Vec2::from(p[0]), egui::Vec2::from(p[1]));
        let side = (b - a).normalized().rot90() * 1.6;
        line.add(&[a + side, b + side, b - side, a - side].map(|v| (v.x, v.y)));
    }
    let line = line.done();
    let rim_ink = (0.25 + INK_ALPHA) * (1.0 - cut.1);

    // Darker at its foot and right, and under what stands on it.
    let round = r.ceil().max(1.0);
    let (ru, lift) = rider.map_or((0.0, 0.0), |o| (o.radius().round(), gap(o, b).round()));
    let seam = rider.map_or((-2.0, 1.0), |o| cut_by(o, Some(b)));
    let mut pixels = Vec::with_capacity(size * size);
    for y in 0..size {
        for x in 0..size {
            let i = y * (size + 2) + x;
            if body[i] == 0.0 {
                pixels.push(Color32::TRANSPARENT);
                continue;
            }
            let (mx, my) = (x as f64 / 2.0 - half, y as f64 / 2.0 - half);
            let out = (mx / round + 0.36).hypot(my / round - 0.27);
            let mut shade = 0.22 * smooth(0.92, 1.14, out) + 0.16 * smooth(1.05, 1.4, out);
            if ru > 0.0 {
                let s = (my - lift + 2.5 * (1.0 - seam.1)) / ru;
                let s = s.min(seam.0 + (s - seam.0) / seam.1);
                shade = shade.max(0.42 * (1.0 - smooth(1.12, 1.34, (mx - ru * 0.2).hypot(s * ru) / ru)));
            }
            let ink = 0.82 * stipple.ink((mx * 2.0) as i32, (my * 2.0) as i32, 0.012 + shade);
            pixels.push(pixel(body[i], ink + rim_ink * f64::from(line[i])));
        }
    }
    ColorImage::new([size, size], pixels)
}

const EYES: [&[(f64, f64)]; 2] = [&[(-1.0, 0.35), (-0.25, 1.1), (0.85, 0.75), (1.0, -0.45), (0.1, -1.05), (-0.85, -0.7)], &[(-0.85, 0.85), (0.5, 1.05), (1.1, -0.1), (0.4, -1.05), (-0.95, -0.55)]];
#[rustfmt::skip]
const NOSE: [(f64, f64); 12] = [
    (28.8, 3.3), (22.4, 3.4), (19.6, 3.5), (12.8, 4.3), (0.2, 4.7), (-3.1, 3.0), (-5.0, 0.6), (-4.7, -1.5), (0.4, -4.6), (7.2, -3.8), (23.2, -1.8), (28.6, -1.0),
];
type ScarfPiece = (Color32, f64, [(f64, f64); 4]);

/// A scarf: its end, and the two halves of what goes round the neck.
const SCARF: [ScarfPiece; 3] = [
    (Color32::from_rgb(198, 97, 70), 0.28, [(0.14, -0.95), (0.66, -0.9), (0.93, -2.08), (0.33, -2.21)]),
    (CARROT, 0.2, [(-0.85, -0.57), (0.04, -0.72), (0.08, -1.21), (-0.88, -1.04)]),
    (CARROT, 0.2, [(-0.04, -0.72), (0.86, -0.54), (0.9, -1.0), (0.0, -1.21)]),
];

/// A shape with its corners cut round, `round` of the way to the next.
fn rounded(points: &[(f64, f64)], round: f64, at: impl Fn(f64, f64) -> Pos2) -> Vec<Pos2> {
    let pts: Vec<Pos2> = points.iter().map(|p| at(p.0, p.1)).collect();
    let n = pts.len();
    let mut out = vec![];
    for (i, p) in pts.iter().enumerate() {
        let toward = |q: Pos2| *p + (q - *p) * round as f32 / 2.0;
        let (a, b) = (toward(pts[(i + n - 1) % n]), toward(pts[(i + 1) % n]));
        for k in 0..4 {
            let t = k as f32 / 3.0;
            out.push(a.lerp(*p, t).lerp(p.lerp(b, t), t));
        }
    }
    out
}

/// A snowman's face, scarf and arms; with `plop`, flying off as it falls.
fn face(p: &Painter, head: &Ball, under: &Ball, plop: Option<&Plop>, at: &impl Fn(f64, f64) -> Pos2) {
    // A part whose middle is `mid`, and which way it flies.
    let part = |mid: (f64, f64), dir: f64, points: Vec<Pos2>| -> Vec<Pos2> {
        let Some(plop) = plop else { return points };
        let (t, sign) = (plop.landed, dir.signum());
        let from = at(mid.0, mid.1);
        let by = vec2(((sign * 70.0 + dir * plop.radius.min(22.0)) * t) as f32, (210.0 * t + 40.0 * t * t) as f32);
        let turn = egui::emath::Rot2::from_angle((sign * 8.0 * t) as f32);
        points.into_iter().map(|q| from + by + turn * (q - from)).collect()
    };
    let clip = p.clip_rect();
    let p = &match plop {
        Some(plop) => p.with_clip_rect(clip.intersect(Rect::from_min_max(clip.min, pos2(clip.right(), at(0.0, plop.ground + 2.0).y)))),
        None => p.clone(),
    };
    let fill = |points: Vec<Pos2>, color: Color32| p.add(Shape::convex_polygon(points, color, Stroke::NONE));
    let slumped = plop.map_or(0.0, |p| p.slumped);
    let age = head.head - FACE_DELAY;
    let pop = 1.0 - (-7.0 * age).exp() * (14.0 * age).cos();
    let r = head.radius();
    let gaze = (0.6 + (head.gaze.0 - 0.6) * 0.79, head.gaze.1 * 0.79);
    let cx = head.x + gaze.0 * r * 0.25;
    let eye = r.min(6.0 + r * 0.45) * pop;
    let size = eye * 0.125 * (1.0 - smooth(0.0, 0.12, slumped));
    let eye_z = head.z + r * (0.34 + 0.11 * gaze.1);
    for (side, shape) in [-1.0, 1.0].into_iter().zip(EYES) {
        let x = cx + side * r * 0.32;
        fill(part((x, eye_z), side * 0.7, rounded(shape, 0.7, |a, b| at(x + a * size, eye_z + b * size))), COAL);
    }
    let (k, z) = (eye * 0.03, head.z + r * (0.12 * gaze.1 + 0.02));
    let way = if gaze.0 < 0.0 { -1.0 } else { 1.0 };
    let long = gaze.0.abs().max(slumped).max(0.14);
    fill(part((cx, z), 0.55, rounded(&NOSE, 0.7, |a, b| at(cx + way * a * if a > 0.0 { long } else { 1.0 } * k, z + (b + a * (0.07 + 0.16 * gaze.1)) * k))), CARROT);
    let shown = (2.0 * smooth(0.3, 0.6, head.head)).min(1.0) as f32;
    for (color, round, corners) in SCARF.iter().filter(|_| head.scarf) {
        fill(part((head.x, head.z - r), -0.35, rounded(corners, *round, |a, b| at(head.x + a * r, head.z + b * r))), color.gamma_multiply(shown));
    }
    let ru = under.radius();
    let long = (4.05 + ru * 0.37) * pop;
    // It waves as it comes to be.
    let wave = ((age / 1.9).min(1.0) * std::f64::consts::PI).sin() * (0.3 + 0.27 * (age * 15.0).sin());
    for side in [-1.0, 1.0] {
        let base = 0.52 + if side > 0.0 { wave } else { 0.0 };
        let arm = |t: f64, more: f64| {
            let a = base + more + 0.145 * (t - 0.8) + 0.038 * (t * 9.0 + side).sin();
            (under.x + side * (ru * 0.85 + a.cos() * long * t), under.z + ru * 0.24 + a.sin() * long * t)
        };
        let to = |q: (f64, f64)| at(q.0, q.1);
        for line in [(0..=12).map(|i| to(arm(f64::from(i) / 12.0, 0.0))).collect::<Vec<_>>(), vec![to(arm(0.65, 0.0)), to(arm(0.9, 0.28))]] {
            p.add(Shape::line(part(arm(0.0, 0.0), side * 1.35, line), Stroke::new(1.75, COAL.gamma_multiply(shown))));
        }
    }
}
