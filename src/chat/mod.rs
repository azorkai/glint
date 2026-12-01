//! Anonymous chat: IRC parser, message model, WebSocket client, tokenizer.

pub mod client;
pub mod irc;
pub mod model;
pub mod tokenize;

pub use client::ChatClient;
pub use model::{ChatEvent, ChatMessage, MsgKind, TwitchEmoteRange};
