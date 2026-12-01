//! Memory-bounded texture cache for remote images (emotes, badges, thumbnails, avatars).
//!
//! Images are fetched on the shared [`crate::net`] pool, decoded off the UI thread
//! (first frame only for animated GIF/WebP), optionally downscaled, and uploaded as
//! egui textures. Raw bytes are never kept. When more than `max_textures` are alive,
//! the least recently used ones are dropped.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use egui::{ColorImage, TextureHandle, TextureOptions};

use crate::net;

/// Failed downloads are not retried sooner than this.
const RETRY_AFTER: Duration = Duration::from_secs(60);
/// Refuse to decode anything with a side larger than this (decompression-bomb guard).
const MAX_DECODE_SIDE: u32 = 8192;

#[derive(Clone)]
pub struct Loaded {
    pub texture: TextureHandle,
    /// Size in pixels of the decoded image.
    pub size: [usize; 2],
}

enum Entry {
    Loading,
    Ready { loaded: Loaded, last_used: u64 },
    Failed { at: Instant },
}

/// Result of a background fetch + decode.
struct Done {
    url: String,
    image: Result<ColorImage>,
}

pub struct ImageCache {
    ctx: egui::Context,
    max_textures: usize,
    entries: HashMap<String, Entry>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    /// Monotonic use counter; each `get` hit stamps its entry with a fresh value.
    tick: u64,
    /// `tick` value at the start of the current frame: entries stamped at or after it
    /// were used this frame and are never evicted (avoids reload thrash).
    frame_start_tick: u64,
}

impl ImageCache {
    pub fn new(ctx: egui::Context, max_textures: usize) -> Self {
        let (tx, rx) = channel();
        ImageCache {
            ctx,
            max_textures: max_textures.max(1),
            entries: HashMap::new(),
            tx,
            rx,
            tick: 0,
            frame_start_tick: 0,
        }
    }

    /// Texture for `url` if ready. Otherwise starts a background load (at most once per url;
    /// failures are retried no sooner than 60 s later) and returns `None`.
    /// `max_side` downscales anything larger (keeping aspect ratio) before upload.
    pub fn get(&mut self, url: &str, max_side: u32) -> Option<Loaded> {
        self.tick += 1;
        let tick = self.tick;
        match self.entries.get_mut(url) {
            Some(Entry::Ready { loaded, last_used }) => {
                *last_used = tick;
                return Some(loaded.clone());
            }
            Some(Entry::Loading) => return None,
            Some(Entry::Failed { at }) if at.elapsed() < RETRY_AFTER => return None,
            _ => {}
        }
        self.entries.insert(url.to_string(), Entry::Loading);
        self.start_load(url, max_side);
        None
    }

    fn start_load(&self, url: &str, max_side: u32) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let url = url.to_string();
        net::spawn(move || {
            let image = net::get_bytes(&url)
                .and_then(|bytes| decode(&bytes, max_side))
                .with_context(|| format!("image {url}"));
            if let Err(e) = &image {
                log::debug!("images: {e:#}");
            }
            if tx.send(Done { url, image }).is_ok() {
                ctx.request_repaint();
            }
        });
    }

    /// Texture for `url` if it is already loaded; never starts a download.
    pub fn peek(&mut self, url: &str) -> Option<Loaded> {
        self.tick += 1;
        let tick = self.tick;
        match self.entries.get_mut(url) {
            Some(Entry::Ready { loaded, last_used }) => {
                *last_used = tick;
                Some(loaded.clone())
            }
            _ => None,
        }
    }

    /// Puts an already decoded image in the cache under `url` (offline screenshots and tests).
    pub fn insert(&mut self, url: &str, image: ColorImage) {
        let size = image.resolution();
        let texture = self.ctx.load_texture(url, image, TextureOptions::LINEAR);
        self.tick += 1;
        let entry = Entry::Ready {
            loaded: Loaded { texture, size },
            last_used: self.tick,
        };
        self.entries.insert(url.to_string(), entry);
    }

    /// Call once per frame: moves finished decodes into textures and evicts LRU entries.
    pub fn end_frame(&mut self) {
        self.drain();
        self.evict();
        self.frame_start_tick = self.tick + 1;
    }

    fn drain(&mut self) {
        while let Ok(done) = self.rx.try_recv() {
            match done.image {
                Ok(img) => {
                    let size = img.resolution();
                    let texture =
                        self.ctx
                            .load_texture(done.url.clone(), img, TextureOptions::LINEAR);
                    self.tick += 1;
                    let entry = Entry::Ready {
                        loaded: Loaded { texture, size },
                        last_used: self.tick,
                    };
                    self.entries.insert(done.url, entry);
                }
                Err(_) => {
                    self.entries
                        .insert(done.url, Entry::Failed { at: Instant::now() });
                }
            }
        }
    }

    fn evict(&mut self) {
        let ready = self.len();
        if ready <= self.max_textures {
            // Forget old failures so the map does not grow without bound.
            self.entries.retain(|_, e| match e {
                Entry::Failed { at } => at.elapsed() < RETRY_AFTER * 5,
                _ => true,
            });
            return;
        }
        let mut candidates: Vec<(u64, String)> = self
            .entries
            .iter()
            .filter_map(|(url, e)| match e {
                Entry::Ready { last_used, .. } if *last_used < self.frame_start_tick => {
                    Some((*last_used, url.clone()))
                }
                _ => None,
            })
            .collect();
        candidates.sort_unstable();
        for (_, url) in candidates.into_iter().take(ready - self.max_textures) {
            self.entries.remove(&url);
        }
    }

    pub fn len(&self) -> usize {
        self.entries
            .values()
            .filter(|e| matches!(e, Entry::Ready { .. }))
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Approximate GPU/CPU bytes held by the cached textures (w*h*4).
    pub fn approx_bytes(&self) -> usize {
        self.entries
            .values()
            .map(|e| match e {
                Entry::Ready { loaded, .. } => loaded.size[0] * loaded.size[1] * 4,
                _ => 0,
            })
            .sum()
    }
}

