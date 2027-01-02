//! Oak's look: its constants, colors and egui visuals.
//! Re-exported by `oak::workbench`.

use eframe::egui::{self, Color32};
use oak_sdk::theme::{Theme, hex};

/// The font it starts with (`markdown::NIPHRA`).
pub const FONT: &str = "niphra";

pub const ACCENT: u32 = 0xb9d49e;
/// Dark ink on the accent: the logo's oak.
pub const ACCENT_INK: u32 = 0x20281a;

/// Its corners.
pub const R: f32 = 6.0;

/// The corners of a box that would have `r`: small, and all alike.
pub fn round(r: f32) -> f32 {
    r.min(R)
}

/// `round` as egui's corner radius.
pub fn radius(r: f32) -> egui::CornerRadius {
    egui::CornerRadius::same(round(r).round() as u8)
}

/// The title bar's height.
pub const TITLE_H: f32 = 44.0;
/// Default session-info panel width (`workbench_info`).
pub const INFO_WIDTH: f32 = 340.0;
/// Number of pinned conversations on Workbench Home.
pub const PINS: usize = 6;

/// Six independent slots. On disk, keep the old list-of-strings format:
/// an empty string is a skipped slot and trailing empty slots are omitted.
#[derive(Clone, Default, serde::Deserialize, serde::Serialize)]
#[serde(from = "Vec<String>", into = "Vec<String>")]
pub struct HomePins([String; PINS]);

impl From<Vec<String>> for HomePins {
    fn from(ids: Vec<String>) -> Self {
        let mut pins = Self::default();
        for (i, id) in ids.into_iter().take(PINS).enumerate() {
            if !id.is_empty() && !pins.contains(&id) {
                pins.0[i] = id;
            }
        }
        pins
    }
}

impl From<HomePins> for Vec<String> {
    fn from(pins: HomePins) -> Self {
        let mut ids = Vec::from(pins.0);
        ids.truncate(ids.iter().rposition(|id| !id.is_empty()).map_or(0, |i| i + 1));
        ids
    }
}

impl HomePins {
    pub fn at(&self, i: usize) -> Option<&str> {
        let id = &self.0[i];
        (!id.is_empty()).then_some(id.as_str())
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        (0..PINS).filter_map(|i| self.at(i))
    }

    pub fn slot_of(&self, id: &str) -> Option<usize> {
        (0..PINS).find(|&i| self.at(i) == Some(id))
    }

    pub fn contains(&self, id: &str) -> bool {
        self.slot_of(id).is_some()
    }

    pub fn free(&self) -> Option<usize> {
        self.0.iter().position(String::is_empty)
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let Some(i) = self.slot_of(id) else { return false };
        self.0[i].clear();
        true
    }

    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        for id in &mut self.0 {
            if !id.is_empty() && !keep(id) {
                id.clear();
            }
        }
    }

    pub fn put(&mut self, id: &str, slot: usize) -> bool {
        if let Some(from) = self.slot_of(id) {
            self.0.swap(from, slot);
        } else if let Some(free) = (0..PINS)
            .filter(|&i| self.0[i].is_empty())
            .min_by_key(|&i| i.abs_diff(slot))
        {
            self.0.swap(free, slot);
            self.0[slot] = id.to_string();
        } else {
            return false;
        }
        true
    }
}

/// The title bar and the tab strip, darker than the page.
pub fn band() -> Color32 {
    hex(0x161616)
}

/// The row of the place or conversation shown, and one under the pointer.
pub fn selected() -> Color32 {
    hex(0x3a3a3a)
}

pub fn hover() -> Color32 {
    hex(0x2c2c2c)
}

/// egui's widgets in this look.
pub fn visuals(v: &mut egui::Visuals, t: &Theme) {
    let r = egui::CornerRadius::same(R as u8);
    v.window_corner_radius = r;
    v.menu_corner_radius = r;
    v.window_fill = hex(0x242424);
    v.extreme_bg_color = hex(0x222222);
    v.window_shadow = egui::Shadow {
        offset: [0, 8],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(130),
    };
    v.popup_shadow = egui::Shadow {
        offset: [0, 6],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(110),
    };
    v.selection.bg_fill = t.accent.gamma_multiply(0.28);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = r;
    }
}
