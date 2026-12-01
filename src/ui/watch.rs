//! Watch screen: header, embedded video, controls, chat side panel.

use std::time::Duration;

use egui::{Color32, RichText, vec2};

use super::theme::{self, ACCENT, LIVE, MUTED};
use crate::app::{App, Video};
use crate::player::Status;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    handle_keys(app, ui);
    if app.cfg.settings.show_chat && !app.fullscreen {
        let w = app.cfg.settings.chat_width;
        let resp = egui::Panel::right("chat")
            .resizable(true)
            .default_size(w)
            .size_range(240.0..=640.0)
            .frame(
                egui::Frame::new()
                    .fill(theme::BAR)
                    .inner_margin(egui::Margin::same(0)),
            )
            .show(ui, |ui| super::chat::show(app, ui));
        let new_w = resp.response.rect.width();
        if (new_w - app.cfg.settings.chat_width).abs() > 1.0 && !ui.input(|i| i.pointer.any_down())
        {
            app.cfg.settings.chat_width = new_w;
            app.save_config();
        }
    }
    if !app.fullscreen {
        header(app, ui);
        controls(app, ui);
    }
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(Color32::BLACK))
        .show(ui, |ui| video(app, ui));
}

fn handle_keys(app: &mut App, ui: &mut egui::Ui) {
    if ui.memory(|m| m.focused().is_some()) {
        return; // typing in a text field
    }
    let (space, m, f, esc) = ui.input(|i| {
        (
            i.key_pressed(egui::Key::Space),
            i.key_pressed(egui::Key::M),
            i.key_pressed(egui::Key::F),
            i.key_pressed(egui::Key::Escape),
        )
    });
    if let Some(p) = &app.player {
        if space {
            p.set_paused(!p.state().paused);
        }
        if m {
            let muted = !app.cfg.settings.muted;
            p.set_muted(muted);
            app.cfg.settings.muted = muted;
            app.save_config();
        }
    }
    if f || (esc && app.fullscreen) {
        app.fullscreen = !app.fullscreen;
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(app.fullscreen));
    }
}

fn header(app: &mut App, ui: &mut egui::Ui) {
    let Some(w) = app.watch.as_ref() else { return };
    let login = w.login.clone();
    let info = w.info.clone();
    let following = app.cfg.is_following(&login);
    let on_twitch = app.auth.signed_in() && app.cfg.is_twitch_follow(&login);
    let mut toggle_follow = false;
    let stats = app
        .player
        .as_ref()
        .map(|p| p.state())
        .filter(|st| st.width > 0)
        .map(|st| {
            let mut info = format!("{}x{}", st.width, st.height);
            if st.fps > 0.0 {
                info.push_str(&format!(" {:.0}fps", st.fps));
            }
            info.push_str(&format!("  buffer {:.1}s", st.cache_secs));
            if !st.hwdec.is_empty() && st.hwdec != "no" {
                info.push_str(&format!("  hw {}", st.hwdec));
            }
            if st.dropped_frames > 0 {
                info.push_str(&format!("  dropped {}", st.dropped_frames));
            }
            info
        });
    egui::Panel::top("watch_header")
        .frame(
            egui::Frame::new()
                .fill(theme::BG)
                .inner_margin(egui::Margin::symmetric(14, 8)),
        )
        .show(ui, |ui| {
            // Right side first so the title truncates at the remaining width.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if on_twitch {
                    ui.add_enabled(false, egui::Button::new("Following"))
                        .on_disabled_hover_text("Followed on Twitch: unfollow on twitch.tv");
                } else {
                    let label = if following { "Unfollow" } else { "Follow" };
                    if ui.button(label).clicked() {
                        toggle_follow = true;
                    }
                }
                if let Some(info) = stats {
                    ui.label(RichText::new(info).small().color(MUTED));
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if let Some(c) = &info {
                        if let Some(img) = (!c.avatar_url.is_empty())
                            .then(|| app.images.get(&c.avatar_url, 70))
                            .flatten()
                        {
                            ui.add(
                                egui::Image::new((img.texture.id(), vec2(36.0, 36.0)))
                                    .corner_radius(18),
                            );
                        }
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&c.display_name).size(16.0).strong());
                                if let Some(s) = &c.stream {
                                    ui.label(RichText::new("LIVE").small().strong().color(LIVE));
                                    ui.label(
                                        RichText::new(format!(
                                            "{} viewers",
                                            super::compact_number(s.viewers)
                                        ))
                                        .small()
                                        .color(MUTED),
                                    );
                                    if !s.game.is_empty() {
                                        ui.label(RichText::new(&s.game).small().color(ACCENT));
                                    }
                                } else {
                                    ui.label(RichText::new("offline").small().color(MUTED));
                                }
                            });
                            if let Some(s) = &c.stream {
                                ui.add(
                                    egui::Label::new(RichText::new(&s.title).color(theme::TEXT))
                                        .truncate(),
                                );
                            }
                        });
                    } else {
                        ui.label(RichText::new(&login).size(16.0).strong());
                        ui.spinner();
                    }
                });
            });
        });
    if toggle_follow {
        if following {
            app.unfollow(&login);
        } else {
            app.follow(&login);
        }
    }
}

