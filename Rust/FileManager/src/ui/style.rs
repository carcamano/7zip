// ui/style.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Fonts and colors that fit the system.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle,
    Theme, Visuals, epaint::text::VariationCoords,
};

/// The first one that exists is used. macOS supplies other fonts for missing characters.
const FONTS: [&str; 4] = [
    "/System/Library/Fonts/SFNS.ttf",
    "/System/Library/Fonts/HelveticaNeue.ttc",
    "/System/Library/Fonts/Helvetica.ttc",
    "/System/Library/Fonts/Geneva.ttf",
];

pub fn apply(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::empty();
    if let Some(bytes) = FONTS.iter().find_map(|path| std::fs::read(path).ok()) {
        let mut font = FontData::from_owned(bytes);
        // The design of the system font for small text. Without it the letters are too close.
        font.tweak.coords = VariationCoords::new([(b"opsz", 17.0)]);
        fonts.font_data.insert("system".into(), Arc::new(font));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.insert(family, vec!["system".into()]);
        }
    }
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|style| {
        for (kind, size) in [
            (TextStyle::Small, 11.0),
            (TextStyle::Body, 13.0),
            (TextStyle::Button, 13.0),
            (TextStyle::Heading, 16.0),
            (TextStyle::Monospace, 12.5),
        ] {
            style.text_styles.insert(kind, FontId::proportional(size));
        }
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 4.0);
        style.spacing.interact_size.y = 24.0;
    });
    for (theme, mut visuals, accent, focus, panel, field) in [
        (Theme::Light, Visuals::light(), 0x0A_5FD8, 0x00_2F7A, 0xF4_F4F6, 0xFF_FFFF),
        (Theme::Dark, Visuals::dark(), 0x2A_66C8, 0xA8_CCFF, 0x26_2629, 0x1B_1B1D),
    ] {
        let color = |rgb: u32| {
            let [_, r, g, b] = rgb.to_be_bytes();
            Color32::from_rgb(r, g, b)
        };
        visuals.panel_fill = color(panel);
        visuals.window_fill = color(panel);
        visuals.extreme_bg_color = color(field);
        visuals.selection.bg_fill = color(accent);
        visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        let text = color(if theme == Theme::Light { 0x1D_1D1F } else { 0xE8_E8EA });
        for widget in [
            &mut visuals.widgets.noninteractive,
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.fg_stroke.color = text;
            widget.corner_radius = CornerRadius::same(6);
        }
        let light = theme == Theme::Light;
        visuals.error_fg_color = color(if light { 0xB3_261E } else { 0xFF_8A80 });
        visuals.warn_fg_color = color(if light { 0x8A_4B00 } else { 0xFF_C266 });
        // The element with the keyboard focus uses this style.
        visuals.widgets.active.bg_stroke = Stroke::new(2.0, color(focus));
        ctx.set_visuals_of(theme, visuals);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A character that the font does not have is shown as a striped box.
    #[test]
    fn the_font_has_every_symbol_of_the_window() {
        let sources = [
            include_str!("app.rs"),
            include_str!("browser.rs"),
            include_str!("dialogs.rs"),
            include_str!("menu.rs"),
            include_str!("text.rs"),
        ];
        let ctx = egui::Context::default();
        apply(&ctx);
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        let font = FontId::proportional(13.0);
        let missing: String = sources
            .iter()
            .flat_map(|source| source.split("#[cfg(test)]").next())
            .flat_map(str::chars)
            .filter(|c| !c.is_ascii() && !ctx.fonts_mut(|fonts| fonts.has_glyph(&font, *c)))
            .collect();
        assert_eq!(missing, "");
    }
}
