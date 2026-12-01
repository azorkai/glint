//! Small drawn pieces: icons, pills, buttons, avatars.

use egui::epaint::PathStroke;
use egui::{Align2, Color32, CornerRadius, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2};

use super::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    ArrowUp,
    Back,
    Search,
    Play,
    Pause,
    Volume,
    Muted,
    Fullscreen,
    Chat,
    Minimize,
    Maximize,
    Restore,
    Close,
}

/// Draws `icon` centered on `c`, `s` points wide, with a thin round stroke.
pub fn paint_icon(p: &Painter, icon: Icon, c: Pos2, s: f32, color: Color32) {
    let w = (s / 10.0).max(1.4);
    let stroke = Stroke::new(w, color);
    let h = s / 2.0;
    let pt = |x: f32, y: f32| c + Vec2::new(x * h, y * h);
    let poly = |pts: Vec<Pos2>| {
        p.add(Shape::line(pts, PathStroke::new(w, color)));
    };
    match icon {
        Icon::ArrowUp => {
            p.line_segment([pt(0.0, 0.8), pt(0.0, -0.8)], stroke);
            poly(vec![pt(-0.65, -0.15), pt(0.0, -0.8), pt(0.65, -0.15)]);
        }
        Icon::Back => poly(vec![pt(0.35, -0.75), pt(-0.4, 0.0), pt(0.35, 0.75)]),
        Icon::Search => {
            p.circle_stroke(pt(-0.15, -0.15), h * 0.55, stroke);
            p.line_segment([pt(0.28, 0.28), pt(0.8, 0.8)], stroke);
        }
        Icon::Play => {
            p.add(Shape::convex_polygon(vec![pt(-0.45, -0.75), pt(0.8, 0.0), pt(-0.45, 0.75)], color, Stroke::NONE));
        }
        Icon::Pause => {
            for x in [-0.4, 0.4] {
                let r = Rect::from_center_size(pt(x, 0.0), Vec2::new(h * 0.36, h * 1.5));
                p.rect_filled(r, CornerRadius::same(1), color);
            }
        }
        Icon::Volume | Icon::Muted => {
            p.add(Shape::convex_polygon(
                vec![pt(-0.85, -0.3), pt(-0.45, -0.3), pt(0.05, -0.75), pt(0.05, 0.75), pt(-0.45, 0.3), pt(-0.85, 0.3)],
                color,
                Stroke::NONE,
            ));
            if icon == Icon::Muted {
                p.line_segment([pt(0.35, -0.3), pt(0.85, 0.3)], stroke);
                p.line_segment([pt(0.35, 0.3), pt(0.85, -0.3)], stroke);
            } else {
                let arc = |r: f32| {
                    let pts = (0..=12)
                        .map(|i| {
                            let a = -0.85 + i as f32 / 12.0 * 1.7;
                            pt(0.05, 0.0) + Vec2::angled(a) * r * h
                        })
                        .collect();
                    poly(pts);
                };
                arc(0.45);
                arc(0.8);
            }
        }
        Icon::Fullscreen => {
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                poly(vec![pt(0.8 * sx, 0.3 * sy), pt(0.8 * sx, 0.8 * sy), pt(0.3 * sx, 0.8 * sy)]);
            }
        }
        Icon::Chat => {
            let r = Rect::from_min_max(pt(-0.85, -0.7), pt(0.85, 0.45));
            p.rect_stroke(r, CornerRadius::same((h * 0.35) as u8), stroke, egui::StrokeKind::Middle);
            poly(vec![pt(-0.35, 0.45), pt(-0.5, 0.85), pt(0.05, 0.45)]);
        }
        Icon::Minimize => {
            p.line_segment([pt(-0.7, 0.0), pt(0.7, 0.0)], stroke);
        }
        Icon::Maximize => {
            let r = Rect::from_center_size(c, Vec2::splat(h * 1.55));
            p.rect_stroke(r, CornerRadius::same(1), stroke, egui::StrokeKind::Middle);
        }
        Icon::Restore => {
            let r = Rect::from_center_size(pt(-0.18, 0.18), Vec2::splat(h * 1.2));
            p.rect_stroke(r, CornerRadius::same(1), stroke, egui::StrokeKind::Middle);
            poly(vec![pt(-0.35, -0.55), pt(0.6, -0.55), pt(0.6, 0.35)]);
        }
        Icon::Close => {
            p.line_segment([pt(-0.6, -0.6), pt(0.6, 0.6)], stroke);
            p.line_segment([pt(-0.6, 0.6), pt(0.6, -0.6)], stroke);
        }
    }
}

pub enum RoundStyle {
    /// Accent fill, dark glyph: send.
    Accent,
    /// A quiet disc that brightens on hover: player controls.
    Soft,
    /// Transparent until hovered: title bar.
    Quiet,
    /// Title bar close button: turns red on hover.
    Close,
}

