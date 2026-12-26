//! The Workbench look's dictation (`crate::dictation`), in the message box
//! (`workbench_composer.rs`): the microphone by send starts it. While it
//! listens, the words show where the cursor was, grey and italic, over a
//! foot with the dot scope between cancel and stop, send. Stop makes them
//! part of what is written; send sends it. It goes on in its own tab while
//! another is shown: a small box in the title bar then says so
//! (`dictation_widget`).

use super::*;
use crate::dictation::{Heard, How, claude, hex, scope::Scope};
use crate::workbench::{self as wb, glyph};
use std::sync::atomic::Ordering;

/// The message box's foot while it listens: room for the scope.
pub(crate) const FOOT_H: f32 = 52.0;

/// The box in the title bar, and where its right end is: by the window's
/// buttons.
const WIDGET: egui::Vec2 = vec2(208.0, 31.0);
const WIDGET_RIGHT: f32 = 150.0;
const WIDGET_GAP: f32 = 8.0;
/// How long it takes to come out, and to go.
const WIDGET_TIME: f32 = 0.24;

/// What is taken of the title bar's right end when the box is `out` (0 to 1)
/// of the way: the window's buttons, and the box as it pushes in.
pub(crate) fn widget_room(out: f32) -> f32 {
    WIDGET_RIGHT + (WIDGET.x + WIDGET_GAP) * out
}

/// A dictation under way.
pub(crate) struct Dictation {
    /// The tab it is for (`App::draft_key`), and the place of its cursor.
    tab: String,
    at: usize,
    heard: Arc<Heard>,
    scope: Scope,
    /// It is sent once its last words are written.
    send: bool,
    since: Instant,
    /// The pass its box was last drawn in.
    drawn: u64,
}

/// Hex's models, once asked for.
type Models = Arc<Mutex<Option<Result<Vec<hex::Model>, String>>>>;

/// How installing Hex ended, once it has.
type Installed = Arc<Mutex<Option<Result<(), String>>>>;

/// What dictation keeps for its menus.
#[derive(Default)]
pub(crate) struct Voice {
    pub(crate) now: Option<Dictation>,
    /// How far the box in the title bar is out, 0 to 1.
    pub(crate) out: f32,
    /// Hex was there when last looked for.
    there: Option<bool>,
    models: Option<Models>,
    /// Hex is being installed: how that ended.
    install: Option<Installed>,
}

/// `words` put into `text` at character `at`, with spaces where they need
/// them; and where they end.
fn put(text: &str, at: usize, words: &str) -> (String, usize) {
    let cut = text.char_indices().nth(at).map_or(text.len(), |(i, _)| i);
    let (before, after) = text.split_at(cut);
    if words.is_empty() {
        return (text.to_string(), at);
    }
    let lead = if before.is_empty() || before.ends_with(char::is_whitespace) { "" } else { " " };
    let gap = if after.is_empty() || after.starts_with(|c: char| c.is_whitespace() || ".,;:!?)".contains(c)) { "" } else { " " };
    let head = format!("{before}{lead}{words}");
    let end = head.chars().count();
    (format!("{head}{gap}{after}"), end)
}

impl App {
    /// The message box being drawn is dictated into.
    pub(crate) fn dictating_here(&self) -> bool {
        self.bench.voice.now.as_ref().is_some_and(|d| d.tab == self.draft_key)
    }

    /// Whether Claude writes dictations down, in Hex's place.
    fn by_claude(&self) -> bool {
        self.settings.dictation_model == claude::ID
    }

    /// Starts dictating at the cursor of message box `id`.
    fn start_dictation(&mut self, ctx: &egui::Context, id: Id) {
        self.stop_dictation(false);
        let s = &self.settings;
        let how = How { model: s.dictation_model.clone(), language: s.dictation_language.clone(), no_fillers: s.dictation_no_fillers };
        let end = self.input.chars().count();
        let at = TextEdit::load_state(ctx, id).and_then(|s| s.cursor.char_range()).map_or(end, |r| r.primary.index.0.min(end));
        self.hint = None;
        self.bench.voice.now = Some(Dictation {
            tab: self.draft_key.clone(),
            at,
            heard: crate::dictation::start(how, ctx),
            scope: Scope::default(),
            send: false,
            since: Instant::now(),
            drawn: ctx.cumulative_pass_nr(),
        });
        ctx.memory_mut(|m| m.surrender_focus(id));
    }

