//! The Workbench look's Conversations and Plugins pages (`workbench.rs`).
//!
//! Conversations is the whole list, full width, with its search, model and
//! order, and the external and cloud ones. Plugins is a
//! search over what plugins add (each a page under this one) and over the
//! plugins themselves, with their switches (`plugins_view`). The accounts
//! aren't here: they are Home's (`App::bench_providers`).

use super::*;
use crate::workbench::{self as wb, Place};

/// A plugin's tile: what it adds to Home.
const TILE_W: f32 = 230.0;
const TILE_H: f32 = 66.0;

/// What a plugin adds: its id, its plugin's, its name, what it is, and
/// whether it is a link.
type Tile = (String, String, String, String, bool);

#[oak_macros::by_module]
impl App {
    pub(crate) fn bench_conversations(&mut self, ui: &mut Ui, t: &Theme) {
        let area = ui.max_rect();
        if self.home_list == home::PHONE_TAB {
            let (body, _) = wb::page_head(ui, t, area, 1100.0, None, "Phone conversations");
            return self.chats_cell(ui, t, Rect::from_min_max(egui::pos2(body.left() - 8.0, body.top()), egui::pos2(body.right() + 12.0, body.bottom() - 8.0)));
        }
        let (body, _) = wb::page_head(ui, t, area, 1100.0, None, "Conversations");
        let external = self.sessions.values().any(|s| s.conv.lock().unwrap().external.is_some());
        // The lists: this machine's, oak-worker's (when there are any) and
        // the cloud's.
        let mut lists = vec![("All", home::LOCAL_TAB)];
        if external {
            lists.push(("External", home::EXTERNAL_TAB));
        }
        lists.push(("Cloud", home::CLOUD_TAB));
        let on = lists.iter().position(|l| l.1 == self.home_list).unwrap_or(0);
        let names: Vec<&str> = lists.iter().map(|l| l.0).collect();
        let i = wb::words(ui, t, body.left_top(), "bench-chat-lists", &names, on).unwrap_or(on);
        self.home_list = lists[i].1.into();
        let list = Rect::from_min_max(egui::pos2(body.left() - 8.0, body.top() + 32.0), egui::pos2(body.right() + 12.0, body.bottom() - 8.0));
        self.chats_cell(ui, t, list);
    }

