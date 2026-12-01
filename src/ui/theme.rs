//! Design tokens: colors, type, spacing, radii and shadows. `docs/DESIGN.md` explains them.

use egui::epaint::text::VariationCoords;
use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId, RichText, Shadow, TextStyle};

/// The one accent (amber): primary actions, the active state, focus. Dark ink on it.
pub const ACCENT: Color32 = Color32::from_rgb(0xf5, 0xb8, 0x3d);
pub const ON_ACCENT: Color32 = Color32::from_rgb(0x1a, 0x14, 0x06);
/// Live: only the small dot and pill that say a channel is live.
pub const LIVE: Color32 = Color32::from_rgb(0xe8, 0x41, 0x42);

/// Primary text.
pub const TEXT: Color32 = Color32::from_rgb(0xf1, 0xf2, 0xf4);
/// Secondary text (>= 4.5:1 on glass).
pub const MUTED: Color32 = Color32::from_rgb(0xb8, 0xbd, 0xc6);

/// Ground under everything when no image is available.
pub const GROUND: Color32 = Color32::from_rgb(0x0d, 0x0e, 0x12);
/// Laid over the window background image.
pub const BG_VEIL: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 80);
/// Laid over the frosted image under glass.
pub const VEIL: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 110);
/// How much of the frosted image stays visible under glass (multiplied).
pub const GLASS_SAMPLE: Color32 = Color32::from_gray(225);
/// Glass tint over the frosted image.
pub const GLASS: Color32 = Color32::from_rgba_premultiplied(8, 9, 11, 110);
/// The frosted copy is pulled this far toward [`GROUND`] before use, which caps highlights so
/// text keeps its contrast over a white studio wall.
pub const FROST_PULL: f32 = 0.3;
/// Denser glass for menus, dialogs and the title bar chips.
pub const GLASS_DENSE: Color32 = Color32::from_rgba_premultiplied(17, 18, 23, 225);
pub const GLASS_EDGE: Color32 = Color32::from_rgba_premultiplied(30, 30, 30, 30);
pub const SHEEN: u8 = 14;
/// Raised tiles inside glass: card bodies, chat composer.
pub const SURFACE: Color32 = Color32::from_rgba_premultiplied(18, 18, 18, 18);
/// Text fields, pills, segmented controls.
pub const CONTROL: Color32 = Color32::from_rgba_premultiplied(17, 17, 17, 17);
pub const CONTROL_EDGE: Color32 = Color32::from_rgba_premultiplied(15, 15, 15, 15);
pub const HOVER: Color32 = Color32::from_rgba_premultiplied(14, 14, 14, 14);
pub const HAIRLINE: Color32 = Color32::from_rgba_premultiplied(16, 16, 16, 16);

// Spacing scale (points).
pub const S1: f32 = 4.0;
pub const S2: f32 = 8.0;
pub const S3: f32 = 12.0;
pub const S4: f32 = 16.0;
pub const S5: f32 = 20.0;
pub const S6: f32 = 24.0;

// Corner radii.
pub const R_CARD: u8 = 28;
pub const R_PANEL: u8 = 22;
pub const R_TILE: u8 = 16;
pub const R_VIDEO: u8 = 16;
pub const R_CONTROL: u8 = 14;
pub const R_PILL: u8 = 255;

/// Height of the title bar.
pub const TITLE_BAR: f32 = 56.0;

// Font weights (Inter is a variable font).
pub const LIGHT: f32 = 300.0;
pub const REGULAR: f32 = 400.0;
pub const MEDIUM: f32 = 500.0;
pub const SEMIBOLD: f32 = 600.0;
pub const BOLD: f32 = 680.0;

pub fn shadow() -> Shadow {
    Shadow { offset: [0, 20], blur: 56, spread: 0, color: Color32::from_black_alpha(120) }
}

/// The small shadow under chips and cards.
pub fn chip_shadow() -> Shadow {
    Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(70) }
}

pub fn apply(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts
        .font_data
        .insert("Inter".into(), FontData::from_static(include_bytes!("../../assets/fonts/Inter.ttf")).into());
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "Inter".into());
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.panel_fill = Color32::TRANSPARENT;
        v.window_fill = GLASS_DENSE;
        v.window_stroke = egui::Stroke::new(1.0, GLASS_EDGE);
        v.window_corner_radius = egui::CornerRadius::same(R_TILE);
        v.window_shadow = shadow();
        v.popup_shadow = chip_shadow();
        v.menu_corner_radius = egui::CornerRadius::same(R_CONTROL);
        v.extreme_bg_color = CONTROL;
        v.faint_bg_color = CONTROL;
        v.override_text_color = Some(TEXT);
        v.weak_text_color = Some(MUTED);
        v.hyperlink_color = ACCENT;
        v.selection.bg_fill = ACCENT.linear_multiply(0.35);
        v.selection.stroke = egui::Stroke::new(1.0, TEXT);
        v.text_cursor.stroke = egui::Stroke::new(2.0, ACCENT);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = egui::CornerRadius::same(R_CONTROL);
        }
        v.widgets.inactive.weak_bg_fill = CONTROL;
        v.widgets.inactive.bg_fill = CONTROL;
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, CONTROL_EDGE);
        v.widgets.hovered.weak_bg_fill = SURFACE;
        v.widgets.hovered.bg_fill = SURFACE;
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, ACCENT.linear_multiply(0.45));
        v.widgets.active.weak_bg_fill = SURFACE;
        v.widgets.open.weak_bg_fill = SURFACE;
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, HAIRLINE);
        v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, TEXT);
        v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, TEXT);
        v.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, TEXT);
        style.text_styles.insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
        style.text_styles.insert(TextStyle::Button, FontId::new(13.5, FontFamily::Proportional));
        style.text_styles.insert(TextStyle::Small, FontId::new(11.5, FontFamily::Proportional));
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.menu_margin = egui::Margin::same(8);
        style.interaction.selectable_labels = false;
    });
}

