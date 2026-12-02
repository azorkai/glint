//! Chat pane: badges, colored names, inline emotes, and a pill-shaped composer.

use egui::{CornerRadius, Pos2, Rect, RichText, Stroke, Ui, UiBuilder, vec2};

use super::theme::{self, LIVE, MUTED, TEXT};
use super::widgets::{self, Icon, RoundStyle};
use crate::app::{App, ChatLine};
use crate::chat::MsgKind;
use crate::chat::tokenize::Token;
use crate::images::ImageCache;

const EMOTE_H: f32 = 24.0;
const BADGE_H: f32 = 16.0;
const HEADER_H: f32 = 56.0;
const BODY: f32 = 13.5;

/// Draws the pane's contents into `ui` (its max rect is the glass pane).
pub fn show(app: &mut App, ui: &mut Ui) {
    let pane = ui.max_rect();
    let Some(w) = app.watch.as_ref() else { return };

    // Header.
    let header = Rect::from_min_size(pane.min, vec2(pane.width(), HEADER_H));
    let p = ui.painter().clone();
    let title = widgets::text_at(&p, "Chat", Pos2::new(header.left() + 20.0, header.center().y), egui::Align2::LEFT_CENTER, 16.0, theme::SEMIBOLD, TEXT);
    let status = w.chat_status.clone();
    let mut hc = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(Pos2::new(title.right() + 10.0, header.top()), Pos2::new(header.right() - 16.0, header.bottom()))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let joined = status == "joined";
    let dot = if joined { theme::TEXT.gamma_multiply(0.75) } else { MUTED.gamma_multiply(0.6) };
    let (r, _) = hc.allocate_exact_size(vec2(8.0, 8.0), egui::Sense::hover());
    hc.painter().circle_filled(r.center(), 3.0, dot);
    hc.label(theme::text(status, 12.0, theme::MEDIUM).color(MUTED));
    hc.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let n = w.emotes.len() + app.global_emotes.len();
        ui.label(theme::text(format!("{n} emotes"), 12.0, theme::MEDIUM).color(MUTED))
            .on_hover_text("7TV + BTTV + FFZ emotes known for this channel (Twitch emotes come with each message)");
    });
    p.line_segment([Pos2::new(pane.left() + 16.0, header.bottom()), Pos2::new(pane.right() - 16.0, header.bottom())], Stroke::new(1.0, theme::HAIRLINE));

    // Composer at the bottom, messages fill the rest.
    let below = Rect::from_min_max(Pos2::new(pane.left(), header.bottom() + 1.0), pane.max);
    let mut bottom = ui.new_child(UiBuilder::new().max_rect(below.shrink2(vec2(14.0, 14.0))).layout(egui::Layout::bottom_up(egui::Align::Min)));
    composer(app, &mut bottom);
    let composer_top = bottom.min_rect().top() - 8.0;

    let list = Rect::from_min_max(below.min, Pos2::new(below.right(), composer_top));
    let mut lc = ui.new_child(UiBuilder::new().max_rect(list));
    lc.set_clip_rect(list);
    let App { watch, images, global_badges, .. } = app;
    let Some(w) = watch.as_ref() else { return };
    egui::ScrollArea::vertical()
        .stick_to_bottom(true)
        .auto_shrink(false)
        .show(&mut lc, |ui| {
            ui.add_space(8.0);
            if w.lines.is_empty() {
                egui::Frame::new().inner_margin(egui::Margin::symmetric(20, 6)).show(ui, |ui| {
                    ui.label(theme::text("Waiting for messages...", BODY, theme::REGULAR).color(MUTED));
                });
            }
            for line in &w.lines {
                egui::Frame::new().inner_margin(egui::Margin::symmetric(18, 3)).show(ui, |ui| {
                    message(ui, line, images, &w.badges, global_badges);
                });
            }
            ui.add_space(6.0);
        });
}

