//! The Workbench look without its sidebar (`Settings::top_bar`): the places
//! and what the sidebar's foot has are icons in the title bar
//! (`App::top_nav`), and a conversation has its session box back at the top
//! left (`App::bench_box`): the model, effort and fallbacks, the goal, and
//! what session info's Overview says of its agents, schedule and meters.
//! Top bar (Max) uses a compact card with only the conversation's essentials.

use super::*;
use crate::look::{GAP, corner_area, corner_width};
use crate::session_box::{BoxActions, SessionInfo};
use crate::workbench::{self as wb, Place};

/// The icons: the first one's left edge, each one's side (odd, as the bar is
/// without the line at its foot, so that both have a middle pixel), and the
/// next one's step.
const NAV_X: f32 = 88.0;
const CELL: f32 = 31.0;
const STEP: f32 = 36.0;
/// After the places, before what was in the sidebar's foot.
const SPLIT: f32 = 14.0;
/// The places, then Settings, the temporary tab and the plugin's inbox.
const PLACES: usize = 3;
const INBOX: usize = PLACES + 2;
/// The least room a plugin's widget is offered.
const WIDGET_MIN: f32 = 31.0;
const TITLE_GAP: f32 = 8.0;
/// At least an icon for an update, even in the narrowest window.
const UPDATE_MIN: f32 = 24.0;

/// The box's width, at most, and the room kept between it and the transcript
/// besides what `corner_width` leaves.
const BOX_W: f32 = 236.0;
const CLEAR: f32 = 12.0;
/// The box's padding, a row of it, and the row at its foot.
const PAD: f32 = 16.0;
const ROW: f32 = 25.0;
const FOOT: f32 = 34.0;
/// Its text, and its smaller text.
pub(crate) const TEXT: f32 = 12.5;
const SMALL: f32 = 12.0;
/// The conversation's picture, and where the words beside it start.
const PICTURE: f32 = 22.5;
const WORDS_X: f32 = PICTURE + 12.0;
/// Max keeps the original card's padding outside the scroll area.
const MAX_PAD: f32 = 14.0;
/// The most its open tasks take.
const TASKS_H: f32 = 240.0;

pub(crate) enum TaskRows {
    Overview,
    Compact,
    Ruled,
}

/// The `i`th icon's square, in a title bar from `left` with its middle
/// (`wb::title_mid`) at `y`.
fn nav_cell(left: f32, y: f32, i: usize) -> Rect {
    let x = left + NAV_X + i as f32 * STEP + if i >= PLACES { SPLIT } else { 0.0 };
    Rect::from_min_size(egui::pos2(x, y - CELL / 2.0), vec2(CELL, CELL))
}

/// A plugin's inbox button in the title bar over `area`.
pub(crate) fn inbox_slot(area: Rect) -> Rect {
    nav_cell(area.left(), area.top() - (wb::TITLE_H + 1.0) / 2.0, INBOX)
}

/// The room for a plugin's widget, from the icons to the window's buttons or
/// to dictation's box (`dictation`: how far that is out, 0 to 1), and the
/// room for an update when nothing takes the widget's.
fn title_slots(bar: Rect, dictation: f32) -> (Option<Rect>, Rect) {
    let y = wb::title_mid(bar);
    let left = nav_cell(bar.left(), y, INBOX).right() + TITLE_GAP;
    let right = (bar.right() - crate::workbench_voice::widget_room(dictation)).round();
    let rows = Rangef::new(y - CELL / 2.0, y + CELL / 2.0);
    let widget = Rect::from_x_y_ranges(left + UPDATE_MIN + TITLE_GAP..=right, rows);
    ((widget.width() >= WIDGET_MIN).then_some(widget), Rect::from_x_y_ranges(left..=right.max(left), rows))
}

/// The box's color: a little over the page's.
fn fill() -> Color32 {
    crate::theme::hex(0x202020)
}

/// A line across the whole box, between two parts of it.
pub(crate) fn rule(ui: &mut Ui, t: &Theme) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
    ui.painter().hline(r.x_range().expand(PAD), r.center().y, Stroke::new(1.0, t.line));
}

