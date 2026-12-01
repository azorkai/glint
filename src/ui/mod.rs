//! egui views.

mod account;
mod chat;
mod home;
pub mod theme;
mod watch;

use egui::{Align, Layout, RichText};

use crate::app::{App, Screen};
use theme::ACCENT;

pub fn root(app: &mut App, ui: &mut egui::Ui) {
    if !app.fullscreen {
        top_bar(app, ui);
    }
    match app.screen {
        Screen::Home => home::show(app, ui),
        Screen::Watch => watch::show(app, ui),
    }
    account::dialog(app, ui);
}

fn top_bar(app: &mut App, ui: &mut egui::Ui) {
    egui::Panel::top("top_bar")
        .frame(
            egui::Frame::new()
                .fill(theme::BAR)
                .inner_margin(egui::Margin::symmetric(12, 8)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let logo = ui.add(
                    egui::Label::new(RichText::new("glint").size(20.0).strong().color(ACCENT))
                        .sense(egui::Sense::click()),
                );
                if logo.on_hover_text("Home").clicked() {
                    app.go_home();
                }
                ui.add_space(12.0);
                let edit = egui::TextEdit::singleline(&mut app.search)
                    .hint_text("Channel name or URL")
                    .desired_width(260.0);
                let resp = ui.add(edit);
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let login = crate::twitch::normalize_login(&app.search);
                let watch = ui.add_enabled(login.is_some(), egui::Button::new("Watch"));
                let follow = ui.add_enabled(
                    login.as_ref().is_some_and(|l| !app.cfg.is_following(l)),
                    egui::Button::new("Follow"),
                );
                if let Some(l) = login {
                    if enter || watch.clicked() {
                        app.search.clear();
                        app.open_channel(&l);
                    } else if follow.clicked() {
                        app.search.clear();
                        app.follow(&l);
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    account::top_bar_widget(app, ui);
                    // Only meaningful for the real app (tests run inside a much bigger process).
                    if matches!(app.video, crate::app::Video::Gl(_)) {
                        ui.add_space(8.0);
                        ui.label(RichText::new(memory_label()).small().color(theme::MUTED))
                            .on_hover_text("Memory used by glint (working set)");
                    }
                });
            });
        });
}

fn memory_label() -> String {
    match crate::sysinfo::working_set_bytes() {
        Some(b) => format!("RAM {:.0} MB", b as f64 / 1_048_576.0),
        None => String::new(),
    }
}

/// `12345` -> `12.3K`
pub fn compact_number(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}K", n as f64 / 1_000.0),
        _ => format!("{:.1}M", n as f64 / 1_000_000.0),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn compact() {
        assert_eq!(super::compact_number(999), "999");
        assert_eq!(super::compact_number(12_345), "12.3K");
        assert_eq!(super::compact_number(2_500_000), "2.5M");
    }
}
