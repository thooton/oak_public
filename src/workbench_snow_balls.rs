//! The hand in the snow: it plows the snow on the message box, rolls it
//! into balls, and picks them up, stacks and throws them; a stack on a
//! large enough ball becomes a snowman (`workbench_snow.rs`; after the
//! same source as `workbench_snow_drift.rs`).
//!
//! Lengths are points, times seconds; `x` is from the box's left and `z` up
//! from its top.

use crate::workbench_snow_drift::{Bank, Field, Moving, lerp, shoulder, smooth};

use rand::RngExt;

/// A ball this heavy falls apart into a heap.
const HEAVY: f64 = 5300.0;
/// How long a head is on before it gets a face.
pub(crate) const FACE_DELAY: f64 = 0.25;

/// A snowball. Others are known by their `id`: one that has gone is just
/// not there.
#[derive(Clone, Copy, Default)]
pub(crate) struct Ball {
    pub(crate) id: u32,
    pub(crate) x: f64,
    pub(crate) z: f64,
    vx: f64,
    vz: f64,
    mass: f64,
    pub(crate) angle: f64,
    /// How flat it still is from being rolled up, 1 to 0.
    pub(crate) flat: f64,
    /// The ball it stands on, and how far it has settled there.
    pub(crate) on: Option<u32>,
    pub(crate) settled: f64,
    grounded: bool,
    wedged: bool,
    merging: Option<u32>,
    /// A nudge it still wobbles from: how far, and for how long it has.
    riding: Option<(f64, f64)>,
    /// How it leans on the one that carries it, and how fast that turns.
    carried: Option<(f64, f64)>,
    /// It carries others, in the hand or not; how long it has been down.
    carrying: Option<(bool, f64)>,
    /// How long it has been a snowman's head, or on top without being one.
    pub(crate) head: f64,
    faceless: f64,
    pub(crate) gaze: (f64, f64),
    pub(crate) scarf: bool,
}

impl Ball {
    pub(crate) fn radius(&self) -> f64 {
        (self.mass / 1.6 / std::f64::consts::PI).max(0.0).sqrt()
    }

    fn rolls(&self) -> bool {
        self.carrying.is_none() && self.vx.abs() > 25.0
    }
}

/// How far apart the middles of two balls are when one stands on the
/// other: less as the upper one settles.
pub(crate) fn gap(a: &Ball, b: &Ball) -> f64 {
    let settled = if a.z > b.z { a.settled } else { b.settled };
    (a.radius() + b.radius()) * lerp(0.88, 0.81, settled)
}

/// Puts `ball` on `under` at an angle, at rest.
fn place_on(ball: &mut Ball, under: &Ball, angle: f64) {
    let g = gap(ball, under);
    (ball.x, ball.z) = (under.x + angle.sin() * g, under.z + angle.cos() * g);
    (ball.vx, ball.vz) = (0.0, 0.0);
}

/// Moves `a` out to `min` from `b`; how fast it came in.
fn separate(a: &mut Ball, b: (f64, f64), min: f64) -> f64 {
    let dist = (a.x - b.0).hypot(a.z - b.1);
    if dist == 0.0 || dist >= min {
        return 0.0;
    }
    let (nx, nz) = ((a.x - b.0) / dist, (a.z - b.1) / dist);
    let push = (-a.vx * nx - a.vz * nz).max(0.0);
    (a.x, a.z) = (b.0 + nx * min, b.1 + nz * min);
    a.vx += push * nx;
    a.vz += push * nz;
    push
}

/// The snow the hand pushes along in front of it.
struct Plow {
    mass: f64,
    way: f64,
    back: f64,
    half: f64,
    height: f64,
    ahead: f64,
    lumps: f64,
    strain: f64,
    jolt: f64,
    squash: f64,
    depth: Vec<f64>,
}

impl Plow {
    fn new(width: usize) -> Plow {
        Plow { mass: 0.0, way: 1.0, back: 0.0, half: 0.0, height: 0.0, ahead: 0.0, lumps: 0.0, strain: 0.0, jolt: 0.0, squash: 0.0, depth: vec![0.0; width] }
    }

    fn clear(&mut self) {
        self.depth.fill(0.0);
        (self.mass, self.height, self.half) = (0.0, 0.0, 0.0);
    }

    fn let_go(&mut self, d: &mut Bank) {
        if self.mass > 0.0 {
            for (c, z) in self.depth.iter().enumerate() {
                d.add(c, (z - d.depth[c]).max(0.0), 1.2);
            }
            self.clear();
        }
    }

    /// The hand moved by (`dx`, `dz`) to (`x`, `z`) in the snow.
    fn touch(&mut self, x: f64, z: f64, dx: f64, dz: f64, speed: f64, d: &mut Bank) {
        let big = self.mass > 40.0;
        if z < if big { -20.0 } else { -9.0 } || z > 38.0 {
            self.let_go(d);
            return;
        }
        if !big && -dz > dx.abs() * 1.5 {
            self.dent(x, z, d);
            return;
        }
        if (x - self.back) * self.way < -5.0 {
            self.let_go(d);
        }
        if self.mass == 0.0 {
            self.way = if dx < 0.0 { -1.0 } else { 1.0 };
            self.back = x - dx;
            self.ahead = d.depth_at(x + self.way * 8.0).min(8.0);
        }
        let advance = (x - self.back) * self.way;
        if advance > 0.0 {
            self.push(x, z, advance, speed.min(1100.0), d);
        }
    }

    /// Pressed straight down: a dimple.
    fn dent(&mut self, x: f64, z: f64, d: &mut Bank) {
        for c in d.around(x, 11.0) {
            self.strain += 2.5 * d.pack(c, z + ((c as f64 - x) / 5.6).powi(4) - d.floor[c]);
        }
        if self.strain > 80.0 {
            self.strain = 0.0;
            d.spray(7.0, Moving { x, z: z + 7.0, vx: 0.0, vz: 70.0 }, 6.0, 40.0);
        }
    }

