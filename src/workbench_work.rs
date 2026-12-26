//! What the Workbench look shows under a conversation that is working
//! (`workbench.rs`): one of four spinners (Settings), what Oak is doing in
//! plain words, and how many tokens the model wrote this turn.

use super::*;
use crate::theme::hex;
use egui::Painter;
use std::sync::atomic::{AtomicU8, Ordering};

/// The spinners: the one from the settings (`Settings::spinner`).
#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
pub(crate) enum Spinner {
    /// The arc going round, as everywhere else.
    Normal,
    /// Pi's comet.
    Pi,
    /// Oak's tree through the seasons.
    Oak,
    /// Oak's logo through them: its own dark pixels, only the tile's color
    /// changes.
    Logo,
}

static SPINNER: AtomicU8 = AtomicU8::new(0);

impl Spinner {
    pub(crate) const ALL: [(Spinner, &str, &str); 4] =
        [(Spinner::Normal, "", "Normal"), (Spinner::Pi, "pi", "Pi"), (Spinner::Oak, "oak", "Oak through the seasons"), (Spinner::Logo, "logo", "Oak's logo through the seasons")];

    /// The one the settings name (one they don't know is the normal one).
    pub(crate) fn named(name: &str) -> Spinner {
        Self::ALL.iter().find(|s| s.1 == name).map_or(Spinner::Normal, |s| s.0)
    }

    pub(crate) fn set(self) {
        SPINNER.store(self as u8, Ordering::Relaxed);
    }

    pub(crate) fn now() -> Spinner {
        Self::ALL.iter().find(|s| s.0 as u8 == SPINNER.load(Ordering::Relaxed)).map_or(Spinner::Normal, |s| s.0)
    }

    /// How wide and tall it is.
    pub(crate) fn size(self) -> f32 {
        match self {
            Spinner::Oak => 26.0,
            Spinner::Logo => 24.0,
            _ => 16.0,
        }
    }

    pub(crate) fn paint(self, p: &Painter, rect: Rect, t: &Theme) {
        match self {
            Spinner::Normal => crate::look::paint_spinner(p, rect, t.ink3),
            Spinner::Pi => comet(p, rect),
            Spinner::Logo => {
                logo_seasons(p, rect, p.ctx().input(|i| i.time));
                p.ctx().request_repaint_after(Duration::from_millis(16));
            }
            Spinner::Oak => {
                // A year in twelve seconds, a step every tenth of one.
                let step = (p.ctx().input(|i| i.time) * 10.0).floor();
                let year = (step / 30.0).rem_euclid(4.0) as f32;
                seasons(p, rect, year);
                p.ctx().request_repaint_after(Duration::from_millis(100));
            }
        }
    }
}

fn mix(a: Color32, b: Color32, f: f32) -> Color32 {
    a.lerp_to_gamma(b, f.clamp(0.0, 1.0))
}

/// Pi Roam's comet: a braille cell's six dots, a bright one going round
/// clockwise every 0.8 seconds with its light fading behind it. (The colors
/// and strengths are those of its pictures, `working-dark.png`.)
fn comet(p: &Painter, rect: Rect) {
    const DOTS: [(f32, f32); 6] = [(0.31, 0.23), (0.65, 0.23), (0.65, 0.50), (0.65, 0.77), (0.31, 0.77), (0.31, 0.50)];
    // How bright a dot is by how far behind the head it is, and its color.
    const TRAIL: [(f32, u32); 7] = [(1.0, 0xf08f88), (0.647, 0x78b5d4), (0.431, 0x78b5d4), (0.302, 0xd0bc7a), (0.224, 0xf1be58), (0.173, 0xf1bc5a), (1.0, 0xf08f88)];
    p.ctx().request_repaint();
    let head = (p.ctx().input(|i| i.time) / 0.8).fract() as f32 * 6.0;
    let side = rect.width().min(rect.height());
    let min = rect.center() - vec2(side, side) / 2.0;
    for (i, (x, y)) in DOTS.iter().enumerate() {
        let behind = (head - i as f32).rem_euclid(6.0);
        let (a, b, f) = (TRAIL[behind as usize], TRAIL[behind as usize + 1], behind.fract());
        let strength = a.0 + (b.0 - a.0) * f;
        p.circle_filled(min + vec2(x * side, y * side), side * (0.085 + 0.03 * strength), mix(hex(a.1), hex(b.1), f).gamma_multiply(strength));
    }
}

