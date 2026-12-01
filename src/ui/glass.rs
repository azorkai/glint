//! Frosted glass over the stream's own picture.
//!
//! The backdrop is the channel's thumbnail (or its offline banner): a small copy is blurred
//! twice on the network pool when the backdrop changes, once softly for the window
//! background and once heavily for glass. A glass pane samples the heavy copy with the UVs of
//! the screen area it covers, then gets a tint, a top sheen, a 1 px edge and a shadow. The
//! video itself is never blurred; per frame this is a few textured quads.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};

use egui::epaint::{Mesh, RectShape, StrokeKind, Vertex};
use egui::{Color32, ColorImage, CornerRadius, Painter, Pos2, Rect, Shadow, Shape, Stroke, TextureHandle, TextureOptions, Vec2};

use super::theme;

/// Longest side the image is reduced to before blurring.
const WORK_SIDE: u32 = 256;
/// Window background: recognisable, out of focus.
const SOFT_SIGMA: f32 = 3.0;
/// Glass: only colour and light survive.
const FROST_SIGMA: f32 = 9.0;
/// Background crossfade when the backdrop changes (seconds).
const FADE: f32 = 0.45;
/// Decoded backdrops kept around (home, a few channels).
const KEEP: usize = 8;

pub struct Frosted {
    soft: TextureHandle,
    frost: TextureHandle,
    size: Vec2,
}

enum Slot {
    Loading,
    Ready(Frosted, u64),
    Failed,
}

struct Done {
    url: String,
    images: Option<(ColorImage, ColorImage)>,
}

pub struct Backdrop {
    slots: HashMap<String, Slot>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    fallback: Option<Frosted>,
    sheen: Option<TextureHandle>,
    /// What is on screen now, and since when (for the crossfade).
    shown: Option<String>,
    shown_since: f64,
    previous: Option<String>,
    tick: u64,
}

impl Default for Backdrop {
    fn default() -> Self {
        let (tx, rx) = channel();
        Backdrop {
            slots: HashMap::new(),
            tx,
            rx,
            fallback: None,
            sheen: None,
            shown: None,
            shown_since: 0.0,
            previous: None,
            tick: 0,
        }
    }
}

impl Backdrop {
    /// Asks for `url` as the backdrop (`None`: the built-in gradient). Starts a background
    /// load the first time a url is seen, when `network` is allowed.
    pub fn want(&mut self, ctx: &egui::Context, url: Option<&str>, network: bool) {
        self.drain(ctx);
        if self.fallback.is_none() {
            let g = gradient();
            self.fallback = Some(Frosted {
                soft: ctx.load_texture("backdrop-gradient", g.clone(), TextureOptions::LINEAR),
                frost: ctx.load_texture("backdrop-gradient-frost", g, TextureOptions::LINEAR),
                size: Vec2::new(16.0, 9.0),
            });
            self.sheen = Some(ctx.load_texture("glass-sheen", sheen_image(), TextureOptions::LINEAR));
        }
        let url = url.filter(|u| !u.is_empty());
        if let Some(u) = url
            && !self.slots.contains_key(u)
            && network
        {
            self.slots.insert(u.to_string(), Slot::Loading);
            self.start(ctx, u);
        }
        // Switch only once the new image is ready, so the old one stays until then.
        let ready = |s: &Self, u: &str| matches!(s.slots.get(u), Some(Slot::Ready(..)));
        let target = match url {
            Some(u) if ready(self, u) => Some(u.to_string()),
            Some(u) if matches!(self.slots.get(u), Some(Slot::Loading)) => return,
            _ => None,
        };
        if target != self.shown {
            self.previous = self.shown.take();
            self.shown = target;
            self.shown_since = ctx.input(|i| i.time);
        }
        self.tick += 1;
        let tick = self.tick;
        if let Some(Slot::Ready(_, used)) = self.shown.as_ref().and_then(|u| self.slots.get_mut(u)) {
            *used = tick;
        }
    }

