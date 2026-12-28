//! The holidays on the Oak look's pages (`Settings::festive`), from the
//! first of December to the sixth of January: a string of lights along the
//! page's top, stars that twinkle, and Pip, an acorn in a leaf scarf, who
//! crosses the sky in a hollow log on runners that two moths pull, now one
//! way, now the other.
//!
//! The drawings are Oak's own. All of it follows from the time alone, so
//! there is nothing to keep, and it takes no pointer input. It is painted
//! before a page's things, which stay in front of it.

use chrono::Datelike;
use eframe::egui::{Color32, Mesh, Pos2, Rect, Shape, Stroke, Ui, pos2, vec2};
use std::time::Duration;

/// How long Pip takes to cross, and how long the sky is empty after it.
const CROSSING: f64 = 24.0;
const REST: f64 = 14.0;
/// A pixel of the drawings, in points.
const PX: f32 = 3.0;
/// From the log's front to the first moth, and from moth to moth.
const LEAD: f32 = 7.0;
const APART: f32 = 13.0;

/// Pip in the log, on the way to the right. The scarf's end flies behind.
const PIP: [&str; 15] = [
    ".........k..........",
    ".......cccccc.......",
    "......cCccCccC......",
    "......ccCccCcc......",
    "......nnnnnnnn......",
    "......nnnnennen.....",
    "......nnnnnnnn......",
    "...ggggGggGggg......",
    "..gG...nnnnnn.......",
    "bb.....nnnnnn.....bb",
    "bBbbbbbbbbbbbbbbbbrr",
    "bbbBBBbbbbBBBBbbbrRr",
    ".bbbbbbBBBbbbbbbbbrr",
    "...k.........k......",
    "kkkkkkkkkkkkkkkkkkkk",
];

/// A moth with leaves for wings: these up, and down.
const MOTH: [[&str; 7]; 2] = [
    [".gg.gg...", ".gGgGg...", "..gGg..k.", ".mmmmmm..", ".........", ".........", "........."],
    [".........", ".........", ".......k.", ".mmmmmm..", "..gGg....", ".gGgGg...", ".gg.gg..."],
];
/// The row of a moth's body, and of the log its line is tied to.
const MOTH_BODY: f32 = 3.0;
const TIED: f32 = 11.0;

const BULBS: [Color32; 4] = [Color32::from_rgb(222, 92, 78), Color32::from_rgb(240, 190, 92), Color32::from_rgb(120, 190, 104), Color32::from_rgb(112, 166, 214)];

fn color(c: u8) -> Option<Color32> {
    let (r, g, b) = match c {
        b'k' => (118, 92, 66),
        b'c' => (134, 92, 56),
        b'C' => (104, 70, 42),
        b'n' => (214, 164, 98),
        b'e' => (44, 32, 24),
        b'g' => (108, 170, 88),
        b'G' => (74, 128, 62),
        b'b' => (112, 78, 52),
        b'B' => (86, 58, 38),
        b'r' => (204, 170, 122),
        b'R' => (150, 112, 74),
        b'm' => (226, 214, 188),
        _ => return None,
    };
    Some(Color32::from_rgb(r, g, b))
}

/// Whether it is the season.
fn season() -> bool {
    let now = chrono::Local::now();
    now.month() == 12 || now.month() == 1 && now.day() <= 6
}

/// A number from 0 to 1 that belongs to `i`.
fn of(i: usize, k: u32) -> f32 {
    (crate::hash_of(&(i, k)) % 1009) as f32 / 1009.0
}

/// Paints it over `area`, with Pip about `sky` of the way down.
pub(crate) fn paint(ui: &Ui, area: Rect, sky: f32) {
    if !season() || area.width() < 200.0 || area.height() < 100.0 {
        return;
    }
    let (time, focused) = ui.input(|i| (i.time, i.focused));
    let p = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
    let mut mesh = Mesh::default();
    stars(&mut mesh, area, time);
    p.add(mesh);
    let flying = pip(&p, area, sky, time);
    lights(&p, area, time);
    // (A window nobody looks at stands still.)
    if focused {
        ui.ctx().request_repaint_after(Duration::from_millis(if flying { 33 } else { 120 }));
    }
}

fn stars(mesh: &mut Mesh, area: Rect, time: f64) {
    let count = (area.width() * area.height() / 26_000.0).clamp(6.0, 60.0) as usize;
    for i in 0..count {
        let at = area.min + vec2(of(i, 0) * area.width(), 24.0 + of(i, 1) * (area.height() * 0.6 - 24.0).max(1.0));
        let beat = (time * (0.5 + f64::from(of(i, 2))) + f64::from(of(i, 3)) * 7.0).sin() as f32;
        let c = Color32::from_rgb(244, 232, 200).gamma_multiply(0.10 + 0.26 * (0.5 + 0.5 * beat));
        mesh.add_colored_rect(Rect::from_center_size(at, vec2(2.0, 2.0)), c);
        // Now and then one sparkles.
        if beat > 0.8 && of(i, 4) > 0.55 {
            let c = c.gamma_multiply(0.5);
            mesh.add_colored_rect(Rect::from_center_size(at, vec2(8.0, 1.0)), c);
            mesh.add_colored_rect(Rect::from_center_size(at, vec2(1.0, 8.0)), c);
        }
    }
}

