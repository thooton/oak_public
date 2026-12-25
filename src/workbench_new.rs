//! The Workbench look's New tabs and the temporary chat (`workbench.rs`).
//!
//! `+` makes a tab of its own, "New tab", as a browser does: there can be
//! several, each with what is being written in it and what it would start
//! (`Choice`), and sending turns that tab into the conversation. Their ids
//! are `new:<n>` in `settings.tabs`; `State::new_tab` is the one
//! `Screen::New` shows.
//!
//! The temporary chat is one chat (`TEMPORARY` starts its id) kept out of
//! every list of conversations until it is cleared.

use super::*;
use crate::composer::transcript_x;
use crate::new_screen::Here;
use crate::session_box::{BoxActions, SessionInfo};
use crate::workbench::{self as wb, glyph};
use std::path::{Path, PathBuf};

const NEW: &str = "new:";
/// How the temporary chat's id starts.
const TEMPORARY: &str = "temporary-";

/// `id` is a New tab's.
pub(crate) fn is_new(id: &str) -> bool {
    id.starts_with(NEW)
}

/// `id` is the temporary chat's.
pub(crate) fn is_temporary(id: &str) -> bool {
    id.starts_with(TEMPORARY)
}

/// Where conversations without a folder of the user's work: each in a
/// folder of its own here.
fn work_dir() -> PathBuf {
    store::dir().join("work")
}

/// `folder` is one Oak made for a conversation without one.
pub(crate) fn is_own_folder(folder: &Path) -> bool {
    folder.parent().is_some_and(|p| p == work_dir())
}

/// The folder of conversation `id`, which has none of the user's.
pub(crate) fn work_folder(id: &str) -> PathBuf {
    work_dir().join(id)
}

/// What a New tab would start: the New screen's rows, kept for each tab
/// while another is shown.
#[derive(Clone)]
pub(crate) struct Choice {
    folder: String,
    provider: Option<api::Provider>,
    model: String,
    effort: String,
    role: String,
    tools: tools::Policy,
    here: Here,
    kind: Option<String>,
    cloud: Option<cloud::Provider>,
    name: String,
}

/// What can be started, as the picker at the right under the box has it.
#[derive(Clone, PartialEq)]
enum Kind {
    Here(Here),
    Cloud(cloud::Provider),
    Plugin(String),
}

impl App {
    fn choice(&self) -> Choice {
        let s = &self.settings;
        Choice {
            folder: s.folder.clone(),
            provider: s.provider,
            model: s.model.clone(),
            effort: s.effort.clone(),
            role: s.role.clone(),
            tools: s.tool_policy.clone(),
            here: self.new_here,
            kind: self.new_kind.clone(),
            cloud: self.new_cloud.then_some(self.new_provider),
            name: self.new_super_name.clone(),
        }
    }

    fn set_choice(&mut self, c: Choice) {
        let s = &mut self.settings;
        (s.folder, s.provider, s.model, s.effort, s.role, s.tool_policy) = (c.folder, c.provider, c.model, c.effort, c.role, c.tools);
        (self.new_here, self.new_kind, self.new_super_name) = (c.here, c.kind, c.name);
        self.new_cloud = c.cloud.is_some();
        if let Some(p) = c.cloud {
            self.new_provider = p;
        }
    }

    /// The tab shown (behind Home or Settings, the one to come back to).
    pub(crate) fn current_tab(&self) -> Option<&str> {
        match &self.screen {
            Screen::Chat(id) => Some(id),
            Screen::New => Some(self.bench.new_tab.as_str()).filter(|k| wb::on() && self.settings.tabs.iter().any(|t| t == k)),
        }
    }

    /// Shows New tab `key`, with what it was set to start. One shown for
    /// the first time starts what the last one was set to, as an agent.
    pub(crate) fn show_new(&mut self, key: String) {
        if self.bench.choice_of != key {
            let was = std::mem::replace(&mut self.bench.choice_of, key.clone());
            if self.settings.tabs.contains(&was) {
                let c = self.choice();
                self.bench.choices.insert(was, c);
            }
            let c = self.bench.choices.remove(&key).unwrap_or_else(|| Choice { here: Here::Folder, kind: None, cloud: None, name: String::new(), ..self.choice() });
            self.set_choice(c);
        }
        self.bench.new_tab = key;
        self.screen = Screen::New;
        self.page = Page::Chats;
    }

