//! Home screen: followed channels (live first) and a "live now" discovery grid, on one sheet
//! of glass.

use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Ui, UiBuilder, Vec2, vec2};

use super::theme::{self, LIVE, MUTED, TEXT};
use super::widgets;
use crate::app::App;
use crate::twitch::ChannelInfo;

const MIN_CARD_W: f32 = 250.0;
const GAP: f32 = 18.0;
const PAD: f32 = 28.0;

enum Action {
    Open(String),
    Unfollow(String),
    Follow(String),
}

pub fn show(app: &mut App, ui: &mut Ui, screen: Rect, body: Rect) {
    app.look.backdrop.glass(ui.painter(), screen, body, theme::R_PANEL, theme::GLASS, theme::shadow());
    let mut action = None;
    let mut child = ui.new_child(UiBuilder::new().max_rect(body.shrink(2.0)));
    child.set_clip_rect(body.shrink(1.0));
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(&mut child, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin { left: PAD as i8, right: PAD as i8, top: 24, bottom: PAD as i8 })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    action = sections(app, ui);
                });
        });
    match action {
        Some(Action::Open(l)) => app.open_channel(&l),
        Some(Action::Unfollow(l)) => app.unfollow(&l),
        Some(Action::Follow(l)) => app.follow(&l),
        None => {}
    }
}

fn sections(app: &mut App, ui: &mut Ui) -> Option<Action> {
    let mut action = None;

    // Followed channels, live first by viewers, then offline alphabetically.
    let mut live: Vec<ChannelInfo> = Vec::new();
    let mut offline: Vec<(String, Option<ChannelInfo>)> = Vec::new();
    for login in app.cfg.logins() {
        match app.home.follows.get(&login) {
            Some(c) if c.is_live() => live.push(c.clone()),
            other => offline.push((login, other.cloned())),
        }
    }
    live.sort_by_key(|c| std::cmp::Reverse(c.stream.as_ref().map_or(0, |s| s.viewers)));
    offline.sort_by(|a, b| a.0.cmp(&b.0));

    // The biggest live channel you follow (else the biggest live channel) gets the spotlight.
    if let Some(c) = live.first().or(app.home.top.first()).cloned()
        && let Some(a) = hero(app, ui, &c)
    {
        action = Some(a);
    }

    ui.horizontal(|ui| {
        super::heading(ui, "Following", Some(format!("{} live", live.len())));
        if app.auth.signed_in() {
            ui.add_space(4.0);
            ui.label(theme::text("Synced with your Twitch account", 12.5, theme::REGULAR).color(MUTED))
                .on_hover_text("Channels you follow on Twitch, plus the ones you added in glint");
        }
        if app.home.loading {
            ui.add_space(4.0);
            ui.spinner();
        }
    });
    ui.add_space(theme::S3);
    if let Some(e) = &app.home.error {
        ui.label(theme::text(format!("Could not refresh: {e}"), 13.0, theme::MEDIUM).color(LIVE));
    }
    if app.cfg.follows.is_empty() {
        empty_note(
            ui,
            if app.auth.signed_in() {
                "You don't follow anyone yet. Type a channel name above and press Follow."
            } else {
                "You don't follow anyone yet. Type a channel name above and press Follow, \
                 or sign in with Twitch to import your follows."
            },
        );
    } else if live.is_empty() {
        empty_note(ui, "Nobody you follow is live right now.");
    }
    if let Some(a) = card_grid(app, ui, &live, true) {
        action = Some(a);
    }
    if !offline.is_empty() {
        ui.add_space(theme::S2);
        ui.label(theme::text("Offline", 12.5, theme::SEMIBOLD).color(MUTED));
        ui.add_space(theme::S1);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for (login, info) in &offline {
                let name = info
                    .as_ref()
                    .map(|c| c.display_name.clone())
                    .or_else(|| app.cfg.display_name(login).map(str::to_string))
                    .unwrap_or_else(|| login.clone());
                let avatar = info.as_ref().map(|c| c.avatar_url.clone()).unwrap_or_default();
                let r = offline_chip(app, ui, &name, &avatar);
                if r.clicked() {
                    action = Some(Action::Open(login.clone()));
                }
                let on_twitch = app.auth.signed_in() && app.cfg.is_twitch_follow(login);
                r.context_menu(|ui| {
                    if unfollow_item(ui, on_twitch) {
                        action = Some(Action::Unfollow(login.clone()));
                        ui.close();
                    }
                });
            }
        });
    }

    ui.add_space(36.0);
    super::heading(ui, "Live now", None);
    ui.add_space(theme::S3);
    let top: Vec<ChannelInfo> = app.home.top.clone();
    if top.is_empty() && app.home.loading {
        ui.spinner();
    }
    if let Some(a) = card_grid(app, ui, &top, false) {
        action = Some(a);
    }
    action
}