    /// Uses an already decoded image for `url` (offline screenshots and tests).
    pub fn insert(&mut self, ctx: &egui::Context, url: &str, image: &ColorImage) {
        let small = shrink_to(image, WORK_SIDE);
        let images = Some((blur(&small, SOFT_SIGMA), frost(&small)));
        let _ = self.tx.send(Done { url: url.to_string(), images });
        self.drain(ctx);
    }

    fn start(&self, ctx: &egui::Context, url: &str) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let url = url.to_string();
        crate::net::spawn(move || {
            let images = crate::net::get_bytes(&url)
                .and_then(|b| crate::images::decode(&b, WORK_SIDE))
                .map(|img| (blur(&img, SOFT_SIGMA), frost(&img)))
                .map_err(|e| log::debug!("backdrop {url}: {e:#}"))
                .ok();
            if tx.send(Done { url, images }).is_ok() {
                ctx.request_repaint();
            }
        });
    }

    pub fn drain(&mut self, ctx: &egui::Context) {
        while let Ok(done) = self.rx.try_recv() {
            let slot = match done.images {
                Some((soft, frost)) => {
                    let size = Vec2::new(soft.width() as f32, soft.height() as f32);
                    self.tick += 1;
                    Slot::Ready(
                        Frosted {
                            soft: ctx.load_texture(format!("backdrop-soft-{}", done.url), soft, TextureOptions::LINEAR),
                            frost: ctx.load_texture(format!("backdrop-frost-{}", done.url), frost, TextureOptions::LINEAR),
                            size,
                        },
                        self.tick,
                    )
                }
                None => Slot::Failed,
            };
            self.slots.insert(done.url, slot);
        }
        // Keep the most recently shown few.
        let ready: Vec<(String, u64)> = self
            .slots
            .iter()
            .filter_map(|(u, s)| match s {
                Slot::Ready(_, t) => Some((u.clone(), *t)),
                _ => None,
            })
            .collect();
        if ready.len() > KEEP {
            let mut ready = ready;
            ready.sort_by_key(|(_, t)| *t);
            for (u, _) in ready.iter().take(ready.len() - KEEP) {
                if Some(u) != self.shown.as_ref() && Some(u) != self.previous.as_ref() {
                    self.slots.remove(u);
                }
            }
        }
    }

    fn get(&self, url: Option<&String>) -> Option<&Frosted> {
        match url.and_then(|u| self.slots.get(u)) {
            Some(Slot::Ready(f, _)) => Some(f),
            _ => self.fallback.as_ref(),
        }
    }

    fn current(&self) -> Option<&Frosted> {
        self.get(self.shown.as_ref())
    }

    /// UV rectangle of an image of `size`, scaled to cover `screen`, for the part under `rect`.
    fn uv(size: Vec2, screen: Rect, rect: Rect) -> Rect {
        let scale = (screen.width() / size.x).max(screen.height() / size.y);
        let shown = size * scale;
        let origin = screen.center() - shown / 2.0;
        let to_uv = |p: Pos2| Pos2::new((p.x - origin.x) / shown.x, (p.y - origin.y) / shown.y);
        Rect::from_min_max(to_uv(rect.min), to_uv(rect.max))
    }

    /// The window background: the soft image, cover-fitted, under the veil.
    pub fn paint_background(&self, painter: &Painter, screen: Rect) {
        painter.rect_filled(screen, CornerRadius::ZERO, theme::GROUND);
        let now = painter.ctx().input(|i| i.time);
        let t = (((now - self.shown_since) as f32) / FADE).clamp(0.0, 1.0);
        if t < 1.0 {
            if let Some(prev) = self.get(self.previous.as_ref()) {
                painter.add(RectShape::filled(screen, CornerRadius::ZERO, Color32::WHITE).with_texture(prev.soft.id(), Self::uv(prev.size, screen, screen)));
            }
            painter.ctx().request_repaint();
        }
        if let Some(cur) = self.current() {
            let tint = Color32::from_white_alpha((t * 255.0) as u8);
            painter.add(RectShape::filled(screen, CornerRadius::ZERO, tint).with_texture(cur.soft.id(), Self::uv(cur.size, screen, screen)));
        }
        painter.rect_filled(screen, CornerRadius::ZERO, theme::BG_VEIL);
    }

    pub fn glass(&self, painter: &Painter, screen: Rect, rect: Rect, radius: u8, tint: Color32, shadow: Shadow) {
        painter.extend(self.glass_shapes(screen, rect, radius, tint, shadow));
    }

    /// The shapes of [`Self::glass`], for painting under content laid out first.
    pub fn glass_shapes(&self, screen: Rect, rect: Rect, radius: u8, tint: Color32, shadow: Shadow) -> Vec<Shape> {
        let cr = CornerRadius::same(radius);
        let mut out = Vec::with_capacity(6);
        if shadow.color.a() > 0 {
            out.push(shadow.as_shape(rect, cr).into());
        }
        match self.current() {
            Some(f) => out.push(RectShape::filled(rect, cr, theme::GLASS_SAMPLE).with_texture(f.frost.id(), Self::uv(f.size, screen, rect)).into()),
            None => out.push(Shape::rect_filled(rect, cr, theme::GROUND)),
        }
        out.push(Shape::rect_filled(rect, cr, theme::VEIL));
        out.push(Shape::rect_filled(rect, cr, tint));
        if let Some(sheen) = &self.sheen {
            let sheen_rect = Rect::from_min_size(rect.min, Vec2::new(rect.width(), (rect.height() * 0.4).min(200.0)));
            let top = CornerRadius { nw: radius, ne: radius, sw: 0, se: 0 };
            out.push(
                RectShape::filled(sheen_rect, top, Color32::from_white_alpha(theme::SHEEN))
                    .with_texture(sheen.id(), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)))
                    .into(),
            );
        }
        out.push(Shape::rect_stroke(rect, cr, Stroke::new(1.0, theme::GLASS_EDGE), StrokeKind::Inside));
        out
    }

    /// Rounds the corners of something painted square (the video) by covering each corner
    /// outside the arc with the window background that would be there.
    pub fn round_corners(&self, painter: &Painter, screen: Rect, rect: Rect, radius: f32) {
        let Some(f) = self.current() else { return };
        // The veil is black, so over the image it is the same as multiplying by (1 - alpha).
        let shade = Color32::from_gray(255 - theme::BG_VEIL.a());
        let uv_of = |p: Pos2| {
            let r = Self::uv(f.size, screen, Rect::from_min_max(p, p));
            r.min
        };
        let mut mesh = Mesh::with_texture(f.soft.id());
        let corners = [
            (rect.left_top(), Vec2::new(1.0, 1.0), std::f32::consts::PI),
            (rect.right_top(), Vec2::new(-1.0, 1.0), 1.5 * std::f32::consts::PI),
            (rect.right_bottom(), Vec2::new(-1.0, -1.0), 0.0),
            (rect.left_bottom(), Vec2::new(1.0, -1.0), 0.5 * std::f32::consts::PI),
        ];
        const STEPS: usize = 10;
        for (corner, dir, start) in corners {
            let center = corner + dir * radius;
            let base = mesh.vertices.len() as u32;
            mesh.vertices.push(Vertex { pos: corner, uv: uv_of(corner), color: shade });
            for i in 0..=STEPS {
                let a = start + i as f32 / STEPS as f32 * std::f32::consts::FRAC_PI_2;
                let p = center + Vec2::angled(a) * radius;
                mesh.vertices.push(Vertex { pos: p, uv: uv_of(p), color: shade });
            }
            for i in 0..STEPS as u32 {
                mesh.indices.extend_from_slice(&[base, base + 1 + i, base + 2 + i]);
            }
        }
        painter.add(Shape::mesh(mesh));
    }
}

