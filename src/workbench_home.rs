//! The Workbench look's Home (`workbench.rs`): the wallpaper across the
//! top, then the conversations pinned (six spots, two rows of three) and
//! the latest ones with a search, and right of them what the accounts have
//! left (a click opens their page, `App::bench_providers`), what is
//! scheduled and what became of it (`workbench_schedule.rs`).

use super::*;
use crate::home::ChatRow;
use crate::providers_view::{self, Shown};
use crate::widgets::state_dot;
use crate::workbench::{self as wb, Place, Seen};

/// The spots for pinned conversations.
pub(crate) const PINS: usize = 6;

/// Six independent slots. On disk, keep the old list-of-strings format:
/// an empty string is a skipped slot and trailing empty slots are omitted.
#[derive(Clone, Default, serde::Deserialize, serde::Serialize)]
#[serde(from = "Vec<String>", into = "Vec<String>")]
pub(crate) struct HomePins([String; PINS]);

impl From<Vec<String>> for HomePins {
    fn from(ids: Vec<String>) -> Self {
        let mut pins = Self::default();
        for (i, id) in ids.into_iter().take(PINS).enumerate() {
            if !id.is_empty() && !pins.contains(&id) {
                pins.0[i] = id;
            }
        }
        pins
    }
}

impl From<HomePins> for Vec<String> {
    fn from(pins: HomePins) -> Self {
        let mut ids = Vec::from(pins.0);
        ids.truncate(ids.iter().rposition(|id| !id.is_empty()).map_or(0, |i| i + 1));
        ids
    }
}

impl HomePins {
    fn at(&self, i: usize) -> Option<&str> {
        let id = &self.0[i];
        (!id.is_empty()).then_some(id.as_str())
    }

    pub(crate) fn ids(&self) -> impl Iterator<Item = &str> {
        (0..PINS).filter_map(|i| self.at(i))
    }

    fn slot_of(&self, id: &str) -> Option<usize> {
        (0..PINS).find(|&i| self.at(i) == Some(id))
    }

    pub(crate) fn contains(&self, id: &str) -> bool {
        self.slot_of(id).is_some()
    }

    pub(crate) fn free(&self) -> Option<usize> {
        self.0.iter().position(String::is_empty)
    }

    pub(crate) fn remove(&mut self, id: &str) -> bool {
        let Some(i) = self.slot_of(id) else { return false };
        self.0[i].clear();
        true
    }

    pub(crate) fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        for id in &mut self.0 {
            if !id.is_empty() && !keep(id) {
                id.clear();
            }
        }
    }

    /// Move a pin, swapping if necessary. A new pin can land on any slot
    /// as long as there's room; move the displaced pin to the nearest hole.
    pub(crate) fn put(&mut self, id: &str, slot: usize) -> bool {
        if let Some(from) = self.slot_of(id) {
            self.0.swap(from, slot);
        } else if let Some(free) = (0..PINS).filter(|&i| self.0[i].is_empty()).min_by_key(|&i| i.abs_diff(slot)) {
            self.0.swap(free, slot);
            self.0[slot] = id.to_string();
        } else {
            return false;
        }
        true
    }
}

/// The wallpaper's band, and how far up the page starts over its foot.
const HERO_H: f32 = 190.0;
const HERO_FOOT: f32 = 28.0;
const PIN_H: f32 = 64.0;
const ROW_H: f32 = 50.0;
const LINE_H: f32 = 46.0;
/// The conversations listed under Recents, and matches of its search.
const RECENTS: usize = 10;
const MATCHES: usize = 40;
/// The right column's width, and the narrowest page it fits beside.
const RIGHT_W: f32 = 320.0;
const TWO_COLUMNS: f32 = 860.0;

/// What a provider's accounts have used, in a line, and the bar under it
/// (the window closest to full).
fn usage_line(shown: &Shown) -> (String, Option<f32>) {
    let worst = |all: &mut dyn Iterator<Item = f32>| all.fold(None, |m: Option<f32>, v| Some(m.map_or(v, |m| m.max(v))));
    match shown {
        Shown::Limits(l) => {
            let text = l.iter().map(|s| format!("{} {}%", s.label, s.used.floor())).collect::<Vec<_>>().join("   ");
            (text, worst(&mut l.iter().map(|s| s.used)))
        }
        Shown::Pools(p) => {
            // One bar for all of them: the fullest pool, by name.
            let top = p.iter().filter_map(|p| p.limits.iter().map(|l| l.used).max_by(f32::total_cmp).map(|u| (p, u))).max_by(|a, b| a.1.total_cmp(&b.1));
            top.map_or((String::new(), None), |(p, u)| (format!("{} {}%", p.name, u.floor()), Some(u)))
        }
        Shown::Credits(left, spent, error) => (
            match (left, error) {
                (Some(l), _) => format!("{} left", openrouter::dollars(*l)),
                (None, Some(_)) => "credits unavailable".into(),
                (None, None) => format!("{} spent", openrouter::dollars(*spent)),
            },
            None,
        ),
        Shown::Spent(spent, _) => (format!("{} spent", openrouter::dollars(*spent)), None),
        Shown::Free => ("free".into(), None),
        Shown::Loading => ("loading…".into(), None),
        Shown::Note(n) => (n.to_string(), None),
    }
}

