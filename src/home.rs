//! Home's parts: the wallpaper (`wallpaper.rs`), the conversations as lists
//! show them, the accounts' column and the update notice. Its page is laid
//! out in `workbench_home.rs`, the lists' in `workbench_pages.rs`.

use super::*;
use crate::api::Provider;
pub(crate) use crate::look::{BAR_ROOM, list_rows, row_title_color};
use crate::widgets::{LINK_COPIED, add_field, clip_width, sign_in_heading, state_mark, Mark};

use crate::composer::{
    aistudio_panel, musecode_panel, nodeclub_panel, openrouter_panel, refuseless_panel, side_box,
    usage_panel,
};

/// A row's folder, with the computer it runs on or was started from.
fn where_it_runs(c: &Conversation, folder: String) -> String {
    match (&c.peer, &c.from) {
        (Some(p), _) => format!("{folder} on {}", p.name),
        (_, Some(f)) => format!("{folder}, for {}", f.name),
        _ => folder,
    }
}

#[oak_macros::by_module]
impl App {
    /// The wallpaper Settings picks, over all of `rect`; the forest while
    /// a file's first frame is decoded, and when it can't be read.
    pub(crate) fn paint_wallpaper(&mut self, ui: &Ui, rect: Rect) {
        let file = &self.settings.wallpaper;
        if file.is_empty() {
            self.wallpaper = None;
        } else if self.wallpaper.as_ref().is_none_or(|w| &w.file != file) {
            self.wallpaper = Some(wallpaper::Player::new(file));
        }
        let tex = match self.wallpaper.as_mut().and_then(|w| w.frame(ui.ctx())) {
            Some(tex) => tex.clone(),
            None => picture(ui.ctx(), &mut self.pictures, "forest-home"),
        };
        paint_cover(ui.painter(), rect, &tex, Color32::WHITE);
    }

    /// The left cell, in `chats`: the list its tab picks.
    pub(crate) fn chats_cell(&mut self, ui: &mut Ui, t: &Theme, chats: Rect) {
        let key = match self.home_list.as_str() {
            EXTERNAL_TAB => {
                self.local_list(ui, t, chats, EXTERNAL_TAB);
                None
            }
            CLOUD_TAB => {
                ui.scope_builder(UiBuilder::new().max_rect(chats), |ui| {
                    cloud_list_view(ui, t, cloud::Provider::OWN)
                })
                .inner
            }
            crate::plugins_view::TAB => {
                let icons = &self.settings.plugin_icons;
                let asked = ui
                    .scope_builder(UiBuilder::new().max_rect(chats), |ui| {
                        crate::plugins_view::show(ui, t, chats, "", icons)
                    })
                    .inner;
                self.plugins_asked(asked);
                None
            }
            crate::mcp_view::TAB => {
                ui.scope_builder(UiBuilder::new().max_rect(chats), |ui| {
                    crate::mcp_view::show(ui, t, chats)
                });
                None
            }
            id => match plugin_tab(id) {
                Some(tab) => {
                    ui.scope_builder(UiBuilder::new().max_rect(chats), |ui| tab.show(ui, self));
                    None
                }
                // (Also a tab whose plugin is gone: the conversations.)
                None => {
                    self.local_list(ui, t, chats, if id == PHONE_TAB { PHONE_TAB } else { LOCAL_TAB });
                    None
                }
            },
        };
        if let Some(key) = key {
            self.open(key);
        }
    }

