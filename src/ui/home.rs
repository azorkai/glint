//! Home screen: followed channels (live first) and a "live now" discovery row.

use egui::{Color32, CornerRadius, RichText, Sense, Stroke, vec2};

use super::theme::{self, ACCENT, CARD, CARD_HOVER, LIVE, MUTED};
use crate::app::App;
use crate::twitch::ChannelInfo;

const CARD_W: f32 = 272.0;
const THUMB_H: f32 = CARD_W * 9.0 / 16.0;

enum Action {
    Open(String),
    Unfollow(String),
    Follow(String),
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let mut action = None;
    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(theme::BG)
                .inner_margin(egui::Margin::same(16)),
        )
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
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

fn sections(app: &mut App, ui: &mut egui::Ui) -> Option<Action> {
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

    ui.horizontal(|ui| {
        ui.heading(RichText::new("Following").strong());
        ui.label(RichText::new(format!("{} live", live.len())).color(MUTED));
        if app.auth.signed_in() {
            ui.label(
                RichText::new("synced with your Twitch account")
                    .small()
                    .color(MUTED),
            )
            .on_hover_text("Channels you follow on Twitch, plus the ones you added in glint");
        }
        if app.home.loading {
            ui.spinner();
        }
    });
    if let Some(e) = &app.home.error {
        ui.colored_label(LIVE, format!("Could not refresh: {e}"));
    }
    if app.cfg.follows.is_empty() {
        ui.label(
            RichText::new(if app.auth.signed_in() {
                "You don't follow anyone yet. Type a channel name above and press Follow."
            } else {
                "You don't follow anyone yet. Type a channel name above and press Follow, \
                     or sign in with Twitch to import your follows."
            })
            .color(MUTED),
        );
    } else if live.is_empty() {
        ui.label(RichText::new("Nobody you follow is live right now.").color(MUTED));
    }
    ui.add_space(4.0);
    if let Some(a) = card_grid(app, ui, &live, true) {
        action = Some(a);
    }
    if !offline.is_empty() {
        ui.add_space(8.0);
        ui.label(RichText::new("Offline").color(MUTED));
        ui.horizontal_wrapped(|ui| {
            for (login, info) in &offline {
                let name = info
                    .as_ref()
                    .map(|c| c.display_name.as_str())
                    .or_else(|| app.cfg.display_name(login))
                    .unwrap_or(login.as_str());
                let r = ui.add(egui::Button::new(RichText::new(name).color(MUTED)).frame(true));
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

    ui.add_space(20.0);
    ui.heading(RichText::new("Live now").strong());
    ui.add_space(4.0);
    let top: Vec<ChannelInfo> = app.home.top.clone();
    if top.is_empty() && app.home.loading {
        ui.spinner();
    }
    if let Some(a) = card_grid(app, ui, &top, false) {
        action = Some(a);
    }
    action
}

fn card_grid(
    app: &mut App,
    ui: &mut egui::Ui,
    channels: &[ChannelInfo],
    followed: bool,
) -> Option<Action> {
    let mut action = None;
    let per_row = ((ui.available_width() + 12.0) / (CARD_W + 12.0))
        .floor()
        .max(1.0) as usize;
    for row in channels.chunks(per_row) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            for c in row {
                if let Some(a) = card(app, ui, c, followed) {
                    action = Some(a);
                }
            }
        });
        ui.add_space(12.0);
    }
    action
}

fn card(app: &mut App, ui: &mut egui::Ui, c: &ChannelInfo, followed: bool) -> Option<Action> {
    let mut action = None;
    let (rect, resp) = ui.allocate_exact_size(vec2(CARD_W, THUMB_H + 74.0), Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        CornerRadius::same(8),
        if hovered { CARD_HOVER } else { CARD },
    );

    let thumb = egui::Rect::from_min_size(rect.min, vec2(CARD_W, THUMB_H));
    let stream = c.stream.as_ref();
    // Preview images are regenerated by the CDN every few minutes; bucket the URL so we refetch.
    let bucket = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 300);
    let url = stream.map(|s| format!("{}?t={bucket}", s.preview_url));
    match url.as_deref().and_then(|u| app.images.get(u, 320)) {
        Some(img) => {
            painter.image(
                img.texture.id(),
                thumb,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        None => {
            painter.rect_filled(
                thumb,
                CornerRadius {
                    nw: 8,
                    ne: 8,
                    sw: 0,
                    se: 0,
                },
                Color32::from_rgb(18, 19, 24),
            );
        }
    }
    if let Some(s) = stream {
        let badge = egui::Rect::from_min_size(thumb.min + vec2(8.0, 8.0), vec2(40.0, 18.0));
        painter.rect_filled(badge, CornerRadius::same(4), LIVE);
        painter.text(
            badge.center(),
            egui::Align2::CENTER_CENTER,
            "LIVE",
            egui::FontId::proportional(11.0),
            Color32::WHITE,
        );
        let viewers = format!("{} viewers", super::compact_number(s.viewers));
        let galley =
            painter.layout_no_wrap(viewers, egui::FontId::proportional(11.5), Color32::WHITE);
        let vr = egui::Rect::from_min_size(
            egui::pos2(thumb.left() + 8.0, thumb.bottom() - 8.0 - 18.0),
            vec2(galley.size().x + 10.0, 18.0),
        );
        painter.rect_filled(vr, CornerRadius::same(4), Color32::from_black_alpha(170));
        painter.galley(
            vr.min + vec2(5.0, (18.0 - galley.size().y) / 2.0),
            galley,
            Color32::WHITE,
        );
    }

    // Avatar + text block.
    let text_top = thumb.bottom() + 8.0;
    let avatar = egui::Rect::from_min_size(
        egui::pos2(rect.left() + 10.0, text_top + 2.0),
        vec2(34.0, 34.0),
    );
    if !c.avatar_url.is_empty()
        && let Some(img) = app.images.get(&c.avatar_url, 70)
    {
        painter.image(
            img.texture.id(),
            avatar,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        painter.circle_filled(avatar.center(), 17.0, Color32::from_rgb(40, 42, 52));
    }
    let tx = avatar.right() + 10.0;
    let max_w = rect.right() - tx - 10.0;
    let line = |y: f32, text: String, size: f32, color: Color32, strong: bool| {
        let mut job = egui::text::LayoutJob::single_section(
            text,
            egui::TextFormat::simple(egui::FontId::proportional(size), color),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(max_w);
        if strong {
            job.sections[0].format.color = color;
        }
        let g = ui.fonts_mut(|f| f.layout_job(job));
        painter.galley(egui::pos2(tx, y), g, color);
    };
    line(text_top, c.display_name.clone(), 15.0, theme::TEXT, true);
    if let Some(s) = stream {
        line(text_top + 20.0, s.title.clone(), 12.5, theme::TEXT, false);
        line(text_top + 38.0, s.game.clone(), 12.0, MUTED, false);
    }
    if hovered {
        painter.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.0, ACCENT.linear_multiply(0.5)),
            egui::StrokeKind::Inside,
        );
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
fn unfollow_item(ui: &mut egui::Ui, on_twitch: bool) -> bool {
    if on_twitch {
        ui.add_enabled(false, egui::Button::new("Unfollow"))
            .on_disabled_hover_text("Followed on Twitch: unfollow on twitch.tv");
        false
    } else {
        ui.button("Unfollow").clicked()
    }
}
