//! glint: a native, lightweight live-stream viewer (video + chat).
//!
//! Layout:
//! - [`twitch`]  GQL metadata, playback token, usher HLS playlist parsing.
//! - [`player`]  libmpv (loaded at runtime) + OpenGL / software render paths.
//! - [`chat`]    IRC-over-WebSocket chat (anonymous or signed in) and message model.
//! - [`emotes`]  Twitch / 7TV / BTTV / FFZ emote sets.
//! - [`images`]  memory-bounded texture cache for emotes, badges, thumbnails.
//! - [`store`]   locally saved follow list and settings.
//! - [`auth`]    Sign in with Twitch (OAuth device code), Helix, OS keychain.
//! - [`ui`]      egui views.

pub mod app;
pub mod auth;
pub mod chat;
pub mod emotes;
pub mod gltest;
pub mod images;
pub mod net;
pub mod player;
pub mod store;
pub mod sysinfo;
pub mod twitch;
pub mod ui;

/// Save an egui image as PNG (used by `--probe`, `--gl-test` and the snapshot tests).
pub fn save_png(img: &egui::ColorImage, path: &std::path::Path) -> anyhow::Result<()> {
    let [w, h] = img.resolution();
    let bytes: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_array()).collect();
    let buf = image::RgbaImage::from_raw(w as u32, h as u32, bytes)
        .ok_or_else(|| anyhow::anyhow!("image buffer"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    buf.save(path)
        .map_err(|e| anyhow::anyhow!("write {}: {e}", path.display()))?;
    Ok(())
}