/// The tree of the seasons: `#` its leaves, `+` where a branch is behind
/// them, `|` its trunk.
const TREE: [&str; 13] = [
    ".............",
    "....#####....",
    "..##+###+##..",
    ".#+##+#+##+#.",
    ".##+##+##+##.",
    ".###+#+#+###.",
    "..###+++###..",
    "...###+###...",
    "......|......",
    "......|......",
    ".....|||.....",
    "....||.||....",
    ".............",
];

/// Oak's tree on its tile at `year`: 0 to 1 spring, then summer, autumn and
/// winter. Leaves come out from the middle, some in flower, darken, turn
/// and fall one by one, and snow lies on the bare branches.
fn seasons(p: &Painter, rect: Rect, year: f32) {
    let ppp = p.ctx().pixels_per_point();
    let px = (rect.width() * ppp / 13.0).floor().max(1.0);
    let snap = |v: f32| (v * ppp).round();
    let (x0, y0) = (snap(rect.center().x - px * 6.5 / ppp), snap(rect.center().y - px * 6.5 / ppp));
    let mut mesh = egui::Mesh::default();
    let mut put = |x: f32, y: f32, c: Color32| {
        if (0.0..13.0).contains(&x) && (0.0..13.0).contains(&y) {
            let min = egui::pos2((x0 + x.floor() * px) / ppp, (y0 + y.floor() * px) / ppp);
            mesh.add_colored_rect(Rect::from_min_size(min, vec2(px / ppp, px / ppp)), c);
        }
    };
    // Each season's tile, going over into the next in its last quarter.
    let tiles = [0xcfe3b4, 0xb9d49e, 0xe6bd80, 0xb9cbd8].map(hex);
    let s = (year as usize).min(3);
    let tile = mix(tiles[s], tiles[(s + 1) % 4], (year.fract() - 0.75) * 4.0);
    for y in 0..13 {
        for x in 0..13 {
            put(x as f32, y as f32, tile);
        }
    }
    let of = |x: usize, y: usize, k: u32| (crate::hash_of(&(x, y, k)) % 1009) as f32 / 1009.0;
    let bark = hex(0x3a3028);
    let snow = hex(0xf6fafc);
    // Snow comes in winter's first half and melts at its end.
    let lying = if year >= 3.0 { ((year - 3.15) * 2.4).min((4.0 - year) * 8.0).clamp(0.0, 1.0) } else { 0.0 };
    let mut falling = vec![];
    for (y, row) in TREE.iter().enumerate() {
        for (x, c) in row.bytes().enumerate() {
            if c == b'.' {
                continue;
            }
            if c != b'#' {
                put(x as f32, y as f32, bark);
            }
            if c == b'|' {
                continue;
            }
            // Out from the middle in spring, down in any order in autumn.
            let far = ((x as f32 - 6.0).powi(2) + (y as f32 - 4.5).powi(2)).sqrt() / 6.5;
            let (out, drop) = (0.05 + 0.5 * far + 0.12 * of(x, y, 0), 2.3 + 0.62 * of(x, y, 1));
            if year < out {
                continue;
            }
            if year >= drop {
                falling.push((x, y, year - drop, of(x, y, 2)));
                continue;
            }
            let young = [0x86b765, 0x74a856][(of(x, y, 3) > 0.5) as usize];
            let summer = [0x35562f, 0x2c4a28, 0x416739][(of(x, y, 3) * 2.99) as usize];
            let autumn = [0xb5482a, 0xcf6f28, 0x9a3a26, 0xdd9130][(of(x, y, 4) * 3.99) as usize];
            let leaf = mix(hex(young), hex(summer), (year - 0.75) * 2.5);
            let mut leaf = mix(leaf, hex(autumn), (year - 1.75 - 0.3 * of(x, y, 5)) * 5.0);
            if of(x, y, 6) > 0.72 && year < 0.95 {
                leaf = hex(0xf3bccb);
            }
            put(x as f32, y as f32, leaf);
        }
    }
    // Leaves on their way down, and those that lie there a while.
    for (x, y, since, r) in falling {
        let down = y as f32 + since * 22.0;
        let sway = ((since * 14.0 + r * 6.0).sin() * 1.4).round();
        let gone = since > 0.75 || year > 3.2;
        if !gone && (down < 12.0 || r > 0.55) {
            put(x as f32 + sway, down.min(12.0), hex([0xb5482a, 0xcf6f28, 0xdd9130][(r * 2.99) as usize]));
        }
    }
    if lying > 0.0 {
        for x in 0..13usize {
            if of(x, 12, 7) < lying {
                put(x as f32, 12.0, snow);
            }
            // On what each branch has nothing over.
            let top = (0..8).find(|&y| TREE[y].as_bytes()[x] == b'+');
            if let Some(y) = top.filter(|_| of(x, 0, 8) < lying) {
                put(x as f32, y as f32 - 1.0, snow);
            }
        }
        for i in 0..7usize {
            let y = (of(i, 1, 9) * 12.0 + (year - 3.0) * (14.0 + 8.0 * of(i, 2, 9))) % 12.0;
            put((of(i, 3, 9) * 13.0 + (y * 0.8).sin()).clamp(0.0, 12.9), y, mix(tile, snow, 0.9));
        }
    }
    p.add(mesh);
}