    /// + and Ctrl+T: one more New tab, shown.
    pub(crate) fn add_new_tab(&mut self) {
        let n = self.settings.tabs.iter().filter_map(|t| t.strip_prefix(NEW)?.parse::<u64>().ok()).max().unwrap_or(0) + 1;
        let key = format!("{NEW}{n}");
        // (A closed one's leftovers aren't this one's.)
        self.closed_tabs.retain(|(_, id)| *id != key);
        self.drafts.remove(&key);
        self.last_sent.remove(&key);
        self.bench.choices.remove(&key);
        if self.draft_key == key {
            self.draft_key.clear();
            self.input.clear();
            self.attachments.clear();
        }
        if self.bench.choice_of == key {
            self.bench.choice_of.clear();
        }
        self.settings.tabs.push(key.clone());
        self.show_new(key);
        store::save_settings(&self.settings);
    }

    /// Something shows the New screen by itself: it gets a tab.
    pub(crate) fn keep_new_tab(&mut self) {
        if wb::on() && matches!(self.screen, Screen::New) && self.page == Page::Chats && self.current_tab().is_none() {
            self.add_new_tab();
        }
    }

    /// The place of the New tab shown, when nothing is written in it: what
    /// is opened next takes its place, as a page does in a browser.
    pub(crate) fn blank_new_tab(&self) -> Option<usize> {
        let blank = wb::on() && self.page == Page::Chats && matches!(self.screen, Screen::New) && self.draft_key == self.bench.new_tab && self.input.trim().is_empty() && self.attachments.is_empty();
        self.settings.tabs.iter().position(|t| blank && *t == self.bench.new_tab)
    }

    /// New tab `key` became `id` (its message was sent): the conversation's
    /// tab takes its place.
    pub(crate) fn fill_new_tab(&mut self, key: &str, id: &str) {
        if !is_new(key) || is_new(id) || !self.settings.tabs.iter().any(|t| t == key) {
            return;
        }
        self.settings.tabs.retain(|t| t != id);
        if let Some(i) = self.settings.tabs.iter().position(|t| t == key) {
            self.settings.tabs[i] = id.to_string();
        }
        self.bench.choices.remove(key);
        store::save_settings(&self.settings);
    }

    /// Something is written in New tab `key`, so closing it is worth
    /// taking back.
    pub(crate) fn new_tab_written(&self, key: &str) -> bool {
        self.drafts.contains_key(key) || (self.draft_key == key && (!self.input.trim().is_empty() || !self.attachments.is_empty()))
    }

    fn kind_now(&self) -> Kind {
        match (self.new_kind(), self.new_cloud) {
            (Some(k), _) => Kind::Plugin(k.id()),
            (None, true) => Kind::Cloud(self.new_provider),
            (None, false) => Kind::Here(self.new_here),
        }
    }

    /// The kinds, each with its name, what it is and why it can't be
    /// picked, if it can't.
    fn kinds(&self, ctx: &egui::Context) -> Vec<(Kind, String, String, Option<String>)> {
        let mut out: Vec<(Kind, String, String, Option<String>)> = [
            (Here::Folder, "Agent", "Works with files, commands and tools"),
            (Here::Chat, "Chat", "Web search only, no files or commands"),
            (Here::Super, "Super agent", "Has a name and runs agents of its own"),
            (Here::Code, "Code Mode", "Works by running JavaScript"),
            (Here::MiniSwe, "Mini SWE", "One Bash tool and a short prompt"),
            (Here::Skydive, "Skydive", "Controls your desktop, by voice too"),
        ]
        .into_iter()
        .map(|(h, name, what)| {
            let off = (h == Here::Code && !crate::code_mode::available(ctx)).then(|| format!("Needs Node.js {} or later", crate::code_mode::NODE_MIN));
            (Kind::Here(h), name.to_string(), what.to_string(), off)
        })
        .collect();
        out.extend(cloud::Provider::all().into_iter().map(|p| (Kind::Cloud(p), p.name().to_string(), p.tip().to_string(), None)));
        out.extend(plugins::parts().new_kinds.iter().map(|k| (Kind::Plugin(k.id()), k.label(), k.tip(), None)));
        out
    }

