//! The New screen: where a conversation starts (its folder, model, effort
//! and system prompt, in Code Mode too), or a chat (model and effort only), or a super agent
//! (a name, its folder, model and effort), or a cloud session, or what a
//! plugin adds (a plugin's `NewKind`).

use super::*;

/// The New screen's choice for a chat, as `oak_sdk` hosts name it
/// (`plugin_go_new`).
pub(crate) const CHAT_KIND: &str = "chat";

/// The New screen's choice for a super agent, as `oak_sdk` hosts name it.
pub(crate) const SUPER_KIND: &str = "super";

/// What the Code Mode choice is.
const CODE_TIP: &str = "Experimental. The model works in a folder by running JavaScript in a persistent Node.js REPL, with Oak's tools as functions; its variables last across restarts";

/// What the Skydive choice is.
const SKYDIVE_TIP: &str = "Desktop control mode: attaches monitor 0, opens a floating top-of-screen pill with voice dictation, and shows on-screen text bubbles and highlights";

/// What the New screen starts on this machine (`App::new_here`).
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(crate) enum Here {
    /// A conversation in a folder, in the role picked.
    #[default]
    Folder,
    /// A chat: no folder, no project (`Conversation::chat`).
    Chat,
    /// A super agent: a conversation in a folder, by the name given, in
    /// the super agent's role (`agent::prompt::SUPER_ROLE`).
    Super,
    /// A conversation in a folder in Code Mode (`Conversation::code_mode`,
    /// experimental): only with Node.js installed.
    Code,
    /// A mini-SWE-agent-style coding conversation using native bash calls.
    MiniSwe,
    /// Oak in an ordinary conversation: the logo's agent (`crate::overseer`),
    /// with its prompt and the OAK kit.
    Oak,
    /// A Skydive live desktop control conversation (`Conversation::skydive`).
    Skydive,
}

