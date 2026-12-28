//! Core egui rendering, Liquid Glass shaders, Antigravity geometry, Workbench
//! theme primitives, shared widgets, virtual scrolling, find, markdown, and
//! embedded fonts for Oak.

pub mod autoscroll;
pub mod find;
pub mod glass;
pub mod gravity;
pub mod look;
pub mod markdown;
pub mod view;
pub mod vlist;
pub mod widgets;
pub mod workbench_theme;

pub(crate) use oak_sdk::hash_of;
pub(crate) use oak_sdk::theme::Theme;
pub(crate) use oak_sys::QuickHasher;
pub(crate) use oak_visuals::{copy_menu, highlight, select, text_menu};
pub(crate) use workbench_theme as workbench;

pub(crate) mod home {
    pub const HOME_HEAD: f32 = crate::look::HOME_HEAD;
}

pub(crate) mod theme {
    pub use crate::visuals;
    pub use oak_sdk::theme::{Theme, hex, mix};
}

use eframe::egui::{self, Color32, CornerRadius, Stroke};
use oak_sdk::theme::mix;

/// egui's colors from `t` (also a look's scope's: `view::look_scope`).
pub fn visuals(t: &Theme) -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    v.dark_mode = true;
    v.panel_fill = t.bg;
    v.window_fill = t.panel;
    v.extreme_bg_color = t.panel;
    v.faint_bg_color = t.panel;
    v.code_bg_color = t.panel2;
    v.override_text_color = Some(t.ink);
    v.hyperlink_color = t.accent;
    v.window_stroke = Stroke::new(1.0, t.line);
    v.selection.bg_fill = t.accent.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, t.ink);
    v.text_cursor.stroke = Stroke::new(2.0, t.accent);
    v.window_corner_radius = CornerRadius::ZERO;
    v.menu_corner_radius = CornerRadius::ZERO;
    for (w, fill, stroke) in [
        (&mut v.widgets.noninteractive, t.bg, t.line),
        (&mut v.widgets.inactive, t.panel, t.line),
        (&mut v.widgets.hovered, t.panel2, t.ink3),
        (&mut v.widgets.active, t.panel2, t.accent),
        (&mut v.widgets.open, t.panel2, t.accent),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0, stroke);
        w.fg_stroke = Stroke::new(1.0, t.ink);
        w.corner_radius = CornerRadius::ZERO;
        w.expansion = 0.0;
    }
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, t.ink);
    if glass::is(t) {
        v.selection.bg_fill = glass::SELECT;
        v.window_shadow = egui::Shadow::NONE;
        v.popup_shadow = egui::Shadow::NONE;
    }
    if gravity::is(t) {
        v.window_corner_radius = CornerRadius::same(14);
        v.menu_corner_radius = CornerRadius::same(10);
        v.window_shadow = egui::Shadow {
            offset: [0, 10],
            blur: 32,
            spread: 0,
            color: Color32::from_black_alpha(140),
        };
        v.popup_shadow = egui::Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(110),
        };
        v.selection.bg_fill = t.accent.gamma_multiply(0.30);
        v.extreme_bg_color = mix(t.bg, t.ink, 0.03);
        for w in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = CornerRadius::same(8);
        }
        v.widgets.inactive.bg_fill = mix(t.bg, t.ink, 0.07);
        v.widgets.inactive.weak_bg_fill = v.widgets.inactive.bg_fill;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::TRANSPARENT);
        v.widgets.hovered.bg_fill = mix(t.bg, t.ink, 0.12);
        v.widgets.hovered.weak_bg_fill = v.widgets.hovered.bg_fill;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, t.line);
    }
    if workbench_theme::is(t) {
        workbench_theme::visuals(&mut v, t);
    }
    v
}
