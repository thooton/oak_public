//! Home's Plugins tab, the plugin manager: every library Oak found, with a
//! switch for each plugin, Enable all and Disable all, the plugins folder,
//! Reload (`plugins::reload`: libraries added or changed in the folders
//! load, and the switches apply; lit while there is something to apply,
//! with a row's "Changed on disk"), and Restart to apply once a switch
//! differs from what runs. A click on a row flips its switch; switching
//! one on switches on the plugins it needs. A running plugin with settings
//! (`SettingsSection`s) has a gear on its row, and Settings in its menu,
//! that open its own settings page (`App::plugin_settings_page`). In the
//! Oak look each has a pixel picture (`workbench_icons::of_plugin`), which
//! its menu's Icon changes.

use crate::App;
use crate::look::{BAR_ROOM, list_rows, row_title_color};
use crate::plugins::{self, Found};
use crate::theme::Theme;
use crate::widgets::{clip_width, paint_switch};
use eframe::egui::{self, Align, Align2, Button, FontId, Layout, Rect, RichText, Ui, UiBuilder, vec2};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Home's tab id for the manager (not a plugin id, so no plugin's tab
/// takes its place).
pub(crate) const TAB: &str = "plugin-manager";
/// Nerd Font: a puzzle piece.
pub(crate) const ICON: &str = "\u{f12e}";

const HEAD_H: f32 = 28.0;
const SWITCH: egui::Vec2 = vec2(34.0, 18.0);
/// A row's settings gear, square.
const GEAR: f32 = 26.0;

/// What was asked for in the manager.
#[derive(Default)]
pub(crate) struct Asked {
    /// The settings page of the plugin with this id.
    configure: Option<String>,
    /// A picture for a plugin: its id and the picture's name (empty: the
    /// automatic one).
    icon: Option<(String, String)>,
}

#[oak_macros::by_module]
impl App {
    /// Does what was asked for in the manager.
    pub(crate) fn plugins_asked(&mut self, asked: Asked) {
        if let Some((id, name)) = asked.icon {
            if name.is_empty() {
                self.settings.plugin_icons.remove(&id);
            } else {
                self.settings.plugin_icons.insert(id, name);
            }
            crate::store::save_settings(&self.settings);
        }
        if let Some(id) = asked.configure {
            self.open_plugin_settings(&id);
        }
    }
}

/// The id a row's switch acts on: a plugin's, when the library is one.
fn id_of(f: &Found) -> Option<&str> {
    f.info.as_ref().map(|i| i.id.as_str()).filter(|id| !id.is_empty())
}

/// It runs now.
fn running(f: &Found) -> bool {
    f.info.is_some() && !f.disabled && f.trouble.is_none()
}

/// Where Oak's own plugins folder is (made when opened).
fn folder() -> std::path::PathBuf {
    crate::store::dir().join("plugins")
}

/// What the last Reload did, and when, shown in place of the count for a
/// while.
static LAST: Mutex<Option<(Instant, String)>> = Mutex::new(None);
const SHOW_OUTCOME: Duration = Duration::from_secs(6);

/// A reload's outcome in a line: "Restarted Hello; started Hello C".
fn outcome(c: &plugins::Changes) -> String {
    let mut said = vec![];
    for (verb, names) in [("restarted", &c.restarted), ("started", &c.started), ("stopped", &c.stopped)] {
        if !names.is_empty() {
            said.push(format!("{verb} {}", names.join(", ")));
        }
    }
    if !c.failed.is_empty() {
        said.push(format!("{} didn't start", c.failed.join(", ")));
    }
    let said = said.join("; ");
    let mut chars = said.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Nothing to reload".into(),
    }
}

