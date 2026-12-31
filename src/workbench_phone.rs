//! Oak's window when it is as narrow as a phone's (`look::narrow`): one
//! thing at a time. The sidebar is a drawer over the page (`App::drawer`),
//! and session info or a side chat takes the conversation's whole place
//! (`App::phone_sheet`) instead of a pane beside it. The rest is laid out by
//! the same code as in a wide window.

use super::*;
use crate::workbench as wb;

/// The drawer's width, and the page left uncovered beside it at least.
const DRAWER_W: f32 = 320.0;
const BESIDE: f32 = 56.0;

impl App {
    /// The sidebar over the page, while it is open: something picked in it, a
    /// tap beside it or Escape (a phone's Back button) closes it. `side`
    /// draws it.
    pub(crate) fn drawer(&mut self, ui: &mut Ui, t: &Theme, fill: Color32, side: fn(&mut App, &mut Ui, &Theme)) {
        let ctx = ui.ctx().clone();
        let open = ctx.animate_bool_with_time(Id::unique("drawer"), self.drawer_open, 0.14);
        if open <= 0.0 {
            return;
        }
        let area = ui.available_rect_before_wrap();
        let w = DRAWER_W.min(area.width() - BESIDE);
        let r = Rect::from_min_size(egui::pos2(area.left() - w * (1.0 - open), area.top()), vec2(w, area.height()));
        let before = (self.page, self.screen.clone(), self.bench.place.clone());
        let beside = egui::Area::new(Id::unique("drawer")).order(egui::Order::Foreground).fixed_pos(area.min).constrain(false).show(&ctx, |ui| {
            ui.set_clip_rect(area);
            let beside = ui.interact(area, Id::unique("drawer-beside"), Sense::click_and_drag());
            ui.painter().rect_filled(area, 0.0, Color32::from_black_alpha((130.0 * open) as u8));
            // (Under its rows, so that a tap between them isn't one beside it.)
            ui.interact(r, Id::unique("drawer-back"), Sense::click());
            ui.painter().rect_filled(r, 0.0, fill);
            ui.painter().vline(r.right() - 0.5, r.y_range(), Stroke::new(1.0, t.line));
            ui.scope_builder(UiBuilder::new().max_rect(r), |ui| {
                ui.shrink_clip_rect(r);
                side(self, ui, t);
            });
            beside
        });
        let picked = before != (self.page, self.screen.clone(), self.bench.place.clone());
        let menu = egui::Popup::is_any_open(&ctx);
        if picked || (!menu && (beside.inner.clicked() || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)))) {
            self.drawer_open = false;
        }
    }

    /// The button that opens and closes the drawer, at `r`.
    pub(crate) fn drawer_button(&mut self, ui: &mut Ui, t: &Theme, r: Rect) {
        if wb::panel_btn(ui, t, r, "drawer", false, self.drawer_open, "Conversations and pages") {
            self.drawer_open = !self.drawer_open;
            // (The keyboard would cover half of it.)
            ui.memory_mut(|m| if let Some(id) = m.focused() { m.surrender_focus(id) });
        }
    }

    /// Session info or the side chat, in the conversation's place. False:
    /// neither is open.
    pub(crate) fn phone_sheet(&mut self, ui: &mut Ui, t: &Theme) -> bool {
        if wb::is(t) && self.settings.session_info && self.info_key().is_some() {
            self.bench_info(ui, t);
            if !egui::Popup::is_any_open(ui.ctx()) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.settings.session_info = false;
                store::save_settings(&self.settings);
            }
            return true;
        }
        let Some(side) = self.shown_side_chat() else { return false };
        let r = ui.available_rect_before_wrap();
        ui.scope_builder(UiBuilder::new().max_rect(r), |ui| self.side_chat_content(ui, t, &side));
        true
    }
}
