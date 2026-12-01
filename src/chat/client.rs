//! Anonymous read-only chat over `wss://irc-ws.chat.twitch.tv:443`.

use std::io;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use rustls::pki_types::ServerName;
use tungstenite::{HandshakeError, Message, WebSocket};

use super::irc;
use super::model::{ChatEvent, event_from_irc};

pub const CHAT_HOST: &str = "irc-ws.chat.twitch.tv";

type Tls = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;
type Socket = WebSocket<Tls>;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Read timeout while connected: bounds how long `stop()` takes to be noticed.
const READ_TIMEOUT: Duration = Duration::from_millis(500);
const MAX_BACKOFF_SECS: u64 = 30;

/// Background chat connection. Dropping it (or calling [`ChatClient::stop`]) closes the socket.
pub struct ChatClient {
    stop: Arc<AtomicBool>,
}

impl ChatClient {
    /// Spawn a thread that connects (TLS via `crate::net::tls_config()`), sends
    /// `CAP REQ :twitch.tv/tags twitch.tv/commands`, `NICK justinfan<random>`, `JOIN #<channel>`,
    /// answers PING, and reconnects with backoff. Every event goes to `on_event`.
    pub fn connect(channel: &str, on_event: impl Fn(ChatEvent) + Send + 'static) -> ChatClient {
        let stop = Arc::new(AtomicBool::new(false));
        let channel = channel.trim().trim_start_matches('#').to_ascii_lowercase();
        let flag = stop.clone();
        let spawned = std::thread::Builder::new()
            .name("glint-chat".into())
            .stack_size(512 * 1024)
            .spawn(move || run(&channel, &on_event, &flag));
        if let Err(e) = spawned {
            log::error!("chat: cannot spawn thread: {e}");
        }
        ChatClient { stop }
    }

    /// Ask the connection thread to close the socket and exit (within ~[`READ_TIMEOUT`]).
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Drop for ChatClient {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(channel: &str, on_event: &dyn Fn(ChatEvent), stop: &AtomicBool) {
    let mut backoff = 1u64;
    while !stop.load(Ordering::SeqCst) {
        let started = Instant::now();
        let reason = match session(channel, on_event, stop) {
            Ok(()) => "connection closed".to_string(),
            Err(e) => format!("{e:#}"),
        };
        if stop.load(Ordering::SeqCst) {
            break;
        }
        log::warn!("chat: disconnected from #{channel}: {reason}");
        on_event(ChatEvent::Disconnected { reason });
        // A session that stayed up for a while was healthy: start over with a short delay.
        if started.elapsed() > Duration::from_secs(60) {
            backoff = 1;
        }
        sleep_unless_stopped(Duration::from_secs(backoff), stop);
        backoff = (backoff * 2).min(MAX_BACKOFF_SECS);
    }
}

fn sleep_unless_stopped(total: Duration, stop: &AtomicBool) {
    let deadline = Instant::now() + total;
    while Instant::now() < deadline && !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn open(stop: &AtomicBool) -> Result<Socket> {
    let addr = (CHAT_HOST, 443u16)
        .to_socket_addrs()
        .context("resolve chat host")?
        .next()
        .ok_or_else(|| anyhow!("no address for {CHAT_HOST}"))?;
    let tcp = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).context("tcp connect")?;
    tcp.set_nodelay(true).ok();
    tcp.set_read_timeout(Some(CONNECT_TIMEOUT)).ok();
    tcp.set_write_timeout(Some(CONNECT_TIMEOUT)).ok();

    let server_name = ServerName::try_from(CHAT_HOST)
        .map_err(|e| anyhow!("bad server name: {e}"))?
        .to_owned();
    let conn = rustls::ClientConnection::new(crate::net::tls_config(), server_name)
        .context("tls client")?;
    let tls: Tls = rustls::StreamOwned::new(conn, tcp);

    let url = format!("wss://{CHAT_HOST}:443");
    let mut result = tungstenite::client(url.as_str(), tls);
    let socket = loop {
        match result {
            Ok((socket, _response)) => break socket,
            Err(HandshakeError::Interrupted(mid)) => {
                if stop.load(Ordering::SeqCst) {
                    return Err(anyhow!("stopped"));
                }
                result = mid.handshake();
            }
            Err(HandshakeError::Failure(e)) => return Err(anyhow!("websocket handshake: {e}")),
        }
    };
    socket
        .get_ref()
        .sock
        .set_read_timeout(Some(READ_TIMEOUT))
        .ok();
    Ok(socket)
}

fn send(socket: &mut Socket, line: &str) -> Result<()> {
    socket
        .send(Message::text(line.to_string()))
        .context("send")?;
    Ok(())
}

fn is_timeout(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(io_err)
        if matches!(io_err.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut))
}

/// One connection: login, join, read until error / RECONNECT / stop.
fn session(channel: &str, on_event: &dyn Fn(ChatEvent), stop: &AtomicBool) -> Result<()> {
    let mut socket = open(stop)?;
    let nick = format!("justinfan{}", rand::random_range(10_000..100_000));

    send(&mut socket, "CAP REQ :twitch.tv/tags twitch.tv/commands")?;
    send(&mut socket, "PASS SCHMOOPIIE")?;
    send(&mut socket, &format!("NICK {nick}"))?;
    send(&mut socket, &format!("JOIN #{channel}"))?;

    loop {
        if stop.load(Ordering::SeqCst) {
            let _ = socket.close(None);
            let _ = socket.flush();
            return Ok(());
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                if handle_frame(&mut socket, text.as_str(), &nick, on_event)? {
                    return Err(anyhow!("server asked to reconnect"));
                }
            }
            Ok(Message::Close(_)) => return Err(anyhow!("server closed the connection")),
            Ok(_) => {}
            Err(e) if is_timeout(&e) => {
                // Flush any queued pong (tungstenite answers WebSocket pings itself).
                let _ = socket.flush();
            }
            Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                return Err(anyhow!("connection closed"));
            }
            Err(e) => return Err(anyhow!("read: {e}")),
        }
    }
}