    fn push(&mut self, x: f64, z: f64, advance: f64, speed: f64, d: &mut Bank) {
        let (way, half, height) = (self.way, self.half, self.height);
        let to = (z - 7.0).min(30.0 - self.mass * 0.4).max(0.0);
        let mut cut = 0.0;
        for c in d.around(x, 12.0) {
            cut += d.cut(c, (to - d.floor[c]).max(0.9) + (c as f64 - x).powi(2) * 0.22, 0.0);
        }
        self.back = x;
        self.lumps += advance * 0.16;
        self.mass += cut * (1.0 - self.mass / 1100.0).max(0.0);
        if self.mass == 0.0 {
            return;
        }
        let ahead = x + way * half * 1.8;
        self.ahead += (d.depth_at(ahead + way * 4.0).min(8.0) - self.ahead) * advance * 0.03;
        let shed = self.mass * advance * 0.035 * ((speed - 450.0) / 650.0).clamp(0.0, 1.0).powi(2);
        self.mass -= shed;
        d.spray(shed, Moving { x: x + way * half, z: height, vx: way * speed * 0.6, vz: 70.0 + speed * 0.2 }, 4.0, 40.0);
        let end = if way > 0.0 { d.width as f64 } else { 0.0 };
        if (ahead - end) * way > 0.0 {
            // Over the end it goes.
            let shed = self.mass.min(advance * (3.0 + self.mass / ((end - x) * way).max(8.0)));
            self.mass -= shed;
            d.spray(shed, Moving { x: end + way * 10.0, z: height * 0.35, vx: way * (30.0 + speed / 2.0).min(150.0), vz: 0.0 }, 6.0, 14.0);
        }
        self.strain += cut + advance * self.mass / 250.0;
        if self.strain > 80.0 {
            let big = 0.3 + (self.mass / 900.0).min(0.7);
            self.strain = d.rng.random::<f64>() * 45.0;
            self.jolt = 1.0;
            d.spray(5.0 + big * 12.0, Moving { x: x + way * half * 1.4, z: height * 0.9 + 1.0, vx: way * (speed * 1.15 + 30.0), vz: 75.0 }, 3.0, 25.0);
        }
        if self.mass < 0.01 {
            self.clear();
        }
    }

    /// Its shape by column. Whether it still gives.
    fn shape(&mut self, dt: f64, d: &Bank) -> bool {
        self.jolt *= (-14.0 * dt).exp();
        self.squash += (self.jolt - self.squash) * (1.0 - (-30.0 * dt).exp());
        if self.mass == 0.0 {
            return false;
        }
        let fill = (self.mass / 30.0).min(1.0);
        let r = (self.mass * 0.2).sqrt();
        self.height = (self.ahead * 0.75 * fill + r) * (1.0 - 0.1 * self.squash);
        self.half = (4.0 * fill + r * 1.25) * (1.0 + 0.08 * self.squash);
        let mid = self.back + self.way * (2.0 + self.half);
        self.depth.fill(0.0);
        for c in d.around(mid, self.half) {
            let x = c as f64;
            let a = (1.0 - ((x - mid) / self.half).abs().powf(2.3)).max(0.0).powf(0.6);
            let o = (x - mid) * self.way - self.lumps;
            let bump = 1.9 * (o / 3.7 + (o / 7.3).sin()).sin().abs() + 0.8 * (o / 1.45 + 1.7 * (o / 4.1).sin()).sin().abs() - 1.5;
            self.depth[c] = (self.height * a + bump * (r / 7.0).min(1.0) * a.sqrt()) * shoulder(x.min(d.width as f64 - 1.0 - x), 12.0);
        }
        self.squash > 0.01
    }
}

/// A stack that fell over, melting into a mound.
pub(crate) struct Plop {
    /// From the lowest up.
    pub(crate) balls: Vec<Ball>,
    pub(crate) mid: f64,
    pub(crate) radius: f64,
    pub(crate) reach: f64,
    pub(crate) ground: f64,
    /// How far it has gone down, 0 to 1, and for how long.
    pub(crate) slumped: f64,
    pub(crate) landed: f64,
    fall: f64,
}

impl Plop {
    fn new(balls: Vec<Ball>, d: &Bank, p: &Field) -> Plop {
        let (first, last) = (balls[0], balls[balls.len() - 1]);
        let mid = (last.x + first.vx.clamp(-300.0, 300.0) / 9.0).clamp(44.0, (d.width as f64 - 44.0).max(44.0));
        let radius = balls.iter().map(Ball::radius).fold(0.0, f64::max);
        let mut plop = Plop { balls, mid, radius, reach: radius * 3.2, ground: 0.0, slumped: 0.0, landed: 0.0, fall: 0.0 };
        plop.ground = plop.top_at(mid, d, p);
        plop
    }

    pub(crate) fn top_at(&self, x: f64, d: &Bank, p: &Field) -> f64 {
        let lies = d.col(x).map_or(0.0, |c| p.depth[c]);
        lies + lerp(d.depth_at(x), 7.0, (lies / 30.0).min(1.0))
    }

    /// Whether it is still going.
    fn step(&mut self, dt: f64, d: &mut Bank, p: &mut Field) -> bool {
        if self.landed == 0.0 {
            if self.balls[0].z - self.balls[0].radius() > self.top_at(self.balls[0].x, d, p) + 2.0 {
                self.fall += 1100.0 * dt;
                for b in &mut self.balls {
                    b.z -= self.fall * dt;
                }
                return true;
            }
            let (mid, r) = (self.mid, self.radius);
            let z = self.top_at(mid, d, p) + r * 0.8;
            for way in [-1.0, 1.0] {
                d.spray(r * 26.0, Moving { x: mid + way * r * 1.3, z, vx: way * 520.0, vz: 560.0 }, 8.0, 170.0);
            }
        }
        self.landed += dt;
        let t = self.landed;
        let slump = 1.0 - (1.0 + 7.8 * t) * (-9.0 * t).exp();
        let sink: f64 = self.balls.iter().enumerate().map(|(i, b)| b.radius() * 0.85f64.powi(i as i32)).sum();
        let amount = sink * (slump - self.slumped);
        for c in d.around(self.mid, self.reach) {
            let x = c as f64;
            let s = amount * (1.0 - ((x - self.mid) / self.reach).powi(2)).powi(2) * shoulder(x.min(d.width as f64 - 1.0 - x), 40.0);
            let packed = s * smooth(8.0, 22.0, p.depth[c]);
            let loose = 1.0 - smooth(38.0, 60.0, d.depth[c]);
            p.add(c, packed);
            d.add(c, (s - packed) * loose, 0.6);
        }
        self.slumped = slump;
        t < 1.0
    }
}