    /// This machine's conversations, in `area`: the search field over the
    /// list once there is something to search, and the list.
    fn local_list(&mut self, ui: &mut Ui, t: &Theme, mut area: Rect, which: &str) {
        let mut rows = self.chat_rows_of(which);
        let external = which == EXTERNAL_TAB;
        if external && rows.is_empty() {
            crate::widgets::center_note(ui, t, area, "No External conversations yet. Start one with oak-worker run.");
            return;
        }
        if which == PHONE_TAB && rows.is_empty() {
            crate::widgets::center_note(ui, t, area, "Conversations you start on your phone are listed here.");
            return;
        }
        let sort = ChatSort::from_setting(&self.settings.chat_sort);
        match sort {
            ChatSort::Scratchpad => {
                // The sizes come from the background scan (`crate::scratch`),
                // scanned again when older than 15 seconds; until the first
                // one is in, the list stays the latest first.
                let scan = crate::scratch::scan(Duration::from_secs(15), ui.ctx());
                if scan.at.is_some() {
                    let sizes: HashMap<&str, u64> = scan
                        .pads
                        .iter()
                        .flat_map(|p| p.owners.iter().map(|o| (o.as_str(), p.bytes)))
                        .collect();
                    sort_by_scratch(&mut rows, |id| sizes.get(id).copied());
                }
            }
            ChatSort::Folder => sort_by_folder(&mut rows),
            ChatSort::Recent => {}
        }
        // The list narrows to a model too. (One whose last conversation went
        // is let go.)
        let mut models: Vec<(String, usize)> = vec![];
        for r in rows.iter().filter(|r| !r.model.is_empty()) {
            match models.iter_mut().find(|m| m.0 == r.model) {
                Some(m) => m.1 += 1,
                None => models.push((r.model.clone(), 1)),
            }
        }
        if !models.iter().any(|m| m.0 == self.bench.model) {
            self.bench.model.clear();
        }
        let mut enter = false;
        if !rows.is_empty() || !self.chat_filter.is_empty() {
            let (top, right) = (area.top() + 8.0, area.right() - BAR_ROOM - 8.0);
            let sort_rect = Rect::from_min_max(
                egui::pos2((right - SORT_W).max(area.left() + 8.0), top),
                egui::pos2(right, top + SEARCH_H),
            );
            let mut end = sort_rect.left() - 6.0;
            if models.len() > 1 {
                let rect = Rect::from_min_max(egui::pos2((end - MODEL_W).max(area.left() + 8.0), top), egui::pos2(end, top + SEARCH_H));
                if let Some(pick) = model_button(ui, t, rect, &models, &self.bench.model) {
                    self.bench.model = pick;
                }
                end = rect.left() - 6.0;
            }
            let field = Rect::from_min_max(
                egui::pos2(area.left() + 8.0, top),
                egui::pos2(end.max(area.left() + 8.0), top + SEARCH_H),
            );
            enter = search_field(ui, t, field, &mut self.chat_filter);
            if let Some(pick) = sort_button(ui, t, sort_rect, sort).filter(|s| *s != sort) {
                self.settings.chat_sort = pick.setting().into();
                store::save_settings(&self.settings);
            }
            area.min.y = field.bottom() + 4.0;
        }
        if let Some(st) = crate::scratch::clearing() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            let font = FontId::proportional(11.5);
            let text = clip_width(ui, &clear_caption(&st), &font, area.width() - 24.0);
            ui.painter().text(
                egui::pos2(area.left() + 12.0, area.top() + 9.0),
                Align2::LEFT_CENTER,
                text,
                font,
                t.ink3,
            );
            area.min.y += 20.0;
        }
        if !self.bench.model.is_empty() {
            rows.retain(|r| r.model == self.bench.model);
        }
        let rows = filter_rows(rows, &self.chat_filter);
        let pick = if rows.is_empty() && !self.chat_filter.trim().is_empty() {
            ui.painter().text(
                area.center(),
                Align2::CENTER_CENTER,
                "No matching conversations",
                FontId::proportional(12.5),
                t.ink3,
            );
            None
        } else {
            let mut menu = |ui: &mut Ui, id: &str| {
                self.conversation_menu(ui, id);
            };
            ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
                chat_list(ui, t, &rows, Some(&mut menu))
            })
            .inner
        };
        // Enter in the search field opens the first match.
        if enter
            && !self.chat_filter.trim().is_empty()
            && let Some(first) = rows.first()
        {
            self.open(first.id.clone());
        }
        if let Some(id) = pick {
            self.open(id);
        }
    }

    /// Asks before deleting a conversation, which can't be undone.
    pub(crate) fn delete_chat_dialog(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(id) = self.deleting_chat.clone() else {
            return;
        };
        let Some(s) = self.sessions.get(&id) else {
            self.deleting_chat = None;
            return;
        };
        let title = s.conv.lock().unwrap().title.clone();
        let title = if title.is_empty() {
            "Untitled".to_string()
        } else {
            title
        };
        let body = |ui: &mut Ui| {
            ui.label(RichText::new("The conversation, its side chat, its agents, its transcript files and pictures no other conversation uses go. This can't be undone.").color(t.ink2));
        };
        let (delete, close) = crate::widgets::confirm_dialog(
            ctx,
            t,
            "chat-delete",
            &format!("Delete {title}?"),
            body,
            None,
            "Delete",
            false,
        );
        if delete {
            self.delete_conversation(&id);
        }
        if delete || close {
            self.deleting_chat = None;
        }
    }

    /// The dialog about an account's usage-limit reset, the only place
    /// one is used (`resets_view`).
    pub(crate) fn reset_dialog(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(d) = &mut self.reset_dialog else {
            return;
        };
        let (open, used) = d.show(ctx, t);
        if !open {
            self.reset_dialog = None;
            if used {
                self.account.lock().unwrap().fetched = None; // its usage changed: fetch it again now
            }
        }
    }

    /// The conversations, the latest first.
    /// (Those started on a phone only when they aren't listed apart.)
    pub(crate) fn chat_rows(&self) -> Vec<ChatRow> {
        let mut rows = self.chat_rows_in(false);
        if self.settings.remote_apart {
            rows.retain(|r| !r.phone);
        }
        rows
    }

    /// Those of a list on the Conversations page (`home_list`).
    fn chat_rows_of(&self, list: &str) -> Vec<ChatRow> {
        match list {
            EXTERNAL_TAB => self.chat_rows_in(true),
            PHONE_TAB => self.chat_rows_in(false).into_iter().filter(|r| r.phone).collect(),
            _ => self.chat_rows(),
        }
    }

    /// Makes conversation `id` a phone conversation, or one of the others.
    pub(crate) fn set_phone(&mut self, id: &str, on: bool) {
        if let Some(s) = self.sessions.get(id) {
            let mut c = s.conv.lock().unwrap();
            c.phone = on;
            c.save();
        }
    }

    /// Shows the conversations started on a phone.
    pub(crate) fn go_phone_conversations(&mut self) {
        self.home_list = PHONE_TAB.into();
        self.settings_from = None;
        self.page = Page::Home;
        self.go(crate::workbench::Place::Conversations);
    }

    pub(crate) fn chat_rows_in(&self, external: bool) -> Vec<ChatRow> {
        // Most conversations use the same few models: look each name up once.
        let mut names: HashMap<String, String> = HashMap::new();
        let work = crate::workbench_new::work_dir();
        let mut rows: Vec<ChatRow> = Vec::with_capacity(self.sessions.len());
        rows.extend(self
            .sessions
            .iter()
            .filter_map(|(id, s)| {
                let c = s.conv.lock().unwrap();
                if c.side_chat_of.is_some() || crate::overseer::is(id) || c.external.is_some() != external || self.is_temporary(id) || c.parent.as_deref().is_some_and(|p| self.is_temporary(p)) {
                    return None;
                }
                let own = c.folder.parent() == Some(work.as_path()) || (c.peer.is_some() && c.folder.as_os_str().is_empty());
                // (A chat has no folder: it says it is one.)
                let folder = if c.chat {
                    "Chat".to_string()
                } else if own {
                    "No folder".to_string()
                } else {
                    c.folder
                        .file_name()
                        .map(|f| f.to_string_lossy().into_owned())
                        .unwrap_or_default()
                };
                let glance = s.glance(&c);
                let model = c.model.clone();
                let model_name = match names.get(&model) {
                    Some(name) => name.clone(),
                    None => {
                        let name = self.model_name(&model);
                        names.insert(model.clone(), name.clone());
                        name
                    }
                };
                Some(ChatRow {
                    id: id.clone(),
                    title: if c.title.is_empty() {
                        "Untitled".into()
                    } else {
                        c.title.clone()
                    },
                    folder_path: if c.chat {
                        "Chat".into()
                    } else if own {
                        "No folder".into()
                    } else {
                        c.folder.display().to_string()
                    },
                    model: model_name,
                    model_id: model,
                    // A subagent says so, and which session started it.
                    folder: where_it_runs(&c, match c.parent.as_deref().and_then(|p| self.sessions.get(p)) {
                        Some(p) => {
                            let title = p.conv.lock().unwrap().title.clone();
                            format!(
                                "{folder}, agent {} of {}",
                                c.agent_id,
                                if title.is_empty() { "Untitled" } else { &title }
                            )
                        }
                        // And a super agent, that it is one.
                        _ if c.role == crate::agent::prompt::SUPER_ROLE => {
                            format!("{folder}, super agent")
                        }
                        _ if c.code_mode => format!("{folder}, Code Mode"),
                        _ if c.mini_swe => format!("{folder}, Mini SWE"),
                        _ if c.mix.is_some() => format!("{folder}, Mix"),
                        _ => folder,
                    }),
                    at: c.last_message_at,
                    busy: glance.busy,
                    paused: glance.paused,
                    tasks: glance.tasks,
                    flagged: glance.flagged,
                    // (One another computer's agent started has no parent here.)
                    renamable: c.parent.is_none() || c.from.is_some(),
                    icon: self.settings.chat_icons.get(id).cloned(),
                    scratch: None,
                    phone: c.phone,
                })
            }));
        rows.sort_by_key(|r| std::cmp::Reverse(r.at));
        rows
    }

    /// The providers with accounts, each a box with their accounts summed;
    /// a click opens its accounts below it (a right-click on one for what
    /// can be done with it: no picking, conversations keep to theirs, see
    /// `crate::rotation`). Pinned under them, the button to add another
    /// (or the form adding one), the list fading out above it.
    pub(crate) fn account_column(&mut self, ui: &mut Ui, t: &Theme) {
        // A removal or move done in the background.
        if let Some(rx) = &self.account_job
            && let Ok(r) = rx.try_recv()
        {
            self.account_job = None;
            self.account_note = r.err();
            self.signed_in = still_signed_in();
            if self.signed_in {
                self.fetch_models(ui.ctx());
            }
            self.account.lock().unwrap().fetched = None; // fetch again now
        }
        let area = ui.max_rect();
        let foot_h = if self.adding_form_open() {
            crate::composer::COMPOSER_H
        } else {
            40.0
        };
        let list = Rect::from_min_max(
            area.min,
            egui::pos2(area.right(), area.bottom() - foot_h - HOME_GAP),
        );
        let foot = Rect::from_min_max(
            egui::pos2(area.left(), area.bottom() - foot_h),
            egui::pos2(area.right() - 8.0, area.bottom()),
        );
        let mut act = None;
        let mut reset = None;
        let busy = self.account_job.is_some();
        ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
            ScrollArea::vertical()
                .id_salt("home-accounts")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = HOME_GAP;
                    // The boxes stop short of the right edge, where the scroll bar goes.
                    let w = ui.available_width() - 8.0;
                    ui.set_max_width(w);
                    self.computers_rows(ui, t);
                    // What plugins say first (a connection's state).
                    for h in &crate::plugins::parts().hooks {
                        h.providers_top(ui, self);
                    }
                    if let Some(e) = &self.account_note {
                        crate::widgets::error_note(ui, t, e);
                    }
                    // A copied sign-in link, until that sign-in stops waiting.
                    if let Some(p) = self.link_copied {
                        let waiting = match p {
                            Provider::Quick => matches!(
                                crate::quick::login::state(),
                                Some(crate::quick::login::State::Waiting { .. })
                            ),
                            _ => freebuff::login_pending(),
                        };
                        if waiting {
                            caption(ui, LINK_COPIED, t.ink3);
                        } else {
                            self.link_copied = None;
                        }
                    }
                    // Logins kept on this machine though meant for the vault.
                    for note in [
                        codex::note(),
                        antigravity::note(),
                        openrouter::KEYS.note(),
                        crate::nodeclub::KEYS.note(),
                        crate::refuseless::KEYS.note(),
                        crate::musecode::KEYS.note(),
                        crate::aistudio::KEYS.note(),
                        freebuff::note(),
                        crate::quick::login::note(),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        caption(ui, &note, t.ink3);
                    }
                    if busy {
                        crate::widgets::working(ui, t, "Updating accounts…");
                    }
                    for p in Provider::ALL {
                        let n = providers_view::account_count(p);
                        if n == 0 {
                            continue;
                        }
                        let open = self.providers_open.contains(&p);
                        if providers_view::provider_box(
                            ui,
                            t,
                            p,
                            n,
                            &providers_view::shown(p),
                            open,
                            w,
                        )
                        .clicked()
                        {
                            if open {
                                self.providers_open.retain(|&o| o != p);
                            } else {
                                self.providers_open.push(p);
                            }
                        }
                        if open {
                            // Its accounts: darker, a little narrower, close
                            // under it, as a drop-down.
                            ui.add_space(4.0 - HOME_GAP);
                            ui.scope(|ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                account_cards(ui, t, p, w, busy, &mut act, &mut reset);
                            });
                        }
                    }
                    // Room for the fade at the end.
                    ui.add_space(8.0);
                });
        });
        providers_view::fade(
            ui.painter(),
            Rect::from_min_max(
                egui::pos2(list.left(), list.bottom() - 22.0),
                egui::pos2(list.right() - 8.0, list.bottom() + 1.0),
            ),
            t.bg,
        );
        ui.scope_builder(UiBuilder::new().max_rect(foot), |ui| {
            self.add_account_box(ui, t)
        });
        if let Some((id, grant)) = reset
            && let Some(a) = api::accounts().into_iter().find(|a| a.id == id)
        {
            self.reset_dialog = Some(crate::resets_view::ResetDialog::open(ui.ctx(), &a, &grant));
        }
        // Removals and moves can wait on a vault: they run in the
        // background, and the column says when they are done.
        if let Some(AccountAct::EditLocal) = act {
            if let Some(s) = local::server() {
                self.local_form = settings::LocalForm::edit(&s);
                self.adding_local = true;
            }
        } else if let Some(act) = act {
            let (tx, rx) = std::sync::mpsc::channel();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let _ = tx.send(run_account_act(act));
                ctx.request_repaint();
            });
            self.account_note = None;
            self.account_job = Some(rx);
        }
    }

    /// A form adding an account is open (it takes the place of the button).
    fn adding_form_open(&self) -> bool {
        self.codex_login.is_some()
            || self.antigravity_login.is_some()
            || self.adding_local
            || self.adding_openrouter.open
            || self.adding_nodeclub.open
            || self.adding_refuseless.open
            || self.adding_musecode.open
            || self.adding_aistudio.open
            || self.adding.is_some()
    }

    /// "+ Add account", which asks what to add: a Claude account, a Codex
    /// account, an API key (OpenRouter, Muse Code, NodeClub, Refuseless), a Freebuff account or a
    /// local server. While one is being added, its box.
    fn add_account_box(&mut self, ui: &mut Ui, t: &Theme) {
        let w = ui.available_width();
        if self.adding_form(ui, t, w) {
            return;
        }
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 40.0), Sense::click());
        let hovered = resp.hovered();
        let p = ui.painter();
        p.rect_filled(rect, 0.0, if hovered { t.panel2 } else { t.panel });
        p.rect_stroke(
            rect,
            0.0,
            Stroke::new(1.0, if hovered { t.ink3 } else { t.line }),
            egui::StrokeKind::Inside,
        );
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "+  Add account",
            FontId::proportional(13.0),
            if hovered { t.ink } else { t.ink3 },
        );
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let pick = egui::Popup::menu(&resp)
            .width(w)
            .show(add_menu)
            .and_then(|r| r.inner);
        self.account_note = if pick.is_some() {
            None
        } else {
            self.account_note.take()
        };
        if pick.is_some() {
            self.link_copied = None;
        }
        if let Some(pick) = pick {
            self.start_adding(ui.ctx(), pick);
        }
    }

    /// The box of what is being added, if anything: a form adding a Codex
    /// login, a local server or a key, or a Claude login's code. True when
    /// one showed.
    fn adding_form(&mut self, ui: &mut Ui, t: &Theme, w: f32) -> bool {
        if self.sign_in_form(ui, t, w) {
            return true;
        }
        // True once added.
        let added = if self.adding_local {
            Some(self.local_add_box(ui, t, w))
        } else if self.adding_openrouter.open {
            Some(self.openrouter_add_box(ui, t, w))
        } else if self.adding_nodeclub.open {
            Some(self.nodeclub_add_box(ui, t, w))
        } else if self.adding_refuseless.open {
            Some(self.refuseless_add_box(ui, t, w))
        } else if self.adding_musecode.open {
            Some(self.musecode_add_box(ui, t, w))
        } else if self.adding_aistudio.open {
            Some(self.aistudio_add_box(ui, t, w))
        } else {
            None
        };
        if added == Some(true) {
            self.accounts_changed(ui.ctx());
        }
        added.is_some()
    }

    /// The pending browser sign-in that needs a form, on Home or in a plugin.
    pub(crate) fn sign_in_form(&mut self, ui: &mut Ui, t: &Theme, w: f32) -> bool {
        let added = if self.codex_login.is_some() {
            Some(self.codex_add_box(ui, t, w))
        } else if self.antigravity_login.is_some() {
            Some(self.antigravity_add_box(ui, t, w))
        } else {
            None
        };
        if let Some(added) = added {
            if added {
                self.accounts_changed(ui.ctx());
            }
            return true;
        }
        let Some(add) = &mut self.adding else {
            return false;
        };
        let (done, cancel) = add_box(ui, t, add, w, self.sign_in_copied);
        if cancel {
            self.adding = None;
        } else if done && !add.code.trim().is_empty() {
            match api::finish_login(&add.login, &add.code) {
                Ok(()) => {
                    self.adding = None;
                    self.account.lock().unwrap().fetched = None; // fetch its usage now
                }
                Err(e) => add.error = Some(e),
            }
        }
        true
    }

    /// Starts adding what was picked from "+ Add account". Sign-in links
    /// go on the clipboard for the user to paste in their browser.
    fn start_adding(&mut self, ctx: &egui::Context, pick: Add) {
        let provider = match pick {
            Add::Browser(provider) => provider,
            Add::OpenRouter => return self.adding_openrouter.open = true,
            Add::NodeClub => return self.adding_nodeclub.open = true,
            Add::Refuseless => return self.adding_refuseless.open = true,
            Add::MuseCode => return self.adding_musecode.open = true,
            Add::AiStudio => return self.adding_aistudio.open = true,
            Add::Local => return self.adding_local = true,
        };
        match self.start_sign_in(ctx, provider) {
            Ok(url) => {
                ctx.copy_text(url);
                self.sign_in_copied = true;
                if matches!(provider, Provider::Quick | Provider::Freebuff) {
                    self.link_copied = Some(provider);
                }
            }
            Err(e) => self.account_note = Some(e),
        }
    }

    /// Starts a built-in browser sign-in for Home or a plugin. The caller
    /// presents the URL; Oak keeps the verifier, callbacks and credentials.
    pub(crate) fn start_sign_in(&mut self, ctx: &egui::Context, provider: Provider) -> Result<String, String> {
        if self.adding_form_open() {
            return Err("Finish or cancel the account form that's already open.".into());
        }
        let url = match provider {
            Provider::Claude => {
                let login = api::start_login();
                let url = login.url.clone();
                self.adding = Some(AddAccount {
                    login,
                    code: String::new(),
                    error: None,
                });
                url
            }
            Provider::Codex => {
                let login = codex::start_login();
                let url = login.url.clone();
                self.codex_login = Some(login);
                url
            }
            Provider::Antigravity => {
                let login = antigravity::start_login();
                let url = login.url.clone();
                self.antigravity_login = Some(login);
                url
            }
            Provider::Quick => start_quick_sign_in(ctx)?,
            Provider::Freebuff => {
                if freebuff::login_pending() {
                    return Err("A Freebuff sign-in is already waiting for browser approval.".into());
                }
                let url = freebuff::login_start()?;
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    for _ in 0..150 {
                        std::thread::sleep(std::time::Duration::from_secs(2));
                        if freebuff::login_poll() {
                            freebuff::refresh_session();
                            api::note_signed_in();
                            ctx.request_repaint();
                            return;
                        }
                    }
                    freebuff::login_expire();
                    ctx.request_repaint();
                });
                url
            }
            _ => return Err("This provider doesn't support browser sign-in in Oak.".into()),
        };
        self.sign_in_copied = false;
        Ok(url)
    }
}

