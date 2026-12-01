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
        let prefix = self.prefix.as_deref()?;
        let end = prefix.find(['!', '@']).unwrap_or(prefix.len());
        let nick = &prefix[..end];
        if nick.is_empty() { None } else { Some(nick) }
    }
    pub fn tag(&self, key: &str) -> Option<&str> {
        self.tags.get(key).map(String::as_str)
    }
}

/// Undo IRCv3 tag-value escaping. A lone trailing backslash is dropped; an unknown
/// escape (`\x`) yields the escaped character itself, as the spec requires.
fn unescape_tag(raw: &str) -> String {
    if !raw.contains('\\') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some(':') => out.push(';'),
            Some('s') => out.push(' '),
            Some('r') => out.push('\r'),
            Some('n') => out.push('\n'),
            Some('\\') => out.push('\\'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// Parse one IRC line (without the trailing `\r\n`). Returns `None` for empty/garbage lines.
pub fn parse(line: &str) -> Option<IrcMessage> {
    let mut rest = line.trim_end_matches(['\r', '\n']).trim_start_matches(' ');
    if rest.is_empty() {
        return None;
    }
    let mut msg = IrcMessage::default();

    if let Some(after) = rest.strip_prefix('@') {
        let (tag_str, remainder) = after.split_once(' ')?;
        for item in tag_str.split(';').filter(|s| !s.is_empty()) {
            let (key, value) = item.split_once('=').unwrap_or((item, ""));
            if key.is_empty() {
                continue;
            }
            msg.tags.insert(key.to_string(), unescape_tag(value));
        }
        rest = remainder.trim_start_matches(' ');
    }

    if let Some(after) = rest.strip_prefix(':') {
        let (prefix, remainder) = after.split_once(' ')?;
        if prefix.is_empty() {
            return None;
        }
        msg.prefix = Some(prefix.to_string());
        rest = remainder.trim_start_matches(' ');
    }

    let (command, mut remainder) = match rest.split_once(' ') {
        Some((c, r)) => (c, r),
        None => (rest, ""),
    };
    if command.is_empty() {
        return None;
    }
    msg.command = command.to_string();

    loop {
        remainder = remainder.trim_start_matches(' ');
        if remainder.is_empty() {
            break;
        }
        if let Some(trailing) = remainder.strip_prefix(':') {
            msg.params.push(trailing.to_string());
            break;
        }
        match remainder.split_once(' ') {
            Some((p, r)) => {
                msg.params.push(p.to_string());
                remainder = r;
            }
            None => {
                msg.params.push(remainder.to_string());
                break;
            }
        }
    }
    Some(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_privmsg_with_tags() {
        let line = "@badge-info=subscriber/8;color=#FF4500;display-name=Some\\sOne;msg=a\\:b\\\\c\\nd :someone!someone@someone.tmi.twitch.tv PRIVMSG #chan :hello world :)";
        let m = parse(line).unwrap();
        assert_eq!(m.command, "PRIVMSG");
        assert_eq!(m.nick(), Some("someone"));
        assert_eq!(m.params, vec!["#chan", "hello world :)"]);
        assert_eq!(m.tag("display-name"), Some("Some One"));
        assert_eq!(m.tag("color"), Some("#FF4500"));
        assert_eq!(m.tag("msg"), Some("a;b\\c\nd"));
    }

    #[test]
    fn unescape_edge_cases() {
        assert_eq!(unescape_tag("a\\sb\\rc"), "a b\rc");
        assert_eq!(unescape_tag("trail\\"), "trail");
        assert_eq!(unescape_tag("\\q"), "q");
        assert_eq!(unescape_tag("plain"), "plain");
    }

    #[test]
    fn tag_without_value_is_empty() {
        let m = parse("@flag;empty=;k=v :tmi.twitch.tv ROOMSTATE #chan").unwrap();
        assert_eq!(m.tag("flag"), Some(""));
        assert_eq!(m.tag("empty"), Some(""));
        assert_eq!(m.tag("k"), Some("v"));
        assert_eq!(m.command, "ROOMSTATE");
        assert_eq!(m.params, vec!["#chan"]);
    }

    #[test]
    fn no_trailing_param() {
        let m = parse(":tmi.twitch.tv 001 justinfan12345 :Welcome, GLHF!").unwrap();
        assert_eq!(m.command, "001");
        assert_eq!(m.params, vec!["justinfan12345", "Welcome, GLHF!"]);
        let j = parse(":nick!nick@nick.tmi.twitch.tv JOIN #chan").unwrap();
        assert_eq!(j.params, vec!["#chan"]);
        assert_eq!(j.nick(), Some("nick"));
    }

    #[test]
    fn prefixless_ping() {
        let m = parse("PING :tmi.twitch.tv").unwrap();
        assert_eq!(m.prefix, None);
        assert_eq!(m.nick(), None);
        assert_eq!(m.command, "PING");
        assert_eq!(m.params, vec!["tmi.twitch.tv"]);
        let bare = parse("PING").unwrap();
        assert!(bare.params.is_empty());
    }

    #[test]
    fn empty_and_garbage_lines() {
        assert!(parse("").is_none());
        assert!(parse("\r\n").is_none());
        assert!(parse("   ").is_none());
        assert!(parse("@only=tags").is_none());
        assert!(parse(":prefixonly").is_none());
    }

    #[test]
    fn crlf_is_trimmed_and_empty_trailing_kept() {
        let m = parse(":a!a@a PRIVMSG #c :\r\n").unwrap();
        assert_eq!(m.params, vec!["#c", ""]);
    }

    #[test]
    fn server_prefix_nick_is_whole_host() {
        let m = parse(":tmi.twitch.tv NOTICE * :Login unsuccessful").unwrap();
        assert_eq!(m.nick(), Some("tmi.twitch.tv"));
        assert_eq!(m.params, vec!["*", "Login unsuccessful"]);
    }
}
