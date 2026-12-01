//! Colors and style.

use egui::{Color32, FontFamily, FontId, TextStyle};

pub const BG: Color32 = Color32::from_rgb(14, 15, 19);
pub const BAR: Color32 = Color32::from_rgb(20, 21, 27);
pub const CARD: Color32 = Color32::from_rgb(26, 27, 34);
pub const CARD_HOVER: Color32 = Color32::from_rgb(34, 36, 45);
pub const TEXT: Color32 = Color32::from_rgb(222, 224, 230);
pub const MUTED: Color32 = Color32::from_rgb(140, 144, 156);
pub const ACCENT: Color32 = Color32::from_rgb(245, 184, 61);
pub const LIVE: Color32 = Color32::from_rgb(232, 65, 66);

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.panel_fill = BG;
        v.window_fill = BAR;
        v.extreme_bg_color = Color32::from_rgb(10, 10, 13);
        v.override_text_color = Some(TEXT);
        v.hyperlink_color = ACCENT;
        v.selection.bg_fill = ACCENT.linear_multiply(0.35);
        v.widgets.hovered.bg_stroke.color = ACCENT.linear_multiply(0.6);
        style
            .text_styles
            .insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
        style.text_styles.insert(
            TextStyle::Small,
            FontId::new(11.5, FontFamily::Proportional),
        );
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    });
}

/// Readable username color on a dark background: Twitch colors are kept, very dark ones are
/// lightened; users without a color get a stable color derived from their login.
pub fn name_color(color: Option<[u8; 3]>, login: &str) -> Color32 {
    let [r, g, b] = color.unwrap_or_else(|| {
        const PALETTE: [[u8; 3]; 8] = [
            [255, 105, 97],
            [119, 221, 119],
            [137, 207, 240],
            [253, 253, 150],
            [255, 179, 71],
            [203, 153, 201],
            [64, 224, 208],
            [255, 154, 162],
        ];
        let h = login
            .bytes()
            .fold(5381u32, |h, c| h.wrapping_mul(33) ^ c as u32);
        PALETTE[h as usize % PALETTE.len()]
    });
    let luma = 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
    if luma < 90.0 {
        let k = 0.55;
        let lift = |c: u8| (c as f32 + (255.0 - c as f32) * k) as u8;
        Color32::from_rgb(lift(r), lift(g), lift(b))
    } else {
        Color32::from_rgb(r, g, b)
    }
}
