//! Split view in the Workbench look (`workbench.rs`), and the dragging that
//! makes it. A conversation is picked up by its row in the sidebar or on
//! Home, its pin, its tab or its pane's heading (`App::carry_from`), and
//! whatever it can be let go on looks for it (`App::carried`): the page, by
//! the side it is to go on, Home's pins, the sidebar's folders.
//!
//! A split is columns of panes (`store::SplitView`), each pane a
//! conversation with a tab of its own. It shows while any of its tabs does.
//! The one worked in is the one shown (`App::screen`), so everything about
//! "the conversation shown" is about that pane; the others are drawn as a
//! side chat is (`App::pane_contents`). A click in one makes it the one
//! worked in, once the click is over (`App::enter_pane`).

use super::*;
use crate::store::{SplitColumn, SplitPane, SplitView};
use crate::workbench as wb;
use egui::text_edit::TextEditState;

/// A pane's heading.
const HEAD_H: f32 = 32.0;
/// No pane is made smaller than this.
const MIN: egui::Vec2 = vec2(300.0, 230.0);

/// The side of a pane that a conversation goes on.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Side {
    Left,
    Right,
    Up,
    Down,
}

/// A conversation being dragged.
pub(crate) struct Carry {
    pub(crate) id: String,
    title: String,
}

/// What the panes that aren't worked in keep: the hint over their message
/// box, and the queued message being edited there.
type Aside = (Option<String>, Option<Editing>);

/// The drag and the panes' state (`workbench::State`).
#[derive(Default)]
pub(crate) struct Panes {
    pub(crate) carry: Option<Carry>,
    aside: HashMap<String, Aside>,
    /// The pane pressed, worked in once the pointer is let go.
    pressed: Option<String>,
    /// A pane that isn't worked in is being drawn.
    pub(crate) drawing: bool,
}

/// `shares` with room for one more, as large as the rest are on average.
fn make_room(shares: &mut [&mut f32]) -> f32 {
    let n = shares.len() as f32;
    shares.iter_mut().for_each(|s| **s *= n / (n + 1.0));
    1.0 / (n + 1.0)
}

impl SplitView {
    pub(crate) fn has(&self, id: &str) -> bool {
        self.ids().any(|c| c == id)
    }

    pub(crate) fn ids(&self) -> impl Iterator<Item = &str> {
        self.columns.iter().flat_map(|c| c.panes.iter().map(|p| p.conv.as_str()))
    }

    /// Takes the panes `gone` says out; the others share their room.
    fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        for c in &mut self.columns {
            c.panes.retain(|p| keep(&p.conv));
            let all: f32 = c.panes.iter().map(|p| p.share).sum();
            c.panes.iter_mut().for_each(|p| p.share /= all);
        }
        self.columns.retain(|c| !c.panes.is_empty());
        let all: f32 = self.columns.iter().map(|c| c.share).sum();
        self.columns.iter_mut().for_each(|c| c.share /= all);
    }

    /// Puts `id` on `side` of `beside`, out of where it was.
    fn put(&mut self, id: &str, beside: &str, side: Side) {
        if id == beside || !self.has(beside) {
            return;
        }
        self.retain(|c| c != id);
        let Some((c, r)) = self.columns.iter().enumerate().find_map(|(c, col)| Some((c, col.panes.iter().position(|p| p.conv == beside)?))) else { return };
        let after = matches!(side, Side::Right | Side::Down) as usize;
        if matches!(side, Side::Left | Side::Right) {
            let share = make_room(&mut self.columns.iter_mut().map(|c| &mut c.share).collect::<Vec<_>>());
            self.columns.insert(c + after, SplitColumn { share, panes: vec![SplitPane { conv: id.into(), share: 1.0 }] });
        } else {
            let panes = &mut self.columns[c].panes;
            let share = make_room(&mut panes.iter_mut().map(|p| &mut p.share).collect::<Vec<_>>());
            panes.insert(r + after, SplitPane { conv: id.into(), share });
        }
    }

    /// Where each pane is in `area`.
    fn rects(&self, area: Rect) -> Vec<(String, Rect)> {
        let mut out = vec![];
        let mut x = area.left();
        for (i, c) in self.columns.iter().enumerate() {
            let right = if i + 1 == self.columns.len() { area.right() } else { (x + c.share * area.width()).round() };
            let mut y = area.top();
            for (j, p) in c.panes.iter().enumerate() {
                let bottom = if j + 1 == c.panes.len() { area.bottom() } else { (y + p.share * area.height()).round() };
                out.push((p.conv.clone(), Rect::from_min_max(egui::pos2(x, y), egui::pos2(right, bottom))));
                y = bottom;
            }
            x = right;
        }
        out
    }
}