    /// The New tab: what to work on, the message box in the page's middle,
    /// and under it the model and effort and what kind of conversation it
    /// starts; whatever else that kind asks for comes below.
    pub(crate) fn bench_new(&mut self, ui: &mut Ui, t: &Theme) {
        let area = ui.max_rect();
        snow(ui, t, area);
        let key = self.bench.new_tab.clone();
        ScrollArea::vertical().id_salt(("bench-new", &key)).auto_shrink([false, false]).show(ui, |ui| {
            let r = ui.available_rect_before_wrap();
            let col = transcript_x(area.x_range());
            let mid = area.center().x;
            let mut y = r.top().round() + (area.height() * 0.2).max(24.0).round();
            wb::paint_logo(ui.painter(), Rect::from_center_size(egui::pos2(mid, y + 24.0), vec2(46.0, 46.0)));
            y += 76.0;
            let kind = self.kind_now();
            let title = self.new_kind().map_or_else(|| "What do you want to do?".to_string(), |k| k.heading());
            let bold = FontId::new(20.0, egui::FontFamily::Name(markdown::BOLD_FAMILY.into()));
            ui.painter().text(egui::pos2(mid, y), Align2::CENTER_CENTER, title, bold, t.ink);
            y += 26.0;
            if matches!(&kind, Kind::Here(h) if *h != Here::Chat) {
                self.place_picker(ui, t, egui::pos2(mid, y + 14.0));
            }
            y += 32.0;
            let below = Rect::from_min_max(egui::pos2(area.left(), y), egui::pos2(area.right(), y + 400.0));
            let used = ui.scope_builder(UiBuilder::new().max_rect(below), |ui| self.bench_composer(ui, t)).response.rect;
            let form = Rect::from_x_y_ranges(col.min + 14.0..=col.max - 14.0, used.bottom() + 14.0..=used.bottom() + 4000.0);
            ui.scope_builder(UiBuilder::new().max_rect(form), |ui| {
                self.new_form(ui, t, &kind, area.height());
                ui.add_space(24.0);
            });
        });
    }