fn empty_note(ui: &mut Ui, text: &str) {
    ui.label(theme::text(text, 14.0, theme::REGULAR).color(MUTED));
    ui.add_space(theme::S3);
}

fn offline_chip(app: &mut App, ui: &mut Ui, name: &str, avatar_url: &str) -> egui::Response {
    let galley = ui.painter().layout_job(theme::job(name, 13.0, theme::MEDIUM, TEXT));
    let size = vec2(galley.size().x + 46.0, 34.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let label = name.to_string();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.12);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(theme::R_PILL), theme::CONTROL.lerp_to_gamma(theme::SURFACE.gamma_multiply(1.8), t));
    p.rect_stroke(rect, CornerRadius::same(theme::R_PILL), Stroke::new(1.0, theme::CONTROL_EDGE), egui::StrokeKind::Inside);
    let tex = (!avatar_url.is_empty()).then(|| app.images.get(avatar_url, 70)).flatten().map(|i| i.texture.id());
    let a = Rect::from_center_size(Pos2::new(rect.left() + 18.0, rect.center().y), Vec2::splat(24.0));
    widgets::avatar(p, a, tex, name);
    p.galley(Pos2::new(rect.left() + 36.0, rect.center().y - galley.size().y / 2.0), galley, TEXT);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A wide card with the channel's picture, sharp, and its name and title over a scrim.