/// Starts a Quick sign-in, which finishes in the background (its listener
/// keeps the account), and repaints once it has: Home's Add account, and a
/// plugin's from any thread (`background_sign_in`).
pub(crate) fn start_quick_sign_in(ctx: &egui::Context) -> Result<String, String> {
    let url = crate::quick::login::start()?;
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        for _ in 0..300 {
            std::thread::sleep(std::time::Duration::from_secs(2));
            if !matches!(crate::quick::login::state(), Some(crate::quick::login::State::Waiting { .. })) {
                ctx.request_repaint();
                return;
            }
        }
    });
    Ok(url)
}

/// What "+ Add account" can add.
#[derive(Clone, Copy)]
enum Add {
    Browser(Provider),
    OpenRouter,
    NodeClub,
    Refuseless,
    MuseCode,
    AiStudio,
    Local,
}

/// "+ Add account"'s menu: a Claude account, then the other providers.
/// Gives the one picked.
fn add_menu(ui: &mut Ui) -> Option<Add> {
    let mut pick = None;
    // With a vault that takes new logins, they go there.
    let shared = api::signing_in_remotely();
    let tip = if shared {
        format!(
            "Adds a Claude account to {}, for every machine connected to it",
            api::vault_name()
        )
    } else {
        "Claude subscription, signed in in the browser".to_string()
    };
    let ctx = ui.ctx().clone();
    let item = |ui: &mut Ui, p: Provider, label: &str| {
        ui.add(Button::image_and_text(
            providers_view::logo_image(&ctx, p, 14.0),
            label,
        ))
    };
    if item(ui, Provider::Claude, "Claude account")
        .on_hover_text(tip)
        .clicked()
    {
        pick = Some(Add::Browser(Provider::Claude));
    }
    let remote = if shared {
        format!(" Shared through {}.", api::vault_name())
    } else {
        String::new()
    };
    for (provider, label, tip, add) in [
        (
            Provider::Codex,
            "Codex account",
            "ChatGPT plan, Codex models.",
            Add::Browser(Provider::Codex),
        ),
        (
            Provider::Antigravity,
            "Antigravity account",
            "Google Antigravity (Gemini, Claude, GPT-OSS), sign in with Google.",
            Add::Browser(Provider::Antigravity),
        ),
        (
            Provider::OpenRouter,
            "OpenRouter API key",
            "OpenRouter, pay per token.",
            Add::OpenRouter,
        ),
        (
            Provider::MuseCode,
            "Muse Code API key",
            "Meta's Muse models (Wonder, Spark, Ember), as Muse Code runs them: a Meta Model API key, pay per token.",
            Add::MuseCode,
        ),
        (
            Provider::NodeClub,
            "NodeClub API key",
            "NodeClub, OpenAI-compatible API (Qwen).",
            Add::NodeClub,
        ),
        (
            Provider::Freebuff,
            "Freebuff account",
            "Freebuff, sign in in the browser; its models run a separate system.",
            Add::Browser(Provider::Freebuff),
        ),
        (
            Provider::Refuseless,
            "Refuseless API key",
            "Refuseless, abliterated models, pay per token.",
            Add::Refuseless,
        ),
        (
            Provider::Quick,
            "AWS Quick account",
            "Amazon Quick, sign in in the browser. Its models run Quick's own agent, with the tools Oak runs in your folder.",
            Add::Browser(Provider::Quick),
        ),
        (
            Provider::AiStudio,
            "AI Studio API key",
            "Google AI Studio writes down what is said and sung in audio files for every model. Free with a key whose project has no billing; Google may then use the audio to improve its products.",
            Add::AiStudio,
        ),
    ] {
        if item(ui, provider, label)
            .on_hover_text(format!("{tip}{remote}"))
            .clicked()
        {
            pick = Some(add);
        }
    }
    let local = ui.add_enabled(
        !local::on(),
        Button::image_and_text(
            providers_view::logo_image(&ctx, Provider::Local, 14.0),
            "Local llama.cpp server",
        ),
    );
    if local.on_disabled_hover_text("Already added").clicked() {
        pick = Some(Add::Local);
    }
    if pick.is_some() {
        ui.close();
    }
    pick
}