/// A lower ball pulled out of a snowman: it gives a little, then the lot
/// falls over.
struct Tug {
    stack: Vec<u32>,
    from: (f64, f64),
    give: f64,
    pointer: Option<(f64, f64)>,
    seconds: f64,
    lean: f64,
    at_end: bool,
}

impl Tug {
    /// Where the ball goes with the pointer at `p`.
    fn step(&mut self, dt: f64, p: (f64, f64), width: f64) -> (f64, f64) {
        let from = *self.pointer.get_or_insert(p);
        let (dx, dz) = (p.0 - from.0, p.1 - from.1);
        if self.seconds > 0.0 || dx.abs() > 2.0 || dz.abs() > 2.0 {
            self.seconds += dt;
        }
        let t = (dx / 2.0).tanh();
        let x = self.from.0 + t * self.give;
        self.lean = -t * 0.26;
        self.at_end = self.seconds > 0.0 && x.min(width - x) < 70.0;
        (x, self.from.1 + dz.clamp(-2.0, 2.0))
    }
}

#[derive(Default)]
pub(crate) struct Balls {
    pub(crate) all: Vec<Ball>,
    pub(crate) plops: Vec<Plop>,
    last: u32,
    held: Option<u32>,
    pushed: Option<u32>,
    way: f64,
    tug: Option<Tug>,
    /// What was held fell apart: the hand does nothing till it lets go.
    lost: bool,
}

impl Balls {
    fn at(&self, id: Option<u32>) -> Option<usize> {
        self.all.iter().position(|b| Some(b.id) == id)
    }

    pub(crate) fn get(&self, id: Option<u32>) -> Option<&Ball> {
        self.at(id).map(|i| &self.all[i])
    }

    /// The ball that stands on `id`.
    pub(crate) fn rider(&self, id: u32) -> Option<&Ball> {
        self.all.iter().find(|b| b.on == Some(id))
    }

    fn carries(&self, id: u32) -> bool {
        self.rider(id).is_some()
    }

    /// The stack ball `i` belongs to, up to it, the lowest first.
    fn stack(&self, i: usize) -> Vec<usize> {
        let mut chain = vec![i];
        while let Some(j) = self.at(self.all[chain[0]].on).filter(|j| !chain.contains(j)) {
            chain.insert(0, j);
        }
        chain
    }

    fn lift(&self, i: usize) -> f64 {
        self.stack(i).windows(2).map(|w| gap(&self.all[w[1]], &self.all[w[0]])).sum()
    }

    fn make(&mut self, ball: Ball, d: &mut Bank) -> u32 {
        self.last += 1;
        self.all.push(Ball { id: self.last, angle: d.rng.random::<f64>() * 6.0, ..ball });
        if self.all.len() > 12 {
            self.burst(0, 0.0, d);
        }
        self.last
    }

    /// The top ball within `slack` of a point.
    fn near(&self, p: (f64, f64), slack: f64) -> Option<usize> {
        self.all.iter().rposition(|b| (b.x - p.0).hypot(b.z - p.1) < b.radius() + slack)
    }

    fn slumps_at(&self, x: f64) -> bool {
        self.plops.iter().any(|p| (p.mid - x).abs() < p.radius * 4.0)
    }

    fn hold(&mut self, id: u32) {
        self.tug = self.at(Some(id)).and_then(|i| self.tug_on(i));
        self.held = Some(id);
        self.carry(0.0, 0.0);
    }

    pub(crate) fn drop(&mut self, d: &mut Bank) {
        self.lost = false;
        if let Some(i) = self.at(self.held).filter(|i| self.all[*i].mass < 20.0) {
            self.burst(i, 0.0, d);
        }
        self.held = None;
    }

    pub(crate) fn holds(&self) -> bool {
        self.held.is_some()
    }

    /// Where the ball the hand pushes is.
    pub(crate) fn pushed_at(&self) -> Option<f64> {
        self.get(self.pushed).map(|b| b.x)
    }

    fn planted(&self, id: u32) -> bool {
        self.held != Some(id) && self.carries(id)
    }

    /// Balls on the snow go down with it. `before`: how deep it was.
    pub(crate) fn sink(&mut self, before: &[f64], d: &Bank, p: &Field) {
        let sink: Vec<f64> = (0..self.all.len())
            .map(|i| {
                let base = &self.all[self.stack(i)[0]];
                match d.col(base.x) {
                    Some(c) if base.grounded => ((base.z - base.radius()).min(before.get(c).copied().unwrap_or(0.0)) - p.depth[c]).max(0.0),
                    _ => 0.0,
                }
            })
            .collect();
        for (b, s) in self.all.iter_mut().zip(sink) {
            b.z -= s;
        }
    }

    pub(crate) fn wobble_heads(&mut self, nudge: f64) {
        for b in &mut self.all {
            if b.head > 0.0 && b.carried.is_none() && b.riding.is_none() {
                b.riding = Some((nudge * 0.1, -0.36));
            }
        }
    }

    /// Takes the ball in front of the hand along, and leaves it when the
    /// hand goes elsewhere.
    fn follow(&mut self, p: (f64, f64), hand: (f64, f64), dx: f64, dz: f64) {
        if let Some(b) = self.get(self.pushed) {
            let r = b.radius();
            let near = p.1 > -20.0 && p.1 < b.z + r + 40.0 && ((b.x - p.0) * self.way + 10.0).abs() < r + 32.0;
            if self.held.is_none() && b.mass > 0.0 && b.z > -6.0 && near {
                return;
            }
        }
        self.pushed = None;
        if self.held.is_some() || dx.abs() <= dz.abs() || p.1 < -9.0 {
            return;
        }
        let way = dx.signum();
        let found = self.all.iter().find(|b| {
            let (r, ahead) = (b.radius(), (b.x - hand.0) * way);
            b.on.is_none() && !self.carries(b.id) && b.grounded && p.1 > b.z - r - 20.0 && p.1 < b.z + r && ahead > 0.0 && ahead < r + 3.0 + dx.abs()
        });
        self.pushed = found.map(|b| b.id);
        self.way = way;
    }