fn hero(app: &mut App, ui: &mut Ui, c: &ChannelInfo) -> Option<Action> {
    let s = c.stream.as_ref()?;
    let w = ui.available_width();
    let h = (w * 0.26).clamp(220.0, 320.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let name = format!("Featured: {}", c.display_name);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let r = theme::R_TILE + 4;
    let painter = ui.painter_at(rect);
    // Twitch serves the same preview at other sizes; the hero wants a big one.
    let big = s.preview_url.replace("-320x180.", "-1280x720.");
    let img = app.images.peek(&s.preview_url).or_else(|| app.images.get(&big, 1280));
    match img {
        Some(img) => {
            let uv = cover_uv(vec2(img.size[0] as f32, img.size[1] as f32), rect.size());
            let tint = Color32::from_gray((236.0 + 19.0 * t) as u8);
            painter.add(egui::epaint::RectShape::filled(rect, CornerRadius::same(r), tint).with_texture(img.texture.id(), uv));
        }
        None => {
            painter.rect_filled(rect, CornerRadius::same(r), theme::CONTROL);
        }
    }
    // Scrim: solid on the left edge (rounded), fading out by 72% of the width.
    let alpha = 215u8;
    let left = Rect::from_min_max(rect.min, Pos2::new(rect.left() + r as f32, rect.bottom()));
    painter.rect_filled(left, CornerRadius { nw: r, sw: r, ne: 0, se: 0 }, Color32::from_black_alpha(alpha));
    let mut mesh = egui::epaint::Mesh::default();
    let x0 = left.right();
    let x1 = rect.left() + rect.width() * 0.72;
    let (c0, c1) = (Color32::from_black_alpha(alpha), Color32::TRANSPARENT);
    mesh.colored_vertex(Pos2::new(x0, rect.top()), c0);
    mesh.colored_vertex(Pos2::new(x1, rect.top()), c1);
    mesh.colored_vertex(Pos2::new(x1, rect.bottom()), c1);
    mesh.colored_vertex(Pos2::new(x0, rect.bottom()), c0);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
    painter.rect_stroke(rect, CornerRadius::same(r), Stroke::new(1.0, Color32::from_white_alpha(20 + (30.0 * t) as u8)), egui::StrokeKind::Inside);

    // Text block, bottom left.
    let pad = 32.0;
    let max_w = (rect.width() * 0.5).max(240.0);
    let bottom = rect.bottom() - pad;
    let title = widgets::elided(ui, &s.title, 15.0, theme::REGULAR, TEXT, max_w);
    let name_g = widgets::elided(ui, &c.display_name, 34.0, theme::SEMIBOLD, TEXT, max_w);
    let mut meta = format!("{} viewers", super::compact_number(s.viewers));
    if !s.game.is_empty() {
        meta.push_str("  \u{b7}  ");
        meta.push_str(&s.game);
    }
    let meta_g = widgets::elided(ui, &meta, 13.0, theme::MEDIUM, MUTED, max_w);
    let button_h = 38.0;
    let y_button = bottom - button_h;
    let y_meta = y_button - 18.0 - meta_g.size().y;
    let y_title = y_meta - 6.0 - title.size().y;
    let y_name = y_title - 4.0 - name_g.size().y;
    let x = rect.left() + pad;
    widgets::label_pill(&painter, Pos2::new(x, y_name - 30.0), "LIVE", Some(LIVE), true);
    painter.galley(Pos2::new(x, y_name), name_g, TEXT);
    painter.galley(Pos2::new(x, y_title), title, TEXT);
    painter.galley(Pos2::new(x, y_meta), meta_g, MUTED);
    let mut b = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(Pos2::new(x, y_button), vec2(300.0, button_h))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let watch = b.add(
        egui::Button::new(theme::text("Watch now", 14.0, theme::SEMIBOLD).color(theme::ON_ACCENT))
            .fill(theme::ACCENT)
            .stroke(Stroke::NONE)
            .corner_radius(theme::R_PILL)
            .min_size(vec2(120.0, button_h)),
    );
    ui.add_space(30.0);
    (resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() || watch.clicked()).then(|| Action::Open(c.login.clone()))
}

/// UVs that scale an image of `size` to cover an area of `area`, centered.
fn cover_uv(size: Vec2, area: Vec2) -> Rect {
    let k = (area.x / size.x).max(area.y / size.y);
    let shown = size * k;
    let (du, dv) = ((shown.x - area.x) / shown.x / 2.0, (shown.y - area.y) / shown.y / 2.0);
    Rect::from_min_max(Pos2::new(du, dv), Pos2::new(1.0 - du, 1.0 - dv))
}

fn card_grid(app: &mut App, ui: &mut Ui, channels: &[ChannelInfo], followed: bool) -> Option<Action> {
    let mut action = None;
    let avail = ui.available_width();
    let per_row = ((avail + GAP) / (MIN_CARD_W + GAP)).floor().max(1.0) as usize;
    let card_w = ((avail - GAP * (per_row - 1) as f32) / per_row as f32).floor();
    for row in channels.chunks(per_row) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for c in row {
                if let Some(a) = card(app, ui, c, followed, card_w) {
                    action = Some(a);
                }
            }
        });
        ui.add_space(GAP + 4.0);
    }
    action
}

