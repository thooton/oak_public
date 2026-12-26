//! The Workbench look's message box (`workbench.rs`): its buttons inside it
//! (attach, pause, stop; what plugins add and send at the right), and under
//! it the model and effort, and the context, the cache's share of the input
//! and what was spent. A click on the context opens how it is compacted and
//! the account's usage. Session info is pulled out beside the conversation.

use super::*;
use crate::composer::{COMPOSER_H, account_box, chat_session, composer_notices, drop_overlay, rolling_panel, row_provider, take_drops, transcript_x};
use crate::session_box::BoxActions;
use crate::widgets::enter_pressed;
use crate::workbench as wb;

/// The row of buttons inside the message box.
pub(crate) const FOOT_H: f32 = 36.0;
const MIN_H: f32 = 84.0;
const STATUS_H: f32 = 30.0;
const INFO_W: f32 = 300.0;

/// How a conversation's context is compacted, as the user picks it.
#[derive(Clone, Copy, PartialEq)]
enum Compaction {
    Smart,
    Normal,
    Off,
}

/// The context under the message box: what is used, of what, the share of
/// the input read from the cache (None before a request) and what it cost.
struct Meter {
    used: Option<u64>,
    of: u64,
    cached: Option<f64>,
    spent: f64,
    off: bool,
}

impl Meter {
    fn of(session: Option<&Session>, settings: &Settings) -> Meter {
        let of = |model: &str, off: bool| {
            let window = api::context_window(model);
            match off {
                true => window.unwrap_or(200_000),
                false if crate::quick::serves(model) => rolling::quick_trigger().min(rolling::max_trigger(window)),
                false => rolling::config_for(model).trigger,
            }
        };
        match session {
            Some(s) => {
                let c = s.conv.lock().unwrap();
                let k = &c.tokens;
                let input = k.input + k.cache_read + k.cache_write;
                Meter {
                    used: Some(c.rolling.context),
                    of: of(&c.model, c.rolling.off),
                    cached: (input > 0).then(|| k.cache_read as f64 / input as f64),
                    spent: c.spent,
                    off: c.rolling.off,
                }
            }
            None => Meter { used: None, of: of(&settings.model, !settings.rolling), cached: None, spent: 0.0, off: !settings.rolling },
        }
    }
}

impl App {
    pub(crate) fn bench_composer(&mut self, ui: &mut Ui, t: &Theme) {
        let area = ui.max_rect();
        let col = transcript_x(area.x_range());
        let mut y = area.top() + 6.0;
        let at = |y: f32| Rect::from_x_y_ranges(col, y..=area.bottom());
        let session = chat_session(&self.screen, &self.sessions);
        let r = ui.scope_builder(UiBuilder::new().max_rect(at(y)), |ui| composer_notices(ui, t, session, self.hint.as_deref()));
        if r.response.rect.height() > 0.5 {
            y = r.response.rect.bottom() + 6.0;
        }
        // (In the right-hand pane it is the pane's conversation's.)
        let pane = self.bench.pane;
        let id = match &self.screen {
            Screen::Chat(key) if pane => Id::unique(("side-composer", key.as_str())),
            _ => Id::unique("composer"),
        };
        self.dictation_keys(ui, id);
        let send_words = self.take_dictation(ui.ctx(), id);
        let enter = enter_pressed(ui, id) || send_words;
        self.recall(ui, id);
        if if pane { self.side_active } else { !self.side_chat_focused() } {
            take_drops(ui.ctx(), &mut self.attachments, &mut self.hint);
        }
        if !self.attachments.is_empty() {
            y = ui
                .scope_builder(UiBuilder::new().max_rect(at(y)), |ui| {
                    crate::composer::attachment_strip(ui, t, &mut self.attachments, if pane { "side-attachments" } else { "attachment-x" }, true);
                    ui.add_space(4.0);
                })
                .response
                .rect
                .bottom()
                + 2.0;
        }
        let (resp, rect) = self.message_box(ui, t, col, y, MIN_H, id);
        if pane && std::mem::take(&mut self.side_focus) {
            resp.request_focus();
        }
        if resp.has_focus() {
            self.side_active = pane;
        }
        let ready = !self.input.trim().is_empty() || !self.attachments.is_empty();
        let send = if self.dictating_here() {
            self.dictation_foot(ui, t, rect);
            false
        } else {
            self.mic_button(ui, t, Rect::from_center_size(egui::pos2(rect.right() - 53.0, rect.bottom() - FOOT_H / 2.0 - 1.0), vec2(28.0, 28.0)), id);
            self.box_buttons(ui, t, rect, ready)
        };
        let status = Rect::from_x_y_ranges(col, rect.bottom() + 2.0..=rect.bottom() + 2.0 + STATUS_H);
        if matches!(self.screen, Screen::New) {
            self.new_row(ui, t, status);
        } else if !self.cloud_screen() && !self.plugin_screen() {
            self.status_row(ui, t, status);
        }
        ui.expand_to_include_rect(Rect::from_x_y_ranges(area.x_range(), area.top()..=status.bottom() + 4.0));
        // (Not while a menu is open: its field may be about to have it.)
        if matches!(self.screen, Screen::New) && !egui::Popup::is_any_open(ui.ctx()) && !self.dictating_here() && ui.memory(|m| m.focused().is_none()) && self.input.is_empty() && self.goal_edit.is_none() {
            resp.request_focus();
        }
        if (enter || send) && ready {
            self.send_composed(ui.ctx());
        }
        drop_overlay(ui, t, Rect::from_x_y_ranges(area.x_range(), area.top()..=ui.min_rect().bottom()), "Drop files to attach them");
    }

