//! Retained side chats are ordinary Sessions with a `side_chat_of` link, not
//! subagents: they never report back or inherit running work. The bubble
//! reopens the same fork in a resizable right-hand pane. It draws the normal transcript and composer controls, without
//! the session box. The Workbench look's split view draws its panes the
//! same way (`App::pane_contents`, `workbench_split.rs`).
//! Drafts, queued edits, reverts, tasks, shutdown and files use the same paths
//! as other conversations. Closing the pane only hides it.

use super::*;

/// The pane's width until the user drags its edge.
const PANE_DEFAULT_W: f32 = 640.0;

use oak_agent::fork_conv::{copy_side_chat as copy, finish_side_chat as finish};

#[oak_macros::by_module]
impl App {
    fn side_chat_for(&self, source: &str) -> Option<String> {
        self.sessions.iter().find_map(|(id, s)| {
            (s.conv.lock().unwrap().side_chat_of.as_deref() == Some(source)).then(|| id.clone())
        })
    }

    /// Shows `source`'s side chat, made first (off the window thread,
    /// `fork::make`) when it has none: it shows once it is made.
    fn open_side_chat(&mut self, source: &str, ctx: &egui::Context) {
        if let Some(id) = self.side_chat_for(source) {
            return self.show_side_chat(id);
        }
        let Some(conv) = self.sessions.get(source).map(|s| s.conv.clone()) else { return };
        if let Some(why) = agent::peer::no_copy(&conv.lock().unwrap()) {
            return crate::view::toast(crate::view::Tone::Bad, &why);
        }
        if crate::fork::making_side_chat(source) {
            return;
        }
        let now = api::now_ms();
        let id = format!("side-{now}-{:016x}", rand::random::<u64>());
        crate::fork::make(conv, source.to_string(), "side chat", ctx, move |s| copy(s, id, now), |c| Some(crate::fork::Made::Side(finish(c))));
        self.open_made(ctx);
    }

    /// Shows side chat `id` in the pane.
    pub(crate) fn show_side_chat(&mut self, id: String) {
        if self.side_chat.as_deref() != Some(&id) {
            self.side_hint = None;
            self.side_editing = None;
        }
        self.side_chat = Some(id);
        self.side_deleting = false;
        self.side_focus = true;
        self.side_active = true;
    }

    /// In the title bar, left of the window's buttons. Right-click also offers
    /// deletion when the retained chat's pane is closed.
    pub(crate) fn side_chat_toggle(&mut self, ui: &mut Ui, t: &Theme) {
        let r = ui.max_rect();
        let rect = Rect::from_min_size(egui::pos2(r.right() - 3.0 * 36.0 - 40.0, r.top()), vec2(36.0, r.height()));
        self.side_chat_button(ui, t, rect);
    }

    /// The same button in `rect` (the Workbench look has it at the tab
    /// strip's right end, beside split view's and session info's).
    pub(crate) fn side_chat_button(&mut self, ui: &mut Ui, t: &Theme, rect: Rect) {
        let Some(source) = self.browser_conv() else {
            return;
        };
        let bench = crate::workbench::is(t);
        let resp = ui.interact(rect, Id::unique("side-chat-toggle"), Sense::click());
        let side = self.side_chat_for(&source);
        let open = side.is_some() && self.side_chat == side;
        if resp.hovered() {
            let (r, fill) = if bench { (crate::workbench::R, crate::workbench::hover()) } else { (0.0, t.panel) };
            ui.painter().rect_filled(rect, r, fill);
        }
        let color = if open {
            t.accent
        } else if resp.hovered() {
            t.ink
        } else if bench {
            t.ink2
        } else {
            t.ink3
        };
        let bubble = Rect::from_center_size(rect.center() - vec2(0.0, 1.0), vec2(16.0, 12.0));
        let p = ui.painter();
        p.rect_stroke(
            bubble,
            3.0,
            Stroke::new(1.3, color),
            egui::StrokeKind::Inside,
        );
        p.line_segment(
            [
                bubble.left_bottom() + vec2(4.0, -1.0),
                bubble.left_bottom() + vec2(3.0, 4.0),
            ],
            Stroke::new(1.3, color),
        );
        p.line_segment(
            [
                bubble.left_bottom() + vec2(3.0, 4.0),
                bubble.left_bottom() + vec2(8.0, -0.5),
            ],
            Stroke::new(1.3, color),
        );
        let resp = resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(if open {
                "Close side chat"
            } else {
                "Open side chat"
            });
        if resp.clicked() {
            if open {
                self.close_side_chat();
            } else {
                self.open_side_chat(&source, ui.ctx());
            }
        }
        if let Some(id) = side {
            resp.context_menu(|ui| {
                if ui.button("Delete side chat").clicked() {
                    self.side_chat = Some(id);
                    self.side_deleting = true;
                    ui.close();
                }
            });
        }
    }

