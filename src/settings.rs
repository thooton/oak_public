//! The Settings page: theme, font (and a plugin font's download), Home's wallpaper, the
//! interface's zoom (kept in settings.json, see `sync_zoom`), image zoom, touchpad scroll, prompt cache, account rotation, server threads, fast browsing,
//! the connections; a plugin's own settings page (its sections, opened from its row on Home's
//! Plugins tab, never on Settings); and the boxes that add a Codex account, the OpenRouter or
//! NodeClub key, or a local server.

use super::*;
use crate::widgets::{add_field, clip_width, page_card, sign_in_heading};

use crate::composer::{GEAR_ICON, side_box};
use crate::theme::hex;

#[oak_macros::by_module]
impl App {
    /// Settings, opened from the gear in a conversation's bottom left
    /// corner or in Home's bottom right one: one box in the conversation's own colors, under a heading
    /// with an X (or Escape) that goes back to where it was opened.
    pub(crate) fn settings_page(&mut self, ui: &mut Ui, t: &Theme) {
        if crate::workbench::is(t) {
            return self.bench_settings(ui, t);
        }
        let (card, head, closed) = page_card(ui, t, 780.0, None, "settings-close");
        let p = ui.painter();
        p.text(
            egui::pos2(head.left() + 14.0, head.center().y),
            Align2::LEFT_CENTER,
            GEAR_ICON,
            markdown::icon_font(13.0),
            t.ink3,
        );
        p.text(
            egui::pos2(head.left() + 34.0, head.center().y),
            Align2::LEFT_CENTER,
            "Settings",
            FontId::proportional(13.0),
            t.ink,
        );
        // Esc with a picker open closes only the picker.
        if closed && (self.wallpaper_picker || self.or_picker.is_some()) {
            self.wallpaper_picker = false;
            self.wallpaper_hover = None;
            self.or_picker = None;
        } else if closed {
            self.page = self
                .settings_from
                .take()
                .filter(|p| *p != Page::Settings)
                .unwrap_or(Page::Chats);
        }
        let body = Rect::from_min_max(
            egui::pos2(card.left() + 1.0, head.bottom() + 1.0),
            card.max - vec2(1.0, 1.0),
        );
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ScrollArea::vertical()
                .id_salt("settings-scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(Margin::symmetric(16, 16))
                        .show(ui, |ui| {
                            egui::Grid::new("settings-grid")
                                .num_columns(2)
                                .spacing(vec2(28.0, 14.0))
                                .min_col_width(70.0)
                                .show(ui, |ui| self.settings_rows(ui, t));
                        });
                });
        });
    }

    /// Settings as a page of its own, like Conversations and Plugins: its
    /// name, then the groups down the page, with no box round them. Esc
    /// closes a picker, else goes back to where it was opened.
    fn bench_settings(&mut self, ui: &mut Ui, t: &Theme) {
        let area = ui.max_rect();
        let (body, _) = crate::workbench::page_head(ui, t, area, 1240.0, None, "Settings");
        if ui.memory(|m| m.focused().is_none()) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if self.wallpaper_picker || self.or_picker.is_some() {
                self.wallpaper_picker = false;
                self.wallpaper_hover = None;
                self.or_picker = None;
            } else {
                self.page = self.settings_from.take().filter(|p| *p != Page::Settings).unwrap_or(Page::Home);
            }
        }
        let list = Rect::from_min_max(body.min + vec2(0.0, 10.0), body.max);
        ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
            // Rows as tall as their buttons from the start, so that names
            // and values sit on one line with them; names a size up.
            ui.spacing_mut().interact_size.y = 28.0;
            ui.style_mut().text_styles.insert(egui::TextStyle::Small, FontId::proportional(13.0));
            ScrollArea::vertical().id_salt("settings-scroll").auto_shrink([false, false]).show(ui, |ui| {
                if crate::look::narrow() {
                    // Each value under its name.
                    ui.spacing_mut().item_spacing.y = 10.0;
                    self.settings_rows(ui, t);
                } else {
                    egui::Grid::new("settings-grid").num_columns(2).spacing(vec2(40.0, 16.0)).min_col_width(240.0).show(ui, |ui| self.settings_rows(ui, t));
                }
                ui.add_space(28.0);
            });
        });
    }

    /// Opens the settings page of the plugin `id` (what it registered as
    /// `SettingsSection`s); its X comes back to what was shown.
    pub(crate) fn open_plugin_settings(&mut self, id: &str) {
        if self.page != Page::PluginSettings {
            self.plugin_settings_from = Some(self.page);
        }
        self.plugin_settings = id.to_string();
        self.page = Page::PluginSettings;
    }

    /// A plugin's settings page: Settings' box, under a heading with its
    /// name and an X (or Escape) back to where it was opened (Home's
    /// Plugins tab), its sections down the box (each under its title when
    /// it has several, or one named other than the plugin).
    pub(crate) fn plugin_settings_page(&mut self, ui: &mut Ui, t: &Theme) {
        let id = self.plugin_settings.clone();
        let sections = crate::plugins::parts().settings_of(&id);
        let name = crate::plugins::found()
            .iter()
            .filter_map(|f| f.info.as_ref())
            .find(|i| i.id == id)
            .map(crate::plugins::name_of);
        // (Workbench: a page under Plugins, with no box round it.)
        let bench = crate::workbench::is(t);
        let (card, head, closed) = if bench {
            let shown = name.clone().unwrap_or_else(|| id.clone());
            let area = ui.max_rect();
            let (body, back) = crate::workbench::page_head(ui, t, area, 760.0, Some("Plugins"), &shown);
            (body, Rect::from_min_size(body.min, vec2(body.width(), 0.0)), back)
        } else {
            page_card(ui, t, 640.0, None, "plugin-settings-close")
        };
        // (Its plugin stopped, or never had any.)
        if closed || sections.is_empty() {
            self.page = self
                .plugin_settings_from
                .take()
                .filter(|p| *p != Page::PluginSettings)
                .unwrap_or(Page::Home);
            return;
        }
        let name = name.unwrap_or_else(|| id.clone());
        if !bench {
            let p = ui.painter();
            p.text(
                egui::pos2(head.left() + 14.0, head.center().y),
                Align2::LEFT_CENTER,
                crate::plugins_view::ICON,
                markdown::icon_font(13.0),
                t.ink3,
            );
            let title = clip_width(ui, &name, &FontId::proportional(13.0), head.width() - 80.0);
            p.text(
                egui::pos2(head.left() + 34.0, head.center().y),
                Align2::LEFT_CENTER,
                title,
                FontId::proportional(13.0),
                t.ink,
            );
        }
        let body = Rect::from_min_max(
            egui::pos2(card.left() + 1.0, head.bottom() + 1.0),
            card.max - vec2(1.0, 1.0),
        );
        let titled = sections.len() > 1 || sections[0].title() != name;
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ScrollArea::vertical()
                .id_salt(("plugin-settings-scroll", &id))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(Margin::symmetric(if bench { 0 } else { 16 }, 16))
                        .show(ui, |ui| {
                            ui.set_max_width(ui.available_width().min(if bench { 740.0 } else { 560.0 }));
                            for (i, section) in sections.iter().enumerate() {
                                if i > 0 {
                                    ui.add_space(18.0);
                                }
                                if titled {
                                    caption(ui, &section.title(), t.ink3);
                                    ui.add_space(6.0);
                                }
                                ui.vertical(|ui| section.show(ui, self));
                            }
                        });
                });
        });
    }

    /// The settings grid's rows, top to bottom: in the Workbench look in
    /// groups, each under its name.
    fn settings_rows(&mut self, ui: &mut Ui, t: &Theme) {
        if !crate::workbench::is(t) {
            self.look_rows(ui, t);
            self.cache_rows(ui, t);
            self.approve_row(ui, t);
            self.remote_settings(ui, t);
            self.peers_settings(ui, t);
            self.model_settings(ui, t);
            self.memory_rows(ui, t);
            self.pointer_rows(ui, t);
            return;
        }
        let group = |ui: &mut Ui, name: &str, first: bool| {
            ui.vertical(|ui| {
                ui.add_space(if first { 0.0 } else { 12.0 });
                ui.label(RichText::new(name).font(FontId::new(15.0, egui::FontFamily::Name(markdown::BOLD_FAMILY.into()))).color(t.ink));
            });
            ui.end_row();
        };
        group(ui, "Look", true);
        self.look_rows(ui, t);
        use store::Navigation::{Sidebar, TopBar, TopBarMax};
        let mut navigation = self.settings.navigation();
        let tip = "Top bar puts navigation in the title bar. Top bar (Max) also moves the session summary to a resizable panel on the right.";
        if !crate::look::narrow() && option_row(ui, t, "Navigation", &mut navigation, [(Sidebar, "Sidebar"), (TopBar, "Top bar"), (TopBarMax, "Top bar (Max)")], Some(tip)) {
            self.settings.set_navigation(navigation);
            self.bench.info.max_expanded = false;
            store::save_settings(&self.settings);
        }
        if self.settings.top_bar {
            let spots = [("right".to_string(), "Right"), ("center".to_string(), "Center"), ("grove".to_string(), "Right, with the grove")];
            if option_row(ui, t, "Music in the top bar", &mut self.settings.title_spot, spots, Some("Being tried out. Right moves aside while dictation shows in the title bar.")) {
                store::save_settings(&self.settings);
            }
        }
        self.spinner_row(ui, t);
        if option_row(ui, t, "Snow", &mut self.settings.snow, OFF_ON, Some("Snow on New tabs. Roll it up and stack it into a snowman.")) {
            store::save_settings(&self.settings);
        }
        if option_row(ui, t, "Festive", &mut self.settings.festive, OFF_ON, Some("Warm lights, stars and Clawd's reindeer-drawn sleigh on Oak's pages, from December 1 to January 6.")) {
            store::save_settings(&self.settings);
        }
        self.pointer_rows(ui, t);
        group(ui, "Conversations", false);
        self.approve_row(ui, t);
        self.memory_rows(ui, t);
        group(ui, "Remote control", false);
        self.remote_settings(ui, t);
        self.peers_settings(ui, t);
        group(ui, "Models", false);
        self.model_settings(ui, t);
        group(ui, "Prompt cache", false);
        self.cache_rows(ui, t);
    }

    /// Theme, font, wallpaper and zoom.
    fn look_rows(&mut self, ui: &mut Ui, t: &Theme) {
        self.theme_row(ui, t);
        self.font_row(ui, t);
        self.wallpaper_row(ui, t);

        caption(ui, "Zoom", t.ink3);
        zoom_row(ui, self.settings.zoom);
        ui.end_row();
    }

    /// The Workbench look's spinners, each as it looks.
    fn spinner_row(&mut self, ui: &mut Ui, t: &Theme) {
        use crate::workbench_work::Spinner;
        caption(ui, "While working", t.ink3);
        let now = Spinner::named(&self.settings.spinner);
        ui.horizontal_wrapped(|ui| {
            for (spinner, name, label) in Spinner::ALL {
                let font = FontId::proportional(14.0);
                let side = spinner.size();
                let w = crate::widgets::text_width(ui, label, &font) + side + 30.0;
                let (r, resp) = ui.allocate_exact_size(vec2(w, 38.0), Sense::click());
                if now == spinner || resp.hovered() {
                    ui.painter().rect_filled(r, 4.0, if now == spinner { ui.visuals().selection.bg_fill } else { t.tool_hover });
                }
                spinner.paint(ui.painter(), Rect::from_center_size(egui::pos2(r.left() + 10.0 + side / 2.0, r.center().y), vec2(side, side)), t);
                ui.painter().text(egui::pos2(r.left() + 20.0 + side, r.center().y), Align2::LEFT_CENTER, label, font, t.ink);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("What turns under a conversation while it works").clicked() {
                    self.settings.spinner = name.into();
                    store::save_settings(&self.settings);
                }
            }
        });
        ui.end_row();
    }

    /// How the provider's prompt cache is used.
    fn cache_rows(&mut self, ui: &mut Ui, t: &Theme) {
        let tip = "Cache writes: 5 minutes 1.25× input price; 1 hour 2×. Reads: 0.1×. Auto uses conversation timing.";
        if option_row(
            ui,
            t,
            "Prompt cache",
            &mut self.settings.cache,
            [
                ("auto".to_string(), "Auto"),
                ("5m".to_string(), "5 minutes"),
                ("1h".to_string(), "1 hour"),
            ],
            Some(tip),
        ) {
            api::set_cache_mode(&self.settings.cache);
            store::save_settings(&self.settings);
        }
        self.on_off_row(ui, t, "Server threads", |s| &mut s.threads, api::set_threads, "Experimental API. Sends only new messages; the server retains the conversation. Falls back to a full request if needed.");
        self.on_off_row(ui, t, "Keep cache warm", |s| &mut s.keep_alive, api::set_keep_alive, "Claude: rereads an idle conversation's 5-minute cache just before it expires (0.05× input each time), up to 30 minutes. With Auto, the cache is then always 5 minutes.");
        self.on_off_row(ui, t, "Cache diagnostics", |s| &mut s.cache_diagnostics, api::set_diagnostics, "Claude: each request names the previous one, and the API says why a request missed the cache (system, tools or messages changed). Logged in usage.jsonl.");
    }

    fn approve_row(&mut self, ui: &mut Ui, t: &Theme) {
        self.on_off_row(ui, t, "Auto-approve attachments", |s| &mut s.auto_approve_attachments, crate::approval::set_auto_approve, "Automatically approve WINDOW (windows and desktop monitors) and BROWSER tab attachment requests without asking each time, also for agents you start on connected computers.");
        self.on_off_row(ui, t, "Project instructions", |s| &mut s.load_instructions, crate::instructions::set_enabled, "Load CLAUDE.md or AGENTS.md from the working folder at session start (working folder only; off by default).");
    }

    /// The small models Oak uses, OpenRouter, the connections and rotation.
    fn model_settings(&mut self, ui: &mut Ui, t: &Theme) {
        if option_row(
            ui,
            t,
            "Title model",
            &mut self.settings.title_model,
            openrouter::TITLE_CHOICES
                .iter()
                .map(|(id, name)| (id.to_string(), *name)),
            Some(
                "Requires an OpenRouter key. Nemotron is free; Gemma costs a fraction of a cent per title. Each is the other's fallback.",
            ),
        ) {
            openrouter::set_title_model(&self.settings.title_model);
            store::save_settings(&self.settings);
        }


        if option_row(
            ui,
            t,
            "OpenRouter routing",
            &mut self.settings.or_routing,
            openrouter::Routing::ALL.map(|r| (r.id().to_string(), r.label())),
            Some(
                "Which provider serves an OpenRouter model. Balanced: cost times the square root of time. \
             Cheapest: cost per request, counting cache reads (most of an agent's input). Fastest: first token plus reply time. \
             OpenRouter: its own routing within OAK's price ceiling. A conversation stays with its provider while it is within 1.3× of the best, to keep its cache.",
            ),
        ) {
            openrouter::set_routing(&self.settings.or_routing);
            store::save_settings(&self.settings);
        }
        self.or_models_row(ui, t);

        if option_row(
            ui,
            t,
            "Local summaries",
            &mut self.settings.local_summarizer,
            rolling::Summarizer::ALL.map(|s| (s.id().to_string(), s.label())),
            Some(
                "Local summaries stay on your server and pause the session. DeepSeek, Particle-1 and Nemotron (both free) send context to OpenRouter; \
             Haiku to Claude. Requires the corresponding account; falls back to local.",
            ),
        ) {
            rolling::set_summarizer(rolling::Summarizer::from_id(
                &self.settings.local_summarizer,
            ));
            store::save_settings(&self.settings);
        }

        // Each connection's state; they are added and removed on Home.
        caption(ui, "Connections", t.ink3);
        // Two lines: the providers outgrow one line of the dialog.
        ui.vertical(|ui| {
            for some in connections().chunks(if crate::look::narrow() { 3 } else { 4 }) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 18.0;
                    for (name, state, tip) in some {
                        status_dot(ui, t, name, *state).on_hover_text(tip);
                    }
                });
            }
        });
        ui.end_row();

        #[cfg(target_os = "linux")]
        self.route_row(ui, t);
        self.on_off_row(ui, t, "Account rotation", |s| &mut s.rotation, api::set_rotation, "Switches to the account with the most remaining usage at a limit. Off: waits for the selected account to reset.");
    }

    /// Notes (the classic toolset only) and the scratchpads.
    fn memory_rows(&mut self, ui: &mut Ui, t: &Theme) {
        if !crate::tools::LEAN {
            let tip = "Hard limit on a session's notes, all together. At it, the model must shorten or delete notes before adding or lengthening one; \
                       notes already over it are kept. Running sessions are told of a change in a message.";
            if option_row(
                ui,
                t,
                "Notes limit",
                &mut self.settings.notes_limit,
                crate::agent::NOTES_LIMITS,
                Some(tip),
            ) {
                crate::agent::set_notes_limit(self.settings.notes_limit);
                store::save_settings(&self.settings);
            }
            self.on_off_row(ui, t, "Notes reminder", |s| &mut s.notes_alert, crate::agent::set_notes_alert, "Model reminder to prune notes past 85% of the notes limit, or once they are over it. Off: the model is never told to shrink its notes (NOTE still refuses to grow them past the limit).");
        }

        caption(ui, "Scratchpads", t.ink3);
        line(ui, |ui| self.scratch_row(ui, t));
        ui.end_row();
    }

    /// Zooming images, and the touchpad's speed (Linux only).
    fn pointer_rows(&mut self, ui: &mut Ui, t: &Theme) {
        if option_row(
            ui,
            t,
            "Image zoom",
            &mut self.settings.click_zoom,
            [(false, "Scroll"), (true, "Click")],
            Some("Scroll: wheel to zoom, right-drag to pan. Click: toggle zoom, drag to pan."),
        ) {
            store::save_settings(&self.settings);
        }

        if cfg!(target_os = "linux") {
            caption(ui, "Touchpad scroll", t.ink3);
            let r = ui
                .add(
                    egui::Slider::new(&mut self.settings.touchpad_speed, 1.0..=8.0)
                        .step_by(0.5)
                        .suffix("×"),
                )
                .on_hover_text("Touchpad sensitivity; mouse wheel unchanged.");
            // Saved once a drag ends, not on every frame of it.
            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                store::save_settings(&self.settings);
            }
            ui.end_row();
        }
    }

    /// The Model requests row: the way they leave the machine (`route.rs`),
    /// and whether it works now.
    #[cfg(target_os = "linux")]
    fn route_row(&mut self, ui: &mut Ui, t: &Theme) {
        use crate::route::{self, INTERFACE, MULLVAD, RELAY_NAME};
        const OUTSIDE: &str = "Outside Mullvad";
        let before = self.settings.model_route.clone();
        let mut choice = before.clone();
        let interfaces = route::interfaces();
        caption(ui, "Model requests", t.ink3);
        ui.horizontal(|ui| {
            let shown = match before.strip_prefix(INTERFACE) {
                Some(name) => name,
                None if before == MULLVAD => OUTSIDE,
                None => "Default route",
            };
            egui::ComboBox::from_id_salt("model-route")
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut choice, String::new(), "Default route");
                    if route::has_mullvad() || before == MULLVAD {
                        ui.selectable_value(&mut choice, MULLVAD.to_string(), OUTSIDE);
                    }
                    for name in &interfaces {
                        ui.selectable_value(&mut choice, format!("{INTERFACE}{name}"), name);
                    }
                })
                .response
                .on_hover_text(
                    "How requests to model providers leave this machine, with their sign-ins, usage and model lists. Tools, commands, web search, FETCH, browsers, \
                     plugins and updates always use the default route. Name lookups may still go through the VPN. If the chosen way is unavailable, requests fail instead of using the VPN.",
                );
            ui.add_space(6.0);
            if let Some(e) = &self.route_error {
                caption(ui, e, t.error);
            } else if before == MULLVAD {
                let (state, says) = if route::relay().is_some() {
                    (Conn::Ok, "Relay running".to_string())
                } else if route::tunnelled() {
                    (Conn::Failing, format!("Start {RELAY_NAME} from Split tunneling in the Mullvad app"))
                } else {
                    (Conn::Off, format!("No VPN now. With one, start {RELAY_NAME} from Split tunneling in the Mullvad app"))
                };
                status_dot(ui, t, &says, state).on_hover_text(
                    "Mullvad only lets out programs started from its Split tunneling page. The relay runs until you log out or change this setting. Programs running as you can use it too.",
                );
                // It is started in another window.
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            } else if let Some(name) = before.strip_prefix(INTERFACE) {
                if !interfaces.iter().any(|i| i == name) {
                    status_dot(ui, t, "No such interface now", Conn::Failing);
                } else if route::has_mullvad() {
                    caption(ui, "Blocked while Mullvad is connected", t.ink3);
                }
            }
        });
        ui.end_row();
        if choice != before {
            self.route_error = route::changed(&before, &choice).err().map(|e| format!("Couldn't add {RELAY_NAME} to the applications: {e}"));
            route::set(&choice);
            self.settings.model_route = choice;
            store::save_settings(&self.settings);
        }
    }

    /// An Off/On row for the switch `field`, which `apply` puts in force
    /// (and which is saved) when flipped.
    pub(crate) fn on_off_row(
        &mut self,
        ui: &mut Ui,
        t: &Theme,
        label: &str,
        field: fn(&mut Settings) -> &mut bool,
        apply: fn(bool),
        tip: &str,
    ) {
        if option_row(ui, t, label, field(&mut self.settings), OFF_ON, Some(tip)) {
            apply(*field(&mut self.settings));
            store::save_settings(&self.settings);
        }
    }

    /// The Theme row: the built-in themes and those plugins add.
    fn theme_row(&mut self, ui: &mut Ui, t: &Theme) {
        let themes = crate::theme::themes();
        // One whose plugin isn't loaded stays the setting; Oak's shows.
        let now = if themes.iter().any(|(id, _)| *id == self.settings.theme) {
            self.settings.theme.clone()
        } else {
            crate::theme::OAK.to_string()
        };
        if themes.len() < 2 {
            return;
        }
        caption(ui, "Theme", t.ink3);
        ui.horizontal_wrapped(|ui| {
            for (id, name) in &themes {
                if ui.selectable_label(now == *id, name).clicked() && now != *id {
                    self.settings.theme = id.clone();
                    apply_theme(ui.ctx(), &crate::theme::theme(id));
                    store::save_settings(&self.settings);
                }
            }
        });
        ui.end_row();
    }

    /// The Wallpaper row: Home's background, Oak's forest or a picture from
    /// the wallpapers folder. The button (the one picked, small) opens the
    /// grid to pick another from.
    fn wallpaper_row(&mut self, ui: &mut Ui, t: &Theme) {
        let list = crate::wallpaper::list();
        let now = list.iter().find(|w| w.file == self.settings.wallpaper);
        caption(ui, "Wallpaper", t.ink3);
        let name = now.map_or("Forest", |w| &w.name).to_string();
        let tex = match now {
            Some(w) => crate::wallpaper::thumbnail(ui.ctx(), w),
            None => Some(crate::home::picture(
                ui.ctx(),
                &mut self.pictures,
                "forest-home",
            )),
        };
        let (rect, resp) = ui.allocate_exact_size(vec2(260.0, 40.0), Sense::click());
        let p = ui.painter();
        p.rect_filled(
            rect,
            4.0,
            if resp.hovered() {
                t.tool_hover
            } else {
                t.panel2
            },
        );
        p.rect_stroke(
            rect,
            4.0,
            Stroke::new(1.0, t.line),
            egui::StrokeKind::Inside,
        );
        let thumb = Rect::from_min_size(rect.min + vec2(4.0, 4.0), vec2(57.0, 32.0));
        match &tex {
            Some(tex) => {
                crate::home::paint_cover(p, thumb, tex, Color32::WHITE);
            }
            None => {
                p.rect_filled(thumb, 2.0, t.bg);
            }
        }
        p.text(
            egui::pos2(thumb.right() + 10.0, rect.center().y),
            Align2::LEFT_CENTER,
            name,
            FontId::proportional(13.0),
            t.ink,
        );
        p.text(
            egui::pos2(rect.right() - 10.0, rect.center().y),
            Align2::RIGHT_CENTER,
            "Change",
            FontId::proportional(12.0),
            t.ink3,
        );
        if resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            self.wallpaper_picker = true;
        }
        ui.end_row();
        if self.wallpaper_picker {
            self.wallpaper_picker(ui.ctx(), t, &list);
        }
    }

    /// The wallpapers as a grid, three to a row: the forest, then the
    /// folder's; the one under the pointer plays. A click picks one and
    /// closes it, as do Esc, the X and a click outside.
    fn wallpaper_picker(
        &mut self,
        ctx: &egui::Context,
        t: &Theme,
        list: &[crate::wallpaper::Wallpaper],
    ) {
        const TILE: egui::Vec2 = vec2(224.0, 126.0);
        const GAP: f32 = 12.0;
        let mut pick = None;
        let mut close = false;
        let mut hovered = None;
        let modal = crate::widgets::dialog("wallpaper-picker", t).show(ctx, |ui| {
            ui.set_width(TILE.x * 3.0 + GAP * 2.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Wallpaper").size(16.0).color(t.ink));
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let (x, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                    crate::widgets::draw_x(ui.painter(), x.shrink(7.0), if resp.hovered() { t.ink } else { t.ink3 });
                    close |= resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                    let folder = crate::wallpaper::folder();
                    let tip = format!("PNG, JPEG, GIF or WebP files put in\n{}\nshow here. Animated GIF and WebP play.", folder.display());
                    if ui.button("Open folder").on_hover_text(tip).clicked() {
                        let _ = std::fs::create_dir_all(&folder);
                        let _ = oak_sys::desk::open(&folder);
                    }
                });
            });
            ui.add_space(8.0);
            let max_h = (ctx.content_rect().height() * 0.75 - 60.0).max(TILE.y + 30.0);
            // (The forest's tile first.)
            let rows = (list.len() + 1).div_ceil(3) as f32;
            let full = rows * (TILE.y + 30.0);
            ScrollArea::vertical().id_salt("wallpaper-grid").max_height(max_h).min_scrolled_height(full.min(max_h)).auto_shrink([false, true]).show(ui, |ui| {
                let tiles: Vec<Option<&crate::wallpaper::Wallpaper>> = std::iter::once(None).chain(list.iter().map(Some)).collect();
                for row in tiles.chunks(3) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = GAP;
                        for w in row {
                            let file = w.map_or(String::new(), |w| w.file.clone());
                            let (rect, resp) = ui.allocate_exact_size(TILE + vec2(0.0, 24.0), Sense::click());
                            let pic = Rect::from_min_size(rect.min, TILE);
                            let hover = resp.hovered();
                            if hover && w.is_some() {
                                hovered = Some(file.clone());
                            }
                            let playing = self.wallpaper_hover.as_mut().filter(|p| hover && p.file == file).and_then(|p| p.frame(ui.ctx())).cloned();
                            let tex = playing.or_else(|| match w {
                                Some(w) => crate::wallpaper::thumbnail(ui.ctx(), w),
                                None => Some(crate::home::picture(ui.ctx(), &mut self.pictures, "forest-home")),
                            });
                            let p = ui.painter();
                            match &tex {
                                Some(tex) => {
                                    crate::home::paint_cover(p, pic, tex, Color32::WHITE);
                                }
                                None => {
                                    p.rect_filled(pic, 0.0, t.bg);
                                }
                            }
                            let chosen = self.settings.wallpaper == file;
                            let stroke = if chosen { Stroke::new(2.0, t.accent) } else if hover { Stroke::new(1.0, t.ink3) } else { Stroke::new(1.0, t.line) };
                            p.rect_stroke(pic, 0.0, stroke, egui::StrokeKind::Inside);
                            let name = w.map_or("Forest", |w| &w.name);
                            let label = egui::pos2(pic.left() + 2.0, pic.bottom() + 12.0);
                            p.text(label, Align2::LEFT_CENTER, name, FontId::proportional(12.5), if chosen || hover { t.ink } else { t.ink2 });
                            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                pick = Some(file);
                            }
                        }
                    });
                    ui.add_space(6.0);
                }
            });
        });
        // The one under the pointer plays; the player goes with the pointer.
        match hovered {
            Some(file) if self.wallpaper_hover.as_ref().is_none_or(|p| p.file != file) => {
                self.wallpaper_hover = Some(crate::wallpaper::Player::new(&file))
            }
            None => self.wallpaper_hover = None,
            _ => {}
        }
        if let Some(file) = pick {
            if file != self.settings.wallpaper {
                self.settings.wallpaper = file;
                store::save_settings(&self.settings);
            }
            close = true;
        }
        if close || modal.should_close() {
            self.wallpaper_picker = false;
            self.wallpaper_hover = None;
        }
    }

    /// The OpenRouter models row: how many are built in (named on hover),
    /// the ones added (a click removes one), and Add, which opens the
    /// picker of OpenRouter's list.
    fn or_models_row(&mut self, ui: &mut Ui, t: &Theme) {
        caption(ui, "OpenRouter models", t.ink3);
        let mut remove = None;
        ui.horizontal_wrapped(|ui| {
            let built: Vec<&str> = openrouter::MODELS.iter().map(|m| m.name).collect();
            ui.label(RichText::new(format!("{} built in", built.len())).color(t.ink2)).on_hover_text(built.join("\n"));
            for (i, a) in self.settings.or_models.iter().enumerate() {
                let name = if a.name.is_empty() { &a.id } else { &a.name };
                if ui.button(format!("{name}  ×")).on_hover_text(format!("{}\nClick to remove", a.id)).clicked() {
                    remove = Some(i);
                }
            }
            if ui.button("Add…").on_hover_text("Pick from OpenRouter's models that call tools. Added ones show in the model picker with an OpenRouter key.").clicked() {
                self.or_picker = Some(String::new());
            }
        });
        ui.end_row();
        if let Some(i) = remove {
            self.settings.or_models.remove(i);
            self.or_models_changed(ui.ctx());
        }
        if self.or_picker.is_some() {
            self.or_model_picker(ui.ctx(), t);
        }
    }

    fn or_models_changed(&mut self, ctx: &egui::Context) {
        openrouter::set_added(&self.settings.or_models);
        store::save_settings(&self.settings);
        if openrouter::on() {
            self.fetch_models(ctx);
        }
    }

    /// OpenRouter's models that call tools, searchable by name or id: a
    /// click adds one to the picker, or removes one added. Built-in ones
    /// show as such. Closed by Esc, the X or a click outside.
    fn or_model_picker(&mut self, ctx: &egui::Context, t: &Theme) {
        const ROW: f32 = 40.0;
        let Some(mut query) = self.or_picker.take() else {
            return;
        };
        let cat = openrouter::catalog(ctx);
        let words: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(String::from)
            .collect();
        let shown: Vec<&openrouter::Listed> = cat
            .list
            .iter()
            .filter(|l| {
                let hay = format!("{} {}", l.added.name, l.added.id).to_lowercase();
                words.iter().all(|w| hay.contains(w.as_str()))
            })
            .collect();
        let mut close = false;
        let mut toggle = None;
        let modal = crate::widgets::dialog("or-model-picker", t).show(ctx, |ui| {
            ui.set_width(600.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("OpenRouter models").size(16.0).color(t.ink));
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let (x, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                    crate::widgets::draw_x(
                        ui.painter(),
                        x.shrink(7.0),
                        if resp.hovered() { t.ink } else { t.ink3 },
                    );
                    close |= resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked();
                    if cat.loading {
                        ui.add(egui::Spinner::new().size(12.0).color(t.ink3));
                    }
                });
            });
            ui.add_space(8.0);
            let edit = TextEdit::singleline(&mut query)
                .id(Id::unique("or-model-search"))
                .hint_text("Search")
                .desired_width(f32::INFINITY);
            let field = crate::text_menu::add(ui, edit);
            if !field.has_focus() && ui.memory(|m| m.focused().is_none()) {
                field.request_focus();
            }
            ui.add_space(6.0);
            if let Some(e) = &cat.error {
                crate::widgets::error_note(
                    ui,
                    t,
                    &format!("Couldn't load OpenRouter's models: {e}"),
                );
            } else if cat.list.is_empty() {
                caption(ui, "Loading…", t.ink3);
            } else if shown.is_empty() {
                caption(ui, "No matches", t.ink3);
            }
            let max_h = (ctx.content_rect().height() * 0.7 - 90.0).max(ROW * 4.0);
            let full = shown.len() as f32 * ROW;
            ScrollArea::vertical()
                .id_salt("or-model-list")
                .max_height(max_h)
                .min_scrolled_height(full.min(max_h))
                .auto_shrink([false, true])
                .show_rows(ui, ROW, shown.len(), |ui, range| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for l in &shown[range] {
                        let a = &l.added;
                        let built = openrouter::MODELS.iter().any(|m| m.id == a.id);
                        let added = self.settings.or_models.iter().any(|m| m.id == a.id);
                        let (rect, resp) = ui.allocate_exact_size(
                            vec2(ui.available_width(), ROW),
                            if built {
                                Sense::hover()
                            } else {
                                Sense::click()
                            },
                        );
                        let hover = resp.hovered() && !built;
                        let p = ui.painter();
                        if hover {
                            p.rect_filled(rect, 3.0, t.tool_hover);
                        }
                        let right = rect.right() - 10.0;
                        let (status, color) = match (built, added) {
                            (true, _) => ("Built in", t.ink3),
                            (_, true) => ("Added", t.accent),
                            _ => ("", t.ink3),
                        };
                        p.text(
                            egui::pos2(right, rect.center().y),
                            Align2::RIGHT_CENTER,
                            status,
                            FontId::proportional(12.0),
                            color,
                        );
                        let price = if a.free {
                            "free".to_string()
                        } else {
                            format!("${} / ${} per M", per_m(l.price.0), per_m(l.price.1))
                        };
                        let facts = format!(
                            "{price}, {} context{}",
                            crate::rolling::fmt_tokens(a.context / 1000 * 1000).replace(".0k", "k"),
                            if a.reasoning { "" } else { ", no thinking" }
                        );
                        let facts_x = right - 70.0;
                        p.text(
                            egui::pos2(facts_x, rect.center().y),
                            Align2::RIGHT_CENTER,
                            facts,
                            FontId::proportional(11.5),
                            t.ink3,
                        );
                        let w = (facts_x - rect.left() - 190.0).max(120.0);
                        let name = clip_width(ui, &a.name, &FontId::proportional(13.0), w);
                        let id = clip_width(ui, &a.id, &FontId::proportional(11.0), w);
                        let p = ui.painter();
                        p.text(
                            egui::pos2(rect.left() + 8.0, rect.top() + 13.0),
                            Align2::LEFT_CENTER,
                            name,
                            FontId::proportional(13.0),
                            if added || hover { t.ink } else { t.ink2 },
                        );
                        p.text(
                            egui::pos2(rect.left() + 8.0, rect.top() + 29.0),
                            Align2::LEFT_CENTER,
                            id,
                            FontId::proportional(11.0),
                            t.ink3,
                        );
                        if !built
                            && resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(if added { "Remove" } else { "Add" })
                                .clicked()
                        {
                            toggle = Some(a.clone());
                        }
                    }
                });
        });
        if let Some(a) = toggle {
            match self.settings.or_models.iter().position(|m| m.id == a.id) {
                Some(i) => drop(self.settings.or_models.remove(i)),
                None => self.settings.or_models.push(a),
            }
            self.or_models_changed(ctx);
        }
        if !close && !modal.should_close() {
            self.or_picker = Some(query);
        }
    }

    /// The Font row: IBM Plex Sans, and those plugins add (one is fetched
    /// when picked the first time, with the download's progress or error).
    fn font_row(&mut self, ui: &mut Ui, t: &Theme) {
        let faces = markdown::faces();
        if faces.len() < 2 {
            return;
        }
        let job = self.font_job.lock().unwrap().clone();
        let now = if faces.iter().any(|(id, _)| *id == self.settings.font) {
            self.settings.font.clone()
        } else {
            markdown::PLEX.to_string()
        };
        caption(ui, "Font", t.ink3);
        line(ui, |ui| {
            for (id, name) in &faces {
                if ui.selectable_label(now == *id, name).clicked() && now != *id {
                    self.settings.font = id.clone();
                    store::save_settings(&self.settings);
                    if !markdown::install_face(ui.ctx(), id) {
                        download_font(ui.ctx(), &self.font_job, id);
                    }
                }
            }
            if job.busy {
                ui.add(egui::Spinner::new().size(12.0).color(t.ink3));
                caption(ui, "downloading the font…", t.ink3);
            } else if let Some(e) = &job.error {
                caption(ui, e, t.error);
            }
        });
        ui.end_row();
    }

    /// The Scratchpads row: their size, the clear's progress while one runs,
    /// and how long idle before one is cleared.
    fn scratch_row(&mut self, ui: &mut Ui, t: &Theme) {
        let scan = crate::scratch::scan(Duration::from_secs(15), ui.ctx());
        if let Some(st) = crate::scratch::clearing() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            let pct = st.percent().unwrap_or(100);
            let size_of = |n: u64| if n == 0 { "0 B".to_string() } else { crate::scratch::fmt_bytes(n) };
            let mut text = format!("Clearing… {pct}%");
            if st.total_bytes > 0 {
                text.push_str(&format!(" ({} of {}", size_of(st.done_bytes), size_of(st.total_bytes)));
                if st.total_files > 0 {
                    text.push_str(&format!(", {} of {} files", st.done_files, st.total_files));
                }
                text.push(')');
            } else if st.total_files > 0 {
                text.push_str(&format!(" ({} of {} files)", st.done_files, st.total_files));
            } else if st.total_pads > 1 {
                text.push_str(&format!(" ({} of {} folders)", st.done_pads, st.total_pads));
            }
            let base = std::path::Path::new(&st.current)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            if !base.is_empty() {
                text.push_str(&format!(" in {base}"));
            }
            let tip = if st.current.is_empty() {
                "Clearing idle scratchpads in the background.".to_string()
            } else {
                format!("Clearing {} in the background.", st.current)
            };
            ui.add(egui::Label::new(RichText::new(text).color(t.ink2)).truncate()).on_hover_text(tip);
            ui.add(egui::Spinner::new().size(12.0).color(t.ink3));
        } else {
            let size = match scan.at {
                Some(_) => {
                    let n = scan.pads.len();
                    format!(
                        "{} in {n} folder{}",
                        crate::scratch::fmt_bytes(scan.bytes()),
                        crate::plural(n)
                    )
                }
                None => "measuring…".to_string(),
            };
            ui.label(RichText::new(size).color(t.ink2)).on_hover_text(
                "Every session's .oak/tmp/tempN folder, in the working folders of all conversations.",
            );
        }
        ui.add_space(12.0);
        caption(ui, "Clear when idle for", t.ink3);
        let before = self.settings.scratch_clear;
        let shown = crate::scratch::AGES
            .iter()
            .find(|a| a.0 == before)
            .map_or("Never", |a| a.1);
        egui::ComboBox::from_id_salt("scratch-clear").selected_text(shown).show_ui(ui, |ui| {
            for (age, label) in crate::scratch::AGES {
                ui.selectable_value(&mut self.settings.scratch_clear, age, label);
            }
        })
        .response
        .on_hover_text("Empties a session's scratchpad once neither the session nor its files changed for this long. Sessions at work or with running tasks are skipped.");
        if before != self.settings.scratch_clear {
            crate::scratch::set_auto(self.settings.scratch_clear);
            store::save_settings(&self.settings);
        }
    }

    /// Signing in to Codex from Home: the box for the address the browser
    /// ends at (when nothing listened for it), the size of an account box.
    /// True once signed in.
    pub(crate) fn codex_add_box(&mut self, ui: &mut Ui, t: &Theme, w: f32) -> bool {
        let Some(login) = self.codex_login.take() else {
            return false;
        };
        let (mut done, mut keep) = (false, true);
        match codex::login_result(&login) {
            Some(Ok(())) => done = true,
            Some(Err(e)) => self.codex_error = Some(e),
            // The browser comes back on another thread: look again soon.
            None => ui.ctx().request_repaint_after(Duration::from_millis(300)),
        }
        if !done {
            let (mut add, mut cancel) = (false, false);
            side_box(ui, t, w, |ui| {
                sign_in_heading(ui, t, "Add Codex account", &login.url);
                let edit = TextEdit::singleline(&mut self.codex_paste)
                    .id(Id::unique("add-codex-address"))
                    .hint_text("Callback URL");
                (add, cancel) = add_field(ui, t, edit, None, self.codex_error.as_ref(), |ui| {
                    if login.listening {
                        caption(ui, crate::widgets::sign_in_hint(self.sign_in_copied), t.ink3);
                    } else {
                        ui.label(RichText::new("Paste the callback URL after sign-in.").small().color(t.ink3))
                            .on_hover_text("localhost:1455 is unavailable. Copy the callback URL even if the page fails to load.");
                    }
                });
            });
            if cancel {
                keep = false;
            } else if add && !self.codex_paste.trim().is_empty() {
                match codex::finish_login(&login, &self.codex_paste) {
                    Ok(()) => done = true,
                    Err(e) => self.codex_error = Some(e),
                }
            }
        }
        if done || !keep {
            self.codex_paste.clear();
            self.codex_error = None;
        } else {
            self.codex_login = Some(login);
        }
        done
    }

    /// Signing in to Antigravity from Home: listens on localhost:51121, with a
    /// field for pasting the callback URL if the browser cannot reach it.
    /// True once signed in.
    pub(crate) fn antigravity_add_box(&mut self, ui: &mut Ui, t: &Theme, w: f32) -> bool {
        let Some(login) = self.antigravity_login.take() else {
            return false;
        };
        let (mut done, mut keep) = (false, true);
        match antigravity::login_result(&login) {
            Some(Ok(())) => done = true,
            Some(Err(e)) => self.antigravity_error = Some(e),
            None => ui.ctx().request_repaint_after(Duration::from_millis(300)),
        }
        if !done {
            let (mut add, mut cancel) = (false, false);
            side_box(ui, t, w, |ui| {
                sign_in_heading(ui, t, "Add Antigravity account", &login.url);
                let edit = TextEdit::singleline(&mut self.antigravity_paste)
                    .id(Id::unique("add-antigravity-address"))
                    .hint_text("Callback URL");
                (add, cancel) = add_field(
                    ui,
                    t,
                    edit,
                    None,
                    self.antigravity_error.as_ref(),
                    |ui| {
                        if login.listening {
                            caption(ui, crate::widgets::sign_in_hint(self.sign_in_copied), t.ink3);
                        } else {
                            ui.label(RichText::new("Paste the callback URL after sign-in.").small().color(t.ink3))
                            .on_hover_text("localhost:51121 is unavailable. Copy the callback URL even if the page fails to load.");
                        }
                    },
                );
            });
            if cancel {
                keep = false;
            } else if add && !self.antigravity_paste.trim().is_empty() {
                match antigravity::finish_login(&login, &self.antigravity_paste) {
                    Ok(()) => done = true,
                    Err(e) => self.antigravity_error = Some(e),
                }
            }
        }
        if done || !keep {
            self.antigravity_paste.clear();
            self.antigravity_error = None;
        } else {
            self.antigravity_login = Some(login);
        }
        done
    }

    /// Adding the user's own llama.cpp server from Home, or changing the
    /// one added (`LocalForm::edit`): its address (the launcher's
    /// `--port`), and optionally a name for its model and a cap on its
    /// context (empty: what the server says). True once saved.
    pub(crate) fn local_add_box(&mut self, ui: &mut Ui, t: &Theme, w: f32) -> bool {
        let (mut add, mut cancel, mut enter) = (false, false, false);
        let f = &mut self.local_form;
        let known = crate::local::server().filter(|_| f.editing);
        side_box(ui, t, w, |ui| {
            caption(ui, if f.editing { "Edit local llama.cpp server" } else { "Add local llama.cpp server" }, t.ink2);
            fn small(edit: TextEdit<'_>) -> TextEdit<'_> {
                edit.font(egui::TextStyle::Small).margin(egui::Margin::symmetric(4, 2)).desired_width(f32::INFINITY)
            }
            let url = crate::text_menu::add(ui, small(TextEdit::singleline(&mut f.url).id(Id::unique("add-local-url")).hint_text(crate::local::DEFAULT_URL)));
            enter |= crate::widgets::left_with(ui, &url, egui::Key::Enter);
            // The hints say what is used when the field is left empty.
            let auto_name = known.as_ref().map_or("Name (from the server)".to_string(), |s| {
                format!("Name ({}, from the server)", crate::local::Server { name: String::new(), ..s.clone() }.display_name())
            });
            let name = crate::text_menu::add(ui, small(TextEdit::singleline(&mut f.name).id(Id::unique("add-local-name")).hint_text(auto_name)));
            enter |= crate::widgets::left_with(ui, &name, egui::Key::Enter);
            let auto_ctx = match known.as_ref().map(|s| s.context) {
                Some(n) if n > 0 => format!("Context ({}, the server's)", crate::local::context_text(n)),
                _ => "Context (the server's, e.g. 64k)".to_string(),
            };
            let edit = TextEdit::singleline(&mut f.context).id(Id::unique("add-local-context")).hint_text(auto_ctx);
            let label = if f.editing { "Save" } else { "Add" };
            (add, cancel) = crate::widgets::labeled_add_field(ui, t, edit, None, f.error.as_ref(), |ui| {
                caption(ui, "Empty fields: what the server says when it runs.", t.ink3);
            }, label);
        });
        let add = (add || enter) && !cancel;
        let mut done = false;
        if add {
            match crate::local::parse_context(&f.context) {
                Ok(limit) => {
                    crate::local::add(&f.url, &f.name, limit);
                    done = true;
                }
                Err(e) => f.error = Some(e),
            }
        }
        if cancel || done {
            self.adding_local = false;
            self.local_form = LocalForm::default();
        }
        done
    }

    /// Adding the OpenRouter key from Home, in a box the size of an
    /// account box. True once added.
    pub(crate) fn openrouter_add_box(&mut self, ui: &mut Ui, t: &Theme, w: f32) -> bool {
        key_add_box(
            ui,
            t,
            w,
            ("Add OpenRouter key", "add-openrouter-key", "sk-or-v1-…"),
            || "openrouter.ai/keys".to_string(),
            &mut self.adding_openrouter,
            openrouter::set_key,
        )
    }

    /// Adding the NodeClub key from Home, as the OpenRouter one: checked
    /// with NodeClub, then kept on the vault when connected to
    /// one (for every OAK), else on this machine. True once added.
    pub(crate) fn nodeclub_add_box(&mut self, ui: &mut Ui, t: &Theme, w: f32) -> bool {
        key_add_box(
            ui,
            t,
            w,
            ("Add NodeClub key", "add-nodeclub-key", "sk-…"),
            || {
                let to = if api::signing_in_remotely() {
                    format!("kept on {}", api::vault_name())
                } else {
                    "kept on this machine".to_string()
                };
                format!("api.nodeclub.ai, {to}")
            },
            &mut self.adding_nodeclub,
            crate::nodeclub::set_key,
        )
    }

    /// Adding a Muse Code key (a Meta Model API key) from Home, as the
    /// NodeClub one: checked with the API (its model list), then kept on
    /// the vault when connected to one (for every OAK), else on this
    /// machine. True once added.
    pub(crate) fn musecode_add_box(&mut self, ui: &mut Ui, t: &Theme, w: f32) -> bool {
        key_add_box(
            ui,
            t,
            w,
            ("Add Muse Code key", "add-musecode-key", "LLM_…"),
            || {
                let to = if api::signing_in_remotely() {
                    format!("kept on {}", api::vault_name())
                } else {
                    "kept on this machine".to_string()
                };
                format!("A Meta Model API key from dev.meta.ai, {to}")
            },
            &mut self.adding_musecode,
            crate::musecode::set_key,
        )
    }

    /// Adding an AI Studio key from Home, as the NodeClub one. True once
    /// added.
    pub(crate) fn aistudio_add_box(&mut self, ui: &mut Ui, t: &Theme, w: f32) -> bool {
        key_add_box(
            ui,
            t,
            w,
            ("Add AI Studio key", "add-aistudio-key", "AIza…"),
            || {
                let to = if api::signing_in_remotely() { format!("kept on {}", api::vault_name()) } else { "kept on this machine".to_string() };
                format!("aistudio.google.com/api-keys, free without billing on its project, {to}")
            },
            &mut self.adding_aistudio,
            crate::aistudio::set_key,
        )
    }

    /// Adding a Refuseless key from Home, as the NodeClub one: checked with
    /// Refuseless (its credits), then kept on the vault when connected to
    /// one (for every OAK), else on this machine. True once added.
    pub(crate) fn refuseless_add_box(&mut self, ui: &mut Ui, t: &Theme, w: f32) -> bool {
        key_add_box(
            ui,
            t,
            w,
            ("Add Refuseless key", "add-refuseless-key", "abl_…"),
            || {
                let to = if api::signing_in_remotely() {
                    format!("kept on {}", api::vault_name())
                } else {
                    "kept on this machine".to_string()
                };
                format!("refuseless.com, {to}")
            },
            &mut self.adding_refuseless,
            crate::refuseless::set_key,
        )
    }
}