    /// Ends the dictation; its words come once the last are written.
    pub(crate) fn stop_dictation(&mut self, send: bool) {
        if let Some(d) = &mut self.bench.voice.now {
            d.send |= send;
            d.heard.stop.store(true, Ordering::Release);
        }
    }

    fn cancel_dictation(&mut self) {
        if let Some(d) = self.bench.voice.now.take() {
            d.heard.cancel.store(true, Ordering::Release);
        }
    }

    /// Every frame: a dictation that ended puts its words into what is
    /// written in its tab when its box isn't in sight, also while Home is
    /// over that tab (a box in sight takes its own, `take_dictation`).
    pub(crate) fn dictation_tick(&mut self, ctx: &egui::Context) {
        let Some(d) = &self.bench.voice.now else { return };
        let live = d.heard.live();
        if live.end.is_none() || ctx.cumulative_pass_nr() < d.drawn + 3 {
            return;
        }
        let (tab, at) = (d.tab.clone(), d.at);
        self.bench.voice.now = None;
        let words = live.words();
        if let Some(Err(e)) = &live.end {
            crate::view::toast(crate::view::Tone::Bad, &format!("Dictation: {e}"));
        }
        if words.is_empty() {
            return;
        }
        if tab == self.draft_key {
            self.input = put(&self.input, at, &words).0;
        } else if self.tab_open(&tab) {
            let draft = self.drafts.entry(tab).or_default();
            draft.0 = put(&draft.0, at, &words).0;
        }
    }

    fn tab_open(&self, tab: &str) -> bool {
        self.settings.tabs.iter().any(|t| t == tab) || self.sessions.contains_key(tab)
    }

