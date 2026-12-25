//! The Workbench look (`ID`, shown as "Oak"): Oak on Windows, laid out as
//! Pi Roam is, in its greys, with a green accent. Like Antigravity
//! (`gravity.rs`) it changes shapes and layout as well as colors:
//!
//! - the title bar (`App::bench_title`) has the logo and the sidebar's
//!   button; under it the sidebar (`workbench_side.rs`) and the page;
//! - Home, Conversations and Plugins are places in the sidebar
//!   (`Place`, `workbench_home.rs`, `workbench_pages.rs`), never tabs: the
//!   tabs are the conversations, and none is lit while a place is shown;
//! - the message box has its controls inside and the model, effort, context
//!   and cost under it (`workbench_composer.rs`), and session info is
//!   pulled out at the right;
//! - a finished turn's steps are one closed line (`transcript::steps_end`).
//!
//! It is offered on Windows only, where it is the default
//! (`store::Settings::take_look`); Oak Classic is the look Oak had.

use super::*;
use crate::theme::hex;
use egui::Painter;
use oak_sdk::theme::Palette;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The theme's id in the settings, and its name.
pub(crate) const ID: &str = "workbench";
pub(crate) const NAME: &str = "Oak";
/// The font it starts with (`markdown::NIPHRA`).
pub(crate) const FONT: &str = "niphra";

const BG: u32 = 0x1b1b1b;
const ACCENT: u32 = 0xb9d49e;
/// Dark ink on the accent: the logo's oak.
const ACCENT_INK: u32 = 0x20281a;

/// Its corners.
pub(crate) const R: f32 = 6.0;
/// The title bar's height.
pub(crate) const TITLE_H: f32 = 44.0;

pub(crate) fn theme() -> Theme {
    Theme::from_palette(Palette {
        bg: BG,
        panel: 0x2e2e2e,
        panel2: 0x3d3d3d,
        ink: 0xf6f6f6,
        ink2: 0xc6c6c6,
        ink3: 0xa0a0a0,
        ink4: 0x757575,
        accent: ACCENT,
        error: 0xe89089,
        line_alpha: 0x32,
    })
}

/// `t` is this look (a scope's look may have changed its other colors).
pub(crate) fn is(t: &Theme) -> bool {
    t.bg == hex(BG) && t.accent == hex(ACCENT)
}

static ON: AtomicBool = AtomicBool::new(false);

/// The window is drawn in this look, for what has no theme at hand (set
/// each frame by `App::ui`).
pub(crate) fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

pub(crate) fn set_on(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// The title bar and the tab strip, darker than the page.
pub(crate) fn band() -> Color32 {
    hex(0x161616)
}

/// The row of the place or conversation shown, and one under the pointer.
pub(crate) fn selected() -> Color32 {
    hex(0x3a3a3a)
}
pub(crate) fn hover() -> Color32 {
    hex(0x2c2c2c)
}

/// egui's widgets in this look.
pub(crate) fn visuals(v: &mut egui::Visuals, t: &Theme) {
    let r = egui::CornerRadius::same(R as u8);
    v.window_corner_radius = r;
    v.menu_corner_radius = r;
    v.window_fill = hex(0x242424);
    v.extreme_bg_color = hex(0x222222);
    v.window_shadow = egui::Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(130) };
    v.popup_shadow = egui::Shadow { offset: [0, 6], blur: 16, spread: 0, color: Color32::from_black_alpha(110) };
    v.selection.bg_fill = t.accent.gamma_multiply(0.28);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = r;
    }
}

// ---------------------------------------------------------------- pictures

