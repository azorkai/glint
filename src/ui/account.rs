//! Twitch account: the top-bar widget and the sign-in dialog.

use std::time::Instant;

use egui::{Align, CornerRadius, Layout, Pos2, Rect, Stroke, vec2};

use super::theme::{self, LIVE, MUTED, TEXT};
use super::widgets;
use crate::app::{App, SignInDialog};
use crate::auth;

/// Right end of the top bar (call inside a right-to-left layout).
pub fn top_bar_widget(app: &mut App, ui: &mut egui::Ui) {
    if app.auth.signed_in() {
        let name = app.auth.display_name();
        let login = app
            .auth
            .account
            .as_ref()
            .and_then(|a| a.login())
            .unwrap_or_default();
        let mut sign_out = false;
        let avatar = app
            .auth
            .profile
            .as_ref()
            .map(|p| p.profile_image_url.clone())
            .filter(|u| !u.is_empty());
        ui.add_space(2.0);
        ui.menu_button(theme::text(&name, 13.5, theme::SEMIBOLD).color(TEXT), |ui| {
            ui.label(theme::text(format!("Signed in to Twitch as {login}"), 12.5, theme::REGULAR).color(MUTED));
            ui.separator();
            if ui
                .button("Sign out")
                .on_hover_text("Revokes glint's access token and deletes it from the OS keychain")
                .clicked()
            {
                sign_out = true;
                ui.close();
            }
        })
        .response
        .on_hover_text("Twitch account");
        let tex = avatar.and_then(|u| app.images.get(&u, 70)).map(|i| i.texture.id());
        let (r, _) = ui.allocate_exact_size(vec2(28.0, 28.0), egui::Sense::hover());
        widgets::avatar(ui.painter(), r, tex, &name);
        if sign_out {
            app.sign_out();
        }
    } else if app.auth.restoring {
        ui.add_space(6.0);
        ui.spinner();
        ui.add_space(6.0);
    } else if auth::is_configured(&auth::client_id()) {
        if ui
            .add(
                egui::Button::new(theme::text("Sign in with Twitch", 13.0, theme::SEMIBOLD).color(TEXT))
                    .fill(theme::CONTROL)
                    .stroke(Stroke::NONE)
                    .corner_radius(theme::R_PILL)
                    .min_size(vec2(0.0, 28.0)),
            )
            .on_hover_text("Import your follows and chat as yourself")
            .clicked()
        {
            app.begin_sign_in();
        }
        if let Some(n) = &app.auth.notice {
            ui.label(theme::text(n, 12.0, theme::MEDIUM).color(LIVE));
        }
    }
}

enum Action {
    Copy(String),
    Open(String),
    Retry,
    Close,
}