    /// Moves everything. Whether anything did.
    fn step(&mut self, dt: f64, pointer: (f64, f64), box_h: f64, d: &mut Bank, p: &mut Field) -> bool {
        let before: Vec<(u32, f64, f64)> = self.all.iter().map(|b| (b.id, b.x, b.z)).collect();
        if self.held.is_none() && self.tug.as_ref().is_none_or(|t| t.seconds == 0.0) {
            self.tug = None;
        }
        if self.tug.is_none() {
            self.tug = self.at(self.held).and_then(|i| self.tug_on(i));
        }
        let target = self.tug.as_mut().map_or(pointer, |t| t.step(dt, pointer, d.width as f64));
        let sub = (dt * 240.0).ceil();
        for _ in 0..sub as usize {
            for i in 0..self.all.len() {
                let b = self.all[i];
                if let Some(to) = self.at(b.merging).filter(|j| self.all[*j].mass > 0.0) {
                    let moved = if b.mass < 30.0 { b.mass } else { b.mass * 11.0 * dt / sub };
                    let into = self.all[to];
                    self.all[to].mass += moved;
                    let b = &mut self.all[i];
                    b.mass -= moved;
                    b.x += (into.vx * 0.6 + (into.x - b.x) * 2.0) * dt / sub;
                } else if b.mass > 0.0 && (self.held == Some(b.id) || (b.carried.is_none() && b.riding.is_none())) {
                    self.all[i].merging = None;
                    self.advance(i, dt / sub, target, box_h, d, p);
                }
            }
        }
        self.step_plops(dt, d, p);
        let mut changed = self.all.iter().any(|b| {
            let moved = before.iter().find(|w| w.0 == b.id).is_none_or(|w| (b.x - w.1).hypot(b.z - w.2) > dt);
            b.flat > 0.01 || b.merging.is_some() || b.carrying.is_some() || b.riding.is_some() || moved
        });
        let keep: Vec<bool> = (0..self.all.len()).map(|i| self.all[i].mass > 0.0 && (self.all[i].z > -1200.0 || self.held == Some(self.all[self.stack(i)[0]].id))).collect();
        let mut kept = keep.iter();
        self.all.retain(|_| *kept.next().unwrap_or(&false));

        // Each stack settles, all of it going down as it does.
        let lifts: Vec<f64> = (0..self.all.len()).map(|i| self.lift(i)).collect();
        for b in &mut self.all {
            b.settled += (if b.on.is_some() || b.carrying.is_some() { 1.0 } else { 0.0 } - b.settled) * 14.0 * dt;
        }
        let after: Vec<f64> = (0..self.all.len()).map(|i| self.lift(i)).collect();
        for (b, (a, z)) in self.all.iter_mut().zip(after.iter().zip(&lifts)) {
            b.z += a - z;
        }
        for i in 0..self.all.len() {
            let mut b = self.all[i];
            let under = self.get(b.on).filter(|u| u.mass > 0.0 && self.held != Some(b.id));
            b.riding = match (b.riding, under) {
                (Some((lean, s)), Some(under)) if s < 1.3 => {
                    let s = s + dt;
                    place_on(&mut b, under, lean * (-2.6 * s).exp() * (12.0 * s * s).cos());
                    Some((lean, s))
                }
                _ => None,
            };
            self.all[i] = b;
        }
        self.carry(dt, self.tug.as_ref().map_or(0.0, |t| t.lean));
        for i in 0..self.all.len() {
            let b = self.all[i];
            if b.grounded && self.planted(b.id) {
                p.spare(b.x, b.radius() + 8.0, b.z - b.radius() - 1.0);
            }
        }
        for i in 0..self.all.len() {
            let mut b = self.all[i];
            let under = self.get(b.on).copied();
            let on_top = b.on.is_some() && !self.carries(b.id);
            let head = if on_top && (b.head > 0.0 || self.all[self.stack(i)[0]].radius() >= 10.5) { (b.head + dt).min(2.2) } else { 0.0 };
            changed |= head != b.head;
            b.head = head;
            b.faceless = if (b.wedged && b.vx.hypot(b.vz) < 25.0) || (on_top && head == 0.0) { b.faceless + dt } else { 0.0 };
            b.scarf = head > 0.0 && (b.scarf || under.is_some_and(|u| u.on.is_some()));
            if let Some(under) = under.filter(|_| head > 0.0) {
                b.mass += (under.mass * 0.45 - b.mass).max(0.0) * 7.0 * dt;
                let gx = ((pointer.0 - b.x) / 60.0).clamp(-1.0, 1.0) - b.gaze.0;
                let gz = ((pointer.1 - b.z - b.radius() / 4.0) / 70.0).clamp(-1.0, 1.0) - b.gaze.1;
                changed |= gx.hypot(gz) > 0.02;
                b.gaze.0 += gx * 9.0 * dt;
                b.gaze.1 += gz * 9.0 * dt;
            }
            self.all[i] = b;
        }
        changed || !self.plops.is_empty()
    }

    /// The stacks with a head.
    fn snowmen(&self) -> Vec<Vec<usize>> {
        (0..self.all.len()).filter(|i| self.all[*i].on.is_some() && self.all[*i].head > 0.0).map(|i| self.stack(i)).collect()
    }

    fn tug_on(&self, i: usize) -> Option<Tug> {
        let stack = self.snowmen().into_iter().find(|s| s[..s.len() - 1].contains(&i))?;
        let b = &self.all[i];
        Some(Tug { stack: stack.iter().map(|j| self.all[*j].id).collect(), from: (b.x, b.z), give: 1.5f64.min(b.radius() / 2.0), pointer: None, seconds: 0.0, lean: 0.0, at_end: false })
    }