/// A picture of 9 by 9 pixels, a row a string.
type Bits = [&'static str; 9];

/// The oak of the logo.
const OAK: Bits = ["...111...", "..11111..", ".1111111.", "111111111", ".1111111.", "..1.1.1..", "....1....", "...111...", "..11.11.."];

/// The pictures a conversation can have: name, color, pixels.
pub(crate) const SPRITES: [(&str, u32, Bits); 10] = [
    ("Fern", 0xa9c691, [".....11..", "....111..", "....11...", ".11.1.11.", ".1111111.", "..11111..", "....1....", "...111...", "..11.11.."]),
    ("Beetle", 0xa4bdda, ["..1...1..", "...111...", "..11111..", ".111.111.", "111111111", ".111.111.", "..11111..", "..1...1..", "........."]),
    ("Watch", 0xd5b37f, ["....1....", ".........", "..11111..", ".11...11.", "11..1..11", ".11...11.", "..11111..", ".........", "....1...."]),
    ("Render", 0xbaaad4, ["....1....", "...111...", "..1.1.1..", ".1..1..1.", "11..1..11", "111.1.111", "..11111..", "....1....", "........."]),
    ("Text", 0xb8b6a7, [".1111111.", ".11.1.11.", "....1....", "....1....", "....1....", "....1....", "...111...", ".........", "..11111.."]),
    ("Plug", 0xd5a18f, ["...1.1...", "...1.1...", "..11111..", "..11111..", "..11111..", "...111...", "....1....", "....111..", "......1.."]),
    ("Bolt", 0xe0bd77, [".....11..", "....11...", "...11....", "..11111..", ".111111..", "...11....", "..11.....", "..1......", "........."]),
    ("Archive", 0xaebfa7, [".........", ".1111111.", ".1111111.", "..1...1..", "..11111..", "..1...1..", "..11111..", ".........", "........."]),
    ("Hill", 0xaaaacb, [".........", ".....1...", "....111..", "...11.11.", ".111..111", "11...1111", "111111111", ".........", "........."]),
    ("Chat", 0x9bbcb3, [".........", ".1111111.", "11.....11", "1.1.1.1.1", "11.....11", ".1111111.", "..11.....", "..1......", "........."]),
];

/// Paints `bits` in `rect` (square), each pixel whole on the screen's grid.
fn paint_bits(p: &Painter, rect: Rect, bits: &Bits, color: Color32) {
    let ppp = p.ctx().pixels_per_point();
    let px = (rect.width() * ppp / 9.0).floor().max(1.0);
    let at = |v: f32| (v * ppp).round();
    let (x0, y0) = (at(rect.center().x - px * 4.5 / ppp), at(rect.center().y - px * 4.5 / ppp));
    let mut mesh = egui::Mesh::default();
    for (y, row) in bits.iter().enumerate() {
        for (x, c) in row.bytes().enumerate() {
            if c == b'1' {
                let min = egui::pos2((x0 + x as f32 * px) / ppp, (y0 + y as f32 * px) / ppp);
                mesh.add_colored_rect(Rect::from_min_size(min, vec2(px / ppp, px / ppp)), color);
            }
        }
    }
    p.add(mesh);
}

/// Oak's logo in `rect`: the dark oak on its green tile.
pub(crate) fn paint_logo(p: &Painter, rect: Rect) {
    p.rect_filled(rect, 0.0, hex(ACCENT));
    paint_bits(p, rect.shrink(1.0), &OAK, hex(ACCENT_INK));
}

/// The picture of conversation `id` in `rect`: the one picked for it, else
/// one of its own by its id.
pub(crate) fn paint_sprite(p: &Painter, rect: Rect, id: &str, picked: Option<&String>) {
    let of_id = || id.bytes().fold(7usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize)) % SPRITES.len();
    let i = picked.and_then(|n| SPRITES.iter().position(|s| s.0 == n)).unwrap_or_else(of_id);
    paint_bits(p, rect, &SPRITES[i].2, hex(SPRITES[i].1));
}

// ------------------------------------------------------------------ parts

pub(crate) const HOME_ICON: &str = "\u{f015}";
pub(crate) const CHATS_ICON: &str = "\u{f086}";
pub(crate) const PLUGINS_ICON: &str = "\u{f12e}";
pub(crate) const ARCHIVE_ICON: &str = "\u{f187}";

/// A joined box in `rect`: the page's color, one line round it.
pub(crate) fn frame(p: &Painter, t: &Theme, rect: Rect) {
    p.rect(rect, R, t.bg, Stroke::new(1.0, t.line), egui::StrokeKind::Inside);
}

