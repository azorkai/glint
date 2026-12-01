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
        let kind = match msg.command.as_str() {
            "PRIVMSG" => MsgKind::Normal,
            "USERNOTICE" => MsgKind::UserNotice {
                system_msg: msg.tag("system-msg").unwrap_or_default().to_string(),
            },
            "NOTICE" => MsgKind::Notice,
            _ => return None,
        };
        let raw_text = msg.params.get(1).map(String::as_str).unwrap_or_default();
        let (text, is_action) = strip_action(raw_text);

        let login = match kind {
            MsgKind::Normal => msg.nick().unwrap_or_default().to_string(),
            MsgKind::UserNotice { .. } => msg
                .tag("login")
                .filter(|l| !l.is_empty())
                .or_else(|| msg.nick())
                .unwrap_or_default()
                .to_string(),
            // NOTICEs come from the server, not from a chatter.
            MsgKind::Notice => String::new(),
        };
        let display_name = msg
            .tag("display-name")
            .filter(|d| !d.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| login.clone());

        Some(ChatMessage {
            id: msg.tag("id").filter(|s| !s.is_empty()).map(str::to_string),
            login,
            display_name,
            color: msg.tag("color").and_then(parse_color),
            badges: msg.tag("badges").map(parse_badges).unwrap_or_default(),
            twitch_emotes: msg
                .tag("emotes")
                .map(|e| parse_emote_tag(e, text.chars().count()))
                .unwrap_or_default(),
            text: text.to_string(),
            is_action,
            timestamp_ms: msg.tag("tmi-sent-ts").and_then(|t| t.parse().ok()),
            kind,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ChatEvent {
    /// Socket open and logged in (after `001`).
    Connected,
    Joined {
        channel: String,
    },
    /// ROOMSTATE: `room_id` is the broadcaster's Twitch user id. `modes` holds only the tags
    /// this update carried (Twitch sends all of them on join, then only what changed).
    RoomState {
        room_id: Option<String>,
        modes: RoomModes,
    },
    /// USERSTATE: our own badges and color in this channel (on join and after each sent message).
    UserState(UserState),
    /// Logged in as a Twitch user (after `001` on an authenticated connection).
    Authenticated {
        login: String,
    },
    /// Echo of a message we sent, confirmed by Twitch (IRC does not echo our own PRIVMSG).
    Sent(ChatMessage),
    /// Twitch refused a message we sent (slow mode, emote-only, banned, ...).
    SendFailed {
        reason: String,
    },
    Message(ChatMessage),
    /// CLEARCHAT: `None` clears the whole chat, `Some(login)` a single user's messages.
    ClearChat {
        target_login: Option<String>,
    },
    /// CLEARMSG: delete one message by id.
    ClearMsg {
        id: String,
    },
    Disconnected {
        reason: String,
    },
}

/// Map an IRC message to an event (PRIVMSG, USERNOTICE, NOTICE, ROOMSTATE, CLEARCHAT,
/// CLEARMSG, JOIN of our own nick, 001). PING / CAP / others return `None`.
pub fn event_from_irc(msg: &IrcMessage, own_nick: &str) -> Option<ChatEvent> {
    match msg.command.as_str() {
        "001" => Some(ChatEvent::Connected),
        "JOIN" => {
            let nick = msg.nick()?;
            if !nick.eq_ignore_ascii_case(own_nick) {
                return None;
            }
            let channel = msg.params.first()?.trim_start_matches('#').to_string();
            Some(ChatEvent::Joined { channel })
        }
        "ROOMSTATE" => Some(ChatEvent::RoomState {
            room_id: msg
                .tag("room-id")
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            modes: RoomModes::from_irc(msg),
        }),
        "USERSTATE" => Some(ChatEvent::UserState(UserState::from_irc(msg))),
        "CLEARCHAT" => Some(ChatEvent::ClearChat {
            target_login: msg.params.get(1).filter(|s| !s.is_empty()).cloned(),
        }),
        "CLEARMSG" => msg
            .tag("target-msg-id")
            .filter(|s| !s.is_empty())
            .map(|id| ChatEvent::ClearMsg { id: id.to_string() }),
        "PRIVMSG" | "USERNOTICE" | "NOTICE" => ChatMessage::from_irc(msg).map(ChatEvent::Message),
        _ => None,
    }
}

/// Chat room modes from ROOMSTATE. `None` = not part of this update.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RoomModes {
    /// Seconds between messages; 0 = off.
    pub slow: Option<u32>,
    pub emote_only: Option<bool>,
    /// -1 = off, 0 = any follower, N = followers of at least N minutes.
    pub followers_only: Option<i32>,
    pub subs_only: Option<bool>,
    /// "Unique chat" (r9k): identical messages are refused.
    pub unique: Option<bool>,
}

impl RoomModes {
    pub fn from_irc(msg: &IrcMessage) -> RoomModes {
        let flag = |k: &str| msg.tag(k).map(|v| v == "1");
        RoomModes {
            slow: msg.tag("slow").and_then(|v| v.parse().ok()),
            emote_only: flag("emote-only"),
            followers_only: msg.tag("followers-only").and_then(|v| v.parse().ok()),
            subs_only: flag("subs-only"),
            unique: flag("r9k"),
        }
    }

    /// Apply a partial update.
    pub fn merge(&mut self, update: &RoomModes) {
        if update.slow.is_some() {
            self.slow = update.slow;
        }
        if update.emote_only.is_some() {
            self.emote_only = update.emote_only;
        }
        if update.followers_only.is_some() {
            self.followers_only = update.followers_only;
        }
        if update.subs_only.is_some() {
            self.subs_only = update.subs_only;
        }
        if update.unique.is_some() {
            self.unique = update.unique;
        }
    }

    /// Short labels for the modes that are on (`["Slow mode 30s", "Emote-only"]`).
    pub fn labels(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(s) = self.slow.filter(|s| *s > 0) {
            out.push(format!("Slow mode {s}s"));
        }
        if self.emote_only == Some(true) {
            out.push("Emote-only".into());
        }
        match self.followers_only {
            Some(0) => out.push("Followers-only".into()),
            Some(m) if m > 0 => out.push(format!("Followers-only ({m} min)")),
            _ => {}
        }
        if self.subs_only == Some(true) {
            out.push("Subscribers-only".into());
        }
        if self.unique == Some(true) {
            out.push("Unique chat".into());
        }
        out
    }
}

/// Our own state in a channel, from USERSTATE.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UserState {
    pub display_name: String,
    pub color: Option<[u8; 3]>,
    pub badges: Vec<(String, String)>,
    /// Id of the message this USERSTATE confirms (only after a PRIVMSG).
    pub id: Option<String>,
}

