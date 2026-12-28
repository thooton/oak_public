//! Home, the first tab: the wallpaper (`wallpaper.rs`), what plugins draw
//! on it, and the menu, opened from the bottom right corner: the box with
//! the conversations (or another of its tabs: Cloud, those plugins add,
//! Plugins; plugins' links at the row's end) on the left and the accounts on the right.
//! Antigravity replaces the bare wallpaper and corner buttons with
//! desktop tiles and a dock (`gravity_home.rs`).

use super::*;
use crate::api::Provider;
pub(crate) use crate::look::{BAR_ROOM, HOME_HEAD, list_rows, row_title_color};
use crate::widgets::{LINK_COPIED, add_field, clip_width, sign_in_heading, state_dot};

use crate::composer::{
    BOX_W, musecode_panel, nodeclub_panel, openrouter_panel, refuseless_panel, side_box,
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

impl App {
    /// Home: the wallpaper (Settings picks it), what plugins draw on it,
    /// and in the bottom right corner the buttons for Settings and the
    /// menu. The menu is one solid box: the chats on the left and the
    /// signed-in accounts on the right, each under a small heading; it is
    /// shut at start, and a click on the wallpaper or Esc shuts it again.
    pub(crate) fn home(&mut self, ui: &mut Ui, t: &Theme) {
        // A Home plugin tab opened full screen takes the window below the
        // title bar instead of the menu's card.
        if self.home_max {
            if self.home_menu && plugin_tab(&self.home_list).is_some() {
                self.plugin_maximized(ui.ctx(), t);
                return;
            }
            self.home_max = false;
        }
        let rect = ui.max_rect();
        let round = crate::gravity::is(t);
        self.paint_wallpaper(ui, rect);
        // Antigravity: the wallpaper dimmed under the desktop's tiles.
        if round {
            ui.painter().rect_filled(rect, 0.0, Color32::from_black_alpha(if self.home_menu { 150 } else { 105 }));
        }
        // First, so what is drawn over it (a plugin's, the menu) takes the
        // clicks meant for it.
        let backdrop = ui.interact(rect, Id::unique("home-wallpaper"), Sense::click());
        for h in &crate::plugins::parts().hooks {
            h.home_scene(ui, self);
        }
        if round && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            self.home_menu = true;
            self.home_list = LOCAL_TAB.into();
            ui.memory_mut(|m| m.request_focus(Id::unique("home-chat-search")));
        }
        if round && !self.home_menu {
            self.desktop(ui, t, rect);
        }
        if self.home_menu {
            let opacity = ui
                .ctx()
                .animate_bool_with_time(Id::unique("home-menu"), true, 0.12);
            // (Antigravity's menu keeps clear of the dock.)
            let g = home_grid(if round { crate::gravity_home::above_dock(rect) } else { rect });
            self.home_menu_rect = Some(g.card);
            ui.scope(|ui| {
                ui.set_opacity(opacity);
                self.home_menu(ui, t, &g);
            });
        } else {
            ui.ctx()
                .animate_bool_with_time(Id::unique("home-menu"), false, 0.0);
            self.home_menu_rect = None;
            // Ctrl+F searches the conversations: the menu opens for it.
            if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
                self.home_menu = true;
                self.home_list = LOCAL_TAB.into();
                ui.memory_mut(|m| m.request_focus(Id::unique("home-chat-search")));
            }
        }
        if round {
            self.home_buttons_rect = Some(self.dock(ui, t, rect));
        } else {
            self.home_corner(ui, t, rect);
        }
        self.reset_dialog(ui.ctx(), t);
        let calm =
            self.deleting_chat.is_none() && self.reset_dialog.is_none() && self.renaming.is_none() && self.moving.is_none();
        if self.home_menu && calm {
            let free = ui.memory(|m| m.focused().is_none());
            if backdrop.clicked()
                || (free && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)))
            {
                self.home_menu = false;
            }
        }
    }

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
        let idx = paint_cover(ui.painter(), rect, &tex, Color32::WHITE);
        // Liquid Glass: the panels over it are glass.
        crate::glass::wallpaper(ui.painter(), idx, rect);
    }

    /// The menu's box, laid out by `g`.
    fn home_menu(&mut self, ui: &mut Ui, t: &Theme, g: &HomeGrid) {
        // The box takes the clicks on it, so they don't reach the wallpaper.
        let _ = ui.interact(g.card, Id::unique("home-menu-box"), Sense::click());
        paint_grid(ui.painter(), t, g, true);
        self.chats_head(ui, t, g.chats_head);
        cell_heading(ui.painter(), t, g.accounts_head, "Providers");
        version_label(ui, t, g.accounts_head);
        self.chats_cell(ui, t, g.chats);
        ui.scope_builder(UiBuilder::new().max_rect(g.accounts), |ui| {
            self.account_column(ui, t)
        });
        // Under the accounts: what 1% of the 5-hour limit buys; a click
        // opens the Usage page.
        if let Some(r) = g.preview
            && usage_view::preview(ui, t, r, &mut self.usage)
        {
            self.page = Page::Usage;
        }
    }

    /// The buttons in the bottom right corner of `rect`: Settings, and the
    /// menu's (an X while it is open).
    fn home_corner(&mut self, ui: &mut Ui, t: &Theme, rect: Rect) {
        let size = vec2(CORNER_BTN, CORNER_BTN);
        let menu = Rect::from_min_size(rect.max - size - vec2(CORNER_MARGIN, CORNER_MARGIN), size);
        let gear = menu.translate(vec2(-(CORNER_BTN + 6.0), 0.0));
        self.home_buttons_rect = Some(gear.union(menu));
        let open = self.home_menu;
        let tip = if open {
            "Close the menu (Esc)"
        } else {
            "Menu: conversations and accounts (Alt+H)"
        };
        if corner_button(ui, t, menu, "home-menu-button", tip, |p, r, c| {
            if open {
                crate::widgets::draw_x(p, r.shrink(4.0), c);
            } else {
                p.text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    MENU_ICON,
                    markdown::icon_font(15.0),
                    c,
                );
            }
        }) {
            self.home_menu = !open;
        }
        if corner_button(
            ui,
            t,
            gear,
            "home-settings-button",
            "Settings",
            |p, r, c| {
                p.text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    crate::composer::GEAR_ICON,
                    markdown::icon_font(15.0),
                    c,
                );
            },
        ) {
            self.settings_from = Some(Page::Home);
            self.page = Page::Settings;
        }
    }

    /// The left cell's tabs: this machine's conversations, the cloud
    /// sessions, and those plugins add (`oak_sdk::HomeTab`). The plugins'
    /// links on the tabs' row against its right end, and left of them an
    /// update when there is one (`update.rs`); the tabs scroll in what is
    /// left.
    fn chats_head(&mut self, ui: &mut Ui, t: &Theme, head: Rect) {
        let (links_w, link) = link_tabs(ui, t, head);
        match link {
            Some((id, true)) => self.plugin_go_page(&id),
            Some((key, false)) => self.open(key),
            None => {}
        }
        let right = (head.right() - links_w).max(head.left());
        let update_w = update_tab(
            ui,
            t,
            Rect::from_min_max(head.min, egui::pos2(right, head.bottom())),
            160.0,
        );
        // A plugin tab can be opened full screen: its button sits at the
        // tab row's right end, left of the update and the plugins' links.
        let plugin = plugin_tab(&self.home_list);
        let max_w = if plugin.is_some() && right - update_w - head.left() >= 220.0 {
            HOME_MAX_W
        } else {
            0.0
        };
        let tabs_head = Rect::from_min_max(
            head.min,
            egui::pos2((right - update_w - max_w).max(head.left()), head.bottom()),
        );
        if let Some(pick) = home_tabs(ui, t, tabs_head, &self.home_list) {
            self.home_list = pick;
        }
        if let Some(tab) = plugin
            && max_w > 0.0
        {
            let r = Rect::from_min_max(
                egui::pos2(tabs_head.right(), head.top()),
                egui::pos2(tabs_head.right() + max_w, head.bottom()),
            );
            if maximize_button(ui, t, r, &tab.label()) {
                self.home_max = true;
            }
        }
    }

    /// The Home plugin tab `home_list` names, full screen: a slim bar with
    /// its icon, name and Restore, and under that the tab as `show` draws
    /// it, edge to edge below the title bar. Esc or Restore goes back to
    /// Home's menu.
    fn plugin_maximized(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(tab) = plugin_tab(&self.home_list) else {
            self.home_max = false;
            return;
        };
        let area = Rect::from_min_max(
            egui::pos2(ctx.content_rect().left(), ctx.content_rect().top() + crate::window::title_h()),
            ctx.content_rect().max,
        );
        let (label, icon, icon_is_text) = (tab.label(), tab.icon(), tab.icon_is_text());
        let mut restore = false;
        egui::Area::new(Id::unique("home-plugin-max"))
            .order(egui::Order::Foreground)
            .fixed_pos(area.min)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(area.size(), Sense::click());
                let p = ui.painter().clone();
                p.rect_filled(rect, 0.0, t.bg);
                let bar = Rect::from_min_size(rect.min, vec2(rect.width(), HOME_MAX_BAR));
                p.rect_filled(bar, 0.0, t.panel);
                p.hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, t.line));
                let mut x = bar.left() + 14.0;
                if !icon.is_empty() {
                    let font = if icon_is_text { FontId::proportional(14.0) } else { markdown::icon_font(12.5) };
                    let g = p.layout_no_wrap(icon, font, t.accent);
                    let gw = g.size().x;
                    p.galley(egui::pos2(x, bar.center().y - g.size().y / 2.0), g, t.accent);
                    x += gw + 8.0;
                }
                p.text(egui::pos2(x, bar.center().y), Align2::LEFT_CENTER, label, FontId::proportional(13.0), t.ink2);
                let btn = Rect::from_min_size(egui::pos2(bar.right() - 94.0, bar.top() + 3.0), vec2(84.0, bar.height() - 6.0));
                let resp = ui.interact(btn, Id::unique("home-plugin-restore"), Sense::click());
                p.rect_filled(btn, 5.0, if resp.hovered() { t.panel2 } else { Color32::TRANSPARENT });
                p.rect_stroke(btn, 5.0, Stroke::new(1.0, t.line), egui::StrokeKind::Inside);
                p.text(btn.center(), Align2::CENTER_CENTER, "Restore", FontId::proportional(12.0), if resp.hovered() { t.ink } else { t.ink2 });
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Restore Home (Esc)").clicked() {
                    restore = true;
                }
                let body = Rect::from_min_max(egui::pos2(rect.left(), bar.bottom()), rect.max);
                ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
                    ui.shrink_clip_rect(body);
                    tab.show(ui, self);
                });
            });
        let esc = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if restore || esc {
            self.home_max = false;
        }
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
        let bench = crate::workbench::is(t);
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
        // The Workbench look narrows the list to a model too. (One whose
        // last conversation went is let go.)
        let mut models: Vec<(String, usize)> = vec![];
        if bench {
            for r in rows.iter().filter(|r| !r.model.is_empty()) {
                match models.iter_mut().find(|m| m.0 == r.model) {
                    Some(m) => m.1 += 1,
                    None => models.push((r.model.clone(), 1)),
                }
            }
            if !models.iter().any(|m| m.0 == self.bench.model) {
                self.bench.model.clear();
            }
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
        if bench && !self.bench.model.is_empty() {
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
        if crate::workbench::on() {
            self.go(crate::workbench::Place::Conversations);
        } else {
            self.home_menu = true;
        }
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
                    busy: s.live.lock().unwrap().busy,
                    paused: c.paused,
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
            if crate::workbench::is(t) { t.bg } else { t.panel },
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

/// Home's box, width over height (from the concept drawing).
pub(crate) const HOME_RATIO: f32 = 591.0 / 272.0;
/// Padding inside the box's cells, and between account boxes.
pub(crate) const HOME_GAP: f32 = 12.0;
/// The button under the box (Settings, or Home on Settings).
const FOOT_H: f32 = 28.0;
/// The usage preview under Home's accounts.
const PREVIEW_H: f32 = 124.0;
/// Home's corner buttons: their size, and their room from the window's edges.
const CORNER_BTN: f32 = 34.0;
const CORNER_MARGIN: f32 = 14.0;
/// The maximize button at the right end of Home's tab row, and the bar over
/// a plugin tab opened full screen.
const HOME_MAX_W: f32 = 30.0;
const HOME_MAX_BAR: f32 = 32.0;
/// The menu button's icon (three lines).
const MENU_ICON: &str = "\u{f0c9}";

/// The maximize button at the right end of Home's tab row (four corner
/// brackets, as a full screen icon); true when clicked.
fn maximize_button(ui: &mut Ui, t: &Theme, rect: Rect, label: &str) -> bool {
    let resp = ui.interact(rect, Id::unique("home-tab-maximize"), Sense::click());
    if resp.hovered() {
        let fill = if crate::gravity::is(t) { crate::gravity::selected() } else { t.panel2 };
        ui.painter().rect_filled(Rect::from_center_size(rect.center(), vec2(26.0, 26.0)), 5.0, fill);
    }
    let c = rect.center();
    let stroke = Stroke::new(1.4, if resp.hovered() { t.ink } else { t.ink3 });
    let (d, arm) = (4.8, 3.2);
    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let corner = c + vec2(sx * d, sy * d);
        ui.painter().line_segment([corner + vec2(-sx * arm, 0.0), corner], stroke);
        ui.painter().line_segment([corner, corner + vec2(0.0, -sy * arm)], stroke);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!("Maximize {label} to full screen"))
        .clicked()
}

/// A square button over the wallpaper: a solid tile, with `icon` drawn in
/// it; whether it was clicked.
fn corner_button(
    ui: &mut Ui,
    t: &Theme,
    rect: Rect,
    id: &str,
    tip: &str,
    icon: impl FnOnce(&egui::Painter, Rect, Color32),
) -> bool {
    let resp = ui.interact(rect, Id::unique(id), Sense::click());
    let p = ui.painter();
    p.rect_filled(
        rect,
        4.0,
        if resp.hovered() {
            t.tool_hover
        } else {
            t.panel
        },
    );
    p.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, t.line),
        egui::StrokeKind::Inside,
    );
    icon(
        p,
        rect.shrink(6.0),
        if resp.hovered() { t.ink } else { t.ink2 },
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked()
}