/// A row that picks something: what it is, and at the right what it is now
/// (faint when that is nothing yet: `set`) and a chevron.
fn pick_row(ui: &mut Ui, t: &Theme, id: Id, name: &str, value: &str, set: bool) -> egui::Response {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let resp = ui.interact(r.expand2(vec2(8.0, 0.0)), id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let lit = resp.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    if lit {
        ui.painter().rect_filled(resp.rect, 4.0, wb::hover());
    }
    let y = r.center().y;
    let name = wb::text(ui, r.left_center(), name, TEXT, r.width(), t.ink2);
    crate::widgets::chevron_v(ui.painter(), egui::pos2(r.right() - 4.0, y), false, if lit { t.ink } else { t.ink4 });
    let value = crate::widgets::clip_width(ui, value, &FontId::proportional(TEXT), (r.right() - 16.0 - name.right() - 12.0).max(0.0));
    wb::text_right(ui, egui::pos2(r.right() - 16.0, y), &value, TEXT, if set || lit { t.ink } else { t.ink3 });
    resp
}

/// The box's last row, from side to side: opens session info.
fn foot_row(ui: &mut Ui, t: &Theme, id: Id) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), FOOT), Sense::hover());
    let row = r.expand2(vec2(PAD, 0.0));
    let resp = ui.interact(row, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let lit = resp.hovered();
    if lit {
        let round = wb::R as u8 - 1;
        ui.painter().rect_filled(row, egui::CornerRadius { nw: 0, ne: 0, sw: round, se: round }, wb::hover());
    }
    ui.painter().hline(row.x_range(), row.top() + 0.5, Stroke::new(1.0, t.line));
    wb::text(ui, r.left_center(), "More session info", SMALL, r.width() - 20.0, if lit { t.ink } else { t.ink3 });
    crate::widgets::chevron(ui.painter(), egui::pos2(r.right() - 4.0, r.center().y), false, if lit { t.ink } else { t.ink4 });
    resp.clicked()
}

/// The folder `path` with the user's own as "~".
fn short_folder(path: &std::path::Path) -> Option<String> {
    let rest = path.strip_prefix(dirs::home_dir()?).ok()?;
    Some(std::path::Path::new("~").join(rest).display().to_string().trim_end_matches(['/', '\\']).to_string())
}

fn box_title_actions(ui: &mut Ui, rect: Rect, info: &SessionInfo, act: &mut BoxActions) {
    let resp = ui.interact(rect, Id::unique(("bench-box", "title")), Sense::click());
    if info.parent.is_none() {
        act.rename |= resp.double_clicked();
        resp.context_menu(|ui| {
            if ui.button("Rename…").clicked() {
                act.rename = true;
                ui.close();
            }
        });
        resp.on_hover_text(format!("{}\nDouble-click to rename", info.title));
    } else {
        resp.on_hover_text(&info.title);
    }
}

impl App {
    /// The title bar's icons, after the logo and the name.
    pub(crate) fn top_nav(&mut self, ui: &mut Ui, t: &Theme) {
        let r = ui.max_rect();
        let y = wb::title_mid(r);
        let cell = |i: usize| nav_cell(r.left(), y, i);
        for (i, (icon, label, tip, place)) in wb::PLACES.into_iter().enumerate() {
            // (Home's tip is only its keys: here nothing else names it.)
            let tip = if place == Place::Home { format!("{label} ({tip})") } else { format!("{label}\n{tip}") };
            if wb::icon_btn(ui, t, cell(i), label, icon, self.place_shown(&place), &tip) {
                self.show_place(ui, place);
            }
        }
        let line = cell(PLACES).left() - (SPLIT + STEP - CELL) / 2.0;
        ui.painter().vline(line, y - 8.5..=y + 8.5, Stroke::new(1.0, t.line));
        if wb::icon_btn(ui, t, cell(PLACES), "settings", wb::glyph::SETTINGS, self.page == Page::Settings, "Settings") {
            self.toggle_settings();
        }
        self.temporary_btn(ui, t, cell(PLACES + 1));
        let (widget, mut update) = title_slots(r, self.bench.voice.out);
        plugins::share_value("title-widget", Some(serde_json::json!({"spot": self.settings.title_spot, "center": r.center().x})));
        self.bench.title_widget = widget.and_then(|slot| {
            plugins::parts().hooks.iter().enumerate().filter(|(_, h)| h.has_title_bar()).find_map(|(i, hook)| {
                let mut child = ui.new_child(UiBuilder::new().id_salt(("title-widget", i)).max_rect(slot).layout(Layout::right_to_left(Align::Min)));
                child.shrink_clip_rect(slot);
                hook.title_bar(&mut child, self);
                if child.min_rect().is_positive() {
                    update.max.x = child.min_rect().left() - TITLE_GAP;
                    Some(i)
                } else {
                    None
                }
            })
        });
        if update.is_positive() {
            home::update_tab(ui, t, update, 0.0);
        }
    }