/// A round icon button with a short hover fade. `label` is its accessible name and tooltip.
pub fn round_button(ui: &mut Ui, icon: Icon, diameter: f32, style: RoundStyle, enabled: bool, label: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(diameter), if enabled { Sense::click() } else { Sense::hover() });
    let name = label.to_owned();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &name));
    let t = ui.ctx().animate_bool_with_time(response.id.with("hover"), enabled && response.hovered(), 0.12);
    let press = if response.is_pointer_button_down_on() { 0.94 } else { 1.0 };
    let r = diameter / 2.0 * press;
    let c = rect.center();
    let p = ui.painter();
    let glyph = diameter * 0.4;
    let ink = if enabled { theme::TEXT } else { theme::MUTED.gamma_multiply(0.6) };
    match style {
        RoundStyle::Accent => {
            let fill = if enabled { theme::ACCENT.lerp_to_gamma(Color32::from_rgb(0xff, 0xcb, 0x60), t) } else { Color32::from_white_alpha(18) };
            p.circle_filled(c, r, fill);
            paint_icon(p, icon, c, glyph, if enabled { theme::ON_ACCENT } else { theme::MUTED });
        }
        RoundStyle::Soft => {
            p.circle_filled(c, r, theme::CONTROL.lerp_to_gamma(Color32::from_white_alpha(40), t));
            paint_icon(p, icon, c, glyph, ink);
        }
        RoundStyle::Quiet => {
            if t > 0.0 {
                p.circle_filled(c, r, theme::SURFACE.gamma_multiply(t * 1.6));
            }
            paint_icon(p, icon, c, glyph * 0.9, ink.gamma_multiply(0.85 + 0.15 * t));
        }
        RoundStyle::Close => {
            let red = Color32::from_rgb(0xd9, 0x3f, 0x3a);
            if t > 0.0 {
                p.circle_filled(c, r, red.gamma_multiply(t));
            }
            paint_icon(p, icon, c, glyph * 0.9, ink.gamma_multiply(0.85 + 0.15 * t).lerp_to_gamma(Color32::WHITE, t));
        }
    }
    let response = if enabled { response.on_hover_cursor(egui::CursorIcon::PointingHand) } else { response };
    response.on_hover_text(label)
}

/// The primary action: an accent pill with dark text.
pub fn primary_button(ui: &mut Ui, label: &str) -> Response {
    ui.add(
        egui::Button::new(theme::text(label, 13.5, theme::SEMIBOLD).color(theme::ON_ACCENT))
            .fill(theme::ACCENT)
            .stroke(Stroke::NONE)
            .corner_radius(theme::R_PILL)
            .min_size(Vec2::new(0.0, 34.0)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Everything else: a quiet frosted pill.
pub fn secondary_button(ui: &mut Ui, label: &str) -> Response {
    ui.add(
        egui::Button::new(theme::text(label, 13.5, theme::MEDIUM).color(theme::TEXT))
            .fill(theme::CONTROL)
            .stroke(Stroke::new(1.0, theme::CONTROL_EDGE))
            .corner_radius(theme::R_PILL)
            .min_size(Vec2::new(0.0, 34.0)),
    )
}

/// A frosted label over an image or glass: dark translucent pill, light edge.
pub fn label_pill(p: &Painter, pos: Pos2, text: &str, dot: Option<Color32>, strong: bool) -> Rect {
    let weight = if strong { theme::BOLD } else { theme::SEMIBOLD };
    let galley = p.layout_job(theme::job(text, 11.0, weight, Color32::WHITE));
    let dot_w = if dot.is_some() { 12.0 } else { 0.0 };
    let rect = Rect::from_min_size(pos, Vec2::new(galley.size().x + 16.0 + dot_w, 22.0));
    p.rect_filled(rect, CornerRadius::same(theme::R_PILL), Color32::from_black_alpha(150));
    p.rect_stroke(rect, CornerRadius::same(theme::R_PILL), Stroke::new(1.0, Color32::from_white_alpha(28)), egui::StrokeKind::Inside);
    let mut x = rect.left() + 8.0;
    if let Some(d) = dot {
        p.circle_filled(Pos2::new(x + 3.5, rect.center().y), 3.5, d);
        x += dot_w;
    }
    p.galley(Pos2::new(x, rect.center().y - galley.size().y / 2.0), galley, Color32::WHITE);
    rect
}

/// A round avatar: the picture if loaded, otherwise the initial on a muted disc.
pub fn avatar(p: &Painter, rect: Rect, texture: Option<egui::TextureId>, name: &str) {
    let r = rect.width() / 2.0;
    match texture {
        Some(t) => {
            p.add(
                egui::epaint::RectShape::filled(rect, CornerRadius::same(theme::R_PILL), Color32::WHITE)
                    .with_texture(t, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))),
            );
        }
        None => {
            let hue = name.bytes().fold(7u32, |h, c| h.wrapping_mul(31).wrapping_add(c as u32)) % 360;
            p.circle_filled(rect.center(), r, hsl(hue as f32, 0.28, 0.30));
            let initial: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
            text_at(p, &initial, rect.center(), Align2::CENTER_CENTER, (r * 0.9).round(), theme::SEMIBOLD, theme::TEXT);
        }
    }
    p.circle_stroke(rect.center(), r - 0.5, Stroke::new(1.0, Color32::from_white_alpha(22)));
}

/// Text laid out on one line and cut with an ellipsis to fit `width`.
pub fn elided(ui: &Ui, text: &str, size: f32, weight: f32, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = theme::job(text.replace('\n', " "), size, weight, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(10.0));
    ui.fonts_mut(|f| f.layout_job(job))
}

/// Paints `text` anchored at `pos`.
pub fn text_at(p: &Painter, text: &str, pos: Pos2, align: Align2, size: f32, weight: f32, color: Color32) -> Rect {
    let galley = p.layout_job(theme::job(text, size, weight, color));
    let rect = align.anchor_size(pos, galley.size());
    p.galley(rect.min, galley, color);
    rect
}

pub fn hsl(h: f32, s: f32, l: f32) -> Color32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let f = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(f(r), f(g), f(b))
}