/// Home's box: the box, its two cells (chats left, accounts right, as wide
/// as an account box), their headings, the inner areas the lists go in, and
/// the button under the box.
pub(crate) struct HomeGrid {
    pub(crate) card: Rect,
    /// Where the line between the cells runs.
    pub(crate) split_x: f32,
    pub(crate) chats_head: Rect,
    pub(crate) accounts_head: Rect,
    pub(crate) chats: Rect,
    pub(crate) accounts: Rect,
    /// The usage preview under the accounts, when the box is tall enough.
    preview: Option<Rect>,
}

pub(crate) fn home_grid(area: Rect) -> HomeGrid {
    let room = area.height() - FOOT_H - 8.0;
    let w = (area.width() * 0.86)
        .min(room * 0.86 * HOME_RATIO)
        .max(460.0f32.min(area.width() - 16.0));
    let h = w / HOME_RATIO;
    // The box and the button under it are centred together.
    let top = area.center().y - (h + 8.0 + FOOT_H) / 2.0;
    let card = Rect::from_center_size(egui::pos2(area.center().x, top + h / 2.0), vec2(w, h));
    // An account box's width when there is room; in a small window the
    // chats keep the larger share.
    let acc_w = (w * 0.24)
        .max(BOX_W + 2.0 * HOME_GAP + BAR_ROOM)
        .min(w * 0.45);
    let split_x = card.right() - acc_w;
    let head = |l: f32, r: f32| {
        Rect::from_min_max(
            egui::pos2(l, card.top()),
            egui::pos2(r, card.top() + HOME_HEAD),
        )
    };
    let (chats_head, accounts_head) = (head(card.left(), split_x), head(split_x, card.right()));
    let body = |h: Rect| {
        Rect::from_min_max(
            egui::pos2(h.left() + HOME_GAP, h.bottom() + HOME_GAP),
            egui::pos2(h.right() - 4.0, card.bottom() - 4.0),
        )
    };
    let chats = Rect::from_min_max(
        egui::pos2(chats_head.left() + 4.0, chats_head.bottom() + 1.0),
        egui::pos2(split_x - 4.0, card.bottom() - 1.0),
    );
    let mut accounts = body(accounts_head);
    // The usage preview takes the bottom of the accounts' cell, as wide
    // as an account box, when that leaves room for a couple of accounts.
    let preview = (accounts.height() >= PREVIEW_H + HOME_GAP + 200.0).then(|| {
        let r = Rect::from_min_max(
            egui::pos2(accounts.left(), card.bottom() - HOME_GAP - PREVIEW_H),
            egui::pos2(accounts.right() - 8.0, card.bottom() - HOME_GAP),
        );
        accounts.max.y = r.top() - HOME_GAP;
        r
    });
    HomeGrid {
        card,
        split_x,
        chats_head,
        accounts_head,
        chats,
        accounts,
        preview,
    }
}