/// A key being added from Home: its box is open, the key typed, and why
/// saving it failed.
#[derive(Default)]
pub(crate) struct KeyForm {
    pub(crate) open: bool,
    key: String,
    error: Option<String>,
}

/// The local server's box on Home: what is typed, whether it changes the
/// server added rather than adding one, and why saving failed.
#[derive(Default)]
pub(crate) struct LocalForm {
    url: String,
    name: String,
    context: String,
    editing: bool,
    error: Option<String>,
}

impl LocalForm {
    /// The box filled in with the server added, to change it.
    pub(crate) fn edit(s: &crate::local::Server) -> Self {
        let context = if s.context_limit > 0 { crate::local::context_text(s.context_limit) } else { String::new() };
        LocalForm { url: s.url.clone(), name: s.name.clone(), context, editing: true, error: None }
    }
}

/// The OpenRouter, NodeClub, Refuseless and Muse Code key boxes from Home: a caption, the key in a
/// password field, a line (its error, or `note`), and Add and Cancel.
/// The key goes to `set_key`; on success, the form closes. True once added.
fn key_add_box(
    ui: &mut Ui,
    t: &Theme,
    w: f32,
    (title, id, hint): (&str, &str, &str),
    note: impl Fn() -> String,
    form: &mut KeyForm,
    set_key: fn(&str) -> Result<(), String>,
) -> bool {
    let KeyForm {
        open: adding,
        key,
        error,
    } = form;
    let (mut add, mut cancel) = (false, false);
    side_box(ui, t, w, |ui| {
        caption(ui, title, t.ink2);
        let edit = TextEdit::singleline(key).id(Id::unique(id)).hint_text(hint);
        (add, cancel) = add_field(ui, t, edit, Some(id), error.as_ref(), |ui| {
            caption(ui, &note(), t.ink3);
        });
    });
    let mut done = false;
    if cancel {
        *adding = false;
    } else if add && !key.trim().is_empty() {
        match set_key(key) {
            Ok(()) => {
                done = true;
                *adding = false;
            }
            Err(e) => *error = Some(e),
        }
    }
    if !*adding {
        ui.data_mut(|d| d.remove_temp::<bool>(crate::widgets::secret_key(id)));
        key.clear();
        *error = None;
    }
    done
}