    /// What can't stand falls over, and those that have go on melting.
    fn step_plops(&mut self, dt: f64, d: &mut Bank, p: &mut Field) {
        if self.tug.as_ref().is_some_and(|t| t.at_end || t.seconds > 0.06)
            && let Some(t) = self.tug.take()
        {
            self.plop(&t.stack, d, p);
        }
        let ids = |s: &Self, stack: &[usize]| stack.iter().map(|i| s.all[*i].id).collect::<Vec<_>>();
        for i in 0..self.all.len() {
            let b = self.all[i];
            if self.carries(b.id) {
                continue;
            }
            let stack = self.stack(i);
            let heavy = self.get(b.on).is_some_and(|u| b.on != self.held && b.radius() > u.radius() * 1.2 && u.mass > 0.0);
            if stack.len() > 3 || heavy || b.faceless > 0.1 {
                self.plop(&ids(self, &stack), d, p);
            }
        }
        for stack in self.snowmen() {
            if d.col(self.all[stack[0]].x).is_none() {
                self.plop(&ids(self, &stack), d, p);
            }
        }
        for i in 0..self.all.len() {
            if self.all[i].mass >= HEAVY {
                self.all[i].mass = HEAVY;
                let b = self.all[i];
                if b.grounded && !self.carries(b.id) {
                    self.plop(&[b.id], d, p);
                }
            }
        }
        self.plops.retain_mut(|plop| plop.step(dt, d, p));
    }

    fn plop(&mut self, ids: &[u32], d: &Bank, p: &Field) {
        let group: Vec<usize> = ids.iter().filter_map(|id| self.at(Some(*id))).filter(|i| self.all[*i].mass > 0.0).collect();
        if group.is_empty() {
            return;
        }
        self.plops.push(Plop::new(group.iter().map(|i| self.all[*i]).collect(), d, p));
        for i in group {
            self.all[i].mass = 0.0;
            if self.held == Some(self.all[i].id) {
                self.held = None;
                self.lost = true;
            }
        }
    }

    /// How far over `i`'s middle what it carries goes.
    fn reach_above(&self, i: usize) -> f64 {
        let b = &self.all[i];
        let rider = self.all.iter().position(|r| r.carried.is_some() && r.on == Some(b.id) && r.id != b.id);
        rider.map_or(b.radius(), |j| gap(b, &self.all[j]) + self.reach_above(j))
    }

    /// Those on a ball the hand moves lean and go along with it.
    fn carry(&mut self, dt: f64, lean: f64) {
        let held = self.held;
        if let Some(i) = self.at(held).filter(|_| held.is_some_and(|h| self.all.iter().any(|b| b.on == Some(h)))) {
            self.all[i].carrying = Some((true, 0.0));
        }
        let mut done: Vec<u32> = vec![];
        for i in 0..self.all.len() {
            let b = self.all[i];
            let Some((was_held, mut down)) = b.carrying else { continue };
            let is_held = held == Some(b.id);
            let flung = was_held && !is_held && b.vx.hypot(b.vz) > 1000.0;
            let planted = !is_held && (b.on.is_some() || b.wedged || b.grounded);
            down = if planted { down + dt } else { 0.0 };
            if planted {
                self.all[i].vx *= (-22.0 * dt).exp();
            }
            let empty = !self.all.iter().any(|r| r.on == Some(b.id) && held != Some(r.id));
            if flung || down > 0.7 || empty || b.riding.is_some() {
                self.all[i].carrying = None;
                continue;
            }
            self.all[i].carrying = Some((is_held, down));
            let lean = (-self.all[i].vx / 900.0).clamp(-0.2, 0.2) + if is_held { lean } else { 0.0 };
            let mut from = vec![i];
            while let Some(u) = from.pop() {
                let under = self.all[u];
                for j in 0..self.all.len() {
                    let mut r = self.all[j];
                    if r.on != Some(under.id) || held == Some(r.id) || done.contains(&r.id) {
                        continue;
                    }
                    done.push(r.id);
                    let (mut at, mut spin) = r.carried.unwrap_or(((r.x - under.x).atan2(r.z - under.z), 0.0));
                    let to = lean + under.carried.map_or(0.0, |c| c.0) * 0.55;
                    spin += ((to - at) * 170.0 - spin * 8.0) * dt;
                    at = (at + spin * dt).clamp(-0.55, 0.55);
                    r.carried = Some((at, spin));
                    place_on(&mut r, &under, at);
                    (r.vx, r.vz) = (under.vx * 0.9, under.vz);
                    self.all[j] = r;
                    from.push(j);
                }
            }
        }
        for b in &mut self.all {
            if !done.contains(&b.id) {
                b.carried = None;
            }
        }
    }

    /// Moves ball `i`: to `target` in the hand, else as it rolls and falls.
    fn advance(&mut self, i: usize, dt: f64, target: (f64, f64), box_h: f64, d: &mut Bank, p: &mut Field) {
        let mut b = self.all[i];
        let (x0, z0, r) = (b.x, b.z, b.radius());
        let held = self.held == Some(b.id);
        b.grounded = false;
        if held {
            let k = 1700.0 / (1.0 + b.mass / 600.0);
            let damp = 1.7 * k.sqrt();
            b.vx += ((target.0 - b.x) * k - b.vx * damp) * dt;
            b.vz += ((target.1 - b.z) * k - b.vz * damp) * dt;
        } else if self.pushed == Some(b.id) {
            let k = 1500.0 / (1.0 + b.mass / 1500.0);
            let push = ((target.0 - b.x) * self.way + r + 3.0).max(0.0);
            b.vx += (self.way * push * k - b.vx * 1.8 * k.sqrt()) * dt;
        } else {
            b.vx -= b.vx * 0.5 * dt;
        }
        b.vz -= 1500.0 * dt;
        b.x += b.vx * dt;
        b.z += b.vz * dt;
        b.flat *= 1.0 - 7.0 * dt;
        if held && b.mass < 230.0 && b.z.abs() < 26.0 {
            for c in d.around(b.x, 22.0) {
                b.mass += d.cut(c, d.depth[c] - 60.0 * dt * (1.0 - ((c as f64 - b.x) / 22.0).powi(2)), 0.4);
            }
        }
        match d.col(b.x) {
            Some(c) if z0 > d.floor[c] - 3.0 => {
                if !self.meet_snow(&mut b, c, dt, x0, z0, d, p) {
                    self.all[i] = b;
                    return;
                }
            }
            _ => {
                // Past the box's ends, or below its top: it is in the way.
                let lift = self.reach_above(i) - r;
                let (left, right) = (11.0, (d.width as f64 - 12.0).max(11.0));
                let low = (14.0 - box_h - lift).min(-14.0);
                let inside = |x: f64, z: f64| (left..=right).contains(&x) && (low..=-14.0).contains(&z);
                if held && inside(b.x, b.z) && !inside(x0, z0) {
                    (b.x, b.z, b.vx, b.vz) = (x0, z0, 0.0, 0.0);
                }
                let edge = (b.x.clamp(left, right), b.z.clamp(low, -14.0));
                if separate(&mut b, edge, r + 13.0) > 470.0 && !held && b.carrying.is_none() {
                    self.all[i] = b;
                    self.burst(i, 0.0, d);
                    return;
                }
            }
        }
        self.all[i] = b;
        self.meet_others(i, x0, dt, d);
        let b = &mut self.all[i];
        if b.carrying.is_none() {
            b.angle += (b.x - x0) / r.max(6.0) * if b.grounded { 1.0 } else { 0.15 };
        }
    }

