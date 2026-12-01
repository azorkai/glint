//! Watch screen: the video with rounded corners, an info and controls card under it, and the
//! chat pane on the right. All of it sits on the channel's own blurred picture.

use std::time::Duration;

use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Ui, UiBuilder, Vec2, vec2};

use super::theme::{self, LIVE, MUTED, TEXT};
use super::widgets::{self, Icon, RoundStyle};
use crate::app::{App, Video};
use crate::player::Status;

const INFO_H: f32 = 136.0;
const GAP: f32 = 16.0;

pub fn show(app: &mut App, ui: &mut Ui, screen: Rect, body: Rect) {
    handle_keys(app, ui);
    if app.fullscreen {
        video(app, ui, screen, screen, false);
        return;
    }
    let mut left = body;
    if app.cfg.settings.show_chat {
        let max_w = (body.width() * 0.45).clamp(260.0, 560.0);
        let cw = app.cfg.settings.chat_width.clamp(260.0, max_w);
        let chat = Rect::from_min_max(Pos2::new(body.right() - cw, body.top()), body.max);
        left = Rect::from_min_max(body.min, Pos2::new(chat.left() - GAP, body.bottom()));
        if let Some((dx, done)) = super::splitter(ui, chat.left() - GAP / 2.0, body.top() + 24.0, body.bottom() - 24.0) {
            app.cfg.settings.chat_width = (cw - dx).clamp(260.0, max_w);
            if done {
                app.save_config();
            }
        }
        app.look.backdrop.glass(ui.painter(), screen, chat, theme::R_PANEL, theme::GLASS, theme::shadow());
        let mut child = ui.new_child(UiBuilder::new().max_rect(chat));
        child.set_clip_rect(chat);
        super::chat::show(app, &mut child);
    }

    // The video keeps 16:9 and is centered in what is left above the card.
    let vh_max = (left.height() - INFO_H - GAP).max(120.0);
    let vw = left.width().min(vh_max * 16.0 / 9.0);
    let vh = vw * 9.0 / 16.0;
    let x = left.center().x - vw / 2.0;
    let top = left.top() + ((left.height() - vh - GAP - INFO_H) / 2.0).clamp(0.0, 8.0);
    let vrect = Rect::from_min_size(Pos2::new(x, top), vec2(vw, vh));
    let info = Rect::from_min_size(Pos2::new(x, vrect.bottom() + GAP), vec2(vw, INFO_H));
    video(app, ui, screen, vrect, true);
    info_card(app, ui, screen, info);
}

fn handle_keys(app: &mut App, ui: &mut Ui) {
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
        toggle_fullscreen(app, ui);
    }
}

fn toggle_fullscreen(app: &mut App, ui: &Ui) {
    app.fullscreen = !app.fullscreen;
    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(app.fullscreen));
}

fn stats_line(app: &App) -> Option<String> {
    let st = app.player.as_ref().map(|p| p.state()).filter(|st| st.width > 0)?;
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
    Some(info)
}