/// Fetching a plugin's font.
#[derive(Clone, Default)]
pub(crate) struct FontJob {
    busy: bool,
    error: Option<String>,
    /// Fetched: install the chosen font again.
    pub(crate) reinstall: bool,
}

/// Fetches the plugin font `face` in the background; the next frame
/// installs it if it is still the chosen font.
pub(crate) fn download_font(ctx: &egui::Context, job: &Arc<Mutex<FontJob>>, face: &str) {
    let Some(font) = crate::plugins::parts().fonts.iter().find(|f| face != markdown::PLEX && face != markdown::NIPHRA && f.id() == face) else {
        return;
    };
    let mut j = job.lock().unwrap();
    if j.busy {
        return;
    }
    j.busy = true;
    j.error = None;
    drop(j);
    let (job, ctx) = (job.clone(), ctx.clone());
    std::thread::spawn(move || {
        let r = font.fetch();
        let mut j = job.lock().unwrap();
        j.busy = false;
        j.error = r.err();
        j.reinstall = j.error.is_none();
        ctx.request_repaint();
    });
}

/// How a connection is: working, failing, or not set up.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Conn {
    Ok,
    Failing,
    Off,
}

/// Where an account's login is kept: shared in the vault, on this machine,
/// or nowhere special.
fn kept_note(remote: bool) -> &'static str {
    if remote {
        " (shared)"
    } else if api::vault_on() {
        " (on this machine)"
    } else {
        ""
    }
}

