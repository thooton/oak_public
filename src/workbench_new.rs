//! The Workbench look's New tabs, temporary ones too (`workbench.rs`).
//!
//! `+` makes a tab of its own, "New tab", as a browser does: there can be
//! several, each with what is being written in it and what it would start
//! (`Choice`), and sending turns that tab into the conversation. Their ids
//! are `new:<n>` in `settings.tabs`; `State::new_tab` is the one
//! `Screen::New` shows.
//!
//! A temporary tab is a New tab like the others (its id ends in `TEMP`),
//! but what it starts is in no list of conversations, and goes when its tab
//! closes (`Settings::temporary`).

use super::*;
use crate::composer::transcript_x;
use crate::new_screen::Here;
use crate::session_box::{BoxActions, SessionInfo};
use crate::workbench::{self as wb, glyph};
use std::path::{Path, PathBuf};

const NEW: &str = "new:";
/// How a temporary New tab's id ends.
const TEMP: &str = "-temporary";

/// `id` is a New tab's.
pub(crate) fn is_new(id: &str) -> bool {
    id.starts_with(NEW)
}

/// Where conversations without a folder of the user's work: each in a
/// folder of its own here.
pub(crate) fn work_dir() -> PathBuf {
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
    peer: Option<crate::peers_view::NewPeer>,
    worktree: bool,
}