/// The heavy blur for glass, with highlights pulled toward the ground.
fn frost(img: &ColorImage) -> ColorImage {
    let mut out = blur(&shrink(img), FROST_SIGMA);
    for c in out.pixels_mut() {
        *c = theme::pull_to_ground(*c);
    }
    out
}

fn shrink_to(img: &ColorImage, side: u32) -> ColorImage {
    let rgba = to_rgba(img);
    let (w, h) = (rgba.width(), rgba.height());
    if w.max(h) <= side {
        return img.clone();
    }
    let k = side as f32 / w.max(h) as f32;
    let (nw, nh) = (((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1));
    from_rgba(&image::imageops::resize(&rgba, nw, nh, image::imageops::FilterType::Triangle))
}

fn shrink(img: &ColorImage) -> ColorImage {
    let rgba = to_rgba(img);
    let w = (rgba.width() / 2).max(1);
    let h = (rgba.height() / 2).max(1);
    from_rgba(&image::imageops::resize(&rgba, w, h, image::imageops::FilterType::Triangle))
}

fn blur(img: &ColorImage, sigma: f32) -> ColorImage {
    let mut out = image::imageops::blur(&to_rgba(img), sigma);
    // A little extra saturation keeps the glass from going grey.
    for p in out.pixels_mut() {
        let l = p[0] as f32 * 0.2126 + p[1] as f32 * 0.7152 + p[2] as f32 * 0.0722;
        let sat = |v: u8| (l + (v as f32 - l) * 1.2).round().clamp(0.0, 255.0) as u8;
        *p = image::Rgba([sat(p[0]), sat(p[1]), sat(p[2]), 255]);
    }
    from_rgba(&out)
}

fn to_rgba(img: &ColorImage) -> image::RgbaImage {
    let bytes: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
    image::RgbaImage::from_raw(img.width() as u32, img.height() as u32, bytes).unwrap_or_default()
}

fn from_rgba(img: &image::RgbaImage) -> ColorImage {
    ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw())
}

