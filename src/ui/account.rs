//! Twitch account: the top-bar widget and the sign-in dialog.

use std::time::Instant;

use egui::{Align, Layout, RichText, vec2};

use super::theme::{ACCENT, LIVE, MUTED};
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
        ui.menu_button(RichText::new(&name).strong(), |ui| {
            ui.label(RichText::new(format!("Signed in to Twitch as {login}")).color(MUTED));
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
        let avatar = app
            .auth
            .profile
            .as_ref()
            .map(|p| p.profile_image_url.clone())
            .filter(|u| !u.is_empty());
        match avatar.and_then(|u| app.images.get(&u, 70)) {
            Some(img) => {
                ui.add(egui::Image::new((img.texture.id(), vec2(26.0, 26.0))).corner_radius(13));
            }
            None => {
                let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(r.center(), 13.0, egui::Color32::from_rgb(40, 42, 52));
            }
        }
        if sign_out {
            app.sign_out();
        }
    } else if app.auth.restoring {
        ui.spinner();
    } else {
        if ui
            .button("Sign in with Twitch")
            .on_hover_text("Import your follows and chat as yourself")
            .clicked()
        {
            app.begin_sign_in();
        }
        if let Some(n) = &app.auth.notice {
            ui.label(RichText::new(n).small().color(LIVE));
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
pub fn dialog(app: &mut App, ui: &mut egui::Ui) {
    let Some(state) = app.auth.dialog.clone() else {
        return;
    };
    let mut action = None;
    let modal = egui::Modal::new(egui::Id::unique("glint_sign_in")).show(ui.ctx(), |ui| {
        ui.set_width(440.0);
        ui.heading(RichText::new("Sign in with Twitch").strong());
        ui.add_space(8.0);
        match &state {
            SignInDialog::Requesting => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Asking Twitch for a code...");
                });
            }
            SignInDialog::Code {
                code,
                expires_at,
                copied,
            } => {
                ui.label(
                    "1. Open twitch.tv/activate in a browser where you are logged in to Twitch.",
                );
                ui.label("2. Enter this code and approve glint:");
                ui.add_space(10.0);
                ui.vertical_centered(|ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(&code.user_code)
                                .size(44.0)
                                .monospace()
                                .strong()
                                .color(ACCENT),
                        )
                        .selectable(true),
                    );
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Copy code").clicked() {
                        action = Some(Action::Copy(code.user_code.clone()));
                    }
                    if ui
                        .button("Open in browser")
                        .on_hover_text(auth::ACTIVATE_URL)
                        .clicked()
                    {
                        action = Some(Action::Open(auth::activation_url(code)));
                    }
                    if *copied {
                        ui.label(RichText::new("Copied").small().color(MUTED));
                    }
                });
                ui.add_space(8.0);
                let left = expires_at
                    .saturating_duration_since(Instant::now())
                    .as_secs();
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new(format!(
                            "Waiting for approval. The code expires in {}:{:02}.",
                            left / 60,
                            left % 60
                        ))
                        .color(MUTED),
                    );
                });
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs(1));
            }
            SignInDialog::Failed(msg) => {
                ui.label(RichText::new(msg).color(LIVE));
                ui.add_space(6.0);
                if auth::is_configured(&auth::client_id()) && ui.button("Try again").clicked() {
                    action = Some(Action::Retry);
                }
            }
        }
        ui.add_space(10.0);
        ui.separator();
        ui.label(
            RichText::new(
                "glint asks Twitch for: reading who you follow, reading chat and sending chat \
                 messages as you. The tokens stay in your OS keychain.",
            )
            .small()
            .color(MUTED),
        );
        ui.add_space(6.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let label = if matches!(state, SignInDialog::Failed(_)) {
                "Close"
            } else {
                "Cancel"
            };
            if ui.button(label).clicked() {
                action = Some(Action::Close);
            }
        });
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