    /// A ball at the snow of column `c`: it rests on it, rolls it up and
    /// presses it down. False when it burst.
    fn meet_snow(&self, b: &mut Ball, c: usize, dt: f64, x0: f64, z0: f64, d: &mut Bank, p: &mut Field) -> bool {
        let r = b.radius();
        let loose = self.held != Some(b.id);
        let travel = (b.x - x0).abs();
        let floor = d.floor[c] + d.packed(c) + r - 1.0;
        let sink = p.depth[c].min((z0 - floor).max(0.0) + travel * 1.2);
        let rest = floor + if b.on.is_some() { 0.0 } else { sink };
        if self.pushed == Some(b.id) {
            let packed = (d.depth_at(b.x + self.way * (r + 2.0)) / 7.0).min(1.0);
            b.mass += travel * (3.0 - 2.2 * packed) * (1.0 - b.mass / 2500.0).max(0.0);
        }
        if b.z < rest {
            b.z = rest;
            b.grounded = true;
            if b.rolls() {
                let take = travel * 4.0 / r * (1.0 - b.mass / 6000.0).max(0.0);
                for c in d.around(b.x, r) {
                    b.mass += p.take(c, take * (1.0 - ((c as f64 - b.x) / r).powi(2)));
                }
            }
            if loose && b.carrying.is_none() && b.vz < -470.0 {
                shatter(b, 0.45, d);
                return false;
            }
            b.vz = 0.0;
            if loose {
                let slope = d.floor[(c + 1).min(d.width - 1)] - d.floor[c.saturating_sub(1)];
                b.vx -= b.vx.clamp(-90.0 * dt, 90.0 * dt) + slope * 400.0 * dt;
            }
        }
        let rolls = b.rolls();
        let mut gained = 0.0;
        for c in d.around(b.x, r) {
            let over = b.z - (r * r - (c as f64 - b.x).powi(2)).max(0.0).sqrt() - d.floor[c];
            if rolls {
                gained += d.cut(c, (over - 1.0).max(0.25), 0.5);
            } else {
                d.pack(c, over + 1.5);
            }
        }
        b.vx *= b.mass / (b.mass + gained);
        b.mass += gained;
        true
    }

    /// Ball `i` meets the others: it lands on them, shoves them, takes them
    /// in, or both burst.
    fn meet_others(&mut self, i: usize, x0: f64, dt: f64, d: &mut Bank) {
        let id = self.all[i].id;
        let loose = self.held != Some(id);
        let dropped = if self.all[i].on.is_some() && self.all[i].on != self.held { self.held } else { None };
        self.all[i].on = None;
        let mut wedged = false;
        for j in 0..self.all.len() {
            let (b, o) = (self.all[i], self.all[j]);
            let (dx, dz) = (b.x - o.x, b.z - o.z);
            let (dist, need) = (dx.hypot(dz), gap(&b, &o));
            if i == j
                || dropped == Some(o.id)
                || b.mass <= 0.0
                || o.mass <= 0.0
                || o.carried.is_some()
                || o.carrying.is_some_and(|c| c.0)
                || o.merging.is_some()
                || dist >= need
                || dz < -dist / 2.0
            {
                continue;
            }
            if loose && self.held != Some(o.id) && b.carrying.is_none() && o.carrying.is_none() && (b.vx - o.vx).hypot(b.vz - o.vz) > 470.0 {
                self.burst(j, 0.0, d);
                self.burst(i, 0.0, d);
                return;
            }
            if !self.shove(i, j, need - dist, d) {
                separate(&mut self.all[i], (o.x, o.z), need);
                wedged |= loose && dz > 0.0;
                if loose && dz > 0.6 * dist && !self.carries(o.id) && !o.wedged {
                    let b = &mut self.all[i];
                    b.x = x0 - dx * 6.0 * dt;
                    (b.vx, b.vz) = (0.0, 0.0);
                    b.on = Some(o.id);
                }
            }
        }
        let b = &mut self.all[i];
        b.wedged = wedged && b.on.is_none() && !b.grounded;
    }

    /// Two side by side on the ground push each other, or the larger takes
    /// the smaller in. False when they aren't.
    fn shove(&mut self, i: usize, j: usize, overlap: f64, d: &mut Bank) -> bool {
        let (a, b) = (self.all[i], self.all[j]);
        let apart = (a.z - a.radius() - b.z + b.radius()).abs();
        if apart >= a.radius().min(b.radius()) * 0.9 || (!a.grounded && !b.grounded) {
            return false;
        }
        let way = if a.x < b.x { -1.0 } else { 1.0 };
        let larger = a.mass > b.mass * 3.0;
        let active = self.held == Some(a.id) || self.pushed == Some(a.id);
        let planted = self.planted(b.id);
        if planted && self.pushed == Some(a.id) {
            self.pushed = None;
        }
        if larger && a.carrying.is_none() && !planted && self.held != Some(b.id) && a.vx * way < if active { -20.0 } else { -90.0 } {
            self.all[j].merging = Some(a.id);
            self.all[j].on = None;
            d.spray(14.0, Moving { x: b.x, z: b.z + 4.0, vx: a.vx * 0.6, vz: 80.0 }, 4.0, 45.0);
            return true;
        }
        let share = if planted != self.planted(a.id) {
            f64::from(planted)
        } else if larger {
            0.0
        } else if b.mass > a.mass * 3.0 {
            1.0
        } else {
            b.mass / (a.mass + b.mass)
        };
        let v = ((a.vx - b.vx) * way).min(0.0);
        self.all[i].x += way * overlap * share;
        self.all[j].x -= way * overlap * (1.0 - share);
        self.all[i].vx -= way * v * share;
        self.all[j].vx += way * v * (1.0 - share);
        true
    }

