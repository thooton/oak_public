//! The Workbench look's sidebar (`workbench.rs`): Home, Conversations and
//! Plugins, the conversations (the latest first with their folder under
//! them, or in the folders the user made), the plugins' rows (such as a music player's), and
//! at the foot Settings, a slot for a plugin inbox, and an update when there is one.

use super::*;
use crate::home::ChatRow;
use crate::widgets::state_dot;
use crate::workbench::{self as wb, Place};

const PAD: f32 = 8.0;
const NAV_H: f32 = 32.0;
const ROW_H: f32 = 46.0;
const SHORT_H: f32 = 28.0;
const FOOT_H: f32 = 44.0;
const FOOT_CELL: f32 = 32.0;
const FOOT_GAP: f32 = 4.0;

fn foot_cell(side_right: f32, bottom: f32, i: usize) -> Rect {
    let right = side_right - PAD - i as f32 * (FOOT_CELL + FOOT_GAP);
    let center = egui::pos2(right - FOOT_CELL / 2.0, bottom - FOOT_H / 2.0);
    Rect::from_center_size(center, vec2(FOOT_CELL, NAV_H))
}

/// A line of the list.
enum Line {
    /// A conversation (its place in `Seen::rows`), with its folder under it
    /// or, in one of the user's folders, without.
    Chat(usize, bool),
    /// One of the user's folders: its place in the settings, and how many
    /// it has.
    Folder(usize, usize),
    /// Makes a folder.
    New,
}

/// The user's folders in their order, each one's conversations under it,
/// the latest first, unless it is shut. With `words` searched for, only
/// what has them: a folder by its name, whole, else its conversations.
fn in_folders(rows: &[ChatRow], folders: &[store::ChatFolder], words: &[String]) -> Vec<Line> {
    let mut out = if words.is_empty() { vec![Line::New] } else { vec![] };
    for (i, f) in folders.iter().enumerate() {
        let name = f.name.to_lowercase();
        let named = words.iter().all(|w| name.contains(w));
        let has: Vec<usize> = (0..rows.len()).filter(|&r| f.chats.contains(&rows[r].id) && (named || home::row_matches(&rows[r], words))).collect();
        if !named && has.is_empty() {
            continue;
        }
        out.push(Line::Folder(i, has.len()));
        if !f.shut || !words.is_empty() {
            out.extend(has.into_iter().map(|r| Line::Chat(r, false)));
        }
    }
    out
}