/// When the accounts' usage was last fetched (in the background).
#[derive(Clone, Default)]
pub(crate) struct AccountState {
    pub(crate) fetched: Option<Instant>,
    pub(crate) loading: bool,
    /// `api::rotations()` then: a rotation fetches usage again.
    pub(crate) rotations: u64,
    /// Whether there were an OpenRouter key and a Codex login when the
    /// models were last listed: a sync with the vault that
    /// brings or takes one lists them again.
    pub(crate) services: Option<[bool; 8]>,
    /// Whether a Claude account was there last time: the model list is
    /// asked for again when one arrives.
    pub(crate) claude: Option<bool>,
}

/// Padding inside the box's cells, and between account boxes.
pub(crate) const HOME_GAP: f32 = 12.0;

/// Signing in another account: the code from the sign-in page goes in
/// here. Returns (Add pressed, Cancel pressed).
fn add_box(ui: &mut Ui, t: &Theme, add: &mut AddAccount, w: f32, copied: bool) -> (bool, bool) {
    side_box(ui, t, w, |ui| {
        sign_in_heading(ui, t, "Add account", &add.login.url);
        let edit = TextEdit::singleline(&mut add.code)
            .id(Id::unique("add-account-code"))
            .hint_text("Authorization code");
        add_field(ui, t, edit, None, add.error.as_ref(), |ui| {
            caption(ui, crate::widgets::sign_in_hint(copied), t.ink3);
        })
    })
    .inner
}

/// What a right-click on an account asked for: to remove it (or sign it
/// out), or to move logins on this machine to the vault.
enum AccountAct {
    Remove(Provider, String),
    Move(Provider, Vec<String>),
    /// To change the local server's address, name or context (opens its
    /// box; nothing runs in the background).
    EditLocal,
}

/// Does `act` (off the UI thread: it may wait on a vault).
fn run_account_act(act: AccountAct) -> Result<(), String> {
    match act {
        AccountAct::Remove(Provider::Claude, id) => {
            api::remove_account(id.parse().map_err(|_| "No such account.".to_string())?);
            Ok(())
        }
        AccountAct::Remove(Provider::Codex, id) => codex::sign_out(&id),
        AccountAct::Remove(Provider::Antigravity, id) => antigravity::sign_out(&id),
        AccountAct::Remove(Provider::OpenRouter, id) => openrouter::KEYS.remove(&id),
        AccountAct::Remove(Provider::NodeClub, id) => crate::nodeclub::KEYS.remove(&id),
        AccountAct::Remove(Provider::Refuseless, id) => crate::refuseless::KEYS.remove(&id),
        AccountAct::Remove(Provider::MuseCode, id) => crate::musecode::KEYS.remove(&id),
        AccountAct::Remove(Provider::AiStudio, id) => crate::aistudio::KEYS.remove(&id),
        AccountAct::Remove(Provider::Quick, id) => crate::quick::login::sign_out(&id),
        AccountAct::Remove(Provider::Freebuff, id) => freebuff::sign_out(&id),
        AccountAct::Remove(Provider::Local, _) => {
            local::remove();
            Ok(())
        }
        AccountAct::Remove(Provider::Plugin, _) | AccountAct::EditLocal => Ok(()),
        AccountAct::Move(p, ids) => ids.iter().try_for_each(|id| match p {
            Provider::Claude => {
                api::move_to_vault(id.parse().map_err(|_| "No such account.".to_string())?)
            }
            Provider::Codex => codex::move_to_vault(id),
            Provider::Antigravity => antigravity::move_to_vault(id),
            Provider::OpenRouter => openrouter::KEYS.move_to_vault(id),
            Provider::NodeClub => crate::nodeclub::KEYS.move_to_vault(id),
            Provider::Refuseless => crate::refuseless::KEYS.move_to_vault(id),
            Provider::MuseCode => crate::musecode::KEYS.move_to_vault(id),
            Provider::AiStudio => crate::aistudio::KEYS.move_to_vault(id),
            Provider::Freebuff => freebuff::move_to_vault(id),
            Provider::Quick => crate::quick::login::move_to_vault(id),
            Provider::Local | Provider::Plugin => Ok(()),
        }),
    }
}

/// Any login or key is left (or a vault, which has them).
fn still_signed_in() -> bool {
    Provider::ALL.iter().any(|p| p.on())
}

/// One account under its provider's box: `panel` draws it (darker, `w`
/// less a margin each side); a right-click offers moving it to the vault (`movable`) and `remove`.
#[allow(clippy::too_many_arguments)]
fn account_card(
    ui: &mut Ui,
    t: &Theme,
    w: f32,
    id: (Provider, &str),
    movable: bool,
    remove: &str,
    busy: bool,
    act: &mut Option<AccountAct>,
    panel: impl FnOnce(&mut Ui, &Theme, f32) -> egui::Response,
) {
    let mut dark = t.clone();
    dark.panel = crate::theme::mix(t.panel, t.bg, 0.65);
    let r = ui.horizontal(|ui| {
        ui.add_space(8.0);
        panel(ui, &dark, w - 16.0)
    });
    let resp = ui.interact(
        r.inner.rect,
        Id::unique(("account-card", id.0.id(), id.1)),
        Sense::click(),
    );
    // (The right-click menu is the only way to move or remove an account.)
    let resp = resp.on_hover_text(if movable {
        "On this machine. Right-click to move or remove it."
    } else {
        "Right-click for options"
    });
    if busy {
        return;
    }
    // The menu stays only while its card stays put: Esc, a scroll, or the
    // card moving (the column scrolled, a box opened above) closes it, so
    // it can never sit beside another account.
    let menu = egui::Popup::default_response_id(&resp);
    let at = menu.with("card-at");
    if egui::Popup::is_id_open(ui.ctx(), menu) {
        let opened_at = ui.ctx().data(|d| d.get_temp::<Rect>(at));
        let (esc, scrolled) = ui.input(|i| {
            (
                i.key_pressed(egui::Key::Escape),
                i.raw
                    .events
                    .iter()
                    .any(|e| matches!(e, egui::Event::MouseWheel { .. }))
                    || i.smooth_scroll_delta != egui::Vec2::ZERO,
            )
        });
        if esc || scrolled || opened_at.is_some_and(|r| r != resp.rect) {
            egui::Popup::close_id(ui.ctx(), menu);
            ui.ctx().data_mut(|d| d.remove::<Rect>(at));
            return;
        }
        if opened_at.is_none() {
            ui.ctx().data_mut(|d| d.insert_temp(at, resp.rect));
        }
    } else {
        ui.ctx().data_mut(|d| d.remove::<Rect>(at));
    }
    resp.context_menu(|ui| {
        if movable
            && ui
                .button(format!("Move to {}", api::vault_name()))
                .clicked()
        {
            *act = Some(AccountAct::Move(id.0, vec![id.1.to_string()]));
            ui.close();
        }
        if id.0 == Provider::Local && ui.button("Edit server").clicked() {
            *act = Some(AccountAct::EditLocal);
            ui.close();
        }
        if ui.button(remove).clicked() {
            *act = Some(AccountAct::Remove(id.0, id.1.to_string()));
            ui.close();
        }
    });
}