/// What of the logo's tree stands in winter, in its own pixels
/// (`workbench_icons::OAK`).
const BARE: [&str; 9] = [".........", "..1...1..", ".1..1..1.", "..1.1.1..", "...111...", "....1....", "....1....", "...111...", "..11.11.."];

/// One visible change of the logo every 60 ms. The old spinner's quick
/// bursts changed several pixels every 100 ms, but between bursts (most
/// notably before spring) it could sit still for seconds.
const LOGO_BEAT: f64 = 0.060;
type LogoFrame = [[u8; 9]; 9];

static LOGO_FRAMES: std::sync::LazyLock<Vec<LogoFrame>> = std::sync::LazyLock::new(logo_frames);

fn logo_frames() -> Vec<LogoFrame> {
    let mut bare = [[b'0'; 9]; 9];
    let mut leaves = vec![];
    for (y, row) in crate::workbench_icons::OAK.iter().enumerate() {
        for (x, c) in row.bytes().enumerate().filter(|c| c.1 == b'1') {
            if BARE[y].as_bytes()[x] == b'1' {
                bare[y][x] = c;
            } else {
                leaves.push((x, y));
            }
        }
    }
    let of = |x: usize, y: usize, k: u32| (crate::hash_of(&(x, y, k)) % 1009) as f32 / 1009.0;
    // Grow from the trunk, one pixel at a time.
    leaves.sort_by(|&(ax, ay), &(bx, by)| {
        let far = |x: usize, y: usize| (x as f32 - 4.0).hypot(y as f32 - 4.0) + 0.75 * of(x, y, 0);
        far(ax, ay).total_cmp(&far(bx, by))
    });
    let mut frames = vec![bare];
    let mut bits = bare;
    for &(x, y) in &leaves {
        bits[y][x] = b'1';
        frames.push(bits);
    }
    // One leaf lets go on each beat and speeds up as it drops. Do not
    // hold a frame where a moving leaf is hidden by one already lit.
    leaves.sort_by_key(|leaf| crate::hash_of(&(leaf, 1)));
    const FALL: [usize; 4] = [1, 2, 4, 7];
    for tick in 0..leaves.len() + FALL.len() - 1 {
        let mut bits = bare;
        for (i, &(x, y)) in leaves.iter().enumerate() {
            if let Some(age) = tick.checked_sub(i) {
                let Some(&down) = FALL.get(age) else { continue };
                let aside = ((age as f32 * 0.8 + 6.0 * of(x, y, 2)).sin() * 1.2).round() as isize;
                let x = x.saturating_add_signed(aside).min(8);
                if y + down < 9 {
                    bits[y + down][x] = b'1';
                }
            } else {
                bits[y][x] = b'1';
            }
        }
        if frames.last() != Some(&bits) {
            frames.push(bits);
        }
    }
    // The opening frame is already bare: use it at the seam instead of
    // showing a second bare frame (or waiting out an empty fall tail).
    if frames.last() == Some(&bare) {
        frames.pop();
    }
    frames
}