    /// The buttons along the message box's foot (`rect`: the box). True when
    /// send was clicked.
    fn box_buttons(&mut self, ui: &mut Ui, t: &Theme, rect: Rect, ready: bool) -> bool {
        let y = rect.bottom() - FOOT_H / 2.0 - 1.0;
        let pane = self.bench.pane;
        let name = |s: &str| if pane { format!("pane-{s}") } else { s.to_string() };
        let cell = |x: f32| Rect::from_center_size(egui::pos2(x, y), vec2(28.0, 28.0));
        let mut x = rect.left() + 23.0;
        if wb::icon_btn(ui, t, cell(x), &name("attach"), wb::glyph::ADD, false, "Attach files") {
            self.pick_files();
        }
        if let Screen::Chat(id) = &self.screen
            && let Some(s) = self.sessions.get(id)
        {
            let id = id.clone();
            let (on, spinning) = (s.pause_on(), s.pause_on() && (s.pausing() || self.agents_pausing(s)));
            let paused = s.conv.lock().unwrap().paused;
            x += 32.0;
            if spinning {
                let r = cell(x);
                crate::composer::paint_spinner(ui.painter(), Rect::from_center_size(r.center(), vec2(14.0, 14.0)), t.accent);
                if ui.interact(r, Id::unique(("bench-resume", pane)), Sense::click()).on_hover_text("Resume").clicked() {
                    self.resume_group(&id);
                }
            } else if on {
                if wb::icon_btn(ui, t, cell(x), &name("resume"), wb::glyph::PLAY_ARROW, true, "Resume") {
                    self.resume_group(&id);
                }
            } else if wb::icon_btn(ui, t, cell(x), &name("pause"), wb::glyph::PAUSE, false, "Pause after the current request and running commands finish. Keeps the reply.") {
                self.pause_group(&id);
            }
            if !paused {
                x += 32.0;
                let tip = "Stop: ends running commands and tasks, drops the reply being written, and pauses. Resume asks for it again.";
                if wb::icon_btn(ui, t, cell(x), &name("stop"), wb::glyph::STOP, false, tip) {
                    self.ultrapause_group(&id);
                }
            }
        }
        let r = cell(rect.right() - 21.0);
        let resp = ui.interact(r, Id::unique(("bench-send", pane)), if ready { Sense::click() } else { Sense::hover() });
        let p = ui.painter();
        if ready {
            p.rect_filled(r, wb::R, if resp.hovered() { t.accent.gamma_multiply(0.85) } else { t.accent });
        }
        wb::icon(p, r.center(), wb::glyph::ARROW_UPWARD, 14.0, if ready { t.bg } else { t.ink4 });
        resp.on_hover_text("Send (Enter)").clicked()
    }

