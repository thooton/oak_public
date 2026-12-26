//! User-owned prompt presets and the tool picker shared by New and conversation info.

use super::*;
use crate::agent::prompt::{self, CustomPrompt};

pub(crate) fn prompt_picker(ui: &mut Ui, t: &Theme, settings: &mut Settings) {
    let editor = ui.scope_id().with("custom-prompt-editor");
    let viewer = ui.scope_id().with("built-in-prompt-viewer");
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
            let row = ui.selectable_label(shown == r.id, r.name);
            let row = if crate::tools::LEAN {
                row.on_hover_text("Right-click to view or edit a copy")
            } else {
                row
            };
            if row.clicked() {
                pick = Some(r.id.to_string());
            }
            if crate::tools::LEAN {
                row.context_menu(|ui| {
                    if ui.button("View prompt…").clicked() {
                        ui.data_mut(|d| {
                            d.insert_temp(viewer, r.id);
                            d.remove::<bool>(viewer.with("shared"));
                        });
                        ui.close();
                    }
                    if ui.button("Edit a copy…").clicked() {
                        ui.data_mut(|d| {
                            d.insert_temp(
                                editor,
                                CustomPrompt {
                                    id: String::new(),
                                    name: format!("{} (copy)", r.name),
                                    text: r.text.to_string(),
                                },
                            )
                        });
                        ui.close();
                    }
                });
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
        ui.menu_button("View presets…", |ui| {
            for r in prompt::offered() {
                if ui.button(r.name).clicked() {
                    ui.data_mut(|d| {
                        d.insert_temp(viewer, r.id);
                        d.remove::<bool>(viewer.with("shared"));
                    });
                    ui.close();
                }
            }
        });
    });
    if let Some(id) = ui.data(|d| d.get_temp::<&'static str>(viewer)) {
        view_preset(ui, t, viewer, editor, prompt::role(id));
    }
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
                let screen = ui.ctx().content_rect();
                let width = (screen.width() - 80.0).clamp(320.0, 940.0);
                let body_h = (screen.height() - 270.0).clamp(140.0, 560.0);
                let gap = 14.0;
                let side_w = 250.0;
                let side_by_side = width >= 620.0;
                let edit_w = if side_by_side { width - side_w - gap } else { width };
                let text_id = editor.with("text");
                ui.set_width(width);
                ui.heading(if creating { "Add system prompt" } else { "Edit system prompt" });
                ui.add_space(8.0);
                crate::text_menu::add(ui, TextEdit::singleline(&mut draft.name).hint_text("Prompt name").desired_width(width).char_limit(64));
                ui.add_space(6.0);
                if side_by_side {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        let mut cursor = None;
                        ui.allocate_ui_with_layout(vec2(edit_w, body_h), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(edit_w);
                            cursor = prompt_editor(ui, t, &mut draft.text, edit_w, body_h, text_id);
                        });
                        ui.allocate_ui_with_layout(vec2(side_w, body_h), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(side_w);
                            prompt_variables(ui, t, &mut draft.text, side_w, body_h, cursor, text_id);
                        });
                    });
                } else {
                    let cursor = prompt_editor(ui, t, &mut draft.text, edit_w, body_h, text_id);
                    ui.add_space(8.0);
                    prompt_variables(ui, t, &mut draft.text, edit_w, body_h.min(230.0), cursor, text_id);
                }
                ui.add_space(4.0);
                ui.label(RichText::new(if crate::tools::LEAN {
                    "Sent verbatim with only the variables and blocks you write expanded; nothing else is appended. Editing a preset only affects new conversations."
                } else {
                    "This replaces Oak’s base prompt. Add {{tools}} to include the shared instructions. Oak still adds session and mode context. Editing a preset only affects new conversations."
                }).small().color(t.ink3));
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

