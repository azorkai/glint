//! Chat panel: badges, colored names, inline emotes.

use egui::{RichText, vec2};

use super::theme::{self, LIVE, MUTED};
use crate::app::{App, ChatLine};
use crate::chat::MsgKind;
use crate::chat::tokenize::Token;
use crate::images::ImageCache;

const EMOTE_H: f32 = 24.0;
const BADGE_H: f32 = 16.0;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let Some(w) = app.watch.as_ref() else { return };
    egui::Frame::new().inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Chat").strong());
            ui.label(RichText::new(&w.chat_status).small().color(MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let n = w.emotes.len() + app.global_emotes.len();
                ui.label(RichText::new(format!("{n} emotes")).small().color(MUTED))
                    .on_hover_text("7TV + BTTV + FFZ emotes known for this channel (Twitch emotes come with each message)");
            });
        });
    });
    ui.separator();
    composer(app, ui);
    let App {
        watch,
        images,
        global_badges,
        ..
    } = app;
    let Some(w) = watch.as_ref() else { return };
    egui::ScrollArea::vertical()
        .stick_to_bottom(true)
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.add_space(4.0);
            if w.lines.is_empty() {
                ui.label(RichText::new("Waiting for messages...").color(MUTED));
            }
            for line in &w.lines {
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(10, 2))
                    .show(ui, |ui| {
                        message(ui, line, images, &w.badges, global_badges);
                    });
            }
        });
}

/// The chat box at the bottom of the panel (signed in), or a sign-in hint (anonymous).
fn composer(app: &mut App, ui: &mut egui::Ui) {
    let signed_in = app.auth.signed_in();
    let (mut send, mut sign_in) = (false, false);
    egui::Panel::bottom("chat_input")
        .frame(
            egui::Frame::new()
                .fill(theme::BAR)
                .inner_margin(egui::Margin::symmetric(10, 8)),
        )
        .show(ui, |ui| {
            let Some(w) = app.watch.as_mut() else { return };
            let modes = w.room.labels();
            if !modes.is_empty() {
                ui.label(RichText::new(modes.join("  |  ")).small().color(MUTED))
                    .on_hover_text("Chat room modes set by the channel");
            }
            if let Some(e) = &w.send_error {
                ui.label(RichText::new(e).small().color(LIVE));
            }
            if signed_in {
                let ready = w.chat_login.is_some() && w.chat_ready;
                let hint = if ready {
                    "Send a message"
                } else {
                    "Connecting to chat..."
                };
                ui.horizontal(|ui| {
                    let button_w = 52.0;
                    let edit = egui::TextEdit::singleline(&mut w.draft)
                        .hint_text(hint)
                        .char_limit(crate::chat::MAX_MESSAGE_CHARS)
                        .desired_width((ui.available_width() - button_w - 8.0).max(60.0));
                    let r = ui.add_enabled(ready, edit);
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let can_send = ready && !w.draft.trim().is_empty();
                    let clicked = ui
                        .add_enabled(can_send, egui::Button::new("Chat"))
                        .clicked();
                    if (enter && can_send) || clicked {
                        send = true;
                        r.request_focus();
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Reading chat anonymously.")
                            .small()
                            .color(MUTED),
                    );
                    if ui.small_button("Sign in to chat").clicked() {
                        sign_in = true;
                    }
                });
            }
        });
    if send {
        app.send_chat();
    }
    if sign_in {
        app.begin_sign_in();
    }
}

fn message(
    ui: &mut egui::Ui,
    line: &ChatLine,
    images: &mut ImageCache,
    channel_badges: &std::collections::HashMap<String, String>,
    global_badges: &std::collections::HashMap<String, String>,
) {
    let m = &line.msg;
    if let MsgKind::UserNotice { system_msg } = &m.kind
        && !system_msg.is_empty()
    {
        ui.label(RichText::new(system_msg).small().color(theme::ACCENT));
    }
    if matches!(m.kind, MsgKind::Notice) {
        ui.label(RichText::new(&m.text).small().italics().color(MUTED));
        return;
    }
    if m.text.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        // Text tokens carry their own spaces; non-text neighbours get explicit gaps below.
        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
        for (set, version) in &m.badges {
            let key = format!("{set}/{version}");
            let url = channel_badges.get(&key).or_else(|| global_badges.get(&key));
            if let Some(img) = url.and_then(|u| images.get(u, 36)) {
                ui.add(egui::Image::new((img.texture.id(), vec2(BADGE_H, BADGE_H))))
                    .on_hover_text(set.as_str());
                ui.add_space(3.0);
            }
        }
        let color = theme::name_color(m.color, &m.login);
        let name = if m.is_action {
            m.display_name.clone()
        } else {
            format!("{}:", m.display_name)
        };
        ui.label(RichText::new(name).strong().color(color));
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
                    let mut rt = RichText::new(s.as_str());
                    if m.is_action {
                        rt = rt.italics().color(color);
                    }
                    ui.label(rt);
                }
                Token::Mention(n) => {
                    ui.label(RichText::new(format!("@{n}")).strong());
                }
                Token::Url(u) => {
                    ui.hyperlink_to(u.as_str(), u.as_str());
                }
                Token::Emote(e) => match images.get(&e.url, 112) {
                    Some(img) => {
                        let [iw, ih] = img.size;
                        let s = EMOTE_H / ih.max(1) as f32;
                        ui.add(egui::Image::new((
                            img.texture.id(),
                            vec2(iw as f32 * s, EMOTE_H),
                        )))
                        .on_hover_text(e.name.as_str());
                    }
                    None => {
                        ui.label(RichText::new(e.name.as_str()).color(MUTED));
                    }
                },
            }
        }
    });
}