    fn burst(&mut self, i: usize, keep: f64, d: &mut Bank) {
        shatter(&mut self.all[i], keep, d);
    }
}

/// A ball goes to pieces; `keep` of it stays as a heap.
fn shatter(b: &mut Ball, keep: f64, d: &mut Bank) {
    let r = b.radius();
    if keep > 0.0 {
        d.heap(b.mass * keep, b.x, r * 2.1, 1.2);
    }
    d.spray(b.mass * (1.0 - keep), Moving { x: b.x, z: b.z + 2.0, vx: b.vx / 2.0, vz: 110.0 }, r, 170.0);
    b.mass = 0.0;
}

/// The pointer, and what it does to the snow on the box.
pub(crate) struct Hand {
    pointer: (f64, f64),
    last: (f64, f64),
    at: (f64, f64),
    speed: f64,
    gathered: f64,
    plow: Plow,
    pub(crate) bank: Bank,
    pub(crate) balls: Balls,
}

impl Hand {
    pub(crate) fn new(bank: Bank) -> Hand {
        let away = (0.0, 1000.0);
        Hand { pointer: away, last: away, at: away, speed: 0.0, gathered: 0.0, plow: Plow::new(bank.width), bank, balls: Balls { way: 1.0, ..Balls::default() } }
    }

    /// The box is another width: the balls stay, along with it.
    pub(crate) fn refit(&mut self, mut bank: Bank) {
        std::mem::swap(&mut bank.rng, &mut self.bank.rng);
        let span = (self.bank.width as f64 - 80.0).max(1.0);
        let wider = bank.width as f64 - self.bank.width as f64;
        for b in &mut self.balls.all {
            b.x += wider * ((b.x - 40.0) / span).clamp(0.0, 1.0);
        }
        let balls = Balls { all: std::mem::take(&mut self.balls.all), last: self.balls.last, way: 1.0, ..Balls::default() };
        *self = Hand { balls, ..Hand::new(bank) };
    }

    /// The pointer is at `p`; `fresh`, it just came in.
    pub(crate) fn point(&mut self, p: (f64, f64), fresh: bool) {
        self.pointer = p;
        if fresh {
            self.plow.let_go(&mut self.bank);
            self.balls.pushed = None;
            (self.at, self.last) = (p, p);
        }
    }

    /// There is a ball or snow to pick up where the pointer is.
    pub(crate) fn can_grab(&self) -> bool {
        let p = self.pointer;
        let snow = [-20.0, 0.0, 20.0].iter().any(|dx| self.bank.depth_at(p.0 + dx) > (p.1 - 12.0).max(1.5));
        self.balls.near(p, 5.0).is_some() || self.balls.pushed.is_some() || (p.1 > -4.0 && snow)
    }

    pub(crate) fn grab(&mut self) {
        self.balls.drop(&mut self.bank);
        self.plow.let_go(&mut self.bank);
        let p = self.pointer;
        let dist = |b: &Ball| ((b.x - p.0).hypot(b.z - p.1) - b.radius()).max(0.0);
        let near = self.balls.all.iter().filter(|b| dist(b) < 5.0).min_by(|a, b| dist(a).total_cmp(&dist(b)).then(b.z.total_cmp(&a.z)));
        let id = near.map(|b| b.id).or(self.balls.pushed);
        let id = id.unwrap_or_else(|| self.balls.make(Ball { x: p.0, z: p.1, mass: 0.01, ..Ball::default() }, &mut self.bank));
        self.balls.hold(id);
    }

    pub(crate) fn let_go(&mut self) {
        self.balls.drop(&mut self.bank);
    }

    /// Moves everything on by `dt`. Whether anything did move.
    pub(crate) fn step(&mut self, dt: f64, box_h: f64, p: &mut Field) -> bool {
        if self.bank.width < 100 {
            return false;
        }
        let dt = dt.clamp(0.002, 1.0 / 30.0);
        let (ptr, hand) = (self.pointer, self.at);
        let dx = ptr.0 - hand.0;
        // A large load holds the hand back.
        let gives = if self.plow.mass > 0.0 && dx * self.plow.way > 0.0 { 1.0 - (-dt / (0.008 + self.plow.mass / 16_000.0)).exp() } else { 1.0 };
        let (mx, mz) = (dx * gives, ptr.1 - hand.1);
        let raw = (ptr.0 - self.last.0).hypot(ptr.1 - self.last.1) / dt;
        self.speed += (raw.min(1500.0) - self.speed) * 20.0 * dt;
        self.last = ptr;
        self.balls.follow(ptr, hand, mx, mz);
        if self.balls.held.is_some() || self.balls.pushed.is_some() || self.balls.lost || self.balls.slumps_at(ptr.0) {
            self.plow.let_go(&mut self.bank);
        } else if self.balls.near(ptr, 8.0).is_none() {
            let steps = (mx.hypot(mz) / 2.0).ceil();
            for i in 1..=steps as usize {
                let k = i as f64 / steps;
                self.plow.touch(hand.0 + mx * k, hand.1 + mz * k, mx / steps, mz / steps, self.speed, &mut self.bank);
            }
        }
        self.gather(mx, mz, p);
        self.at = (hand.0 + mx, ptr.1);
        if self.plow.mass > 300.0 && self.speed < 600.0 {
            self.curl();
        }
        let changed = self.balls.step(dt, ptr, box_h, &mut self.bank, p);
        self.bank.step_crumbs(dt, Moving { x: self.at.0, z: self.at.1, vx: (mx / dt).clamp(-900.0, 900.0), vz: (mz / dt).clamp(-900.0, 900.0) });
        let shaped = self.plow.shape(dt, &self.bank);
        let slid = self.bank.slump(dt);
        changed || shaped || slid || (self.plow.mass > 0.0 && dx.abs() > 0.05) || !self.bank.crumbs.is_empty()
    }