impl UserState {
    pub fn from_irc(msg: &IrcMessage) -> UserState {
        UserState {
            display_name: msg.tag("display-name").unwrap_or_default().to_string(),
            color: msg.tag("color").and_then(parse_color),
            badges: msg.tag("badges").map(parse_badges).unwrap_or_default(),
            id: msg.tag("id").filter(|s| !s.is_empty()).map(str::to_string),
        }
    }

    /// Broadcaster, moderators and VIPs are not limited by slow mode.
    pub fn bypasses_slow_mode(&self) -> bool {
        self.badges
            .iter()
            .any(|(set, _)| matches!(set.as_str(), "broadcaster" | "moderator" | "vip"))
    }

    /// Our own message as it would have arrived from someone else.
    pub fn echo(&self, login: &str, raw_text: &str) -> ChatMessage {
        let (text, is_action) = strip_action(raw_text);
        ChatMessage {
            id: self.id.clone(),
            login: login.to_string(),
            display_name: if self.display_name.is_empty() {
                login.to_string()
            } else {
                self.display_name.clone()
            },
            color: self.color,
            badges: self.badges.clone(),
            text: text.to_string(),
            twitch_emotes: Vec::new(),
            is_action,
            timestamp_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
                .map(|d| d.as_millis() as i64),
            kind: MsgKind::Normal,
        }
    }
}

/// Remove the `\x01ACTION ...\x01` CTCP wrapper. Returns the inner text and whether it was present.
fn strip_action(raw: &str) -> (&str, bool) {
    match raw.strip_prefix("\u{1}ACTION") {
        Some(rest) => {
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
            (rest.strip_suffix('\u{1}').unwrap_or(rest), true)
        }
        None => (raw, false),
    }
}

