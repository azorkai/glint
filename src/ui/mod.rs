//! egui views. `docs/DESIGN.md` describes the look; tokens are in [`theme`].

mod account;
mod chat;
pub mod glass;
mod home;
pub mod theme;
mod watch;
mod widgets;

use egui::{Align, Color32, CornerRadius, Id, Layout, Pos2, Rect, Sense, Shape, Ui, UiBuilder, Vec2, ViewportCommand};

use crate::app::{App, Screen};
use widgets::{Icon, RoundStyle};

/// View state that is not app state: textures behind the glass and the window chrome.
pub struct Look {
    pub(crate) backdrop: glass::Backdrop,
    /// glint draws its own title bar (the window has no system decorations).
    pub(crate) custom_chrome: bool,
}

impl Default for Look {
    fn default() -> Self {
        Look { backdrop: glass::Backdrop::default(), custom_chrome: true }
    }
}

const CHIP_H: f32 = 38.0;

pub fn root(app: &mut App, ui: &mut Ui) {
    let screen = ui.max_rect();
    let ctx = ui.ctx().clone();
    match backdrop_url(app) {
        Target::Keep => app.look.backdrop.drain(&ctx),
        Target::Url(u) => app.look.backdrop.want(&ctx, u.as_deref(), app.network),
    }
    app.look.backdrop.paint_background(ui.painter(), screen);

    let body = if app.fullscreen {
        screen
    } else {
        title_bar(app, ui, screen);
        Rect::from_min_max(
            Pos2::new(screen.left() + theme::S4, screen.top() + theme::TITLE_BAR + theme::S1),
            Pos2::new(screen.right() - theme::S4, screen.bottom() - theme::S4),
        )
    };
    match app.screen {
        Screen::Home => home::show(app, ui, screen, body),
        Screen::Watch => watch::show(app, ui, screen, body),
    }
    account::dialog(app, ui, screen);
    if !app.fullscreen {
        resize_edges(app, ui, screen);
    }
}

enum Target {
    /// Still loading: leave the current backdrop.
    Keep,
    /// `None`: the built-in gradient.
    Url(Option<String>),
}

/// The picture under the glass: the channel being watched (its live thumbnail, or its offline
/// banner), and on the home screen the biggest live channel you follow, else the biggest
/// live channel.
fn backdrop_url(app: &App) -> Target {
    match app.screen {
        Screen::Watch => {
            let Some(w) = &app.watch else { return Target::Url(None) };
            match &w.info {
                Some(c) => match (&c.stream, &w.offline_image) {
                    (Some(s), _) if !s.preview_url.is_empty() => Target::Url(Some(s.preview_url.clone())),
                    (_, Some(banner)) => Target::Url(Some(banner.clone())),
                    _ => Target::Url(None),
                },
                None => Target::Keep,
            }
        }
        Screen::Home => {
            let pick = |list: &mut dyn Iterator<Item = &crate::twitch::ChannelInfo>| {
                list.filter_map(|c| c.stream.as_ref())
                    .filter(|s| !s.preview_url.is_empty())
                    .max_by_key(|s| s.viewers)
                    .map(|s| s.preview_url.clone())
            };
            let url = pick(&mut app.home.follows.values()).or_else(|| pick(&mut app.home.top.iter()));
            if url.is_none() && app.home.loading {
                Target::Keep
            } else {
                Target::Url(url)
            }
        }
    }
}

/// A chip of glass sized to what `add` lays out, right-aligned to `right` (or left-aligned
/// to `left`). Returns the chip's rect.
fn chip(app: &mut App, ui: &mut Ui, screen: Rect, anchor: Pos2, from_right: bool, add: impl FnOnce(&mut App, &mut Ui)) -> Rect {
    let bg = ui.painter().add(Shape::Noop);
    let pad = 6.0;
    let max = if from_right {
        Rect::from_min_max(Pos2::new(screen.left(), anchor.y - CHIP_H / 2.0), Pos2::new(anchor.x - pad, anchor.y + CHIP_H / 2.0))
    } else {
        Rect::from_min_max(Pos2::new(anchor.x + pad, anchor.y - CHIP_H / 2.0), Pos2::new(screen.right(), anchor.y + CHIP_H / 2.0))
    };
    let layout = if from_right { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) };
    let mut child = ui.new_child(UiBuilder::new().max_rect(max).layout(layout));
    child.spacing_mut().item_spacing.x = 4.0;
    add(app, &mut child);
    let used = child.min_rect();
    let rect = Rect::from_min_max(Pos2::new(used.left() - pad, max.top()), Pos2::new(used.right() + pad, max.bottom()));
    let shapes = app.look.backdrop.glass_shapes(screen, rect, theme::R_PILL, theme::GLASS_DENSE, theme::chip_shadow());
    ui.painter().set(bg, Shape::Vec(shapes));
    rect
}

