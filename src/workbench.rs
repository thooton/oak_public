//! The Workbench look (`ID`, shown as "Oak"): Oak laid out as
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
//! - steps that are over are one closed line, up to what the model says
//!   next (`transcript::steps_end`).
//!
//! Without its sidebar (`Settings::top_bar`) the places are icons in the
//! title bar. Top bar has a session box (`workbench_top.rs`); Top bar (Max)
//! has a slim right-hand summary that opens into session info (`workbench_info.rs`).
//!
//! It is the default (`store::Settings::take_look`); Oak Classic is the look Oak had.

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
pub(crate) const ACCENT: u32 = 0xb9d49e;
/// Dark ink on the accent: the logo's oak.
pub(crate) const ACCENT_INK: u32 = 0x20281a;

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

use crate::workbench_icons::{self as icons, SPRITES};

/// Paints `bits` in `rect` (square), each pixel whole on the screen's grid.
pub(crate) fn paint_bits(p: &Painter, rect: Rect, bits: &[&str; 9], color: Color32) {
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

/// Oak's logo, from the same artwork as the executable and desktop icons.
pub(crate) fn paint_logo(p: &Painter, rect: Rect) {
    let ctx = p.ctx();
    let id = Id::unique("oak-logo-texture");
    let cached = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id));
    let tex = cached.unwrap_or_else(|| {
        let icon = eframe::icon_data::from_png_bytes(crate::window::ICON_PNG).expect("Oak logo decodes");
        let image = egui::ColorImage::from_rgba_unmultiplied([icon.width as usize, icon.height as usize], &icon.rgba);
        let tex = ctx.load_texture("Oak logo", image, egui::TextureOptions::NEAREST);
        ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
        tex
    });
    let scale = ctx.pixels_per_point();
    let snap = |pt: egui::Pos2| egui::pos2((pt.x * scale).round() / scale, (pt.y * scale).round() / scale);
    let rect = Rect::from_min_max(snap(rect.min), snap(rect.max));
    p.image(tex.id(), rect, Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
}

/// The conversation's chosen picture, else one from its title.
pub(crate) fn paint_sprite(p: &Painter, rect: Rect, row: &home::ChatRow) {
    let s = icons::of(&row.id, &row.title, row.icon.as_deref());
    paint_bits(p, rect, &s.bits, hex(s.color));
}

/// A right-click menu's **Icon**: every picture to pick from, and `auto`,
/// which takes back the one `picked`. Gives the name of the picture to have,
/// empty for `auto`.
pub(crate) fn icon_menu(ui: &mut Ui, picked: bool, auto: &str) -> Option<String> {
    let mut pick = None;
    ui.menu_button("Icon", |ui| {
        ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
        ScrollArea::vertical().max_height(245.0).auto_shrink([true, true]).show(ui, |ui| {
            for row in SPRITES.chunks(8) {
                ui.horizontal(|ui| {
                    for s in row {
                        let (r, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
                        if resp.hovered() {
                            ui.painter().rect_filled(r, R, selected());
                        }
                        paint_bits(ui.painter(), r.shrink(5.0), &s.bits, hex(s.color));
                        if resp.on_hover_text(s.name).clicked() {
                            pick = Some(s.name.to_string());
                            ui.close();
                        }
                    }
                });
            }
        });
        if ui.add_enabled(picked, Button::new(auto)).clicked() {
            pick = Some(String::new());
            ui.close();
        }
    });
    pick
}

// ------------------------------------------------------------------ parts

pub(crate) use crate::workbench_glyphs as glyph;

/// The font of `icon` at `size`: this look's own (`glyph`), whose drawings
/// have air round them and so are set larger, or the icon font.
pub(crate) fn icon_font(icon: &str, size: f32) -> FontId {
    match icon.chars().next() {
        Some('\u{100000}'..) => FontId::new((size * 1.3).round(), egui::FontFamily::Name(markdown::GLYPHS.into())),
        _ => markdown::icon_font(size),
    }
}

/// The middle of what is seen of the title bar `r`: its last pixel is the
/// line under it.
pub(crate) fn title_mid(r: Rect) -> f32 {
    r.center().y - 0.5
}

/// Paints `icon` with the middle of its drawing at `at`, on whole pixels.
/// Where that falls between two they all go the same way: placed by their
/// line's box instead, icons side by side round apart.
pub(crate) fn icon_centered(p: &Painter, at: egui::Pos2, icon: &str, font: FontId, color: Color32) {
    let galley = p.layout_no_wrap(icon.to_owned(), font, color);
    let ink = galley.mesh_bounds;
    if !ink.is_finite() {
        return;
    }
    let ppp = p.ctx().pixels_per_point();
    let snap = |v: f32| (v * ppp - 0.05).round() / ppp;
    let min = at - ink.size() / 2.0;
    p.galley(egui::pos2(snap(min.x), snap(min.y)) - ink.min.to_vec2(), galley, color);
}

/// Paints `icon` with its middle at `at`.
pub(crate) fn icon(p: &Painter, at: egui::Pos2, icon: &str, size: f32, color: Color32) {
    p.text(at, Align2::CENTER_CENTER, icon, icon_font(icon, size), color);
}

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
    let color = if on || resp.hovered() { t.ink } else { t.ink2 };
    // (The house is drawn smaller than the others.)
    let size = if icon == glyph::HOME { 16.0 } else { 14.0 };
    // (The dashed chat's top row is too faint to count: it goes the other way
    // when it falls between two pixels.)
    let nudge = if icon == glyph::CHAT_DASHED { 0.1 } else { 0.0 };
    icon_centered(p, rect.center() + vec2(0.0, nudge), icon, icon_font(icon, size), color);
    resp.on_hover_text(tip).clicked()
}

