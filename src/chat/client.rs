//! Chat over `wss://irc-ws.chat.twitch.tv:443`: anonymous read-only (`justinfan`), or logged in
//! as the user (`PASS oauth:<token>`, `NICK <login>`) when a [`ChatAuth`] is given, which also
//! allows sending messages.
//!
//! Sending uses IRC `PRIVMSG` on the same socket. Twitch does not echo our own PRIVMSG back;
//! it answers with `USERSTATE` (accepted) or a `NOTICE` with a `msg_*` id (refused: slow mode,
//! emote-only, banned, ...). Twitch handles commands in order, so each answer belongs to the
//! oldest message still waiting for one.

use std::collections::VecDeque;
use std::io;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel as mpsc_channel};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use rustls::pki_types::ServerName;
use tungstenite::{HandshakeError, Message, WebSocket};

use super::irc;
use super::model::{ChatEvent, UserState, event_from_irc};

pub const CHAT_HOST: &str = "irc-ws.chat.twitch.tv";

type Tls = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;
type Socket = WebSocket<Tls>;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Read timeout while connected: bounds how long `stop()` and a queued outgoing message wait.
const READ_TIMEOUT: Duration = Duration::from_millis(200);
const MAX_BACKOFF_SECS: u64 = 30;
/// A sent message Twitch neither confirmed nor refused within this time is reported as lost.
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(10);

/// Credentials for a logged-in chat connection (implemented by [`crate::auth::Account`]).
pub trait ChatAuth: Send + Sync {
    /// `(login, access_token)`; `None` reads anonymously.
    fn credentials(&self) -> Option<(String, String)>;
    /// Twitch refused `failed_token` at login. Return true when a new token is ready.
    fn refresh(&self, failed_token: &str) -> bool;
}

/// Background chat connection. Dropping it (or calling [`ChatClient::stop`]) closes the socket.
pub struct ChatClient {
    stop: Arc<AtomicBool>,
    outgoing: Sender<String>,
}

impl ChatClient {
    /// Anonymous, read-only connection.
    pub fn connect(channel: &str, on_event: impl Fn(ChatEvent) + Send + 'static) -> ChatClient {
        Self::connect_with(channel, None, on_event)
    }

    /// Spawn a thread that connects (TLS via `crate::net::tls_config()`), sends
    /// `CAP REQ :twitch.tv/tags twitch.tv/commands`, logs in (anonymously, or as the user with
    /// `auth`), joins `#<channel>`, answers PING, and reconnects with backoff.
    pub fn connect_with(
        channel: &str,
        auth: Option<Arc<dyn ChatAuth>>,
        on_event: impl Fn(ChatEvent) + Send + 'static,
    ) -> ChatClient {
        let stop = Arc::new(AtomicBool::new(false));
        let (outgoing, rx) = mpsc_channel::<String>();
        let channel = channel.trim().trim_start_matches('#').to_ascii_lowercase();
        let flag = stop.clone();
        let spawned = std::thread::Builder::new()
            .name("glint-chat".into())
            .stack_size(512 * 1024)
            .spawn(move || run(&channel, auth, &rx, &on_event, &flag));
        if let Err(e) = spawned {
            log::error!("chat: cannot spawn thread: {e}");
        }
        ChatClient { stop, outgoing }
    }

    /// Queue a message (already checked with [`super::outgoing`]). The result arrives as
    /// [`ChatEvent::Sent`] or [`ChatEvent::SendFailed`].
    pub fn send_message(&self, text: &str) {
        let _ = self.outgoing.send(text.to_string());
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

/// The server refused our login (bad or expired token).
#[derive(Debug)]
struct LoginRefused(String);

impl std::fmt::Display for LoginRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "chat login refused: {}", self.0)
    }
}

impl std::error::Error for LoginRefused {}