    /// Where it works: a word under the title, and its picker (no folder,
    /// the folders used lately, or another).
    fn place_picker(&mut self, ui: &mut Ui, t: &Theme, at: egui::Pos2) {
        let folder = self.settings.folder.trim().to_string();
        let (lead, name) = match Path::new(&folder).file_name() {
            _ if folder.is_empty() => ("Work", "without a folder".to_string()),
            Some(n) => ("Work in", n.to_string_lossy().into_owned()),
            None => ("Work in", folder.clone()),
        };
        let (font, bold) = (FontId::proportional(14.0), FontId::new(14.0, egui::FontFamily::Name(markdown::BOLD_FAMILY.into())));
        let name = crate::widgets::clip_width(ui, &name, &bold, 360.0);
        let (a, b) = (crate::widgets::text_width(ui, lead, &font), crate::widgets::text_width(ui, &name, &bold));
        let w = a + 5.0 + b + 22.0;
        let r = Rect::from_center_size(at, vec2(w + 20.0, 28.0));
        let resp = ui.interact(r, Id::unique("bench-place"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
        if open || resp.hovered() {
            ui.painter().rect_filled(r, 4.0, wb::hover());
        }
        let x = r.left() + 10.0;
        wb::text(ui, egui::pos2(x, at.y), lead, 14.0, a + 2.0, t.ink3);
        wb::bold(ui, egui::pos2(x + a + 5.0, at.y), &name, 14.0, b + 2.0, t.ink);
        wb::icon(ui.painter(), egui::pos2(r.right() - 17.0, at.y), glyph::EXPAND_MORE, 13.0, t.ink3);
        let resp = if folder.is_empty() { resp.on_hover_text("It gets a folder of its own to work in, among Oak's files") } else { resp.on_hover_text(&folder) };
        let seen = self.seen(ui.ctx());
        let pick = egui::Popup::menu(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).align(egui::RectAlign::BOTTOM).show(|ui| places(ui, t, &seen.rows, &folder));
        if let Some(f) = pick.and_then(|p| p.inner) {
            self.settings.folder = f;
            self.hint = None;
            store::save_settings(&self.settings);
        }
    }

    /// Under a New tab's message box: the model and effort at the left, the
    /// kind of conversation at the right.
    pub(crate) fn new_row(&mut self, ui: &mut Ui, t: &Theme, r: Rect) {
        let kind = self.kind_now();
        let kinds = self.kinds(ui.ctx());
        let mut right = r.right();
        if let Some((_, name, _, _)) = kinds.iter().find(|k| k.0 == kind) {
            let w = crate::widgets::text_width(ui, name, &FontId::proportional(13.5)) + 34.0;
            let b = Rect::from_min_max(egui::pos2(r.right() - w - 4.0, r.top() + 3.0), egui::pos2(r.right() - 4.0, r.bottom() - 3.0));
            let resp = ui.interact(b, Id::unique("bench-kind"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let lit = resp.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
            if lit {
                ui.painter().rect_filled(b, 4.0, wb::hover());
            }
            wb::text(ui, egui::pos2(b.left() + 8.0, b.center().y), name, 13.5, w, if lit { t.ink } else { t.ink2 });
            wb::icon(ui.painter(), egui::pos2(b.right() - 13.0, b.center().y), glyph::EXPAND_MORE, 12.0, t.ink3);
            right = b.left() - 8.0;
            let pick = egui::Popup::menu(&resp).align(egui::RectAlign::BOTTOM_END).show(|ui| {
                let mut pick = None;
                ui.spacing_mut().item_spacing.y = 0.0;
                ScrollArea::vertical().max_height((ui.ctx().content_rect().bottom() - b.bottom() - 40.0).max(200.0)).auto_shrink([true, true]).show(ui, |ui| {
                    for (k, name, what, off) in &kinds {
                        if menu_row(ui, t, 290.0, None, name, off.as_deref().unwrap_or(what), *k == kind, off.is_none()) {
                            pick = Some(k.clone());
                        }
                    }
                });
                pick
            });
            if let Some(k) = pick.and_then(|p| p.inner) {
                self.hint = None;
                (self.new_cloud, self.new_kind) = (matches!(k, Kind::Cloud(_)), None);
                match k {
                    Kind::Here(h) => self.new_here = h,
                    Kind::Cloud(p) => self.new_provider = p,
                    Kind::Plugin(id) => self.new_kind = Some(id),
                }
            }
        }
        if !matches!(kind, Kind::Here(_)) {
            return;
        }
        let models = match &*self.models.lock().unwrap() {
            Some(Ok(list)) => Ok(Some(list.clone())),
            Some(Err(e)) => Err(e.clone()),
            None => Ok(None),
        };
        let mut x = r.left() + 6.0;
        let list = match models {
            Ok(Some(list)) => list,
            Ok(None) => {
                wb::text(ui, egui::pos2(x + 8.0, r.center().y), "Loading models…", 13.5, right - x, t.ink3);
                return;
            }
            Err(e) => {
                let room = right - x;
                let resp = wb::status_word(ui, t, &mut x, r, "Couldn't load the models. Try again", "models-retry", room, t.error);
                if resp.on_hover_text(e).clicked() {
                    self.fetch_models(ui.ctx());
                }
                return;
            }
        };
        let list = self.fit_model(list);
        let info = SessionInfo::new(None, &self.settings, list, |m| self.model_name(m));
        let mut act = BoxActions::default();
        let name = if info.model.is_empty() { "Pick a model".to_string() } else { info.model.clone() };
        let model = wb::status_word(ui, t, &mut x, r, &name, "new-model", r.width() * 0.4, t.ink).on_hover_text(info.provider.name());
        egui::Popup::menu(&model).width(190.0).show(|ui| {
            crate::session_box::provider_menu(ui, t, &info, &mut act);
            if let Some(e) = api::claude_models_error() {
                ui.separator();
                if ui.button("Load Claude's models again").on_hover_text(e).clicked() {
                    self.fetch_models(ui.ctx());
                }
            }
        });
        if !info.efforts.is_empty() {
            let effort = wb::status_word(ui, t, &mut x, r, &info.effort, "new-effort", 90.0, t.ink2).on_hover_text("Effort");
            egui::Popup::menu(&effort).width(120.0).show(|ui| crate::session_box::effort_menu(ui, t, &info, &mut act));
        }
        self.box_actions(ui.ctx(), t, "", &info, act);
    }

    /// The models that can run the kind picked; the one picked becomes one
    /// of them when it isn't.
    fn fit_model(&mut self, mut list: Vec<api::Model>) -> Vec<api::Model> {
        let here = self.new_here;
        list.retain(|m| {
            agent::chat_refuses_provider(here == Here::Chat, m.provider).is_none()
                && agent::code_mode_refuses_provider(here == Here::Code, m.provider).is_none()
                && (here != Here::MiniSwe || agent::mini_swe::refuses_provider(m.provider).is_none())
        });
        let provider = self.settings.provider.unwrap_or_else(|| api::Provider::of(&self.settings.model));
        if !list.iter().any(|m| m.id == self.settings.model && m.provider == provider)
            && let Some(m) = list.iter().find(|m| m.provider == provider).or(list.first())
        {
            (self.settings.provider, self.settings.model) = (Some(m.provider), m.id.clone());
            store::save_settings(&self.settings);
        }
        list
    }

    /// What else the kind picked asks for or says, under the message box.
    fn new_form(&mut self, ui: &mut Ui, t: &Theme, kind: &Kind, height: f32) {
        let note = |ui: &mut Ui, s: &str| {
            ui.add(egui::Label::new(RichText::new(s).small().color(t.ink3)).wrap());
        };
        match kind {
            Kind::Plugin(_) => {
                if let Some(k) = self.new_kind() {
                    k.form(ui, self);
                }
                return;
            }
            Kind::Cloud(provider) => {
                crate::cloud_view::cloud_new_info(ui, t, *provider);
                if let Some(backend) = plugins::parts().cloud_backends.iter().find(|b| !provider.is_own() && b.id() == provider.id()) {
                    ui.add_space(8.0);
                    backend.form(ui, self);
                }
                return;
            }
            Kind::Here(Here::Chat) => return,
            Kind::Here(Here::Skydive) => {
                note(ui, "Opens a small bar at the top of your first monitor. Send a message, or start it and talk.");
                ui.add_space(8.0);
                if ui.button("Start Skydive").clicked() {
                    let ctx = ui.ctx().clone();
                    self.start_conversation(String::new(), vec![], None, &ctx);
                }
                return;
            }
            Kind::Here(Here::Super) => {
                caption(ui, "Name", t.ink3);
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 90.0).min(320.0);
                    crate::text_menu::add(ui, TextEdit::singleline(&mut self.new_super_name).desired_width(w).char_limit(40).hint_text("e.g. Release train"));
                    if ui.button("Create").on_hover_text("Or send its first message").clicked() {
                        let ctx = ui.ctx().clone();
                        self.start_conversation(String::new(), vec![], None, &ctx);
                    }
                });
                self.freebuff_tools_row(ui, t);
                return;
            }
            Kind::Here(Here::Folder | Here::Code | Here::MiniSwe) => {}
        }
        // Who it is and which tools it has: rarely changed, so shut until
        // asked for.
        let id = Id::unique("bench-new-options");
        let open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        let (r, resp) = ui.allocate_exact_size(vec2(88.0, 24.0), Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let ink = if resp.hovered() { t.ink } else { t.ink3 };
        crate::widgets::chevron(ui.painter(), egui::pos2(r.left() + 5.0, r.center().y), open, ink);
        wb::text(ui, egui::pos2(r.left() + 16.0, r.center().y), "Options", 13.0, 80.0, ink);
        if resp.on_hover_text("System prompt and tools").clicked() {
            ui.data_mut(|d| d.insert_temp(id, !open));
        }
        if !open {
            return;
        }
        ui.add_space(8.0);
        let mini_swe = self.new_here == Here::MiniSwe;
        self.freebuff_tools_row(ui, t);
        if mini_swe {
            note(ui, "Uses the Mini SWE prompt and one Bash tool. Commands run on this computer, not in a sandbox.");
        } else if !self.new_freebuff_native() {
            self.role_row(ui, t);
        }
        ui.add_space(12.0);
        self.new_tools(ui, height);
    }

    // ------------------------------------------------------ temporary chat

    /// Shows the temporary chat, starting it when there is none.
    pub(crate) fn open_temporary(&mut self, ctx: &egui::Context) {
        let there = self.sessions.keys().find(|id| is_temporary(id)).cloned();
        let id = match there {
            Some(id) => id,
            None => {
                let (provider, model) = self.temporary_model();
                self.start_temporary(provider, model, self.settings.effort.clone(), ctx)
            }
        };
        self.open(id);
    }

    /// The model it starts with: the last one picked, if chats can have it.
    fn temporary_model(&self) -> (api::Provider, String) {
        let provider = self.settings.provider.unwrap_or_else(|| api::Provider::of(&self.settings.model));
        if agent::chat_refuses_provider(true, provider).is_some()
            && let Some(Ok(list)) = &*self.models.lock().unwrap()
            && let Some(m) = list.iter().find(|m| agent::chat_refuses_provider(true, m.provider).is_none())
        {
            return (m.provider, m.id.clone());
        }
        (provider, self.settings.model.clone())
    }

    fn start_temporary(&mut self, provider: api::Provider, model: String, effort: String, ctx: &egui::Context) -> String {
        let now = api::now_ms();
        let conv = Conversation {
            id: format!("{TEMPORARY}{now}"),
            title: "Temporary chat".into(),
            titled: true,
            provider: Some(provider),
            effort: agent::effort_for(&model, &effort),
            model,
            chat: true,
            last_message_at: now,
            rolling: rolling::State { off: !self.settings.rolling, ..Default::default() },
            ..Default::default()
        };
        let id = conv.id.clone();
        self.sessions.insert(id.clone(), Session::start(conv, ctx.clone()));
        id
    }

    /// The line over the temporary chat: what it is, and clearing it.
    pub(crate) fn temporary_bar(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(id) = self.current_tab().filter(|id| is_temporary(id) && self.sessions.contains_key(*id)).map(str::to_string) else { return };
        let mut clear = false;
        egui::Panel::top("bench-temporary").exact_size(40.0).frame(egui::Frame::new().fill(t.bg)).show_separator_line(false).show(ui, |ui| {
            let r = ui.max_rect();
            ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, t.line));
            wb::icon(ui.painter(), egui::pos2(r.left() + 26.0, r.center().y), glyph::CHAT_DASHED, 13.0, t.ink2);
            let b = Rect::from_min_max(egui::pos2(r.right() - 92.0, r.center().y - 14.0), egui::pos2(r.right() - 12.0, r.center().y + 14.0));
            let resp = ui.interact(b, Id::unique("bench-temporary-clear"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.hovered() {
                ui.painter().rect_filled(b, 4.0, wb::hover());
            }
            wb::icon(ui.painter(), egui::pos2(b.left() + 16.0, b.center().y), glyph::DELETE, 13.0, t.accent);
            wb::text(ui, egui::pos2(b.left() + 30.0, b.center().y), "Clear", 13.5, 48.0, t.accent);
            clear = resp.on_hover_text("Deletes this chat for good and starts it anew").clicked();
            wb::text(ui, egui::pos2(r.left() + 44.0, r.center().y), "Your one temporary chat. It stays out of your conversations.", 13.5, b.left() - r.left() - 56.0, t.ink3);
        });
        if clear {
            self.clear_temporary(&id, ui.ctx());
        }
    }

    /// Deletes the temporary chat and starts another in its tab, with the
    /// same model.
    pub(crate) fn clear_temporary(&mut self, id: &str, ctx: &egui::Context) {
        let Some((provider, model, effort)) = self.sessions.get(id).map(|s| {
            let c = s.conv.lock().unwrap();
            (c.provider(), c.model.clone(), c.effort.clone())
        }) else { return };
        let at = self.settings.tabs.iter().position(|t| t == id);
        self.delete_conversation(id);
        // (Two in one millisecond would share a file.)
        let mut new = self.start_temporary(provider, model, effort, ctx);
        if new == id {
            self.sessions.remove(&new);
            std::thread::sleep(Duration::from_millis(2));
            let c = self.temporary_model();
            new = self.start_temporary(c.0, c.1, self.settings.effort.clone(), ctx);
        }
        if let Some(at) = at {
            self.settings.tabs.insert(at.min(self.settings.tabs.len()), new.clone());
        }
        self.open(new);
        store::save_settings(&self.settings);
    }
}

/// A row of a picker: an icon (or none), its name over what it is. True
/// when it was clicked.
#[allow(clippy::too_many_arguments)]
fn menu_row(ui: &mut Ui, t: &Theme, w: f32, icon: Option<&str>, name: &str, what: &str, on: bool, can: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(w, if what.is_empty() { 34.0 } else { 46.0 }), if can { Sense::click() } else { Sense::hover() });
    if on || (can && resp.hovered()) {
        ui.painter().rect_filled(r, 4.0, if on { wb::selected() } else { t.tool_hover });
    }
    let mut x = r.left() + 10.0;
    if let Some(icon) = icon {
        wb::icon(ui.painter(), egui::pos2(x + 8.0, r.center().y), icon, 13.0, if on { t.accent } else { t.ink2 });
        x += 28.0;
    }
    let ink = if can { t.ink } else { t.ink4 };
    if what.is_empty() {
        wb::text(ui, egui::pos2(x, r.center().y), name, 14.0, r.right() - 8.0 - x, ink);
    } else {
        wb::text(ui, egui::pos2(x, r.center().y - 9.0), name, 14.0, r.right() - 8.0 - x, ink);
        wb::text(ui, egui::pos2(x, r.center().y + 10.0), what, 12.0, r.right() - 8.0 - x, t.ink3);
    }
    can && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// The folder picker's list: a search (a path typed there can be picked
/// too), no folder, the folders conversations worked in (the latest
/// first), and any other. Gives the folder picked ("" for none).
fn places(ui: &mut Ui, t: &Theme, rows: &[home::ChatRow], folder: &str) -> Option<String> {
    let w = 380.0;
    ui.set_width(w);
    ui.spacing_mut().item_spacing.y = 0.0;
    let key = Id::unique("bench-places");
    let pass = ui.ctx().cumulative_pass_nr();
    let (last, mut query) = ui.data(|d| d.get_temp::<(u64, String)>(key)).unwrap_or_default();
    if last + 1 < pass {
        query.clear();
        ui.memory_mut(|m| m.request_focus(Id::unique("bench-places-search")));
    }
    let (field, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
    let enter = home::search_field_as(ui, t, field, &mut query, "bench-places-search", "Search folders, or type a path");
    ui.add_space(6.0);
    let typed = query.trim().trim_matches('"').to_string();
    let find = typed.to_lowercase();
    let mut folders: Vec<&str> = vec![];
    for r in rows {
        let p = r.folder_path.as_str();
        if Path::new(p).is_absolute() && !folders.iter().any(|f| f.eq_ignore_ascii_case(p)) {
            folders.push(p);
        }
    }
    folders.retain(|f| f.to_lowercase().contains(&find));
    let mut pick = None;
    if typed.is_empty() && menu_row(ui, t, w, Some(if folder.is_empty() { glyph::CHECK } else { glyph::FOLDER_OFF }), "No folder", "It gets a folder of its own, among Oak's files", folder.is_empty(), true) {
        pick = Some(String::new());
    }
    let path = instructions::expand_home(&typed, &instructions::user_home());
    let new = path.is_absolute() && !folders.iter().any(|f| Path::new(f) == path);
    if new && (menu_row(ui, t, w, Some(glyph::FOLDER), &format!("Use {typed}"), "", false, true) || (enter && folders.is_empty())) {
        pick = Some(path.display().to_string());
    }
    if enter && pick.is_none() && !typed.is_empty() {
        pick = folders.first().map(|f| f.to_string());
    }
    ScrollArea::vertical().id_salt("bench-places-list").max_height(46.0 * 6.0).auto_shrink([false, true]).show_rows(ui, 46.0, folders.len(), |ui, range| {
        for f in &folders[range] {
            let name = Path::new(f).file_name().map_or(f.to_string(), |n| n.to_string_lossy().into_owned());
            let on = f.eq_ignore_ascii_case(folder);
            if menu_row(ui, t, w - 8.0, Some(if on { glyph::CHECK } else { glyph::FOLDER }), &name, f, on, true) {
                pick = Some(f.to_string());
            }
        }
    });
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(4.0);
    if menu_row(ui, t, w, Some(glyph::FOLDER_OPEN), "Choose a folder…", "", false, true) {
        ui.close();
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            pick = Some(dir.display().to_string());
        }
    }
    ui.data_mut(|d| d.insert_temp(key, (pass, query)));
    if pick.is_some() {
        ui.close();
    }
    pick
}

/// Snow falling over the page, in December and January: a few square
/// flakes, drawn 20 times a second and only while the window has the
/// keyboard.
fn snow(ui: &Ui, t: &Theme, area: Rect) {
    use chrono::Datelike;
    if !matches!(chrono::Local::now().month(), 12 | 1) {
        return;
    }
    let (now, focused) = ui.input(|i| (i.time as f32, i.focused));
    let flakes = (area.width() * area.height() / 14_000.0).clamp(20.0, 130.0) as u32;
    let p = ui.painter().with_clip_rect(area);
    let ppp = ui.ctx().pixels_per_point();
    // (Each flake's own numbers, 0 to 1, always the same.)
    let of = |i: u32, k: u32| (crate::hash_of(&(i, k)) % 10_007) as f32 / 10_007.0;
    for i in 0..flakes {
        let depth = of(i, 0);
        let side = if depth > 0.75 { 3.0 } else if depth > 0.35 { 2.0 } else { 1.5 };
        let fall = 9.0 + 22.0 * depth;
        let y = (of(i, 1) * area.height() + now * fall) % (area.height() + 8.0) - 4.0;
        let sway = (now * (0.25 + 0.35 * of(i, 2)) + of(i, 3) * std::f32::consts::TAU).sin() * (5.0 + 9.0 * of(i, 4));
        let x = of(i, 5) * area.width() + sway;
        let at = |v: f32| (v * ppp).round() / ppp;
        let min = egui::pos2(at(area.left() + x), at(area.top() + y));
        p.rect_filled(Rect::from_min_size(min, vec2(side, side)), 0.0, t.ink.gamma_multiply(0.10 + 0.22 * depth));
    }
    if focused {
        ui.ctx().request_repaint_after(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_hover_test::{Headless, conv_json, key};

    /// `+` makes a tab each time, and each keeps its own words and choices;
    /// what one starts takes its place, and so does what is opened from a
    /// blank one. The temporary chat is one, and in no list.
    #[test]
    #[ignore]
    fn whole_app_new_tabs_and_the_temporary_chat() {
        let name = "new-tabs";
        let dir = crate::temp_dir().join(format!("oak-{name}-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), r#"{"look": 1, "theme": "workbench"}"#).unwrap();
        let convs = ["nt-a", "nt-b"].map(|id| conv_json(id, id, serde_json::json!([])));
        let (dir, mut h, mut app) = Headless::start(name, &convs);
        app.settings.tabs = vec!["nt-a".into()];
        app.settings.folder = "C:\\one".into();
        let ctrl = Modifiers::COMMAND;
        let press = |h: &mut Headless, app: &mut App, k| {
            h.events(app, vec![key(k, ctrl)]);
            h.events(app, vec![]);
        };
        let write = |h: &mut Headless, app: &mut App, s: &str| {
            h.events(app, vec![egui::Event::Text(s.into())]);
        };
        h.events(&mut app, vec![]);
        press(&mut h, &mut app, Key::T);
        write(&mut h, &mut app, "first");
        app.new_here = Here::Chat;
        press(&mut h, &mut app, Key::T);
        assert_eq!(app.settings.tabs, ["nt-a", "new:1", "new:2"]);
        assert_eq!((app.input.as_str(), app.new_here), ("", Here::Folder), "a tab of its own");
        write(&mut h, &mut app, "second");
        app.settings.folder = "C:\\two".into();
        press(&mut h, &mut app, Key::Num3);
        assert_eq!((app.input.as_str(), app.new_here, app.settings.folder.as_str()), ("first", Here::Chat, "C:\\one"));
        press(&mut h, &mut app, Key::Num4);
        assert_eq!((app.input.as_str(), app.new_here, app.settings.folder.as_str()), ("second", Here::Folder, "C:\\two"));

        // Started without a folder: it gets one, in the tab's place.
        app.settings.folder.clear();
        app.input.clear();
        press(&mut h, &mut app, Key::Num3);
        press(&mut h, &mut app, Key::Num4);
        // (Here, as the made-up account's own list fails to load meanwhile.)
        *app.models.lock().unwrap() = Some(Ok(vec![api::Model { id: "claude-opus-5-6".into(), name: "Opus 5.6".into(), provider: api::Provider::Claude }]));
        app.settings.model = "claude-opus-5-6".into();
        app.start_conversation(String::new(), vec![], None, &h.ctx.clone());
        h.events(&mut app, vec![]);
        let id = app.settings.tabs[2].clone();
        assert_eq!((app.settings.tabs.len(), app.hint.as_deref(), app.current_tab()), (3, None, Some(id.as_str())));
        let folder = app.sessions[&id].conv.lock().unwrap().folder.clone();
        assert!(is_own_folder(&folder) && folder.is_dir());
        assert_eq!(app.chat_rows().iter().find(|r| r.id == id).unwrap().folder, "No folder");
        app.delete_conversation(&id);
        assert!(!folder.exists());
        assert_eq!(app.settings.tabs, ["nt-a", "new:1"]);

        // Something opened from a blank New tab takes its place, but not
        // that of one with words in it.
        press(&mut h, &mut app, Key::T);
        app.open("nt-b".into());
        assert_eq!(app.settings.tabs, ["nt-a", "new:1", "nt-b"]);
        app.close_tabs(2, tabs::TabClose::One);
        press(&mut h, &mut app, Key::Num3);
        app.open("nt-b".into());
        assert_eq!(app.settings.tabs, ["nt-a", "new:1", "nt-b"]);
        // Closed, one with words comes back with them.
        press(&mut h, &mut app, Key::Num3);
        press(&mut h, &mut app, Key::W);
        assert_eq!(app.settings.tabs, ["nt-a", "nt-b"]);
        app.reopen_tab();
        h.events(&mut app, vec![]);
        assert_eq!((app.current_tab(), app.input.as_str(), app.new_here), (Some("new:1"), "first", Here::Chat));

        let ctx = h.ctx.clone();
        app.open_temporary(&ctx);
        h.events(&mut app, vec![]);
        let one = app.current_tab().unwrap().to_string();
        assert!(is_temporary(&one) && app.sessions[&one].conv.lock().unwrap().chat);
        assert!(app.chat_rows().iter().all(|r| r.id != one));
        app.go(wb::Place::Home);
        app.open_temporary(&ctx);
        assert_eq!(app.current_tab(), Some(one.as_str()));
        let at = app.settings.tabs.iter().position(|t| *t == one);
        app.clear_temporary(&one, &ctx);
        let two = app.current_tab().unwrap().to_string();
        assert!(two != one && is_temporary(&two) && !app.sessions.contains_key(&one));
        assert_eq!(app.settings.tabs.iter().position(|t| *t == two), at);
        assert_eq!(app.sessions.keys().filter(|id| is_temporary(id)).count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