/// The modal sign-in dialog, shown while [`crate::app::Auth::dialog`] is set.
pub fn dialog(app: &mut App, ui: &mut egui::Ui, screen: Rect) {
    let Some(state) = app.auth.dialog.clone() else {
        return;
    };
    let mut action = None;
    let backdrop = &app.look.backdrop;
    const PAD: f32 = 32.0;
    let frame = egui::Frame::new().inner_margin(egui::Margin::same(PAD as i8));
    let modal = egui::Modal::new(egui::Id::unique("glint_sign_in"))
        .frame(frame)
        .backdrop_color(egui::Color32::from_black_alpha(120))
        .show(ui.ctx(), |ui| {
        // Glass under the content, sized once the content is laid out.
        let bg = ui.painter().add(egui::Shape::Noop);
        ui.set_width(440.0);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.label(theme::text("Sign in with Twitch", 26.0, theme::SEMIBOLD).color(TEXT));
        ui.add_space(4.0);
        match &state {
            SignInDialog::Requesting => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(theme::text("Asking Twitch for a code...", 14.0, theme::REGULAR).color(MUTED));
                });
            }
            SignInDialog::Code {
                code,
                expires_at,
                copied,
            } => {
                step(ui, 1, "Open twitch.tv/activate in a browser where you are logged in to Twitch.");
                step(ui, 2, "Enter this code and approve glint.");
                ui.add_space(6.0);
                // The code on a raised tile.
                let (tile, _) = ui.allocate_exact_size(vec2(ui.available_width(), 92.0), egui::Sense::hover());
                ui.painter().rect_filled(tile, CornerRadius::same(theme::R_TILE), theme::SURFACE);
                ui.painter().rect_stroke(tile, CornerRadius::same(theme::R_TILE), Stroke::new(1.0, theme::CONTROL_EDGE), egui::StrokeKind::Inside);
                ui.scope_builder(egui::UiBuilder::new().max_rect(tile).layout(Layout::centered_and_justified(egui::Direction::TopDown)), |ui| {
                    ui.add(
                        egui::Label::new(
                            theme::text(&code.user_code, 44.0, theme::SEMIBOLD)
                                .extra_letter_spacing(7.0)
                                .color(TEXT),
                        )
                        .selectable(true),
                    );
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if widgets::primary_button(ui, "Open in browser")
                        .on_hover_text(auth::ACTIVATE_URL)
                        .clicked()
                    {
                        action = Some(Action::Open(auth::activation_url(code)));
                    }
                    if widgets::secondary_button(ui, "Copy code").clicked() {
                        action = Some(Action::Copy(code.user_code.clone()));
                    }
                    if *copied {
                        ui.label(theme::text("Copied", 12.5, theme::MEDIUM).color(MUTED));
                    }
                });
                ui.add_space(6.0);
                let left = expires_at
                    .saturating_duration_since(Instant::now())
                    .as_secs();
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0).color(MUTED));
                    ui.label(
                        theme::text(
                            format!(
                                "Waiting for approval. The code expires in {}:{:02}.",
                                left / 60,
                                left % 60
                            ),
                            13.0,
                            theme::REGULAR,
                        )
                        .color(MUTED),
                    );
                });
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs(1));
            }
            SignInDialog::Failed(msg) => {
                ui.label(theme::text(msg, 14.0, theme::MEDIUM).color(LIVE));
                ui.add_space(6.0);
                if auth::is_configured(&auth::client_id()) && widgets::primary_button(ui, "Try again").clicked() {
                    action = Some(Action::Retry);
                }
            }
        }
        ui.add_space(10.0);
        let y = ui.cursor().top();
        let x0 = ui.min_rect().left();
        ui.painter().line_segment([Pos2::new(x0, y), Pos2::new(x0 + 440.0, y)], Stroke::new(1.0, theme::HAIRLINE));
        ui.add_space(10.0);
        ui.label(
            theme::text(
                "glint asks Twitch for: reading who you follow, reading chat and sending chat \
                 messages as you. The tokens stay in your OS keychain.",
                12.0,
                theme::REGULAR,
            )
            .color(MUTED),
        );
        ui.add_space(8.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let label = if matches!(state, SignInDialog::Failed(_)) {
                "Close"
            } else {
                "Cancel"
            };
            if widgets::secondary_button(ui, label).clicked() {
                action = Some(Action::Close);
            }
        });
        let rect = ui.min_rect().expand(PAD);
        let glass = backdrop.glass_shapes(screen, rect, theme::R_CARD, theme::GLASS_DENSE, theme::shadow());
        ui.painter().set(bg, egui::Shape::Vec(glass));
    });
    if modal.should_close() && action.is_none() {
        action = Some(Action::Close);
    }
    match action {
        Some(Action::Copy(code)) => {
            ui.ctx().copy_text(code);
            if let Some(SignInDialog::Code { copied, .. }) = &mut app.auth.dialog {
                *copied = true;
            }
        }
        // Only on a click: the browser comes to the front because the user asked for it.
        Some(Action::Open(url)) => ui.ctx().open_url(egui::OpenUrl::new_tab(url)),
        Some(Action::Retry) => app.begin_sign_in(),
        Some(Action::Close) => app.cancel_sign_in(),
        None => {}
    }
}

/// A numbered step: a small disc with the number, then the text.
fn step(ui: &mut egui::Ui, n: u32, text: &str) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(24.0, 24.0), egui::Sense::hover());
        ui.painter().circle_filled(r.center(), 12.0, theme::SURFACE);
        widgets::text_at(ui.painter(), &n.to_string(), r.center(), egui::Align2::CENTER_CENTER, 12.0, theme::SEMIBOLD, TEXT);
        ui.add_space(4.0);
        ui.add(egui::Label::new(theme::text(text, 14.0, theme::REGULAR).color(TEXT)).wrap());
    });
}
