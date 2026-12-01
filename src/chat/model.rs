//! Chat message model built from IRC messages.

use super::irc::IrcMessage;

/// A Twitch-native emote occurrence from the `emotes` tag.
/// `start`/`end` are **char** (Unicode scalar) indices into `ChatMessage::text`, `end` inclusive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwitchEmoteRange {
    pub id: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MsgKind {
    /// Regular PRIVMSG.
    Normal,
    /// USERNOTICE (sub, raid, ...): `system_msg` is the tag text; `text` may be empty.
    UserNotice { system_msg: String },
    /// NOTICE from the server.
    Notice,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub id: Option<String>,
    pub login: String,
    pub display_name: String,
    /// `#RRGGBB` from the `color` tag, if present.
    pub color: Option<[u8; 3]>,
    /// `(set_id, version)` pairs from the `badges` tag, in order.
    pub badges: Vec<(String, String)>,
    /// Message text with the `\x01ACTION ...\x01` wrapper removed.
    pub text: String,
    pub twitch_emotes: Vec<TwitchEmoteRange>,
    /// `/me` message.
    pub is_action: bool,
    /// `tmi-sent-ts` tag (ms since epoch).
    pub timestamp_ms: Option<i64>,
    pub kind: MsgKind,
}

impl ChatMessage {
    /// Build from PRIVMSG / USERNOTICE / NOTICE. Returns `None` for other commands.
    pub fn from_irc(msg: &IrcMessage) -> Option<ChatMessage> {
        let _ = msg;
        todo!()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ChatEvent {
    /// Socket open and logged in (after `001`).
    Connected,
    Joined { channel: String },
    /// ROOMSTATE: `room_id` is the broadcaster's Twitch user id.
    RoomState { room_id: Option<String> },
    Message(ChatMessage),
    /// CLEARCHAT: `None` clears the whole chat, `Some(login)` a single user's messages.
    ClearChat { target_login: Option<String> },
    /// CLEARMSG: delete one message by id.
    ClearMsg { id: String },
    Disconnected { reason: String },
}

/// Map an IRC message to an event (PRIVMSG, USERNOTICE, NOTICE, ROOMSTATE, CLEARCHAT,
/// CLEARMSG, JOIN of our own nick, 001). PING / CAP / others return `None`.
pub fn event_from_irc(msg: &IrcMessage, own_nick: &str) -> Option<ChatEvent> {
    let _ = (msg, own_nick);
    todo!()
}
