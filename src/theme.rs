//! Themes (colors: `oak_sdk::theme`; Oak's own, Liquid Glass and
//! Antigravity are built in, plugins add others) and egui's style from
//! them. Antigravity (`gravity.rs`) also rounds egui's corners and pads its
//! buttons more.

use super::*;
pub(crate) use oak_sdk::theme::{Theme, hex, mix};

/// The id of Oak's own theme (jet black, white, oak green).
pub(crate) const OAK: &str = "oak";

/// The id of Liquid Glass (`glass`: Antigravity's colors, as glass).
pub(crate) const GLASS: &str = crate::glass::ID;

/// The id of Antigravity (`antigravity`: the Hub's look, its shapes and
/// layout too).
pub(crate) const GRAVITY: &str = crate::gravity::ID;

/// The id of the Workbench look (`workbench`: the default).
pub(crate) const WORKBENCH: &str = crate::workbench::ID;

/// The themes Settings offers: the Workbench look, Oak's own, Liquid Glass, Antigravity, then
/// the plugins', as (id, name).
pub(crate) fn themes() -> Vec<(String, String)> {
    let mut list = vec![
        (WORKBENCH.to_string(), crate::workbench::NAME.to_string()),
        (OAK.to_string(), "Oak Classic".to_string()),
        (GLASS.to_string(), crate::glass::NAME.to_string()),
        (GRAVITY.to_string(), crate::gravity::NAME.to_string()),
    ];
    list.extend(crate::plugins::parts().themes.iter().map(|d| (d.id(), d.name())).filter(|(id, _)| id != OAK && id != GLASS && id != GRAVITY && id != WORKBENCH));
    list
}

/// The theme with this id: a built-in one for its id; Oak's own for an
/// unknown one, or one whose plugin isn't loaded (the setting keeps the id,
/// for when it is).
pub(crate) fn theme(id: &str) -> Theme {
    if id == GLASS {
        return crate::glass::theme();
    }
    if id == GRAVITY {
        return crate::gravity::theme();
    }
    if id == WORKBENCH {
        return crate::workbench::theme();
    }
    crate::plugins::parts().themes.iter().find(|d| id != OAK && d.id() == id).map_or_else(Theme::oak, |d| d.theme())
}

pub(crate) fn apply_theme(ctx: &egui::Context, t: &Theme) {
    ctx.set_visuals(visuals(t));
    // Antigravity's buttons are roomier, as the Hub's are.
    let round = crate::gravity::is(t);
    ctx.all_styles_mut(|s| {
        s.spacing.button_padding = if round { vec2(12.0, 6.0) } else { vec2(10.0, if cfg!(target_os = "android") { 7.0 } else { 5.0 }) };
        // (A finger lands beside a small button more often than a pointer.)
        if cfg!(target_os = "android") {
            s.interaction.interact_radius = 12.0;
        }
        s.spacing.menu_margin = if round { Margin::same(8) } else { Margin::same(6) };
    });
}

pub(crate) use oak_render::visuals;

pub(crate) fn setup_style(ctx: &egui::Context) {
    ctx.all_styles_mut(|s| {
        use egui::TextStyle::*;
        // IBM Plex Sans throughout; the Monospace style is for code.
        for (style, size) in [(Small, 11.5), (Body, 14.0), (Button, 13.5), (Heading, 21.0)] {
            s.text_styles.insert(style, FontId::proportional(size));
        }
        s.text_styles.insert(Monospace, markdown::code_font(13.0));
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
    });
    // The wheel scrolls as far per notch as a browser does.
    ctx.options_mut(|o| o.input_options.line_scroll_speed = wheel_notch());
}
