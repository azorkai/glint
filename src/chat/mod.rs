//! Chat: IRC parser, message model, WebSocket client, tokenizer, outgoing message checks.

pub mod client;
pub mod irc;
pub mod model;
pub mod tokenize;

use std::time::Duration;

pub use client::{ChatAuth, ChatClient};
pub use model::{ChatEvent, ChatMessage, MsgKind, RoomModes, TwitchEmoteRange, UserState};

/// Twitch's limit for one chat message.
pub const MAX_MESSAGE_CHARS: usize = 500;

/// Check a message typed into the chat box and turn it into the PRIVMSG text. `me` is our
/// USERSTATE in the room, `since_last` the time since our previous message.
///
/// Rules Twitch would enforce anyway are checked here first so the user gets a clear message
/// right away: length, slow mode (unless broadcaster / moderator / VIP), commands.
/// Emote-only, followers-only and subscribers-only depend on data only Twitch has; their
/// refusals arrive as [`ChatEvent::SendFailed`].
pub fn outgoing(
    text: &str,
    modes: &RoomModes,
    me: Option<&UserState>,
    since_last: Option<Duration>,
) -> Result<String, String> {
    // Never let a newline through: it would start a new IRC command.
    let text: String = text
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .collect();
    let text = text.trim();
    if text.is_empty() {
        return Err(String::new());
    }
    let line = if let Some(rest) = text.strip_prefix("/me ") {
        let rest = rest.trim();
        if rest.is_empty() {
            return Err(String::new());
        }
        format!("\u{1}ACTION {rest}\u{1}")
    } else if text.starts_with('/')
        || (text.starts_with('.') && text[1..].starts_with(char::is_alphabetic))
    {
        return Err("Chat commands are not supported here (only /me). Use twitch.tv for moderation commands.".into());
    } else {
        text.to_string()
    };
    let n = text.chars().count();
    if n > MAX_MESSAGE_CHARS {
        return Err(format!(
            "Message is too long ({n} characters, Twitch allows {MAX_MESSAGE_CHARS})."
        ));
    }
    let slow = modes.slow.unwrap_or(0);
    if slow > 0
        && !me.is_some_and(UserState::bypasses_slow_mode)
        && let Some(elapsed) = since_last
        && elapsed < Duration::from_secs(slow as u64)
    {
        let left = slow as u64 - elapsed.as_secs();
        return Err(format!(
            "Slow mode is on ({slow}s between messages). You can send again in {left}s."
        ));
    }
    Ok(line)
}

/// Fallback text for a refused message when Twitch sent no text of its own.
pub fn refusal_text(msg_id: &str) -> &'static str {
    match msg_id {
        "msg_slowmode" => "Slow mode is on: wait a moment before sending again.",
        "msg_emoteonly" => "This chat is in emote-only mode: only emotes are allowed.",
        "msg_followersonly" | "msg_followersonly_zero" | "msg_followersonly_followed" => {
            "This chat is followers-only."
        }
        "msg_subsonly" => "This chat is subscribers-only.",
        "msg_duplicate" | "msg_r9k" => "Twitch refused an identical message. Change it a little.",
        "msg_ratelimit" => "You are sending messages too quickly.",
        "msg_banned" => "You are banned from this chat.",
        "msg_timedout" => "You are timed out in this chat.",
        "msg_verified_email" | "msg_requires_verified_phone_number" => {
            "This chat requires a verified account (e-mail or phone)."
        }
        "msg_channel_suspended" => "This channel does not exist or has been suspended.",
        _ => "Twitch did not accept the message.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modes(slow: u32) -> RoomModes {
        RoomModes {
            slow: Some(slow),
            ..Default::default()
        }
    }

    #[test]
    fn plain_and_me() {
        assert_eq!(outgoing("  hi  ", &modes(0), None, None).unwrap(), "hi");
        assert_eq!(
            outgoing("/me waves", &modes(0), None, None).unwrap(),
            "\u{1}ACTION waves\u{1}"
        );
        assert_eq!(outgoing("   ", &modes(0), None, None), Err(String::new()));
    }

    #[test]
    fn newlines_cannot_inject_commands() {
        let line = outgoing("hi\r\nPRIVMSG #other :spam", &modes(0), None, None).unwrap();
        assert!(!line.contains('\r') && !line.contains('\n'));
    }

    #[test]
    fn commands_and_length() {
        assert!(outgoing("/ban someone", &modes(0), None, None).is_err());
        assert!(outgoing(".timeout x", &modes(0), None, None).is_err());
        assert!(outgoing("... ok", &modes(0), None, None).is_ok());
        let long = "a".repeat(501);
        assert!(
            outgoing(&long, &modes(0), None, None)
                .unwrap_err()
                .contains("too long")
        );
        assert!(outgoing(&"ü".repeat(500), &modes(0), None, None).is_ok());
    }

    #[test]
    fn slow_mode() {
        let e = outgoing("hi", &modes(30), None, Some(Duration::from_secs(10))).unwrap_err();
        assert!(e.contains("20s"), "{e}");
        assert!(outgoing("hi", &modes(30), None, Some(Duration::from_secs(31))).is_ok());
        assert!(outgoing("hi", &modes(30), None, None).is_ok());
        let vip = UserState {
            badges: vec![("vip".into(), "1".into())],
            ..Default::default()
        };
        assert!(outgoing("hi", &modes(30), Some(&vip), Some(Duration::from_secs(1))).is_ok());
    }

    #[test]
    fn refusal_fallbacks() {
        assert!(refusal_text("msg_emoteonly").contains("emote-only"));
        assert!(refusal_text("msg_followersonly_zero").contains("followers-only"));
        assert!(refusal_text("msg_whatever").contains("did not accept"));
    }
}