    /// The end of the dictation into message box `id`: its words become
    /// part of what is written. True when it is to be sent now.
    pub(crate) fn take_dictation(&mut self, ctx: &egui::Context, id: Id) -> bool {
        if !self.dictating_here() {
            return false;
        }
        let Some(d) = &mut self.bench.voice.now else { return false };
        d.drawn = ctx.cumulative_pass_nr();
        let live = d.heard.live();
        let Some(end) = &live.end else { return false };
        let (at, send) = (d.at, d.send);
        self.bench.voice.now = None;
        let words = live.words();
        let (text, cursor) = put(&self.input, at, &words);
        self.input = text;
        match end {
            Err(e) => self.hint = Some(format!("Dictation: {e}")),
            Ok(()) if words.is_empty() => self.hint = Some("Dictation heard nothing".into()),
            Ok(()) => {}
        }
        let mut state = TextEdit::load_state(ctx, id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(cursor))));
        state.store(ctx, id);
        ctx.memory_mut(|m| m.request_focus(id));
        send && end.is_ok()
    }

    /// The keys of a dictation into the box being drawn, when nothing else
    /// has the keyboard: Enter sends it, Esc drops it; and Ctrl+D, which
    /// starts and stops one.
    pub(crate) fn dictation_keys(&mut self, ui: &Ui, id: Id) {
        let focus = ui.memory(|m| m.focused());
        let here = self.dictating_here();
        if !(focus == Some(id) || focus.is_none() && (here || !self.bench.pane)) {
            return;
        }
        let key = |k, m| ui.input_mut(|i| i.consume_key(m, k));
        if key(Key::D, Modifiers::COMMAND) {
            match here {
                true => self.stop_dictation(false),
                false if self.by_claude() || hex::exe().is_some() => self.start_dictation(ui.ctx(), id),
                false => {}
            }
        } else if here && key(Key::Enter, Modifiers::NONE) {
            self.stop_dictation(true);
        } else if here && key(Key::Escape, Modifiers::NONE) {
            self.cancel_dictation();
        }
    }

    /// In the message box in place of its text while it is dictated into:
    /// what was written, and at its cursor the words so far.
    pub(crate) fn dictation_text(&mut self, ui: &mut Ui, t: &Theme, margin: Margin, min_h: f32) -> egui::Response {
        let (words, note, at) = match &self.bench.voice.now {
            Some(d) => {
                let live = d.heard.live();
                (live.words(), live.note, d.at)
            }
            None => Default::default(),
        };
        let words = if !words.is_empty() { words } else if !note.is_empty() { note } else { "Listening…".into() };
        let (text, end) = put(&self.input, at, &words);
        let chars: Vec<char> = text.chars().collect();
        let from = end - words.chars().count();
        let font = egui::TextStyle::Body.resolve(ui.style());
        let ink = egui::TextFormat { font_id: font.clone(), color: t.ink, ..Default::default() };
        let said = egui::TextFormat { font_id: FontId::new(font.size, markdown::italic_family()), color: t.ink3, ..Default::default() };
        let mut job = egui::text::LayoutJob::default();
        for (range, format) in [(0..from, &ink), (from..end, &said), (end..chars.len(), &ink)] {
            let part: String = chars[range].iter().collect();
            if !part.is_empty() {
                job.append(&part, 0.0, format.clone());
            }
        }
        egui::Frame::new()
            .inner_margin(margin)
            .show(ui, |ui| {
                ui.set_min_height((min_h - margin.sum().y).max(0.0));
                ui.set_min_width(ui.available_width());
                ui.add(egui::Label::new(job).wrap().selectable(false))
            })
            .response
    }

    /// The box's foot (`rect` is the box) while it is dictated into: cancel,
    /// how long it has been, the scope, stop and send.
    pub(crate) fn dictation_foot(&mut self, ui: &mut Ui, t: &Theme, rect: Rect) {
        let y = rect.bottom() - FOOT_H / 2.0;
        let cell = |x: f32| Rect::from_center_size(egui::pos2(x, y), vec2(28.0, 28.0));
        let pane = format!("{}-", self.bench.salt);
        let ended = self.bench.voice.now.as_ref().is_some_and(|d| d.heard.stop.load(Ordering::Acquire));
        if wb::icon_btn(ui, t, cell(rect.left() + 23.0), &format!("{pane}voice-cancel"), glyph::CLOSE, false, "Drop it (Esc)") {
            return self.cancel_dictation();
        }
        let (send, stop) = (cell(rect.right() - 21.0), cell(rect.right() - 53.0));
        if ended {
            // The last words are being written.
            crate::composer::paint_spinner(ui.painter(), Rect::from_center_size(stop.center(), vec2(14.0, 14.0)), t.accent);
        } else {
            if wb::icon_btn(ui, t, stop, &format!("{pane}voice-stop"), glyph::STOP, false, "Stop, and keep the words (Ctrl+D)") {
                self.stop_dictation(false);
            }
            let resp = ui.interact(send, Id::unique(("voice-send", &pane)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            ui.painter().rect_filled(send, wb::R, if resp.hovered() { t.accent.gamma_multiply(0.85) } else { t.accent });
            wb::icon(ui.painter(), send.center(), glyph::ARROW_UPWARD, 14.0, t.bg);
            if resp.on_hover_text("Stop and send (Enter)").clicked() {
                self.stop_dictation(true);
            }
        }
        let Some(d) = &mut self.bench.voice.now else { return };
        let secs = d.since.elapsed().as_secs();
        let time = format!("{}:{:02}", secs / 60, secs % 60);
        let right = wb::text_right(ui, egui::pos2(stop.left() - 8.0, y), &time, 12.5, t.ink3).left();
        let scope = Rect::from_min_max(egui::pos2(rect.left() + 42.0, rect.bottom() - FOOT_H + 1.0), egui::pos2(right - 8.0, rect.bottom() - 3.0));
        if scope.width() > 80.0 {
            d.scope.show(ui, scope, if ended { 0.0 } else { d.heard.level() }, t.accent, oak_sdk::theme::mix(t.accent, Color32::WHITE, 0.65));
        }
        ui.ctx().request_repaint_after(Duration::from_millis(16));
    }

    /// Whether the box dictated into isn't in sight. (It is drawn each frame
    /// its box is; a tab just picked draws it in the next one.)
    fn dictating_away(&self, ctx: &egui::Context) -> bool {
        self.bench.voice.now.as_ref().is_some_and(|d| ctx.cumulative_pass_nr() >= d.drawn + 3)
    }

    /// How far the box in the title bar is out in this frame: it comes out of
    /// the window's right end, and what is left of it moves over as it does.
    pub(crate) fn dictation_out(&mut self, ctx: &egui::Context) {
        let away = self.dictating_away(ctx);
        self.bench.voice.out = ctx.animate_bool_with_time_and_easing(Id::unique("dictation-widget-out"), away, WIDGET_TIME, egui::emath::easing::cubic_out);
    }

    /// While the box dictated into isn't in sight: the scope, how long it
    /// has been and stop, in a small box at the right of the title bar, where no
    /// page has anything. A click goes back to its tab.
    pub(crate) fn dictation_widget(&mut self, ctx: &egui::Context, t: &Theme) {
        let (away, out) = (self.dictating_away(ctx), self.bench.voice.out);
        if self.bench.voice.now.is_some() && !away {
            ctx.request_repaint();
        }
        if out <= 0.0 {
            return;
        }
        let screen = ctx.content_rect();
        let full = Rect::from_min_size(egui::pos2(screen.right() - WIDGET_RIGHT - WIDGET.x, screen.top() + 6.0), WIDGET);
        let shown = full.with_min_x((full.right() - full.width() * out).round());
        let Some(d) = self.bench.voice.now.as_mut().filter(|_| away) else {
            // On its way back only the box is left.
            let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("dictation-widget-back")));
            p.rect(shown, wb::R, t.bg.gamma_multiply(out), Stroke::new(1.0, t.line.gamma_multiply(out)), egui::StrokeKind::Inside);
            return;
        };
        let ended = d.heard.stop.load(Ordering::Acquire);
        let level = if ended { 0.0 } else { d.heard.level() };
        let secs = d.since.elapsed().as_secs();
        let tab = d.tab.clone();
        let (mut back, mut stop) = (false, false);
        egui::Area::new(Id::unique("dictation-widget")).order(egui::Order::Foreground).fixed_pos(full.min).show(ctx, |ui| {
            ui.shrink_clip_rect(shown);
            ui.multiply_opacity(out);
            let (r, resp) = ui.allocate_exact_size(WIDGET, Sense::click());
            let lit = resp.hovered();
            ui.painter().rect(shown, wb::R, t.bg, Stroke::new(1.0, if lit { t.accent } else { t.line }), egui::StrokeKind::Inside);
            back = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Still dictating: go back to it").clicked();
            let end = Rect::from_center_size(egui::pos2(r.right() - 17.0, r.center().y), vec2(26.0, 26.0));
            if ended {
                // The last words are being written.
                crate::composer::paint_spinner(ui.painter(), Rect::from_center_size(end.center(), vec2(14.0, 14.0)), t.accent);
            } else {
                stop = wb::icon_btn(ui, t, end, "voice-widget-stop", glyph::STOP, false, "Stop, and keep the words");
            }
            let left = wb::text_right(ui, egui::pos2(end.left() - 5.0, r.center().y), &format!("{}:{:02}", secs / 60, secs % 60), 12.5, t.ink3).left();
            let scope = Rect::from_min_max(r.min + vec2(8.0, 2.0), egui::pos2(left - 7.0, r.bottom() - 2.0));
            d.scope.show(ui, scope, level, t.accent, oak_sdk::theme::mix(t.accent, Color32::WHITE, 0.65));
        });
        ctx.request_repaint_after(Duration::from_millis(16));
        if stop {
            self.stop_dictation(false);
        } else if back && self.tab_open(&tab) {
            if crate::workbench_new::is_new(&tab) { self.show_new(tab) } else { self.open(tab) }
        }
    }

    /// The microphone, left of send: a click starts dictating, a right
    /// click picks how. Without Hex, a click offers to install it.
    pub(crate) fn mic_button(&mut self, ui: &mut Ui, t: &Theme, r: Rect, id: Id) {
        let resp = ui.interact(r, Id::unique(("bench-mic", &self.bench.salt)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let there = self.by_claude() || *self.bench.voice.there.get_or_insert_with(|| hex::exe().is_some());
        let installing = self.installing_hex();
        if resp.hovered() {
            ui.painter().rect_filled(r, wb::R, wb::hover());
        }
        wb::icon(ui.painter(), r.center(), glyph::MIC, 14.0, if resp.hovered() { t.ink } else { t.ink2 });
        if !there {
            let resp = resp.on_hover_text("Dictate");
            egui::Popup::menu(&resp).width(270.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                ui.set_max_width(270.0);
                self.install_hex(ui, t, installing);
                ui.add_space(6.0);
                ui.separator();
                if self.claude_row(ui, t) {
                    ui.close();
                }
            });
            return;
        }
        let resp = resp.on_hover_text("Dictate (Ctrl+D). Right-click to pick the speech model");
        if resp.clicked() {
            self.start_dictation(ui.ctx(), id);
        }
        egui::Popup::context_menu(&resp).width(260.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| self.voice_menu(ui, t));
    }

    /// Whether Hex is being installed; what came of it is taken note of.
    fn installing_hex(&mut self) -> bool {
        let Some(i) = &self.bench.voice.install else { return false };
        let Some(end) = i.lock().unwrap().take() else { return true };
        self.bench.voice.install = None;
        self.bench.voice.there = None;
        if let Err(e) = end {
            self.hint = Some(e);
        }
        false
    }

    fn install_hex(&mut self, ui: &mut Ui, t: &Theme, installing: bool) {
        ui.add(egui::Label::new("Dictation uses Hex, a free program that turns speech into text on this computer. Nothing you say leaves it.").wrap().halign(egui::Align::LEFT));
        ui.add_space(6.0);
        if installing {
            crate::widgets::working(ui, t, "Installing Hex…");
        } else if ui.button("Install Hex").on_hover_text("Runs its installer from anoma.ly, for you only").clicked() {
            let (done, ctx) = (Arc::new(Mutex::new(None)), ui.ctx().clone());
            self.bench.voice.install = Some(done.clone());
            std::thread::spawn(move || {
                let r = hex::install();
                *done.lock().unwrap() = Some(r);
                ctx.request_repaint();
            });
        }
    }

    /// The choice of Claude to write dictations down; true when it was just
    /// picked.
    fn claude_row(&mut self, ui: &mut Ui, t: &Theme) -> bool {
        let there = crate::api::has_voice_login();
        let on = self.by_claude();
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width().min(312.0), 30.0), if there { Sense::click() } else { Sense::hover() });
        if on || resp.hovered() && there {
            ui.painter().rect_filled(r, 4.0, if on { wb::selected() } else { t.tool_hover });
        }
        let side = wb::text_right(ui, egui::pos2(r.right() - 10.0, r.center().y), if there { "Online" } else { "Needs a Claude plan" }, 12.0, if there { t.accent } else { t.ink4 });
        wb::text(ui, egui::pos2(r.left() + 10.0, r.center().y), "Claude", 13.5, side.left() - r.left() - 20.0, if there { t.ink } else { t.ink4 });
        let resp = resp.on_hover_text("What you say goes to Anthropic, the way Claude Code's voice mode sends it, on your Claude login. It isn't a public service, so it may stop working");
        if there && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !on {
            self.settings.dictation_model = claude::ID.into();
            store::save_settings(&self.settings);
            return true;
        }
        false
    }

    /// The language dictated in, out of `knows`; true when it changed.
    fn language_menu(&mut self, ui: &mut Ui, knows: &[String]) -> bool {
        let now = if knows.contains(&self.settings.dictation_language) { self.settings.dictation_language.clone() } else { "en".into() };
        let mut changed = false;
        ui.menu_button(format!("Language: {now}"), |ui| {
            ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                for l in knows {
                    if ui.selectable_label(*l == now, l).clicked() {
                        self.settings.dictation_language = l.clone();
                        changed = true;
                    }
                }
            });
        });
        changed
    }

    /// Hex's speech models and the picked one's language; true when either
    /// changed.
    fn hex_models(&mut self, ui: &mut Ui, t: &Theme, by_claude: bool) -> bool {
        let mut changed = false;
        let models = self.bench.voice.models.get_or_insert_with(|| {
            let (got, ctx) = (Models::default(), ui.ctx().clone());
            let to = got.clone();
            std::thread::spawn(move || {
                let r = hex::catalog();
                *to.lock().unwrap() = Some(r);
                ctx.request_repaint();
            });
            got
        });
        let models = models.lock().unwrap().clone();
        match models {
            None => crate::widgets::working(ui, t, "Asking Hex…"),
            Some(Err(e)) => {
                ui.label(RichText::new(e).small().color(t.error));
                self.bench.voice.models = None;
            }
            Some(Ok(list)) => {
                let on = if by_claude { String::new() } else { hex::pick(&list, &self.settings.dictation_model) };
                // (The ones that are here first.)
                let mut order: Vec<&hex::Model> = list.iter().collect();
                order.sort_by_key(|m| !m.installed);
                ScrollArea::vertical().id_salt("voice-models").max_height(30.0 * 9.0).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for m in order {
                        let (r, resp) = ui.allocate_exact_size(vec2(312.0, 30.0), Sense::click());
                        if m.id == on || resp.hovered() {
                            ui.painter().rect_filled(r, 4.0, if m.id == on { wb::selected() } else { t.tool_hover });
                        }
                        let size = if m.installed { "Ready".to_string() } else { format!("{:.0} MB", m.download_bytes as f64 / 1e6) };
                        let side = wb::text_right(ui, egui::pos2(r.right() - 10.0, r.center().y), &size, 12.0, if m.installed { t.accent } else { t.ink4 });
                        wb::text(ui, egui::pos2(r.left() + 10.0, r.center().y), &m.name, 13.5, side.left() - r.left() - 20.0, t.ink);
                        let tip = format!("{}\n{}", m.name, if m.installed { "On this computer" } else { "Downloaded when you first dictate with it" });
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip).clicked() {
                            self.settings.dictation_model = m.id.clone();
                            changed = true;
                        }
                    }
                });
                let knows = list.iter().find(|m| m.id == on).map(|m| m.languages.clone()).unwrap_or_default();
                if knows.len() > 1 {
                    ui.separator();
                    changed |= self.language_menu(ui, &knows);
                }
            }
        }
        changed
    }

    /// The speech model, its language, and whether "um" is left out.
    fn voice_menu(&mut self, ui: &mut Ui, t: &Theme) {
        ui.set_width(320.0);
        let mut changed = false;
        caption(ui, "Written down by", t.ink3);
        self.claude_row(ui, t);
        let by_claude = self.by_claude();
        if by_claude {
            ui.add(egui::Label::new(RichText::new("What you say goes to Anthropic. Claude Code's voice mode works this way, but it isn't a public service and may stop working.").small().color(t.ink3)).wrap().halign(egui::Align::LEFT));
        }
        ui.add_space(4.0);
        caption(ui, "Or on this computer, by Hex", t.ink3);
        if !*self.bench.voice.there.get_or_insert_with(|| hex::exe().is_some()) {
            let installing = self.installing_hex();
            self.install_hex(ui, t, installing);
        } else {
            changed |= self.hex_models(ui, t, by_claude);
        }
        if by_claude {
            ui.separator();
            changed |= self.language_menu(ui, &claude::LANGUAGES.map(String::from));
        }
        ui.separator();
        changed |= ui.checkbox(&mut self.settings.dictation_no_fillers, "Leave out um and uh").changed();
        if changed {
            store::save_settings(&self.settings);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_go_in_with_their_spaces() {
        assert_eq!(put("", 0, "Hello there."), ("Hello there.".into(), 12));
        assert_eq!(put("One two", 3, "and a half"), ("One and a half two".into(), 14));
        assert_eq!(put("Größe ", 6, "zählt"), ("Größe zählt".into(), 11));
        assert_eq!(put("Fix, please", 3, "it"), ("Fix it, please".into(), 6));
        assert_eq!(put("As it was", 4, ""), ("As it was".into(), 4));
    }

    /// Stopped from Home, it ends there: its words wait in the tab under
    /// Home, or in the one they were for.
    #[test]
    fn it_ends_out_of_sight() {
        let ctx = eframe::egui::Context::default();
        for (tab, shown, draft) in [("a", "One two", ""), ("b", "One", "two")] {
            let mut app = App { draft_key: "a".into(), input: "One".into(), ..App::default() };
            app.settings.tabs = vec!["a".into(), "b".into()];
            let heard = Arc::new(Heard::ended("two"));
            app.bench.voice.now = Some(Dictation { tab: tab.into(), at: 3, heard, scope: Scope::default(), send: false, since: Instant::now(), drawn: 0 });
            for _ in 0..5 {
                let mut out = ctx.run_ui(Default::default(), |ui| app.dictation_tick(ui.ctx()));
                out.textures_delta.clear();
            }
            assert!(app.bench.voice.now.is_none());
            assert_eq!((app.input.as_str(), app.drafts.get("b").map_or("", |d| d.0.as_str())), (shown, draft));
        }
    }
}