/// A row of a joined box, `h` tall: a line above it unless it is the
/// `first`, lit under the pointer (its corners round where the box's are).
pub(crate) fn joined_row(ui: &mut Ui, t: &Theme, id: Id, rect: Rect, first: bool, last: bool) -> egui::Response {
    let resp = ui.interact(rect, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    if resp.hovered() {
        let (a, b) = (if first { R as u8 } else { 0 }, if last { R as u8 } else { 0 });
        p.rect_filled(rect.shrink(1.0), egui::CornerRadius { nw: a, ne: a, sw: b, se: b }, hover());
    }
    if !first {
        p.hline(rect.x_range(), rect.top(), Stroke::new(1.0, t.line));
    }
    resp
}

/// Text painted at the left of `at`, cut to `w`; gives its rectangle.
pub(crate) fn text(ui: &Ui, at: egui::Pos2, s: &str, size: f32, w: f32, color: Color32) -> Rect {
    let font = FontId::proportional(size);
    ui.painter().text(at, Align2::LEFT_CENTER, clip_width(ui, s, &font, w.max(0.0)), font, color)
}

/// The same in bold.
pub(crate) fn bold(ui: &Ui, at: egui::Pos2, s: &str, size: f32, w: f32, color: Color32) -> Rect {
    let font = FontId::new(size, egui::FontFamily::Name(markdown::BOLD_FAMILY.into()));
    ui.painter().text(at, Align2::LEFT_CENTER, clip_width(ui, s, &font, w.max(0.0)), font, color)
}

/// Text painted with its right end at `at`; gives its rectangle.
pub(crate) fn text_right(ui: &Ui, at: egui::Pos2, s: &str, size: f32, color: Color32) -> Rect {
    ui.painter().text(at, Align2::RIGHT_CENTER, s, FontId::proportional(size), color)
}

/// A word that is a button at the right end of a heading.
pub(crate) fn link(ui: &mut Ui, t: &Theme, right: egui::Pos2, label: &str) -> bool {
    let w = crate::widgets::text_width(ui, label, &FontId::proportional(13.0));
    let rect = Rect::from_min_max(egui::pos2(right.x - w - 4.0, right.y - 11.0), egui::pos2(right.x + 4.0, right.y + 11.0));
    let resp = ui.interact(rect, ui.scope_id().with(("bench-link", label)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    text_right(ui, right, label, 13.0, if resp.hovered() { t.ink } else { t.ink3 });
    resp.clicked()
}

/// A square button with an icon of the icon font; lit when `on`.
pub(crate) fn icon_btn(ui: &mut Ui, t: &Theme, rect: Rect, id: &str, icon: &str, on: bool, tip: &str) -> bool {
    let resp = ui.interact(rect, Id::unique(("bench-icon", id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    if on || resp.hovered() {
        p.rect_filled(rect, R, if on { selected() } else { hover() });
    }
    p.text(rect.center(), Align2::CENTER_CENTER, icon, markdown::icon_font(14.0), if on || resp.hovered() { t.ink } else { t.ink2 });
    resp.on_hover_text(tip).clicked()
}

/// A panel with a bar down one side: the sidebar's and session info's sign.
pub(crate) fn panel_btn(ui: &mut Ui, t: &Theme, rect: Rect, id: &str, right: bool, on: bool, tip: &str) -> bool {
    let resp = ui.interact(rect, Id::unique(("bench-panel", id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, R, hover());
    }
    let c = if on || resp.hovered() { t.ink } else { t.ink2 };
    let r = Rect::from_center_size(rect.center(), vec2(15.0, 12.0));
    p.rect_stroke(r, 1.0, Stroke::new(1.3, c), egui::StrokeKind::Inside);
    let bar = if right { Rect::from_min_max(egui::pos2(r.right() - 5.0, r.top()), r.max) } else { Rect::from_min_max(r.min, egui::pos2(r.left() + 5.0, r.bottom())) };
    if on {
        p.rect_filled(bar, 0.0, c);
    } else {
        p.vline(if right { bar.left() } else { bar.right() }, r.y_range(), Stroke::new(1.3, c));
    }
    resp.on_hover_text(tip).clicked()
}

/// How long ago `at` (ms since 1970) was, short: "now", "4m", "2h",
/// "Mon", then the date.
pub(crate) fn short_ago(at: i64) -> String {
    let s = (api::now_ms() - at) / 1000;
    match s {
        _ if at <= 0 => String::new(),
        ..60 => "now".into(),
        60..3600 => format!("{}m", s / 60),
        3600..86_400 => format!("{}h", s / 3600),
        86_400..604_800 => format!("{}d", s / 86_400),
        _ => mdy(at),
    }
}

// ------------------------------------------------------------------ state

/// What Home's page shows in this look: a place in the sidebar, or a page
/// under one.
#[derive(Clone, Default, PartialEq, Debug)]
pub(crate) enum Place {
    #[default]
    Home,
    /// The accounts, opened from Home's Usage.
    Providers,
    Conversations,
    Plugins,
    /// A page under Plugins: a plugin's Home tab, or Protocols, by its id.
    Under(String),
}

/// Something a conversation will do by itself: a heartbeat.
pub(crate) struct Due {
    pub(crate) conv: String,
    pub(crate) what: String,
    pub(crate) title: String,
    pub(crate) every_min: u64,
    pub(crate) at: i64,
}

/// What a conversation is doing or did last.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Doing {
    Asking,
    Working,
    Waiting,
    Paused,
    Done,
}

pub(crate) struct Act {
    pub(crate) conv: String,
    pub(crate) title: String,
    pub(crate) doing: Doing,
    /// Its last progress, in the conversation's words.
    pub(crate) note: String,
    pub(crate) at: i64,
}

/// The conversations as the sidebar and Home show them, looked at again
/// every half second.
#[derive(Default)]
pub(crate) struct Seen {
    pub(crate) rows: Vec<home::ChatRow>,
    pub(crate) due: Vec<Due>,
    pub(crate) acts: Vec<Act>,
}

#[derive(Default)]
pub(crate) struct State {
    pub(crate) place: Place,
    /// The Conversations page shows the archived ones.
    pub(crate) archived: bool,
    /// The searches of Home's recents and the Plugins page.
    pub(crate) home_filter: String,
    pub(crate) plugin_filter: String,
    /// Folders shut in the sidebar's list.
    pub(crate) shut: std::collections::HashSet<String>,
    seen: Option<(std::time::Instant, Rc<Seen>)>,
}

impl App {
    /// The conversations as last looked at (`Seen`).
    pub(crate) fn seen(&mut self, ctx: &egui::Context) -> Rc<Seen> {
        const EVERY: Duration = Duration::from_millis(500);
        if let Some((at, s)) = &self.bench.seen
            && at.elapsed() < EVERY
        {
            return s.clone();
        }
        let rows = self.chat_rows();
        let (mut due, mut acts) = (vec![], vec![]);
        for row in rows.iter().filter(|r| r.renamable) {
            let Some(s) = self.sessions.get(&row.id) else { continue };
            // (Never both locks at once.)
            let asking = s.live.lock().unwrap().waits_for_answers();
            let c = s.conv.lock().unwrap();
            for h in &c.heartbeats {
                due.push(Due { conv: row.id.clone(), what: crate::look::one_line(&h.message), title: row.title.clone(), every_min: h.every_min, at: h.next_at });
            }
            let doing = match () {
                _ if asking || !c.pending_ask.is_null() => Doing::Asking,
                _ if c.paused => Doing::Paused,
                _ if row.busy => Doing::Working,
                _ if c.limit_wait.is_some() => Doing::Waiting,
                _ => Doing::Done,
            };
            // (An archived one's heartbeats still come: they stay listed. It
            // is in Activity only while there is something to it.)
            if row.archived && matches!(doing, Doing::Done | Doing::Paused) {
                continue;
            }
            acts.push(Act { conv: row.id.clone(), title: row.title.clone(), doing, note: crate::look::one_line(&c.progress), at: c.progress_at.max(row.at) });
        }
        due.sort_by_key(|d| d.at);
        // What needs the user first, then what is at work, then the latest.
        acts.sort_by_key(|a| (match a.doing { Doing::Asking => 0, Doing::Working => 1, _ => 2 }, std::cmp::Reverse(a.at)));
        let seen = Rc::new(Seen { rows, due, acts });
        self.bench.seen = Some((std::time::Instant::now(), seen.clone()));
        ctx.request_repaint_after(if seen.rows.iter().any(|r| r.busy) { EVERY } else { Duration::from_secs(5) });
        seen
    }

    /// Shows a place of the sidebar.
    pub(crate) fn go(&mut self, place: Place) {
        self.page = Page::Home;
        self.home_menu = false;
        self.bench.place = place;
    }

    /// Archives conversation `id`, or brings it back: archived, its tab
    /// closes and it leaves Home. Its files, notes and running work stay.
    pub(crate) fn set_archived(&mut self, id: &str, archived: bool) {
        let Some(s) = self.sessions.get(id) else { return };
        {
            let mut c = s.conv.lock().unwrap();
            c.archived = archived;
            c.save();
        }
        if archived {
            if let Some(i) = self.settings.tabs.iter().position(|t| t == id) {
                self.close_tabs(i, tabs::TabClose::One);
            }
            self.settings.pins.retain(|p| p != id);
            store::save_settings(&self.settings);
        }
        self.bench.seen = None;
    }

    /// Pins conversation `id` to Home, or takes it off.
    pub(crate) fn set_pinned(&mut self, id: &str, pinned: bool) {
        self.settings.pins.retain(|p| p != id && self.sessions.contains_key(p));
        if pinned {
            self.settings.pins.push(id.to_string());
        }
        store::save_settings(&self.settings);
        self.bench.seen = None;
    }

    /// A conversation's right-click menu, in the sidebar, on Home and on the
    /// Conversations page.
    pub(crate) fn conversation_menu(&mut self, ui: &mut Ui, row: &home::ChatRow) {
        let id = &row.id;
        let mut done = false;
        if row.renamable && !row.archived {
            let pinned = self.settings.pins.contains(id);
            let room = pinned || self.settings.pins.len() < crate::workbench_home::PINS;
            let label = if pinned { "Unpin from Home" } else { "Pin to Home" };
            if ui.add_enabled(room, Button::new(label)).on_disabled_hover_text("Home's six spots are taken").clicked() {
                self.set_pinned(id, !pinned);
                done = true;
            }
        }
        if row.renamable {
            let mut pick = None;
            ui.menu_button("Icon", |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (name, color, bits) in &SPRITES {
                        let (r, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
                        if resp.hovered() {
                            ui.painter().rect_filled(r, R, selected());
                        }
                        paint_bits(ui.painter(), r.shrink(5.0), bits, hex(*color));
                        if resp.on_hover_text(*name).clicked() {
                            pick = Some(name.to_string());
                            ui.close();
                        }
                    }
                });
            });
            if let Some(name) = pick {
                self.settings.chat_icons.insert(id.clone(), name);
                store::save_settings(&self.settings);
                done = true;
            }
            if ui.button("Rename…").clicked() {
                self.start_rename(id);
                done = true;
            }
            if ui.button("Fork conversation").on_hover_text("A new conversation with this one's transcript and notes, and no running work. Files are shared.").clicked() {
                self.fork_conversation(id, None, ui.ctx());
                done = true;
            }
            if ui.button(if row.archived { "Unarchive" } else { "Archive" }).on_hover_text("Archived conversations are kept on the Conversations page.").clicked() {
                self.set_archived(id, !row.archived);
                done = true;
            }
            ui.separator();
        }
        if ui.button("Delete conversation").on_hover_text("Removes the conversation and its transcript file.").clicked() {
            self.deleting_chat = Some(id.clone());
            done = true;
        }
        if done {
            ui.close();
        }
    }

    /// The title bar's left end: the sidebar's button, the logo and the
    /// name, over the bar's own drag area (`window::title_bar`).
    pub(crate) fn bench_title(&mut self, ui: &mut Ui, t: &Theme) {
        let r = ui.max_rect();
        let y = r.center().y;
        let logo = Rect::from_center_size(egui::pos2(r.left() + 25.0, y), vec2(24.0, 24.0));
        paint_logo(ui.painter(), logo);
        let name = bold(ui, egui::pos2(logo.right() + 9.0, y), "Oak", 15.0, 60.0, t.ink);
        let btn = Rect::from_center_size(egui::pos2(name.right() + 26.0, y), vec2(28.0, 28.0));
        let open = !self.settings.side_shut;
        let key = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::B));
        if panel_btn(ui, t, btn, "side", false, open, if open { "Hide the sidebar (Ctrl+B)" } else { "Show the sidebar (Ctrl+B)" }) || key {
            self.settings.side_shut = open;
            store::save_settings(&self.settings);
        }
    }

    /// The sidebar and the tab strip, and the dialogs their menus open.
    pub(crate) fn bench_shell(&mut self, ui: &mut Ui, t: &Theme) {
        self.tab_bar_keys(ui);
        if !self.settings.side_shut {
            let w = self.settings.side_width.clamp(190.0, (ui.available_width() * 0.4).max(190.0));
            let r = egui::Panel::left("bench-side")
                .exact_size(w)
                .resizable(false)
                .frame(egui::Frame::new().fill(t.bg))
                .show_separator_line(false)
                .show(ui, |ui| self.bench_side(ui, t))
                .response
                .rect;
            // Its edge: a line, dragged to resize it.
            ui.painter().vline(r.right() - 0.5, r.y_range(), Stroke::new(1.0, t.line));
            let edge = Rect::from_x_y_ranges(r.right() - 4.0..=r.right() + 4.0, r.y_range());
            let resp = ui.interact(edge, Id::unique("bench-side-edge"), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
            if resp.hovered() || resp.dragged() {
                ui.painter().vline(r.right() - 1.0, r.y_range(), Stroke::new(2.0, t.accent.gamma_multiply(0.7)));
            }
            if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged()) {
                self.settings.side_width = (p.x - r.left()).clamp(190.0, 420.0);
            }
            if resp.drag_stopped() {
                store::save_settings(&self.settings);
            }
        }
        egui::Panel::top("bench-tabs")
            .exact_size(tabs::TABS_H + 2.0)
            .frame(egui::Frame::new().fill(band()))
            .show_separator_line(false)
            .show(ui, |ui| self.tab_bar(ui, t));
        // (Home's own dialogs, as its menus open from everywhere here.)
        self.delete_chat_dialog(ui.ctx(), t);
        self.reset_dialog(ui.ctx(), t);
    }

    /// Home, or the place picked in the sidebar.
    pub(crate) fn bench_page(&mut self, ui: &mut Ui, t: &Theme) {
        // Something else asked for one of Home's lists (a plugin, a cloud
        // session's way back).
        if std::mem::take(&mut self.home_menu) {
            self.bench.place = match self.home_list.as_str() {
                "" | home::LOCAL_TAB | home::EXTERNAL_TAB | home::CLOUD_TAB => Place::Conversations,
                crate::plugins_view::TAB => Place::Plugins,
                id => Place::Under(id.to_string()),
            };
        }
        self.home_menu_rect = None;
        self.home_buttons_rect = None;
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            if self.bench.place != Place::Conversations {
                self.home_list = home::LOCAL_TAB.into();
            }
            self.bench.place = Place::Conversations;
            ui.memory_mut(|m| m.request_focus(Id::unique("home-chat-search")));
        }
        match self.bench.place.clone() {
            Place::Home => self.bench_home(ui, t),
            Place::Providers => self.bench_providers(ui, t),
            Place::Conversations => self.bench_conversations(ui, t),
            Place::Plugins => self.bench_plugins(ui, t),
            Place::Under(id) => self.bench_under(ui, t, &id),
        }
    }
}

/// A page's heading at the top of `area`, in a column at most `max_w` wide:
/// where it is (`from`, a link back), its name. Gives the column under it
/// and whether the link was clicked.
pub(crate) fn page_head(ui: &mut Ui, t: &Theme, area: Rect, max_w: f32, from: Option<&str>, name: &str) -> (Rect, bool) {
    let w = (area.width() - 48.0).min(max_w).max(100.0);
    let x = area.center().x - w / 2.0;
    let y = area.top() + 40.0;
    let mut at = x;
    let mut back = false;
    if let Some(from) = from {
        let width = crate::widgets::text_width(ui, from, &FontId::proportional(20.0));
        let r = Rect::from_min_size(egui::pos2(x, y - 14.0), vec2(width, 28.0));
        let resp = ui.interact(r, Id::unique(("bench-back", from)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let esc = ui.memory(|m| m.focused().is_none()) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        back = resp.clicked() || esc;
        text(ui, r.left_center(), from, 20.0, width + 2.0, if resp.hovered() { t.ink } else { t.ink3 });
        text(ui, egui::pos2(r.right() + 9.0, y), "/", 20.0, 20.0, t.ink4);
        at = r.right() + 26.0;
    }
    bold(ui, egui::pos2(at, y), name, 20.0, x + w - at, t.ink);
    (Rect::from_min_max(egui::pos2(x, y + 26.0), egui::pos2(x + w, area.bottom())), back)
}

/// Words side by side, the one picked in ink over an accent line (the
/// sidebar's Recent and Folders, the Conversations page's lists). Gives the
/// one clicked.
pub(crate) fn words(ui: &mut Ui, t: &Theme, at: egui::Pos2, salt: &str, list: &[&str], on: usize) -> Option<usize> {
    let mut x = at.x;
    let mut pick = None;
    for (i, word) in list.iter().enumerate() {
        let w = crate::widgets::text_width(ui, word, &FontId::proportional(13.5));
        let r = Rect::from_min_size(egui::pos2(x, at.y), vec2(w, 26.0));
        let resp = ui.interact(r, Id::unique((salt, i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        text(ui, r.left_center(), word, 13.5, w + 2.0, if i == on || resp.hovered() { t.ink } else { t.ink3 });
        if i == on {
            ui.painter().hline(r.x_range(), r.bottom() + 1.0, Stroke::new(1.5, t.accent));
        }
        if resp.clicked() && i != on {
            pick = Some(i);
        }
        x += w + 18.0;
    }
    pick
}

use crate::widgets::clip_width;