    /// Snow pushed along slowly for a while becomes a ball.
    fn gather(&mut self, mx: f64, mz: f64, p: &Field) {
        if mx.abs() < 0.05 {
            return;
        }
        let ptr = self.pointer;
        let way = mx.signum();
        let depth = |d: f64| p.depth[(ptr.0 + way * d).round().clamp(0.0, p.width as f64 - 1.0) as usize];
        let in_snow = self.bank.col(ptr.0).is_some() && ptr.1 > -10.0 && depth(12.0).max(depth(40.0)) > ptr.1 - 22.0;
        let balls = &self.balls;
        let busy = balls.pushed.is_some() || balls.held.is_some() || balls.near(ptr, 30.0).is_some();
        let blocked = balls.all.iter().any(|b| (0.0..110.0).contains(&((b.x - ptr.0) * way)) && balls.planted(b.id));
        if busy || balls.lost || balls.slumps_at(ptr.0) || blocked || !in_snow || self.speed > 600.0 || self.gathered * way < 0.0 {
            self.gathered = 0.0;
            return;
        }
        if mz.abs() <= mx.abs() * 1.5 {
            self.gathered += mx;
        }
        if self.gathered.abs() >= 44.0 {
            let mass = (self.plow.mass + 40.0).max(90.0 + (depth(40.0) * 10.0).min(110.0));
            let mut ball = Ball { x: ptr.0 + way * 10.0, mass, flat: 1.0, vx: way * self.speed, ..Ball::default() };
            ball.z = depth(10.0) + ball.radius() + 1.0;
            self.balls.pushed = Some(self.balls.make(ball, &mut self.bank));
            self.balls.way = way;
            self.plow.clear();
            self.gathered = 0.0;
        }
    }

    /// The hand's load, large enough, rolls up.
    fn curl(&mut self) {
        let (r, back, way) = (2.0 + self.plow.half, self.plow.back, self.plow.way);
        let ball = Ball { x: back + way * r, z: 7.5, vx: way * self.speed, mass: self.plow.mass + 90.0, flat: 1.0, ..Ball::default() };
        self.balls.pushed = Some(self.balls.make(ball, &mut self.bank));
        self.balls.way = way;
        for c in self.bank.around(back + way * (r - 6.0) / 2.0, (r + 6.0) / 2.0) {
            self.bank.cut(c, 0.9, 0.0);
        }
        self.plow.clear();
    }

    /// How deep everything lies on the box, by column.
    pub(crate) fn depths(&self, p: &Field) -> Vec<f64> {
        (0..self.bank.width)
            .map(|c| {
                let base = self.bank.depth[c].max(self.plow.depth[c]);
                let edge = c.min(self.bank.width - 1 - c) as f64;
                let lies = p.depth.get(c).copied().unwrap_or(0.0);
                base + (7.0 * shoulder(edge, 26.0) - base) * (lies / 30.0).min(1.0) + lies
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench_snow_drift::{Pile, Room};

    /// Snow pushed along rolls into a ball that grows; a smaller one put on
    /// it gets a face; what is dug is gone; a hard throw bursts.
    #[test]
    fn a_snowman_from_the_snow_on_the_box() {
        let mut pile = Pile::new();
        let mut hand = Hand::new(Bank::new(820.0, 4.0, 1.0));
        pile.fit_box(hand.bank.width);
        let room = Room { above: 300.0, over: None, below: 300.0 };
        pile.keep_within(room, 100.0, false);
        pile.grow(900.0, 900.0);
        let deep = hand.depths(&pile.on_box)[200];
        assert!(deep > 40.0, "it piled up: {deep}");

        // The pointer goes to a point in some seconds, sixty steps each.
        let mut at = (40.0, 100.0);
        let mut now = 0.0;
        hand.point(at, true);
        let mut go = |hand: &mut Hand, x: f64, z: f64, secs: f64| {
            let (from, n) = (at, (secs * 60.0) as i32);
            for i in 1..=n {
                let k = f64::from(i) / f64::from(n);
                let p = (lerp(from.0, x, k), lerp(from.1, z, k));
                now += 1.0 / 60.0;
                hand.point(p, false);
                pile.dig(at.0, p.0, -p.1, now, (0.0, 0.0), 800.0, hand.balls.pushed_at());
                hand.step(1.0 / 60.0, 90.0, &mut pile.on_box);
                pile.step(1.0 / 60.0, now, (0.0, 0.0), 800.0, |_, _| false);
                at = p;
            }
            hand.depths(&pile.on_box)
        };
        go(&mut hand, 40.0, 12.0, 0.3);
        let left = go(&mut hand, 420.0, 14.0, 3.0);
        assert!(left[200] < 15.0, "dug: {}", left[200]);
        assert_eq!(hand.balls.all.len(), 1);
        let base = hand.balls.all[0];
        assert!(base.radius() > 15.0, "it grew: {}", base.radius());
        for (x, z, secs) in [(420.0, 140.0, 0.5), (640.0, 140.0, 0.4), (640.0, 12.0, 0.4), (740.0, 12.0, 1.0), (740.0, 140.0, 0.4)] {
            go(&mut hand, x, z, secs);
        }
        assert_eq!(hand.balls.all.len(), 2);
        let (small, base) = (hand.balls.all[1], hand.balls.all[0]);
        assert!(small.radius() < base.radius());
        go(&mut hand, small.x, small.z, 0.3);
        assert!(hand.can_grab());
        hand.grab();
        go(&mut hand, base.x, 130.0, 1.0);
        go(&mut hand, base.x, base.z + base.radius() + small.radius(), 1.0);
        hand.let_go();
        go(&mut hand, 700.0, 140.0, 1.5);
        let head = hand.balls.all[1];
        assert_eq!(head.on, Some(base.id));
        assert!(head.head > FACE_DELAY && head.gaze.0 > 0.0, "a face, turned to the pointer");

        // Picked up again and thrown down hard: nothing but crumbs.
        go(&mut hand, head.x, head.z, 0.3);
        hand.grab();
        go(&mut hand, 600.0, 200.0, 0.6);
        go(&mut hand, 600.0, 60.0, 0.05);
        hand.let_go();
        go(&mut hand, 700.0, 160.0, 0.5);
        assert_eq!(hand.balls.all.len(), 1);
    }
}