fn parse_color(tag: &str) -> Option<[u8; 3]> {
    let hex = tag.strip_prefix('#')?;
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

fn parse_badges(tag: &str) -> Vec<(String, String)> {
    tag.split(',')
        .filter(|b| !b.is_empty())
        .map(|b| match b.split_once('/') {
            Some((set, ver)) => (set.to_string(), ver.to_string()),
            None => (b.to_string(), String::new()),
        })
        .collect()
}

/// Parse `25:0-4,12-16/1902:6-10` into ranges sorted by start. Invalid or out-of-bounds
/// ranges (`char_len` = number of chars in the text) are dropped.
fn parse_emote_tag(tag: &str, char_len: usize) -> Vec<TwitchEmoteRange> {
    let mut out = Vec::new();
    for group in tag.split('/').filter(|g| !g.is_empty()) {
        let Some((id, ranges)) = group.split_once(':') else {
            continue;
        };
        for range in ranges.split(',') {
            let Some((a, b)) = range.split_once('-') else {
                continue;
            };
            let (Ok(start), Ok(end)) = (a.parse::<usize>(), b.parse::<usize>()) else {
                continue;
            };
            if start > end || end >= char_len {
                continue;
            }
            out.push(TwitchEmoteRange {
                id: id.to_string(),
                start,
                end,
            });
        }
    }
    out.sort_by_key(|r| (r.start, r.end));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::irc::parse;

    fn msg(line: &str) -> ChatMessage {
        ChatMessage::from_irc(&parse(line).unwrap()).unwrap()
    }

    #[test]
    fn privmsg_basic_tags() {
        let m = msg(
            "@badges=moderator/1,subscriber/12;color=#1E90FF;display-name=Foo;id=abc-123;tmi-sent-ts=1700000000123 :foo!foo@foo.tmi.twitch.tv PRIVMSG #chan :hi there",
        );
        assert_eq!(m.login, "foo");
        assert_eq!(m.display_name, "Foo");
        assert_eq!(m.color, Some([0x1E, 0x90, 0xFF]));
        assert_eq!(
            m.badges,
            vec![
                ("moderator".into(), "1".into()),
                ("subscriber".into(), "12".into())
            ]
        );
        assert_eq!(m.id.as_deref(), Some("abc-123"));
        assert_eq!(m.timestamp_ms, Some(1_700_000_000_123));
        assert_eq!(m.text, "hi there");
        assert!(!m.is_action);
        assert_eq!(m.kind, MsgKind::Normal);
    }

    #[test]
    fn empty_display_name_falls_back_to_login() {
        let m = msg("@display-name=;color= :bar!bar@bar.tmi.twitch.tv PRIVMSG #chan :x");
        assert_eq!(m.display_name, "bar");
        assert_eq!(m.color, None);
        assert!(m.badges.is_empty());
    }

    #[test]
    fn emote_ranges_use_char_indices_with_emoji() {
        // The emoji is 1 char (4 UTF-8 bytes, 2 UTF-16 units).
        let m = msg("@emotes=25:2-6,10-14 :a!a@a PRIVMSG #c :😀 Kappa 😀 Kappa");
        assert_eq!(m.twitch_emotes.len(), 2);
        let chars: Vec<char> = m.text.chars().collect();
        for r in &m.twitch_emotes {
            let s: String = chars[r.start..=r.end].iter().collect();
            assert_eq!(s, "Kappa");
            assert_eq!(r.id, "25");
        }
    }

    #[test]
    fn emote_groups_sorted_and_invalid_dropped() {
        let m =
            msg("@emotes=1902:6-10/25:0-4,12-16,99-120,x-y :a!a@a PRIVMSG #c :Kappa Keepo Kappa");
        let spans: Vec<(usize, usize, &str)> = m
            .twitch_emotes
            .iter()
            .map(|r| (r.start, r.end, r.id.as_str()))
            .collect();
        assert_eq!(spans, vec![(0, 4, "25"), (6, 10, "1902"), (12, 16, "25")]);
    }

    #[test]
    fn action_message() {
        let line = ":a!a@a PRIVMSG #c :\u{1}ACTION waves Kappa\u{1}";
        let m = msg(&format!("@emotes=25:6-10 {line}"));
        assert!(m.is_action);
        assert_eq!(m.text, "waves Kappa");
        assert_eq!(m.twitch_emotes[0].start, 6);
        assert_eq!(m.twitch_emotes[0].end, 10);
    }

    #[test]
    fn usernotice_system_msg() {
        let m = msg(
            "@login=sub_guy;system-msg=Sub_Guy\\ssubscribed\\sat\\sTier\\s1.;display-name=Sub_Guy :tmi.twitch.tv USERNOTICE #chan",
        );
        assert_eq!(m.login, "sub_guy");
        assert_eq!(m.display_name, "Sub_Guy");
        assert_eq!(m.text, "");
        assert_eq!(
            m.kind,
            MsgKind::UserNotice {
                system_msg: "Sub_Guy subscribed at Tier 1.".into()
            }
        );
    }

    #[test]
    fn notice_message() {
        let m = msg(
            "@msg-id=msg_channel_suspended :tmi.twitch.tv NOTICE #chan :This channel does not exist.",
        );
        assert_eq!(m.kind, MsgKind::Notice);
        assert_eq!(m.text, "This channel does not exist.");
    }

    #[test]
    fn other_commands_are_not_messages() {
        assert!(ChatMessage::from_irc(&parse("PING :tmi.twitch.tv").unwrap()).is_none());
    }

    #[test]
    fn events() {
        let ev = |l: &str| event_from_irc(&parse(l).unwrap(), "justinfan12345");
        assert_eq!(
            ev(":tmi.twitch.tv 001 justinfan12345 :Welcome, GLHF!"),
            Some(ChatEvent::Connected)
        );
        assert_eq!(
            ev(":justinfan12345!justinfan12345@justinfan12345.tmi.twitch.tv JOIN #chan"),
            Some(ChatEvent::Joined {
                channel: "chan".into()
            })
        );
        assert_eq!(ev(":other!other@other.tmi.twitch.tv JOIN #chan"), None);
        assert_eq!(
            ev("@room-id=12345;slow=0 :tmi.twitch.tv ROOMSTATE #chan"),
            Some(ChatEvent::RoomState {
                room_id: Some("12345".into()),
                modes: RoomModes {
                    slow: Some(0),
                    ..Default::default()
                }
            })
        );
        assert_eq!(
            ev("@slow=0 :tmi.twitch.tv ROOMSTATE #chan"),
            Some(ChatEvent::RoomState {
                room_id: None,
                modes: RoomModes {
                    slow: Some(0),
                    ..Default::default()
                }
            })
        );
        assert_eq!(
            ev(":tmi.twitch.tv CLEARCHAT #chan"),
            Some(ChatEvent::ClearChat { target_login: None })
        );
        assert_eq!(
            ev(":tmi.twitch.tv CLEARCHAT #chan :baduser"),
            Some(ChatEvent::ClearChat {
                target_login: Some("baduser".into())
            })
        );
        assert_eq!(
            ev("@login=x;target-msg-id=deadbeef :tmi.twitch.tv CLEARMSG #chan :oops"),
            Some(ChatEvent::ClearMsg {
                id: "deadbeef".into()
            })
        );
        assert!(matches!(
            ev(":a!a@a PRIVMSG #chan :hello"),
            Some(ChatEvent::Message(_))
        ));
        assert_eq!(ev("PING :tmi.twitch.tv"), None);
        assert_eq!(ev(":tmi.twitch.tv CAP * ACK :twitch.tv/tags"), None);
    }
    #[test]
    fn room_modes_full_and_partial() {
        let full = parse(
            "@emote-only=0;followers-only=10;r9k=0;room-id=1;slow=30;subs-only=0 :tmi.twitch.tv ROOMSTATE #c",
        )
        .unwrap();
        let mut modes = RoomModes::from_irc(&full);
        assert_eq!(modes.slow, Some(30));
        assert_eq!(modes.followers_only, Some(10));
        assert_eq!(modes.emote_only, Some(false));
        assert_eq!(
            modes.labels(),
            vec!["Slow mode 30s", "Followers-only (10 min)"]
        );
        let upd = parse("@emote-only=1;room-id=1 :tmi.twitch.tv ROOMSTATE #c").unwrap();
        modes.merge(&RoomModes::from_irc(&upd));
        assert_eq!(modes.emote_only, Some(true));
        assert_eq!(modes.slow, Some(30), "untouched by a partial update");
        let off = parse("@followers-only=-1;slow=0 :tmi.twitch.tv ROOMSTATE #c").unwrap();
        modes.merge(&RoomModes::from_irc(&off));
        assert_eq!(modes.labels(), vec!["Emote-only"]);
    }

    #[test]
    fn userstate_and_echo() {
        let m = parse(
            "@badges=vip/1;color=#00FF7F;display-name=Viewer;emote-sets=0;id=abc;mod=0 :tmi.twitch.tv USERSTATE #c",
        )
        .unwrap();
        let Some(ChatEvent::UserState(us)) = event_from_irc(&m, "viewer") else {
            panic!("not a USERSTATE event")
        };
        assert!(us.bypasses_slow_mode());
        assert_eq!(us.id.as_deref(), Some("abc"));
        let echo = us.echo("viewer", "\u{1}ACTION waves\u{1}");
        assert_eq!(echo.display_name, "Viewer");
        assert_eq!(echo.text, "waves");
        assert!(echo.is_action);
        assert_eq!(echo.color, Some([0, 0xFF, 0x7F]));
        assert!(!UserState::default().bypasses_slow_mode());
    }
}