/// Channel, title, follow; then the player controls.
fn info_card(app: &mut App, ui: &mut Ui, screen: Rect, rect: Rect) {
    let Some(w) = app.watch.as_ref() else { return };
    app.look.backdrop.glass(ui.painter(), screen, rect, theme::R_PANEL, theme::GLASS, theme::shadow());
    let login = w.login.clone();
    let info = w.info.clone();
    let following = app.cfg.is_following(&login);
    let on_twitch = app.auth.signed_in() && app.cfg.is_twitch_follow(&login);
    let stats = stats_line(app);
    let mut toggle_follow = false;

    let inner = rect.shrink2(vec2(20.0, 16.0));
    let row1 = Rect::from_min_size(inner.min, vec2(inner.width(), 52.0));
    let p = ui.painter().clone();

    // Follow (the card's one primary action) on the right.
    let mut right = ui.new_child(UiBuilder::new().max_rect(row1).layout(egui::Layout::right_to_left(egui::Align::Center)));
    if on_twitch {
        right
            .add_enabled(false, egui::Button::new(theme::text("Following", 13.5, theme::MEDIUM)).corner_radius(theme::R_PILL).min_size(vec2(0.0, 34.0)))
            .on_disabled_hover_text("Followed on Twitch: unfollow on twitch.tv");
    } else if following {
        toggle_follow = widgets::secondary_button(&mut right, "Unfollow").clicked();
    } else {
        toggle_follow = widgets::primary_button(&mut right, "Follow").clicked();
    }
    let text_right = right.min_rect().left() - 16.0;

    let a = Rect::from_min_size(Pos2::new(row1.left(), row1.center().y - 24.0), Vec2::splat(48.0));
    let tx = a.right() + 14.0;
    let max_w = (text_right - tx).max(40.0);
    match &info {
        Some(c) => {
            let tex = (!c.avatar_url.is_empty()).then(|| app.images.get(&c.avatar_url, 70)).flatten().map(|i| i.texture.id());
            widgets::avatar(&p, a, tex, &c.display_name);
            let name = widgets::elided(ui, &c.display_name, 19.0, theme::SEMIBOLD, TEXT, max_w * 0.5);
            let name_w = name.size().x;
            let y0 = row1.top() + 2.0;
            p.galley(Pos2::new(tx, y0), name, TEXT);
            let mut x = tx + name_w + 10.0;
            let mid = y0 + 12.0;
            if let Some(s) = &c.stream {
                let pill = widgets::label_pill(&p, Pos2::new(x, mid - 11.0), "LIVE", Some(LIVE), true);
                x = pill.right() + 10.0;
                let mut meta = format!("{} viewers", super::compact_number(s.viewers));
                if !s.game.is_empty() {
                    meta.push_str("  \u{b7}  ");
                    meta.push_str(&s.game);
                }
                let g = widgets::elided(ui, &meta, 13.0, theme::MEDIUM, MUTED, (text_right - x).max(20.0));
                p.galley(Pos2::new(x, mid - g.size().y / 2.0), g, MUTED);
                let title = widgets::elided(ui, &s.title, 14.0, theme::REGULAR, TEXT.gamma_multiply(0.92), max_w);
                p.galley(Pos2::new(tx, y0 + 30.0), title, TEXT);
            } else {
                let pill = widgets::label_pill(&p, Pos2::new(x, mid - 11.0), "OFFLINE", None, true);
                let _ = pill;
                let g = widgets::elided(ui, "Not live right now. Chat stays open.", 14.0, theme::REGULAR, MUTED, max_w);
                p.galley(Pos2::new(tx, y0 + 30.0), g, MUTED);
            }
        }
        None => {
            widgets::avatar(&p, a, None, &login);
            widgets::text_at(&p, &login, Pos2::new(tx, a.center().y), egui::Align2::LEFT_CENTER, 19.0, theme::SEMIBOLD, TEXT);
            let r = Rect::from_center_size(Pos2::new(tx + 140.0, a.center().y), Vec2::splat(18.0));
            ui.put(r, egui::Spinner::new().size(16.0).color(MUTED));
        }
    }

    // Hairline, then the controls.
    let line_y = row1.bottom() + 12.0;
    p.line_segment([Pos2::new(rect.left() + 20.0, line_y), Pos2::new(rect.right() - 20.0, line_y)], Stroke::new(1.0, theme::HAIRLINE));
    let row2 = Rect::from_min_max(Pos2::new(inner.left() - 4.0, line_y + 8.0), Pos2::new(inner.right() + 4.0, inner.bottom() + 6.0));
    let mut c = ui.new_child(UiBuilder::new().max_rect(row2).layout(egui::Layout::left_to_right(egui::Align::Center)));
    controls(app, &mut c, stats);

    if toggle_follow {
        if following {
            app.unfollow(&login);
        } else {
            app.follow(&login);
        }
    }
}

fn controls(app: &mut App, ui: &mut Ui, stats: Option<String>) {
    let player = app.player.clone();
    let state = player.as_ref().map(|p| p.state()).unwrap_or_default();
    let mut quality_choice = None;
    let mut retry = false;
    let mut back = false;
    let mut fullscreen = false;
    ui.spacing_mut().item_spacing.x = 6.0;
    const D: f32 = 34.0;
    if widgets::round_button(ui, Icon::Back, D, RoundStyle::Soft, true, "Home").clicked() {
        back = true;
    }
    ui.add_space(6.0);
    if let Some(p) = &player {
        let (icon, label) = if state.paused { (Icon::Play, "Play (Space)") } else { (Icon::Pause, "Pause (Space)") };
        if widgets::round_button(ui, icon, D, RoundStyle::Soft, true, label).clicked() {
            p.set_paused(!state.paused);
        }
        let s = &mut app.cfg.settings;
        let (icon, label) = if s.muted { (Icon::Muted, "Unmute (M)") } else { (Icon::Volume, "Mute (M)") };
        if widgets::round_button(ui, icon, D, RoundStyle::Soft, true, label).clicked() {
            s.muted = !s.muted;
            p.set_muted(s.muted);
        }
        let mut vol = s.volume;
        ui.spacing_mut().slider_width = 96.0;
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
        ui.add_space(6.0);
    }
    if let Some(w) = &app.watch
        && !w.qualities.is_empty()
    {
        let current = w.quality.and_then(|i| w.qualities.get(i)).map_or("-", |q| q.name.as_str());
        egui::ComboBox::from_id_salt("quality")
            .selected_text(theme::text(current, 13.0, theme::MEDIUM))
            .height(320.0)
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
            .toggle_value(&mut ll, theme::text("Low latency", 13.0, theme::MEDIUM))
            .on_hover_text("Start at the newest segment with a small buffer")
            .changed()
        {
            app.cfg.settings.low_latency = ll;
            p.set_low_latency(ll);
            app.save_config();
        }
    }
    if app.watch.as_ref().is_some_and(|w| w.error.is_some()) || matches!(state.status, Status::Error(_) | Status::Ended) {
        retry = widgets::secondary_button(ui, "Retry").clicked();
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if widgets::round_button(ui, Icon::Fullscreen, D, RoundStyle::Soft, true, "Fullscreen (F, or double-click the video)").clicked() {
            fullscreen = true;
        }
        let label = if app.cfg.settings.show_chat { "Hide chat" } else { "Show chat" };
        if widgets::round_button(ui, Icon::Chat, D, RoundStyle::Soft, true, label).clicked() {
            app.cfg.settings.show_chat = !app.cfg.settings.show_chat;
            app.save_config();
        }
        if let Some(s) = stats {
            ui.add_space(6.0);
            ui.add(egui::Label::new(theme::text(s, 11.5, theme::MEDIUM).color(MUTED)).truncate());
        }
    });
    if fullscreen {
        toggle_fullscreen(app, ui);
    }
    if back {
        app.go_home();
    } else if let Some(i) = quality_choice {
        app.select_quality(i);
    } else if retry {
        app.resolve_playlist();
    }
}