/// What can be started, as the picker at the right under the box has it.
#[derive(Clone, PartialEq)]
enum Kind {
    Here(Here),
    Cloud(cloud::Provider),
    Plugin(String),
    /// An agent on a connected computer, by its id.
    Peer(String),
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
            peer: self.new_peer.clone(),
            worktree: self.bench.new_worktree,
        }
    }

    fn set_choice(&mut self, c: Choice) {
        let s = &mut self.settings;
        (s.folder, s.provider, s.model, s.effort, s.role, s.tool_policy) = (c.folder, c.provider, c.model, c.effort, c.role, c.tools);
        (self.new_here, self.new_kind, self.new_super_name) = (c.here, c.kind, c.name);
        self.new_cloud = c.cloud.is_some();
        self.new_peer = c.peer;
        self.bench.new_worktree = c.worktree;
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
            let c = self.bench.choices.remove(&key).unwrap_or_else(|| Choice { here: Here::Folder, kind: None, cloud: None, name: String::new(), peer: None, worktree: false, ..self.choice() });
            self.set_choice(c);
        }
        self.bench.new_tab = key;
        self.screen = Screen::New;
        self.page = Page::Chats;
    }

    /// + and Ctrl+T: one more New tab, shown.
    pub(crate) fn add_new_tab(&mut self) {
        self.add_tab(false);
    }

    fn add_tab(&mut self, temporary: bool) {
        let n = self.settings.tabs.iter().filter_map(|t| t.strip_prefix(NEW)?.trim_end_matches(TEMP).parse::<u64>().ok()).max().unwrap_or(0) + 1;
        let key = format!("{NEW}{n}{}", if temporary { TEMP } else { "" });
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
        let blank = wb::on() && self.page == Page::Chats && matches!(self.screen, Screen::New) && self.draft_key == self.bench.new_tab && !self.preparing_worktree() && self.input.trim().is_empty() && self.attachments.is_empty();
        self.settings.tabs.iter().position(|t| blank && *t == self.bench.new_tab)
    }

    /// New tab `key` became `id` (its message was sent): the conversation's
    /// tab takes its place.
    pub(crate) fn fill_new_tab(&mut self, key: &str, id: &str) {
        if !is_new(key) || is_new(id) {
            return;
        }
        if key.ends_with(TEMP) {
            self.settings.temporary.push(id.to_string());
            self.bench.forget_seen();
            store::save_settings(&self.settings);
        }
        // (Opening it may have put it there already, `blank_new_tab`.)
        if !self.settings.tabs.iter().any(|t| t == key) {
            return;
        }
        self.settings.tabs.retain(|t| t != id);
        if let Some(i) = self.settings.tabs.iter().position(|t| t == key) {
            self.settings.tabs[i] = id.to_string();
        }
        self.bench.choices.remove(key);
        self.bench.snow.remove(key);
        store::save_settings(&self.settings);
    }

    /// Something is written in New tab `key`, so closing it is worth
    /// taking back.
    pub(crate) fn new_tab_written(&self, key: &str) -> bool {
        self.drafts.contains_key(key) || (self.draft_key == key && (!self.input.trim().is_empty() || !self.attachments.is_empty()))
    }

    fn kind_now(&self) -> Kind {
        if let Some(c) = self.new_on() {
            return Kind::Peer(c.id);
        }
        match (self.new_kind(), self.new_cloud) {
            (Some(k), _) => Kind::Plugin(k.id()),
            (None, true) => Kind::Cloud(self.new_provider),
            (None, false) => Kind::Here(self.new_here),
        }
    }

    /// The kinds, each with its name, what it is and why it can't be
    /// picked, if it can't. (What a temporary tab starts has to be Oak's to
    /// delete, in a tab.)
    fn kinds(&self, ctx: &egui::Context) -> Vec<(Kind, String, String, Option<String>)> {
        let temporary = self.bench.new_tab.ends_with(TEMP);
        let mut out: Vec<(Kind, String, String, Option<String>)> = [
            (Here::Folder, "Agent", "Works with files, commands and tools"),
            (Here::Chat, "Chat", "Web search only, no files or commands"),
            (Here::Oak, "Oak", "Controls Oak itself, as the logo's does"),
            (Here::Super, "Super agent", "Has a name and runs agents of its own"),
            (Here::Code, "Code Mode", "Works by running JavaScript"),
            (Here::MiniSwe, "Mini SWE", "One Bash tool and a short prompt"),
            (Here::Skydive, "Skydive", "Controls your desktop, by voice too"),
        ]
        .into_iter()
        .filter(|k| !temporary || k.0 != Here::Skydive)
        .map(|(h, name, what)| {
            let off = (h == Here::Code && !crate::code_mode::available(ctx)).then(|| format!("Needs Node.js {} or later", crate::code_mode::NODE_MIN));
            let off = off.or_else(|| (h == Here::Skydive && !crate::tools::WINDOW_TOOL).then(|| "Needs Windows or Linux".to_string()));
            (Kind::Here(h), name.to_string(), what.to_string(), off)
        })
        .collect();
        if temporary {
            return out;
        }
        // Right after Oak's own: the agents on other computers.
        out.splice(3..3, peers::linked().into_iter().map(|c| {
            let off = (!c.online).then(|| "Off now".to_string());
            if c.id == peers::CENTER {
                return (Kind::Peer(c.id), "Agent on the command center".to_string(), "Keeps running when your computers are off, on a cloud computer of its own".to_string(), off);
            }
            (Kind::Peer(c.id), format!("Agent on {}", c.name), "Runs on that computer, with its files and accounts".to_string(), off)
        }));
        out.extend(cloud::Provider::all().into_iter().map(|p| (Kind::Cloud(p), p.name().to_string(), p.tip().to_string(), None)));
        out.extend(plugins::parts().new_kinds.iter().map(|k| (Kind::Plugin(k.id()), k.label(), k.tip(), None)));
        out
    }

    /// The New tab: what to work on, the message box in the page's middle,
    /// and under it the model and effort and what kind of conversation it
    /// starts; whatever else that kind asks for comes below.
    pub(crate) fn bench_new(&mut self, ui: &mut Ui, t: &Theme) {
        let area = ui.max_rect();
        let key = self.bench.new_tab.clone();
        let mut snow = self.settings.snow.then(|| self.bench.snow.remove(&key).unwrap_or_else(crate::workbench_snow::Snow::new));
        if self.settings.festive {
            crate::workbench_festive::paint(ui, area, 0.09);
        }
        ScrollArea::vertical().id_salt(("bench-new", &key)).auto_shrink([false, false]).show(ui, |ui| {
            let dt = snow.as_mut().map_or(0.0, |snow| snow.behind(ui, area));
            let r = ui.available_rect_before_wrap();
            let col = transcript_x(area.x_range());
            let mid = area.center().x;
            let mut y = r.top().round() + (area.height() * 0.2).max(24.0).round();
            wb::paint_logo(ui.painter(), Rect::from_center_size(egui::pos2(mid, y + 24.0), vec2(46.0, 46.0)));
            y += 76.0;
            let kind = self.kind_now();
            let title = self.new_kind().map_or_else(|| "What do you want to do?".to_string(), |k| k.heading());
            let bold = FontId::new(20.0, egui::FontFamily::Name(markdown::BOLD_FAMILY.into()));
            let title = ui.painter().text(egui::pos2(mid, y), Align2::CENTER_CENTER, title, bold, t.ink);
            let mut over = title;
            y += 26.0;
            if matches!(&kind, Kind::Here(h) if *h != Here::Chat) {
                over = self.place_picker(ui, t, egui::pos2(mid, y + 14.0));
            } else if let Some(to) = self.new_on() {
                over = self.peer_place(ui, t, egui::pos2(mid, y + 14.0), &to);
            }
            // (Some room for the snow to lie on the box.)
            y += if snow.is_some() { 40.0 } else { 32.0 };
            let below = Rect::from_min_max(egui::pos2(area.left(), y), egui::pos2(area.right(), y + 400.0));
            let used = ui.scope_builder(UiBuilder::new().max_rect(below), |ui| self.bench_composer(ui, t));
            let (card, used) = (used.inner, used.response.rect);
            let form = Rect::from_x_y_ranges(col.min + 14.0..=col.max - 14.0, used.bottom() + 14.0..=used.bottom() + 4000.0);
            let form = ui.scope_builder(UiBuilder::new().max_rect(form), |ui| {
                let top = ui.cursor().top();
                self.new_form(ui, t, &kind, area.height());
                // (Everything started here has them, not only what has Options.)
                if matches!(kind, Kind::Here(_)) {
                    if ui.cursor().top() > top {
                        ui.add_space(8.0);
                    }
                    self.extra_instructions(ui, t);
                }
                ui.add_space(24.0);
            });
            if let Some(snow) = &mut snow {
                let end = form.response.rect.bottom().max(used.bottom());
                snow.over(ui, area, crate::workbench_snow::Layout { card, corner: 4.0, over, title: title.top(), end }, dt);
            }
        });
        // Sending or opening a conversation can replace this tab while drawing.
        if let Some(snow) = snow && self.settings.tabs.contains(&key) {
            self.bench.snow.insert(key, snow);
        }
    }

    /// Where it works: a word under the title, and its picker (no folder,
    /// the folders used lately, or another). Where that is.
    fn place_picker(&mut self, ui: &mut Ui, t: &Theme, at: egui::Pos2) -> Rect {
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
        r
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
                self.new_peer = None;
                (self.new_cloud, self.new_kind) = (matches!(k, Kind::Cloud(_)), None);
                match k {
                    Kind::Here(h) => self.new_here = h,
                    Kind::Cloud(p) => self.new_provider = p,
                    Kind::Plugin(id) => self.new_kind = Some(id),
                    Kind::Peer(id) => self.pick_peer(&id),
                }
            }
        }
        if let Some(to) = self.new_on() {
            return self.peer_model(ui, t, r, r.left() + 6.0, &to);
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
            Kind::Here(Here::Chat) | Kind::Peer(_) => return,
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
            Kind::Here(Here::Oak) => return,
            Kind::Here(Here::Folder | Here::Code | Here::MiniSwe) => {}
        }
        // Extra startup options, shut until asked for.
        let id = Id::unique("bench-new-options");
        let open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        let (r, resp) = ui.allocate_exact_size(vec2(88.0, 24.0), Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let ink = if resp.hovered() { t.ink } else { t.ink3 };
        crate::widgets::chevron(ui.painter(), egui::pos2(r.left() + 5.0, r.center().y), open, ink);
        wb::text(ui, egui::pos2(r.left() + 16.0, r.center().y), "Options", 13.0, 80.0, ink);
        if resp.on_hover_text("Worktree, system prompt and tools").clicked() {
            ui.data_mut(|d| d.insert_temp(id, !open));
        }
        if !open {
            return;
        }
        ui.add_space(8.0);
        let can_toggle = !self.preparing_worktree() && (self.bench.new_worktree || !self.settings.folder.trim().is_empty());
        let toggle = ui.add_enabled(can_toggle, egui::Checkbox::new(&mut self.bench.new_worktree, "Work in a worktree"))
            .on_hover_text("Start on a new Git branch in a separate checkout. Only committed files carry over.")
            .on_disabled_hover_text(if self.preparing_worktree() { "Creating the worktree…" } else { "Choose a Git folder first" });
        if toggle.changed() {
            self.hint = None;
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

    // ------------------------------------------------------ temporary tabs

    /// `id` is a temporary New tab, or a conversation one started that goes
    /// when its tab closes. (One whose tab went some other way is listed
    /// like the others, rather than lost. The first temporary chats had
    /// ids of their own.)
    pub(crate) fn is_temporary(&self, id: &str) -> bool {
        id.ends_with(TEMP) || ((self.settings.temporary.iter().any(|t| t == id) || id.starts_with("temporary-")) && self.settings.tabs.iter().any(|t| t == id))
    }

    /// Shows the temporary New tab nothing is written in, or a new one.
    pub(crate) fn open_temporary(&mut self) {
        let blank = self.settings.tabs.iter().find(|t| is_new(t) && t.ends_with(TEMP) && !self.new_tab_written(t)).cloned();
        match blank {
            Some(key) => self.show_new(key),
            None => self.add_tab(true),
        }
    }

    /// The conversation of tab `id` is no longer temporary: it is listed,
    /// and stays when its tab closes.
    fn keep_temporary(&mut self, id: &str) {
        self.settings.temporary.retain(|t| t != id);
        store::save_settings(&self.settings);
        self.bench.forget_seen();
    }

    /// The line over a temporary tab: what that means, and keeping its
    /// conversation after all.
    pub(crate) fn temporary_bar(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(id) = self.current_tab().filter(|id| self.is_temporary(id)).map(str::to_string) else { return };
        // (The first ones can't be kept: their ids say what they are.)
        let started = self.sessions.contains_key(&id) && self.settings.temporary.contains(&id);
        let mut keep = false;
        egui::Panel::top("bench-temporary").exact_size(40.0).frame(egui::Frame::new().fill(t.bg)).show_separator_line(false).show(ui, |ui| {
            let r = ui.max_rect();
            ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, t.line));
            wb::icon(ui.painter(), egui::pos2(r.left() + 26.0, r.center().y), glyph::CHAT_DASHED, 13.0, t.ink2);
            let mut end = r.right() - 12.0;
            if started {
                let b = Rect::from_min_max(egui::pos2(r.right() - 72.0, r.center().y - 14.0), egui::pos2(r.right() - 12.0, r.center().y + 14.0));
                let resp = ui.interact(b, Id::unique("bench-temporary-keep"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.hovered() {
                    ui.painter().rect_filled(b, 4.0, wb::hover());
                }
                ui.painter().text(b.center(), Align2::CENTER_CENTER, "Keep", FontId::proportional(13.5), t.accent);
                keep = resp.on_hover_text("Makes it a conversation like the others").clicked();
                end = b.left() - 12.0;
            }
            wb::text(ui, egui::pos2(r.left() + 44.0, r.center().y), "Temporary. It stays out of your conversations and is deleted when you close its tab.", 13.5, end - r.left() - 44.0, t.ink3);
        });
        if keep {
            self.keep_temporary(&id);
        }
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

/// What the folder picker keeps while it is open.
#[derive(Clone, Default)]
struct Places {
    /// The passes it was last drawn in and opened in.
    pass: u64,
    opened: u64,
    query: String,
    /// The path field, which starts as the folder picked.
    path: String,
    /// The folders in one, for finishing the path: read when it changes.
    inside: (PathBuf, std::sync::Arc<Vec<String>>),
}

/// The folders to finish `path` with: those in the folder it names up to
/// its last separator, that start with the rest of it.
fn finish_path(path: &str, inside: &mut (PathBuf, std::sync::Arc<Vec<String>>)) -> Vec<String> {
    let cut = path.rfind(['\\', '/']).map_or(0, |i| i + 1);
    let (dir, start) = path.split_at(cut);
    let dir = instructions::expand_home(dir, &instructions::user_home());
    if !dir.is_absolute() {
        return vec![];
    }
    if inside.0 != dir {
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        *inside = (dir.clone(), std::sync::Arc::new(names));
    }
    let start = start.to_lowercase();
    // (Hidden ones only once asked for.)
    inside.1.iter().filter(|n| n.to_lowercase().starts_with(&start) && (!start.is_empty() || !n.starts_with(['.', '$']))).map(|n| dir.join(n).display().to_string()).collect()
}

/// The folder picker: a search over no folder and the folders conversations
/// worked in (the latest first), the path of the one picked to change, and
/// any other. While the path is being changed, the list has the folders
/// that finish it. Gives the folder picked ("" for none).
fn places(ui: &mut Ui, t: &Theme, rows: &[home::ChatRow], folder: &str) -> Option<String> {
    let w = 400.0;
    ui.set_width(w);
    ui.spacing_mut().item_spacing.y = 0.0;
    let key = Id::unique("bench-places");
    let path_id = Id::unique("bench-places-path");
    let pass = ui.ctx().cumulative_pass_nr();
    let mut s = ui.data(|d| d.get_temp::<Places>(key)).unwrap_or_default();
    if s.pass + 1 < pass {
        s = Places { path: folder.to_string(), opened: pass, ..Default::default() };
    }
    // Ready to be changed from its end; with no folder, to search. (Asked
    // for twice: a popup's first pass only measures it.)
    if pass <= s.opened + 1 {
        if folder.is_empty() {
            ui.memory_mut(|m| m.request_focus(Id::unique("bench-places-search")));
        } else {
            let mut state = egui::text_edit::TextEditState::default();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(folder.chars().count()))));
            state.store(ui.ctx(), path_id);
            ui.memory_mut(|m| m.request_focus(path_id));
        }
    }
    s.pass = pass;
    let mut pick = None;
    let (field, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
    let enter = home::search_field_as(ui, t, field, &mut s.query, "bench-places-search", "Search folders");
    ui.add_space(6.0);
    let find = s.query.trim().to_lowercase();
    let typed = s.path.trim().trim_matches('"').to_string();
    let changing = typed != folder && find.is_empty();
    let folders: Vec<String> = if changing && !typed.is_empty() {
        finish_path(&typed, &mut s.inside)
    } else {
        let mut out: Vec<String> = vec![];
        for r in rows {
            let p = &r.folder_path;
            if Path::new(p).is_absolute() && p.to_lowercase().contains(&find) && !out.iter().any(|f| f.eq_ignore_ascii_case(p)) {
                out.push(p.clone());
            }
        }
        out
    };
    // (As tall whatever it lists, so the path field under it stays put.)
    ui.allocate_ui(vec2(w, 46.0 * 6.0), |ui| {
        ui.set_min_height(46.0 * 6.0);
        ScrollArea::vertical().id_salt(("bench-places-list", changing)).max_height(46.0 * 6.0).auto_shrink([false, false]).show(ui, |ui| {
            if !changing && find.is_empty() && menu_row(ui, t, w - 8.0, Some(if folder.is_empty() { glyph::CHECK } else { glyph::FOLDER_OFF }), "No folder", "It gets a folder of its own, among Oak's files", folder.is_empty(), true) {
                pick = Some(String::new());
            }
            for f in folders.iter().take(200) {
                let name = Path::new(f).file_name().map_or(f.clone(), |n| n.to_string_lossy().into_owned());
                let on = f.eq_ignore_ascii_case(folder);
                if menu_row(ui, t, w - 8.0, Some(if on { glyph::CHECK } else { glyph::FOLDER }), &name, f, on, true) {
                    pick = Some(f.clone());
                }
            }
            if folders.is_empty() && (changing || !find.is_empty()) {
                ui.add_space(8.0);
                caption(ui, if changing { "No folders there" } else { "None found" }, t.ink3);
            }
        });
    });
    if enter && !find.is_empty() {
        pick = pick.or(folders.first().cloned());
    }
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(6.0);
    // The path, to type or change.
    let path = instructions::expand_home(&typed, &instructions::user_home());
    let there = path.is_absolute() && path.is_dir();
    let (r, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
    let use_w = if changing && there { 56.0 } else { 0.0 };
    let edit = TextEdit::singleline(&mut s.path).id(path_id).font(FontId::proportional(13.0)).hint_text("Path of a folder").margin(Margin::symmetric(10, 8));
    let edit = if changing && !there { edit.text_color(t.ink2) } else { edit };
    let field = Rect::from_min_max(r.min, egui::pos2(r.right() - use_w, r.bottom()));
    let resp = crate::text_menu::put(ui, field, edit);
    ui.painter().rect_stroke(field, 4.0, Stroke::new(1.0, if resp.has_focus() { t.ink4 } else { t.line }), egui::StrokeKind::Inside);
    if resp.gained_focus() || resp.changed() {
        s.query.clear();
    }
    let mut take = crate::widgets::left_with(ui, &resp, Key::Enter);
    if use_w > 0.0 {
        let b = Rect::from_min_max(egui::pos2(r.right() - use_w + 6.0, r.top() + 2.0), egui::pos2(r.right(), r.bottom() - 2.0));
        take |= ui.put(b, Button::new("Use")).on_hover_text("Or press Enter").clicked();
    }
    if take && typed.is_empty() {
        pick = Some(String::new());
    } else if take && there {
        // (Without the separator it was typed up to.)
        pick = Some(path.components().collect::<PathBuf>().display().to_string());
    } else if take {
        ui.memory_mut(|m| m.request_focus(path_id));
    }
    ui.add_space(6.0);
    if menu_row(ui, t, w, Some(glyph::FOLDER_OPEN), "Choose a folder…", "", false, true) {
        ui.close();
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            pick = Some(dir.display().to_string());
        }
    }
    ui.data_mut(|d| d.insert_temp(key, s));
    if pick.is_some() {
        ui.close();
    }
    pick
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_hover_test::{Headless, conv_json, key};

    #[test]
    fn worktree_choice_is_per_new_tab() {
        let mut app = App::default();
        app.settings.tabs = vec!["new:1".into(), "new:2".into()];
        app.show_new("new:1".into());
        assert!(!app.bench.new_worktree);
        app.bench.new_worktree = true;
        app.show_new("new:2".into());
        assert!(!app.bench.new_worktree);
        app.show_new("new:1".into());
        assert!(app.bench.new_worktree);
    }

    /// `+` makes a tab each time, and each keeps its own words and choices;
    /// what one starts takes its place, and so does what is opened from a
    /// blank one.
    #[test]
    #[ignore]
    fn whole_app_new_tabs_and_temporary_ones() {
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
        assert!(app.bench.snow.contains_key("new:1") && app.bench.snow.contains_key("new:2"));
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
        assert!(!app.bench.snow.contains_key("new:2"));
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
        assert!(app.bench.snow.is_empty());
        assert_eq!(app.settings.tabs, ["nt-a", "nt-b"]);
        app.reopen_tab();
        h.events(&mut app, vec![]);
        assert_eq!((app.current_tab(), app.input.as_str(), app.new_here), (Some("new:1"), "first", Here::Chat));

        // A temporary tab starts any kind, in no list, gone with its tab
        // unless it is kept.
        app.open_temporary();
        h.events(&mut app, vec![]);
        let tab = app.current_tab().unwrap().to_string();
        app.go(wb::Place::Home);
        app.open_temporary();
        assert_eq!(app.current_tab(), Some(tab.as_str()), "the blank one");
        assert!(app.is_temporary(&tab) && app.kinds(&h.ctx).iter().all(|k| matches!(k.0, Kind::Here(_))));
        let start = |h: &mut Headless, app: &mut App| {
            app.settings.folder.clear();
            *app.models.lock().unwrap() = Some(Ok(vec![api::Model { id: "claude-opus-5-6".into(), name: "Opus 5.6".into(), provider: api::Provider::Claude }]));
            app.settings.model = "claude-opus-5-6".into();
            app.start_conversation(String::new(), vec![], None, &h.ctx.clone());
            h.events(app, vec![]);
            app.current_tab().unwrap().to_string()
        };
        let one = start(&mut h, &mut app);
        assert!(app.is_temporary(&one) && !app.sessions[&one].conv.lock().unwrap().chat);
        assert!(app.chat_rows().iter().all(|r| r.id != one));
        let at = app.settings.tabs.iter().position(|t| *t == one).unwrap();
        app.close_tabs(at, tabs::TabClose::One);
        assert!(!app.sessions.contains_key(&one) && app.settings.temporary.is_empty());
        app.reopen_tab();
        assert_ne!(app.current_tab(), Some(one.as_str()));
        app.open_temporary();
        let two = start(&mut h, &mut app);
        app.keep_temporary(&two);
        assert!(!app.is_temporary(&two) && app.chat_rows().iter().any(|r| r.id == two));
        let at = app.settings.tabs.iter().position(|t| *t == two).unwrap();
        app.close_tabs(at, tabs::TabClose::One);
        assert!(app.sessions.contains_key(&two));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The extra instructions sit under Options: switched on, what is typed
    /// goes in the settings and at the end of the system prompt.
    #[test]
    #[ignore]
    fn whole_app_extra_instructions() {
        use crate::app_hover_test::{click, painted, rect_of};
        let name = "extra-instructions";
        let dir = crate::temp_dir().join(format!("oak-{name}-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), r#"{"look": 1, "theme": "workbench"}"#).unwrap();
        let (dir, mut h, mut app) = Headless::start(name, &[]);
        app.add_new_tab();
        for _ in 0..3 {
            h.events(&mut app, vec![]);
        }
        let shown = painted(&h.events(&mut app, vec![]));
        let (options, extra) = (rect_of(&shown, "Options"), rect_of(&shown, "Extra instructions"));
        assert!(extra.top() > options.bottom() && extra.top() < options.bottom() + 24.0, "{options:?} {extra:?}");
        h.events(&mut app, click(extra.center(), egui::PointerButton::Primary));
        h.events(&mut app, vec![]);
        h.events(&mut app, vec![egui::Event::Text("Be brief.".into())]);
        assert!(app.input.is_empty(), "nothing went to the message box");
        assert_eq!(crate::agent::prompt::with_extra("Oak.".into()), "Oak.\n\n# Extra instructions from the user\n\nBe brief.");
        std::thread::sleep(std::time::Duration::from_millis(450));
        app.save_extra(&h.ctx.clone());
        let saved = store::load_settings();
        assert!(saved.extra_instructions_on && saved.extra_instructions == "Be brief.");
        // Switched off, the text stays for the next time.
        h.events(&mut app, click(extra.center(), egui::PointerButton::Primary));
        h.events(&mut app, vec![]);
        assert_eq!(crate::agent::prompt::with_extra("Oak.".into()), "Oak.");
        let saved = store::load_settings();
        assert!(!saved.extra_instructions_on && saved.extra_instructions == "Be brief.");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The folder picker opens ready to change the path from its end: cut
    /// back, it lists what is there, and Enter takes what was typed.
    #[test]
    #[ignore]
    fn whole_app_folder_picker_changes_the_path() {
        use crate::app_hover_test::{click, painted, rect_of};
        let name = "place-picker";
        let dir = crate::temp_dir().join(format!("oak-{name}-test-{}", std::process::id()));
        for n in ["code/one", "code/two"] {
            std::fs::create_dir_all(dir.join(n)).unwrap();
        }
        std::fs::write(dir.join("settings.json"), r#"{"look": 1, "theme": "workbench"}"#).unwrap();
        let (dir, mut h, mut app) = Headless::start(name, &[]);
        let one = dir.join("code").join("one").display().to_string();
        app.settings.folder = one.clone();
        app.add_new_tab();
        for _ in 0..3 {
            h.events(&mut app, vec![]);
        }
        let at = rect_of(&painted(&h.events(&mut app, vec![])), "one").center();
        h.events(&mut app, click(at, egui::PointerButton::Primary));
        for _ in 0..3 {
            h.events(&mut app, vec![]);
        }
        for _ in 0..3 {
            h.events(&mut app, vec![key(Key::Backspace, Modifiers::NONE)]);
        }
        let texts: Vec<String> = painted(&h.events(&mut app, vec![])).into_iter().map(|x| x.0).collect();
        assert!(texts.iter().any(|x| *x == one[..one.len() - 3]), "the path cut back: {texts:?}");
        assert!(texts.iter().any(|x| x == "two"), "what is there: {texts:?}");
        h.events(&mut app, vec![egui::Event::Text("two".into())]);
        h.events(&mut app, vec![key(Key::Enter, Modifiers::NONE)]);
        h.events(&mut app, vec![]);
        assert_eq!(app.settings.folder, dir.join("code").join("two").display().to_string());
        assert!(app.input.is_empty(), "nothing went to the message box");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A path cut back to a folder is finished with what is in it.
    #[test]
    fn a_path_is_finished_with_the_folders_there() {
        let dir = crate::temp_dir().join(format!("oak-finish-path-{}", std::process::id()));
        for n in ["oak_public", "oak", "site", ".git"] {
            std::fs::create_dir_all(dir.join(n)).unwrap();
        }
        let mut inside = Default::default();
        let mut names = |typed: &str| -> Vec<String> {
            finish_path(&format!("{}{}{typed}", dir.display(), std::path::MAIN_SEPARATOR), &mut inside).iter().map(|p| Path::new(p).file_name().unwrap().to_string_lossy().into_owned()).collect()
        };
        assert_eq!(names(""), ["oak", "oak_public", "site"]);
        assert_eq!(names("OAK"), ["oak", "oak_public"]);
        assert_eq!(names(".g"), [".git"]);
        assert!(names("nothing").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