fn run(
    channel: &str,
    auth: Option<Arc<dyn ChatAuth>>,
    outgoing: &Receiver<String>,
    on_event: &dyn Fn(ChatEvent),
    stop: &AtomicBool,
) {
    let mut backoff = 1u64;
    // After a refused login with a token we just refreshed to, stop trying: read anonymously.
    let mut use_auth = auth.is_some();
    let mut just_refreshed: Option<String> = None;
    while !stop.load(Ordering::SeqCst) {
        let started = Instant::now();
        let creds = auth
            .as_ref()
            .filter(|_| use_auth)
            .and_then(|a| a.credentials());
        let result = session(channel, creds.as_ref(), outgoing, on_event, stop);
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let reason = match result {
            Ok(()) => "connection closed".to_string(),
            Err(e) => {
                if let (Some(refused), Some(a), Some((_, token))) =
                    (e.downcast_ref::<LoginRefused>(), &auth, &creds)
                {
                    log::warn!("chat: {refused}");
                    if just_refreshed.as_deref() == Some(token.as_str()) {
                        // Even a fresh token was refused: read anonymously from now on.
                        use_auth = false;
                    } else if a.refresh(token) {
                        just_refreshed = a.credentials().map(|(_, t)| t);
                        continue; // retry right away with the new token
                    }
                    // A failed refresh either ended the session (credentials() is None next
                    // time, so the next connection is anonymous) or was transient (back off).
                }
                format!("{e:#}")
            }
        };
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

/// The nick and the lines that open a session. Anonymous: `justinfan<random>` with the
/// conventional dummy password. Logged in: `PASS oauth:<token>` and `NICK <login>`.
pub(crate) fn login_lines(
    channel: &str,
    creds: Option<&(String, String)>,
) -> (String, Vec<String>) {
    let (nick, pass) = match creds {
        Some((login, token)) => (
            login.to_ascii_lowercase(),
            format!("PASS oauth:{}", token.trim_start_matches("oauth:")),
        ),
        None => (
            format!("justinfan{}", rand::random_range(10_000..100_000)),
            "PASS SCHMOOPIIE".to_string(),
        ),
    };
    let lines = vec![
        "CAP REQ :twitch.tv/tags twitch.tv/commands".to_string(),
        pass,
        format!("NICK {nick}"),
        format!("JOIN #{channel}"),
    ];
    (nick, lines)
}

/// Per-connection state.
struct State {
    nick: String,
    authed: bool,
    /// Joined and ROOMSTATE seen: sending is possible.
    ready: bool,
    /// Sent messages waiting for USERSTATE / NOTICE, oldest first.
    pending: VecDeque<(String, Instant)>,
}

/// One connection: login, join, read until error / RECONNECT / stop.
fn session(
    channel: &str,
    creds: Option<&(String, String)>,
    outgoing: &Receiver<String>,
    on_event: &dyn Fn(ChatEvent),
    stop: &AtomicBool,
) -> Result<()> {
    let mut socket = open(stop)?;
    let (nick, lines) = login_lines(channel, creds);
    for line in &lines {
        send(&mut socket, line)?;
    }
    let mut st = State {
        nick,
        authed: creds.is_some(),
        ready: false,
        pending: VecDeque::new(),
    };

    loop {
        if stop.load(Ordering::SeqCst) {
            let _ = socket.close(None);
            let _ = socket.flush();
            return Ok(());
        }
        while let Ok(text) = outgoing.try_recv() {
            if !st.authed {
                on_event(ChatEvent::SendFailed {
                    reason: "Sign in with Twitch to chat.".into(),
                });
            } else if !st.ready {
                on_event(ChatEvent::SendFailed {
                    reason: "Chat is not connected yet. Try again in a moment.".into(),
                });
            } else {
                send(&mut socket, &format!("PRIVMSG #{channel} :{text}"))?;
                st.pending.push_back((text, Instant::now()));
            }
        }
        while st
            .pending
            .front()
            .is_some_and(|(_, t)| t.elapsed() > CONFIRM_TIMEOUT)
        {
            st.pending.pop_front();
            on_event(ChatEvent::SendFailed {
                reason: "Twitch did not confirm the message (it may have been held for review)."
                    .into(),
            });
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                match handle_frame(&mut socket, text.as_str(), &mut st, on_event)? {
                    Flow::Continue => {}
                    Flow::Reconnect => return Err(anyhow!("server asked to reconnect")),
                    Flow::LoginRefused(m) => return Err(anyhow::Error::new(LoginRefused(m))),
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

enum Flow {
    Continue,
    Reconnect,
    LoginRefused(String),
}

/// Handle one WebSocket text frame (may hold several `\r\n`-separated IRC lines).
fn handle_frame(
    socket: &mut Socket,
    frame: &str,
    st: &mut State,
    on_event: &dyn Fn(ChatEvent),
) -> Result<Flow> {
    let mut flow = Flow::Continue;
    let mut pongs = Vec::new();
    for_each_line(frame, &st.nick.clone(), &mut |action| {
        match apply(action, st, on_event) {
            Some(Applied::Pong(line)) => pongs.push(line),
            Some(Applied::Flow(f)) => flow = f,
            None => {}
        }
        Ok(())
    })?;
    for line in pongs {
        send(socket, &line)?;
    }
    Ok(flow)
}

enum Applied {
    Pong(String),
    Flow(Flow),
}

/// Session-level meaning of one action: pairs USERSTATE / NOTICE answers with pending sends.
fn apply(action: Action, st: &mut State, on_event: &dyn Fn(ChatEvent)) -> Option<Applied> {
    match action {
        Action::Pong(arg) => Some(Applied::Pong(if arg.is_empty() {
            "PONG".to_string()
        } else {
            format!("PONG :{arg}")
        })),
        Action::Reconnect => Some(Applied::Flow(Flow::Reconnect)),
        Action::LoginFailed(m) => Some(Applied::Flow(Flow::LoginRefused(m))),
        Action::UserState(us) => {
            if st.ready
                && let Some((text, _)) = st.pending.pop_front()
            {
                on_event(ChatEvent::Sent(us.echo(&st.nick, &text)));
            }
            on_event(ChatEvent::UserState(us));
            None
        }
        Action::Refused { reason, notice } => {
            if st.pending.pop_front().is_some() {
                on_event(ChatEvent::SendFailed { reason });
            } else {
                on_event(notice);
            }
            None
        }
        Action::Event(ev) => {
            match &ev {
                ChatEvent::Connected if st.authed => {
                    on_event(ChatEvent::Connected);
                    on_event(ChatEvent::Authenticated {
                        login: st.nick.clone(),
                    });
                    return None;
                }
                ChatEvent::RoomState { .. } => st.ready = true,
                _ => {}
            }
            on_event(ev);
            None
        }
    }
}

enum Action {
    Pong(String),
    Reconnect,
    /// `NOTICE * :Login authentication failed` and friends.
    LoginFailed(String),
    UserState(UserState),
    /// A `msg_*` NOTICE: the answer to a refused PRIVMSG (or a channel notice, if nothing is
    /// pending).
    Refused {
        reason: String,
        notice: ChatEvent,
    },
    Event(ChatEvent),
}

fn is_login_failure(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    t.contains("login authentication failed")
        || t.contains("improperly formatted auth")
        || t.contains("invalid nick")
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
            "USERSTATE" => f(Action::UserState(UserState::from_irc(&msg)))?,
            "NOTICE" => {
                let text = msg.params.get(1).cloned().unwrap_or_default();
                let msg_id = msg.tag("msg-id").unwrap_or_default();
                if msg.params.first().is_some_and(|p| p == "*") && is_login_failure(&text) {
                    f(Action::LoginFailed(text))?;
                } else if let Some(notice) = event_from_irc(&msg, nick) {
                    if msg_id.starts_with("msg_") {
                        let reason = if text.is_empty() {
                            super::refusal_text(msg_id).to_string()
                        } else {
                            text
                        };
                        f(Action::Refused { reason, notice })?;
                    } else {
                        f(Action::Event(notice))?;
                    }
                }
            }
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
    use std::cell::RefCell;

    fn collect(frame: &str) -> Vec<String> {
        let mut out = Vec::new();
        for_each_line(frame, "justinfan12345", &mut |a| {
            out.push(match a {
                Action::Pong(p) => format!("pong:{p}"),
                Action::Reconnect => "reconnect".into(),
                Action::LoginFailed(m) => format!("login-failed:{m}"),
                Action::UserState(u) => format!("userstate:{}", u.display_name),
                Action::Refused { reason, .. } => format!("refused:{reason}"),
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
    fn login_failure_and_refusals() {
        assert_eq!(
            collect(":tmi.twitch.tv NOTICE * :Login authentication failed\r\n"),
            vec!["login-failed:Login authentication failed"]
        );
        assert_eq!(
            collect(
                "@msg-id=msg_slowmode :tmi.twitch.tv NOTICE #c :This room is in slow mode and you are sending messages too quickly. You will be able to talk again in 3 seconds.\r\n"
            ),
            vec![
                "refused:This room is in slow mode and you are sending messages too quickly. You will be able to talk again in 3 seconds."
            ]
        );
        // A non-msg_ notice is a plain chat notice.
        assert_eq!(
            collect("@msg-id=host_on :tmi.twitch.tv NOTICE #c :Now hosting x.\r\n"),
            vec!["msg::Now hosting x."]
        );
    }

    #[test]
    fn anonymous_login_lines() {
        let (nick, lines) = login_lines("somechan", None);
        assert!(nick.starts_with("justinfan"));
        assert_eq!(lines[0], "CAP REQ :twitch.tv/tags twitch.tv/commands");
        assert_eq!(lines[1], "PASS SCHMOOPIIE");
        assert_eq!(lines[2], format!("NICK {nick}"));
        assert_eq!(lines[3], "JOIN #somechan");
    }

    #[test]
    fn authenticated_login_lines() {
        let creds = ("Viewer".to_string(), "abc123token".to_string());
        let (nick, lines) = login_lines("somechan", Some(&creds));
        assert_eq!(nick, "viewer");
        assert_eq!(
            lines,
            vec![
                "CAP REQ :twitch.tv/tags twitch.tv/commands",
                "PASS oauth:abc123token",
                "NICK viewer",
                "JOIN #somechan",
            ]
        );
        // A token that already carries the prefix is not doubled.
        let creds = ("viewer".to_string(), "oauth:abc".to_string());
        assert_eq!(login_lines("c", Some(&creds)).1[1], "PASS oauth:abc");
    }

    fn state(authed: bool) -> State {
        State {
            nick: "viewer".into(),
            authed,
            ready: false,
            pending: VecDeque::new(),
        }
    }

    /// Run a frame through the parser and the session logic, return the emitted events.
    fn feed(st: &mut State, frame: &str) -> Vec<ChatEvent> {
        let events = RefCell::new(Vec::new());
        let nick = st.nick.clone();
        for_each_line(frame, &nick, &mut |a| {
            apply(a, st, &|ev| events.borrow_mut().push(ev));
            Ok(())
        })
        .unwrap();
        events.into_inner()
    }

    #[test]
    fn join_then_send_echo_and_refusal() {
        let mut st = state(true);
        let ev = feed(
            &mut st,
            ":tmi.twitch.tv 001 viewer :Welcome, GLHF!\r\n\
             :viewer!viewer@viewer.tmi.twitch.tv JOIN #c\r\n\
             @badges=;color=#FF0000;display-name=Viewer :tmi.twitch.tv USERSTATE #c\r\n\
             @emote-only=0;followers-only=-1;r9k=0;room-id=1;slow=0;subs-only=0 :tmi.twitch.tv ROOMSTATE #c\r\n",
        );
        assert!(ev.contains(&ChatEvent::Authenticated {
            login: "viewer".into()
        }));
        assert!(st.ready);
        assert!(!ev.iter().any(|e| matches!(e, ChatEvent::Sent(_))));

        st.pending.push_back(("hello there".into(), Instant::now()));
        let ev = feed(
            &mut st,
            "@badges=;color=#FF0000;display-name=Viewer;id=m1 :tmi.twitch.tv USERSTATE #c\r\n",
        );
        let ChatEvent::Sent(m) = &ev[0] else {
            panic!("{ev:?}")
        };
        assert_eq!(
            (m.login.as_str(), m.text.as_str(), m.color),
            ("viewer", "hello there", Some([255, 0, 0]))
        );
        assert_eq!(m.kind, MsgKind::Normal);
        assert!(st.pending.is_empty());

        st.pending.push_back(("Kappa only?".into(), Instant::now()));
        let ev = feed(
            &mut st,
            "@msg-id=msg_emoteonly :tmi.twitch.tv NOTICE #c :This room is in emote-only mode.\r\n",
        );
        assert_eq!(
            ev,
            vec![ChatEvent::SendFailed {
                reason: "This room is in emote-only mode.".into()
            }]
        );
        assert!(st.pending.is_empty());
    }

    #[test]
    fn refusal_without_pending_is_a_notice() {
        let mut st = state(false);
        let ev = feed(
            &mut st,
            "@msg-id=msg_channel_suspended :tmi.twitch.tv NOTICE #c :This channel does not exist or has been suspended.\r\n",
        );
        assert!(matches!(&ev[0], ChatEvent::Message(m) if m.kind == MsgKind::Notice));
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
                Ok(ChatEvent::RoomState { room_id, .. }) => room = room_id.is_some(),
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
