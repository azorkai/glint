//! Split a chat message into renderable tokens (text, emotes, mentions, links).

use super::model::ChatMessage;
use crate::emotes::EmoteRef;

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Text(String),
    Emote(EmoteRef),
    /// `@name` (without the `@`).
    Mention(String),
    Url(String),
}

/// Twitch-native emotes come from `msg.twitch_emotes` (char ranges); every remaining
/// whitespace-separated word is looked up via `lookup` (7TV / BTTV / FFZ names).
/// Adjacent plain words are merged into one `Text` token (keeping single spaces).
pub fn tokenize(msg: &ChatMessage, lookup: &dyn Fn(&str) -> Option<EmoteRef>) -> Vec<Token> {
    let _ = (msg, lookup);
    todo!()
}