/// Read-only template text, before session variables and conditionals are resolved.
fn view_preset(ui: &Ui, t: &Theme, id: Id, editor: Id, role: &prompt::Role) {
    let tab = id.with("shared");
    let mut shared = !crate::tools::LEAN && ui.data(|d| d.get_temp::<bool>(tab)).unwrap_or(false);
    let mut edit_copy = false;
    let modal = egui::Modal::new(id)
        .frame(egui::Frame::new().fill(t.panel).stroke(Stroke::new(1.0, t.line)).inner_margin(Margin::same(18)))
        .show(ui.ctx(), |ui| {
            let screen = ui.ctx().content_rect();
            let width = (screen.width() - 80.0).clamp(280.0, 780.0);
            let height = (screen.height() - 220.0).clamp(100.0, 540.0);
            ui.set_width(width);
            ui.heading(format!("{} system prompt", role.name));
            if !crate::tools::LEAN {
                ui.horizontal(|ui| {
                    if ui.selectable_label(!shared, "Preset template").clicked() {
                        shared = false;
                    }
                    if ui.selectable_label(shared, "Shared instructions").clicked() {
                        shared = true;
                    }
                });
            }
            ui.label(RichText::new(if crate::tools::LEAN {
                "Read-only template. Oak expands only the variables and blocks included here; nothing else is appended."
            } else {
                "Read-only templates. Oak fills in variables and keeps only the blocks that apply to the session."
            }).small().color(t.ink3));
            let mut source = if shared { prompt::TOOLS } else { role.text };
            ScrollArea::vertical().id_salt(("preset-text", role.id, shared)).max_height(height).auto_shrink([false, false]).show(ui, |ui| {
                ui.add(TextEdit::multiline(&mut source).id(id.with((role.id, shared))).font(egui::TextStyle::Monospace).desired_width(width));
            });
            ui.horizontal(|ui| {
                if ui.button("Copy template").clicked() {
                    ui.ctx().copy_text(source.to_owned());
                }
                if crate::tools::LEAN && ui.button("Edit copy…").clicked() {
                    edit_copy = true;
                }
                ui.button("Close").clicked()
            }).inner
        });
    let close = modal.inner || modal.should_close() || edit_copy;
    ui.data_mut(|d| {
        if edit_copy {
            d.insert_temp(
                editor,
                CustomPrompt {
                    id: String::new(),
                    name: format!("{} (copy)", role.name),
                    text: role.text.to_string(),
                },
            );
        }
        if close {
            d.remove::<&'static str>(id);
            d.remove::<bool>(tab);
        } else {
            d.insert_temp(tab, shared);
        }
    });
}

/// How a piece of the prompt editor's text is styled.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PromptPart {
    Plain,
    Comment,
    Variable,
    Block,
    Unknown,
}

/// Splits a prompt into plain text, `<!-- comments -->`, `{{variables}}`,
/// `{{#blocks}}`/`{{/blocks}}` and unknown `{{...}}` tokens.
fn scan_prompt(text: &str) -> Vec<(std::ops::Range<usize>, PromptPart)> {
    let mut parts = vec![];
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let next = [rest.find("{{").map(|i| (i, true)), rest.find("<!--").map(|i| (i, false))]
            .into_iter()
            .flatten()
            .min_by_key(|(i, _)| *i);
        let Some((rel, token)) = next else {
            parts.push((at..text.len(), PromptPart::Plain));
            break;
        };
        if rel > 0 {
            parts.push((at..at + rel, PromptPart::Plain));
        }
        let start = at + rel;
        if token {
            let (end, kind) = match text[start + 2..].find("}}") {
                Some(j) => {
                    let inner = &text[start + 2..start + 2 + j];
                    let kind = if let Some(name) = inner.strip_prefix('#').or_else(|| inner.strip_prefix('/')) {
                        if prompt::is_block(name) { PromptPart::Block } else { PromptPart::Unknown }
                    } else if prompt::is_variable(inner) {
                        PromptPart::Variable
                    } else {
                        PromptPart::Unknown
                    };
                    (start + 2 + j + 2, kind)
                }
                None => (start + 2, PromptPart::Unknown),
            };
            parts.push((start..end, kind));
            at = end;
        } else {
            let end = text[start + 4..].find("-->").map_or(text.len(), |j| start + 4 + j + 3);
            parts.push((start..end, PromptPart::Comment));
            at = end;
        }
    }
    parts
}

fn push_prompt_section(job: &mut egui::text::LayoutJob, text: &str, font: &FontId, color: Color32, background: Color32, line_height: f32) {
    if text.is_empty() {
        return;
    }
    job.append(
        text,
        0.0,
        egui::TextFormat { font_id: font.clone(), color, background, line_height: Some(line_height), ..Default::default() },
    );
}

fn prompt_job(text: &str, font: FontId, color: Color32, t: &Theme, line_height: f32, wrap_width: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wrap_width;
    job.keep_trailing_whitespace = true;
    let pal = crate::highlight::Palette::for_theme(t);
    for (range, kind) in scan_prompt(text) {
        let slice = &text[range];
        let (color, background) = match kind {
            PromptPart::Plain => (color, Color32::TRANSPARENT),
            PromptPart::Comment => (t.ink3, Color32::TRANSPARENT),
            PromptPart::Variable => (Color32::BLACK, t.accent),
            PromptPart::Block => (Color32::BLACK, pal.typ),
            PromptPart::Unknown => (Color32::BLACK, t.error),
        };
        push_prompt_section(&mut job, slice, &font, color, background, line_height);
    }
    job
}