    /// Only the source's selected tab shows its side chat. Other tabs keep
    /// their ordinary layout, without changing the retained fork.
    pub(crate) fn shown_side_chat(&self) -> Option<String> {
        let source = self.browser_conv()?;
        let id = self.side_chat.as_ref()?;
        (self
            .sessions
            .get(id)?
            .conv
            .lock()
            .unwrap()
            .side_chat_of
            .as_deref()
            == Some(&source))
        .then(|| id.clone())
    }

    pub(crate) fn side_chat_focused(&self) -> bool {
        self.side_active && self.shown_side_chat().is_some()
    }

    pub(crate) fn close_side_chat(&mut self) {
        self.side_chat = None;
        self.side_deleting = false;
        self.side_active = false;
    }

    /// The resizable right-hand pane of the side chat, when it is open.
    pub(crate) fn conversation_pane(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(side) = self.shown_side_chat() else {
            return;
        };
        let w = ui.available_width();
        let max = (w - 380.0).max(320.0);
        egui::Panel::right("side-chat-pane")
            .resizable(true)
            .default_size(PANE_DEFAULT_W.clamp(320.0, max))
            .size_range(320.0..=max)
            .frame(egui::Frame::new().fill(t.bg))
            .show(ui, |ui| {
                let r = ui.max_rect();
                ui.expand_to_include_rect(r);
                ui.painter()
                    .vline(r.left(), r.y_range(), Stroke::new(1.0, t.line));
                self.side_chat_content(ui, t, &side);
            });
    }

    /// Also used below the Max session panel when three columns won't fit.
    pub(crate) fn side_chat_content(&mut self, ui: &mut Ui, t: &Theme, side: &str) {
        if ui.input(|i| i.pointer.any_pressed()) {
            self.side_active = ui.rect_contains_pointer(ui.max_rect());
        }
        let target = if self.side_active {
            Some(side.to_owned())
        } else {
            match &self.screen {
                Screen::Chat(id) => Some(id.clone()),
                Screen::New => None,
            }
        };
        find::keyboard_target(ui.ctx(), target);
        self.side_chat_bar(ui, t, side);
        self.bench.salt = "side".into();
        self.pane_contents(ui, t, side);
        self.bench.salt.clear();
    }

    fn side_chat_bar(&mut self, ui: &mut Ui, t: &Theme, id: &str) {
        egui::Panel::top("side-chat-bar")
            .exact_size(34.0)
            .frame(egui::Frame::new().fill(t.panel))
            .show(ui, |ui| {
                let r = ui.max_rect();
                ui.painter().text(
                    egui::pos2(r.left() + 12.0, r.center().y),
                    Align2::LEFT_CENTER,
                    "Side chat",
                    FontId::proportional(13.0),
                    t.ink2,
                );
                let close = Rect::from_min_size(
                    egui::pos2(r.right() - 34.0, r.top() + 2.0),
                    vec2(30.0, 30.0),
                );
                let delete = close.translate(vec2(-30.0, 0.0));
                if widgets::icon_button(
                    ui,
                    t,
                    delete,
                    Id::unique(("side-delete", id)),
                    "Delete chat",
                    paint_delete,
                ) {
                    self.side_deleting = true;
                }
                if widgets::icon_button(
                    ui,
                    t,
                    close,
                    Id::unique(("side-close", id)),
                    "Close side chat",
                    widgets::draw_x,
                ) {
                    self.close_side_chat();
                }
            });
    }