/// Handle one WebSocket text frame (may hold several `\r\n`-separated IRC lines).
/// Returns `true` when the server sent RECONNECT.
fn handle_frame(
    socket: &mut Socket,
    frame: &str,
    nick: &str,
    on_event: &dyn Fn(ChatEvent),
) -> Result<bool> {
    let mut reconnect = false;
    for_each_line(frame, nick, &mut |action| match action {
        Action::Pong(arg) => {
            let line = if arg.is_empty() {
                "PONG".to_string()
            } else {
                format!("PONG :{arg}")
            };
            send(socket, &line)
        }
        Action::Reconnect => {
            reconnect = true;
            Ok(())
        }
        Action::Event(ev) => {
            on_event(ev);
            Ok(())
        }
    })?;
    Ok(reconnect)
}

enum Action {
    Pong(String),
    Reconnect,
    Event(ChatEvent),
}

/// Split a frame into IRC lines and turn each into an [`Action`]. Kept separate from the
/// socket so it can be unit-tested.
fn for_each_line(frame: &str, nick: &str, f: &mut dyn FnMut(Action) -> Result<()>) -> Result<()> {
    for line in frame.split(['\r', '\n']).filter(|l| !l.is_empty()) {
        let Some(msg) = irc::parse(line) else {
            continue;
        };
        match msg.command.as_str() {
            "PING" => f(Action::Pong(
                msg.params.first().cloned().unwrap_or_default(),
            ))?,
            "RECONNECT" => f(Action::Reconnect)?,
            _ => {
                if let Some(ev) = event_from_irc(&msg, nick) {
                    f(Action::Event(ev))?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::model::MsgKind;

    fn collect(frame: &str) -> Vec<String> {
        let mut out = Vec::new();
        for_each_line(frame, "justinfan12345", &mut |a| {
            out.push(match a {
                Action::Pong(p) => format!("pong:{p}"),
                Action::Reconnect => "reconnect".into(),
                Action::Event(ChatEvent::Message(m)) => format!("msg:{}:{}", m.login, m.text),
                Action::Event(ev) => format!("{ev:?}"),
            });
            Ok(())
        })
        .unwrap();
        out
    }

    #[test]
    fn frame_with_multiple_lines() {
        let frame = ":tmi.twitch.tv 001 justinfan12345 :Welcome, GLHF!\r\n\
                     PING :tmi.twitch.tv\r\n\
                     @display-name=A :a!a@a.tmi.twitch.tv PRIVMSG #c :one\r\n\
                     @display-name=B :b!b@b.tmi.twitch.tv PRIVMSG #c :two\r\n";
        assert_eq!(
            collect(frame),
            vec!["Connected", "pong:tmi.twitch.tv", "msg:a:one", "msg:b:two"]
        );
    }

    #[test]
    fn reconnect_and_noise() {
        assert_eq!(collect(":tmi.twitch.tv RECONNECT\r\n"), vec!["reconnect"]);
        assert!(collect("\r\n\r\n:tmi.twitch.tv CAP * ACK :twitch.tv/tags\r\n").is_empty());
    }

    #[test]
    fn stop_before_connect_is_prompt() {
        let c = ChatClient::connect("nobody", |_| {});
        c.stop();
        drop(c);
    }

    #[test]
    #[ignore = "network: needs GLINT_TEST_CHANNEL (a live channel)"]
    fn live_channel_delivers_privmsg() {
        use std::sync::mpsc::channel;
        let channel_name = std::env::var("GLINT_TEST_CHANNEL").expect("set GLINT_TEST_CHANNEL");
        let (tx, rx) = channel();
        let client = ChatClient::connect(&channel_name, move |ev| {
            let _ = tx.send(ev);
        });
        let deadline = Instant::now() + Duration::from_secs(20);
        let (mut joined, mut room, mut privmsgs) = (false, false, 0usize);
        let mut sample = None;
        while Instant::now() < deadline && privmsgs < 3 {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(ChatEvent::Joined { .. }) => joined = true,
                Ok(ChatEvent::RoomState { room_id }) => room = room_id.is_some(),
                Ok(ChatEvent::Message(m)) if m.kind == MsgKind::Normal => {
                    privmsgs += 1;
                    sample.get_or_insert(format!(
                        "{} ({:?}): {} [emotes={}, badges={}]",
                        m.display_name,
                        m.color,
                        m.text,
                        m.twitch_emotes.len(),
                        m.badges.len()
                    ));
                }
                Ok(_) | Err(_) => {}
            }
        }
        let t = Instant::now();
        client.stop();
        drop(client);
        println!(
            "joined={joined} roomstate_with_id={room} privmsgs={privmsgs} sample={sample:?} stop_call={:?}",
            t.elapsed()
        );
        assert!(joined, "never saw JOIN");
        assert!(privmsgs >= 1, "no PRIVMSG within 20 s");
    }
}