#[oak_macros::by_module]
impl App {
    /// What a plugin adds that the New screen is set to start, if it is
    /// (and the plugin is loaded).
    pub(crate) fn new_kind(&self) -> Option<&'static Arc<crate::plugins::NewKind>> {
        let id = self.new_kind.as_deref()?;
        crate::plugins::parts().new_kinds.iter().find(|k| k.id() == id)
    }

    /// The screen shown is a plugin's: one of its tabs, or the New screen
    /// starting what it adds.
    pub(crate) fn plugin_screen(&self) -> bool {
        match &self.screen {
            Screen::Chat(id) => crate::plugins::tab_kind(id).is_some(),
            Screen::New => self.new_kind().is_some(),
        }
    }

    /// It scrolls, so all of a long form (many models) can be reached
    /// above the message box.
    pub(crate) fn new_screen(&mut self, ui: &mut Ui, t: &Theme) {
        if crate::workbench::is(t) {
            return self.bench_new(ui, t);
        }
        let gravity = crate::gravity::is(t);
        let height = ui.available_height();
        let top = height * if gravity { 0.08 } else { 0.14 };
        ScrollArea::vertical().id_salt("new-screen").auto_shrink([false, false]).show(ui, |ui| column(ui, 640.0, |ui| {
            ui.add_space(top);
            let title = self.new_kind().map_or_else(|| "New conversation".to_string(), |k| k.heading());
            if gravity {
                ui.horizontal(|ui| {
                    let (logo, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
                    crate::gravity::paint_logo(ui.painter(), logo, None);
                    ui.add_space(4.0);
                    ui.label(RichText::new(title).size(23.0));
                });
            } else {
                ui.heading(title);
            }
            ui.add_space(16.0);
            self.where_row(ui);
            ui.add_space(18.0);
            if let Some(to) = self.new_on() {
                return self.peer_form(ui, t, &to);
            }
            if let Some(kind) = self.new_kind() {
                kind.form(ui, self);
                ui.add_space(16.0);
                return;
            }
            if self.new_cloud {
                let provider = self.new_provider;
                cloud_new_info(ui, t, provider);
                if let Some(backend) = crate::plugins::parts().cloud_backends.iter().find(|b| !provider.is_own() && b.id() == provider.id()) {
                    ui.add_space(8.0);
                    backend.form(ui, self);
                }
                return;
            }
            if self.new_here == Here::Super {
                caption(ui, "Name", t.ink3);
                crate::text_menu::add(ui, TextEdit::singleline(&mut self.new_super_name).desired_width(ui.available_width()).char_limit(40).hint_text("e.g. Release train"));
                ui.add_space(16.0);
                self.local_rows(ui, t);
                self.freebuff_tools_row(ui, t);
                ui.add_space(16.0);
                self.extra_instructions(ui, t);
                ui.add_space(8.0);
                self.checker_option(ui, t);
                ui.add_space(16.0);
                if ui.button("Create").on_hover_text("Or send its first message below").clicked() {
                    let ctx = ui.ctx().clone();
                    self.start_conversation(String::new(), vec![], None, &ctx);
                }
                ui.add_space(16.0);
                return;
            }
            if self.new_here == Here::Chat {
                self.model_rows(ui, t);
                ui.add_space(16.0);
                self.effort_row(ui, t);
                ui.add_space(16.0);
                self.extra_instructions(ui, t);
                ui.add_space(8.0);
                self.checker_option(ui, t);
                ui.add_space(16.0);
                return;
            }
            if self.new_here == Here::Skydive {
                self.model_rows(ui, t);
                ui.add_space(16.0);
                self.effort_row(ui, t);
                ui.add_space(16.0);
                self.folder_row(ui, t);
                ui.add_space(16.0);
                self.extra_instructions(ui, t);
                ui.add_space(8.0);
                self.checker_option(ui, t);
                ui.add_space(16.0);
                if ui.button("Start Skydive").on_hover_text("Opens the floating top-of-screen pill on monitor 0, or send your first message below").clicked() {
                    let ctx = ui.ctx().clone();
                    self.start_conversation(String::new(), vec![], None, &ctx);
                }
                ui.add_space(16.0);
                return;
            }
            self.local_rows(ui, t);
            self.freebuff_tools_row(ui, t);
            ui.add_space(16.0);
            let mini_swe = self.new_here == Here::MiniSwe;
            if mini_swe {
                ui.label(RichText::new("Uses the Mini SWE prompt and one Bash tool. Commands run locally, not in a sandbox.").small().color(t.ink3));
            } else if !self.new_freebuff_native() {
                self.role_row(ui, t);
            }
            ui.add_space(12.0);
            self.extra_instructions(ui, t);
            ui.add_space(8.0);
            self.checker_option(ui, t);
            ui.add_space(12.0);
            self.new_tools(ui, height);
        }));
    }

    /// The tools it may use, in a page `height` tall.
    pub(crate) fn new_tools(&mut self, ui: &mut Ui, height: f32) {
        let provider = self.settings.provider.unwrap_or_else(|| api::Provider::of(&self.settings.model));
        let (code, mini_swe) = (self.new_here == Here::Code, self.new_here == Here::MiniSwe);
        let agy = (!code && !mini_swe && agent::agy::harness_model(provider, &self.settings.model)).then_some(crate::antigravity::agy::Role::Main);
        let mode = crate::agent_options::ToolMode { code, mini_swe, basic: crate::local::basic_tools(&self.settings.model), agy, ..Default::default() };
        let list_height = (height - 112.0).clamp(64.0, 560.0);
        let tools = crate::agent_options::allowed_tools(ui, "new-tools", &mode, &mut self.settings.tool_policy, crate::agent_options::ToolsLayout::New(list_height));
        if tools.changed {
            store::save_settings(&self.settings);
        }
        ui.add_space(16.0);
        if tools.opened {
            ui.scroll_to_cursor_animation(Some(Align::BOTTOM), egui::style::ScrollAnimation::duration(0.16));
        }
    }

    /// The rows of a conversation on this machine: its folder, model and
    /// effort.
    pub(crate) fn local_rows(&mut self, ui: &mut Ui, t: &Theme) {
        self.folder_row(ui, t);
        ui.add_space(16.0);
        self.model_rows(ui, t);
        ui.add_space(16.0);
        self.effort_row(ui, t);
    }

    /// Where it runs: a local folder, a chat (no folder), a super agent
    /// (in a folder) or a cloud session (Oak's, or through a plugin's
    /// service), or what a plugin starts instead.
    fn where_row(&mut self, ui: &mut Ui) {
        let choice = (self.new_cloud, self.new_provider, self.new_kind.clone(), self.new_here);
        let on = self.new_on().map(|c| c.id);
        let mut picked = false;
        let kind = self.new_kind().map(|k| k.id());
        ui.horizontal_wrapped(|ui| {
            let here = !self.new_cloud && kind.is_none() && on.is_none();
            let choices = [
                (Here::Folder, "Local folder".to_string(), "Runs on this machine"),
                (Here::Chat, "Chat".to_string(), "Web search and fetch only; no access to files, commands or the browser"),
                (Here::Super, format!("{} Super agent", agent::prompt::role(agent::prompt::SUPER_ROLE).icon), "Runs subagents in a folder on this machine"),
                (Here::Code, "Code Mode".to_string(), CODE_TIP),
                (Here::MiniSwe, "Mini SWE".to_string(), "Uses a mini-SWE-agent-style prompt and a single native Bash tool"),
                (Here::Skydive, "Skydive".to_string(), SKYDIVE_TIP),
            ];
            let node = crate::code_mode::available(ui.ctx());
            for (h, label, tip) in choices {
                if h == Here::Code && !node {
                    let missing = format!("Experimental. Needs Node.js {} or later, and none was found on this computer", crate::code_mode::NODE_MIN);
                    ui.add_enabled(false, egui::Button::selectable(false, label)).on_disabled_hover_text(missing);
                    continue;
                }
                if h == Here::Skydive && !crate::tools::WINDOW_TOOL {
                    ui.add_enabled(false, egui::Button::selectable(false, label)).on_disabled_hover_text("Skydive needs Windows or Linux");
                    continue;
                }
                if ui.selectable_label(here && self.new_here == h, label).on_hover_text(tip).clicked() {
                    picked = true;
                    self.new_cloud = false;
                    self.new_kind = None;
                    self.new_here = h;
                }
            }
            for provider in cloud::Provider::all() {
                let (icon, text) = provider.icon();
                // (An icon of the text font is a letter: no icon font for it.)
                let label = if text { format!("{icon} {}", provider.name()) } else { format!("{icon}  {}", provider.name()) };
                let mut r = ui.selectable_label(self.new_cloud && kind.is_none() && self.new_provider == provider, label);
                let tip = provider.tip();
                if !tip.is_empty() {
                    r = r.on_hover_text(tip);
                }
                if r.clicked() {
                    picked = true;
                    self.new_cloud = true;
                    self.new_kind = None;
                    self.new_provider = provider;
                }
            }
            for k in &crate::plugins::parts().new_kinds {
                let (id, icon) = (k.id(), k.icon());
                let label = if icon.is_empty() { k.label() } else { format!("{icon} {}", k.label()) };
                let mut r = ui.selectable_label(kind.as_deref() == Some(id.as_str()), label);
                let tip = k.tip();
                if !tip.is_empty() {
                    r = r.on_hover_text(tip);
                }
                if r.clicked() {
                    picked = true;
                    self.new_kind = Some(id);
                    self.new_cloud = false;
                }
            }
            for c in peers::linked() {
                if ui.selectable_label(on.as_deref() == Some(c.id.as_str()), format!("On {}", c.name)).on_hover_text("An agent on that computer, in its Oak").clicked() {
                    self.pick_peer(&c.id);
                }
            }
        });
        if picked {
            self.new_peer = None;
        }
        // A hint is about the choice it was given for.
        if choice != (self.new_cloud, self.new_provider, self.new_kind.clone(), self.new_here) {
            self.hint = None;
        }
    }

    /// The folder, typed or chosen.
    fn folder_row(&mut self, ui: &mut Ui, t: &Theme) {
        caption(ui, "Folder", t.ink3);
        ui.horizontal(|ui| {
            let w = ui.available_width() - 100.0;
            crate::text_menu::add(ui, TextEdit::singleline(&mut self.settings.folder).desired_width(w).hint_text(if cfg!(windows) { "C:\\path\\to\\project" } else { "/path/to/project" }));
            if ui.button("Choose…").clicked()
                && let Some(dir) = rfd::FileDialog::new().pick_folder()
            {
                self.settings.folder = dir.display().to_string();
                store::save_settings(&self.settings);
            }
        });
    }

    /// The providers with models, then the chosen one's models (once they
    /// are loaded). One saved from before is the model's. A chat's leave
    /// out who can't serve one (`agent::chat_refuses_provider`).
    fn model_rows(&mut self, ui: &mut Ui, t: &Theme) {
        caption(ui, "Provider", t.ink3);
        let models = self.models.lock().unwrap().clone();
        let list = match models {
            None => {
                crate::widgets::working(ui, t, "Loading models…");
                return;
            }
            Some(Err(e)) => {
                ui.label(RichText::new(format!("Couldn't load models: {e}")).color(t.error));
                if ui.button("Retry").clicked() {
                    self.fetch_models(ui.ctx());
                }
                return;
            }
            Some(Ok(list)) => list,
        };
        let (chat, code) = (self.new_here == Here::Chat, self.new_here == Here::Code);
        let mini_swe = self.new_here == Here::MiniSwe;
        let providers: Vec<api::Provider> = api::Provider::ALL
            .into_iter()
            .filter(|p| list.iter().any(|m| m.provider == *p) && agent::chat_refuses_provider(chat, *p).is_none() && agent::code_mode_refuses_provider(code, *p).is_none()
                && (!mini_swe || agent::mini_swe::refuses_provider(*p).is_none()))
            .collect();
        let mut provider = self.settings.provider.unwrap_or_else(|| api::Provider::of(&self.settings.model));
        if !providers.contains(&provider)
            && let Some(&p) = providers.first()
        {
            provider = p;
        }
        ui.horizontal_wrapped(|ui| {
            for &p in &providers {
                let on = p == provider;
                let b = Button::image_and_text(crate::providers_view::logo_image(ui.ctx(), p, 14.0), p.name()).selected(on);
                if ui.add(b).clicked() && !on {
                    provider = p;
                }
            }
        });
        let group: Vec<&api::Model> = list.iter().filter(|m| m.provider == provider).collect();
        if !group.iter().any(|m| m.id == self.settings.model)
            && let Some(m) = group.first()
        {
            self.settings.model = m.id.clone();
        }
        if self.settings.provider != Some(provider) {
            self.settings.provider = Some(provider);
            store::save_settings(&self.settings);
        }
        ui.add_space(12.0);
        caption(ui, "Model", t.ink3);
        ui.horizontal_wrapped(|ui| {
            for m in group {
                let on = self.settings.model == m.id;
                let resp = ui.selectable_label(on, crate::session_box::model_label(m));
                let resp = match crate::session_box::model_tip(m) {
                    Some(tip) => resp.on_hover_text(tip),
                    None => resp,
                };
                if resp.clicked() && !on {
                    self.settings.model = m.id.clone();
                    store::save_settings(&self.settings);
                }
            }
        });
        let cached_claude = list.iter().any(|m| m.provider == api::Provider::Claude);
        if (provider == api::Provider::Claude || !cached_claude)
            && let Some(e) = api::claude_models_error()
        {
            ui.horizontal_wrapped(|ui| {
                let note = if cached_claude { "Showing the last Claude model list. Couldn't refresh it" } else { "Couldn't load the Claude models" };
                caption(ui, &format!("{note}: {e}"), t.error);
                if ui.small_button("Retry").clicked() {
                    self.fetch_models(ui.ctx());
                }
            });
        }
    }

    /// The model's own levels; a saved one it lacks shows (and goes) as its
    /// nearest (`agent::effort_for`), and stays saved for models that have
    /// it.
    fn effort_row(&mut self, ui: &mut Ui, t: &Theme) {
        caption(ui, "Effort", t.ink3);
        ui.horizontal(|ui| {
            let shown = agent::effort_for(&self.settings.model, &self.settings.effort);
            let levels = agent::efforts(&self.settings.model);
            if levels.is_empty() {
                ui.label(RichText::new("Not supported by this model").color(t.ink3));
            }
            for e in levels {
                if ui.selectable_label(shown == e, e).clicked() && self.settings.effort != e {
                    self.settings.effort = e.to_string();
                    store::save_settings(&self.settings);
                }
            }
        });
    }

    pub(crate) fn new_freebuff_native(&self) -> bool {
        self.settings.freebuff_native_tools && self.new_freebuff()
    }

    fn new_freebuff(&self) -> bool {
        matches!(self.new_here, Here::Folder | Here::Super)
            && self.settings.provider.unwrap_or_else(|| api::Provider::of(&self.settings.model)) == api::Provider::Freebuff
    }

    pub(crate) fn freebuff_tools_row(&mut self, ui: &mut Ui, t: &Theme) {
        if !self.new_freebuff() {
            return;
        }
        ui.add_space(12.0);
        if ui.checkbox(&mut self.settings.freebuff_native_tools, "Use only Freebuff’s tools").changed() {
            store::save_settings(&self.settings);
        }
        if self.settings.freebuff_native_tools {
            ui.add(egui::Label::new(RichText::new("Skips Oak’s setup briefing and extra tools. Freebuff’s tools still run locally through Oak.").small().color(t.ink3)).wrap());
        }
    }

    /// Who the model is and how it works with the user.
    /// The user's extra instructions, for every conversation: their switch,
    /// and the text while it is on.
    pub(crate) fn extra_instructions(&mut self, ui: &mut Ui, t: &Theme) {
        let id = Id::unique("extra-instructions");
        let native = self.new_freebuff_native();
        let s = &mut self.settings;
        let toggle = ui.checkbox(&mut s.extra_instructions_on, "Extra instructions")
            .on_hover_text("Added to the end of the system prompt in every conversation. One already started picks up changes at its next summary.");
        let mut typed = false;
        if s.extra_instructions_on {
            ui.add_space(6.0);
            let field = TextEdit::multiline(&mut s.extra_instructions).id(id).desired_width(ui.available_width()).desired_rows(3).hint_text("e.g. Keep answers short, and use British spelling");
            typed = crate::text_menu::add(ui, field).changed();
            if toggle.changed() {
                ui.memory_mut(|m| m.request_focus(id));
            }
            if native {
                ui.label(RichText::new("Not sent with Freebuff's own prompt and tools.").small().color(t.ink3));
            }
        }
        if typed || toggle.changed() {
            agent::prompt::set_extra(s.extra_instructions_on, &s.extra_instructions);
        }
        if toggle.changed() {
            store::save_settings(s);
        } else if typed {
            self.bench.extra_typed = Some(std::time::Instant::now());
        }
    }

    /// Saves the extra instructions once typing in them rests, or Oak
    /// closes: a save waits for the disk, too long for each key.
    pub(crate) fn save_extra(&mut self, ctx: &egui::Context) {
        const REST: std::time::Duration = std::time::Duration::from_millis(400);
        let Some(at) = self.bench.extra_typed else { return };
        if at.elapsed() < REST && !ctx.input(|i| i.viewport().close_requested()) {
            return ctx.request_repaint_after(REST - at.elapsed().min(REST));
        }
        self.bench.extra_typed = None;
        store::save_settings(&self.settings);
    }

    pub(crate) fn role_row(&mut self, ui: &mut Ui, t: &Theme) {
        caption(ui, "System prompt", t.ink3);
        crate::agent_options::prompt_picker(ui, t, &mut self.settings);
        let provider = self.settings.provider.unwrap_or_else(|| api::Provider::of(&self.settings.model));
        let note = match provider {
            api::Provider::Quick => Some("Quick uses its own system prompt."),
            api::Provider::Freebuff => Some("Freebuff uses its own system prompt; Oak sends this preset in its setup briefing."),
            _ if self.new_here != Here::Code && agent::agy::harness_model(provider, &self.settings.model) => Some("This model uses Antigravity’s system prompt."),
            _ => None,
        };
        if let Some(note) = note {
            ui.label(RichText::new(note).small().color(t.ink3));
        }
    }

    /// Starts a conversation with a message, a goal, or both; a super
    /// agent, when the New screen makes one, by the name it was given.
    pub(crate) fn start_conversation(&mut self, text: String, images: Vec<Value>, cmd: Option<Command>, ctx: &egui::Context) {
        if let Some(to) = self.new_on() {
            return self.start_on_peer(&to, text, images, cmd, ctx);
        }
        let named = if self.new_here == Here::Super {
            let name = crate::look::one_line(&self.new_super_name);
            if name.is_empty() {
                self.hint = Some("Name required".into());
                return;
            }
            Some((agent::prompt::SUPER_ROLE.to_string(), name))
        } else if self.new_here == Here::Oak {
            Some((crate::overseer::ROLE.to_string(), String::new()))
        } else {
            None
        };
        let made = named.is_some();
        let tab = self.current_tab().map(str::to_string);
        if self.bench.new_worktree && matches!(self.new_here, Here::Folder | Here::Code | Here::MiniSwe)
            && let Some(tab) = tab.as_ref().filter(|tab| crate::workbench_new::is_new(tab))
        {
            if self.settings.folder.trim().is_empty() {
                self.hint = Some("Choose a Git folder to work in a worktree".into());
                return;
            }
            if !self.bench.worktree_jobs.contains_key(tab)
                && let Some((conv, cmd)) = self.prepare_conversation(&text, cmd, named)
            {
                self.start_in_worktree(tab.clone(), conv, text, images, cmd, ctx);
            }
            return;
        }
        let Some(id) = self.start_conversation_as(text, images, cmd, named, ctx) else { return };
        if made {
            self.new_super_name.clear();
        }
        if let Some(tab) = tab {
            self.fill_new_tab(&tab, &id);
        }
    }

    /// Starts a conversation; with `named`, one a plugin starts: in that
    /// role, and by that title if it gives one (never retitled then).
    /// Returns its id, or None with the hint saying why it didn't start.
    pub(crate) fn start_conversation_as(&mut self, text: String, images: Vec<Value>, cmd: Option<Command>, named: Option<(String, String)>, ctx: &egui::Context) -> Option<String> {
        let (conv, cmd) = self.prepare_conversation(&text, cmd, named)?;
        let id = self.launch_conversation(conv, text, images, cmd, ctx);
        self.open(id.clone());
        Some(id)
    }

    fn prepare_conversation(&mut self, text: &str, cmd: Option<Command>, named: Option<(String, String)>) -> Option<(Conversation, Option<Command>)> {
        // A chat has no folder, no goal and no role (a plugin's start is
        // never one).
        let chat = self.new_here == Here::Chat && named.is_none();
        let code_mode = self.new_here == Here::Code && named.is_none();
        let mini_swe = self.new_here == Here::MiniSwe && named.is_none();
        let skydive = self.new_here == Here::Skydive && named.is_none();
        let provider = self.settings.provider.unwrap_or_else(|| api::Provider::of(&self.settings.model));
        let now = api::now_ms();
        let folder = if chat {
            std::path::PathBuf::new()
        } else {
            let typed = self.settings.folder.trim();
            if typed.is_empty() {
                if skydive {
                    instructions::user_home()
                } else if crate::workbench::on() {
                    // ("No folder": it works in one of its own.)
                    crate::workbench_new::work_folder(&now.to_string())
                } else {
                    self.hint = Some("Folder required".into());
                    return None;
                }
            } else {
                let folder = instructions::expand_home(typed, &instructions::user_home());
                if !folder.is_dir() {
                    if skydive {
                        instructions::user_home()
                    } else {
                        self.hint = Some(format!("Folder not found: {}", folder.display()));
                        return None;
                    }
                } else {
                    folder
                }
            }
        };
        if !matches!(&*self.models.lock().unwrap(), Some(Ok(_))) || self.settings.model.is_empty() {
            self.hint = Some("Model required".into());
            return None;
        }
        if let Some(why) = agent::chat_refuses_provider(chat, provider)
            .or_else(|| agent::code_mode_refuses_provider(code_mode, provider))
            .or_else(|| mini_swe.then(|| agent::mini_swe::refuses_provider(provider)).flatten())
        {
            self.hint = Some(why);
            return None;
        }
        if code_mode && let Err(e) = crate::code_mode::node() {
            self.hint = Some(crate::code_mode::missing(&e));
            return None;
        }
        let freebuff_native_tools = self.new_freebuff_native() && named.as_ref().is_none_or(|(role, _)| role == agent::prompt::SUPER_ROLE);
        if freebuff_native_tools && matches!(&cmd, Some(Command::Goal(g, _)) if !g.is_empty()) {
            self.hint = Some(agent::FREEBUFF_NATIVE_GOAL.into());
            return None;
        }
        let cmd = cmd.filter(|_| !chat && !mini_swe);
        if crate::workbench_new::is_own_folder(&folder)
            && let Err(e) = std::fs::create_dir_all(&folder)
        {
            self.hint = Some(format!("Couldn't make a folder for it: {e}"));
            return None;
        }
        store::save_settings(&self.settings);
        let custom_prompt = if chat || mini_swe || named.is_some() { None } else {
            self.settings.custom_prompts.iter().find(|p| p.id == self.settings.role).cloned()
        };
        let role = if chat || mini_swe {
            String::new()
        } else if let Some(p) = &custom_prompt {
            p.id.clone()
        } else {
            agent::prompt::role(named.as_ref().map_or(self.settings.role.as_str(), |(role, _)| role.as_str())).id.to_string()
        };
        let tool_policy = if chat || named.is_some() { Default::default() } else { self.settings.tool_policy.clone() };
        let mut conv = Conversation {
            id: now.to_string(),
            title: String::new(),
            folder,
            provider: Some(provider),
            model: self.settings.model.clone(),
            effort: agent::effort_for(&self.settings.model, &self.settings.effort),
            checker: self.settings.checker.clone(),
            role,
            custom_prompt,
            tool_policy,
            freebuff_native_tools,
            chat,
            code_mode,
            mini_swe,
            skydive,
            messages: Default::default(),
            last_message_at: now,
            next_task_id: 0,
            rolling: rolling::State { off: !self.settings.rolling, ..Default::default() },
            ..Default::default()
        };
        if conv.role == crate::overseer::ROLE {
            conv.prefix.kits.push(crate::overseer::kit::KIT.into());
        }
        if skydive {
            conv.prefix.kits.push("WINDOW".into());
            if conv.title.is_empty() && text.is_empty() {
                conv.title = "Skydive".into();
            }
        }
        if let Some(Command::Goal(g, _) | Command::Swarm(g)) = &cmd {
            conv.title = g.lines().next().unwrap_or("").head(60);
        }
        if let Some((_, title)) = named
            && !title.is_empty()
        {
            conv.title = title;
            conv.titled = true;
        }
        Some((conv, cmd))
    }

    pub(crate) fn launch_conversation(&mut self, conv: Conversation, text: String, images: Vec<Value>, cmd: Option<Command>, ctx: &egui::Context) -> String {
        let id = conv.id.clone();
        if conv.skydive {
            crate::skydive::activate(&id, 0);
        }
        let s = Session::start(conv, ctx.clone());
        if let Some(cmd) = cmd {
            s.command(cmd);
        }
        if !text.is_empty() || !images.is_empty() {
            s.send(text, images);
        }
        self.sessions.insert(id.clone(), s);
        id
    }
}