/// Provider `p`'s accounts, under its box. Each says how many conversations
/// are on it now (`crate::rotation`); under a Claude account, the
/// usage-limit resets it is offered (`reset`: the one clicked).
fn account_cards(
    ui: &mut Ui,
    t: &Theme,
    p: Provider,
    w: f32,
    busy: bool,
    act: &mut Option<AccountAct>,
    reset: &mut Option<(u64, String)>,
) {
    let active = crate::rotation::active(p, api::now_ms());
    let on = |id: &str| {
        active.get(id).map(|n| {
            if *n == 1 {
                "1 active".to_string()
            } else {
                format!("{n} active")
            }
        })
    };
    // How many conversations are on it, or that it is on this machine only.
    let status =
        |id: &str, movable: bool| on(id).or_else(|| movable.then(|| "this machine".to_string()));
    let paired = api::vault_on();
    match p {
        Provider::Claude => {
            let accounts = api::accounts();
            let (main, fallback): (Vec<_>, Vec<_>) = accounts.iter().partition(|a| !a.fallback);
            let remove = if paired {
                "Remove shared account (every machine)"
            } else {
                "Sign out of this account"
            };
            for a in &main {
                let id = a.id.to_string();
                let status = on(&id);
                account_card(ui, t, w, (p, &id), false, remove, busy, act, |ui, t, w| {
                    usage_panel(ui, t, Some(a), status.as_deref(), false, w)
                });
                if let Some(g) = crate::resets_view::rows(ui, t, a, busy) {
                    *reset = Some((a.id, g));
                }
            }
            if !fallback.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    caption(ui, "Local fallback accounts", t.ink3).on_hover_text(format!(
                        "Accounts on this machine, used when those of {} are unavailable.",
                        api::vault_name()
                    ));
                });
                for a in &fallback {
                    let id = a.id.to_string();
                    let status = status(&id, a.movable);
                    account_card(
                        ui,
                        t,
                        w,
                        (p, &id),
                        a.movable,
                        "Remove from this machine",
                        busy,
                        act,
                        |ui, t, w| usage_panel(ui, t, Some(a), status.as_deref(), false, w),
                    );
                    if let Some(g) = crate::resets_view::rows(ui, t, a, busy) {
                        *reset = Some((a.id, g));
                    }
                }
                let movable: Vec<String> = fallback
                    .iter()
                    .filter(|a| a.movable)
                    .map(|a| a.id.to_string())
                    .collect();
                if movable.len() > 1 && !busy {
                    let r = ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        ui.button(
                            RichText::new(format!(
                                "Move all {} to {}",
                                movable.len(),
                                api::vault_name()
                            ))
                            .small(),
                        )
                    });
                    if r.inner.on_hover_text(format!("Transfers logins and token renewal to {}; only access tokens remain locally.", api::vault_name())).clicked() {
                        *act = Some(AccountAct::Move(p, movable));
                    }
                }
            }
        }
        Provider::Codex => {
            let remove = if paired {
                "Sign out (every machine)"
            } else {
                "Sign out"
            };
            for (id, a) in codex::accounts() {
                let movable = codex::movable(&id);
                let status = status(&id, movable);
                account_card(
                    ui,
                    t,
                    w,
                    (p, &id),
                    movable,
                    remove,
                    busy,
                    act,
                    |ui, t, w| usage_panel(ui, t, Some(&a), status.as_deref(), false, w),
                );
            }
        }
        Provider::Antigravity => {
            let remove = if paired {
                "Sign out (every machine)"
            } else {
                "Sign out"
            };
            for v in antigravity::accounts_detailed() {
                let movable = antigravity::movable(&v.id);
                let status = status(&v.id, movable);
                account_card(
                    ui,
                    t,
                    w,
                    (p, &v.id),
                    movable,
                    remove,
                    busy,
                    act,
                    |ui, t, w| crate::composer::antigravity_panel(ui, t, &v, status.as_deref(), w),
                );
            }
        }
        Provider::OpenRouter => {
            for a in openrouter::accounts() {
                let movable = openrouter::KEYS.movable(&a.id);
                let status = status(&a.id, movable);
                let remove = format!(
                    "Remove OpenRouter key {}{}",
                    a.label,
                    if a.remote { " (all clients)" } else { "" }
                );
                account_card(
                    ui,
                    t,
                    w,
                    (p, &a.id),
                    movable,
                    &remove,
                    busy,
                    act,
                    |ui, t, w| {
                        openrouter_panel(ui, t, Some(&a), ("Spent", a.spent), status.as_deref(), w)
                    },
                );
            }
        }
        Provider::NodeClub => {
            for a in crate::nodeclub::accounts() {
                let movable = crate::nodeclub::KEYS.movable(&a.id);
                let status = status(&a.id, movable);
                let remove = format!(
                    "Remove NodeClub key {}{}",
                    a.label,
                    if a.remote { " (all clients)" } else { "" }
                );
                account_card(
                    ui,
                    t,
                    w,
                    (p, &a.id),
                    movable,
                    &remove,
                    busy,
                    act,
                    |ui, t, w| nodeclub_panel(ui, t, Some(&a), status.as_deref(), w),
                );
            }
        }
        Provider::Refuseless => {
            for a in crate::refuseless::accounts() {
                let movable = crate::refuseless::KEYS.movable(&a.id);
                let status = status(&a.id, movable);
                let remove = format!(
                    "Remove Refuseless key {}{}",
                    a.label,
                    if a.remote { " (all clients)" } else { "" }
                );
                account_card(
                    ui,
                    t,
                    w,
                    (p, &a.id),
                    movable,
                    &remove,
                    busy,
                    act,
                    |ui, t, w| {
                        refuseless_panel(ui, t, Some(&a), ("Spent", a.spent), status.as_deref(), w)
                    },
                );
            }
        }
        Provider::AiStudio => {
            for a in crate::aistudio::accounts() {
                let movable = crate::aistudio::KEYS.movable(&a.id);
                let status = status(&a.id, movable);
                let remove = format!("Remove AI Studio key {}{}", a.label, if a.remote { " (all clients)" } else { "" });
                account_card(ui, t, w, (p, &a.id), movable, &remove, busy, act, |ui, t, w| aistudio_panel(ui, t, Some(&a), status.as_deref(), w));
            }
        }
        Provider::MuseCode => {
            for a in crate::musecode::accounts() {
                let movable = crate::musecode::KEYS.movable(&a.id);
                let status = status(&a.id, movable);
                let remove = format!(
                    "Remove Muse Code key {}{}",
                    a.label,
                    if a.remote { " (all clients)" } else { "" }
                );
                account_card(
                    ui,
                    t,
                    w,
                    (p, &a.id),
                    movable,
                    &remove,
                    busy,
                    act,
                    |ui, t, w| {
                        musecode_panel(ui, t, Some(&a), ("Spent", a.spent), status.as_deref(), w)
                    },
                );
            }
        }
        Provider::Freebuff => {
            for a in freebuff::accounts() {
                let movable = freebuff::movable(&a.id);
                let status = status(&a.id, movable);
                let remove = if a.remote {
                    "Sign out (all clients)"
                } else {
                    "Sign out"
                };
                account_card(
                    ui,
                    t,
                    w,
                    (p, &a.id),
                    movable,
                    remove,
                    busy,
                    act,
                    |ui, t, w| {
                        crate::composer::freebuff_panel(ui, t, Some(&a), status.as_deref(), w)
                    },
                );
            }
        }
        Provider::Local => {
            account_card(
                ui,
                t,
                w,
                (p, "local"),
                false,
                "Remove server",
                busy,
                act,
                crate::composer::local_panel,
            );
        }
        Provider::Quick => {
            let remove = if paired {
                "Sign out (every machine)"
            } else {
                "Sign out of Quick"
            };
            for a in crate::quick::accounts() {
                let movable = crate::quick::login::movable(&a.id);
                let status = status(&a.id, movable);
                account_card(
                    ui,
                    t,
                    w,
                    (p, &a.id),
                    movable,
                    remove,
                    busy,
                    act,
                    |ui, t, w| crate::composer::quick_panel(ui, t, Some(&a), status.as_deref(), w),
                );
            }
            if let Some(crate::quick::login::State::Waiting { .. }) =
                crate::quick::login::state()
            {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    caption(ui, "Waiting for the browser to approve Oak…", t.ink3);
                });
            } else if let Some(crate::quick::login::State::Failed(e)) = crate::quick::login::state()
            {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    caption(ui, &format!("Quick sign-in failed: {e}"), t.error);
                });
            }
        }
        // (No accounts to list: `account_count` is 0.)
        Provider::Plugin => {}
    }
}

