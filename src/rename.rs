//! Renaming a conversation: a small dialog, opened from its tab's or its
//! Home row's right-click menu, or from its title in the session box
//! (double-click or right-click). The name becomes the conversation's title;
//! its id and history stay, and the next save renames its file after it.
//! A title still being made (`agent::Session::name_session`) no longer
//! replaces it. Subagents keep theirs: their sessions address them by it.

use super::*;

/// The conversation being renamed: its id, the name being typed, and
/// whether the field still has to be focused (with the name selected).
pub(crate) struct Renaming {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) focus: bool,
}

pub(crate) use oak_agent::rename::{MAX_NAME, apply_rename};

#[oak_macros::by_module]
impl App {
    /// Conversation `id` can be renamed: one on this machine that isn't a
    /// subagent.
    pub(crate) fn can_rename(&self, id: &str) -> bool {
        self.sessions.get(id).is_some_and(|s| {
            let c = s.conv.lock().unwrap();
            c.parent.is_none() || c.from.is_some()
        })
    }

    /// Opens the rename dialog for conversation `id`.
    pub(crate) fn start_rename(&mut self, id: &str) {
        if !self.can_rename(id) {
            return;
        }
        let name = self.sessions[id].conv.lock().unwrap().title.clone();
        self.renaming = Some(Renaming { id: id.to_string(), name, focus: true });
    }

    /// The rename dialog, while one is open: Enter or Rename saves, Esc,
    /// Cancel or a click outside leaves the name as it was.
    pub(crate) fn rename_dialog(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(r) = &mut self.renaming else { return };
        let Some(s) = self.sessions.get(&r.id) else {
            self.renaming = None;
            return;
        };
        let field = Id::unique("rename-field");
        let mut choice = None;
        let modal = crate::widgets::dialog("rename-dialog", t).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(RichText::new("Rename conversation").strong().color(t.ink));
            ui.add_space(10.0);
            let resp = crate::text_menu::add(ui, TextEdit::singleline(&mut r.name).id(field).char_limit(MAX_NAME).hint_text("Name").desired_width(f32::INFINITY));
            if std::mem::take(&mut r.focus) {
                resp.request_focus();
                if let Some(mut state) = TextEdit::load_state(ui.ctx(), field) {
                    let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(r.name.chars().count()));
                    state.cursor.set_char_range(Some(all));
                    state.store(ui.ctx(), field);
                }
            }
            let ok = !r.name.trim().is_empty();
            // A single-line field lets go of the keyboard on Enter.
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                choice = Some(ok);
            }
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(ok, Button::new(RichText::new("Rename").color(t.accent))).clicked() {
                    choice = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(false);
                }
            });
        });
        if modal.should_close() && choice.is_none() {
            choice = Some(false);
        }
        let Some(save) = choice else { return };
        if save {
            let mut c = s.conv.lock().unwrap();
            let changed = apply_rename(&mut c, &r.name);
            if changed {
                c.save();
            }
            let name = c.title.clone();
            drop(c);
            if changed {
                s.rename_there(&name);
            }
        }
        self.renaming = None;
    }
}