/// The side of `r` that `at` is nearest to, a stack only from its top and
/// bottom quarters; and the half there. None where a half is too small.
fn side_at(r: Rect, at: egui::Pos2) -> Option<(Side, Rect)> {
    let (fx, fy) = ((at.x - r.left()) / r.width(), (at.y - r.top()) / r.height());
    let (near_x, near_y) = (fx.min(1.0 - fx), fy.min(1.0 - fy));
    let (wide, tall) = (r.width() / 2.0 >= MIN.x, r.height() / 2.0 >= MIN.y);
    let stack = tall && near_y < 0.25 && near_y < near_x || !wide;
    if stack && !tall {
        return None;
    }
    let c = r.center();
    Some(match stack {
        true if fy < 0.5 => (Side::Up, Rect::from_min_max(r.min, egui::pos2(r.right(), c.y))),
        true => (Side::Down, Rect::from_min_max(egui::pos2(r.left(), c.y), r.max)),
        false if fx < 0.5 => (Side::Left, Rect::from_min_max(r.min, egui::pos2(c.x, r.bottom()))),
        false => (Side::Right, Rect::from_min_max(egui::pos2(c.x, r.top()), r.max)),
    })
}

impl App {
    // ------------------------------------------------------------ dragging

    /// Picks conversation `id` up when `resp` (which senses drags) starts
    /// being dragged.
    pub(crate) fn carry_from(&mut self, resp: &egui::Response, id: &str, title: &str) {
        if resp.drag_started() {
            self.carry(id, title);
        }
    }

    pub(crate) fn carry(&mut self, id: &str, title: &str) {
        if self.sessions.contains_key(id) {
            self.bench.panes.carry = Some(Carry { id: id.into(), title: title.into() });
        }
    }

    /// The conversation held over `area`, where, and whether it was let go
    /// there this frame.
    pub(crate) fn carried(&self, ui: &Ui, area: Rect) -> Option<(String, egui::Pos2, bool)> {
        let c = self.bench.panes.carry.as_ref()?;
        let (at, let_go) = ui.input(|i| (i.pointer.interact_pos(), i.pointer.primary_released()));
        at.filter(|p| area.contains(*p)).map(|p| (c.id.clone(), p, let_go))
    }