/// Another account being signed in from Home.
pub(crate) struct AddAccount {
    pub(crate) login: api::Login,
    pub(crate) code: String,
    pub(crate) error: Option<String>,
}
/// A picture built into OAK, as a texture (pixel art: no smoothing).
/// The forests are placeholders, made by assets/placeholder-forest.py.
pub(crate) fn picture(
    ctx: &egui::Context,
    cache: &mut HashMap<&'static str, egui::TextureHandle>,
    name: &'static str,
) -> egui::TextureHandle {
    cache
        .entry(name)
        .or_insert_with(|| {
            let bytes: &[u8] = match name {
                "forest-header" => include_bytes!("../assets/forest-header.png"),
                _ => include_bytes!("../assets/forest-home.png"),
            };
            let img = image::load_from_memory(bytes)
                .expect("built-in picture decodes")
                .to_rgba8();
            let size = [img.width() as usize, img.height() as usize];
            ctx.load_texture(
                name,
                egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()),
                egui::TextureOptions::NEAREST,
            )
        })
        .clone()
}

/// Paints `tex` over `rect` like CSS `background-size: cover`: filling it,
/// centred, cropping whichever side is too long.
pub(crate) fn paint_cover(p: &egui::Painter, rect: Rect, tex: &egui::TextureHandle, tint: Color32) -> egui::layers::ShapeIdx {
    let [w, h] = tex.size().map(|v| v as f32);
    let (ra, ia) = (rect.width() / rect.height(), w / h);
    let uv = if ra > ia {
        let v = ia / ra;
        Rect::from_min_max(
            egui::pos2(0.0, (1.0 - v) / 2.0),
            egui::pos2(1.0, (1.0 + v) / 2.0),
        )
    } else {
        let u = ra / ia;
        Rect::from_min_max(
            egui::pos2((1.0 - u) / 2.0, 0.0),
            egui::pos2((1.0 + u) / 2.0, 1.0),
        )
    };
    p.image(tex.id(), rect, uv, tint)
}

/// What draws a row's right-click menu, given its conversation.
pub(crate) type RowMenu<'a> = &'a mut dyn FnMut(&mut Ui, &str);

/// A conversation in Home's list.
#[derive(Default)]
pub(crate) struct ChatRow {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) folder: String,
    /// The working folder's full path ("Chat" for a chat), for sorting by folder.
    pub(crate) folder_path: String,
    /// The model's display name, and its id.
    pub(crate) model: String,
    pub(crate) model_id: String,
    pub(crate) at: i64,
    pub(crate) busy: bool,
    pub(crate) paused: bool,
    /// How many of its background tasks run.
    pub(crate) tasks: usize,
    /// Its checker found it non-compliant.
    pub(crate) flagged: bool,
    /// It can be renamed (not a subagent).
    pub(crate) renamable: bool,
    /// The chosen Workbench picture, if it overrides the title.
    pub(crate) icon: Option<String>,
    /// Its scratchpad's size, when the list is sorted by it (shown in
    /// place of the date).
    pub(crate) scratch: Option<u64>,
    /// Started on a phone (`crate::remote`).
    pub(crate) phone: bool,
}

impl ChatRow {
    /// The sign it has in a list.
    pub(crate) fn mark(&self) -> Mark {
        if self.flagged { Mark::Flagged } else { Mark::of(self.busy, self.paused, self.tasks) }
    }
}

/// How Home lists this machine's conversations (`Settings::chat_sort`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChatSort {
    /// The latest message first.
    Recent,
    /// By working folder path (case-insensitive), latest first within one.
    Folder,
    /// The biggest scratchpad first (then the latest).
    Scratchpad,
}

impl ChatSort {
    const ALL: [ChatSort; 3] = [ChatSort::Recent, ChatSort::Folder, ChatSort::Scratchpad];

    pub(crate) fn from_setting(s: &str) -> Self {
        match s {
            "folder" => ChatSort::Folder,
            "scratchpad" => ChatSort::Scratchpad,
            _ => ChatSort::Recent,
        }
    }

    fn setting(self) -> &'static str {
        match self {
            ChatSort::Recent => "",
            ChatSort::Folder => "folder",
            ChatSort::Scratchpad => "scratchpad",
        }
    }

    fn label(self) -> &'static str {
        match self {
            ChatSort::Recent => "Most recent",
            ChatSort::Folder => "Working folder",
            ChatSort::Scratchpad => "Scratchpad size",
        }
    }
}

/// Puts the rows in working-folder order, case-insensitive, the latest
/// first within a folder.
pub(crate) fn sort_by_folder(rows: &mut [ChatRow]) {
    rows.sort_by_cached_key(|r| (r.folder_path.to_lowercase(), std::cmp::Reverse(r.at)));
}

/// How far a scratchpad clear (`crate::scratch::clearing`) has got, as a
/// percentage.
fn clear_percent(st: &crate::scratch::ClearStatus) -> Option<u64> {
    st.percent()
}

/// One line of progress for the scratchpad clear running now.
fn clear_caption(st: &crate::scratch::ClearStatus) -> String {
    let single = st.conversation.is_some();
    let mut s = if single {
        "Clearing scratchpad…".to_string()
    } else {
        "Clearing scratchpads…".to_string()
    };
    if let Some(pct) = clear_percent(st) {
        s.push_str(&format!(" {pct}%"));
    }
    if st.total_bytes > 0 {
        let done = if st.done_bytes == 0 {
            "0 B".to_string()
        } else {
            crate::scratch::fmt_bytes(st.done_bytes)
        };
        s.push_str(&format!(" ({done} of {}", crate::scratch::fmt_bytes(st.total_bytes)));
        if !single && st.total_pads > 1 {
            s.push_str(&format!(
                ", {} of {} pads",
                st.done_pads.min(st.total_pads),
                st.total_pads
            ));
        }
        s.push(')');
    } else if st.total_pads > 1 {
        s.push_str(&format!(
            " ({} of {} pads)",
            st.done_pads.min(st.total_pads),
            st.total_pads
        ));
    } else if st.total_files > 1 {
        s.push_str(&format!(
            " ({} of {} files)",
            st.done_files.min(st.total_files),
            st.total_files
        ));
    }
    s
}

/// Puts the rows (the latest first) in the order of the biggest
/// scratchpad, `size` giving each one's (none counts as empty); equal ones
/// keep their order. Each row shows its size.
pub(crate) fn sort_by_scratch(rows: &mut [ChatRow], size: impl Fn(&str) -> Option<u64>) {
    for r in rows.iter_mut() {
        r.scratch = Some(size(&r.id).unwrap_or(0));
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r.scratch));
}

/// The sort picker right of the search field, in `rect`: the current
/// order, and a menu of the orders. Gives the one picked.
fn sort_button(ui: &mut Ui, t: &Theme, rect: Rect, now: ChatSort) -> Option<ChatSort> {
    let resp = drop_button(ui, t, rect, "home-chat-sort", now.label(), "Sort conversations");
    egui::Popup::menu(&resp)
        .width(rect.width())
        .show(|ui| {
            caption(ui, "Sort by", t.ink3);
            let mut pick = None;
            for s in ChatSort::ALL {
                if ui
                    .selectable_label(
                        s == now,
                        RichText::new(s.label()).color(if s == now { t.accent } else { t.ink }),
                    )
                    .clicked()
                {
                    pick = Some(s);
                }
            }
            pick
        })
        .and_then(|r| r.inner)
}

/// The model picker left of the order : the models of
/// the conversations listed, each with how many it has. Gives the one
/// picked ("" for every model).
fn model_button(ui: &mut Ui, t: &Theme, rect: Rect, models: &[(String, usize)], now: &str) -> Option<String> {
    let resp = drop_button(ui, t, rect, "home-chat-model", if now.is_empty() { "All models" } else { now }, "Only the conversations on one model");
    egui::Popup::menu(&resp)
        .width(rect.width())
        .show(|ui| {
            let mut pick = None;
            if ui.selectable_label(now.is_empty(), "All models").clicked() {
                pick = Some(String::new());
            }
            for (m, n) in models {
                if ui.selectable_label(m == now, format!("{m}  {n}")).clicked() {
                    pick = Some(m.clone());
                }
            }
            pick
        })
        .and_then(|r| r.inner)
}