/// The manager, in `area` (the left cell of Home), with the plugins whose
/// name, id or description has every word of `filter`; `icons` are the
/// pictures picked for them.
pub(crate) fn show(ui: &mut Ui, t: &Theme, area: Rect, filter: &str, icons: &BTreeMap<String, String>) -> Asked {
    // (Changes on disk show without the pointer moving.)
    if !plugins::none_loaded() {
        ui.ctx().request_repaint_after(plugins::DISK_EVERY);
    }
    let found = plugins::found();
    let head = Rect::from_min_max(egui::pos2(area.left() + 12.0, area.top() + 8.0), egui::pos2(area.right() - BAR_ROOM - 8.0, area.top() + 8.0 + if crate::look::narrow() { 2.0 * HEAD_H + 6.0 } else { HEAD_H }));
    let list = Rect::from_min_max(egui::pos2(area.left(), head.bottom() + 6.0), area.max);
    head_row(ui, t, head, &found);
    let mut asked = Asked::default();
    ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
        if found.is_empty() {
            let note = if plugins::none_loaded() { "Started without plugins" } else { "No plugins found" };
            crate::widgets::center_note(ui, t, list, note);
            let sub = format!("Add libraries to {}", folder().display());
            let sub = ui.painter().layout(sub, FontId::proportional(11.5), t.ink4, list.width() - 32.0);
            ui.painter().galley(list.center_top() + vec2(-sub.size().x / 2.0, list.height() / 2.0 + 13.0), sub, t.ink4);
            return;
        }
        let changed = plugins::on_disk().changed;
        let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
        let shown: Vec<&Found> = found
            .iter()
            .filter(|f| {
                let about = f.info.as_ref().map(|i| format!("{} {} {}", plugins::name_of(i), i.id, i.about)).unwrap_or_default();
                let hay = format!("{about} {}", f.path.file_name().unwrap_or_default().to_string_lossy()).to_lowercase();
                words.iter().all(|w| hay.contains(w.as_str()))
            })
            .collect();
        list_rows(ui, t, "home-plugins", shown.len(), "No matching plugins", |ui, i, rect, resp| {
            row(ui, t, shown[i], changed.contains(&shown[i].path), icons, rect, resp, &mut asked);
        });
    });
    asked
}

/// The heading: how many run (or for a while what the last Reload did),
/// then (from the right) the folder, Disable all, Enable all, Reload and,
/// when a switch changed, Restart to apply. On a phone the buttons are under
/// the heading.
fn head_row(ui: &mut Ui, t: &Theme, head: Rect, found: &[Found]) {
    let ids: Vec<String> = found.iter().filter_map(id_of).map(str::to_string).collect();
    let on: Vec<&String> = ids.iter().filter(|id| plugins::enabled(id)).collect();
    let n = found.iter().filter(|f| f.info.is_some()).count();
    let run = found.iter().filter(|f| running(f)).count();
    let pending = plugins::pending();
    let phone = crate::look::narrow();
    let line = if phone { Rect::from_min_max(egui::pos2(head.left(), head.bottom() - HEAD_H), head.max) } else { head };
    ui.scope_builder(UiBuilder::new().max_rect(line).layout(Layout::right_to_left(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if phone {
            ui.spacing_mut().button_padding.x = 7.0;
        }
        let small = |s: &str| RichText::new(s).size(12.0);
        let dirs = plugins::dirs().iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join("\n");
        if ui.button(small("Open folder")).on_hover_text(format!("Plugins are looked for in:\n{dirs}")).clicked() {
            let dir = folder();
            let _ = std::fs::create_dir_all(&dir);
            let _ = oak_sys::desk::open(&dir);
        }
        let all_off = on.is_empty();
        if ui.add_enabled(!all_off, Button::new(small("Disable all"))).clicked() {
            plugins::set_enabled(&ids, false);
        }
        if ui.add_enabled(on.len() < ids.len(), Button::new(small("Enable all"))).clicked() {
            plugins::set_enabled(&ids, true);
        }
        let disk = plugins::on_disk();
        let due = pending || disk.any();
        let reload = if due { Button::new(RichText::new("Reload").size(12.0).color(t.bg)).fill(t.accent) } else { Button::new(small("Reload")) };
        let mut tip = vec!["Loads plugins added or changed in the folders and applies the switches; the others keep running. A plugin replaced or switched off is told to stop, but its library stays in memory until Oak restarts.".to_string()];
        let names = |paths: &[std::path::PathBuf]| paths.iter().map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect::<Vec<_>>().join(", ");
        for (label, paths) in [("New", &disk.added), ("Changed", &disk.changed), ("Removed", &disk.removed)] {
            if !paths.is_empty() {
                tip.push(format!("{label}: {}", names(paths)));
            }
        }
        if ui.add_enabled(!plugins::none_loaded(), reload).on_hover_text(tip.join("\n")).clicked() {
            let changes = plugins::reload();
            *LAST.lock().unwrap() = Some((std::time::Instant::now(), outcome(&changes)));
        }
        if !phone {
            heading(ui, t, n, run, found.len(), pending);
        }
    });
    if phone {
        let line = Rect::from_min_size(head.min, vec2(head.width(), HEAD_H));
        ui.scope_builder(UiBuilder::new().max_rect(line).layout(Layout::right_to_left(Align::Center)), |ui| heading(ui, t, n, run, found.len(), pending));
    }
}

/// How many plugins run, of `n` in `files` libraries, and Restart to apply
/// at its right.
fn heading(ui: &mut Ui, t: &Theme, n: usize, run: usize, files: usize, pending: bool) {
    if pending && ui.button(RichText::new("Restart to apply").size(12.0)).on_hover_text("Starts Oak again with every plugin loaded fresh. Active conversations pause for the restart, then resume.").clicked() {
        crate::update::restart(ui.ctx());
    }
    let last = LAST.lock().unwrap().clone().filter(|(at, _)| at.elapsed() < SHOW_OUTCOME);
    let summary = if let Some((at, said)) = last {
        ui.ctx().request_repaint_after(SHOW_OUTCOME.saturating_sub(at.elapsed()));
        said
    } else if n == 0 && files > 0 {
        format!("{files} librar{}, none a plugin", if files == 1 { "y" } else { "ies" })
    } else {
        format!("{n} plugin{}, {run} running", crate::plural(n))
    };
    // What is left of the row, left aligned.
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        let w = ui.available_width();
        let font = FontId::proportional(12.5);
        ui.label(RichText::new(clip_width(ui, &summary, &font, w)).font(font).color(t.ink3))
            .on_hover_text("A plugin runs with all of Oak's access to this computer: add only those you trust.");
    });
}

