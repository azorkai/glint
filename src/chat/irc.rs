//! IRCv3 line parser (tags, prefix, command, params).

use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IrcMessage {
    /// IRCv3 tags with values already unescaped (`\s` -> space, `\:` -> `;`, ...).
    pub tags: HashMap<String, String>,
    /// Prefix without the leading `:` (e.g. `nick!nick@nick.tmi.twitch.tv`).
    pub prefix: Option<String>,
    /// Command, e.g. `PRIVMSG`, `PING`, `001`.
    pub command: String,
    /// Params; the trailing param (after ` :`) is the last element, without the `:`.
    pub params: Vec<String>,
}

impl IrcMessage {
    /// Nick part of the prefix (`nick` in `nick!user@host`).
    pub fn nick(&self) -> Option<&str> {
        todo!()
    }
    pub fn tag(&self, key: &str) -> Option<&str> {
        self.tags.get(key).map(String::as_str)
    }
}

/// Parse one IRC line (without the trailing `\r\n`). Returns `None` for empty/garbage lines.
pub fn parse(line: &str) -> Option<IrcMessage> {
    let _ = line;
    todo!()
}
