//! The Workbench look's sidebar (`workbench.rs`): Home, Conversations and
//! Plugins, the conversations (the latest first with their folder under
//! them, or by folder), the plugins' rows (such as a music player's), and
//! at the foot Settings, and an update when there is one.

use super::*;
use crate::home::ChatRow;
use crate::widgets::state_dot;
use crate::workbench::{self as wb, Place};

const PAD: f32 = 8.0;
const NAV_H: f32 = 32.0;
const ROW_H: f32 = 46.0;
const SHORT_H: f32 = 28.0;
const FOOT_H: f32 = 44.0;

/// A line of the list.
enum Line {
    /// A conversation (its place in `Seen::rows`), with its folder under it
    /// or, in a folder's list, without.
    Chat(usize, bool),
    /// A folder: its path, name, how many it has, whether it is open.
    Folder(String, String, usize, bool),
}

/// The list by folder, the folder used last first, each one's
/// conversations under it unless it is in `shut`.
fn by_folder(rows: &[ChatRow], shown: &[usize], shut: &std::collections::HashSet<String>) -> Vec<Line> {
    let mut folders: Vec<(&str, Vec<usize>)> = vec![];
    for &i in shown {
        let path = rows[i].folder_path.as_str();
        match folders.iter_mut().find(|f| f.0.eq_ignore_ascii_case(path)) {
            Some(f) => f.1.push(i),
            None => folders.push((path, vec![i])),
        }
    }
    let mut out = vec![];
    for (path, list) in folders {
        let open = !shut.contains(path);
        let name = std::path::Path::new(path).file_name().map_or(path.to_string(), |n| n.to_string_lossy().into_owned());
        out.push(Line::Folder(path.to_string(), if name.is_empty() { "No folder".into() } else { name }, list.len(), open));
        if open {
            out.extend(list.into_iter().map(|i| Line::Chat(i, false)));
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
    pub(crate) fn bench_side(&mut self, ui: &mut Ui, t: &Theme) {
        let r = ui.max_rect();
        let mut y = r.top() + 8.0;
        for (icon, label, tip, place) in [
            (wb::glyph::HOME, "Home", "Alt+H", Place::Home),
            (wb::glyph::FORUM, "Conversations", "Every conversation, with search", Place::Conversations),
            (wb::glyph::EXTENSION, "Plugins", "What plugins add, and which are on", Place::Plugins),
        ] {
            let row = Rect::from_min_size(egui::pos2(r.left() + PAD, y), vec2(r.width() - 2.0 * PAD, NAV_H));
            // (A page under a place lights the place.)
            let on = self.page == Page::Home && match (&self.bench.place, &place) {
                (Place::Providers | Place::Schedule, Place::Home) | (Place::Under(_), Place::Plugins) => true,
                (a, b) => a == b,
            };
            if nav_row(ui, t, row, icon, label, on).on_hover_text(tip).clicked() {
                if place == Place::Conversations {
                    self.home_list = home::LOCAL_TAB.into();
                }
                if place == Place::Plugins {
                    ui.memory_mut(|m| m.request_focus(Id::unique("bench-plugin-search")));
                }
                self.go(place);
            }
            y += NAV_H;
        }
        y += 12.0;
        let folders = self.settings.side_folders;
        if let Some(i) = wb::words(ui, t, egui::pos2(r.left() + 20.0, y), "bench-lists", &["Recent", "Folders"], folders as usize) {
            self.settings.side_folders = i == 1;
            store::save_settings(&self.settings);
        }
        y += 36.0;
        // (An update has a row of its own over Settings.)
        let update = if matches!(crate::update::status().phase, crate::update::Phase::None) { 0.0 } else { NAV_H + 4.0 };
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
        self.side_list(ui, t, list);
        self.side_foot(ui, t, foot);
    }

    fn side_foot(&mut self, ui: &mut Ui, t: &Theme, foot: Rect) {
        ui.painter().hline(foot.x_range(), foot.top(), Stroke::new(1.0, t.line));
        // A row like the places' at the top, under them in line.
        let row = Rect::from_min_size(egui::pos2(foot.left() + PAD, foot.bottom() - (FOOT_H + NAV_H) / 2.0), vec2(foot.width() - 2.0 * PAD - 36.0, NAV_H));
        // The temporary chat, at the row's end.
        let temporary = Rect::from_center_size(egui::pos2(foot.right() - PAD - 16.0, row.center().y), vec2(32.0, NAV_H));
        let shown = self.page == Page::Chats && self.current_tab().is_some_and(crate::workbench_new::is_temporary);
        if wb::icon_btn(ui, t, temporary, "temporary", wb::glyph::CHAT_DASHED, shown, "Temporary chat: stays out of your conversations") {
            self.open_temporary(ui.ctx());
        }
        let on = self.page == Page::Settings;
        if nav_row(ui, t, row, wb::glyph::SETTINGS, "Settings", on).clicked() {
            if on {
                self.page = self.settings_from.take().unwrap_or(Page::Home);
            } else {
                self.settings_from = Some(self.page);
                self.page = Page::Settings;
            }
        }
        if foot.height() > FOOT_H + 1.0 {
            home::update_tab(ui, t, Rect::from_min_max(foot.min + vec2(PAD, 5.0), egui::pos2(foot.right() - PAD, row.top() - 1.0)));
        }
    }

    /// The conversations, scrolling: a click opens one, a right click has
    /// its menu.
    fn side_list(&mut self, ui: &mut Ui, t: &Theme, area: Rect) {
        let seen = self.seen(ui.ctx());
        // (A subagent is found from the conversation that started it.)
        let shown: Vec<usize> = (0..seen.rows.len()).filter(|&i| seen.rows[i].renamable).collect();
        let lines: Vec<Line> = if self.settings.side_folders {
            by_folder(&seen.rows, &shown, &self.bench.shut)
        } else {
            shown.iter().map(|&i| Line::Chat(i, true)).collect()
        };
        let current = match (&self.screen, self.page) {
            (Screen::Chat(id), Page::Chats) => Some(id.clone()),
            _ => None,
        };
        let mut open = None;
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
                        Line::Folder(path, name, n, is_open) => {
                            let resp = ui.interact(row, Id::unique(("bench-folder", path)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                            let ink = if resp.hovered() { t.ink } else { t.ink2 };
                            crate::widgets::chevron(ui.painter(), egui::pos2(row.left() + 16.0, row.center().y), *is_open, ink);
                            wb::bold(ui, egui::pos2(row.left() + 28.0, row.center().y), name, 13.0, row.width() - 70.0, ink);
                            wb::text_right(ui, egui::pos2(row.right() - 8.0, row.center().y), &n.to_string(), 12.0, t.ink4);
                            if resp.on_hover_text(path).clicked() && !self.bench.shut.remove(path) {
                                self.bench.shut.insert(path.clone());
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
                    wb::text(ui, egui::pos2(area.left() + 20.0, top + 12.0), "No conversations yet", 13.0, area.width() - 30.0, t.ink4);
                }
            });
        });
        if let Some(id) = open {
            self.open(id);
        }
    }

    /// One conversation of the list; true when it was clicked.
    fn side_row(&mut self, ui: &mut Ui, t: &Theme, row: Rect, chat: &ChatRow, tall: bool, current: Option<&str>) -> bool {
        let on = current == Some(chat.id.as_str());
        let resp = ui.interact(row, Id::unique(("bench-chat", &chat.id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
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
        resp.context_menu(|ui| self.conversation_menu(ui, chat));
        let clicked = resp.clicked();
        resp.on_hover_text(format!("{}\n{}\n{}", chat.title, chat.folder_path, chat.model));
        clicked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Folders come in the order of their latest conversation, whatever case
    /// their path is written in, and a shut one shows only itself.
    #[test]
    fn folders_group_their_conversations() {
        let row = |id: &str, path: &str| ChatRow { id: id.into(), folder_path: path.into(), renamable: true, ..Default::default() };
        let rows = [row("a", "C:\\work\\oak"), row("b", "C:\\work\\site"), row("c", "c:\\Work\\Oak")];
        let say = |shut: &[&str]| -> Vec<String> {
            by_folder(&rows, &[0, 1, 2], &shut.iter().map(|s| s.to_string()).collect())
                .iter()
                .map(|l| match l {
                    Line::Folder(_, name, n, open) => format!("{name} {n} {open}"),
                    Line::Chat(i, _) => rows[*i].id.clone(),
                })
                .collect()
        };
        if cfg!(windows) {
            assert_eq!(say(&[]), ["oak 2 true", "a", "c", "site 1 true", "b"]);
            assert_eq!(say(&["C:\\work\\oak"]), ["oak 2 false", "site 1 true", "b"]);
        }
    }
}
