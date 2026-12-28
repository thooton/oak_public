//! Winter decorations for the Oak look, from December 1 to January 6.
//! Clawd takes a flight in an original pixel sleigh, under warm string
//! lights and a few stars. Everything is drawn from the clock, behind
//! the page's contents and without taking pointer input.

use chrono::Datelike;
use eframe::egui::{Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke, Ui, Vec2, pos2, vec2};
use std::time::Duration;

const CROSSING: f64 = 22.0;
const REST: f64 = 26.0;
const PX: f32 = 2.0;
const WAKE: f32 = 42.0;

/// Facing right. The rider matches the green mascot plugin's
/// `LookingAroundEyesOnly` pose, with a scarf tucked under his arms.
const SLEIGH: [&[u8; 39]; 26] = [
    b"............gggggggggggggggg...........",
    b"............gggggggggggggggg...........",
    b"............gggeeggggggggeeg...........",
    b"............gggeeggggggggeeg...........",
    b"........gggggggggggggggggggggggg.......",
    b"........gggggggggggggggggggggggg.......",
    b"........gggggggggggggggggggggggg.......",
    b"........gggggggggggggggggggggggg.......",
    b".......RRRRRRRRRRRrggggggggg...........",
    b"..RRRRRrrrrrrrrrRRrggggggggg...........",
    b"..rrrrrrrrrrrrggRRgggggggggg...........",
    b"..rrrr......gggggggggggggggg........hhh",
    b"....dsss....gg..gg....gg..gg.dssssshddd",
    b"....hhhhs...gg..gg....gg..ggdsddddhddd.",
    b"....ddddhs..gg..gg....gg..ggshhhhhdddd.",
    b"....ddsddhhsggssggssssggssghhdsssssdd..",
    b"....dddssddhhhhhhhhhhhhhhhhdssssbsdd...",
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

const IVORY: Color32 = Color32::from_rgb(236, 221, 183);
const FROST: Color32 = Color32::from_rgb(202, 223, 212);

fn color(c: u8) -> Option<Color32> {
    let (r, g, b) = match c {
        b'g' => (108, 184, 95), // the mascot plugin's body and eyes
        b'e' => (20, 20, 19),
        b'R' => (207, 108, 90), // scarf
        b'r' => (141, 62, 54),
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

/// Paints it over `area`, with Clawd about `sky` of the way down.
pub(crate) fn paint(ui: &Ui, area: Rect, sky: f32) {
    let clip = area.intersect(ui.clip_rect());
    if area.width() < 200.0 || area.height() < 100.0 || !clip.is_positive() || !season() {
        return;
    }
    let (time, focused) = ui.input(|i| (i.time, i.focused));
    let p = ui.painter().with_clip_rect(clip);
    stars(&p, area, time);
    let flying = sleigh(&p, area, sky, time);
    lights(&p, area);
    if focused {
        ui.ctx().request_repaint_after(Duration::from_millis(if flying { 33 } else { 125 }));
    }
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

/// Whether the sleigh is crossing. It takes the same route back after a rest.
fn sleigh(p: &Painter, area: Rect, sky: f32, time: f64) -> bool {
    let cycle = CROSSING + REST;
    let since = time.rem_euclid(cycle);
    if since >= CROSSING {
        return false;
    }
    let right = (time / cycle).floor().rem_euclid(2.0) == 0.0;
    let scale = p.ctx().pixels_per_point();
    let px = (PX * scale).round().max(1.0) / scale;
    let snap = |x: f32| (x * scale).round() / scale;
    let width = SLEIGH[0].len() as f32 * px;
    let height = SLEIGH.len() as f32 * px;
    let along = -width - px + (area.width() + width + WAKE + 2.0 * px) * (since / CROSSING) as f32;
    let x = snap(if right { area.left() + along } else { area.right() - along });
    let bob = |t: f64| (t * 1.65).sin() as f32 * 3.5;
    let sky_y = (area.height() * sky).clamp(24.0, (area.height() - height - 6.0).max(24.0));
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
    let top = snap(y + bob(time));
    let blink = (since + 1.2).rem_euclid(4.1) < 0.14;
    for (row, cells) in SLEIGH.iter().enumerate() {
        let y = top + row as f32 * px;
        for (col, &cell) in cells.iter().enumerate() {
            let cell = if blink && cell == b'e' && row == 2 { b'g' } else { cell };
            if let Some(color) = color(cell) {
                let dx = col as f32 * px;
                mesh.add_colored_rect(Rect::from_two_pos(at(dx, y), at(dx + px, y + px)), color);
            }
        }
    }
    p.add(mesh);
    true
}