/// The solid box, its heading strip and, `split`, the line between the
/// chats and the accounts (Settings has one cell).
fn paint_grid(p: &egui::Painter, t: &Theme, g: &HomeGrid, split: bool) {
    let r = crate::gravity::round(t, 18.0);
    if r > 0.0 {
        p.add(egui::Shadow { offset: [0, 10], blur: 32, spread: 0, color: Color32::from_black_alpha(140) }.as_shape(g.card, r as u8));
    }
    p.rect_filled(g.card, r, t.panel);
    p.rect_stroke(
        g.card,
        r,
        Stroke::new(1.0, t.line),
        egui::StrokeKind::Inside,
    );
    p.hline(
        g.card.x_range(),
        g.chats_head.bottom() - 0.5,
        Stroke::new(1.0, t.line),
    );
    if split {
        p.vline(g.split_x + 0.5, g.card.y_range(), Stroke::new(1.0, t.line));
    }
}

/// A cell's heading, small and quiet.
fn cell_heading(p: &egui::Painter, t: &Theme, rect: Rect, text: &str) {
    p.text(
        egui::pos2(rect.left() + 16.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(12.5),
        t.ink2,
    );
}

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

/// The model picker left of the order (the Workbench look): the models of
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
/// paused). The rows stop short of the scroll bar. Gives the conversation
/// clicked, to open; a right-click opens `menu`, if any.
pub(crate) fn chat_list(ui: &mut Ui, t: &Theme, rows: &[ChatRow], mut menu: Option<RowMenu>) -> Option<String> {
    let mut open = None;
    let bench = crate::workbench::is(t);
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
            if bench {
                let pic = Rect::from_center_size(egui::pos2(x + 10.0, y), vec2(18.0, 18.0));
                crate::workbench::paint_sprite(p, pic, row);
                x = pic.right() + 12.0;
                if row.busy || row.paused {
                    state_dot(p, t, egui::pos2(pic.right() + 1.0, pic.top()), row.paused);
                }
            } else if row.busy || row.paused {
                state_dot(p, t, egui::pos2(x + 3.0, y - 9.0), row.paused);
                x += 12.0;
            }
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

/// Sessions for testing the Home list: title, folder, and minutes since
/// it last changed.
#[cfg(test)]
pub(crate) const DUMMY_CHATS: [(&str, &str, i64); 17] = [
    ("Build a landing page for the forest theme", "oak-site", 42),
    (
        "Review the pull request for the auth refactor",
        "backend",
        180,
    ),
    ("Profile the slow startup of the desktop app", "oak", 410),
    ("Triage the open issues and write a fix list", "oak", 1_300),
    ("Scrape the docs site into markdown", "docs-mirror", 1_900),
    ("Tidy up the settings page code", "oak", 2_900),
    ("Retry logic for rate-limited requests", "api-client", 4_200),
    (
        "Draft the README for the plugin template",
        "plugin-template",
        5_800,
    ),
    ("Write a sudoku solver with backtracking", "scratch", 7_400),
    ("Track API spending per conversation", "oak", 9_900),
    ("Benchmark FETCH against curl", "oak", 12_500),
    (
        "Map out the codebase for a new contributor",
        "game-engine",
        16_000,
    ),
    (
        "Hook up email notifications for finished tasks",
        "notifier",
        21_000,
    ),
    (
        "Set up the Rust toolchain on the new laptop",
        "dotfiles",
        27_000,
    ),
    (
        "Plan the migration to the new storage format",
        "backend",
        33_000,
    ),
    (
        "Read through the egui changelog for breaking changes",
        "oak",
        39_000,
    ),
    ("Release v0.2 and write the changelog", "oak", 46_000),
];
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

/// A tab in the heading of Home's left cell.
struct HomeTabLook {
    id: String,
    icon: String,
    /// The icon is a character of the text font, not a Nerd Font symbol.
    icon_is_text: bool,
    label: String,
    tip: String,
    order: i32,
}

/// The left cell's tabs, in order: Conversations, Cloud, the plugins', then
/// Protocols (`mcp_view`) and Plugins (the manager, `plugins_view`) last.
fn home_tab_looks() -> Vec<HomeTabLook> {
    let own = |id: &str, icon: &str, label: &str, tip: &str, order| HomeTabLook {
        id: id.into(),
        icon: icon.into(),
        icon_is_text: false,
        label: label.into(),
        tip: tip.into(),
        order,
    };
    let mut tabs = vec![
        own(
            LOCAL_TAB,
            "",
            "Conversations",
            "This machine's conversations",
            0,
        ),
        own(
            EXTERNAL_TAB,
            "",
            "External",
            "Worker conversations from oak-worker",
            1,
        ),
        own(
            CLOUD_TAB,
            crate::cloud_view::CLOUD_ICON,
            "Cloud",
            "Claude Code sessions in Anthropic's cloud, on your Claude accounts",
            10,
        ),
        own(
            crate::mcp_view::TAB,
            crate::mcp_view::ICON,
            "Protocols",
            "Programs your conversations can work in, such as Blender and the browser",
            i32::MAX - 1,
        ),
        own(
            crate::plugins_view::TAB,
            crate::plugins_view::ICON,
            "Plugins",
            "Plugins, their switches and settings",
            i32::MAX,
        ),
    ];
    for tab in crate::plugins::parts()
        .home_tabs
        .iter()
        .filter(|tab| !tab.link() && tab.shown())
    {
        let id = tab.id();
        if !id.is_empty() && tabs.iter().all(|x| x.id != id) {
            tabs.push(HomeTabLook {
                id,
                icon: tab.icon(),
                icon_is_text: tab.icon_is_text(),
                label: tab.label(),
                tip: tab.tip(),
                order: tab.order(),
            });
        }
    }
    // (Stable: ties keep the order plugins registered in.)
    tabs.sort_by_key(|tab| tab.order);
    // Keep the two built-in conversation lists adjacent even with plugin orders.
    let external = tabs.iter().position(|t| t.id == EXTERNAL_TAB).unwrap();
    let external = tabs.remove(external);
    let local = tabs.iter().position(|t| t.id == LOCAL_TAB).unwrap();
    tabs.insert(local + 1, external);
    tabs
}

/// The tabs in the heading of Home's left cell (Conversations, Cloud, and
/// those plugins add), each with its icon, the one shown in ink over an
/// accent line. Returns the one clicked.
pub(crate) fn home_tabs(ui: &mut Ui, t: &Theme, head: Rect, on: &str) -> Option<String> {
    ui.scope_builder(UiBuilder::new().max_rect(head), |ui| {
        home_tabs_inner(ui, t, head, on)
    })
    .inner
}

/// How far in from each end the Home tabs fade when more are off-screen.
const HOME_TAB_FADE: f32 = 24.0;

fn home_tabs_inner(ui: &mut Ui, t: &Theme, head: Rect, on: &str) -> Option<String> {
    let tabs = home_tab_looks();
    let font = FontId::proportional(12.5);
    let icons = markdown::icon_font(12.0);
    // Each tab's width, and how far the row scrolls when they don't all fit.
    let widths: Vec<f32> = tabs
        .iter()
        .map(|tab| {
            24.0 + if tab.icon.is_empty() { 0.0 } else { 18.0 }
                + crate::widgets::text_width(ui, &tab.label, &font)
        })
        .collect();
    let room = (head.width() - 4.0).max(0.0);
    let max_scroll = (widths.iter().sum::<f32>() - room).max(0.0);
    // (A tab that is gone, with its plugin: the conversations show.)
    let on_idx = tabs.iter().position(|tab| tab.id == on).unwrap_or(0);

    // The scroll offset, kept across frames; the plain wheel (or the touchpad
    // either way) over the row scrolls it, and the shown tab is brought into
    // view, clear of the faded ends, when it changes or the row resizes.
    let id = ui.scope_id().with("home-tabs-scroll");
    let (mut scroll, last_idx, last_room) = ui
        .data(|d| d.get_temp::<(f32, usize, f32)>(id))
        .unwrap_or((0.0, usize::MAX, -1.0));
    if max_scroll > 0.0 && ui.rect_contains_pointer(head) {
        let d = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta));
        scroll -= d.x + d.y;
    }
    if last_idx != on_idx || last_room != room {
        let left: f32 = widths[..on_idx].iter().sum();
        scroll = scroll
            .max(left + widths[on_idx] - room + HOME_TAB_FADE)
            .min(left - HOME_TAB_FADE);
    }
    scroll = scroll.clamp(0.0, max_scroll);
    ui.data_mut(|d| d.insert_temp(id, (scroll, on_idx, room)));

    ui.set_clip_rect(head.intersect(ui.clip_rect()));
    let mut x = head.left() + 4.0 - scroll;
    let mut picked = None;
    for (i, (tab, w)) in tabs.iter().zip(&widths).enumerate() {
        let rect = Rect::from_min_max(
            egui::pos2(x, head.top()),
            egui::pos2(x + w, head.bottom() - 1.0),
        );
        x += w;
        if !rect.intersects(head) {
            continue;
        }
        // A tab half scrolled out answers only where it shows.
        let mut resp = ui.interact(
            rect.intersect(head),
            Id::unique(("home-tab", &tab.id)),
            Sense::click(),
        );
        if !tab.tip.is_empty() {
            resp = resp.on_hover_text(&tab.tip);
        }
        let lit = i == on_idx;
        if lit && crate::gravity::is(t) {
            ui.painter().rect_filled(rect.shrink2(vec2(2.0, 4.0)), 8.0, crate::gravity::selected());
        } else if lit {
            ui.painter().hline(
                rect.left() + 6.0..=rect.right() - 6.0,
                rect.bottom() - 1.0,
                Stroke::new(2.0, t.accent),
            );
        }
        let color = if lit {
            t.ink
        } else if resp.hovered() {
            t.ink2
        } else {
            t.ink3
        };
        let icon_font = if tab.icon_is_text {
            FontId::proportional(14.0)
        } else {
            icons.clone()
        };
        tab_face(
            ui,
            t,
            rect,
            resp.hovered() && !lit,
            (&tab.icon, icon_font, if lit { t.accent } else { color }),
            &tab.label,
            color,
        );
        if resp.clicked() && !lit {
            picked = Some(tab.id.clone());
        }
    }
    // Faded ends where there are more tabs to scroll to.
    let ends = head.top()..=head.bottom() - 1.0;
    if scroll > 0.5 {
        crate::widgets::fade(
            ui.painter(),
            Rect::from_x_y_ranges(head.left()..=head.left() + HOME_TAB_FADE, ends.clone()),
            t.panel,
            true,
        );
    }
    if scroll < max_scroll - 0.5 {
        crate::widgets::fade(
            ui.painter(),
            Rect::from_x_y_ranges(head.right() - HOME_TAB_FADE..=head.right(), ends),
            t.panel,
            false,
        );
    }
    picked
}