fn prompt_editor(ui: &mut Ui, t: &Theme, text: &mut String, width: f32, height: f32, id: Id) -> Option<egui::text::CCursorRange> {
    let font_id = egui::TextStyle::Body.resolve(ui.style());
    let color = ui.visuals().text_color();
    let line_height = ui.fonts_mut(|f| f.row_height(&font_id)) + ui.spacing().extra_text_line_spacing;
    let rows = ((height - 12.0) / line_height).floor().max(4.0) as usize;
    // Read the cursor before the click on a list item makes egui surrender
    // the editor's focus this frame.
    let cursor = if ui.memory(|m| m.has_focus(id)) {
        TextEdit::load_state(ui.ctx(), id).and_then(|s| s.cursor.char_range())
    } else {
        None
    };
    ScrollArea::vertical()
        .id_salt("prompt-editor-scroll")
        .max_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut cached: Option<(String, f32, Arc<egui::Galley>)> = None;
            let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, wrap_width: f32| {
                let source = buf.as_str();
                if let Some((cached_text, cached_width, galley)) = &cached
                    && cached_text == source
                    && *cached_width == wrap_width
                {
                    return galley.clone();
                }
                let job = prompt_job(source, font_id.clone(), color, t, line_height, wrap_width);
                let galley = ui.fonts_mut(|f| f.layout_job(job));
                cached = Some((source.to_owned(), wrap_width, galley.clone()));
                galley
            };
            crate::text_menu::add(
                ui,
                TextEdit::multiline(text)
                    .id(id)
                    .hint_text("System prompt text")
                    .desired_width(width)
                    .desired_rows(rows)
                    .min_size(vec2(width, height))
                    .layouter(&mut layouter),
            );
        });
    cursor
}

fn insert_at_cursor(ui: &Ui, text: &mut String, id: Id, cursor: egui::text::CCursorRange, inserted: &str, caret_back: usize) {
    let [a, b] = cursor.sorted_cursors();
    let (mut pos, new_text) = crate::widgets::insert_text(text, Some((a.index.0, b.index.0)), inserted, false);
    pos = pos.saturating_sub(caret_back);
    *text = new_text;
    let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(pos))));
    state.store(ui.ctx(), id);
    ui.memory_mut(|m| m.request_focus(id));
}

fn check_mark(ui: &mut Ui, present: bool, color: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
    if present {
        let pts = vec![
            egui::pos2(rect.left() + 2.0, rect.center().y),
            egui::pos2(rect.left() + 5.5, rect.bottom() - 3.0),
            egui::pos2(rect.right() - 1.5, rect.top() + 2.5),
        ];
        ui.painter().add(egui::Shape::line(pts, Stroke::new(1.8, color)));
    }
    resp
}

fn prompt_variable_row(ui: &mut Ui, t: &Theme, token: &str, about: &str, present: bool, color: Color32, can_insert: bool) -> bool {
    let row = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        check_mark(ui, present, color);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let ink = if present { color } else { t.ink3 };
            ui.label(RichText::new(token).font(FontId::monospace(11.5)).color(ink));
            ui.label(RichText::new(about).small().color(if present { t.ink3 } else { t.ink4 }));
        });
    });
    let rect = row.response.rect;
    let resp = ui.interact(rect, ui.make_persistent_id(("prompt-insert", token)), Sense::click());
    let tip = if can_insert { "Click to insert at the cursor" } else { "Put the cursor in the prompt, then click to insert" };
    let resp = if can_insert { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp }.on_hover_text(tip);
    let clicked = resp.clicked();
    ui.add_space(5.0);
    clicked && can_insert
}

fn prompt_variables(
    ui: &mut Ui,
    t: &Theme,
    text: &mut String,
    width: f32,
    height: f32,
    cursor: Option<egui::text::CCursorRange>,
    editor_id: Id,
) {
    let parts = scan_prompt(text);
    let on = |token: &str| {
        parts.iter().any(|(range, kind)| matches!(kind, PromptPart::Variable | PromptPart::Block) && &text[range.clone()] == token)
    };
    let var_present: Vec<bool> = prompt::VARIABLES.iter().map(|(name, _)| on(&format!("{{{{{name}}}}}"))).collect();
    let block_present: Vec<bool> = prompt::BLOCKS.iter().map(|(name, _)| on(&format!("{{{{#{name}}}}}"))).collect();
    let pal = crate::highlight::Palette::for_theme(t);
    let mut insert: Option<String> = None;
    egui::Frame::new()
        .fill(t.panel2)
        .stroke(Stroke::new(1.0, t.line))
        .corner_radius(crate::gravity::radius(t, 8.0))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width((width - 20.0).max(100.0));
            ScrollArea::vertical()
                .id_salt("prompt-variables-scroll")
                .max_height((height - 20.0).max(60.0))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.label(RichText::new("Click to insert at the cursor.").small().color(t.ink3));
                    ui.add_space(2.0);
                    ui.label(RichText::new("Variables").small().strong().color(t.ink2));
                    ui.add_space(2.0);
                    for (i, (name, about)) in prompt::VARIABLES.iter().enumerate() {
                        let token = format!("{{{{{name}}}}}");
                        if prompt_variable_row(ui, t, &token, about, var_present[i], t.accent, cursor.is_some()) {
                            insert = Some(token);
                        }
                    }
                    ui.add_space(2.0);
                    ui.label(RichText::new("Blocks").small().strong().color(t.ink2));
                    ui.add_space(2.0);
                    for (i, (name, about)) in prompt::BLOCKS.iter().enumerate() {
                        let open = format!("{{{{#{name}}}}}");
                        let close = format!("{{{{/{name}}}}}");
                        let shown = format!("{open} … {close}");
                        if prompt_variable_row(ui, t, &shown, about, block_present[i], pal.typ, cursor.is_some()) {
                            insert = Some(format!("{open}{close}"));
                        }
                    }
                    ui.add_space(2.0);
                    ui.label(RichText::new("<!-- comments --> are dropped.").small().color(t.ink3));
                });
        });
    if let (Some(inserted), Some(cursor)) = (insert, cursor) {
        // For a block, put the cursor inside: after {{#name}} and before {{/name}}.
        let caret_back = if inserted.starts_with("{{#") {
            inserted.rfind("{{/").map_or(0, |i| inserted[i..].chars().count())
        } else {
            0
        };
        insert_at_cursor(ui, text, editor_id, cursor, &inserted, caret_back);
    }
}