fn video(app: &mut App, ui: &mut Ui, screen: Rect, rect: Rect, rounded: bool) {
    let resp = ui.interact(rect, egui::Id::unique("glint-video"), Sense::click());
    if resp.double_clicked() {
        toggle_fullscreen(app, ui);
    }
    let radius = if rounded { theme::R_VIDEO } else { 0 };
    ui.painter().rect_filled(rect, CornerRadius::same(radius), Color32::BLACK);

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
                        None => app.sw_texture = Some(ui.ctx().load_texture("video", img, egui::TextureOptions::LINEAR)),
                    }
                }
                if let Some(t) = &app.sw_texture {
                    ui.painter().image(t.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
            }
            Video::Disabled => {}
        }
    }
    let has_frame = playing && app.player.as_ref().is_some_and(|p| p.state().width > 0);
    let failed = message.as_ref().is_some_and(|(_, spinner)| !spinner);
    if !has_frame || failed {
        // Not playing: the channel's latest thumbnail (or offline banner) as a poster, else its
        // blurred picture, instead of a black hole.
        match poster(app) {
            Some(img) => {
                let uv = cover_uv(vec2(img.size[0] as f32, img.size[1] as f32), rect.size());
                ui.painter().add(egui::epaint::RectShape::filled(rect, CornerRadius::same(radius), Color32::from_gray(150)).with_texture(img.texture.id(), uv));
            }
            None => app.look.backdrop.glass(ui.painter(), screen, rect, radius, Color32::from_black_alpha(60), egui::Shadow::NONE),
        }
    }
    if let Some((text, spinner)) = message {
        let p = ui.painter();
        let g = widgets::elided(ui, &text, 15.0, theme::MEDIUM, TEXT, rect.width() - 80.0);
        let size = g.size() + vec2(40.0, 22.0);
        let box_rect = Rect::from_center_size(rect.center() + vec2(0.0, if spinner { -18.0 } else { 0.0 }), size);
        p.rect_filled(box_rect, CornerRadius::same(theme::R_PILL), Color32::from_black_alpha(140));
        p.rect_stroke(box_rect, CornerRadius::same(theme::R_PILL), Stroke::new(1.0, Color32::from_white_alpha(26)), egui::StrokeKind::Inside);
        p.galley(box_rect.center() - g.size() / 2.0, g, TEXT);
        if spinner {
            let r = Rect::from_center_size(box_rect.center() + vec2(0.0, 44.0), vec2(22.0, 22.0));
            ui.put(r, egui::Spinner::new().size(22.0).color(TEXT.gamma_multiply(0.8)));
        }
    }
    if rounded {
        app.look.backdrop.round_corners(ui.painter(), screen, rect, radius as f32);
        ui.painter().rect_stroke(rect, CornerRadius::same(radius), Stroke::new(1.0, Color32::from_white_alpha(16)), egui::StrokeKind::Inside);
    }
}

/// What to show in the video area before the first frame.
fn poster(app: &mut App) -> Option<crate::images::Loaded> {
    let w = app.watch.as_ref()?;
    let c = w.info.as_ref()?;
    match &c.stream {
        Some(s) if !s.preview_url.is_empty() => {
            let url = s.preview_url.clone();
            app.images.peek(&url).or_else(|| app.images.get(&url, 640))
        }
        Some(_) => None,
        None => {
            let url = w.offline_image.clone()?;
            app.images.get(&url, 1280)
        }
    }
}

/// UVs that scale an image of `size` to cover an area of `area`, centered.
fn cover_uv(size: Vec2, area: Vec2) -> Rect {
    let k = (area.x / size.x).max(area.y / size.y);
    let shown = size * k;
    let (du, dv) = ((shown.x - area.x) / shown.x / 2.0, (shown.y - area.y) / shown.y / 2.0);
    Rect::from_min_max(Pos2::new(du, dv), Pos2::new(1.0 - du, 1.0 - dv))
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