/// The plugins' links (`oak_sdk::HomeTab::link`) at the right end of the
/// tabs' row, styled as tabs (each opens a tab of its own, so none is ever
/// lit), in the order they registered. Returns their width and the id of
/// the one clicked (a tab key, or with true a page's); in a row too narrow
/// for them and a tab, they aren't drawn.
fn link_tabs(ui: &mut Ui, t: &Theme, head: Rect) -> (f32, Option<(String, bool)>) {
    let font = FontId::proportional(12.5);
    let icons = markdown::icon_font(13.0);
    let links: Vec<_> = crate::plugins::parts()
        .home_tabs
        .iter()
        .filter(|tab| tab.link() && tab.shown() && !tab.id().is_empty())
        .collect();
    let widths: Vec<f32> = links
        .iter()
        .map(|tab| {
            24.0 + if tab.icon().is_empty() { 0.0 } else { 18.0 }
                + crate::widgets::text_width(ui, &tab.label(), &font)
        })
        .collect();
    let total: f32 = widths.iter().sum();
    if links.is_empty() || head.width() < total + 160.0 {
        return (0.0, None);
    }
    let mut x = head.right() - 4.0 - total;
    let mut picked = None;
    for (tab, w) in links.iter().zip(widths) {
        let rect = Rect::from_min_max(
            egui::pos2(x, head.top()),
            egui::pos2(x + w, head.bottom() - 1.0),
        );
        x += w;
        let id = tab.id();
        let mut resp = ui.interact(rect, Id::unique(("home-link", &id)), Sense::click());
        let tip = tab.tip();
        if !tip.is_empty() {
            resp = resp.on_hover_text(tip);
        }
        let color = if resp.hovered() { t.ink2 } else { t.ink3 };
        let icon_font = if tab.icon_is_text() {
            FontId::proportional(14.0)
        } else {
            icons.clone()
        };
        tab_face(
            ui,
            t,
            rect,
            resp.hovered(),
            (&tab.icon(), icon_font, color),
            &tab.label(),
            color,
        );
        if resp.clicked() {
            picked = Some((id, tab.page()));
        }
    }
    (total + 8.0, picked)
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
        let face = if crate::gravity::is(t) {
            rect.shrink2(vec2(2.0, 4.0))
        } else {
            Rect::from_min_max(egui::pos2(rect.left(), rect.top() + 1.0), rect.max)
        };
        p.rect_filled(face, crate::gravity::round(t, 8.0), t.tool_hover);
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
    let current = update::VERSION;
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
                    "Downloads and installs Oak {}. Restart is manual.{}",
                    r.version,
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
            Phase::Ready(version) => (
                RESTART_ICON,
                format!("Restart to update  {current} → {version}"),
                "Restart to update",
                format!(
                    "Oak {version} installed. Active conversations pause for restart, then resume."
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

/// Nerd Font: two arrows in a circle.
const REFRESH_ICON: &str = "\u{f021}";

/// Oak's version, against the right end of the Providers heading, with a
/// refresh button left of it that looks for an update now (and says how
/// that went, for a few seconds).
fn version_label(ui: &mut Ui, t: &Theme, head: Rect) {
    use crate::update;
    let font = FontId::proportional(11.5);
    let text = format!("v{}", update::VERSION);
    let w = crate::widgets::text_width(ui, &text, &font);
    let mut room = head.width()
        - 16.0
        - crate::widgets::text_width(ui, "Providers", &FontId::proportional(12.5))
        - 16.0;
    if room < w + 12.0 {
        return;
    }
    room -= w + 12.0;
    let s = update::status();
    let p = ui.painter().clone();
    p.text(
        egui::pos2(head.right() - 12.0, head.center().y),
        Align2::RIGHT_CENTER,
        &text,
        font,
        t.ink3,
    );
    // The refresh button.
    const BUTTON: f32 = 20.0;
    if room < BUTTON + 4.0 {
        return;
    }
    let right = head.right() - 12.0 - w - 4.0;
    let button = Rect::from_center_size(
        egui::pos2(right - BUTTON / 2.0, head.center().y),
        vec2(BUTTON, BUTTON),
    );
    let build = if update::is_release() {
        "release"
    } else {
        "local build"
    };
    let state = if let Err(why) = update::source() {
        why.to_string()
    } else if s.checking {
        "Looking for an update…".to_string()
    } else {
        match (&s.phase, &s.checked) {
            (update::Phase::Available(r), _) => format!("Oak {} is available.", r.version),
            (update::Phase::Ready(version), _) => format!("Oak {version} is installed. Restart to update."),
            (_, Some((at, Ok(())))) => format!("Up to date (checked {}).", ago_short(at.elapsed())),
            (_, Some((_, Err(e)))) => format!("Couldn't look for an update: {e}"),
            (_, None) => "Not checked for updates yet.".to_string(),
        }
    };
    #[cfg(windows)]
    let state = if let Some(offer) = s.checkout_offer() {
        format!("{state}\nUpstream checkout: Oak {}", offer.version)
    } else { state };
    let resp = ui
        .interact(button, Id::unique("home-version-refresh"), Sense::click())
        .on_hover_text(match update::source() {
            Ok(repo) => format!("Oak {} ({build}, commit {})\nUpdates from github.com/{repo}\n{state}\nCheck for updates", update::VERSION, update::COMMIT),
            Err(_) => format!("Oak {} ({build}, commit {})\n{state}", update::VERSION, update::COMMIT),
        });
    if resp.hovered() {
        p.rect_filled(button, 3.0, t.tool_hover);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    // The button lit while it looks, then for a few seconds how the look it
    // asked for went: a tick (up to date), a cross (couldn't; the tooltip
    // says why) or an arrow (an update, which appears at the tabs' row's right end).
    const SHOW: std::time::Duration = std::time::Duration::from_secs(4);
    let result = match (&s.checked, s.asked) {
        (Some((at, r)), Some(asked)) if !s.checking && *at >= asked && at.elapsed() < SHOW => {
            Some(match r {
                Err(_) => ("\u{f00d}", t.error),
                Ok(()) if s.has_offer() => (UPDATE_ICON, t.accent),
                Ok(()) => ("\u{f00c}", t.accent),
            })
        }
        _ => None,
    };
    let (icon, color) = match result {
        Some(r) => r,
        None if s.checking => (REFRESH_ICON, t.accent),
        None => (REFRESH_ICON, if resp.hovered() { t.ink2 } else { t.ink3 }),
    };
    p.text(
        button.center(),
        Align2::CENTER_CENTER,
        icon,
        markdown::icon_font(11.5),
        color,
    );
    if result.is_some() || s.checking {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(250));
    }
    if resp.clicked() {
        update::check_soon(ui.ctx());
    }
}

/// "just now", "5 min ago", "2 h ago".
fn ago_short(d: std::time::Duration) -> String {
    match d.as_secs() {
        0..60 => "just now".into(),
        s @ 60..3600 => format!("{} min ago", s / 60),
        s => format!("{} h ago", s / 3600),
    }
}

#[cfg(test)]
mod search_tests {
    use super::*;
    use crate::app_hover_test::{key, run_frame, test_ctx};

    fn row(title: &str, folder: &str) -> ChatRow {
        ChatRow {
            id: title.into(),
            title: title.into(),
            folder: folder.into(),
            folder_path: folder.into(),
            model: String::new(),
            model_id: String::new(),
            at: 0,
            busy: false,
            paused: false,
            renamable: true,
            icon: None,
            scratch: None,
            phone: false,
        }
    }

    fn model_row(title: &str, folder: &str, model: &str, id: &str) -> ChatRow {
        ChatRow {
            model: model.into(),
            model_id: id.into(),
            ..row(title, folder)
        }
    }

    /// The biggest scratchpad first; equal sizes (and none, counted as
    /// empty) keep the latest-first order, and every row gets its size.
    #[test]
    fn sort_by_scratch_biggest_first() {
        let mut rows: Vec<ChatRow> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|n| row(n, "f"))
            .collect();
        let sizes = HashMap::from([("b", 10u64), ("c", 500), ("d", 10), ("e", 0)]);
        sort_by_scratch(&mut rows, |id| sizes.get(id).copied());
        assert_eq!(
            rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["c", "b", "d", "a", "e"]
        );
        assert_eq!(
            rows.iter().map(|r| r.scratch).collect::<Vec<_>>(),
            [Some(500), Some(10), Some(10), Some(0), Some(0)]
        );
        // And the setting reads back, anything unknown being the default.
        for s in ChatSort::ALL {
            assert_eq!(ChatSort::from_setting(s.setting()), s);
        }
        assert_eq!(ChatSort::from_setting("bogus"), ChatSort::Recent);
        assert_eq!(ChatSort::from_setting("folder"), ChatSort::Folder);
        assert_eq!(ChatSort::from_setting("scratchpad"), ChatSort::Scratchpad);
    }

    /// By working folder path, in any case, the latest first within one.
    #[test]
    fn sort_by_folder_groups_and_keeps_latest_first() {
        let placed = |title: &str, path: &str, at: i64| {
            let mut r = row(title, path.rsplit('/').next().unwrap_or(path));
            r.folder_path = path.into();
            r.at = at;
            r
        };
        let mut rows = vec![
            placed("newer oak", "/work/oak", 300),
            placed("zeta", "/work/Zeta", 100),
            placed("older oak", "/work/oak", 100),
            placed("alpha", "/work/alpha", 50),
        ];
        sort_by_folder(&mut rows);
        assert_eq!(
            rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
            ["alpha", "newer oak", "older oak", "zeta"]
        );
    }

    /// The picker shows the current order; a click opens the menu of
    /// orders, and clicking one gives it.
    #[test]
    fn sort_button_picks() {
        use crate::app_hover_test::{click, painted};
        use egui::PointerButton::Primary;
        let (ctx, t) = test_ctx(false, false);
        let mut time = 0.0;
        let rect = Rect::from_min_size(egui::pos2(10.0, 10.0), vec2(SORT_W, SEARCH_H));
        let mut run = |events: Vec<egui::Event>| {
            let mut pick = None;
            let out = run_frame(
                &ctx,
                vec2(600.0, 300.0),
                &mut time,
                1.0 / 60.0,
                events,
                |ui| pick = sort_button(ui, &t, rect, ChatSort::Recent),
            );
            (pick, painted(&out))
        };
        let (_, shown) = run(vec![]);
        assert!(shown.iter().any(|(s, _)| s == "Most recent"), "{shown:?}");
        run(vec![egui::Event::PointerMoved(rect.center())]);
        run(click(rect.center(), Primary));
        let (_, shown) = run(vec![]);
        let item = shown
            .iter()
            .find(|(s, _)| s == "Working folder")
            .map(|(_, r)| r.center())
            .expect("no Working folder in the menu");
        run(vec![egui::Event::PointerMoved(item)]);
        let (pick, _) = run(click(item, Primary));
        assert_eq!(pick, Some(ChatSort::Folder));
        run(vec![egui::Event::PointerMoved(rect.center())]);
        run(click(rect.center(), Primary));
        let (_, shown) = run(vec![]);
        let item = shown
            .iter()
            .find(|(s, _)| s == "Scratchpad size")
            .map(|(_, r)| r.center())
            .expect("no Scratchpad size in the menu");
        run(vec![egui::Event::PointerMoved(item)]);
        let (pick, _) = run(click(item, Primary));
        assert_eq!(pick, Some(ChatSort::Scratchpad));
    }

    /// Every word must be in the title or the folder, in any case; the
    /// order is kept, and an empty query keeps every row.
    #[test]
    fn filter_rows_matches_words() {
        let rows = || {
            DUMMY_CHATS
                .iter()
                .map(|(t, f, _)| row(t, f))
                .collect::<Vec<_>>()
        };
        let titles = |q: &str| {
            filter_rows(rows(), q)
                .into_iter()
                .map(|r| r.title)
                .collect::<Vec<_>>()
        };
        assert_eq!(titles("").len(), DUMMY_CHATS.len());
        assert_eq!(titles("   ").len(), DUMMY_CHATS.len());
        assert_eq!(
            titles("SUDOKU"),
            ["Write a sudoku solver with backtracking"]
        );
        assert_eq!(
            titles("backend"),
            [
                "Review the pull request for the auth refactor",
                "Plan the migration to the new storage format"
            ]
        );
        assert_eq!(
            titles("oak changelog"),
            [
                "Read through the egui changelog for breaking changes",
                "Release v0.2 and write the changelog"
            ]
        );
        assert!(titles("sudoku backend").is_empty());
    }

    /// The model name and id are searched too, in any case.
    #[test]
    fn filter_rows_matches_model() {
        let rows = || {
            vec![
                model_row("Tidy up the settings page code", "oak", "Claude Opus 4.6", "claude-opus-4-6"),
                model_row("Write a sudoku solver", "scratch", "GPT-5.2 Codex", "gpt-5.2-codex"),
            ]
        };
        let titles = |q: &str| {
            filter_rows(rows(), q)
                .into_iter()
                .map(|r| r.title)
                .collect::<Vec<_>>()
        };
        assert_eq!(titles("OPUS"), ["Tidy up the settings page code"]);
        assert_eq!(titles("codex"), ["Write a sudoku solver"]);
        assert_eq!(titles("gpt-5.2 scratch"), ["Write a sudoku solver"]);
        assert!(titles("opus sudoku").is_empty());
    }

    /// Ctrl+F focuses the field, typing fills it, Esc clears it, and Enter
    /// is reported.
    #[test]
    fn search_field_keys() {
        let (ctx, t) = test_ctx(false, false);
        let mut query = String::new();
        let mut time = 0.0;
        let mut run = |query: &mut String, events: Vec<egui::Event>| {
            let mut enter = false;
            run_frame(
                &ctx,
                vec2(600.0, 200.0),
                &mut time,
                1.0 / 60.0,
                events,
                |ui| {
                    enter = search_field(
                        ui,
                        &t,
                        Rect::from_min_size(egui::pos2(10.0, 10.0), vec2(400.0, SEARCH_H)),
                        query,
                    )
                },
            );
            enter
        };
        run(&mut query, vec![]);
        run(&mut query, vec![key(Key::F, Modifiers::COMMAND)]);
        run(&mut query, vec![]);
        run(&mut query, vec![egui::Event::Text("sudoku".into())]);
        assert_eq!(query, "sudoku");
        assert!(run(&mut query, vec![key(Key::Enter, Modifiers::NONE)]));
        run(&mut query, vec![key(Key::F, Modifiers::COMMAND)]);
        run(&mut query, vec![]);
        run(&mut query, vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(query.is_empty());
    }
}

#[cfg(test)]
mod bench_home {
    use super::*;

    /// What Home costs with 300 conversations: the menu's frames (pointer
    /// moving over the list; then with a search query typed), building the
    /// rows and matching them. Run alone:
    /// `cargo test --release --lib bench_home_menu -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_home_menu() {
        let n: usize = std::env::var("BENCH_CONVS").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
        let models = ["claude-opus-4-6", "gpt-5-codex", "claude-sonnet-4-5", "gemini-2.5-pro"];
        let convs: Vec<serde_json::Value> = (0..n)
            .map(|i| {
                let id = format!("bench-{i}");
                let mut c = crate::frame_bench::long_conversation(&id, 5);
                c["last_message_at"] = serde_json::json!(1_700_000_000_000i64 - i as i64 * 1000);
                c["title"] = serde_json::json!(format!("Conversation {i}: refactor the parser and measure it"));
                c["folder"] = serde_json::json!(format!("/home/user/projects/project-{}", i % 12));
                c["model"] = serde_json::json!(models[i % models.len()]);
                c
            })
            .collect();
        let (dir, mut h, mut app) = crate::app_hover_test::Headless::start("home-menu-bench", &convs);
        println!("sessions: {}", app.sessions.len());
        app.home_menu = true;
        app.home_list = LOCAL_TAB.into();
        for _ in 0..5 {
            h.events(&mut app, vec![]);
        }
        let median = |ms: &mut Vec<f64>| {
            ms.sort_by(f64::total_cmp);
            ms[ms.len() / 2]
        };
        let frames = |h: &mut crate::app_hover_test::Headless, app: &mut App, count: usize| {
            let mut ms = vec![];
            for i in 0..count {
                let ev = vec![egui::Event::PointerMoved(egui::pos2(360.0 + (i % 23) as f32, 260.0 + (i % 17) as f32))];
                let t = Instant::now();
                h.events(app, ev);
                ms.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            ms
        };
        let ms = frames(&mut h, &mut app, 120);
        println!("home menu open, {n} conversations, pointer moving: frame median {:.3} ms", median(&mut ms[40..].to_vec()));
        app.chat_filter = "step".into();
        for _ in 0..3 {
            h.events(&mut app, vec![]);
        }
        let ms = frames(&mut h, &mut app, 120);
        println!("home menu open, query \"step\": frame median {:.3} ms", median(&mut ms[40..].to_vec()));
        app.chat_filter.clear();
        let mut rows_ms = vec![];
        let mut count = 0;
        for _ in 0..21 {
            let t = Instant::now();
            let rows = app.chat_rows();
            count = rows.len();
            std::hint::black_box(&rows);
            rows_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        println!("chat_rows ({count} rows): median {:.3} ms", median(&mut rows_ms));
        let rows = app.chat_rows();
        let words: Vec<String> = "step".split_whitespace().map(str::to_lowercase).collect();
        let mut f_ms: Vec<f64> = (0..21)
            .map(|_| {
                let t = Instant::now();
                std::hint::black_box(rows.iter().filter(|r| row_matches(r, &words)).count());
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        println!("row_matches over {count} rows (query \"step\"): median {:.3} ms", median(&mut f_ms));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