    /// The conversation's name at the pointer; and the end of the drag. Last
    /// in a frame, when what it can be let go on was drawn.
    pub(crate) fn carry_end(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(c) = &self.bench.panes.carry else { return };
        let (at, down, esc) = ctx.input_mut(|i| (i.pointer.interact_pos(), i.pointer.primary_down(), i.consume_key(Modifiers::NONE, Key::Escape)));
        let (Some(at), true, false) = (at, down, esc) else {
            self.bench.panes.carry = None;
            self.tab_drag = None;
            ctx.request_repaint();
            return;
        };
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("bench-carry")));
        let font = FontId::proportional(13.5);
        let g = p.layout_no_wrap(c.title.chars().take(48).collect(), font, t.ink);
        let r = Rect::from_min_size(at + vec2(12.0, 10.0), g.size() + vec2(20.0, 12.0));
        p.rect(r, wb::R, wb::selected(), Stroke::new(1.0, t.ink4), egui::StrokeKind::Inside);
        p.galley(r.min + vec2(10.0, 6.0), g, t.ink);
    }

    // --------------------------------------------------------------- splits

    /// The split shown: the one with the conversation shown in it.
    pub(crate) fn shown_view(&self) -> Option<&SplitView> {
        let Screen::Chat(id) = &self.screen else { return None };
        if !wb::on() || self.page != Page::Chats {
            return None;
        }
        self.settings.split_views.iter().find(|v| v.has(id))
    }

    /// Conversations whose tab closed leave their split; one alone isn't one.
    pub(crate) fn tidy_splits(&mut self) {
        let tabs = &self.settings.tabs;
        for v in self.settings.split_views.iter_mut().filter(|v| v.ids().any(|id| !tabs.iter().any(|t| t == id))) {
            v.retain(|id| tabs.iter().any(|t| t == id));
        }
        self.settings.split_views.retain(|v| v.ids().nth(1).is_some());
        self.bench.panes.aside.retain(|id, _| tabs.contains(id));
    }

    /// Shows conversation `id` on `side` of `beside`, with a tab beside its
    /// tab when it has none, and works in it.
    pub(crate) fn split_with(&mut self, id: &str, beside: &str, side: Side) {
        if id == beside || !self.sessions.contains_key(id) || !self.sessions.contains_key(beside) {
            return;
        }
        let views = &mut self.settings.split_views;
        for v in views.iter_mut().filter(|v| !v.has(beside)) {
            v.retain(|c| c != id);
        }
        if !views.iter().any(|v| v.has(beside)) {
            views.push(SplitView { columns: vec![SplitColumn { share: 1.0, panes: vec![SplitPane { conv: beside.into(), share: 1.0 }] }] });
        }
        if let Some(v) = views.iter_mut().find(|v| v.has(beside)) {
            v.put(id, beside, side);
        }
        for (id, near) in [(beside, None), (id, Some(beside))] {
            if !self.settings.tabs.iter().any(|t| t == id) {
                let at = self.settings.tabs.iter().position(|t| Some(t.as_str()) == near).map_or(self.settings.tabs.len(), |i| i + 1);
                self.settings.tabs.insert(at, id.into());
            }
        }
        self.tidy_splits();
        store::save_settings(&self.settings);
        self.open(id.into());
    }

    /// Takes `id` out of its split; its tab stays. When it is the one shown,
    /// another of the split is.
    pub(crate) fn leave_split(&mut self, id: &str) {
        let Some(v) = self.settings.split_views.iter_mut().find(|v| v.has(id)) else { return };
        let other = v.ids().find(|c| *c != id).map(str::to_string);
        v.retain(|c| c != id);
        self.tidy_splits();
        store::save_settings(&self.settings);
        if matches!(&self.screen, Screen::Chat(shown) if shown == id)
            && let Some(other) = other
        {
            self.open(other);
        }
    }

    /// Works in pane `id` of the split shown: its draft, cursor, hint and
    /// edit become the message box's, and those there go to their pane.
    fn enter_pane(&mut self, ctx: &egui::Context, id: &str) {
        let Screen::Chat(from) = &self.screen else { return };
        let from = from.clone();
        if from == id || !self.shown_view().is_some_and(|v| v.has(id)) {
            return;
        }
        let (main, there, here) = (Id::unique("composer"), Id::unique(("side-composer", id)), Id::unique(("side-composer", from.as_str())));
        let (a, b) = (TextEditState::load(ctx, main), TextEditState::load(ctx, there));
        if let Some(a) = a {
            a.store(ctx, here);
        }
        b.unwrap_or_default().store(ctx, main);
        if ctx.memory(|m| m.has_focus(there)) {
            ctx.memory_mut(|m| m.request_focus(main));
        }
        let aside = (self.hint.take(), self.editing.take());
        self.screen = Screen::Chat(id.into());
        self.switch_draft();
        self.bench.panes.aside.insert(from, aside);
        (self.hint, self.editing) = self.bench.panes.aside.remove(id).unwrap_or_default();
        ctx.request_repaint();
    }

    /// The split shown in `area`: the headings, the panes that aren't worked
    /// in, and the lines between them, dragged to size them. Gives where the
    /// one worked in goes.
    pub(crate) fn split_panes(&mut self, ui: &mut Ui, t: &Theme, area: Rect) -> Option<Rect> {
        let rects = self.shown_view()?.rects(area);
        let Screen::Chat(shown) = &self.screen else { return None };
        let shown = shown.clone();
        find::keyboard_target(ui.ctx(), Some(shown.clone()));
        let pressed = ui.input(|i| i.pointer.any_pressed());
        let mut main = None;
        for (id, r) in &rects {
            if pressed && ui.rect_contains_pointer(*r) {
                self.bench.panes.pressed = Some(id.clone());
            }
            let on = *id == shown;
            let head = Rect::from_min_max(r.min, egui::pos2(r.right(), r.top() + HEAD_H));
            self.pane_head(ui, t, head, id, on);
            let body = Rect::from_min_max(egui::pos2(r.left() + (r.left() > area.left()) as u8 as f32, head.bottom()), r.max);
            if on {
                main = Some(body);
                continue;
            }
            // (Its parts keep the ids they have when it is worked in.)
            self.bench.salt = id.clone();
            self.bench.panes.drawing = true;
            let aside = self.bench.panes.aside.remove(id).unwrap_or_default();
            let kept = std::mem::replace(&mut self.side_hint, aside.0);
            let kept = (kept, std::mem::replace(&mut self.side_editing, aside.1), std::mem::take(&mut self.side_deleting), std::mem::take(&mut self.side_focus));
            ui.scope_builder(UiBuilder::new().max_rect(body).id_salt(("split", id)), |ui| {
                ui.shrink_clip_rect(body);
                self.pane_contents(ui, t, id);
            });
            let aside = (std::mem::replace(&mut self.side_hint, kept.0), std::mem::replace(&mut self.side_editing, kept.1));
            (self.side_deleting, self.side_focus) = (kept.2, kept.3);
            self.bench.panes.aside.insert(id.clone(), aside);
            self.bench.panes.drawing = false;
        }
        self.bench.salt = shown.clone();
        self.split_edges(ui, t, area, &rects);
        main
    }

    /// Works in the pane pressed, when every pane was drawn: once the click
    /// is over, so that what was clicked got it.
    pub(crate) fn split_end(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.pointer.any_down())
            && let Some(id) = self.bench.panes.pressed.take()
        {
            self.enter_pane(ctx, &id);
        }
    }

    /// A pane's heading: whose it is, dragged to put it elsewhere, and its X.
    fn pane_head(&mut self, ui: &mut Ui, t: &Theme, r: Rect, id: &str, on: bool) {
        let p = ui.painter().clone();
        p.rect_filled(r, 0.0, if on { t.bg } else { wb::band() });
        p.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, t.line));
        let (title, paused, busy, _) = self.tab_look(id);
        let x = Rect::from_center_size(egui::pos2(r.right() - 18.0, r.center().y), vec2(24.0, 24.0));
        let name = Rect::from_min_max(r.min, egui::pos2(x.left() - 4.0, r.bottom()));
        let resp = ui.interact(name, Id::unique(("split-head", id)), Sense::click_and_drag());
        let mut left = r.left() + 14.0;
        if busy || paused {
            crate::widgets::state_dot(&p, t, egui::pos2(left + 3.0, r.center().y), paused);
            left += 12.0;
        }
        wb::text(ui, egui::pos2(left, r.center().y), &title, 13.0, name.right() - left, if on || resp.hovered() { t.ink } else { t.ink3 });
        self.carry_from(&resp, id, &title);
        resp.on_hover_text("Drag to move it to another side");
        if wb::icon_btn(ui, t, x, &format!("split-x-{id}"), wb::glyph::CLOSE, false, "Close this pane. Its tab stays") {
            self.leave_split(id);
        }
    }

    /// The lines between the panes, each dragged to size what is on its
    /// sides.
    fn split_edges(&mut self, ui: &mut Ui, t: &Theme, area: Rect, rects: &[(String, Rect)]) {
        let Screen::Chat(shown) = &self.screen else { return };
        let Some(v) = self.settings.split_views.iter_mut().find(|v| v.has(shown)) else { return };
        let mut save = false;
        let mut edge = |ui: &mut Ui, id: Id, line: Rect, down: bool| {
            let (axis, icon) = if down { (1, egui::CursorIcon::ResizeVertical) } else { (0, egui::CursorIcon::ResizeHorizontal) };
            let mut grab = line;
            grab.min[axis] -= 3.0;
            grab.max[axis] += 3.0;
            let resp = ui.interact(grab, id, Sense::drag()).on_hover_cursor(icon);
            let lit = resp.hovered() || resp.dragged();
            ui.painter().line_segment([line.min, line.max], if lit { Stroke::new(2.0, t.accent.gamma_multiply(0.7)) } else { Stroke::new(1.0, t.line) });
            save |= resp.drag_stopped();
            resp.interact_pointer_pos().filter(|_| resp.dragged()).map(|p| p[axis])
        };
        let mut n = 0;
        for c in 0..v.columns.len() {
            let first = rects[n].1;
            if c > 0 && let Some(x) = edge(ui, Id::unique(("split-edge", c)), Rect::from_x_y_ranges(first.left()..=first.left(), area.y_range()), false) {
                let left = rects[n - 1].1.left();
                let both = v.columns[c - 1].share + v.columns[c].share;
                let least = (MIN.x / area.width()).min(both / 2.0);
                v.columns[c - 1].share = ((x - left) / area.width()).clamp(least, both - least);
                v.columns[c].share = both - v.columns[c - 1].share;
            }
            for r in 0..v.columns[c].panes.len() {
                let at = rects[n].1;
                if r > 0 && let Some(y) = edge(ui, Id::unique(("split-edge", c, r)), Rect::from_x_y_ranges(at.x_range(), at.top()..=at.top()), true) {
                    let panes = &mut v.columns[c].panes;
                    let both = panes[r - 1].share + panes[r].share;
                    let least = (MIN.y / area.height()).min(both / 2.0);
                    panes[r - 1].share = ((y - rects[n - 1].1.top()) / area.height()).clamp(least, both - least);
                    panes[r].share = both - panes[r - 1].share;
                }
                n += 1;
            }
        }
        if save {
            store::save_settings(&self.settings);
        }
    }

    /// A conversation held over the page: what it would take is lit, and
    /// letting go puts it there.
    pub(crate) fn split_drop(&mut self, ui: &Ui, t: &Theme, area: Rect) {
        let Some((id, at, let_go)) = self.carried(ui, area) else { return };
        let shown = match &self.screen {
            Screen::Chat(shown) if self.sessions.contains_key(shown) => Some(shown.clone()),
            _ => None,
        };
        let panes = self.shown_view().map(|v| v.rects(area)).or_else(|| shown.map(|s| vec![(s, area)])).unwrap_or_default();
        // (Beside what isn't Oak's own conversation nothing goes: it opens.)
        let (to, r) = match panes.iter().find(|p| p.1.contains(at)) {
            Some((pane, _)) if *pane == id => return,
            Some((pane, r)) => match side_at(*r, at) {
                Some((side, half)) => (Some((pane.clone(), side)), half),
                None => return,
            },
            None => (None, area),
        };
        let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("split-drop")));
        p.rect(r.shrink(6.0), wb::R, t.accent.gamma_multiply(0.12), Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
        if let_go {
            match to {
                Some((pane, side)) => self.split_with(&id, &pane, side),
                None => self.open(id),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_hover_test::{Headless, conv_json, key};

    #[test]
    fn panes_go_where_they_are_put() {
        let mut v = SplitView { columns: vec![SplitColumn { share: 1.0, panes: vec![SplitPane { conv: "a".into(), share: 1.0 }] }] };
        v.put("b", "a", Side::Right);
        v.put("c", "a", Side::Left);
        assert_eq!(v.ids().collect::<Vec<_>>(), ["c", "a", "b"]);
        assert!(v.columns.iter().all(|c| (c.share - 1.0 / 3.0).abs() < 1e-5), "evenly");
        v.put("d", "b", Side::Down);
        // Moved: out of its column, over b.
        v.put("c", "b", Side::Up);
        assert_eq!(v.columns.iter().map(|c| c.panes.iter().map(|p| p.conv.as_str()).collect()).collect::<Vec<Vec<_>>>(), [vec!["a"], vec!["c", "b", "d"]]);
        v.put("a", "a", Side::Up);
        let area = Rect::from_min_size(egui::pos2(100.0, 50.0), vec2(900.0, 600.0));
        let rects = v.rects(area);
        assert_eq!((rects[0].1, rects[3].1.max), (Rect::from_min_size(area.min, vec2(450.0, 600.0)), area.max));
        v.retain(|c| c != "a");
        assert_eq!((v.columns.len(), v.columns[0].share), (1, 1.0));
        // Which side a place is on, and none where it gets too small.
        let side = |x, y| side_at(area, area.min + vec2(x, y)).map(|s| s.0);
        assert_eq!([side(100.0, 300.0), side(800.0, 200.0), side(450.0, 40.0), side(450.0, 580.0)], [Some(Side::Left), Some(Side::Right), Some(Side::Up), Some(Side::Down)]);
        assert_eq!(side_at(Rect::from_min_size(area.min, vec2(400.0, 300.0)), area.min), None);
    }

    /// Dragged from the sidebar, conversations are shown side by side, each
    /// with a tab, its own message box and draft; a click works in another;
    /// closing a pane keeps its tab, and closing a tab its pane goes.
    #[test]
    #[ignore]
    fn whole_app_conversations_dragged_side_by_side() {
        let name = "split-drag";
        let dir = crate::temp_dir().join(format!("oak-{name}-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), r#"{"look": 1, "theme": "workbench", "tabs": ["sp-a"]}"#).unwrap();
        let convs = ["sp-a", "sp-b", "sp-c"].map(|id| conv_json(id, id, serde_json::json!([])));
        let (dir, mut h, mut app) = Headless::start(name, &convs);
        h.screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 900.0));
        app.open("sp-a".into());
        let settle = |h: &mut Headless, app: &mut App| (0..3).for_each(|_| drop(h.events(app, vec![])));
        settle(&mut h, &mut app);
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let drag = |h: &mut Headless, app: &mut App, from: egui::Pos2, to: egui::Pos2| {
            h.events(app, vec![egui::Event::PointerMoved(from)]);
            h.events(app, vec![button(from, true)]);
            for k in 1..=4 {
                h.events(app, vec![egui::Event::PointerMoved(from + (to - from) * (k as f32 / 4.0))]);
            }
            h.events(app, vec![button(to, false)]);
            settle(h, app);
        };
        let row = |h: &Headless, id: &str| h.ctx.read_response(Id::unique(("bench-chat", id))).unwrap().rect.center();
        let from = row(&h, "sp-b");
        drag(&mut h, &mut app, from, egui::pos2(1500.0, 450.0));
        let ids = |app: &App| app.shown_view().map(|v| v.ids().map(str::to_string).collect::<Vec<_>>()).unwrap_or_default();
        assert_eq!((ids(&app), app.settings.tabs.clone()), (vec!["sp-a".to_string(), "sp-b".into()], vec!["sp-a".to_string(), "sp-b".into()]));
        assert_eq!(app.current_tab(), Some("sp-b"));
        // Written in b, then in a after a click in its message box.
        h.ctx.memory_mut(|m| m.request_focus(Id::unique("composer")));
        settle(&mut h, &mut app);
        h.events(&mut app, vec![egui::Event::Text("for b".into())]);
        let a = h.ctx.read_response(Id::unique(("side-composer", "sp-a"))).unwrap().rect.center();
        h.events(&mut app, vec![egui::Event::PointerMoved(a)]);
        h.events(&mut app, vec![button(a, true)]);
        h.events(&mut app, vec![button(a, false)]);
        settle(&mut h, &mut app);
        assert_eq!(app.current_tab(), Some("sp-a"));
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(Id::unique("composer")));
        h.events(&mut app, vec![egui::Event::Text("for a".into())]);
        settle(&mut h, &mut app);
        assert_eq!((app.input.as_str(), app.drafts["sp-b"].0.as_str()), ("for a", "for b"));
        // A third, under b.
        let from = row(&h, "sp-c");
        let b = h.ctx.read_response(Id::unique(("side-composer", "sp-b"))).unwrap().rect;
        drag(&mut h, &mut app, from, egui::pos2(b.center().x, b.bottom()));
        assert_eq!(ids(&app), ["sp-a", "sp-b", "sp-c"]);
        assert_eq!(app.settings.split_views[0].columns.len(), 2, "c is under b");
        // Another tab shows alone, and the split is there again after it.
        app.leave_split("sp-b");
        settle(&mut h, &mut app);
        assert_eq!((ids(&app), app.settings.tabs.len()), (vec!["sp-a".to_string(), "sp-c".into()], 3));
        app.open("sp-b".into());
        settle(&mut h, &mut app);
        assert!(app.shown_view().is_none());
        app.open("sp-c".into());
        settle(&mut h, &mut app);
        assert_eq!(ids(&app).len(), 2);
        // Its tab closed, the other pane has the page, and what was written.
        h.events(&mut app, vec![key(Key::W, Modifiers::COMMAND)]);
        settle(&mut h, &mut app);
        assert_eq!((app.current_tab(), app.settings.split_views.len(), app.input.as_str()), (Some("sp-a"), 0, "for a"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