/// A row that goes somewhere: a place at the top, Settings at the foot.
fn nav_row(ui: &mut Ui, t: &Theme, row: Rect, icon: &str, label: &str, on: bool) -> egui::Response {
    let resp = ui.interact(row, Id::unique(("bench-nav", label)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    if on || resp.hovered() {
        ui.painter().rect_filled(row, 4.0, if on { wb::selected() } else { wb::hover() });
    }
    let ink = if on || resp.hovered() { t.ink } else { t.ink2 };
    wb::icon(ui.painter(), egui::pos2(row.left() + 22.0, row.center().y), icon, 14.0, if on { t.accent } else { ink });
    wb::text(ui, egui::pos2(row.left() + 42.0, row.center().y), label, 15.0, row.width() - 46.0, ink);
    resp
}

impl App {
    pub(crate) fn bench_side_width(&self, width: f32) -> f32 {
        self.settings.side_width.clamp(190.0, (width * 0.4).max(190.0))
    }

    /// Width of the footer's plugin band including the row's hover padding.
    /// The title bar gives a transplanted row the same width when it fits.
    pub(crate) fn bench_side_plugin_width(&self, width: f32) -> f32 {
        self.bench_side_width(width) - 2.0 * PAD
    }

    /// The footer's plugin slot is known before frame hooks run. `area` is
    /// the window below its title bar, the same area the sidebar receives.
    pub(crate) fn bench_inbox_slot(&self, area: Rect) -> Rect {
        if self.settings.top_bar {
            return crate::workbench_top::inbox_slot(area);
        }
        if !self.settings.side_shown() {
            return Rect::ZERO;
        }
        foot_cell(area.left() + self.bench_side_width(area.width()), area.bottom(), 1)
    }

    pub(crate) fn bench_side(&mut self, ui: &mut Ui, t: &Theme) {
        let r = ui.max_rect();
        let mut y = r.top() + 8.0;
        for (icon, label, tip, place) in wb::PLACES {
            let row = Rect::from_min_size(egui::pos2(r.left() + PAD, y), vec2(r.width() - 2.0 * PAD, NAV_H));
            if nav_row(ui, t, row, icon, label, self.place_shown(&place)).on_hover_text(tip).clicked() {
                self.show_place(ui, place);
            }
            y += NAV_H;
        }
        y += 12.0;
        let folders = self.settings.side_folders;
        if let Some(i) = wb::words(ui, t, egui::pos2(r.left() + 20.0, y), "bench-lists", &["Recent", "Folders"], folders as usize) {
            self.settings.side_folders = i == 1;
            store::save_settings(&self.settings);
        }
        y += 34.0;
        let field = Rect::from_min_max(egui::pos2(r.left() + PAD + 4.0, y), egui::pos2(r.right() - PAD - 4.0, y + 27.0));
        let hint = if self.settings.side_folders { "Search your folders" } else { "Search conversations" };
        let enter = home::search_field_as(ui, t, field, &mut self.bench.side_filter, "bench-side-search", hint);
        y += 33.0;
        // (An update has a row of its own over Settings.)
        let update = if crate::update::status().has_offer() { NAV_H + 4.0 } else { 0.0 };
        let foot = Rect::from_min_max(egui::pos2(r.left(), r.bottom() - FOOT_H - update), r.max);
        // The plugins' rows right above the foot, as tall as they were last
        // drawn.
        let rows_id = Id::unique("bench-corner-h");
        let was = ui.data(|d| d.get_temp::<f32>(rows_id)).unwrap_or(0.0);
        let hooks = &plugins::parts().hooks;
        let x = Rangef::new(r.left() + PAD + 12.0, r.right() - PAD - 12.0);
        let drawn = plugins::composer_corner(ui, self, hooks, x, foot.top() - was - 2.0);
        if (drawn - was).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(rows_id, drawn));
            ui.ctx().request_repaint();
        }
        let list = Rect::from_min_max(egui::pos2(r.left(), y), egui::pos2(r.right() - 1.0, foot.top() - drawn - 8.0));
        self.side_list(ui, t, list, enter);
        self.side_foot(ui, t, foot);
    }

    /// Whether `place` is the one to light: it is shown, or a page under it.
    pub(crate) fn place_shown(&self, place: &Place) -> bool {
        self.page == Page::Home && match (&self.bench.place, place) {
            (Place::Providers | Place::Schedule, Place::Home) | (Place::Under(_), Place::Plugins) => true,
            (a, b) => a == b,
        }
    }

    /// Shows a place whose row or icon was clicked.
    pub(crate) fn show_place(&mut self, ui: &Ui, place: Place) {
        if place == Place::Conversations {
            self.home_list = home::LOCAL_TAB.into();
        }
        if place == Place::Plugins {
            ui.memory_mut(|m| m.request_focus(Id::unique("bench-plugin-search")));
        }
        self.go(place);
    }

    /// Shows Settings, or goes back to where it was opened.
    pub(crate) fn toggle_settings(&mut self) {
        if self.page == Page::Settings {
            self.page = self.settings_from.take().unwrap_or(Page::Home);
        } else {
            self.settings_from = Some(self.page);
            self.page = Page::Settings;
        }
    }

    /// The button that opens a temporary tab, lit while one is shown.
    pub(crate) fn temporary_btn(&mut self, ui: &mut Ui, t: &Theme, r: Rect) {
        let shown = self.page == Page::Chats && self.current_tab().is_some_and(|id| self.is_temporary(id));
        if wb::icon_btn(ui, t, r, "temporary", wb::glyph::CHAT_DASHED, shown, "Temporary tab: its conversation is deleted when you close it") {
            self.open_temporary();
        }
    }

    fn side_foot(&mut self, ui: &mut Ui, t: &Theme, foot: Rect) {
        ui.painter().hline(foot.x_range(), foot.top(), Stroke::new(1.0, t.line));
        // The Settings row leaves room for a plugin inbox and temporary tab.
        let inbox = foot_cell(foot.right(), foot.bottom(), 1);
        let row = Rect::from_min_max(egui::pos2(foot.left() + PAD, inbox.top()), egui::pos2(inbox.left() - FOOT_GAP, inbox.bottom()));
        let temporary = foot_cell(foot.right(), foot.bottom(), 0);
        self.temporary_btn(ui, t, temporary);
        if nav_row(ui, t, row, wb::glyph::SETTINGS, "Settings", self.page == Page::Settings).clicked() {
            self.toggle_settings();
        }
        if foot.height() > FOOT_H + 1.0 {
            home::update_tab(ui, t, Rect::from_min_max(foot.min + vec2(PAD, 5.0), egui::pos2(foot.right() - PAD, row.top() - 1.0)), 0.0);
        }
    }

    /// The conversations, scrolling: a click opens one, a right click has
    /// its menu, and dragged it goes where it is let go
    /// (`workbench_split.rs`). `first`: the first one found is opened.
    fn side_list(&mut self, ui: &mut Ui, t: &Theme, area: Rect, first: bool) {
        let seen = self.seen(ui.ctx());
        // (A subagent is found from the conversation that started it.)
        let shown: Vec<usize> = (0..seen.rows.len()).filter(|&i| seen.rows[i].renamable).collect();
        let words: Vec<String> = self.bench.side_filter.split_whitespace().map(str::to_lowercase).collect();
        let lines: Vec<Line> = if self.settings.side_folders {
            in_folders(&seen.rows, &self.settings.chat_folders, &words)
        } else {
            shown.iter().filter(|&&i| home::row_matches(&seen.rows[i], &words)).map(|&i| Line::Chat(i, true)).collect()
        };
        let current = match (&self.screen, self.page) {
            (Screen::Chat(id), Page::Chats) => Some(id.clone()),
            _ => None,
        };
        let mut open = lines.iter().find_map(|l| if let Line::Chat(i, _) = l { Some(seen.rows[*i].id.clone()) } else { None }).filter(|_| first && !words.is_empty());
        ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical().id_salt("bench-side-list").auto_shrink([false, false]).show_viewport(ui, |ui, view| {
                let h = |l: &Line| if matches!(l, Line::Chat(_, true)) { ROW_H } else { SHORT_H };
                let total: f32 = lines.iter().map(h).sum();
                let top = ui.max_rect().top();
                ui.set_height(total);
                let mut y = 0.0;
                for line in &lines {
                    let row = Rect::from_min_size(egui::pos2(area.left() + PAD, top + y), vec2(area.width() - 2.0 * PAD, h(line)));
                    y += h(line);
                    // Only the rows in view are drawn.
                    if y < view.top() || y - h(line) > view.bottom() {
                        continue;
                    }
                    match line {
                        Line::Folder(i, n) => self.side_folder(ui, t, row, *i, *n),
                        Line::New => {
                            let resp = ui.interact(row, Id::unique("bench-new-folder"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                            if resp.hovered() {
                                ui.painter().rect_filled(row, 4.0, wb::hover());
                            }
                            let ink = if resp.hovered() { t.ink } else { t.ink3 };
                            wb::icon(ui.painter(), egui::pos2(row.left() + 16.0, row.center().y), wb::glyph::ADD, 12.0, ink);
                            wb::text(ui, egui::pos2(row.left() + 28.0, row.center().y), "New folder", 13.5, row.width() - 36.0, ink);
                            if resp.clicked() {
                                self.new_folder(None);
                            }
                        }
                        Line::Chat(i, tall) => {
                            if self.side_row(ui, t, row, &seen.rows[*i], *tall, current.as_deref()) {
                                open = Some(seen.rows[*i].id.clone());
                            }
                        }
                    }
                }
                if lines.is_empty() {
                    let note = if words.is_empty() { "No conversations yet" } else { "Nothing found" };
                    wb::text(ui, egui::pos2(area.left() + 20.0, top + 12.0), note, 13.0, area.width() - 30.0, t.ink4);
                } else if lines.len() == 1 && matches!(lines[0], Line::New) {
                    let note = "Folders are yours to make. Drag a conversation onto one, or right-click it, to add it.";
                    let g = ui.painter().layout(note.into(), FontId::proportional(13.0), t.ink4, area.width() - 40.0);
                    ui.painter().galley(egui::pos2(area.left() + 20.0, top + SHORT_H + 8.0), g, t.ink4);
                }
            });
        });
        if let Some(id) = open {
            self.open(id);
        }
    }

    /// One of the user's folders: a click opens or shuts it, a right click
    /// renames or deletes it. Its name is a field while it is being named.
    fn side_folder(&mut self, ui: &mut Ui, t: &Theme, row: Rect, i: usize, n: usize) {
        let Some(f) = self.settings.chat_folders.get(i).cloned() else { return };
        if let Some((_, name, focus)) = self.bench.naming.as_mut().filter(|x| x.0 == i) {
            let id = Id::unique("bench-folder-name");
            let field = Rect::from_min_max(egui::pos2(row.left() + 22.0, row.top() + 2.0), egui::pos2(row.right() - 4.0, row.bottom() - 2.0));
            let resp = crate::text_menu::put(ui, field, TextEdit::singleline(name).id(id).font(FontId::proportional(13.0)).char_limit(60).margin(Margin::symmetric(6, 3)));
            if std::mem::take(focus) {
                // Its name whole, to type over.
                let mut state = egui::text_edit::TextEditState::default();
                state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(name.chars().count()))));
                state.store(ui.ctx(), id);
                resp.request_focus();
            } else if resp.lost_focus() {
                let name = crate::look::one_line(name.trim());
                self.bench.naming = None;
                if !name.is_empty() && !crate::widgets::left_with(ui, &resp, Key::Escape) {
                    self.settings.chat_folders[i].name = name;
                    store::save_settings(&self.settings);
                }
            }
            return;
        }
        let resp = ui.interact(row, Id::unique(("bench-folder", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let held = self.carried(ui, row).filter(|_| ui.clip_rect().contains(row.center()));
        if resp.hovered() || held.is_some() {
            ui.painter().rect_filled(row, 4.0, wb::hover());
        }
        // A conversation held over it goes in it.
        if let Some((id, _, let_go)) = held {
            ui.painter().rect_stroke(row, 4.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
            if let_go && !f.chats.contains(&id) {
                self.put_in_folder(&id, Some(i));
            }
        }
        let ink = if resp.hovered() { t.ink } else { t.ink2 };
        crate::widgets::chevron(ui.painter(), egui::pos2(row.left() + 16.0, row.center().y), !f.shut, ink);
        wb::bold(ui, egui::pos2(row.left() + 28.0, row.center().y), &f.name, 13.5, row.width() - 70.0, ink);
        wb::text_right(ui, egui::pos2(row.right() - 8.0, row.center().y), &n.to_string(), 12.0, t.ink4);
        if resp.clicked() {
            self.settings.chat_folders[i].shut = !f.shut;
            store::save_settings(&self.settings);
        }
        resp.context_menu(|ui| {
            if ui.button("Rename…").clicked() {
                self.bench.naming = Some((i, f.name.clone(), true));
                ui.close();
            }
            if ui.button("Delete folder").on_hover_text("Its conversations stay").clicked() {
                self.settings.chat_folders.remove(i);
                self.bench.naming = None;
                store::save_settings(&self.settings);
                ui.close();
            }
        });
    }

    /// Makes a folder, with conversation `id` in it, and shows it with its
    /// name ready to be typed.
    fn new_folder(&mut self, id: Option<&str>) {
        let taken = |n: &str| self.settings.chat_folders.iter().any(|f| f.name == n);
        let name = (1..).map(|i| if i == 1 { "New folder".to_string() } else { format!("New folder {i}") }).find(|n| !taken(n)).unwrap_or_default();
        self.settings.chat_folders.push(store::ChatFolder { name: name.clone(), ..Default::default() });
        let at = self.settings.chat_folders.len() - 1;
        if let Some(id) = id {
            self.put_in_folder(id, Some(at));
        }
        self.settings.side_folders = true;
        self.settings.side_shut = false;
        self.bench.naming = Some((at, name, true));
        store::save_settings(&self.settings);
    }

    /// Conversation `id` goes in folder `to`, out of the one it was in; or
    /// in none.
    pub(crate) fn put_in_folder(&mut self, id: &str, to: Option<usize>) {
        for f in &mut self.settings.chat_folders {
            f.chats.retain(|c| c != id);
        }
        if let Some(f) = to.and_then(|i| self.settings.chat_folders.get_mut(i)) {
            f.chats.push(id.to_string());
        }
        store::save_settings(&self.settings);
    }

    /// The folder choices of a conversation's right-click menu; true when
    /// one was picked.
    pub(crate) fn folder_menu(&mut self, ui: &mut Ui, id: &str) -> bool {
        let now = self.settings.chat_folders.iter().position(|f| f.chats.iter().any(|c| c == id));
        let names: Vec<String> = self.settings.chat_folders.iter().map(|f| f.name.clone()).collect();
        let mut done = false;
        ui.menu_button(if now.is_some() { "Move to folder" } else { "Add to folder" }, |ui| {
            ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                for (i, name) in names.iter().enumerate() {
                    if ui.add(Button::selectable(now == Some(i), name)).clicked() && now != Some(i) {
                        self.put_in_folder(id, Some(i));
                        done = true;
                    }
                }
            });
            if !names.is_empty() {
                ui.separator();
            }
            if ui.button("New folder…").clicked() {
                self.new_folder(Some(id));
                done = true;
            }
        });
        if let Some(i) = now
            && ui.button(format!("Remove from {}", names[i])).clicked()
        {
            self.put_in_folder(id, None);
            done = true;
        }
        done
    }

    /// One conversation of the list; true when it was clicked.
    fn side_row(&mut self, ui: &mut Ui, t: &Theme, row: Rect, chat: &ChatRow, tall: bool, current: Option<&str>) -> bool {
        let on = current == Some(chat.id.as_str());
        let resp = ui.interact(row, Id::unique(("bench-chat", &chat.id)), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if on || resp.hovered() {
            ui.painter().rect_filled(row, 4.0, if on { wb::selected() } else { wb::hover() });
        }
        let mut x = row.left() + if tall { 12.0 } else { 28.0 };
        let y = if tall { row.top() + 15.0 } else { row.center().y };
        let time = wb::text_right(ui, egui::pos2(row.right() - 8.0, y), &wb::short_ago(chat.at), 12.0, t.ink3);
        if chat.busy || chat.paused {
            state_dot(ui.painter(), t, egui::pos2(x + 3.0, y), chat.paused);
            x += 12.0;
        }
        let (ink, w) = (if on || resp.hovered() { t.ink } else { t.ink2 }, time.left() - 8.0 - x);
        if on {
            wb::bold(ui, egui::pos2(x, y), &chat.title, 14.0, w, ink);
        } else {
            wb::text(ui, egui::pos2(x, y), &chat.title, 14.0, w, ink);
        }
        if tall {
            wb::text(ui, egui::pos2(row.left() + 12.0, row.top() + 33.0), &chat.folder, 12.5, row.width() - 24.0, t.ink3);
        }
        self.carry_from(&resp, &chat.id, &chat.title);
        resp.context_menu(|ui| self.conversation_menu(ui, chat));
        let clicked = resp.clicked();
        resp.on_hover_text(format!("{}\n{}\n{}", chat.title, chat.folder_path, chat.model));
        clicked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Folders come in the user's order with their conversations, the
    /// latest first; a shut one shows only itself, and one that lost a
    /// conversation doesn't show it.
    #[test]
    fn folders_list_their_conversations() {
        let rows = ["a", "b", "c"].map(|id| ChatRow { id: id.into(), title: format!("Title {id}"), renamable: true, ..Default::default() });
        let folder = |name: &str, chats: &[&str], shut| store::ChatFolder { name: name.into(), chats: chats.iter().map(|c| c.to_string()).collect(), shut };
        let folders = [folder("Work", &["c", "a", "gone"], false), folder("Games", &["b"], true), folder("Empty", &[], false)];
        let said = |words: &[&str]| -> Vec<String> {
            in_folders(&rows, &folders, &words.iter().map(|w| w.to_string()).collect::<Vec<_>>())
                .iter()
                .map(|l| match l {
                    Line::Folder(i, n) => format!("{} {n}", folders[*i].name),
                    Line::Chat(i, _) => rows[*i].id.clone(),
                    Line::New => "new".into(),
                })
                .collect()
        };
        assert_eq!(said(&[]), ["new", "Work 2", "a", "c", "Games 1", "Empty 0"]);
        // Searched, by a folder's name or a conversation's, shut or not.
        assert_eq!(said(&["game"]), ["Games 1", "b"]);
        assert_eq!(said(&["title", "c"]), ["Work 1", "c"]);
    }
}