/// One library's row: its picture, its name and version, what it is (or why it isn't
/// running), its switch with what a reload will change (`changed`: its
/// file changed since it was loaded), and its settings' gear when it has
/// any.
#[allow(clippy::too_many_arguments)]
fn row(ui: &mut Ui, t: &Theme, f: &Found, changed: bool, icons: &BTreeMap<String, String>, rect: Rect, resp: egui::Response, asked: &mut Asked) {
    let p = ui.painter().clone();
    let y = rect.center().y;
    let (mut x, right) = (rect.left() + 12.0, rect.right() - 12.0);
    let file = f.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let id = id_of(f).map(str::to_string);
    let on = id.as_deref().map(plugins::enabled);
    let lit = running(f) || on == Some(true);
    let bench = crate::workbench::is(t);
    let picked = id.as_ref().and_then(|id| icons.get(id)).map(String::as_str);

    // Its picture, dimmed while it is off.
    if bench {
        let (name, about) = f.info.as_ref().map_or((file.clone(), ""), |i| (plugins::name_of(i), i.about.as_str()));
        let s = crate::workbench_icons::of_plugin(id.as_deref().unwrap_or_default(), &name, about, picked);
        let pic = Rect::from_center_size(egui::pos2(x + 10.0, y), vec2(18.0, 18.0));
        let color = crate::theme::hex(s.color);
        crate::workbench::paint_bits(&p, pic, &s.bits, if lit { color } else { color.gamma_multiply(0.6) });
        x = pic.right() + 12.0;
    }

    // The switch, and left of it what the next start does differently.
    let mut text_right = right;
    if let Some(on) = on {
        let sw = Rect::from_min_size(egui::pos2(right - SWITCH.x, y - SWITCH.y / 2.0), SWITCH);
        paint_switch(&p, t, sw, on, resp.hovered());
        text_right = sw.left() - 12.0;
        let was_on = !f.disabled;
        let note = if on != was_on {
            Some(if on { "On after reload" } else { "Off after reload" })
        } else {
            (changed && on).then_some("Changed on disk")
        };
        if let Some(note) = note {
            let font = FontId::proportional(11.5);
            let r = p.text(egui::pos2(text_right, y), Align2::RIGHT_CENTER, note, font, t.accent);
            text_right = r.left() - 12.0;
        }
    }

    // Its settings, while it runs and has some.
    let has_settings = running(f) && id.as_deref().is_some_and(|id| !plugins::parts().settings_of(id).is_empty());
    let mut configure = false;
    if has_settings {
        let gear = Rect::from_center_size(egui::pos2(text_right - GEAR / 2.0, y), vec2(GEAR, GEAR));
        configure = gear_button(ui, t, gear, id.as_deref().unwrap_or_default());
        text_right = gear.left() - 8.0;
    }

    // Name and version.
    let big = FontId::proportional(14.5);
    let name = f.info.as_ref().map_or(file.clone(), plugins::name_of);
    let color = if lit { row_title_color(t, resp.hovered()) } else { t.ink3 };
    let name = clip_width(ui, &name, &big, (text_right - x).max(0.0));
    let r = p.text(egui::pos2(x, y - 9.0), Align2::LEFT_CENTER, name, big, color);
    if let Some(info) = &f.info
        && !info.version.is_empty()
        && r.right() + 8.0 < text_right
    {
        let small = FontId::proportional(11.5);
        let v = clip_width(ui, &info.version, &small, text_right - r.right() - 8.0);
        p.text(egui::pos2(r.right() + 8.0, y - 8.0), Align2::LEFT_CENTER, v, small, t.ink4);
    }

    // What it is, or why it doesn't run.
    let off_needs: Vec<&str> = match (&f.info, on) {
        (Some(info), Some(true)) => info.needs.iter().filter(|n| !plugins::enabled(n)).map(String::as_str).collect(),
        _ => vec![],
    };
    let (line, line_color) = match (&f.trouble, &f.info) {
        _ if !off_needs.is_empty() => (format!("Needs {}, switched off", off_needs.join(", ")), t.error),
        (Some(why), _) => (format!("Not running: {why}"), t.error),
        (None, _) if f.disabled => (f.info.as_ref().map(|i| i.about.clone()).filter(|a| !a.is_empty()).unwrap_or_else(|| "Off".into()), t.ink4),
        (None, Some(info)) => (info.about.clone(), t.ink3),
        (None, None) => (String::new(), t.ink3),
    };
    let small = FontId::proportional(11.5);
    let line = clip_width(ui, &crate::look::one_line(&line), &small, (text_right - x).max(0.0));
    p.text(egui::pos2(x, y + 11.0), Align2::LEFT_CENTER, line, small, line_color);

    // The tooltip: everything about it, the trouble whole.
    let mut tip = vec![f.path.display().to_string()];
    if let Some(info) = &f.info {
        tip.push(format!("Id: {}", info.id));
        if !info.needs.is_empty() {
            tip.push(format!("Needs: {}", info.needs.join(", ")));
        }
    }
    if let Some(why) = &f.trouble {
        tip.push(format!("Not running: {why}"));
    }
    let resp = resp.on_hover_text(tip.join("\n"));
    resp.context_menu(|ui| {
        if has_settings && ui.button("Settings").clicked() {
            configure = true;
            ui.close();
        }
        if bench
            && let Some(id) = &id
            && let Some(name) = crate::workbench::icon_menu(ui, picked.is_some(), "Automatic")
        {
            asked.icon = Some((id.clone(), name));
            ui.close();
        }
        if ui.button("Open folder").clicked() {
            if let Some(dir) = f.path.parent() {
                let _ = oak_sys::desk::open(dir);
            }
            ui.close();
        }
        if ui.button("Copy path").clicked() {
            ui.ctx().copy_text(f.path.display().to_string());
            ui.close();
        }
    });
    if configure {
        asked.configure = id.clone();
    }
    if resp.clicked()
        && let (Some(id), Some(on)) = (id, on)
    {
        plugins::set_enabled(&[id], !on);
    }
}

/// A row's settings gear in `rect`, lit under the pointer. True when
/// clicked.
fn gear_button(ui: &mut Ui, t: &Theme, rect: Rect, id: &str) -> bool {
    let resp = ui.interact(rect, egui::Id::unique(("plugin-settings-gear", id)), egui::Sense::click());
    let lit = resp.hovered();
    if lit {
        ui.painter().rect_filled(rect, 4.0, t.panel2);
    }
    let color = if lit { t.ink } else { t.ink3 };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, crate::composer::GEAR_ICON, crate::markdown::icon_font(14.0), color);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Settings").clicked()
}
