//! Anonymous read-only chat over `wss://irc-ws.chat.twitch.tv:443`.

use super::model::ChatEvent;

pub const CHAT_HOST: &str = "irc-ws.chat.twitch.tv";

/// Background chat connection. Dropping it (or calling [`ChatClient::stop`]) closes the socket.
pub struct ChatClient {
    _private: (),
}

impl ChatClient {
    /// Spawn a thread that connects (TLS via `crate::net::tls_config()`), sends
    /// `CAP REQ :twitch.tv/tags twitch.tv/commands`, `NICK justinfan<random>`, `JOIN #<channel>`,
    /// answers PING, and reconnects with backoff. Every event goes to `on_event`.
    pub fn connect(channel: &str, on_event: impl Fn(ChatEvent) + Send + 'static) -> ChatClient {
        let _ = (channel, on_event);
        todo!()
    }

    pub fn stop(&self) {}
}
