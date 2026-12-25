//! Retained side chats are ordinary Sessions with a `side_chat_of` link, not
//! subagents: they never report back or inherit running work. The bubble
//! reopens the same fork in a resizable right-hand pane. It draws the normal transcript and composer controls, without
//! the session box. The Workbench look's split view shows any other
//! conversation in the same pane (`App::shown_split`).
//! Drafts, queued edits, reverts, tasks, shutdown and files use the same paths
//! as other conversations. Closing the pane only hides it.

use super::*;

/// The pane's width until the user drags its edge.
const PANE_DEFAULT_W: f32 = 640.0;

pub(crate) const FORK_MESSAGE: &str = "The session was forked to be placed in a \"side chat\". This is only a chat for asking questions or requesting small changes, so do not continue work as you were before it was forked. Only make changes to the project if the user explicitly requests so.";

/// A chat's fork (`Conversation::chat`: it has no project).
pub(crate) const CHAT_FORK_MESSAGE: &str = "The conversation was forked to be placed in a \"side chat\", for asking questions on the side: do not carry on with what you were doing before it was forked unless the user asks.";

/// A snapshot of the durable context, not the source's worker, task ownership,
/// goal, timers, inbox, usage totals or account/server thread. Complete any
/// in-flight tool calls in the copy before adding the fork instruction.
/// What the source sent (`crate::prefix`: its system prompt, which names its
/// scratchpad, its session memory and context block, its tools and messages)
/// the fork sends as it was, the fork instruction after it.
#[cfg(test)]
pub(crate) fn fork(source: &Conversation, id: String, now: i64) -> Conversation {
    let mut c = copy(source, id, now);
    c.messages = source.messages.clone();
    finish(c)
}

/// What a side chat takes of `source` but its messages
/// (`Messages::snapshot`): the part made while it is locked.
fn copy(source: &Conversation, id: String, now: i64) -> Conversation {
    Conversation {
        id,
        title: format!("Side chat: {}", source.title),
        titled: true,
        folder: source.folder.clone(),
        provider: source.provider,
        model: source.model.clone(),
        effort: source.effort.clone(),
        fallbacks: source.fallbacks.clone(),
        role: source.role.clone(),
        chat: source.chat,
        code_mode: source.code_mode,
        mix: source.mix.clone(),
        format: source.format,
        rolling: source.rolling.clone(),
        custom_prompt: source.custom_prompt.clone(),
        freebuff_native_tools: source.freebuff_native_tools,
        tool_policy: source.tool_policy.clone(),
        prefix: source.prefix.clone(),
        memory: source.memory.clone(),
        earlier: source.earlier.clone(),
        scratch: source.scratch.clone(),
        notes: source.notes.clone(),
        next_note_id: source.next_note_id,
        marks: source.marks.clone(),
        last_message_at: now,
        side_chat_of: Some(source.id.clone()),
        ..Default::default()
    }
}