impl App {
    pub(crate) fn bench_home(&mut self, ui: &mut Ui, t: &Theme) {
        let page = ui.max_rect();
        let seen = self.seen(ui.ctx());
        ScrollArea::vertical().id_salt("bench-home").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let top = ui.max_rect().top();
            // The wallpaper, fading into the page at its foot.
            let hero = Rect::from_min_size(egui::pos2(page.left(), top), vec2(page.width(), HERO_H));
            ui.scope(|ui| {
                ui.shrink_clip_rect(hero);
                self.paint_wallpaper(ui, hero);
                let fade = Rect::from_min_max(egui::pos2(hero.left(), hero.bottom() - 110.0), hero.max + vec2(0.0, 1.0));
                providers_view::fade(ui.painter(), fade, t.bg);
                if self.settings.festive {
                    crate::workbench_festive::paint(ui, hero, 0.35);
                }
            });
            // What plugins draw on Home, over the wallpaper's band.
            ui.scope_builder(UiBuilder::new().max_rect(hero), |ui| {
                ui.shrink_clip_rect(hero);
                for h in &plugins::parts().hooks {
                    h.home_scene(ui, self);
                }
            });
            let body = page.shrink2(vec2(24.0, 0.0));
            let start = hero.bottom() - HERO_FOOT;
            let bottom = if body.width() >= TWO_COLUMNS {
                let right_w = RIGHT_W.min(body.width() * 0.34);
                let left = Rangef::new(body.left(), body.right() - right_w - 32.0);
                let right = Rangef::new(body.right() - right_w, body.right());
                self.home_left(ui, t, left, start, &seen).max(self.home_right(ui, t, right, start, &seen))
            } else {
                let y = self.home_left(ui, t, body.x_range(), start, &seen);
                self.home_right(ui, t, body.x_range(), y + 28.0, &seen)
            };
            ui.set_min_height(bottom + 28.0 - top);
        });
    }

    /// Pinned and Recents, across `x` from `y`; gives where they end.
    fn home_left(&mut self, ui: &mut Ui, t: &Theme, x: Rangef, y: f32, seen: &Seen) -> f32 {
        let mut open = None;
        let mut y = y;
        wb::bold(ui, egui::pos2(x.min, y + 10.0), "Pinned", 17.0, x.span(), t.ink);
        y += 30.0;
        let row_of = |id: &str| seen.rows.iter().chain(&seen.external_pins).find(|r| r.id == id);
        let mut pins = self.settings.pins.clone();
        let cols = if x.span() >= 560.0 { 3 } else { 2 };
        let gap = 8.0;
        let w = (x.span() - gap * (cols - 1) as f32) / cols as f32;
        let spot = |i: usize| Rect::from_min_size(egui::pos2(x.min + (i % cols) as f32 * (w + gap), y + (i / cols) as f32 * (PIN_H + gap)), vec2(w, PIN_H));
        // Preview the exact slot under the pointer. Only a release changes
        // what's saved; moving away or cancelling puts the cards back.
        let grid = Rect::from_min_max(spot(0).min, spot(PINS - 1).max).expand(gap / 2.0).intersect(ui.clip_rect());
        let mut held = None;
        if let Some((id, at, let_go)) = self.carried(ui, grid)
            && row_of(&id).is_some_and(|r| r.renamable)
            && let Some(i) = (0..PINS).find(|&i| spot(i).expand(gap / 2.0).contains(at))
            && pins.put(&id, i)
        {
            if let_go {
                self.settings.pins = pins.clone();
                store::save_settings(&self.settings);
            } else {
                held = Some(i);
            }
        }
        let first_free = pins.free();
        for i in 0..PINS {
            let r = spot(i);
            match pins.at(i).and_then(row_of) {
                Some(row) => {
                    let clicked = self.pin_card(ui, t, r, row);
                    if held == Some(i) {
                        ui.painter().rect(r, wb::R, t.accent.gamma_multiply(0.10), Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
                    }
                    if clicked {
                        open = Some(row.id.clone());
                    }
                }
                None => self.empty_pin(ui, t, r, i, first_free == Some(i), seen),
            }
        }
        y += PINS.div_ceil(cols) as f32 * (PIN_H + gap) + 20.0;

        // Recents, with its search at the heading's right.
        wb::bold(ui, egui::pos2(x.min, y + 14.0), "Recents", 17.0, x.span(), t.ink);
        let field = Rect::from_min_max(egui::pos2((x.max - 260.0).max(x.min + 110.0), y), egui::pos2(x.max, y + 28.0));
        let enter = home::search_field_as(ui, t, field, &mut self.bench.home_filter, "bench-home-search", "Search conversations");
        y += 38.0;
        let words: Vec<String> = self.bench.home_filter.split_whitespace().map(str::to_lowercase).collect();
        let most = if words.is_empty() { RECENTS } else { MATCHES };
        let all: Vec<&ChatRow> = seen.rows.iter().filter(|r| r.renamable && home::row_matches(r, &words)).collect();
        let list = &all[..all.len().min(most)];
        if enter && !words.is_empty()
            && let Some(first) = list.first()
        {
            open = Some(first.id.clone());
        }
        if list.is_empty() {
            let r = Rect::from_x_y_ranges(x, y..=y + ROW_H);
            wb::frame(ui.painter(), t, r);
            let note = if words.is_empty() { "No conversations yet" } else { "No matching conversations" };
            wb::text(ui, egui::pos2(r.left() + 14.0, r.center().y), note, 13.5, r.width() - 28.0, t.ink3);
            y = r.bottom();
        } else {
            let r = Rect::from_x_y_ranges(x, y..=y + ROW_H * list.len() as f32);
            wb::frame(ui.painter(), t, r);
            for (i, row) in list.iter().enumerate() {
                let at = Rect::from_x_y_ranges(x, r.top() + i as f32 * ROW_H..=r.top() + (i + 1) as f32 * ROW_H);
                if self.recent_row(ui, t, at, row, i == 0, i + 1 == list.len()) {
                    open = Some(row.id.clone());
                }
            }
            y = r.bottom();
        }
        if all.len() > list.len() {
            y += 24.0;
            if wb::link(ui, t, egui::pos2(x.max, y), &format!("All {} conversations", all.len())) {
                self.home_list = home::LOCAL_TAB.into();
                self.chat_filter = self.bench.home_filter.clone();
                self.go(Place::Conversations);
            }
        }
        if let Some(id) = open {
            self.open(id);
        }
        y
    }

    /// A pinned conversation's box: its picture, title and folder.
    fn pin_card(&mut self, ui: &mut Ui, t: &Theme, r: Rect, row: &ChatRow) -> bool {
        let resp = ui.interact(r, Id::unique(("bench-pin", &row.id)), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::PointingHand);
        self.carry_from(&resp, &row.id, &row.title);
        let lit = resp.hovered();
        ui.painter().rect(r, wb::R, if lit { wb::hover() } else { t.bg }, Stroke::new(1.0, if lit { t.ink4 } else { t.line }), egui::StrokeKind::Inside);
        let pic = Rect::from_center_size(egui::pos2(r.left() + 25.0, r.center().y), vec2(18.0, 18.0));
        wb::paint_sprite(ui.painter(), pic, row);
        let x = pic.right() + 12.0;
        let mut right = r.right() - 12.0;
        if row.busy || row.paused {
            state_dot(ui.painter(), t, egui::pos2(right - 4.0, r.center().y - 10.0), row.paused);
            right -= 16.0;
        }
        wb::bold(ui, egui::pos2(x, r.center().y - 10.0), &row.title, 14.5, right - x, t.ink);
        wb::text(ui, egui::pos2(x, r.center().y + 11.0), &row.folder, 12.5, r.right() - 12.0 - x, t.ink3);
        resp.context_menu(|ui| _ = self.conversation_menu(ui, &row.id));
        let clicked = resp.clicked();
        resp.on_hover_text(format!("{}\n{}\n{}", row.title, row.folder_path, row.model));
        clicked
    }

    /// A free spot offers the latest conversations to pin; the first has a hint.
    fn empty_pin(&mut self, ui: &mut Ui, t: &Theme, r: Rect, i: usize, first: bool, seen: &Seen) {
        let resp = ui.interact(r, Id::unique(("bench-pin-free", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let lit = resp.hovered();
        let line = Stroke::new(1.0, if lit { t.ink4 } else { t.line.gamma_multiply(0.75) });
        let q = r.shrink(0.5);
        ui.painter().extend(egui::Shape::dashed_line(&[q.left_top(), q.right_top(), q.right_bottom(), q.left_bottom(), q.left_top()], line, 4.0, 4.0));
        let ink = if lit { t.ink } else { t.ink3 };
        if first {
            wb::text(ui, egui::pos2(r.left() + 23.0, r.center().y), "+", 18.0, 20.0, ink);
            wb::text(ui, egui::pos2(r.left() + 53.0, r.center().y), "Pin a conversation, or drag one here", 13.5, r.width() - 60.0, ink);
        } else {
            wb::icon(ui.painter(), r.center(), wb::glyph::ADD, 14.0, ink);
        }
        let pick = egui::Popup::menu(&resp).width(r.width().max(260.0)).show(|ui| {
            let mut pick = None;
            let mut any = false;
            for row in seen.rows.iter().filter(|c| c.renamable && !self.settings.pins.contains(&c.id)).take(12) {
                any = true;
                let title = clip_width(ui, &row.title, &FontId::proportional(13.5), 300.0);
                if ui.button(title).on_hover_text(&row.folder).clicked() {
                    pick = Some(row.id.clone());
                }
            }
            if !any {
                caption(ui, "No conversations to pin", t.ink3);
            }
            pick
        });
        if let Some(id) = pick.and_then(|p| p.inner)
            && self.settings.pins.put(&id, i)
        {
            store::save_settings(&self.settings);
        }
    }

    /// A row of Recents: picture, title with the folder, model and kind
    /// under it, and when it was last at work.
    fn recent_row(&mut self, ui: &mut Ui, t: &Theme, r: Rect, row: &ChatRow, first: bool, last: bool) -> bool {
        let resp = wb::joined_row(ui, t, Id::unique(("bench-recent", &row.id)), r, first, last).interact(Sense::click_and_drag());
        self.carry_from(&resp, &row.id, &row.title);
        let pic = Rect::from_center_size(egui::pos2(r.left() + 25.0, r.center().y), vec2(18.0, 18.0));
        wb::paint_sprite(ui.painter(), pic, row);
        let y = r.center().y;
        let time = wb::text_right(ui, egui::pos2(r.right() - 14.0, y - 9.0), &wb::short_ago(row.at), 12.5, t.ink3);
        let state = match () {
            _ if row.paused => Some(("Paused", t.ink3)),
            _ if row.busy => Some(("Working", t.accent)),
            _ => None,
        };
        let state_left = state.map_or(r.right() - 14.0, |(s, c)| wb::text_right(ui, egui::pos2(r.right() - 14.0, y + 10.0), s, 12.0, c).left());
        let x = pic.right() + 14.0;
        wb::text(ui, egui::pos2(x, y - 9.0), &row.title, 14.5, time.left() - 14.0 - x, t.ink);
        // The folder, and the model after it where they both fit.
        let folder = wb::text(ui, egui::pos2(x, y + 10.0), &row.folder, 12.5, (state_left - 14.0 - x) * 0.6, t.ink3);
        let at = folder.right() + 14.0;
        wb::text(ui, egui::pos2(at, y + 10.0), &row.model, 12.5, state_left - 14.0 - at, t.ink4);
        resp.context_menu(|ui| _ = self.conversation_menu(ui, &row.id));
        let clicked = resp.clicked();
        resp.on_hover_text(format!("{}\n{}\n{}", row.title, row.folder_path, row.model));
        clicked
    }

    /// Usage, then Schedule and its Activity (`workbench_schedule.rs`),
    /// across `x` from `y`.
    fn home_right(&mut self, ui: &mut Ui, t: &Theme, x: Rangef, y: f32, seen: &Seen) -> f32 {
        let mut y = self.home_computers(ui, t, x, y);
        // Usage: each provider with accounts, a row.
        wb::bold(ui, egui::pos2(x.min, y + 10.0), "Usage", 17.0, x.span() - 70.0, t.ink);
        if wb::link(ui, t, egui::pos2(x.max, y + 10.0), "Charts") {
            self.page = Page::Usage;
        }
        y += 30.0;
        let providers: Vec<(api::Provider, usize)> = api::Provider::ALL.into_iter().map(|p| (p, providers_view::account_count(p))).filter(|(_, n)| *n > 0).collect();
        let n = providers.len().max(1);
        let r = Rect::from_x_y_ranges(x, y..=y + LINE_H * n as f32);
        wb::frame(ui.painter(), t, r);
        if providers.is_empty() {
            if wb::joined_row(ui, t, Id::unique("bench-no-accounts"), r, true, true).clicked() {
                self.bench.place = Place::Providers;
            }
            wb::text(ui, egui::pos2(r.left() + 14.0, r.center().y), "Add an account", 13.5, r.width() - 28.0, t.ink2);
        }
        for (i, (p, count)) in providers.iter().enumerate() {
            let at = Rect::from_x_y_ranges(x, r.top() + i as f32 * LINE_H..=r.top() + (i + 1) as f32 * LINE_H);
            let resp = wb::joined_row(ui, t, Id::unique(("bench-provider", p.id())), at, i == 0, i + 1 == n);
            let logo = Rect::from_center_size(egui::pos2(at.left() + 22.0, at.center().y), vec2(16.0, 16.0));
            providers_view::paint_logo(ui, *p, logo);
            let (line, used) = usage_line(&providers_view::shown(*p));
            let ty = if used.is_some() { at.center().y - 5.0 } else { at.center().y };
            let right = wb::text_right(ui, egui::pos2(at.right() - 14.0, ty), &line, 12.5, if used.is_some_and(|u| u >= 90.0) { t.error } else { t.ink3 });
            let left = logo.right() + 12.0;
            let name = wb::text(ui, egui::pos2(left, ty), p.name(), 14.0, right.left() - 10.0 - left, t.ink);
            if *count > 1 && name.right() + 24.0 < right.left() {
                wb::text(ui, egui::pos2(name.right() + 7.0, ty), &format!("×{count}"), 12.0, 24.0, t.ink4);
            }
            if let Some(u) = used {
                let bar = Rect::from_min_max(egui::pos2(left, at.center().y + 9.0), egui::pos2(at.right() - 14.0, at.center().y + 12.0));
                ui.painter().rect_filled(bar, 1.5, t.panel2);
                let fill = Rect::from_min_size(bar.min, vec2(bar.width() * (u / 100.0).clamp(0.0, 1.0), bar.height()));
                ui.painter().rect_filled(fill, 1.5, if u >= 90.0 { t.error } else { t.accent });
            }
            if resp.on_hover_text("Its accounts").clicked() {
                if !self.providers_open.contains(p) {
                    self.providers_open.push(*p);
                }
                self.bench.place = Place::Providers;
            }
        }
        y = r.bottom() + 26.0;

        self.home_schedule(ui, t, x, y, seen)
    }

    /// The accounts, each provider's under it (`account_column`), a page
    /// under Home.
    pub(crate) fn bench_providers(&mut self, ui: &mut Ui, t: &Theme) {
        let area = ui.max_rect();
        let (body, back) = wb::page_head(ui, t, area, 680.0, Some("Home"), "Providers");
        if back {
            self.bench.place = Place::Home;
        }
        let col = Rect::from_min_max(body.min + vec2(0.0, 8.0), egui::pos2(body.right() + 8.0, body.bottom() - 20.0));
        ui.scope_builder(UiBuilder::new().max_rect(col), |ui| self.account_column(ui, t));
    }
}

use crate::widgets::clip_width;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_pin_slots_survive_moves_and_settings_round_trips() {
        let mut pins: HomePins = serde_json::from_str(r#"["a","b"]"#).unwrap();
        assert_eq!(pins.free(), Some(2));
        assert!(pins.put("c", 5));
        assert!(pins.put("b", 5)); // swap two occupied slots
        assert!(pins.put("a", 3)); // leave the first slot empty
        assert!(pins.put("d", 3)); // displace a pin without losing it
        assert_eq!(pins.at(3), Some("d"));
        assert_eq!(pins.at(2), Some("a"));
        assert!(pins.remove("c"));
        assert_eq!(pins.free(), Some(0));
        let json = serde_json::to_string(&pins).unwrap();
        assert_eq!(json, r#"["","","a","d","","b"]"#);
        let mut pins: HomePins = serde_json::from_str(&json).unwrap();
        assert_eq!(pins.at(5), Some("b"));
        for (id, slot) in [("e", 0), ("f", 1), ("g", 4)] {
            assert!(pins.put(id, slot));
        }
        assert!(!pins.put("h", 5)); // don't silently unpin anything
        assert!(pins.put("b", 0)); // moving inside a full grid still works
        assert_eq!(pins.at(0), Some("b"));
        assert_eq!(pins.at(5), Some("e"));
    }
}