/// The lights: a wire in even bows, a bulb every so often along it.
fn lights(p: &eframe::egui::Painter, area: Rect, time: f64) {
    let bows = (area.width() / 170.0).round().max(1.0);
    let bow = area.width() / bows;
    let wire = |x: f32| {
        let k = (x / bow).fract();
        pos2(area.left() + x, area.top() + 2.0 + 44.0 * k * (1.0 - k))
    };
    let steps = (area.width() / 8.0).ceil() as usize;
    let line: Vec<Pos2> = (0..=steps).map(|i| wire(area.width() * i as f32 / steps as f32)).collect();
    p.add(Shape::line(line, Stroke::new(1.0, Color32::from_rgb(70, 92, 62))));
    let count = bows as usize * 5;
    for i in 0..count {
        let at = wire((i as f32 + 0.5) * bow / 5.0) + vec2(0.0, 4.0);
        let glow = 0.5 + 0.5 * (time * 1.3 + (i % 4) as f64 * std::f64::consts::FRAC_PI_2).sin() as f32;
        let c = BULBS[i % BULBS.len()];
        p.circle_filled(at, 7.0, c.gamma_multiply(0.14 * glow));
        p.rect_filled(Rect::from_center_size(at - vec2(0.0, 3.0), vec2(2.0, 2.0)), 0.0, Color32::from_rgb(70, 92, 62));
        p.circle_filled(at, 2.5, c.gamma_multiply(0.45 + 0.55 * glow));
    }
}

/// Pip and the moths; whether they are in the sky.
fn pip(p: &eframe::egui::Painter, area: Rect, sky: f32, time: f64) -> bool {
    let round = CROSSING + REST;
    let since = time.rem_euclid(round);
    if since > CROSSING {
        return false;
    }
    let trip = (time / round).floor() as i64;
    let right = trip.rem_euclid(2) == 0;
    let log = PIP[0].len() as f32;
    let long = (log + LEAD + APART + MOTH[0][0].len() as f32) * PX;
    // How far the log's back end has come, from out of sight to out of sight.
    let gone = -long + (area.width() + long) * (since / CROSSING) as f32;
    let bob = |behind: f64| ((time - behind) * 1.7).sin() as f32 * 5.0;
    let height = area.top() + (area.height() * sky).max(44.0) + (trip.rem_euclid(3) as f32 - 1.0) * 10.0;
    // `x` pixels ahead of the back end and `y` down, whichever way it goes.
    let at = |x: f32, y: f32, bob: f32| {
        let along = gone + x * PX;
        pos2(if right { area.left() + along } else { area.right() - along }, height + y * PX + bob)
    };
    let mut mesh = Mesh::default();
    let mut put = |rows: &[&str], x0: f32, y0: f32, bob: f32| {
        for (y, row) in rows.iter().enumerate() {
            for (x, c) in row.bytes().enumerate() {
                if let Some(c) = color(c) {
                    let (a, b) = (at(x0 + x as f32, y0 + y as f32, bob), at(x0 + x as f32 + 1.0, y0 + y as f32 + 1.0, bob));
                    mesh.add_colored_rect(Rect::from_two_pos(a, b), c.gamma_multiply(0.8));
                }
            }
        }
    };
    put(&PIP, 0.0, 0.0, bob(0.3));
    let up = TIED - MOTH_BODY - 3.0;
    let beat = |i: usize| ((time * 7.0) as usize + i) % 2;
    let moths = [log + LEAD, log + LEAD + APART];
    for (i, x) in moths.into_iter().enumerate() {
        put(&MOTH[beat(i)], x, up, bob(0.15 - 0.15 * i as f64));
    }
    // Glitter in its wake.
    for i in 0..14 {
        let age = (time * 0.7 + f64::from(of(i, 5))).fract() as f32;
        let q = at(-2.0 - age * 26.0, 8.0 + of(i, 6) * 6.0 + age * 5.0, bob(0.4));
        let c = Color32::from_rgb(244, 214, 140).gamma_multiply(0.6 * (1.0 - age));
        mesh.add_colored_rect(Rect::from_center_size(q, vec2(2.0, 2.0)), c);
    }
    let line = Stroke::new(1.0, Color32::from_rgb(204, 170, 122).gamma_multiply(0.7));
    let body = |i: usize, x: f32| at(moths[i] + x, up + MOTH_BODY + 0.5, bob(0.15 - 0.15 * i as f64));
    p.line_segment([at(log, TIED, bob(0.3)), body(0, 1.0)], line);
    p.line_segment([body(0, 7.0), body(1, 1.0)], line);
    p.add(mesh);
    true
}