    /// Conversation `id` with a message box of its own, beside the one shown:
    /// the side chat, or a pane of split view.
    pub(crate) fn pane_contents(&mut self, ui: &mut Ui, t: &Theme, id: &str) {
        // Reuse the ordinary composer/actions with the fork's draft, hint
        // and queued edit. Restore the main conversation before drawing it.
        let main_screen = std::mem::replace(&mut self.screen, Screen::Chat(id.into()));
        let main_key = std::mem::replace(&mut self.draft_key, id.into());
        let (text, files) = self.drafts.remove(id).unwrap_or_default();
        let main_input = std::mem::replace(&mut self.input, text);
        let main_files = std::mem::replace(&mut self.attachments, files);
        std::mem::swap(&mut self.hint, &mut self.side_hint);
        std::mem::swap(&mut self.editing, &mut self.side_editing);
        let plain = egui::Frame::new().fill(t.bg);
        let mut delete = false;
        if self.side_deleting {
            let body = |ui: &mut Ui| {
                ui.label(RichText::new("Its transcript goes; the conversation it came from stays. This can't be undone.").color(t.ink2));
            };
            let (act, close) = widgets::confirm_dialog(
                ui.ctx(),
                t,
                "side-chat-delete",
                "Delete side chat?",
                body,
                None,
                "Delete",
                false,
            );
            delete = act;
            if act || close {
                self.side_deleting = false;
            }
        }
        composer::dock(ui, Id::unique(("side-dock", id)), t, |ui| {
            if crate::workbench::is(t) {
                self.bench.pane = true;
                self.bench_composer(ui, t);
                self.bench.pane = false;
                return;
            }
            if self.side_active {
                composer::take_drops(ui.ctx(), &mut self.attachments, &mut self.hint);
            }
            if let Some(hint) = &self.hint {
                ui.colored_label(t.ink2, hint);
            }
            if !self.attachments.is_empty() {
                composer::attachment_strip(ui, t, &mut self.attachments, "side-attachments", true);
            }
            let rect = ui.available_rect_before_wrap();
            let top = rect.top() + composer::GAP;
            let input_id = Id::unique(("side-composer", id));
            self.recall(ui, input_id);
            let later = widgets::later_pressed(ui, input_id);
            let enter = widgets::enter_pressed(ui, input_id) || later;
            let (response, box_rect) = self.message_box(
                ui,
                t,
                Rangef::new(
                    rect.left() + composer::GAP + composer::BTN + 8.0,
                    rect.right() - composer::GAP,
                ),
                top,
                composer::COMPOSER_H,
                input_id,
            );
            if std::mem::take(&mut self.side_focus) {
                response.request_focus();
            }
            if response.has_focus() {
                self.side_active = true;
            }
            let bottom = box_rect.bottom();
            let buttons = Rect::from_min_size(
                egui::pos2(rect.left() + composer::GAP, bottom - composer::COMPOSER_H),
                vec2(composer::BTN, composer::COMPOSER_H),
            );
            if self.composer_buttons(ui, t, buttons) {
                self.pick_files();
            }
            ui.expand_to_include_rect(box_rect.expand(composer::GAP));
            if enter && (!self.input.trim().is_empty() || !self.attachments.is_empty()) {
                self.send_composed(ui.ctx(), later);
            }
        });
        let action = egui::CentralPanel::default()
            .frame(plain)
            .show(ui, |ui| self.screen_view(ui, t))
            .inner;
        self.chat_actions(ui.ctx(), id, action);
        let side_text = std::mem::replace(&mut self.input, main_input);
        let side_files = std::mem::replace(&mut self.attachments, main_files);
        self.drafts.insert(id.into(), (side_text, side_files));
        std::mem::swap(&mut self.hint, &mut self.side_hint);
        std::mem::swap(&mut self.editing, &mut self.side_editing);
        self.draft_key = main_key;
        self.screen = main_screen;
        if delete {
            self.delete_conversation(id);
        }
    }
}

/// A trash can beside the close X, using the toolbar's stroke weight.
fn paint_delete(p: &egui::Painter, r: Rect, color: Color32) {
    let c = r.center();
    let s = Stroke::new(1.3, color);
    p.line_segment([c + vec2(-7.0, -4.0), c + vec2(7.0, -4.0)], s);
    p.rect_stroke(
        Rect::from_center_size(c + vec2(0.0, -6.0), vec2(6.0, 4.0)),
        1.0,
        s,
        egui::StrokeKind::Inside,
    );
    p.add(egui::Shape::line(
        vec![
            c + vec2(-5.0, -3.0),
            c + vec2(-4.0, 7.0),
            c + vec2(4.0, 7.0),
            c + vec2(5.0, -3.0),
        ],
        s,
    ));
    for x in [-1.5, 1.5] {
        p.line_segment([c + vec2(x, -1.0), c + vec2(x, 4.5)], s);
    }
}