/// One column, white fading to transparent: the sheen at the top of glass.
fn sheen_image() -> ColorImage {
    let h = 64;
    let px = (0..h)
        .map(|y| {
            let t = y as f32 / (h - 1) as f32;
            Color32::from_white_alpha(((1.0 - t).powf(2.2) * 255.0).round() as u8)
        })
        .collect();
    ColorImage::new([1, h], px)
}

/// The built-in backdrop before any picture has loaded: deep night with one warm glow low on
/// the left, the accent's colour.
fn gradient() -> ColorImage {
    let (w, h) = (160usize, 90usize);
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let base = [0x10 as f32 + 10.0 * v, 0x11 as f32 + 4.0 * u, 0x1a as f32 + 14.0 * u];
            let d = ((u - 0.18).powi(2) * 1.4 + (v - 0.95).powi(2)).sqrt();
            let glow = (1.0 - d / 0.75).clamp(0.0, 1.0).powf(1.6);
            let warm = [0xc2 as f32, 0x7a as f32, 0x2a as f32];
            let dither = (((x * 7 + y * 13) % 5) as f32 - 2.0) * 0.35;
            let c = |i: usize| (base[i] + (warm[i] - base[i]) * glow * 0.55 + dither).round().clamp(0.0, 255.0) as u8;
            px.push(Color32::from_rgb(c(0), c(1), c(2)));
        }
    }
    ColorImage::new([w, h], px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_samples_the_part_of_the_picture_behind_it() {
        let size = Vec2::new(1600.0, 900.0);
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 900.0));
        let uv = Backdrop::uv(size, screen, screen);
        assert!((uv.min.x - 0.25).abs() < 1e-4 && (uv.max.x - 0.75).abs() < 1e-4);
        assert!(uv.min.y.abs() < 1e-4 && (uv.max.y - 1.0).abs() < 1e-4);
    }

    #[test]
    fn blur_keeps_size_and_opacity() {
        let img = ColorImage::new([40, 20], vec![Color32::from_rgb(200, 30, 30); 800]);
        let out = blur(&img, 3.0);
        assert_eq!(out.resolution(), [40, 20]);
        assert!(out.pixels().iter().all(|c| c.a() == 255));
        assert_eq!(shrink(&img).resolution(), [20, 10]);
    }
}