/// A button in `rect` whose menu picks what it says.
fn drop_button(ui: &mut Ui, t: &Theme, rect: Rect, id: &str, label: &str, tip: &str) -> egui::Response {
    let resp = ui.interact(rect, Id::unique(id), Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let lit = resp.hovered() || open;
    let p = ui.painter();
    p.rect_filled(
        rect,
        3.0,
        if lit {
            t.tool_hover
        } else {
            Color32::TRANSPARENT
        },
    );
    p.rect_stroke(
        rect,
        3.0,
        Stroke::new(1.0, if lit { t.ink3 } else { t.line }),
        egui::StrokeKind::Inside,
    );
    let color = if lit { t.ink } else { t.ink2 };
    let font = FontId::proportional(12.5);
    let text = clip_width(ui, label, &font, rect.width() - 30.0);
    p.text(
        egui::pos2(rect.left() + 9.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        font,
        color,
    );
    crate::widgets::chevron_v(
        p,
        egui::pos2(rect.right() - 11.0, rect.center().y),
        open,
        color,
    );
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if open { resp } else { resp.on_hover_text(tip) }
}

/// The Chats list, after claude.dev's post list: the title with the folder
/// under it, and on the right when it last changed with the date
/// (mm/dd/yy) under that; a faint line between rows, and a soft highlight
/// under the pointer. A dot before the title shows OAK working (hollow:
/// paused), a prompt its tasks running. The rows stop short of the scroll bar. Gives the conversation
/// clicked, to open; a right-click opens `menu`, if any.
pub(crate) fn chat_list(ui: &mut Ui, t: &Theme, rows: &[ChatRow], mut menu: Option<RowMenu>) -> Option<String> {
    let mut open = None;
    list_rows(
        ui,
        t,
        "home-chats",
        rows.len(),
        "No conversations",
        |ui, i, rect, resp| {
            let row = &rows[i];
            let p = ui.painter();
            let y = rect.center().y;
            let (mut x, right) = (rect.left() + 12.0, rect.right() - 12.0);
            let pic = Rect::from_center_size(egui::pos2(x + 10.0, y), vec2(18.0, 18.0));
            crate::workbench::paint_sprite(p, pic, row);
            x = pic.right() + 12.0;
            state_mark(p, t, egui::pos2(pic.right() + 1.0, pic.top()), row.mark());
            let big = FontId::proportional(14.5);
            let title = clip_width(ui, &row.title, &big, right - 90.0 - x);
            p.text(
                egui::pos2(x, y - 9.0),
                Align2::LEFT_CENTER,
                title,
                big,
                row_title_color(t, resp.hovered()),
            );
            let small = FontId::proportional(11.5);
            let sub = if row.model.is_empty() {
                row.folder.clone()
            } else {
                format!("{}, {}", row.folder, row.model)
            };
            p.text(
                egui::pos2(x, y + 11.0),
                Align2::LEFT_CENTER,
                clip_width(ui, &sub, &small, right - 74.0 - x),
                small,
                t.ink3,
            );
            p.text(
                egui::pos2(right, y - 9.0),
                Align2::RIGHT_CENTER,
                ago(row.at),
                FontId::proportional(12.5),
                t.ink3,
            );
            match row.scratch {
                Some(n) => p.text(
                    egui::pos2(right, y + 11.0),
                    Align2::RIGHT_CENTER,
                    crate::scratch::fmt_bytes(n),
                    FontId::proportional(11.5),
                    if n > 0 { t.ink2 } else { t.ink4 },
                ),
                None => p.text(
                    egui::pos2(right, y + 11.0),
                    Align2::RIGHT_CENTER,
                    mdy(row.at),
                    FontId::proportional(11.5),
                    t.ink4,
                ),
            };
            if let Some(menu) = &mut menu {
                resp.context_menu(|ui| menu(ui, &row.id));
            }
            if resp.clicked() {
                open = Some(row.id.clone());
            }
        },
    );
    open
}

/// "Clear scratchpad" in conversation `id`'s right-click menu, with its size,
/// or how far the clearing running now has got. Whether it was clicked.
pub(crate) fn scratch_button(ui: &mut Ui, id: &str) -> bool {
    let clearing = crate::scratch::clearing();
    let size = crate::scratch::scan(Duration::from_secs(15), ui.ctx()).of(id);
    let progress = |what: &str, s: &crate::scratch::ClearStatus| match clear_percent(s) {
        Some(p) => format!("{what} {p}%"),
        None => what.to_string(),
    };
    let label = match &clearing {
        Some(s) if s.conversation.as_deref() == Some(id) => progress("Clearing scratchpad…", s),
        Some(s) if s.conversation.is_none() => progress("Clearing scratchpads…", s),
        _ => match size {
            Some(n) if n > 0 => format!("Clear scratchpad ({})", crate::scratch::fmt_bytes(n)),
            _ => "Clear scratchpad".to_string(),
        },
    };
    let mut clear = ui.add_enabled(clearing.is_none() && size.is_some_and(|n| n > 0), Button::new(label)).on_hover_text("Deletes the files in the session's .oak/tmp folder.");
    if clearing.is_none() {
        clear = clear.on_disabled_hover_text("Its scratchpad is empty.");
    }
    let clicked = clear.clicked();
    if clicked {
        let id = id.to_string();
        std::thread::spawn(move || crate::scratch::clear_conversation(&id));
        ui.ctx().request_repaint_after(Duration::from_millis(50));
    }
    clicked
}

/// The search field's height over Home's conversations.
const SEARCH_H: f32 = 28.0;
/// The sort picker's width, right of the search field.
const SORT_W: f32 = 140.0;
/// The model picker's, left of it.
const MODEL_W: f32 = 170.0;
/// Nerd Font: a magnifying glass.
const SEARCH_ICON: &str = "\u{f002}";

/// Home's conversation search in `rect`: a magnifying glass, the query,
/// and an X clearing it. Ctrl+F focuses it, Esc clears it. True when
/// Enter was pressed in it.
fn search_field(ui: &mut Ui, t: &Theme, rect: Rect, query: &mut String) -> bool {
    if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
        ui.memory_mut(|m| m.request_focus(Id::unique("home-chat-search")));
    }
    search_field_as(ui, t, rect, query, "home-chat-search", "Search conversations")
}

/// A search field of its own `id`, saying `hint` while it is empty.
pub(crate) fn search_field_as(ui: &mut Ui, t: &Theme, rect: Rect, query: &mut String, id: &str, hint: &str) -> bool {
    let id = Id::unique(id);
    let pad = ((rect.height() - 16.0) / 2.0).round() as i8;
    let clear = Rect::from_center_size(
        egui::pos2(rect.right() - 13.0, rect.center().y),
        vec2(18.0, 18.0),
    );
    let edit = TextEdit::singleline(query)
        .id(id)
        .font(FontId::proportional(12.5))
        .hint_text(hint)
        .margin(Margin {
            left: 26,
            right: 24,
            top: pad,
            bottom: pad,
        })
        .desired_width(rect.width());
    let resp = crate::text_menu::put(ui, rect, edit);
    ui.painter().text(
        egui::pos2(rect.left() + 14.0, rect.center().y),
        Align2::CENTER_CENTER,
        SEARCH_ICON,
        markdown::icon_font(11.0),
        t.ink3,
    );
    if crate::widgets::left_with(ui, &resp, Key::Escape) {
        query.clear();
    }
    if !query.is_empty() {
        let x = ui
            .interact(clear, id.with("clear"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Clear search");
        if x.hovered() {
            ui.painter().rect_filled(clear, 3.0, t.tool_hover);
        }
        crate::widgets::draw_x(
            ui.painter(),
            clear,
            if x.hovered() { t.ink } else { t.ink3 },
        );
        if x.clicked() {
            query.clear();
            ui.memory_mut(|m| m.request_focus(id));
        }
    }
    crate::widgets::left_with(ui, &resp, Key::Enter)
}

/// The rows whose title, folder, model name or model id has every word of
/// `query` in it, in any case; all of them for an empty query. The order
/// is kept.
pub(crate) fn filter_rows(rows: Vec<ChatRow>, query: &str) -> Vec<ChatRow> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return rows;
    }
    rows.into_iter().filter(|r| row_matches(r, &words)).collect()
}

/// Whether `r`'s title, folder, model name or model id has every one of
/// `words` (in lower case) in it.
pub(crate) fn row_matches(r: &ChatRow, words: &[String]) -> bool {
    if words.is_empty() {
        return true;
    }
    let hay = [
        r.title.to_lowercase(),
        r.folder.to_lowercase(),
        r.model.to_lowercase(),
        r.model_id.to_lowercase(),
    ];
    words
        .iter()
        .all(|w| hay.iter().any(|h| h.contains(w.as_str())))
}

/// Home's tab of this machine's conversations (`App::home_list`; also
/// what an empty or unknown one shows).
pub(crate) const LOCAL_TAB: &str = "local";
/// The conversations started on a phone (opened from Settings).
pub(crate) const PHONE_TAB: &str = "phone";
pub(crate) const EXTERNAL_TAB: &str = "external";
/// Home's tab of Oak's own cloud sessions.
pub(crate) const CLOUD_TAB: &str = "cloud";

/// The plugin tab with this id, while it is there.
fn plugin_tab(id: &str) -> Option<&'static Arc<crate::plugins::HomeTab>> {
    crate::plugins::parts()
        .home_tabs
        .iter()
        .find(|tab| tab.id() == id && !tab.link() && tab.shown())
}