fn title_bar(app: &mut App, ui: &mut Ui, screen: Rect) {
    let bar = Rect::from_min_size(screen.min, Vec2::new(screen.width(), theme::TITLE_BAR));
    let y = bar.top() + theme::TITLE_BAR / 2.0 + 2.0;
    if app.look.custom_chrome {
        let drag = ui.interact(bar, Id::unique("glint-title-bar"), Sense::click_and_drag());
        if drag.double_clicked() {
            let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        } else if drag.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
    }

    // Wordmark: home.
    let painter = ui.painter().clone();
    let word = painter.layout_job(theme::job("glint", 16.0, theme::BOLD, theme::TEXT));
    let mark = Rect::from_min_size(Pos2::new(bar.left() + theme::S4, y - CHIP_H / 2.0), Vec2::new(word.size().x + 52.0, CHIP_H));
    let home = ui.interact(mark, Id::unique("glint-home"), Sense::click());
    home.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Home"));
    let lift = ui.ctx().animate_bool_with_time(home.id, home.hovered(), 0.12);
    app.look.backdrop.glass(&painter, screen, mark, theme::R_PILL, theme::GLASS_DENSE, theme::chip_shadow());
    if lift > 0.0 {
        painter.rect_filled(mark, CornerRadius::same(theme::R_PILL), theme::HOVER.gamma_multiply(lift * 1.5));
    }
    paint_mark(&painter, Pos2::new(mark.left() + 21.0, mark.center().y));
    painter.galley(Pos2::new(mark.left() + 38.0, mark.center().y - word.size().y / 2.0 - 0.5), word, theme::TEXT);
    if home.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Home").clicked() {
        app.go_home();
    }

    // Search: open or follow a channel.
    let search = chip(app, ui, screen, Pos2::new(mark.right() + 10.0, y), false, search_field);

    // Window buttons, then the account.
    let mut right = bar.right() - theme::S4;
    if app.look.custom_chrome {
        let r = chip(app, ui, screen, Pos2::new(right, y), true, |_, ui| window_buttons(ui));
        right = r.left() - 10.0;
    }
    let acc = chip(app, ui, screen, Pos2::new(right, y), true, |app, ui| {
        account::top_bar_widget(app, ui);
        // Only meaningful for the real app (tests run inside a much bigger process).
        if matches!(app.video, crate::app::Video::Gl(_)) {
            let ram = memory_label();
            if !ram.is_empty() {
                ui.add_space(4.0);
                ui.label(theme::text(ram, 11.5, theme::MEDIUM).color(theme::MUTED))
                    .on_hover_text("Memory used by glint (working set)");
                ui.add_space(2.0);
            }
        }
    });
    let _ = (search, acc);
}

fn search_field(app: &mut App, ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(22.0, 22.0), Sense::hover());
    widgets::paint_icon(ui.painter(), Icon::Search, r.center() + Vec2::new(3.0, 0.0), 13.0, theme::MUTED);
    let login = crate::twitch::normalize_login(&app.search);
    let width = if login.is_some() { 196.0 } else { 280.0 };
    let edit = egui::TextEdit::singleline(&mut app.search)
        .hint_text(theme::text("Channel name or URL", 13.5, theme::REGULAR).color(theme::MUTED))
        .font(egui::FontId::proportional(13.5))
        .frame(egui::Frame::NONE)
        .desired_width(width)
        .margin(egui::Margin::symmetric(4, 0));
    let resp = ui.add(edit);
    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if let Some(l) = login {
        let following = app.cfg.is_following(&l);
        ui.spacing_mut().button_padding = Vec2::new(12.0, 4.0);
        let watch = small_pill(ui, "Watch", true, true);
        let follow = small_pill(ui, if following { "Following" } else { "Follow" }, false, !following);
        if enter || watch.clicked() {
            app.search.clear();
            app.open_channel(&l);
        } else if follow.clicked() {
            app.search.clear();
            app.follow(&l);
        }
        ui.add_space(-2.0);
    }
}

fn small_pill(ui: &mut Ui, label: &str, primary: bool, enabled: bool) -> egui::Response {
    let (fill, ink) = if primary { (theme::ACCENT, theme::ON_ACCENT) } else { (theme::CONTROL, theme::TEXT) };
    ui.add_enabled(
        enabled,
        egui::Button::new(theme::text(label, 12.5, theme::SEMIBOLD).color(ink))
            .fill(fill)
            .stroke(egui::Stroke::NONE)
            .corner_radius(theme::R_PILL)
            .min_size(Vec2::new(0.0, 28.0)),
    )
}