fn logo_at(time: f64) -> (usize, f32) {
    let n = LOGO_FRAMES.len() as f64;
    let frame = (time / LOGO_BEAT).rem_euclid(n);
    (frame as usize, (frame / n) as f32)
}

fn logo_tile(turn: f32) -> Color32 {
    let tiles = [0xc9dea6, crate::workbench::ACCENT, 0xe0a862, 0xa9bfd0].map(hex);
    let season = turn * 4.0;
    let s = season as usize % 4;
    mix(tiles[s], tiles[(s + 1) % 4], season.fract())
}

/// The dark logo pixels over a continuous loop of seasonal tile colors.
fn logo_seasons(p: &Painter, rect: Rect, time: f64) {
    let (frame, turn) = logo_at(time);
    p.rect_filled(rect, 0.0, logo_tile(turn));
    let rows = LOGO_FRAMES[frame].each_ref().map(|r| std::str::from_utf8(r).unwrap_or_default());
    crate::workbench::paint_bits(p, rect.shrink(1.0), &rows, hex(crate::workbench::ACCENT_INK));
}

/// A status ("Running EXECUTE", "Writing EDIT", `agent::Live::status`) in
/// plain words. What has none stays as it is.
pub(crate) fn words(status: &str) -> String {
    let (running, names) = match (status.strip_prefix("Running "), status.strip_prefix("Writing ")) {
        (Some(n), _) if !n.ends_with(" in REPL") => (true, n),
        (_, Some(n)) => (false, n),
        _ => return status.to_string(),
    };
    let names: Vec<&str> = names.split(", ").collect();
    let n = names.len();
    // What it is and, where several of it read well, how many.
    let say = |name: &str| -> Option<String> {
        let many = |one: &str, more: &str| if n == 1 { one.to_string() } else { format!("{n} {more}") };
        let word = name.split(' ').next().unwrap_or(name);
        Some(match (word, running) {
            ("READ" | "Read", true) => format!("Reading {}", many("a file", "files")),
            ("EDIT" | "Edit" | "MultiEdit" | "apply_patch", true) => format!("Editing {}", many("a file", "files")),
            ("EDIT" | "Edit" | "MultiEdit" | "apply_patch", false) => "Writing an edit".into(),
            ("WRITE" | "Write", true) => format!("Saving {}", many("a file", "files")),
            ("WRITE" | "Write", false) => "Writing a file".into(),
            ("EXECUTE" | "BASH" | "Bash" | "bash", true) => format!("Running {}", many("a command", "commands")),
            ("EXECUTE" | "BASH" | "Bash" | "bash", false) => "Writing a command".into(),
            ("SEARCH" | "WebSearch", true) => "Searching the web".into(),
            ("FETCH" | "WebFetch", true) => format!("Reading {}", many("a web page", "web pages")),
            ("WEB", true) if name.ends_with("search") => "Searching the web".into(),
            ("WEB", true) => format!("Reading {}", many("a web page", "web pages")),
            ("Grep" | "Glob", true) => "Searching the files".into(),
            ("BROWSER", true) => "Using the browser".into(),
            ("WINDOW", true) => "Using a window".into(),
            ("AGENT", true) if name.ends_with("wait") => "Waiting for an agent".into(),
            ("AGENT", true) if name.ends_with("new") => "Starting an agent".into(),
            ("AGENT", false) if name.ends_with("new") => "Briefing an agent".into(),
            ("TASK", true) if name.ends_with("wait") => "Waiting for a task".into(),
            ("REPL", true) => "Running code".into(),
            ("REPL", false) => "Writing code".into(),
            ("ASK", _) => "Writing questions for you".into(),
            _ => return None,
        })
    };
    let kind = |name: &str| name.split(' ').next().unwrap_or(name).to_string();
    let same = names.iter().all(|x| kind(x) == kind(names[0]));
    match same.then(|| say(names[0])).flatten() {
        Some(s) => s,
        None if !same && running => format!("Running {n} tools"),
        None if running => format!("Using {}", names[0]),
        None => format!("Preparing {}", names[0]),
    }
}