fn card(app: &mut App, ui: &mut Ui, c: &ChannelInfo, followed: bool, w: f32) -> Option<Action> {
    let mut action = None;
    let thumb_h = (w * 9.0 / 16.0).round();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, thumb_h + 66.0), Sense::click());
    let name = c.display_name.clone();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let painter = ui.painter_at(rect.expand(4.0));

    // Thumbnail, rounded, lifting a little on hover.
    let thumb = Rect::from_min_size(rect.min, vec2(w, thumb_h)).translate(vec2(0.0, -2.0 * t));
    let cr = CornerRadius::same(theme::R_TILE);
    let stream = c.stream.as_ref();
    // Preview images are regenerated by the CDN every few minutes; bucket the URL so we refetch.
    let bucket = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 300);
    let img = stream
        .filter(|s| !s.preview_url.is_empty())
        .and_then(|s| app.images.peek(&s.preview_url).or_else(|| app.images.get(&format!("{}?t={bucket}", s.preview_url), 320)));
    match img {
        Some(img) => {
            let tint = Color32::from_gray((232.0 + 23.0 * t) as u8);
            painter.add(
                egui::epaint::RectShape::filled(thumb, cr, tint)
                    .with_texture(img.texture.id(), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))),
            );
        }
        None => {
            painter.rect_filled(thumb, cr, theme::CONTROL);
        }
    }
    painter.rect_stroke(thumb, cr, Stroke::new(1.0, Color32::from_white_alpha(18 + (40.0 * t) as u8)), egui::StrokeKind::Inside);
    if let Some(s) = stream {
        widgets::label_pill(&painter, thumb.min + vec2(10.0, 10.0), "LIVE", Some(LIVE), true);
        let viewers = format!("{} viewers", super::compact_number(s.viewers));
        let galley_w = painter.layout_job(theme::job(viewers.clone(), 11.0, theme::SEMIBOLD, Color32::WHITE)).size().x;
        widgets::label_pill(&painter, Pos2::new(thumb.right() - 10.0 - galley_w - 16.0, thumb.bottom() - 32.0), &viewers, None, false);
    }

    // Avatar and text.
    let top = rect.top() + thumb_h + 12.0;
    let a = Rect::from_min_size(Pos2::new(rect.left() + 2.0, top + 1.0), Vec2::splat(36.0));
    let tex = (!c.avatar_url.is_empty()).then(|| app.images.get(&c.avatar_url, 70)).flatten().map(|i| i.texture.id());
    widgets::avatar(&painter, a, tex, &c.display_name);
    let tx = a.right() + 12.0;
    let max_w = rect.right() - tx - 2.0;
    let line = |y: f32, text: &str, size: f32, weight: f32, color: Color32| {
        let g = widgets::elided(ui, text, size, weight, color, max_w);
        painter.galley(Pos2::new(tx, y), g, color);
    };
    line(top, &c.display_name, 15.0, theme::SEMIBOLD, TEXT);
    if let Some(s) = stream {
        line(top + 20.0, &s.title, 13.0, theme::REGULAR, TEXT.gamma_multiply(0.92));
        line(top + 38.0, &s.game, 12.5, theme::REGULAR, MUTED);
    }

    if resp.clicked() {
        action = Some(Action::Open(c.login.clone()));
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.context_menu(|ui| {
        if followed {
            let on_twitch = app.auth.signed_in() && app.cfg.is_twitch_follow(&c.login);
            if unfollow_item(ui, on_twitch) {
                action = Some(Action::Unfollow(c.login.clone()));
                ui.close();
            }
        } else if !app.cfg.is_following(&c.login) && ui.button("Follow").clicked() {
            action = Some(Action::Follow(c.login.clone()));
            ui.close();
        }
    });
    action
}

/// "Unfollow" menu entry. Follows that come from the Twitch account can only be removed on
/// twitch.tv (Helix has no unfollow endpoint), so the entry is disabled for them.
fn unfollow_item(ui: &mut Ui, on_twitch: bool) -> bool {
    if on_twitch {
        ui.add_enabled(false, egui::Button::new("Unfollow"))
            .on_disabled_hover_text("Followed on Twitch: unfollow on twitch.tv");
        false
    } else {
        ui.button("Unfollow").clicked()
    }
}