/// A Home tab's face in `rect`: lit by the pointer (`hover`), its icon
/// (none when empty: its font and color) and its label.
fn tab_face(
    ui: &Ui,
    t: &Theme,
    rect: Rect,
    hover: bool,
    (icon, icon_font, icon_color): (&str, FontId, Color32),
    label: &str,
    color: Color32,
) {
    let p = ui.painter();
    if hover {
        // Under the box's top border, which the tab's top edge sits on.
        let face = Rect::from_min_max(egui::pos2(rect.left(), rect.top() + 1.0), rect.max);
        p.rect_filled(face, crate::workbench::round(8.0), t.tool_hover);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let mut tx = rect.left() + 12.0;
    if !icon.is_empty() {
        p.text(
            egui::pos2(tx + 6.0, rect.center().y),
            Align2::CENTER_CENTER,
            icon,
            icon_font,
            icon_color,
        );
        tx += 18.0;
    }
    p.text(
        egui::pos2(tx, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.5),
        color,
    );
}

/// Nerd Font: an arrow up in a circle, and a turning arrow.
const UPDATE_ICON: &str = "\u{f0aa}";
const RESTART_ICON: &str = "\u{f01e}";

/// The primary update action, with a smaller upstream option when it is
/// strictly newer. Reserve space for Home tabs, but not in dedicated slots.
pub(crate) fn update_tab(ui: &mut Ui, t: &Theme, head: Rect, reserve: f32) -> f32 {
    use crate::update::{self, Phase};
    let s = update::status();
    let current = update::version();
    #[cfg(windows)]
    let checkout = s.checkout_offer();
    #[cfg(windows)]
    let building = s.checkout.building.as_deref();
    #[cfg(not(windows))]
    let building: Option<&str> = None;
    let (icon, label, short, tip, lit, clickable, failed) = if let Some(version) = building {
        (
            UPDATE_ICON,
            format!("Rebuilding v{version}…"),
            "Rebuilding…",
            format!("Fast-forwarding and building Oak v{version}."),
            false,
            false,
            false,
        )
    } else {
        match &s.phase {
            Phase::None => {
                #[cfg(not(windows))]
                return 0.0;
                #[cfg(windows)]
                {
                    let Some(offer) = checkout else { return 0.0 };
                    let failed = s.checkout.error.is_some();
                    let action = if failed {
                        "Retry rebuild"
                    } else {
                        "Pull and rebuild"
                    };
                    (
                        UPDATE_ICON,
                        format!("{action} v{}", offer.version),
                        action,
                        checkout_tip(&offer.version, s.checkout.error.as_deref()),
                        !failed,
                        true,
                        failed,
                    )
                }
            }
            Phase::Available(r) => (
                UPDATE_ICON,
                format!("Update available  {current} → {}", r.version),
                "Update available",
                format!(
                    "Downloads and installs Oak {}. {}{}",
                    r.version,
                    if cfg!(target_os = "android") { "Android asks first." } else { "Restart is manual." },
                    notes_tip(&r.notes)
                ),
                true,
                true,
                false,
            ),
            Phase::Downloading(r, f) => (
                UPDATE_ICON,
                if *f >= 0.0 {
                    format!("Downloading {}…  {:.0}%", r.version, f * 100.0)
                } else {
                    format!("Downloading {}…", r.version)
                },
                "Downloading…",
                format!("Downloading Oak {}.", r.version),
                false,
                false,
                false,
            ),
            // (There its installer asks, and ends Oak.)
            Phase::Ready(new) if cfg!(target_os = "android") => (
                UPDATE_ICON,
                format!("Install update  {current} → {}", new.version),
                "Install update",
                format!(
                    "Oak {} is downloaded. Android asks before installing it and closes Oak.{}",
                    new.version,
                    notes_tip(&new.notes)
                ),
                true,
                true,
                false,
            ),
            Phase::Ready(new) => (
                RESTART_ICON,
                format!("Restart to update  {current} → {}", new.version),
                "Restart to update",
                format!(
                    "Oak {} installed. Active conversations pause for restart, then resume.{}",
                    new.version,
                    notes_tip(&new.notes)
                ),
                true,
                true,
                false,
            ),
            Phase::Failed(r, e) => (
                UPDATE_ICON,
                format!("Update to {} failed", r.version),
                "Retry update",
                format!("{e}\n\nRetry update"),
                false,
                true,
                true,
            ),
        }
    };
    let font = FontId::proportional(12.5);
    let width = |text: &str| 42.0 + crate::widgets::text_width(ui, text, &font);
    let room = head.width() - reserve;
    #[cfg(windows)]
    let alternative =
        checkout.filter(|_| building.is_none() && !matches!(s.phase, Phase::None) && room >= 44.0);
    #[cfg(windows)]
    let alt_font = FontId::proportional(11.0);
    #[cfg(windows)]
    let (alt, alt_w) = if let Some(offer) = alternative {
        let arrow = if s.checkout.error.is_some() {
            "!"
        } else {
            "›"
        };
        let label = format!("Upstream v{} {arrow}", offer.version);
        let compact = format!("v{} {arrow}", offer.version);
        let alt_width = |text: &str| 12.0 + crate::widgets::text_width(ui, text, &alt_font);
        let w = alt_width(&label);
        let narrow = alt_width(&compact);
        if w + width(short) <= room {
            (label, w)
        } else if narrow + 24.0 <= room {
            (compact, narrow)
        } else {
            (arrow.into(), 20.0)
        }
    } else {
        (String::new(), 0.0)
    };
    #[cfg(not(windows))]
    let alt_w = 0.0;
    let room = room - alt_w;
    let (label, w) = if width(&label) <= room {
        (label.as_str(), width(&label))
    } else if !cfg!(windows) && reserve > 0.0 {
        return 0.0;
    } else if width(short) <= room {
        (short, width(short))
    } else if room >= 24.0 {
        ("", 24.0)
    } else {
        return 0.0;
    };
    let right = head.right() - alt_w;
    let rect = Rect::from_min_max(
        egui::pos2(right - w, head.top()),
        egui::pos2(right, head.bottom() - 1.0),
    );
    let sense = if clickable {
        Sense::click()
    } else {
        Sense::hover()
    };
    let resp = ui
        .interact(rect, Id::unique("home-tab-update"), sense)
        .on_hover_text(tip);
    let color = if failed {
        t.error
    } else if lit {
        t.accent
    } else {
        t.ink3
    };
    let hover = resp.hovered() && clickable;
    if label.is_empty() {
        if hover {
            ui.painter().rect_filled(rect, 4.0, t.tool_hover);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            icon,
            markdown::icon_font(12.0),
            color,
        );
    } else {
        tab_face(
            ui,
            t,
            rect,
            hover,
            (icon, markdown::icon_font(12.0), color),
            label,
            if failed || lit { color } else { t.ink2 },
        );
    }
    if resp.clicked() {
        match s.phase {
            Phase::Ready(_) => update::restart(ui.ctx()),
            #[cfg(windows)]
            Phase::None => {
                if let Some(offer) = checkout {
                    update::rebuild(ui.ctx(), offer);
                }
            }
            _ => update::install(ui.ctx()),
        }
    }
    #[cfg(windows)]
    if let Some(offer) = alternative {
        let rect = Rect::from_min_max(
            egui::pos2(right, rect.top()),
            egui::pos2(head.right(), rect.bottom()),
        );
        let resp = ui
            .interact(rect, Id::unique("home-tab-update-upstream"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(checkout_tip(&offer.version, s.checkout.error.as_deref()));
        if resp.hovered() {
            ui.painter().rect_filled(rect, 4.0, t.tool_hover);
        }
        let color = if s.checkout.error.is_some() {
            t.error
        } else if resp.hovered() {
            t.ink
        } else {
            t.ink2
        };
        ui.painter()
            .text(rect.center(), Align2::CENTER_CENTER, alt, alt_font, color);
        if resp.clicked() {
            update::rebuild(ui.ctx(), offer);
        }
    }
    w + alt_w + 4.0
}

#[cfg(windows)]
fn checkout_tip(version: &str, error: Option<&str>) -> String {
    let action = format!(
        "Pull and rebuild Oak v{version} from this checkout’s upstream. Restart is manual."
    );
    if let Some(e) = error {
        format!("{e}\n\nRetry: {action}")
    } else {
        action
    }
}
/// The start of a release's notes, for a tooltip.
fn notes_tip(notes: &str) -> String {
    let lines: Vec<&str> = notes
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .take(8)
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    let more = if notes.lines().filter(|l| !l.trim().is_empty()).count() > lines.len() {
        "\n…"
    } else {
        ""
    };
    format!("\n\n{}{more}", lines.join("\n"))
}