fn controls(app: &mut App, ui: &mut egui::Ui) {
    let player = app.player.clone();
    let state = player.as_ref().map(|p| p.state()).unwrap_or_default();
    let mut quality_choice = None;
    let mut retry = false;
    let mut back = false;
    egui::Panel::bottom("watch_controls")
        .frame(
            egui::Frame::new()
                .fill(theme::BAR)
                .inner_margin(egui::Margin::symmetric(12, 6)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Home").clicked() {
                    back = true;
                }
                if let Some(p) = &player {
                    let icon = if state.paused { "Play" } else { "Pause" };
                    if ui
                        .button(icon)
                        .on_hover_text("Play / pause (Space)")
                        .clicked()
                    {
                        p.set_paused(!state.paused);
                    }
                    let s = &mut app.cfg.settings;
                    let mute_icon = if s.muted { "Unmute" } else { "Mute" };
                    if ui.button(mute_icon).on_hover_text("Mute (M)").clicked() {
                        s.muted = !s.muted;
                        p.set_muted(s.muted);
                    }
                    let mut vol = s.volume;
                    let r = ui.add(egui::Slider::new(&mut vol, 0.0..=100.0).show_value(false));
                    if r.changed() {
                        s.volume = vol;
                        p.set_volume(vol);
                        if s.muted && vol > 0.0 {
                            s.muted = false;
                            p.set_muted(false);
                        }
                    }
                    if r.drag_stopped() || r.clicked() {
                        app.save_config();
                    }
                }
                if let Some(w) = &app.watch
                    && !w.qualities.is_empty()
                {
                    let current = w
                        .quality
                        .and_then(|i| w.qualities.get(i))
                        .map_or("-", |q| q.name.as_str());
                    egui::ComboBox::from_id_salt("quality")
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            for (i, q) in w.qualities.iter().enumerate() {
                                if ui.selectable_label(w.quality == Some(i), &q.name).clicked() {
                                    quality_choice = Some(i);
                                }
                            }
                        });
                }
                if let Some(p) = &player {
                    let mut ll = app.cfg.settings.low_latency;
                    if ui
                        .checkbox(&mut ll, "Low latency")
                        .on_hover_text("Start at the newest segment with a small buffer")
                        .changed()
                    {
                        app.cfg.settings.low_latency = ll;
                        p.set_low_latency(ll);
                        app.save_config();
                    }
                }
                if app.watch.as_ref().is_some_and(|w| w.error.is_some())
                    || matches!(state.status, Status::Error(_) | Status::Ended)
                {
                    retry = ui.button("Retry").clicked();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let chat_label = if app.cfg.settings.show_chat {
                        "Hide chat"
                    } else {
                        "Show chat"
                    };
                    if ui.button(chat_label).clicked() {
                        app.cfg.settings.show_chat = !app.cfg.settings.show_chat;
                        app.save_config();
                    }
                    if ui
                        .button("Fullscreen")
                        .on_hover_text("Fullscreen (F, or double-click the video)")
                        .clicked()
                    {
                        app.fullscreen = true;
                        ui.ctx()
                            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                    }
                });
            });
        });
    if back {
        app.go_home();
    } else if let Some(i) = quality_choice {
        app.select_quality(i);
    } else if retry {
        app.resolve_playlist();
    }
}

fn video(app: &mut App, ui: &mut egui::Ui) {
    let rect = ui.max_rect();
    let resp = ui.allocate_rect(rect, egui::Sense::click());
    if resp.double_clicked() {
        app.fullscreen = !app.fullscreen;
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(app.fullscreen));
    }

    let message = overlay_message(app);
    let playing = app.watch.as_ref().is_some_and(|w| w.quality.is_some());
    if playing && let Some(p) = app.player.clone() {
        match &app.video {
            Video::Gl(gp) => {
                ui.painter().add(p.paint_callback(rect, gp.clone()));
            }
            Video::Software => {
                let ppp = ui.ctx().pixels_per_point();
                let (w, h) = ((rect.width() * ppp) as u32, (rect.height() * ppp) as u32);
                if w > 0
                    && h > 0
                    && let Ok((img, new)) = p.render_sw(w, h, Duration::ZERO)
                    && (new || app.sw_texture.is_none())
                {
                    match &mut app.sw_texture {
                        Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                        None => {
                            app.sw_texture = Some(ui.ctx().load_texture(
                                "video",
                                img,
                                egui::TextureOptions::LINEAR,
                            ))
                        }
                    }
                }
                if let Some(t) = &app.sw_texture {
                    ui.painter().image(
                        t.id(),
                        rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
            }
            Video::Disabled => {}
        }
    }
    if let Some((text, spinner)) = message {
        let painter = ui.painter();
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            text,
            egui::FontId::proportional(16.0),
            MUTED,
        );
        if spinner {
            let r = egui::Rect::from_center_size(rect.center() + vec2(0.0, 32.0), vec2(22.0, 22.0));
            ui.put(r, egui::Spinner::new().size(22.0));
        }
    }
}

fn overlay_message(app: &App) -> Option<(String, bool)> {
    if let Some(e) = &app.player_error {
        return Some((format!("Video unavailable: {e}"), false));
    }
    let w = app.watch.as_ref()?;
    if let Some(e) = &w.error {
        return Some((e.clone(), false));
    }
    if w.resolving {
        return Some(("Loading stream...".into(), true));
    }
    match app.player.as_ref().map(|p| p.state().status) {
        Some(Status::Loading) => Some(("Loading stream...".into(), true)),
        Some(Status::Buffering) => Some(("Buffering...".into(), true)),
        Some(Status::Error(e)) => Some((format!("Playback error: {e}"), false)),
        Some(Status::Ended) => Some(("Stream ended.".into(), false)),
        _ => None,
    }
}
