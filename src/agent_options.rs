//! User-owned prompt presets and the tool picker shared by New and conversation info.

use super::*;
use crate::agent::prompt::CustomPrompt;

pub(crate) fn prompt_picker(ui: &mut Ui, t: &Theme, settings: &mut Settings) {
    let editor = ui.scope_id().with("custom-prompt-editor");
    let mut changed = false;
    let custom = settings
        .custom_prompts
        .iter()
        .any(|p| p.id == settings.role);
    let shown = if custom {
        &settings.role
    } else {
        agent::prompt::role(&settings.role).id
    };
    let mut pick = None;
    ui.horizontal_wrapped(|ui| {
        for r in agent::prompt::offered() {
            if ui.selectable_label(shown == r.id, r.name).clicked() {
                pick = Some(r.id.to_string());
            }
        }
        for p in &settings.custom_prompts {
            let row = ui
                .selectable_label(shown == p.id, &p.name)
                .on_hover_text("Right-click to edit this prompt");
            if row.clicked() {
                pick = Some(p.id.clone());
            }
            row.context_menu(|ui| {
                if ui.button("Edit prompt…").clicked() {
                    ui.data_mut(|d| d.insert_temp(editor, p.clone()));
                    ui.close();
                }
            });
        }
        if ui
            .button("+")
            .on_hover_text("Add a custom system prompt")
            .clicked()
        {
            ui.data_mut(|d| {
                d.insert_temp(
                    editor,
                    CustomPrompt {
                        id: String::new(),
                        name: String::new(),
                        text: String::new(),
                    },
                )
            });
        }
    });
    if let Some(pick) = pick.filter(|p| p != &settings.role) {
        settings.role = pick;
        changed = true;
    }
    if let Some(mut draft) = ui.data(|d| d.get_temp::<CustomPrompt>(editor)) {
        let creating = draft.id.is_empty();
        let mut save = false;
        let mut cancel = false;
        let modal = egui::Modal::new(editor)
            .frame(egui::Frame::new().fill(t.panel).stroke(egui::Stroke::new(1.0, t.line)).inner_margin(egui::Margin::same(18)))
            .show(ui.ctx(), |ui| {
                let width = (ui.ctx().content_rect().width() - 80.0).clamp(200.0, 580.0);
                ui.set_width(width);
                ui.heading(if creating { "Add system prompt" } else { "Edit system prompt" });
                ui.add_space(8.0);
                crate::text_menu::add(ui, TextEdit::singleline(&mut draft.name).hint_text("Prompt name").desired_width(width).char_limit(64));
                ui.add_space(6.0);
                ScrollArea::vertical().max_height((ui.ctx().content_rect().height() * 0.46).clamp(80.0, 360.0)).show(ui, |ui| {
                    crate::text_menu::add(ui, TextEdit::multiline(&mut draft.text).hint_text("System prompt text").desired_width(width).desired_rows(9));
                });
                ui.label(RichText::new("Oak adds its shared instructions. Editing a preset only affects new conversations.").small().color(t.ink3));
                ui.add_space(8.0);
                let valid = !draft.name.trim().is_empty() && !draft.text.trim().is_empty();
                ui.horizontal(|ui| {
                    save = ui.add_enabled(valid, Button::new("Save prompt")).clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
        if save {
            draft.name = crate::look::one_line(&draft.name);
            if creating {
                draft.id = format!("custom:{}", api::new_uuid());
                settings.role = draft.id.clone();
                settings.custom_prompts.push(draft);
            } else if let Some(p) = settings
                .custom_prompts
                .iter_mut()
                .find(|p| p.id == draft.id)
            {
                *p = draft;
            }
            changed = true;
        } else if !cancel && !modal.should_close() {
            ui.data_mut(|d| d.insert_temp(editor, draft));
        }
        if save || cancel || modal.should_close() {
            ui.data_mut(|d| d.remove::<CustomPrompt>(editor));
        }
    }
    if changed {
        store::save_settings(settings);
    }
}

#[derive(Default)]
pub(crate) struct ToolMode {
    pub(crate) chat: bool,
    pub(crate) code: bool,
    pub(crate) local: bool,
    pub(crate) agy: Option<crate::antigravity::agy::Role>,
    pub(crate) mix: bool,
}

pub(crate) enum ToolsLayout {
    /// The list fills the given height and scrolls independently of the form.
    New(f32),
    Sidebar,
}

pub(crate) struct ToolsResponse {
    pub(crate) changed: bool,
    /// The New screen can scroll once the panel has reached its full height.
    pub(crate) opened: bool,
}

/// Collapsed by default; the search and individual groups remember their UI state.
/// A check means allowed, not that the tool is already loaded or usable with this model.
pub(crate) fn allowed_tools(
    ui: &mut Ui,
    id: &str,
    mode: &ToolMode,
    policy: &mut tools::Policy,
    layout: ToolsLayout,
) -> ToolsResponse {
    let (height, in_form) = match layout {
        ToolsLayout::New(height) => (height, true),
        ToolsLayout::Sidebar => (190.0, false),
    };
    let mut changed = false;
    let panel = egui::CollapsingHeader::new("Allowed tools")
        .id_salt(id)
        .show(ui, |ui| {
            let search_id = ui.scope_id().with("tool-search");
            let mut search = ui
                .data(|d| d.get_temp::<String>(search_id))
                .unwrap_or_default();
            crate::text_menu::add(
                ui,
                TextEdit::singleline(&mut search)
                    .hint_text("Search tools…")
                    .desired_width(ui.available_width()),
            );
            ui.data_mut(|d| d.insert_temp(search_id, search.clone()));
            let query = search.trim().to_lowercase();
            let mut catalog = tools::catalog(mode.chat, mode.code, mode.local, mode.agy.as_ref());
            if mode.mix {
                let name = crate::mix::TOOL;
                catalog
                    .entry("Mix".into())
                    .or_default()
                    .push((name.into(), name.into()));
            }
            let kits = catalog.get("MCP kits").cloned().unwrap_or_default();
            ScrollArea::vertical()
                .id_salt("tool-list")
                .max_height(height)
                // Otherwise a nested list is capped by the space left on screen.
                .min_scrolled_height(if in_form { height } else { 64.0 })
                .auto_shrink([false, !in_form])
                .show(ui, |ui| {
                    let mut any = false;
                    for (group, entries) in catalog {
                        let group_match = group.to_lowercase().contains(&query);
                        let matches = |key: &str, label: &str| {
                            group_match
                                || key.to_lowercase().contains(&query)
                                || format!("{} {label}", group.to_lowercase())
                                    .to_lowercase()
                                    .contains(&query)
                        };
                        if !entries.iter().any(|(key, label)| matches(key, label)) {
                            continue;
                        }
                        any = true;
                        let parent_on =
                            !kits.iter().any(|(key, _)| key == &group) || policy.allows(&group);
                        let on = entries.iter().filter(|(key, _)| policy.allows(key)).count();
                        let count = if parent_on { on } else { 0 };
                        egui::CollapsingHeader::new(format!("{group} ({count}/{})", entries.len()))
                            .id_salt((&group, if query.is_empty() { "browse" } else { "search" }))
                            .default_open(!query.is_empty())
                            .show(ui, |ui| {
                                ui.add_enabled_ui(parent_on, |ui| {
                                    for (key, label) in &entries {
                                        if matches(key, label) {
                                            let mut on = policy.allows(key);
                                            if ui.checkbox(&mut on, label).changed() {
                                                policy.set(key, on);
                                                changed = true;
                                            }
                                        }
                                    }
                                });
                            });
                    }
                    if !any {
                        ui.label("No matching tools");
                    }
                });
            ui.label(
                RichText::new("Model and kit requirements still apply.")
                    .small()
                    .weak(),
            );
        });
    let opened = if in_form {
        // Let the list use the wheel first, but don't let unused wheel movement
        // reach the form at either end of the list.
        if panel
            .body_response
            .as_ref()
            .is_some_and(|body| ui.rect_contains_pointer(body.rect))
        {
            ui.input_mut(|input| input.smooth_scroll_delta = egui::Vec2::ZERO);
        }
        let open = panel.fully_open();
        let state = ui.make_persistent_id((id, "fully-open"));
        ui.data_mut(|data| {
            let was_open = data.get_temp::<bool>(state).unwrap_or(open);
            data.insert_temp(state, open);
            open && !was_open
        })
    } else {
        false
    };
    ToolsResponse { changed, opened }
}