    /// Whether tab `key` is the title bar's widget's own page: the widget
    /// opens it and lights for it, so it isn't a tab too.
    pub(crate) fn widget_page(&self, key: &str) -> bool {
        wb::on()
            && self.settings.top_bar
            && self.bench.title_widget.and_then(|i| plugins::parts().hooks.get(i)).is_some_and(|h| plugins::tab_kind(key).is_some_and(|k| k.of == h.of.0))
    }

    /// A tab from before the widget was there (the sidebar has none) goes to
    /// it.
    pub(crate) fn widget_takes_its_tab(&mut self) {
        while let Some(i) = self.settings.tabs.iter().position(|id| self.widget_page(id)) {
            let id = self.settings.tabs[i].clone();
            let shown = self.page == Page::Chats && self.current_tab() == Some(id.as_str());
            self.close_tabs(i, tabs::TabClose::One);
            self.closed_tabs.retain(|(_, tab)| *tab != id);
            if shown {
                self.go(Place::Widget(id));
            }
        }
    }

    /// The conversation shown has its box in the corner, and so its column
    /// leaves room for one (`look::chat_column`).
    pub(crate) fn has_bench_box(&self) -> bool {
        wb::on() && self.settings.navigation() == store::Navigation::TopBar && !self.bench.info.docked && self.info_key().is_some()
    }