/// "1,234" up to ten thousand, then "12.3k".
pub(crate) fn count(n: u64) -> String {
    if n < 10_000 { crate::agent::with_commas(n) } else { crate::rolling::fmt_tokens(n) }
}

/// "· 1,234 tokens" after a line that ends at `at`. Where the count is.
pub(crate) fn tokens_after(ui: &Ui, t: &Theme, at: egui::Pos2, tokens: u64) -> Rect {
    let font = FontId::proportional(13.0);
    let dot = ui.painter().text(at + vec2(8.0, 0.0), Align2::LEFT_CENTER, "·", font.clone(), t.ink4);
    ui.painter().text(egui::pos2(dot.right() + 8.0, at.y), Align2::LEFT_CENTER, format!("{} token{}", count(tokens), crate::plural(tokens)), font, t.ink4)
}

/// The line itself: the spinner, `status` in words, and `tokens` when the
/// model wrote any. Its rectangle.
pub(crate) fn line(ui: &mut Ui, t: &Theme, status: &str, tokens: u64) -> Rect {
    let spinner = Spinner::now();
    let side = spinner.size();
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), side.max(20.0)), Sense::hover());
    let y = crate::transcript::mid_y(ui, r);
    spinner.paint(ui.painter(), Rect::from_center_size(egui::pos2(r.left() + side / 2.0, y), vec2(side, side)), t);
    let x = r.left() + side + 9.0;
    let g = ui.painter().text(egui::pos2(x, y), Align2::LEFT_CENTER, crate::widgets::clip_width(ui, &words(status), &FontId::proportional(14.0), r.right() - x - 110.0), FontId::proportional(14.0), t.ink3);
    if tokens > 0 {
        let n = tokens_after(ui, t, egui::pos2(g.right(), y), tokens);
        ui.interact(n.expand(3.0), Id::unique("bench-turn-tokens"), Sense::hover())
            .on_hover_text("What the model wrote this turn, thinking and tool calls too.\nAn estimate while a reply comes in, then the provider's own count.");
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_spinner_has_an_even_cadence_and_a_live_seam() {
        let frames = &*LOGO_FRAMES;
        let cycle = frames.len() as f64 * LOGO_BEAT;
        assert!(cycle <= 3.0, "{cycle:.2}s per loop");
        let changes = |a: &LogoFrame, b: &LogoFrame| a.iter().flatten().zip(b.iter().flatten()).filter(|(a, b)| a != b).count();
        for i in 0..frames.len() {
            assert_eq!(logo_at((i as f64 + 0.5) * LOGO_BEAT).0, i);
            assert_eq!(logo_at(cycle + (i as f64 + 0.5) * LOGO_BEAT).0, i);
            let n = changes(&frames[i], &frames[(i + 1) % frames.len()]);
            assert!((1..=8).contains(&n), "frame {i} changes {n} pixels");
        }
        assert!((1..=4).contains(&changes(frames.last().unwrap(), &frames[0])));
        assert_eq!(changes(&frames[0], &frames[1]), 1);
        let spring = logo_tile(0.0);
        assert_eq!(logo_tile(1.0), spring);
        for (winter, spring) in logo_tile(0.999).to_array().into_iter().zip(spring.to_array()) {
            assert!(winter.abs_diff(spring) <= 1);
        }
    }

    #[test]
    fn statuses_read_as_plain_words() {
        for (status, want) in [
            ("Running EXECUTE", "Running a command"),
            ("Running EXECUTE, EXECUTE", "Running 2 commands"),
            ("Writing EXECUTE", "Writing a command"),
            ("Running READ, READ, READ", "Reading 3 files"),
            ("Running READ, EXECUTE", "Running 2 tools"),
            ("Writing READ", "Preparing READ"),
            ("Running WEB search", "Searching the web"),
            ("Running TIME timer", "Using TIME timer"),
            ("Running EXECUTE in REPL", "Running EXECUTE in REPL"),
            ("Writing", "Writing"),
            ("Thinking", "Thinking"),
            ("Waiting for the model", "Waiting for the model"),
        ] {
            assert_eq!(words(status), want, "{status}");
        }
        assert_eq!([1234, 12_345, 1_000_000, 1_250_000].map(count), ["1,234", "12.3k", "1M", "1.2M"]);
    }
}