/// The chat box (signed in), or a sign-in hint (anonymous). Laid out bottom-up.
fn composer(app: &mut App, ui: &mut Ui) {
    let signed_in = app.auth.signed_in();
    let (mut send, mut sign_in) = (false, false);
    let Some(w) = app.watch.as_mut() else { return };
    ui.spacing_mut().item_spacing.y = 6.0;
    if signed_in {
        let ready = w.chat_login.is_some() && w.chat_ready;
        let hint = if ready { "Send a message" } else { "Connecting to chat..." };
        let pill_w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(pill_w, 44.0), egui::Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(theme::R_PILL), theme::CONTROL);
        p.rect_stroke(rect, CornerRadius::same(theme::R_PILL), Stroke::new(1.0, theme::CONTROL_EDGE), egui::StrokeKind::Inside);
        let mut row = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 5.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
        let can_send = ready && !w.draft.trim().is_empty();
        let clicked = widgets::round_button(&mut row, Icon::ArrowUp, 34.0, RoundStyle::Accent, can_send, "Chat").clicked();
        row.add_space(4.0);
        let edit = egui::TextEdit::singleline(&mut w.draft)
            .hint_text(theme::text(hint, BODY, theme::REGULAR).color(MUTED))
            .font(egui::FontId::proportional(BODY))
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::symmetric(10, 0))
            .char_limit(crate::chat::MAX_MESSAGE_CHARS)
            .desired_width(row.available_width());
        let r = row.add_enabled(ready, edit);
        let enter = r.lost_focus() && row.input(|i| i.key_pressed(egui::Key::Enter));
        if (enter && can_send) || clicked {
            send = true;
            r.request_focus();
        }
    } else {
        ui.horizontal(|ui| {
            ui.label(theme::text("Reading chat anonymously.", 12.5, theme::REGULAR).color(MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::auth::is_configured(&crate::auth::client_id())
                    && ui
                    .add(
                        egui::Button::new(theme::text("Sign in to chat", 12.5, theme::SEMIBOLD).color(TEXT))
                            .fill(theme::CONTROL)
                            .stroke(Stroke::new(1.0, theme::CONTROL_EDGE))
                            .corner_radius(theme::R_PILL)
                            .min_size(vec2(0.0, 30.0)),
                    )
                    .clicked()
                {
                    sign_in = true;
                }
            });
        });
    }
    if let Some(e) = &w.send_error {
        ui.add(egui::Label::new(theme::text(e, 12.0, theme::MEDIUM).color(LIVE)).wrap());
    }
    let modes = w.room.labels();
    if !modes.is_empty() {
        ui.label(theme::text(modes.join("  |  "), 12.0, theme::MEDIUM).color(MUTED))
            .on_hover_text("Chat room modes set by the channel");
    }
    if send {
        app.send_chat();
    }
    if sign_in {
        app.begin_sign_in();
    }
}

fn message(
    ui: &mut Ui,
    line: &ChatLine,
    images: &mut ImageCache,
    channel_badges: &std::collections::HashMap<String, String>,
    global_badges: &std::collections::HashMap<String, String>,
) {
    let m = &line.msg;
    if let MsgKind::UserNotice { system_msg } = &m.kind
        && !system_msg.is_empty()
    {
        ui.label(theme::text(system_msg, 12.5, theme::SEMIBOLD).color(theme::ACCENT));
    }
    if matches!(m.kind, MsgKind::Notice) {
        ui.label(theme::text(&m.text, 12.5, theme::REGULAR).italics().color(MUTED));
        return;
    }
    if m.text.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        // Text tokens carry their own spaces; non-text neighbours get explicit gaps below.
        ui.spacing_mut().item_spacing = vec2(0.0, 3.0);
        for (set, version) in &m.badges {
            let key = format!("{set}/{version}");
            let url = channel_badges.get(&key).or_else(|| global_badges.get(&key));
            if let Some(img) = url.and_then(|u| images.get(u, 36)) {
                ui.add(egui::Image::new((img.texture.id(), vec2(BADGE_H, BADGE_H))).corner_radius(3))
                    .on_hover_text(set.as_str());
                ui.add_space(4.0);
            }
        }
        let color = theme::name_color(m.color, &m.login);
        let name = if m.is_action { m.display_name.clone() } else { format!("{}:", m.display_name) };
        ui.label(theme::text(name, BODY, theme::SEMIBOLD).color(color));
        let mut prev_text = false;
        for t in &line.tokens {
            let is_text = matches!(t, Token::Text(_));
            let starts_with_space = matches!(t, Token::Text(s) if s.starts_with(' '));
            if !prev_text && !starts_with_space {
                ui.add_space(4.0);
            }
            prev_text = is_text;
            match t {
                Token::Text(s) => {
                    let mut rt: RichText = theme::text(s.as_str(), BODY, theme::REGULAR);
                    if m.is_action {
                        rt = rt.italics().color(color);
                    }
                    ui.label(rt);
                }
                Token::Mention(n) => {
                    ui.label(theme::text(format!("@{n}"), BODY, theme::SEMIBOLD).color(TEXT));
                }
                Token::Url(u) => {
                    ui.hyperlink_to(theme::text(u.as_str(), BODY, theme::MEDIUM), u.as_str());
                }
                Token::Emote(e) => match images.get(&e.url, 112) {
                    Some(img) => {
                        let [iw, ih] = img.size;
                        let s = EMOTE_H / ih.max(1) as f32;
                        ui.add(egui::Image::new((img.texture.id(), vec2(iw as f32 * s, EMOTE_H))))
                            .on_hover_text(e.name.as_str());
                    }
                    None => {
                        ui.label(theme::text(e.name.as_str(), BODY, theme::REGULAR).color(MUTED));
                    }
                },
            }
        }
    });
}