/// A word under the message box (`r`: its row) that opens something, at
/// `x`, which moves past it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn status_word(ui: &mut Ui, t: &Theme, x: &mut f32, r: Rect, s: &str, salt: &str, max: f32, color: Color32) -> egui::Response {
    let s = clip_width(ui, s, &FontId::proportional(13.5), max);
    let w = crate::widgets::text_width(ui, &s, &FontId::proportional(13.5));
    let b = Rect::from_min_size(egui::pos2(*x, r.top() + 3.0), vec2(w + 16.0, r.height() - 6.0));
    let resp = ui.interact(b, Id::unique(("bench-status", salt)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let lit = resp.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    if lit {
        ui.painter().rect_filled(b, 4.0, hover());
    }
    text(ui, egui::pos2(b.left() + 8.0, b.center().y), &s, 13.5, w + 2.0, if lit { t.ink } else { color });
    *x = b.right() + 4.0;
    resp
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

/// Picks one of `rows` in a popup that closes on a click outside
/// (`PopupCloseBehavior::CloseOnClickOutside`): a search field, ready to
/// type in, over every conversation. Enter takes the first found. `on` is
/// marked, `without` left out.
pub(crate) fn pick_chat(ui: &mut Ui, t: &Theme, id: &str, rows: &[home::ChatRow], on: &str, without: &str) -> Option<String> {
    const ROW: f32 = 30.0;
    let w = 340.0;
    ui.set_width(w);
    ui.spacing_mut().item_spacing.y = 0.0;
    // (Drawn last in the pass before unless it was just opened.)
    let key = Id::unique(("pick-chat", id));
    let pass = ui.ctx().cumulative_pass_nr();
    let (last, mut query) = ui.data(|d| d.get_temp::<(u64, String)>(key)).unwrap_or_default();
    let field_id = format!("pick-chat-{id}");
    if last + 1 < pass {
        query.clear();
        ui.memory_mut(|m| m.request_focus(Id::unique(field_id.as_str())));
    }
    let (field, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
    let enter = home::search_field_as(ui, t, field, &mut query, &field_id, "Search conversations");
    ui.add_space(6.0);
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let found: Vec<&home::ChatRow> = rows.iter().filter(|r| r.renamable && r.id != without && home::row_matches(r, &words)).collect();
    let mut pick = found.first().filter(|_| enter).map(|r| r.id.clone());
    if found.is_empty() {
        ui.add_space(6.0);
        caption(ui, "None found", t.ink3);
    }
    ScrollArea::vertical().id_salt(field_id.as_str()).max_height(ROW * 11.0).auto_shrink([false, true]).show_rows(ui, ROW, found.len(), |ui, range| {
        for row in &found[range] {
            let (r, resp) = ui.allocate_exact_size(vec2(w - 8.0, ROW), Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            if row.id == on || resp.hovered() {
                ui.painter().rect_filled(r, 4.0, if row.id == on { selected() } else { t.tool_hover });
            }
            let folder = crate::widgets::clip_width(ui, &row.folder, &FontId::proportional(12.0), 110.0);
            let side = text_right(ui, egui::pos2(r.right() - 10.0, r.center().y), &folder, 12.0, t.ink4);
            text(ui, egui::pos2(r.left() + 10.0, r.center().y), &row.title, 13.5, side.left() - r.left() - 22.0, t.ink);
            if resp.on_hover_text(format!("{}\n{}", row.title, row.folder_path)).clicked() {
                pick = Some(row.id.clone());
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(key, (pass, query)));
    if pick.is_some() {
        ui.close();
    }
    pick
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
    /// What Oak does by itself, opened from Home's Schedule.
    Schedule,
    Conversations,
    Plugins,
    /// A page under Plugins: a plugin's Home tab, or Protocols, by its id.
    Under(String),
    /// The page of the title bar's widget, by its tab's key: the widget is
    /// what lights, and the page has no tab (`App::widget_page`).
    Widget(String),
}

/// The places the sidebar and the title bar have, each with its icon, name
/// and tip.
pub(crate) const PLACES: [(&str, &str, &str, Place); 3] = [
    (glyph::HOME, "Home", "Alt+H", Place::Home),
    (glyph::FORUM, "Conversations", "Every conversation, with search", Place::Conversations),
    (glyph::EXTENSION, "Plugins", "What plugins add, and which are on", Place::Plugins),
];

/// Something a conversation will do by itself: a heartbeat or a timer.
pub(crate) struct Due {
    pub(crate) conv: String,
    pub(crate) what: String,
    pub(crate) title: String,
    /// "every hour", or "once".
    pub(crate) often: String,
    pub(crate) at: i64,
}

/// The conversations as the sidebar and Home show them, looked at again
/// every half second.
#[derive(Default)]
pub(crate) struct Seen {
    pub(crate) rows: Vec<home::ChatRow>,
    /// External conversations are shown as pins, not in the local Recents.
    pub(crate) external_pins: Vec<home::ChatRow>,
    pub(crate) due: Vec<Due>,
}

#[derive(Default)]
pub(crate) struct State {
    pub(crate) place: Place,
    /// The hook already shown in the title bar this frame, if any.
    pub(crate) title_widget: Option<usize>,
    /// The model the Conversations page is narrowed to ("": every one).
    pub(crate) model: String,
    /// The extra instructions were typed in then, and aren't saved yet.
    pub(crate) extra_typed: Option<std::time::Instant>,
    /// The searches of Home's recents and the Plugins page.
    pub(crate) home_filter: String,
    pub(crate) plugin_filter: String,
    /// The sidebar's folder being named (its place), its name so far, and
    /// whether the field is to take the keyboard.
    pub(crate) naming: Option<(usize, String, bool)>,
    /// The message box being drawn isn't that of the conversation shown: a
    /// side chat's, or a pane's of split view.
    pub(crate) pane: bool,
    /// What the ids of its parts are made from, so that two shown at once
    /// have their own: "" when there is one, a pane's conversation, "side".
    pub(crate) salt: String,
    /// Split view, and the dragging of conversations (`workbench_split.rs`).
    pub(crate) panes: crate::workbench_split::Panes,
    /// Session info's tabs (`workbench_info.rs`).
    pub(crate) info: crate::workbench_info::Panel,
    /// The search over the sidebar's conversations.
    pub(crate) side_filter: String,
    /// The New tab `Screen::New` shows, the one the settings hold the
    /// choices of, and the others' choices (`workbench_new.rs`).
    pub(crate) new_tab: String,
    pub(crate) choice_of: String,
    pub(crate) choices: HashMap<String, crate::workbench_new::Choice>,
    pub(crate) new_worktree: bool,
    pub(crate) worktree_jobs: HashMap<String, crate::worktree::Pending>,
    /// The snow of each open New tab, including those not being drawn.
    pub(crate) snow: HashMap<String, crate::workbench_snow::Snow>,
    /// Dictation (`workbench_voice.rs`).
    pub(crate) voice: crate::workbench_voice::Voice,
    /// The scheduled task being made or changed.
    pub(crate) draft: Option<crate::workbench_schedule::Draft>,
    /// The pass and conversation whose dialogs were drawn last
    /// (`App::box_actions`).
    pub(crate) dialogs: (u64, String),
    seen: Option<(std::time::Instant, Rc<Seen>)>,
}

impl State {
    /// The conversations changed: they are looked at again.
    pub(crate) fn forget_seen(&mut self) {
        self.seen = None;
    }
}

impl App {
    /// The conversations as last looked at (`Seen`).
    pub(crate) fn seen(&mut self, ctx: &egui::Context) -> Rc<Seen> {
        const EVERY: Duration = Duration::from_millis(500);
        if let Some((at, s)) = &self.bench.seen
            && at.elapsed() < EVERY
        {
            // (This frame took the place of the one asked for below.)
            ctx.request_repaint_after(EVERY.saturating_sub(at.elapsed()));
            return s.clone();
        }
        let rows = self.chat_rows();
        let mut due = vec![];
        for row in rows.iter().filter(|r| r.renamable) {
            let Some(s) = self.sessions.get(&row.id) else { continue };
            for h in &s.conv.lock().unwrap().heartbeats {
                due.push(Due { conv: row.id.clone(), what: crate::look::one_line(&h.message), title: row.title.clone(), often: h.words(), at: h.next_at });
            }
        }
        // What the models set for themselves in the schedule, too.
        for k in crate::schedule::book().tasks.iter().filter(|k| k.quiet && !k.off && k.next_at > 0) {
            let Some(row) = rows.iter().find(|r| r.id == k.conv) else { continue };
            due.push(Due { conv: k.conv.clone(), what: k.name.clone(), title: row.title.clone(), often: crate::schedule::lower(&k.words()), at: k.next_at });
        }
        due.sort_by_key(|d| d.at);
        let pins = &self.settings.pins;
        let external_pins = if pins.ids().any(|id| !rows.iter().any(|r| r.id == id)) {
            self.chat_rows_in(true).into_iter().filter(|r| pins.contains(&r.id)).collect()
        } else {
            vec![]
        };
        let seen = Rc::new(Seen { rows, external_pins, due });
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

    /// Pins conversation `id` to Home, or takes it off.
    pub(crate) fn set_pinned(&mut self, id: &str, pinned: bool) {
        let pins = &mut self.settings.pins;
        let changed = if pinned {
            !pins.contains(id) && pins.free().is_some_and(|slot| pins.put(id, slot))
        } else {
            pins.remove(id)
        };
        if changed {
            store::save_settings(&self.settings);
            self.bench.forget_seen();
        }
    }

    /// A conversation's right-click menu, the same wherever one is listed: in
    /// the sidebar, on Home, on the Conversations page and on its tab (which
    /// adds its own under it, `tabs::tab_menu`). In the other looks it is
    /// without what only this one has. Whether there is one: `id` may be a
    /// tab that isn't a conversation of Oak's.
    pub(crate) fn conversation_menu(&mut self, ui: &mut Ui, id: &str) -> bool {
        let Some(s) = self.sessions.get(id) else { return false };
        let phone = s.conv.lock().unwrap().phone;
        let renamable = self.can_rename(id);
        let overseer = crate::overseer::is(id);
        let mut done = false;
        // (A temporary conversation goes with its tab, and the Oak agent's is
        // in no list.)
        if on() && renamable && !overseer && !self.is_temporary(id) {
            let pinned = self.settings.pins.contains(id);
            let room = pinned || self.settings.pins.free().is_some();
            let label = if pinned { "Unpin from Home" } else { "Pin to Home" };
            if ui.add_enabled(room, Button::new(label)).on_disabled_hover_text("Home's six spots are taken").clicked() {
                self.set_pinned(id, !pinned);
                done = true;
            }
            let pick = icon_menu(ui, self.settings.chat_icons.contains_key(id), "From its title");
            if let Some(name) = pick {
                if name.is_empty() {
                    self.settings.chat_icons.remove(id);
                } else {
                    self.settings.chat_icons.insert(id.to_string(), name);
                }
                store::save_settings(&self.settings);
                self.bench.forget_seen();
                done = true;
            }
            // (Folders are the sidebar's.)
            if !self.settings.top_bar {
                done |= self.folder_menu(ui, id);
            }
            if self.settings.remote || phone {
                let label = if phone { "Take out of Phone conversations" } else { "Move to Phone conversations" };
                if ui.button(label).clicked() {
                    self.set_phone(id, !phone);
                    done = true;
                }
            }
            if ui.button("Schedule a message…").on_hover_text("Oak sends it here at the time you set").clicked() {
                self.new_task(Some(id));
                done = true;
            }
        }
        if renamable && ui.button("Rename…").clicked() {
            self.start_rename(id);
            done = true;
        }
        if ui.button("Fork conversation").on_hover_text("A new conversation with this one's transcript and notes, and no running work. Files are shared.").clicked() {
            self.fork_conversation(id, None, ui.ctx());
            done = true;
        }
        done |= self.move_button(ui, id);
        ui.separator();
        done |= home::scratch_button(ui, id);
        // (The Oak agent's is restarted instead, from the logo's menu.)
        if !overseer && ui.button("Delete conversation").on_hover_text("Removes the conversation and its transcript file.").clicked() {
            self.deleting_chat = Some(id.to_string());
            done = true;
        }
        if done {
            ui.close();
        }
        true
    }

    /// The title bar's left end: the logo, the name and the sidebar's
    /// button, or the places' icons when there is no sidebar, over the bar's own drag area (`window::title_bar`).
    pub(crate) fn bench_title(&mut self, ui: &mut Ui, t: &Theme) {
        // (Before the bar is laid out, so that it moves with dictation's box.)
        self.dictation_out(ui.ctx());
        let r = ui.max_rect();
        let y = title_mid(r);
        let logo = Rect::from_center_size(egui::pos2(r.left() + 25.0, r.center().y), vec2(24.0, 24.0));
        self.overseer_logo(ui, logo);
        let font = FontId::new(15.0, egui::FontFamily::Name(markdown::BOLD_FAMILY.into()));
        let name = crate::widgets::ink_centered(ui.painter(), egui::pos2(logo.right() + 9.0, y), Align::Min, "Oak".into(), font, t.ink);
        if self.settings.top_bar {
            return self.top_nav(ui, t);
        }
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
        self.tidy_splits();
        if self.settings.side_shown() {
            let w = self.bench_side_width(ui.available_width());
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
        // (Home's own dialog, as its menus open from everywhere here.)
        self.reset_dialog(ui.ctx(), t);
    }

    /// Home, or the place picked in the sidebar.
    pub(crate) fn bench_page(&mut self, ui: &mut Ui, t: &Theme) {
        // Something else asked for one of Home's lists (a plugin, a cloud
        // session's way back).
        if std::mem::take(&mut self.home_menu) {
            self.bench.place = match self.home_list.as_str() {
                "" | home::LOCAL_TAB | home::EXTERNAL_TAB | home::PHONE_TAB | home::CLOUD_TAB => Place::Conversations,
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
        // (Home paints it over its wallpaper; a plugin's page is its own.)
        if self.settings.festive && !matches!(self.bench.place, Place::Home | Place::Widget(_)) {
            crate::workbench_festive::paint(ui, ui.max_rect(), 0.6);
        }
        match self.bench.place.clone() {
            Place::Home => self.bench_home(ui, t),
            Place::Providers => self.bench_providers(ui, t),
            Place::Schedule => self.bench_schedule(ui, t),
            Place::Conversations => self.bench_conversations(ui, t),
            Place::Plugins => self.bench_plugins(ui, t),
            Place::Under(id) => self.bench_under(ui, t, &id),
            Place::Widget(key) => match plugins::tab_kind(&key) {
                Some(kind) => kind.clone().show(ui, self, &key),
                // (Its plugin is gone.)
                None => self.bench.place = Place::Home,
            },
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