    pub(crate) fn bench_plugins(&mut self, ui: &mut Ui, t: &Theme) {
        let area = ui.max_rect();
        let (body, _) = wb::page_head(ui, t, area, 860.0, None, "Plugins");
        let field = Rect::from_min_size(body.left_top() + vec2(0.0, 6.0), vec2(body.width(), 36.0));
        home::search_field_as(ui, t, field, &mut self.bench.plugin_filter, "bench-plugin-search", "Search plugins and what they add");
        let words: Vec<String> = self.bench.plugin_filter.split_whitespace().map(str::to_lowercase).collect();
        let has = |texts: &[&str]| {
            let hay = texts.join(" ").to_lowercase();
            words.iter().all(|w| hay.contains(w.as_str()))
        };
        // What they add: each opens as a page under this one (or, for a
        // link, what it opens).
        let mut tiles: Vec<Tile> = vec![(
            crate::mcp_view::TAB.into(),
            String::new(),
            "Protocols".into(),
            "Programs your conversations can work in, such as Blender and the browser".into(),
            false,
        )];
        for tab in plugins::parts().home_tabs.iter().filter(|x| x.shown() && !x.id().is_empty()) {
            tiles.push((tab.id(), tab.of.clone(), tab.label(), tab.tip(), tab.link()));
        }
        tiles.retain(|x| has(&[&x.2, &x.3]));
        let found = plugins::found();
        let mut y = field.bottom() + 22.0;
        if crate::look::narrow() {
            // One of the two at a time: there isn't room for both.
            let tab = Id::unique("bench-plugins-installed");
            let mut installed = ui.data(|d| d.get_temp::<bool>(tab)).unwrap_or(false);
            if let Some(i) = wb::words(ui, t, egui::pos2(body.left(), y - 6.0), "bench-plugins", &["What they add", "Installed"], installed as usize) {
                installed = i == 1;
                ui.data_mut(|d| d.insert_temp(tab, installed));
            }
            y += 34.0;
            let list = Rect::from_min_max(egui::pos2(body.left(), y), egui::pos2(body.right(), body.bottom()));
            if installed {
                self.installed_list(ui, t, list);
            } else {
                ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
                    let shown = ScrollArea::vertical().id_salt("bench-tiles").auto_shrink(false).show(ui, |ui| {
                        let at = ui.max_rect().min;
                        let h = self.plugin_tiles(ui, t, &tiles, &found, at, list.width());
                        ui.allocate_space(vec2(list.width(), h));
                    });
                    oak_render::coast::running_area(ui.ctx(), &shown);
                });
            }
            return;
        }
        if !tiles.is_empty() {
            y += self.plugin_tiles(ui, t, &tiles, &found, egui::pos2(body.left(), y), body.width()) + 16.0;
        }
        wb::bold(ui, egui::pos2(body.left(), y + 8.0), "Installed", 17.0, body.width(), t.ink);
        y += 20.0;
        // (At least a few rows, in a window short for all the tiles.)
        let list = Rect::from_min_max(egui::pos2(body.left() - 12.0, y.min(body.bottom() - 190.0)), egui::pos2(body.right() + 20.0, body.bottom() - 8.0));
        self.installed_list(ui, t, list);
    }

    fn installed_list(&mut self, ui: &mut Ui, t: &Theme, list: Rect) {
        let filter = self.bench.plugin_filter.clone();
        let icons = &self.settings.plugin_icons;
        let asked = ui.scope_builder(UiBuilder::new().max_rect(list), |ui| crate::plugins_view::show(ui, t, list, &filter, icons)).inner;
        self.plugins_asked(asked);
    }

    /// The tiles of what plugins add, from `at`, `width` wide; how tall they
    /// are.
    fn plugin_tiles(&mut self, ui: &mut Ui, t: &Theme, tiles: &[Tile], found: &[plugins::Found], at: egui::Pos2, width: f32) -> f32 {
        let gap = 8.0;
        let cols = ((width + gap) / (TILE_W + gap)).floor().max(1.0) as usize;
        let w = (width - gap * (cols - 1) as f32) / cols as f32;
        for (i, (id, of, label, tip, link)) in tiles.iter().enumerate() {
            let r = Rect::from_min_size(egui::pos2(at.x + (i % cols) as f32 * (w + gap), at.y + (i / cols) as f32 * (TILE_H + gap)), vec2(w, TILE_H));
            let resp = ui.interact(r, Id::unique(("bench-tile", id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let lit = resp.hovered();
            ui.painter().rect(r, wb::R, if lit { wb::hover() } else { t.bg }, Stroke::new(1.0, if lit { t.ink4 } else { t.line }), egui::StrokeKind::Inside);
            // The same picture as its plugin's row below, unless it has its own.
            let s = crate::workbench_icons::of_page(id).unwrap_or_else(|| {
                let info = found.iter().filter_map(|f| f.info.as_ref()).find(|i| i.id == *of);
                let (name, about) = info.map_or((label.clone(), tip.as_str()), |i| (plugins::name_of(i), i.about.as_str()));
                crate::workbench_icons::of_plugin(of, &name, about, self.settings.plugin_icons.get(of).map(String::as_str))
            });
            wb::paint_bits(ui.painter(), Rect::from_center_size(egui::pos2(r.left() + 26.0, r.center().y), vec2(18.0, 18.0)), &s.bits, crate::theme::hex(s.color));
            let x = r.left() + 50.0;
            wb::bold(ui, egui::pos2(x, r.center().y - 10.0), label, 14.5, r.right() - 12.0 - x, t.ink);
            wb::text(ui, egui::pos2(x, r.center().y + 10.0), tip, 12.5, r.right() - 12.0 - x, t.ink3);
            if resp.on_hover_text(tip).clicked() {
                self.open_tile(id, *link);
            }
        }
        tiles.len().div_ceil(cols) as f32 * (TILE_H + gap)
    }

    /// Opens what a tile stands for: a page under Plugins, a page of its
    /// own, or a tab.
    pub(crate) fn open_tile(&mut self, id: &str, link: bool) {
        if !link {
            self.bench.place = Place::Under(id.to_string());
            return;
        }
        let Some(tab) = plugins::parts().home_tabs.iter().find(|x| x.link() && x.id() == id).cloned() else { return };
        if tab.page() {
            self.plugin_go_page(id);
        } else {
            self.open(id.to_string());
        }
    }

    /// A plugin's Home tab, or Protocols, as a page under Plugins.
    pub(crate) fn bench_under(&mut self, ui: &mut Ui, t: &Theme, id: &str) {
        let area = ui.max_rect();
        let name = plugins::parts().home_tabs.iter().find(|x| x.id() == id && !x.link()).map(|x| x.label());
        if name.is_none() && id != crate::mcp_view::TAB {
            // (Its plugin is gone.)
            self.bench.place = Place::Plugins;
            return;
        }
        let (body, back) = wb::page_head(ui, t, area, 1400.0, Some("Plugins"), &name.unwrap_or_else(|| "Protocols".into()));
        if back {
            self.bench.place = Place::Plugins;
            return;
        }
        self.home_list = id.to_string();
        let cell = Rect::from_min_max(body.min + vec2(0.0, 6.0), body.max - vec2(0.0, 8.0));
        self.chats_cell(ui, t, cell);
    }
}