#[derive(Default)]
pub(crate) struct ToolMode {
    pub(crate) chat: bool,
    pub(crate) code: bool,
    pub(crate) mini_swe: bool,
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

/// The tools a conversation in `mode` can be allowed, by group: a key
/// (`tools::Policy`) and a name each.
pub(crate) fn tool_groups(mode: &ToolMode) -> std::collections::BTreeMap<String, Vec<(String, String)>> {
    let mut catalog = if mode.mini_swe {
        [("Commands".into(), vec![(agent::mini_swe::POLICY_TOOL.into(), agent::mini_swe::TOOL.into())])].into()
    } else {
        tools::catalog(mode.chat, mode.code, mode.local, mode.agy.as_ref())
    };
    if mode.mix {
        let name = crate::mix::TOOL;
        catalog.entry("Mix".into()).or_default().push((name.into(), name.into()));
    }
    catalog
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
            let catalog = tool_groups(mode);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_hover_test::{click, painted, rect_of, run_frame, test_ctx};

    /// A click inserted from the variable list goes at the editor's cursor.
    #[test]
    fn clicking_a_variable_inserts_it_at_the_cursor() {
        let (ctx, t) = test_ctx(true, true);
        let id = Id::unique("prompt-editor-test");
        let mut text = String::from("Hello {{folder}}");
        let mut time = 0.0;
        let size = vec2(900.0, 900.0);
        let mut frame = |text: &mut String, events: Vec<egui::Event>| {
            let t = &t;
            run_frame(&ctx, size, &mut time, 1.0 / 60.0, events, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    let mut cursor = None;
                    ui.allocate_ui_with_layout(vec2(500.0, 850.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(500.0);
                        cursor = prompt_editor(ui, t, text, 500.0, 850.0, id);
                    });
                    ui.allocate_ui_with_layout(vec2(250.0, 850.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(250.0);
                        prompt_variables(ui, t, text, 250.0, 850.0, cursor, id);
                    });
                });
            })
        };
        let out = frame(&mut text, vec![]);
        let at = rect_of(&painted(&out), "Hello {{folder}}").center();
        for e in click(at, egui::PointerButton::Primary) {
            frame(&mut text, vec![e]);
        }
        let out = frame(&mut text, vec![]);
        let scratch = rect_of(&painted(&out), "{{scratch}}").center();
        for e in click(scratch, egui::PointerButton::Primary) {
            frame(&mut text, vec![e]);
        }
        let out = frame(&mut text, vec![]);
        assert!(text.contains("{{scratch}}"), "{text:?}");
        assert!(painted(&out).iter().any(|(s, _)| s.contains("{{scratch}}")), "the inserted placeholder is drawn");
        assert!(ctx.memory(|m| m.has_focus(id)), "the editor keeps the cursor after inserting");
        let block = rect_of(&painted(&out), "{{#windows}} … {{/windows}}").center();
        for e in click(block, egui::PointerButton::Primary) {
            frame(&mut text, vec![e]);
        }
        frame(&mut text, vec![]);
        assert!(text.contains("{{#windows}}{{/windows}}"), "{text:?}");
        let at = TextEdit::load_state(&ctx, id).and_then(|s| s.cursor.char_range()).unwrap().primary.index.0;
        let open = text.find("{{#windows}}").unwrap() + "{{#windows}}".len();
        assert_eq!(at, text[..open].chars().count(), "the cursor is inside the block");
    }
}