/// The rest of a side chat, on the copy alone (the source's lock let go).
fn finish(mut c: Conversation) -> Conversation {
    agent::answer_lost_calls(&mut c);
    // Its Quick thread is its own, a new one, as a fork's is (`crate::fork`):
    // Quick is sent the whole conversation there. (Only the transcript's
    // marks change: what other providers are sent is the source's.)
    agent::quick_replies_elsewhere(&mut c);
    let message = if c.chat {
        CHAT_FORK_MESSAGE
    } else {
        FORK_MESSAGE
    };
    c.messages
        .push(serde_json::json!({"role": "user", "content": [oak::text(message)]}));
    c
}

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
        self.side_active && self.shown_pane().is_some()
    }

    /// The conversation beside the one shown (split view), kept with the
    /// tab it was opened beside.
    pub(crate) fn shown_split(&self) -> Option<String> {
        let Screen::Chat(id) = &self.screen else { return None };
        if self.page != Page::Chats {
            return None;
        }
        self.settings.splits.get(id).filter(|other| *other != id && self.sessions.contains_key(*other)).cloned()
    }

    /// What the right-hand pane shows: the side chat, else split view's
    /// conversation. True for a side chat.
    pub(crate) fn shown_pane(&self) -> Option<(String, bool)> {
        self.shown_side_chat().map(|id| (id, true)).or_else(|| self.shown_split().map(|id| (id, false)))
    }

    /// Puts conversation `other` beside the one shown; with none shown,
    /// opens it.
    pub(crate) fn split_with(&mut self, other: &str) {
        let shown = match (&self.screen, self.page) {
            (Screen::Chat(id), Page::Chats) if self.sessions.contains_key(id) => id.clone(),
            _ => return self.open(other.to_string()),
        };
        if shown == other || !self.sessions.contains_key(other) {
            return;
        }
        self.close_side_chat();
        self.side_hint = None;
        self.side_editing = None;
        self.settings.splits.retain(|a, b| self.sessions.contains_key(a) && self.sessions.contains_key(b));
        self.settings.splits.insert(shown, other.to_string());
        store::save_settings(&self.settings);
        self.side_focus = true;
        self.side_active = true;
    }

    /// Takes split view's conversation away. Its own tab, if any, stays.
    pub(crate) fn close_split(&mut self) {
        if let Screen::Chat(id) = &self.screen
            && self.settings.splits.remove(id).is_some()
        {
            store::save_settings(&self.settings);
        }
        self.side_active = false;
    }

    /// Closes what the pane shows.
    pub(crate) fn close_pane(&mut self) {
        match self.shown_pane() {
            Some((_, false)) => self.close_split(),
            _ => self.close_side_chat(),
        }
    }

    /// A tab held over the page: the half it would take, in which letting go
    /// puts it beside the conversation shown.
    pub(crate) fn split_drop(&self, ctx: &egui::Context, t: &Theme) {
        if !self.bench.drop {
            return;
        }
        let page = ctx.content_rect();
        let left = if self.settings.side_shut { page.left() } else { page.left() + self.settings.side_width };
        let r = Rect::from_min_max(egui::pos2((left + page.right()) / 2.0, page.top() + window::title_h() + TABS_H + 2.0), page.max).shrink(8.0);
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("split-drop")));
        p.rect(r, crate::workbench::R, t.accent.gamma_multiply(0.12), Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
        p.text(r.center(), Align2::CENTER_CENTER, "Open beside", FontId::proportional(15.0), t.ink);
    }

    pub(crate) fn close_side_chat(&mut self) {
        self.side_chat = None;
        self.side_deleting = false;
        self.side_active = false;
    }

    /// The resizable right-hand pane of the side chat or split view, when
    /// one is open.
    pub(crate) fn conversation_pane(&mut self, ui: &mut Ui, t: &Theme) {
        let Some((side, side_chat)) = self.shown_pane() else {
            return;
        };
        let w = ui.available_width();
        let max = (w - 380.0).max(320.0);
        egui::Panel::right(if side_chat { "side-chat-pane" } else { "split-pane" })
            .resizable(true)
            .default_size(if side_chat { PANE_DEFAULT_W } else { w / 2.0 }.clamp(320.0, max))
            .size_range(320.0..=max)
            .frame(egui::Frame::new().fill(t.bg))
            .show(ui, |ui| {
                let r = ui.max_rect();
                ui.expand_to_include_rect(r);
                ui.painter()
                    .vline(r.left(), r.y_range(), Stroke::new(1.0, t.line));
                if ui.input(|i| i.pointer.any_pressed()) {
                    self.side_active = ui.rect_contains_pointer(r);
                }
                let target = if self.side_active {
                    Some(side.clone())
                } else {
                    match &self.screen {
                        Screen::Chat(id) => Some(id.clone()),
                        Screen::New => None,
                    }
                };
                find::keyboard_target(ui.ctx(), target);
                if side_chat {
                    self.side_chat_bar(ui, t, &side);
                } else {
                    self.split_bar(ui, t, &side);
                }
                self.side_chat_contents(ui, t, &side);
            });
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

    /// Split view's heading: whose conversation it is, and its X.
    fn split_bar(&mut self, ui: &mut Ui, t: &Theme, id: &str) {
        egui::Panel::top("split-bar")
            .exact_size(34.0)
            .frame(egui::Frame::new().fill(t.panel))
            .show(ui, |ui| {
                let r = ui.max_rect();
                let close = Rect::from_min_size(egui::pos2(r.right() - 34.0, r.top() + 2.0), vec2(30.0, 30.0));
                let (title, ..) = self.tab_look(id);
                let name = Rect::from_min_max(r.min, egui::pos2(close.left() - 6.0, r.bottom()));
                let resp = ui.interact(name, Id::unique("split-title"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                let font = FontId::proportional(13.0);
                let shown = widgets::clip_width(ui, &title, &font, name.width() - 14.0);
                ui.painter().text(egui::pos2(r.left() + 12.0, r.center().y), Align2::LEFT_CENTER, shown, font, if resp.hovered() { t.ink } else { t.ink2 });
                if resp.on_hover_text("Open in its own tab").clicked() {
                    self.close_split();
                    self.open(id.to_string());
                }
                if widgets::icon_button(ui, t, close, Id::unique("split-close"), "Close split view", widgets::draw_x) {
                    self.close_split();
                }
            });
    }

    fn side_chat_contents(&mut self, ui: &mut Ui, t: &Theme, id: &str) {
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
        composer::dock(ui, "side-composer", t, |ui| {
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
            let enter = widgets::enter_pressed(ui, input_id);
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
                self.send_composed(ui.ctx());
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fork_keeps_context_but_not_work_or_ownership() {
        let source = Conversation {
            id: "source".into(),
            title: "Original".into(),
            folder: "/tmp/project".into(),
            model: "claude-opus-5-5".into(),
            effort: "high".into(),
            role: "main".into(),
            messages: vec![
                json!({"role": "user", "content": [oak::text("Build the project")]}),
                json!({"role": "assistant", "content": [{"type": "tool_call", "id": "running", "name": "EXECUTE", "input": {"command": "build"}}]}),
            ].into(),
            notes: vec![store::Note { id: 7, text: "Keep this context".into(), rewrite: None }],
            next_note_id: 8,
            rolling: rolling::State { summary: Some(rolling::Summary { cut: 1, text: "Earlier context".into(), made_at: 123, clear: 1 }), ..Default::default() },
            prefix: prefix::State { kits: vec!["AGENT".into()], ..Default::default() }.into(),
            heartbeats: vec![store::Heartbeat { id: 1, message: "Continue".into(), every_min: 1, next_at: 0, once: false }],
            agents: vec![store::AgentRef { id: 1, conv: "source-agent".into(), name: "Worker".into() }],
            goal: "Keep working".into(),
            inbox: vec!["Agent report".into()],
            held: vec!["Pending change".into()],
            parent: Some("agent-parent".into()),
            spawner: true,
            scratch: "temp7".into(),
            next_task_id: 42,
            limit_wait: Some(123),
            paused: true,
            spent: 9.0,
            tokens: store::Tokens { requests: 3, ..Default::default() },
            ..Default::default()
        };
        let before = serde_json::to_value(&source).unwrap();
        let mut c = fork(&source, "side-test".into(), 456);
        assert_eq!(serde_json::to_value(&source).unwrap(), before);
        assert_eq!(c.messages[..2], source.messages);
        assert_eq!(c.messages[2]["content"][0]["call_id"], "running");
        assert_eq!(
            c.messages.last().unwrap()["content"][0]["text"],
            FORK_MESSAGE
        );
        assert_eq!(
            (&c.folder, &c.model, &c.effort, &c.role),
            (&source.folder, &source.model, &source.effort, &source.role)
        );
        assert_eq!(c.side_chat_of.as_deref(), Some("source"));
        assert_eq!(c.notes, source.notes);
        assert_eq!(c.next_note_id, 8);
        assert_eq!(c.prefix, source.prefix);
        assert_eq!(
            serde_json::to_value(&c.rolling).unwrap(),
            serde_json::to_value(&source.rolling).unwrap()
        );
        assert!(c.parent.is_none() && !c.spawner && c.agents.is_empty());
        assert!(c.goal.is_empty() && c.heartbeats.is_empty() && c.meters.is_empty());
        assert!(c.inbox.is_empty() && c.held.is_empty() && c.limit_wait.is_none());
        // (The prompt it sends names the source's scratchpad: it shares it.)
        assert!(!c.paused && c.scratch == source.scratch && c.next_task_id == 0);
        assert_eq!(c.tokens, store::Tokens::default());
        assert_eq!(c.spent, 0.0);
        c.messages
            .push(json!({"role": "assistant", "content": [oak::text("Independent")]}));
        let loaded: Conversation =
            serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
        assert_eq!(loaded.side_chat_of, c.side_chat_of);
        assert_eq!(loaded.messages, c.messages);
        assert_eq!(source.messages.len(), 2);
        let legacy: Conversation = serde_json::from_value(before).unwrap();
        assert!(legacy.side_chat_of.is_none());
    }

    #[test]
    fn docked_controls_keep_drafts_pause_only_the_fork_and_confirm_deletion() {
        use crate::app_hover_test::{click, key, painted, rect_of, run_frame, test_ctx};
        let (ctx, t) = test_ctx(false, true);
        let source = format!("unit-side-panel-{:016x}", rand::random::<u64>());
        let mut app = App {
            screen: Screen::Chat(source.clone()),
            page: Page::Chats,
            input: "Main draft".into(),
            draft_key: source.clone(),
            ..Default::default()
        };
        app.settings.tabs = vec![source.clone()];
        app.sessions.insert(
            source.clone(),
            Session::start(
                Conversation {
                    id: source.clone(),
                    title: "Original".into(),
                    folder: crate::temp_dir(),
                    ..Default::default()
                },
                ctx.clone(),
            ),
        );
        app.open_side_chat(&source, &ctx);
        let side = app.side_chat.clone().unwrap();
        let mut time = 0.0;
        let mut frame = |app: &mut App, events| {
            run_frame(&ctx, vec2(1400.0, 800.0), &mut time, 0.05, events, |ui| {
                egui::Panel::top("test-tabs")
                    .exact_size(TABS_H)
                    .show(ui, |ui| app.tab_bar(ui, &t));
                app.conversation_pane(ui, &t);
                composer::dock(ui, "test-composer", &t, |ui| app.composer(ui, &t, &[]));
                egui::CentralPanel::default().show(ui, |ui| {
                    app.screen_view(ui, &t);
                });
            })
        };
        for _ in 0..3 {
            frame(&mut app, vec![]);
        }
        let out = frame(&mut app, vec![egui::Event::Text("Side draft".into())]);
        assert_eq!(out.viewport_output.len(), 1, "no native side window");
        assert_eq!(app.drafts[&side].0, "Side draft");
        assert_eq!(app.input, "Main draft");
        let input = ctx
            .read_response(Id::unique(("side-composer", &side)))
            .unwrap()
            .rect;
        let main = ctx.read_response(Id::unique("composer")).unwrap().rect;
        assert!(
            input.left() > main.right(),
            "side composer is docked on the right"
        );
        let image = egui::ColorImage::filled([4, 4], Color32::WHITE);
        frame(&mut app, vec![egui::Event::PasteImage(Arc::new(image))]);
        assert_eq!(app.drafts[&side].1.len(), 1);
        assert!(
            app.attachments.is_empty(),
            "paste attaches only to the focused pane"
        );
        for _ in 0..2 {
            frame(&mut app, vec![]);
        }
        let input = ctx
            .read_response(Id::unique(("side-composer", &side)))
            .unwrap()
            .rect;
        frame(
            &mut app,
            click(
                egui::pos2(
                    input.left() - 23.0,
                    input.bottom() - composer::COMPOSER_H + 48.0,
                ),
                egui::PointerButton::Primary,
            ),
        );
        assert!(app.sessions[&side].pause_on());
        assert!(!app.sessions[&source].pause_on());
        frame(&mut app, vec![key(Key::F, Modifiers::COMMAND)]);
        assert!(
            ctx.data(|d| d.get_temp::<find::Find>(Id::unique(("find", &side))))
                .unwrap()
                .open
        );
        assert!(
            !ctx.data(|d| d.get_temp::<find::Find>(Id::unique(("find", &source))))
                .unwrap()
                .open
        );
        frame(&mut app, click(main.center(), egui::PointerButton::Primary));
        frame(&mut app, vec![key(Key::F, Modifiers::COMMAND)]);
        assert!(
            ctx.data(|d| d.get_temp::<find::Find>(Id::unique(("find", &source))))
                .unwrap()
                .open
        );
        assert_ne!(
            ctx.read_response(Id::unique(("find-field", &source)))
                .unwrap()
                .rect,
            ctx.read_response(Id::unique(("find-field", &side)))
                .unwrap()
                .rect
        );
        let delete = ctx
            .read_response(Id::unique(("side-delete", &side)))
            .unwrap()
            .rect;
        let close = ctx
            .read_response(Id::unique(("side-close", &side)))
            .unwrap()
            .rect;
        assert_eq!(
            delete.right(),
            close.left(),
            "delete is immediately beside close"
        );
        frame(
            &mut app,
            click(delete.center(), egui::PointerButton::Primary),
        );
        assert!(app.side_deleting && app.sessions.contains_key(&side));
        let out = frame(&mut app, vec![]);
        let cancel = rect_of(&painted(&out), "Cancel");
        frame(
            &mut app,
            click(cancel.center(), egui::PointerButton::Primary),
        );
        assert!(!app.side_deleting && app.sessions.contains_key(&side));
        // (The closed dialog holds the pointer for one more frame.)
        frame(&mut app, vec![]);
        frame(
            &mut app,
            click(close.center(), egui::PointerButton::Primary),
        );
        assert!(app.side_chat.is_none() && app.sessions.contains_key(&side));
        app.open_side_chat(&source, &ctx);
        frame(&mut app, vec![key(Key::W, Modifiers::COMMAND)]);
        assert!(app.side_chat.is_none());
        assert_eq!(
            app.settings.tabs,
            vec![source.clone()],
            "Ctrl+W closes the focused side pane, not the source tab"
        );
        assert_eq!(app.drafts[&side].0, "Side draft");
        app.open_side_chat(&source, &ctx);
        for _ in 0..2 {
            frame(&mut app, vec![]);
        }
        frame(
            &mut app,
            click(delete.center(), egui::PointerButton::Primary),
        );
        let out = frame(&mut app, vec![]);
        let confirm = rect_of(&painted(&out), "Delete");
        frame(
            &mut app,
            click(confirm.center(), egui::PointerButton::Primary),
        );
        assert!(!app.sessions.contains_key(&side) && app.sessions.contains_key(&source));
        assert_eq!(app.input, "Main draft");
        app.delete_conversation(&source);
    }

    /// Split view: each side has its own message box and draft, Ctrl+W
    /// closes the side that has the keyboard, and it goes with its
    /// conversation.
    #[test]
    fn split_view_shows_another_conversation_with_its_own_draft() {
        use crate::app_hover_test::{key, run_frame, test_ctx};
        let (ctx, _) = test_ctx(false, true);
        let t = crate::workbench::theme();
        let ids = ["left", "right"].map(|s| format!("unit-split-{s}-{:016x}", rand::random::<u64>()));
        let [left, right] = &ids;
        let mut app = App { screen: Screen::Chat(left.clone()), page: Page::Chats, draft_key: left.clone(), ..Default::default() };
        app.settings.tabs = ids.to_vec();
        for id in &ids {
            let conv = Conversation { id: id.clone(), title: id.clone(), folder: crate::temp_dir(), ..Default::default() };
            app.sessions.insert(id.clone(), Session::start(conv, ctx.clone()));
        }
        assert_eq!(app.shown_pane(), None);
        app.split_with(left);
        assert_eq!(app.shown_pane(), None, "never beside itself");
        app.split_with(right);
        assert_eq!(app.shown_pane(), Some((right.clone(), false)));
        let mut time = 0.0;
        let mut frame = |app: &mut App, events| {
            run_frame(&ctx, vec2(1400.0, 800.0), &mut time, 0.05, events, |ui| {
                egui::Panel::top("test-tabs").exact_size(TABS_H).show(ui, |ui| app.tab_bar(ui, &t));
                app.conversation_pane(ui, &t);
                composer::dock(ui, "test-composer", &t, |ui| app.bench_composer(ui, &t));
                egui::CentralPanel::default().show(ui, |ui| {
                    app.screen_view(ui, &t);
                });
            })
        };
        for _ in 0..3 {
            frame(&mut app, vec![]);
        }
        frame(&mut app, vec![egui::Event::Text("To the right".into())]);
        assert_eq!((app.drafts[right].0.as_str(), app.input.as_str()), ("To the right", ""));
        let main = ctx.read_response(Id::unique("composer")).unwrap().rect;
        let pane = ctx.read_response(Id::unique(("side-composer", right.as_str()))).unwrap().rect;
        assert!(pane.left() > main.right() && (pane.width() - main.width()).abs() < 40.0, "side by side, about as wide: {main:?} {pane:?}");
        ctx.memory_mut(|m| m.request_focus(Id::unique("composer")));
        frame(&mut app, vec![]);
        frame(&mut app, vec![egui::Event::Text("To the left".into())]);
        assert_eq!((app.drafts[right].0.as_str(), app.input.as_str()), ("To the right", "To the left"));
        ctx.memory_mut(|m| m.request_focus(Id::unique(("side-composer", right.as_str()))));
        frame(&mut app, vec![]);
        frame(&mut app, vec![key(Key::W, Modifiers::COMMAND)]);
        assert_eq!(app.shown_pane(), None);
        assert_eq!(app.settings.tabs, ids, "only the pane closed");
        app.split_with(right);
        app.delete_conversation(right);
        assert_eq!(app.shown_pane(), None);
        app.delete_conversation(left);
    }

    #[test]
    fn reopening_reuses_session_and_drafts_and_deletion_cascades() {
        use crate::app_hover_test::{run_frame, test_ctx};
        let (ctx, t) = test_ctx(false, true);
        let source = format!("unit-side-source-{:016x}", rand::random::<u64>());
        let mut app = App {
            screen: Screen::Chat(source.clone()),
            page: Page::Chats,
            input: "Main draft".into(),
            draft_key: source.clone(),
            ..Default::default()
        };
        app.sessions.insert(
            source.clone(),
            Session::start(
                Conversation {
                    id: source.clone(),
                    title: "Original".into(),
                    folder: crate::temp_dir(),
                    ..Default::default()
                },
                ctx.clone(),
            ),
        );
        app.open_side_chat(&source, &ctx);
        let side = app.side_chat.clone().unwrap();
        let original_messages = app.sessions[&side].conv.lock().unwrap().messages.clone();
        assert_eq!(
            original_messages.last().unwrap()["content"][0]["text"],
            FORK_MESSAGE
        );
        app.drafts
            .insert(side.clone(), ("Side draft".into(), vec![]));
        let mut time = 0.0;
        for _ in 0..3 {
            run_frame(&ctx, vec2(1000.0, 800.0), &mut time, 0.05, vec![], |ui| {
                app.conversation_pane(ui, &t)
            });
        }
        assert_eq!(app.input, "Main draft");
        assert_eq!(app.draft_key, source);
        assert_eq!(app.drafts[&side].0, "Side draft");
        assert!(matches!(&app.screen, Screen::Chat(id) if id == &source));
        app.side_chat = None;
        app.open_side_chat(&source, &ctx);
        assert_eq!(app.side_chat.as_deref(), Some(side.as_str()));
        assert_eq!(app.sessions.len(), 2);
        assert_eq!(
            app.sessions[&side].conv.lock().unwrap().messages,
            original_messages
        );
        assert!(
            !app.sessions[&side].active(),
            "opening must not continue the source's work"
        );
        let saved = store::load_conversations()
            .into_iter()
            .find(|c| c.id == side)
            .expect("persisted fork");
        assert_eq!(saved.side_chat_of.as_deref(), Some(source.as_str()));
        app.delete_conversation(&side);
        assert!(app.sessions.contains_key(&source));
        assert!(app.side_chat.is_none() && !app.drafts.contains_key(&side));
        app.open_side_chat(&source, &ctx);
        let new_side = app.side_chat.clone().unwrap();
        assert_ne!(new_side, side);
        app.delete_conversation(&source);
        assert!(app.sessions.is_empty());
        assert!(
            !store::load_conversations()
                .iter()
                .any(|c| c.id == side || c.id == new_side || c.id == source)
        );
    }
}
