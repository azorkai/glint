//! Memory-bounded texture cache for remote images (emotes, badges, thumbnails, avatars).
//!
//! Images are fetched on the shared [`crate::net`] pool, decoded off the UI thread
//! (first frame only for animated GIF/WebP), optionally downscaled, and uploaded as
//! egui textures. Raw bytes are never kept. When more than `max_textures` are alive,
//! the least recently used ones are dropped.

use egui::TextureHandle;

#[derive(Clone)]
pub struct Loaded {
    pub texture: TextureHandle,
    /// Size in pixels of the decoded image.
    pub size: [usize; 2],
}

pub struct ImageCache {
    _private: (),
}

impl ImageCache {
    pub fn new(ctx: egui::Context, max_textures: usize) -> Self {
        let _ = (ctx, max_textures);
        todo!()
    }

    /// Texture for `url` if ready. Otherwise starts a background load (at most once per url;
    /// failures are retried no sooner than 60 s later) and returns `None`.
    /// `max_side` downscales anything larger (keeping aspect ratio) before upload.
    pub fn get(&mut self, url: &str, max_side: u32) -> Option<Loaded> {
        let _ = (url, max_side);
        todo!()
    }

    /// Call once per frame: moves finished decodes into textures and evicts LRU entries.
    pub fn end_frame(&mut self) {}

    pub fn len(&self) -> usize {
        0
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Approximate GPU/CPU bytes held by the cached textures (w*h*4).
    pub fn approx_bytes(&self) -> usize {
        0
    }
}
