//! glint: a native, lightweight live-stream viewer (video + chat).
//!
//! Layout:
//! - [`twitch`]  GQL metadata, playback token, usher HLS playlist parsing.
//! - [`player`]  libmpv (loaded at runtime) + OpenGL / software render paths.
//! - [`chat`]    anonymous IRC-over-WebSocket chat reader and message model.
//! - [`emotes`]  Twitch / 7TV / BTTV / FFZ emote sets.
//! - [`images`]  memory-bounded texture cache for emotes, badges, thumbnails.
//! - [`store`]   locally saved follow list and settings.
//! - [`auth`]    (planned) OAuth device-code login; not wired yet.
//! - [`ui`]      egui views.

pub mod app;
pub mod auth;
pub mod chat;
pub mod emotes;
pub mod images;
pub mod net;
pub mod player;
pub mod store;
pub mod sysinfo;
pub mod twitch;
pub mod ui;
