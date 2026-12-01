//! Emote sets from Twitch (via IRC tags), 7TV, BTTV and FFZ public APIs.

use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Provider {
    Twitch,
    SevenTv,
    Bttv,
    Ffz,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EmoteRef {
    pub name: String,
    pub provider: Provider,
    /// URL of the smallest (1x) static-or-animated image.
    pub url: String,
    /// 7TV zero-width / overlay emote.
    pub zero_width: bool,
}

/// Name -> emote. Later inserts win (channel sets override global sets).
#[derive(Debug, Clone, Default)]
pub struct EmoteSet {
    pub map: HashMap<String, EmoteRef>,
}

impl EmoteSet {
    pub fn get(&self, name: &str) -> Option<&EmoteRef> {
        self.map.get(name)
    }
    pub fn extend(&mut self, other: EmoteSet) {
        self.map.extend(other.map);
    }
    pub fn len(&self) -> usize {
        self.map.len()
    }
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// URL for a Twitch emote id at 1x, dark theme.
pub fn twitch_emote_url(id: &str) -> String {
    format!("https://static-cdn.jtvnw.net/emoticons/v2/{id}/default/dark/1.0")
}

/// Global 7TV + BTTV + FFZ emotes. Failures of a single provider are logged and skipped.
pub fn fetch_global() -> EmoteSet {
    todo!()
}

/// Channel 7TV + BTTV + FFZ emotes for a Twitch user id. Failures are logged and skipped.
pub fn fetch_channel(twitch_user_id: &str) -> EmoteSet {
    let _ = twitch_user_id;
    todo!()
}