fn window_buttons(ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    ui.spacing_mut().item_spacing.x = 2.0;
    if widgets::round_button(ui, Icon::Close, 30.0, RoundStyle::Close, true, "Close").clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
    let (icon, label) = if maximized { (Icon::Restore, "Restore") } else { (Icon::Maximize, "Maximize") };
    if widgets::round_button(ui, icon, 30.0, RoundStyle::Quiet, true, label).clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }
    if widgets::round_button(ui, Icon::Minimize, 30.0, RoundStyle::Quiet, true, "Minimize").clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
    }
}

/// glint's mark: a four-pointed amber glint.
fn paint_mark(p: &egui::Painter, c: Pos2) {
    let (l, w) = (8.5, 2.3);
    let none = egui::Stroke::NONE;
    let v = |x: f32, y: f32| c + Vec2::new(x, y);
    p.add(Shape::convex_polygon(vec![v(0.0, -l), v(w, 0.0), v(0.0, l), v(-w, 0.0)], theme::ACCENT, none));
    p.add(Shape::convex_polygon(vec![v(-l, 0.0), v(0.0, -w), v(l, 0.0), v(0.0, w)], theme::ACCENT, none));
}

/// Invisible edges and corners that start a native resize.
fn resize_edges(app: &App, ui: &mut Ui, screen: Rect) {
    if !app.look.custom_chrome {
        return;
    }
    let ctx = ui.ctx().clone();
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)) {
        return;
    }
    use egui::CursorIcon as C;
    use egui::viewport::ResizeDirection as D;
    let (e, k) = (5.0, 14.0);
    let (l, r, t, b) = (screen.left(), screen.right(), screen.top(), screen.bottom());
    let zones = [
        (Rect::from_min_max(Pos2::new(l, t), Pos2::new(l + k, t + k)), D::NorthWest, C::ResizeNorthWest),
        (Rect::from_min_max(Pos2::new(r - k, t), Pos2::new(r, t + k)), D::NorthEast, C::ResizeNorthEast),
        (Rect::from_min_max(Pos2::new(l, b - k), Pos2::new(l + k, b)), D::SouthWest, C::ResizeSouthWest),
        (Rect::from_min_max(Pos2::new(r - k, b - k), Pos2::new(r, b)), D::SouthEast, C::ResizeSouthEast),
        (Rect::from_min_max(Pos2::new(l + k, t), Pos2::new(r - k, t + e)), D::North, C::ResizeVertical),
        (Rect::from_min_max(Pos2::new(l + k, b - e), Pos2::new(r - k, b)), D::South, C::ResizeVertical),
        (Rect::from_min_max(Pos2::new(l, t + k), Pos2::new(l + e, b - k)), D::West, C::ResizeHorizontal),
        (Rect::from_min_max(Pos2::new(r - e, t + k), Pos2::new(r, b - k)), D::East, C::ResizeHorizontal),
    ];
    for (i, (rect, dir, cursor)) in zones.into_iter().enumerate() {
        let resp = ui.interact(rect, Id::unique(("glint-resize", i)), Sense::drag());
        if resp.hovered() || resp.dragged() {
            ctx.set_cursor_icon(cursor);
        }
        if resp.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
    }
}

/// A section title with an optional frosted count next to it.
fn heading(ui: &mut Ui, title: &str, count: Option<String>) {
    ui.horizontal(|ui| {
        ui.label(theme::text(title, 22.0, theme::SEMIBOLD).color(theme::TEXT));
        if let Some(c) = count {
            ui.add_space(4.0);
            let g = ui.painter().layout_job(theme::job(c.clone(), 12.0, theme::MEDIUM, theme::MUTED));
            let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 20.0, 24.0), Sense::hover());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &c));
            ui.painter().rect_filled(r, CornerRadius::same(theme::R_PILL), theme::CONTROL);
            ui.painter().rect_stroke(r, CornerRadius::same(theme::R_PILL), egui::Stroke::new(1.0, theme::CONTROL_EDGE), egui::StrokeKind::Inside);
            ui.painter().galley(Pos2::new(r.left() + 10.0, r.center().y - g.size().y / 2.0), g, theme::MUTED);
        }
    });
}

/// A thin draggable line between two panes; returns the drag delta in x.
fn splitter(ui: &mut Ui, x: f32, top: f32, bottom: f32) -> Option<(f32, bool)> {
    let rect = Rect::from_min_max(Pos2::new(x - 5.0, top), Pos2::new(x + 5.0, bottom));
    let resp = ui.interact(rect, Id::unique("glint-splitter"), Sense::drag());
    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.dragged(), 0.12);
    if t > 0.0 {
        let c = rect.center();
        ui.painter().rect_filled(Rect::from_center_size(c, Vec2::new(3.0, 36.0)), CornerRadius::same(2), Color32::from_white_alpha((90.0 * t) as u8));
    }
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    (resp.dragged() || resp.drag_stopped()).then(|| (resp.drag_delta().x, resp.drag_stopped()))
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
