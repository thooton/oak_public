//! Oak's colors (`oak_sdk::theme`) and egui's style from them.

use super::*;
pub(crate) use oak_sdk::theme::{Theme, hex, mix};

pub(crate) fn apply_theme(ctx: &egui::Context, t: &Theme) {
    ctx.set_visuals(visuals(t));
    ctx.all_styles_mut(|s| {
        s.spacing.button_padding = vec2(10.0, if cfg!(target_os = "android") { 7.0 } else { 5.0 });
        // (A finger lands beside a small button more often than a pointer.)
        if cfg!(target_os = "android") {
            s.interaction.interact_radius = 12.0;
        }
        s.spacing.menu_margin = Margin::same(6);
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