    /// The session box of conversation `key`, in the corner of `area`.
    pub(crate) fn bench_box(&mut self, ctx: &egui::Context, t: &Theme, area: Rect, key: &str) {
        let max = self.settings.navigation() == store::Navigation::TopBarMax;
        let w = if max {
            area.width() - 2.0 * GAP
        } else {
            let Some(w) = corner_width(area) else { return };
            (w - CLEAR).min(BOX_W)
        };
        let info = self.session_info(key, ctx);
        let mut act = BoxActions::default();
        let pad = if max { MAX_PAD } else { 0.0 };
        let most = (area.height() - 2.0 * (GAP + if max { MAX_PAD } else { 1.0 })).max(80.0);
        let mut rect = Rect::NOTHING;
        corner_area(ctx, "session-box", area, |ui| {
            let frame = egui::Frame::new().fill(if max { t.bg } else { fill() }).stroke(Stroke::new(1.0, t.line)).corner_radius(wb::R).inner_margin(Margin::same(pad as i8));
            rect = frame
                .show(ui, |ui| {
                    ui.set_width(w - 2.0 * pad - 2.0);
                    // (What is shared with the other look sets small text here.)
                    ui.style_mut().text_styles.insert(egui::TextStyle::Small, FontId::proportional(if max { 13.0 } else { SMALL }));
                    // (An area offers what it took last: without the least
                    // height the box couldn't grow.)
                    ScrollArea::vertical().id_salt(("bench-box", key)).max_height(most).min_scrolled_height(most).auto_shrink([false, true]).show(ui, |ui| {
                        if max {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            self.max_box_rows(ui, t, key, &info, &mut act);
                        } else {
                            // The padding scrolls so the rules and foot can reach the sides.
                            egui::Frame::new().inner_margin(Margin { left: PAD as i8, right: PAD as i8, top: PAD as i8, bottom: 0 }).show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                self.box_rows(ui, t, key, &info, &mut act);
                            });
                        }
                    });
                })
                .response
                .rect;
        });
        // (A plugin drawing over the transcript has it as a solid.)
        self.session_boxes = vec![rect];
        self.box_actions(ctx, t, key, &info, act);
    }

    fn box_picture(&self, ui: &Ui, rect: Rect, key: &str, title: &str) {
        let sprite = crate::workbench_icons::of(key, title, self.settings.chat_icons.get(key).map(String::as_str));
        wb::paint_bits(ui.painter(), rect, &sprite.bits, crate::theme::hex(sprite.color));
    }

    fn max_box_rows(&mut self, ui: &mut Ui, t: &Theme, key: &str, info: &SessionInfo, act: &mut BoxActions) {
        const ICON: f32 = 18.0;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
        let picture = Rect::from_center_size(r.left_center() + vec2(ICON / 2.0, 0.0), egui::Vec2::splat(ICON));
        self.box_picture(ui, picture, key, &info.title);
        let title_at = r.left_center() + vec2(ICON + 8.0, 0.0);
        wb::bold(ui, title_at, &info.title, 15.0, r.right() - title_at.x, t.ink);
        box_title_actions(ui, r, info, act);
        crate::session_box::folder_row(ui, info, RichText::new(&info.folder).size(13.0).color(t.ink3));
        self.info_goal(ui, t, key, info, act, false);
        self.box_tasks(ui, t, key, TaskRows::Compact);

        ui.add_space(10.0);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
        if wb::link(ui, t, egui::pos2(r.right() - 1.0, r.center().y), "More session info") {
            self.bench.info.open_max();
        }
    }

    fn box_rows(&mut self, ui: &mut Ui, t: &Theme, key: &str, info: &SessionInfo, act: &mut BoxActions) {
        let id = |part: &str| Id::unique(("bench-box", part));
        // Its picture, and beside that the title, on two lines when it's long.
        let bold = FontId::new(13.5, egui::FontFamily::Name(markdown::BOLD_FAMILY.into()));
        let mut job = egui::text::LayoutJob::simple(info.title.clone(), bold, t.ink, ui.available_width() - WORDS_X);
        job.wrap.max_rows = 2;
        let title = ui.painter().layout_job(job);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), title.size().y), Sense::hover());
        self.box_picture(ui, Rect::from_min_size(r.min + vec2(0.0, 4.0), egui::Vec2::splat(PICTURE)), key, &info.title);
        ui.painter().galley(r.min + vec2(WORDS_X, 0.0), title, t.ink);
        box_title_actions(ui, r, info, act);
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(WORDS_X);
            let folder = info.folder_path.as_deref().and_then(short_folder).unwrap_or_else(|| info.folder.clone());
            crate::session_box::folder_row(ui, info, RichText::new(folder).size(SMALL).color(t.ink3));
        });
        rule(ui, t);
        let model = if info.model.is_empty() { "no model" } else { &info.model };
        if info.external {
            crate::workbench_info::fact(ui, t, "Model", model).on_hover_text("Set by the worker");
        } else {
            let resp = pick_row(ui, t, id("model"), "Model", model, !info.model.is_empty()).on_hover_text(format!("{}. Switching model resets the prompt cache", info.provider.name()));
            egui::Popup::menu(&resp).width(190.0).show(|ui| crate::session_box::provider_menu(ui, t, info, act));
        }
        if !info.efforts.is_empty() {
            let resp = pick_row(ui, t, id("effort"), "Effort", &info.effort, true);
            egui::Popup::menu(&resp).width(120.0).show(|ui| crate::session_box::effort_menu(ui, t, info, act));
        }
        if !info.external && !info.elsewhere {
            let shown = match info.fallbacks.as_slice() {
                [] => "None".to_string(),
                [(_, name)] => name.clone(),
                [(_, name), rest @ ..] => format!("{name}, +{}", rest.len()),
            };
            act.fallbacks |= pick_row(ui, t, id("fallbacks"), "Fallbacks", &shown, !info.fallbacks.is_empty()).on_hover_text("Models to move to when this one fails").clicked();
        }
        // The goal: a row like those until there is one.
        let goal_row = crate::session_box::takes_goal(info) && info.goal.trim().is_empty() && self.goal_edit.as_ref().is_none_or(|g| g.key != key);
        if goal_row {
            act.edit_start |= pick_row(ui, t, id("goal"), "Goal", "Set a goal", false).clicked();
        } else {
            self.info_goal(ui, t, key, info, act, true);
        }
        self.info_extras(ui, t, key, info, act, true);
        self.box_tasks(ui, t, key, TaskRows::Ruled);

        // Plugins' rows: in the sidebar when there is one. A hook already
        // shown in the title bar doesn't repeat here.
        let line = ui.cursor().top() + 10.5;
        let top = line + 10.5;
        let drawn = plugins::composer_corner(ui, self, &plugins::parts().hooks, ui.max_rect().x_range(), top);
        if drawn > 0.0 {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0 + drawn), Sense::hover());
            ui.painter().hline(r.x_range().expand(PAD), line, Stroke::new(1.0, t.line));
        }
        if !self.settings.session_info {
            ui.add_space(10.0);
            if foot_row(ui, t, id("more")) {
                self.settings.session_info = true;
                store::save_settings(&self.settings);
            }
        } else {
            ui.add_space(PAD);
        }
    }

    /// Its background tasks, when it has any, in a row that opens.
    pub(crate) fn box_tasks(&mut self, ui: &mut Ui, t: &Theme, key: &str, rows: TaskRows) {
        let Some(tasks) = self.sessions.get(key).map(|s| s.tasks.clone()) else { return };
        let sum = tasks.summary();
        if sum.total == 0 {
            if matches!(rows, TaskRows::Overview) {
                ui.add_space(12.0);
                crate::workbench_info::fact(ui, t, "Tasks", "None");
            }
            return;
        }
        match rows {
            TaskRows::Ruled => rule(ui, t),
            TaskRows::Compact | TaskRows::Overview => ui.add_space(12.0),
        }
        let count = if sum.running > 0 { format!("{} running of {}", sum.running, sum.total) } else { sum.total.to_string() };
        if crate::workbench_info::opens(ui, t, Id::unique(("bench-box-tasks", key)), None, "Tasks", &count) {
            if sum.running > 0 {
                // Running times and output keep moving.
                ui.ctx().request_repaint_after(Duration::from_millis(500));
            }
            ui.add_space(4.0);
            crate::session_box::tasks_list(ui, t, key, &tasks, &tasks.infos(), TASKS_H);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_hover_test::{Headless, click, conv_json, painted, rect_of};

    /// The widget has the room between the icons and the window's buttons,
    /// less dictation's box as far as that is out.
    #[test]
    fn title_widget_keeps_clear_of_inbox_updates_and_dictation() {
        for width in [crate::geometry::MIN[0], 880.0, 1280.0, 1920.0] {
            let bar = Rect::from_min_size(egui::pos2(17.0, 0.0), vec2(width, wb::TITLE_H));
            let inbox = nav_cell(bar.left(), wb::title_mid(bar), INBOX);
            let mut last = f32::INFINITY;
            for out in [0.0, 0.3, 1.0] {
                let (widget, update) = title_slots(bar, out);
                let widget = widget.unwrap();
                assert!(update.left() > inbox.right());
                assert!(widget.left() - TITLE_GAP - update.left() >= UPDATE_MIN - 0.01);
                assert!(bar.contains_rect(widget) && widget.right() < last, "moves over as the box comes out");
                assert_eq!(widget.y_range(), inbox.y_range(), "in line with the icons");
                last = widget.right();
            }
        }
        let bar = Rect::from_min_size(egui::Pos2::ZERO, vec2(560.0, wb::TITLE_H));
        assert!(title_slots(bar, 1.0).0.is_none());
    }

    /// Without the sidebar: the places, Settings and the temporary tab are
    /// in the title bar; a conversation has its box, clear of its transcript
    /// and message box, where the goal is set and the fallbacks open (in
    /// split view too, where the other pane leaves them alone).
    #[test]
    #[ignore]
    fn whole_app_without_its_sidebar() {
        let name = "top-bar";
        let dir = crate::temp_dir().join(format!("oak-{name}-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), r#"{"look": 1, "theme": "workbench", "top_bar": true, "tabs": ["top-a", "top-b"]}"#).unwrap();
        let convs = ["top-a", "top-b"].map(|id| conv_json(id, id, serde_json::json!([])));
        let (dir, mut h, mut app) = Headless::start(name, &convs);
        let settle = |h: &mut Headless, app: &mut App| (0..3).map(|_| h.events(app, vec![])).last().unwrap();
        let at = |h: &Headless, id: Id| h.ctx.read_response(id).map(|r| r.rect);
        let press = |h: &mut Headless, app: &mut App, at: egui::Pos2| {
            for e in click(at, egui::PointerButton::Primary) {
                h.events(app, vec![e]);
            }
            settle(h, app)
        };
        settle(&mut h, &mut app);
        assert!(at(&h, Id::unique(("bench-nav", "Home"))).is_none(), "no sidebar");
        let icon = |h: &Headless, name: &str| at(h, Id::unique(("bench-icon", name))).unwrap_or_else(|| panic!("no {name}")).center();
        for (name, place) in [("Conversations", Place::Conversations), ("Plugins", Place::Plugins), ("Home", Place::Home)] {
            let to = icon(&h, name);
            assert!(to.y < wb::TITLE_H);
            press(&mut h, &mut app, to);
            assert!(app.page == Page::Home && app.bench.place == place, "{name}");
        }
        let to = icon(&h, "settings");
        press(&mut h, &mut app, to);
        assert!(app.page == Page::Settings);
        press(&mut h, &mut app, to);
        assert!(app.page == Page::Home);

        // A widget page replaces the tab strip, not just the selected tab.
        app.go(Place::Widget("music".into()));
        let out = h.events(&mut app, vec![]);
        assert!(!painted(&out).iter().any(|(s, _)| s == "top-a" || s == "top-b"));

        // From the widget's page, Ctrl+T shows its New tab.
        app.go(Place::Widget("music".into()));
        let ctrl = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
        h.events(&mut app, vec![egui::Event::Key { key: egui::Key::T, physical_key: None, pressed: true, repeat: false, modifiers: ctrl }]);
        settle(&mut h, &mut app);
        assert!(app.page == Page::Chats && app.current_tab().is_some_and(crate::workbench_new::is_new));

        app.open("top-a".into());
        let out = settle(&mut h, &mut app);
        let r = app.session_boxes[0];
        let composer = at(&h, Id::unique("composer")).unwrap();
        assert!(r.left() < 20.0 && r.right() < composer.left(), "{r:?} {composer:?}");
        let set = rect_of(&painted(&out), "Set a goal").center();
        let out = press(&mut h, &mut app, set);
        let endless = rect_of(&painted(&out), "Endless");
        assert!(app.session_boxes[0].contains_rect(endless), "the box grew: {:?} {endless:?}", app.session_boxes[0]);
        assert!(app.goal_edit.as_ref().is_some_and(|g| g.key == "top-a"));
        // In the narrowest box, with every button.
        app.sessions["top-a"].conv.lock().unwrap().goal = "a goal".into();
        h.screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 800.0));
        settle(&mut h, &mut app);
        let (r, composer) = (app.session_boxes[0], at(&h, Id::unique("composer")).unwrap());
        assert!(r.right() < composer.left() - 4.0, "{r:?} {composer:?}");
        app.goal_edit = None;

        // The other pane is drawn too, with a message box of its own.
        h.screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(2400.0, 900.0));
        app.split_with("top-b", "top-a", crate::workbench_split::Side::Right);
        settle(&mut h, &mut app);
        let b = app.session_boxes[0];
        assert!(b.left() > 1100.0, "in the pane worked in: {b:?}");
        let row = at(&h, Id::unique(("bench-box", "fallbacks"))).unwrap().center();
        press(&mut h, &mut app, row);
        assert_eq!(app.fallback_edit.as_deref(), Some("top-b"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