/// "Signed in" with `who`'s non-empty parts (email, plan), then where the
/// account is kept.
fn signed_in_line(who: &[&str], remote: bool) -> String {
    let who: Vec<&str> = who.iter().copied().filter(|s| !s.is_empty()).collect();
    format!(
        "{}{}",
        if who.is_empty() {
            "Signed in".to_string()
        } else {
            who.join(", ")
        },
        kept_note(remote)
    )
}

/// The connections Settings lists: Claude, Codex, Antigravity, OpenRouter, Muse Code,
/// NodeClub, Freebuff, Refuseless and the local llama.cpp server, how each is, and what its dot's
/// hover says.
fn connections() -> [(&'static str, Conn, String); 9] {
    let accounts = api::accounts();
    let claude = if accounts.is_empty() {
        (Conn::Off, "No Claude account: add one on Home.".to_string())
    } else if let Some(e) = accounts
        .iter()
        .all(|a| a.error.is_some() && a.limits.is_empty())
        .then(|| accounts[0].error.clone().unwrap_or_default())
    {
        (Conn::Failing, e)
    } else {
        let n = accounts.len();
        (Conn::Ok, format!("{n} account{}", crate::plural(n)))
    };
    let codex = match codex::account() {
        None => (Conn::Off, "No Codex account: add one on Home.".to_string()),
        Some(a) => match a.error.filter(|_| a.limits.is_empty()) {
            Some(e) => (Conn::Failing, e),
            None => (Conn::Ok, signed_in_line(&[a.email.as_str(), a.plan.as_str()], codex::remote())),
        },
    };
    let agy = match antigravity::account() {
        None => (
            Conn::Off,
            "No Antigravity account: add one on Home.".to_string(),
        ),
        Some(a) => match a.error.filter(|_| a.limits.is_empty()) {
            Some(e) => (Conn::Failing, e),
            None => (Conn::Ok, signed_in_line(&[a.email.as_str(), a.plan.as_str()], antigravity::remote())),
        },
    };
    let router = match openrouter::account() {
        None => (Conn::Off, "No OpenRouter key: add one on Home.".to_string()),
        Some(a) => match a.error {
            Some(e) => (Conn::Failing, e),
            None => (
                Conn::Ok,
                format!(
                    "{}{}",
                    if a.label.is_empty() { "API key".to_string() } else { a.label.clone() },
                    kept_note(a.remote)
                ),
            ),
        },
    };
    let nodeclub = match crate::nodeclub::account() {
        None => (Conn::Off, "No NodeClub key: add one on Home.".to_string()),
        Some(a) => match a.error {
            Some(e) => (Conn::Failing, e),
            None => (
                Conn::Ok,
                format!("{}{}", crate::composer::keys_label(&a.label), kept_note(a.remote)),
            ),
        },
    };
    let refuseless = match crate::refuseless::account() {
        None => (Conn::Off, "No Refuseless key: add one on Home.".to_string()),
        Some(a) => match a.error {
            Some(e) => (Conn::Failing, e),
            None => (
                Conn::Ok,
                format!("{}{}", crate::composer::keys_label(&a.label), kept_note(a.remote)),
            ),
        },
    };
    let muse = match crate::musecode::account() {
        None => (Conn::Off, "No Muse Code key: add one on Home.".to_string()),
        Some(a) => match a.error {
            Some(e) => (Conn::Failing, e),
            None => (
                Conn::Ok,
                format!("{}{}", crate::composer::keys_label(&a.label), kept_note(a.remote)),
            ),
        },
    };
    let freebuff = match freebuff::account() {
        None => (
            Conn::Off,
            "No Freebuff account: add one on Home.".to_string(),
        ),
        Some((email, _)) => match freebuff::error() {
            Some(e) => (Conn::Failing, e),
            None => (
                Conn::Ok,
                if email.is_empty() {
                    "Signed in".to_string()
                } else {
                    email
                },
            ),
        },
    };
    // Its server is the user's to start: what is known here is that one was
    // added, and where it is.
    let llama = match local::server() {
        None => (
            Conn::Off,
            "No local llama.cpp server: add one on Home.".to_string(),
        ),
        Some(s) => (
            Conn::Ok,
            format!(
                "{}, {} context, {}",
                s.display_name(),
                local::context_text(s.window()),
                s.url
            ),
        ),
    };
    [
        ("Claude", claude.0, claude.1),
        ("Codex", codex.0, codex.1),
        ("Antigravity", agy.0, agy.1),
        ("OpenRouter", router.0, router.1),
        ("Muse Code", muse.0, muse.1),
        ("NodeClub", nodeclub.0, nodeclub.1),
        ("Freebuff", freebuff.0, freebuff.1),
        ("Refuseless", refuseless.0, refuseless.1),
        ("Local", llama.0, llama.1),
    ]
}

/// The zoom factors Oak takes, as egui's own Ctrl+Plus and Ctrl+Minus.
const ZOOM_RANGE: std::ops::RangeInclusive<f32> = 0.2..=5.0;

/// What egui zooms by at 100%. Oak's sizes are a desktop's; Android's text
/// and buttons, read in the hand and pressed with a finger, are larger.
const FULL_ZOOM: f32 = if cfg!(target_os = "android") { 1.2 } else { 1.0 };

/// Zooms the interface to `z` (1: 100%).
pub(crate) fn set_zoom(ctx: &egui::Context, z: f32) {
    ctx.set_zoom_factor(saved_zoom(z) * FULL_ZOOM);
}

/// A saved zoom factor made safe to apply: within `ZOOM_RANGE`, 100% when
/// it is no number.
fn saved_zoom(z: f32) -> f32 {
    if z.is_finite() {
        z.clamp(*ZOOM_RANGE.start(), *ZOOM_RANGE.end())
    } else {
        1.0
    }
}

#[oak_macros::by_module]
impl App {
    /// Keeps the interface's zoom in settings.json: egui changes it itself
    /// (Ctrl+Plus, Ctrl+=, Ctrl+Minus, Ctrl+0, at the end of a frame) and the
    /// Settings row asks for it, so each frame saves what is new since the
    /// last one.
    pub(crate) fn sync_zoom(&mut self, ctx: &egui::Context) {
        let z = ctx.zoom_factor() / FULL_ZOOM;
        if z != self.settings.zoom {
            self.settings.zoom = z;
            store::save_settings(&self.settings);
        }
    }
}

/// The Zoom row: smaller, the zoom, larger and back to 100%, with the
/// keyboard shortcuts on hover.
fn zoom_row(ui: &mut Ui, zoom: f32) {
    let ctx = ui.ctx().clone();
    let shortcut = |s: &egui::KeyboardShortcut| ctx.format_shortcut(s);
    use egui::gui_zoom::kb_shortcuts as kb;
    ui.horizontal(|ui| {
        let out = ui.add_enabled(
            zoom > *ZOOM_RANGE.start() + 0.01,
            egui::Button::new("−").min_size(vec2(26.0, 0.0)),
        );
        if out
            .on_hover_text(format!("Zoom out ({})", shortcut(&kb::ZOOM_OUT)))
            .clicked()
        {
            egui::gui_zoom::zoom_out(&ctx);
        }
        let percent = format!("{:.0}%", zoom * 100.0);
        ui.add_sized(
            vec2(44.0, ui.spacing().interact_size.y),
            egui::Label::new(percent),
        );
        let into = ui.add_enabled(
            zoom < *ZOOM_RANGE.end() - 0.01,
            egui::Button::new("+").min_size(vec2(26.0, 0.0)),
        );
        if into
            .on_hover_text(format!("Zoom in ({})", shortcut(&kb::ZOOM_IN)))
            .clicked()
        {
            egui::gui_zoom::zoom_in(&ctx);
        }
        let reset = ui.add_enabled(zoom != 1.0, egui::Button::new("Reset"));
        if reset
            .on_hover_text(format!("100% ({})", shortcut(&kb::ZOOM_RESET)))
            .clicked()
        {
            set_zoom(&ctx, 1.0);
        }
    });
}

/// A row's values side by side, on as many lines as a phone's window needs.
/// (One too wide would widen the page, and every row after it.)
fn line<R>(ui: &mut Ui, show: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    if crate::look::narrow() { ui.horizontal_wrapped(show) } else { ui.horizontal(show) }
}

/// One setting's caption and its options in a row (`tip` on the row), in
/// the settings grid. True when another was picked.
fn option_row<T: PartialEq + Clone>(
    ui: &mut Ui,
    t: &Theme,
    label: &str,
    value: &mut T,
    choices: impl IntoIterator<Item = (T, &'static str)>,
    tip: Option<&str>,
) -> bool {
    caption(ui, label, t.ink3);
    let before = value.clone();
    let show = |ui: &mut Ui| {
        for (v, label) in choices {
            ui.selectable_value(value, v, label);
        }
    };
    let r = line(ui, show);
    if let Some(tip) = tip {
        r.response.on_hover_text(tip);
    }
    ui.end_row();
    before != *value
}

/// Dollars per million tokens, as short as it reads: "0.1", "0.035", "15".
fn per_m(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A switch's choices.
const OFF_ON: [(bool, &str); 2] = [(false, "Off"), (true, "On")];

/// A dot (green: working, red: failing, grey: not set up) and a name.
fn status_dot(ui: &mut Ui, t: &Theme, name: &str, state: Conn) -> egui::Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
        let color = match state {
            Conn::Ok => hex(0x5fb36b),
            Conn::Failing => t.error,
            Conn::Off => t.ink4,
        };
        ui.painter().circle_filled(r.center(), 4.0, color);
        ui.label(RichText::new(name).color(if state == Conn::Off { t.ink3 } else { t.ink }));
    })
    .response
}