/// Inter at `size` and `weight`, as a `RichText`.
pub fn text(s: impl Into<String>, size: f32, weight: f32) -> RichText {
    let mut t = RichText::new(s).size(size).variation(*b"wght", weight);
    if size >= 20.0 {
        t = t.extra_letter_spacing(-0.02 * size);
    }
    t
}

/// A one-line layout job for painting text directly.
pub fn job(s: impl Into<String>, size: f32, weight: f32, color: Color32) -> LayoutJob {
    let mut format = TextFormat::simple(FontId::proportional(size), color);
    format.coords = VariationCoords::new([(*b"wght", weight)]);
    if size >= 20.0 {
        format.extra_letter_spacing = -0.02 * size;
    }
    LayoutJob::single_section(s.into(), format)
}

/// Readable username color on dark glass: Twitch colors are kept, dark ones are lifted until
/// they reach 4.5:1; users without a color get a stable color derived from their login.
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
        let h = login.bytes().fold(5381u32, |h, c| h.wrapping_mul(33) ^ c as u32);
        PALETTE[h as usize % PALETTE.len()]
    });
    let mut c = Color32::from_rgb(r, g, b);
    let bg = Color32::from_rgb(0x1c, 0x1d, 0x22);
    let mut k = 0.0;
    while contrast(c, bg) < 4.5 && k < 1.0 {
        k += 0.08;
        let lift = |v: u8| (v as f32 + (255.0 - v as f32) * k) as u8;
        c = Color32::from_rgb(lift(r), lift(g), lift(b));
    }
    c
}

/// WCAG 2 relative luminance of an opaque color.
pub fn luminance(c: Color32) -> f32 {
    let f = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

/// WCAG 2 contrast ratio between two opaque colors.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// `top` (premultiplied) composited over opaque `base`.
pub fn over(base: Color32, top: Color32) -> Color32 {
    let a = top.a() as f32 / 255.0;
    let mix = |b: u8, t: u8| (t as f32 + b as f32 * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(mix(base.r(), top.r()), mix(base.g(), top.g()), mix(base.b(), top.b()))
}

/// What glass looks like over a frosted image pixel.
pub fn glass_over(image: Color32) -> Color32 {
    let image = pull_to_ground(image);
    let m = |a: u8, b: u8| ((a as u16 * b as u16) / 255) as u8;
    let sampled = Color32::from_rgb(m(image.r(), GLASS_SAMPLE.r()), m(image.g(), GLASS_SAMPLE.g()), m(image.b(), GLASS_SAMPLE.b()));
    over(over(sampled, VEIL), GLASS)
}

/// See [`FROST_PULL`].
pub fn pull_to_ground(c: Color32) -> Color32 {
    let mix = |a: u8, g: u8| (a as f32 + (g as f32 - a as f32) * FROST_PULL).round() as u8;
    Color32::from_rgb(mix(c.r(), GROUND.r()), mix(c.g(), GROUND.g()), mix(c.b(), GROUND.b()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_on_glass_meets_wcag_aa() {
        // Frosted stream thumbnails range from near-black to a bright white studio.
        for image in [Color32::from_gray(10), Color32::from_rgb(120, 90, 160), Color32::from_gray(250)] {
            let glass = glass_over(image);
            for (name, bg) in [("glass", glass), ("surface", over(glass, SURFACE))] {
                assert!(contrast(TEXT, bg) >= 7.0, "text on {name} over {image:?}: {:.2}", contrast(TEXT, bg));
                assert!(contrast(MUTED, bg) >= 4.5, "muted on {name} over {image:?}: {:.2}", contrast(MUTED, bg));
            }
        }
    }

    #[test]
    fn accent_and_live_are_readable() {
        assert!(contrast(ON_ACCENT, ACCENT) >= 7.0);
        assert!(contrast(Color32::WHITE, LIVE) >= 3.0, "LIVE pill text is bold 11 px caps");
    }

    #[test]
    fn dark_name_colors_are_lifted() {
        let bg = Color32::from_rgb(0x1c, 0x1d, 0x22);
        assert!(contrast(name_color(Some([10, 10, 40]), "x"), bg) >= 4.5);
        assert_eq!(name_color(Some([255, 105, 97]), "x"), Color32::from_rgb(255, 105, 97));
    }
}
