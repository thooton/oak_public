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

pub(crate) use crate::store::SplitSide as Side;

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