/// Decode `bytes` (PNG/JPEG/GIF/WebP; first frame only) and downscale so that neither side
/// exceeds `max_side` (0 = no limit).
pub(crate) fn decode(bytes: &[u8], max_side: u32) -> Result<ColorImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .context("guess image format")?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_SIDE);
    limits.max_image_height = Some(MAX_DECODE_SIDE);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let mut img = reader.decode().context("decode image")?;

    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        anyhow::bail!("empty image");
    }
    if max_side > 0 && (w > max_side || h > max_side) {
        let scale = max_side as f32 / w.max(h) as f32;
        let nw = ((w as f32 * scale).round() as u32).max(1);
        let nh = ((h as f32 * scale).round() as u32).max(1);
        img = img.resize_exact(nw, nh, image::imageops::FilterType::Triangle);
    }
    let rgba = img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Ok(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([x as u8, y as u8, 128, 200]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn decode_keeps_small_images() {
        let img = decode(&png(20, 10), 64).unwrap();
        assert_eq!(img.resolution(), [20, 10]);
    }

    #[test]
    fn decode_downscales_keeping_aspect() {
        let img = decode(&png(200, 100), 50).unwrap();
        assert_eq!(img.resolution(), [50, 25]);
        let img = decode(&png(30, 90), 30).unwrap();
        assert_eq!(img.resolution(), [10, 30]);
    }

    #[test]
    fn decode_rejects_garbage() {
        assert!(decode(b"not an image", 64).is_err());
    }

    fn feed(cache: &mut ImageCache, url: &str, w: u32, h: u32) {
        let img = decode(&png(w, h), 0).unwrap();
        cache.entries.insert(url.to_string(), Entry::Loading);
        cache
            .tx
            .send(Done {
                url: url.to_string(),
                image: Ok(img),
            })
            .unwrap();
    }

    #[test]
    fn lru_evicts_least_recently_used_after_frame() {
        let mut cache = ImageCache::new(egui::Context::default(), 2);
        feed(&mut cache, "a", 4, 4);
        feed(&mut cache, "b", 4, 4);
        feed(&mut cache, "c", 4, 4);
        cache.end_frame();
        // Entries that just arrived are protected for their first frame...
        assert_eq!(cache.len(), 3);
        cache.end_frame();
        // ...then the oldest ("a") goes.
        assert_eq!(cache.len(), 2);
        assert!(!cache.entries.contains_key("a"));
        assert!(cache.entries.contains_key("b") && cache.entries.contains_key("c"));
    }

    #[test]
    fn get_refreshes_recency_and_protects_current_frame() {
        let mut cache = ImageCache::new(egui::Context::default(), 2);
        feed(&mut cache, "a", 4, 4);
        feed(&mut cache, "b", 4, 4);
        cache.end_frame();
        cache.end_frame();
        assert_eq!(cache.len(), 2);

        feed(&mut cache, "c", 4, 4);
        // Touch "a" so "b" becomes the LRU entry.
        assert!(cache.get("a", 0).is_some());
        cache.end_frame();
        assert_eq!(cache.len(), 2);
        assert!(matches!(cache.entries.get("a"), Some(Entry::Ready { .. })));
        assert!(matches!(cache.entries.get("c"), Some(Entry::Ready { .. })));
        assert!(!cache.entries.contains_key("b"));
    }

    #[test]
    fn entries_used_this_frame_are_not_evicted() {
        let mut cache = ImageCache::new(egui::Context::default(), 1);
        feed(&mut cache, "a", 4, 4);
        feed(&mut cache, "b", 4, 4);
        cache.end_frame();
        cache.end_frame();
        assert_eq!(cache.len(), 1);
        feed(&mut cache, "x", 4, 4);
        feed(&mut cache, "y", 4, 4);
        cache.drain();
        // Both are in use this frame: allow exceeding the budget instead of thrashing.
        assert!(cache.get("x", 0).is_some());
        assert!(cache.get("y", 0).is_some());
        cache.end_frame();
        assert!(cache.len() >= 2);
    }

    #[test]
    fn approx_bytes_counts_pixels() {
        let mut cache = ImageCache::new(egui::Context::default(), 8);
        feed(&mut cache, "a", 4, 2);
        cache.end_frame();
        assert_eq!(cache.approx_bytes(), 4 * 2 * 4);
        assert!(!cache.is_empty());
    }

    #[test]
    fn failed_urls_are_not_refetched_immediately() {
        let mut cache = ImageCache::new(egui::Context::default(), 4);
        cache
            .entries
            .insert("bad".into(), Entry::Failed { at: Instant::now() });
        assert!(cache.get("bad", 0).is_none());
        assert!(matches!(
            cache.entries.get("bad"),
            Some(Entry::Failed { .. })
        ));
    }

    #[test]
    #[ignore = "network"]
    fn live_decode_real_emotes() {
        for url in [
            "https://static-cdn.jtvnw.net/emoticons/v2/25/default/dark/1.0",
            "https://cdn.betterttv.net/emote/54fa925e01e468494b85b54d/1x",
        ] {
            let bytes = net::get_bytes(url).unwrap();
            let img = decode(&bytes, 64).unwrap();
            println!("{url}: {:?}", img.resolution());
        }
    }
}