    /// Under the message box: the model and effort (a click on one picks
    /// another), and at the right the context, the cache and the cost.
    fn status_row(&mut self, ui: &mut Ui, t: &Theme, r: Rect) {
        let key = match &self.screen {
            Screen::Chat(id) => id.clone(),
            Screen::New => return,
        };
        let pane = self.bench.pane;
        let info = self.session_info(&key, ui.ctx());
        let mut act = BoxActions::default();
        let mut x = r.left() + 6.0;
        let mut word = |ui: &mut Ui, s: &str, salt: &str, max: f32, color: Color32| {
            wb::status_word(ui, t, &mut x, r, s, &if pane { format!("pane-{salt}") } else { salt.to_string() }, max, color)
        };
        let name = if info.model.is_empty() { "no model".to_string() } else { info.model.clone() };
        let model = word(ui, &name, "model", r.width() * 0.36, t.ink);
        if info.external {
            model.on_hover_text("Set by the worker");
        } else {
            let model = model.on_hover_text(format!("{}. Switching model resets the prompt cache", info.provider.name()));
            egui::Popup::menu(&model).width(190.0).show(|ui| {
                crate::session_box::provider_menu(ui, t, &info, &mut act);
                ui.separator();
                crate::session_box::fallback_item(ui, &info, &mut act);
            });
        }
        if !info.efforts.is_empty() {
            let effort = word(ui, &info.effort, "effort", 90.0, t.ink2).on_hover_text("Effort");
            egui::Popup::menu(&effort).width(120.0).show(|ui| crate::session_box::effort_menu(ui, t, &info, &mut act));
        }
        self.box_actions(ui.ctx(), t, &key, &info, act);

        // The right end: the cost, the cache, then the context.
        let session = self.sessions.get(&key);
        let m = Meter::of(session, &self.settings);
        let y = r.center().y;
        let mut right = r.right() - 6.0;
        if m.spent > 0.0 {
            let g = wb::text_right(ui, egui::pos2(right, y), &openrouter::dollars(m.spent), 12.5, t.ink3);
            ui.interact(g, Id::unique(("bench-spent", pane)), Sense::hover()).on_hover_text("Spent by this conversation");
            right = g.left() - 16.0;
        }
        if let Some(c) = m.cached {
            let g = wb::text_right(ui, egui::pos2(right, y), &format!("{}% cached", (c * 100.0).round()), 12.5, t.ink3);
            ui.interact(g, Id::unique(("bench-cached", pane)), Sense::hover())
                .on_hover_text("Cache hit rate: how much of the input so far was read from the provider's cache, which is faster and costs a fraction of new input.");
            right = g.left() - 16.0;
        }
        let used = m.used.unwrap_or(0);
        let label = format!("{} / {}", rolling::fmt_tokens(used), rolling::fmt_tokens(m.of));
        let font = FontId::proportional(12.5);
        let w = crate::widgets::text_width(ui, &label, &font) + 58.0;
        let b = Rect::from_min_max(egui::pos2(right - w - 6.0, r.top() + 3.0), egui::pos2(right + 6.0, r.bottom() - 3.0));
        if b.left() < x + 8.0 {
            return;
        }
        let resp = ui.interact(b, Id::unique(("bench-context", pane)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let lit = resp.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
        if lit {
            ui.painter().rect_filled(b, 4.0, wb::hover());
        }
        wb::text_right(ui, egui::pos2(right, y), &label, 12.5, if lit { t.ink } else { t.ink3 });
        let bar = Rect::from_min_size(egui::pos2(b.left() + 6.0, y - 2.0), vec2(48.0, 4.0));
        let frac = (used as f32 / m.of.max(1) as f32).clamp(0.0, 1.0);
        ui.painter().rect_filled(bar, 2.0, t.panel2);
        ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * frac, bar.height())), 2.0, if frac > 0.95 && m.off { t.error } else { t.accent });
        let resp = resp.on_hover_text("Context used. Click for compaction and usage");
        egui::Popup::menu(&resp)
            .width(260.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| self.context_menu(ui, t, &key));
    }

    /// How the context is compacted, and the account's usage.
    fn context_menu(&mut self, ui: &mut Ui, t: &Theme, key: &str) {
        let Some(s) = self.sessions.get(key) else { return };
        let (off, quick) = {
            let c = s.conv.lock().unwrap();
            (c.rolling.off, crate::quick::serves(&c.model))
        };
        let w = 260.0;
        ui.set_width(w);
        caption(ui, "Compaction", t.ink3);
        let now = match () {
            _ if off => Compaction::Off,
            _ if rolling::normal() && !quick => Compaction::Normal,
            _ => Compaction::Smart,
        };
        let mut pick = now;
        ui.horizontal(|ui| {
            for (c, label, tip) in [
                (Compaction::Smart, "Smart", "Summarizes older context past a trigger you set, keeping the newest part word for word. For every conversation."),
                (Compaction::Normal, "Normal", "Waits until the context is nearly full, then summarizes once. For every conversation."),
                (Compaction::Off, "Off", "Never summarizes this conversation: it stops when the context is full."),
            ] {
                if quick && c == Compaction::Normal {
                    continue;
                }
                ui.selectable_value(&mut pick, c, label).on_hover_text(tip);
            }
        });
        if pick != now {
            {
                let mut c = s.conv.lock().unwrap();
                c.rolling.off = pick == Compaction::Off;
                c.save();
            }
            if pick != Compaction::Off && !quick {
                rolling::set_normal(pick == Compaction::Normal);
                self.settings.normal_compaction = pick == Compaction::Normal;
                store::save_settings(&self.settings);
            }
        }
        ui.add_space(4.0);
        let session = self.sessions.get(key);
        match pick {
            Compaction::Smart => {
                rolling_panel(ui, t, session, &mut self.settings, &mut self.size_inputs, w);
            }
            Compaction::Normal => {
                caption(ui, "Older context is summarized once it is nearly full.", t.ink3);
            }
            Compaction::Off => {
                caption(ui, "This conversation stops when its context is full.", t.ink3);
            }
        }
        ui.add_space(4.0);
        caption(ui, &format!("Usage, {}", row_provider(session, &self.settings).name()), t.ink3);
        account_box(ui, t, session, &self.settings, w);
    }

    /// Session info, pulled out at the right of a conversation: its folder,
    /// goal, meters, agents, tools and tasks. (The model, effort and context
    /// are under the message box.)
    pub(crate) fn bench_info(&mut self, ui: &mut Ui, t: &Theme) {
        self.session_boxes.clear();
        let Some(key) = self.info_key().filter(|_| self.settings.session_info) else { return };
        // (Never at the cost of a readable conversation.)
        if ui.available_width() < INFO_W + 420.0 {
            return;
        }
        let r = egui::Panel::right("bench-info")
            .exact_size(INFO_W)
            .resizable(false)
            .frame(egui::Frame::new().fill(t.bg))
            .show_separator_line(false)
            .show(ui, |ui| {
                let r = ui.max_rect();
                let inner = Rect::from_min_max(r.min + vec2(16.0, 14.0), r.max - vec2(8.0, 8.0));
                ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
                    ScrollArea::vertical().id_salt("bench-info-scroll").auto_shrink([false, false]).show(ui, |ui| {
                        let w = INFO_W - 36.0;
                        ui.set_max_width(w);
                        let info = self.session_info(&key, ui.ctx());
                        let mut act = BoxActions::default();
                        let editing = self.goal_edit.as_mut().filter(|g| g.key == key);
                        crate::session_box::session_rows(ui, t, &info, editing, &mut act);
                        self.info_schedules(ui, t, w, &key);
                        if let Some(tasks) = self.sessions.get(&key).map(|s| s.tasks.clone()) {
                            ui.add_space(10.0);
                            crate::session_box::side_boxes(ui, t, w, inner.bottom(), &key, &info, &tasks);
                        }
                        self.box_actions(ui.ctx(), t, &key, &info, act);
                        if let Some(b) = plugins::parts().composer_boxes.first() {
                            ui.add_space(10.0);
                            crate::composer::side_box(ui, t, w, |ui| b.show(ui, self));
                        }
                    });
                });
            })
            .response
            .rect;
        ui.painter().vline(r.left() + 0.5, r.y_range(), Stroke::new(1.0, t.line));
    }

    /// The conversation session info is about: an open one of Oak's own (a
    /// super agent's, a cloud session's and a plugin's tab have boxes of
    /// their own).
    pub(crate) fn info_key(&self) -> Option<String> {
        let Screen::Chat(id) = &self.screen else { return None };
        let s = self.sessions.get(id).filter(|_| self.page == Page::Chats)?;
        let c = s.conv.lock().unwrap();
        (!super_local::is_super(&c) && !super_local::is_super_agent(&c)).then(|| id.clone())
    }
}

/// (The classic message box's height stays the other look's.)
const _: () = assert!(MIN_H < COMPOSER_H);
