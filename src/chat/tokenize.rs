//! Split a chat message into renderable tokens (text, emotes, mentions, links).

use super::model::ChatMessage;
use crate::emotes::{EmoteRef, Provider, twitch_emote_url};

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
///
/// Spacing rule: whitespace runs collapse to one space and live inside `Text` tokens
/// (`"hi Kappa there"` -> `Text("hi ")`, `Emote`, `Text(" there")`). Whitespace between two
/// non-text tokens (emote, mention, url) is dropped; the renderer pads those itself.
/// Leading and trailing whitespace of the message is dropped. A `@name` followed by
/// punctuation (`@bob,`) yields `Mention("bob")` then `Text(",")`.
pub fn tokenize(msg: &ChatMessage, lookup: &dyn Fn(&str) -> Option<EmoteRef>) -> Vec<Token> {
    let chars: Vec<char> = msg.text.chars().collect();
    let mut pieces: Vec<Piece> = Vec::new();

    let mut pos = 0usize;
    for r in &msg.twitch_emotes {
        // Ranges are expected sorted and in bounds; skip anything that would go backwards.
        if r.start < pos || r.end < r.start || r.end >= chars.len() {
            continue;
        }
        scan_words(&chars[pos..r.start], &mut pieces);
        let name: String = chars[r.start..=r.end].iter().collect();
        pieces.push(Piece::Emote(EmoteRef {
            name,
            provider: Provider::Twitch,
            url: twitch_emote_url(&r.id),
            zero_width: false,
        }));
        pos = r.end + 1;
    }
    scan_words(&chars[pos.min(chars.len())..], &mut pieces);

    let mut out: Vec<Token> = Vec::new();
    let mut pending_space = false;
    for piece in pieces {
        match piece {
            Piece::Space => pending_space = true,
            Piece::Emote(e) => {
                push_non_text(&mut out, &mut pending_space, Token::Emote(e));
            }
            Piece::Word(word) => {
                if let Some(rest) = word_url(&word) {
                    push_non_text(&mut out, &mut pending_space, Token::Url(rest.0));
                    if !rest.1.is_empty() {
                        push_text(&mut out, false, &rest.1);
                    }
                } else if let Some((name, tail)) = word_mention(&word) {
                    push_non_text(&mut out, &mut pending_space, Token::Mention(name));
                    if !tail.is_empty() {
                        push_text(&mut out, false, &tail);
                    }
                } else if let Some(e) = lookup(&word) {
                    push_non_text(&mut out, &mut pending_space, Token::Emote(e));
                } else {
                    push_text(&mut out, pending_space, &word);
                    pending_space = false;
                }
            }
        }
    }
    out
}

enum Piece {
    Word(String),
    Emote(EmoteRef),
    Space,
}

/// Split a char slice into words and single `Space` pieces (runs collapsed).
fn scan_words(chars: &[char], out: &mut Vec<Piece>) {
    let mut word = String::new();
    let mut in_space = false;
    for &c in chars {
        if c.is_whitespace() {
            if !word.is_empty() {
                out.push(Piece::Word(std::mem::take(&mut word)));
            }
            if !in_space {
                out.push(Piece::Space);
                in_space = true;
            }
        } else {
            in_space = false;
            word.push(c);
        }
    }
    if !word.is_empty() {
        out.push(Piece::Word(word));
    }
}

/// Append a non-text token; a pending space is attached to the preceding `Text`, if any.
fn push_non_text(out: &mut Vec<Token>, pending_space: &mut bool, token: Token) {
    if *pending_space {
        if let Some(Token::Text(t)) = out.last_mut() {
            t.push(' ');
        }
        *pending_space = false;
    }
    out.push(token);
}

/// Append plain text, merging into a preceding `Text`. With `space` a single space is put
/// before the word (only when something precedes it).
fn push_text(out: &mut Vec<Token>, space: bool, word: &str) {
    match out.last_mut() {
        Some(Token::Text(t)) => {
            if space {
                t.push(' ');
            }
            t.push_str(word);
        }
        Some(_) => {
            let mut s = String::new();
            if space {
                s.push(' ');
            }
            s.push_str(word);
            out.push(Token::Text(s));
        }
        None => out.push(Token::Text(word.to_string())),
    }
}

const TRAILING_PUNCT: &[char] = &['.', ',', '!', '?', ';', ':', ')', ']', '}', '"', '\''];

/// `(url, trailing punctuation)` for a word that starts with http:// or https://.
fn word_url(word: &str) -> Option<(String, String)> {
    let lower_ok = |p: &str| {
        word.len() > p.len()
            && word.is_char_boundary(p.len())
            && word[..p.len()].eq_ignore_ascii_case(p)
    };
    if !(lower_ok("http://") || lower_ok("https://")) {
        return None;
    }
    let trimmed = word.trim_end_matches(TRAILING_PUNCT);
    let scheme_len = if lower_ok("https://") { 8 } else { 7 };
    if trimmed.len() <= scheme_len {
        // Only punctuation after the scheme: keep the whole word as the URL.
        return Some((word.to_string(), String::new()));
    }
    Some((trimmed.to_string(), word[trimmed.len()..].to_string()))
}

/// `(name, trailing text)` for `@name...`; `None` when no name chars follow the `@`.
fn word_mention(word: &str) -> Option<(String, String)> {
    let body = word.strip_prefix('@')?;
    let end = body
        .char_indices()
        .find(|(_, c)| !(c.is_alphanumeric() || *c == '_'))
        .map(|(i, _)| i)
        .unwrap_or(body.len());
    if end == 0 {
        return None;
    }
    Some((body[..end].to_string(), body[end..].to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::model::{MsgKind, TwitchEmoteRange};

    fn message(text: &str, ranges: &[(&str, usize, usize)]) -> ChatMessage {
        ChatMessage {
            id: None,
            login: "u".into(),
            display_name: "U".into(),
            color: None,
            badges: vec![],
            text: text.into(),
            twitch_emotes: ranges
                .iter()
                .map(|(id, s, e)| TwitchEmoteRange {
                    id: (*id).into(),
                    start: *s,
                    end: *e,
                })
                .collect(),
            is_action: false,
            timestamp_ms: None,
            kind: MsgKind::Normal,
        }
    }

    fn third_party(name: &str) -> Option<EmoteRef> {
        match name {
            "OMEGALUL" => Some(EmoteRef {
                name: name.into(),
                provider: Provider::SevenTv,
                url: "https://cdn.example/omegalul/1x.webp".into(),
                zero_width: false,
            }),
            "cvMask" => Some(EmoteRef {
                name: name.into(),
                provider: Provider::Bttv,
                url: "https://cdn.example/cvmask/1x".into(),
                zero_width: true,
            }),
            _ => None,
        }
    }

    fn emote_names(tokens: &[Token]) -> Vec<String> {
        tokens
            .iter()
            .filter_map(|t| match t {
                Token::Emote(e) => Some(e.name.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn plain_text_merges_words() {
        let t = tokenize(&message("hello   big world", &[]), &third_party);
        assert_eq!(t, vec![Token::Text("hello big world".into())]);
    }

    #[test]
    fn twitch_range_and_third_party_and_text() {
        let m = message("hi Kappa there OMEGALUL end", &[("25", 3, 7)]);
        let t = tokenize(&m, &third_party);
        assert_eq!(t.len(), 5);
        assert_eq!(t[0], Token::Text("hi ".into()));
        match &t[1] {
            Token::Emote(e) => {
                assert_eq!(e.name, "Kappa");
                assert_eq!(e.provider, Provider::Twitch);
                assert_eq!(e.url, twitch_emote_url("25"));
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(t[2], Token::Text(" there ".into()));
        assert!(
            matches!(&t[3], Token::Emote(e) if e.name == "OMEGALUL" && e.provider == Provider::SevenTv)
        );
        assert_eq!(t[4], Token::Text(" end".into()));
    }

    #[test]
    fn indices_after_emoji_are_char_based() {
        // "😀😀 Kappa x": the emote starts at char 3, byte 9.
        let m = message("😀😀 Kappa x", &[("25", 3, 7)]);
        let t = tokenize(&m, &third_party);
        assert_eq!(emote_names(&t), vec!["Kappa"]);
        assert_eq!(t.first(), Some(&Token::Text("😀😀 ".into())));
        assert_eq!(t.last(), Some(&Token::Text(" x".into())));
    }

    #[test]
    fn adjacent_emotes_drop_whitespace_between() {
        let m = message("Kappa OMEGALUL Kappa", &[("25", 0, 4), ("25", 15, 19)]);
        let t = tokenize(&m, &third_party);
        assert_eq!(t.len(), 3);
        assert_eq!(emote_names(&t), vec!["Kappa", "OMEGALUL", "Kappa"]);
    }

    #[test]
    fn urls_and_mentions() {
        let t = tokenize(
            &message("see https://example.com/a?b=1, @Bob_1! ok http://x.io", &[]),
            &third_party,
        );
        assert_eq!(
            t,
            vec![
                Token::Text("see ".into()),
                Token::Url("https://example.com/a?b=1".into()),
                Token::Text(", ".into()),
                Token::Mention("Bob_1".into()),
                Token::Text("! ok ".into()),
                Token::Url("http://x.io".into()),
            ]
        );
    }

    #[test]
    fn lone_at_and_scheme_are_text() {
        let t = tokenize(&message("@ http:// @@x", &[]), &third_party);
        assert_eq!(t, vec![Token::Text("@ http:// @@x".into())]);
    }

    #[test]
    fn zero_width_flag_comes_from_lookup() {
        let t = tokenize(&message("a cvMask", &[]), &third_party);
        assert!(matches!(&t[1], Token::Emote(e) if e.zero_width));
    }

    #[test]
    fn out_of_range_twitch_emote_is_ignored() {
        let t = tokenize(&message("short", &[("25", 3, 40)]), &third_party);
        assert_eq!(t, vec![Token::Text("short".into())]);
    }

    #[test]
    fn empty_text() {
        assert!(tokenize(&message("", &[]), &third_party).is_empty());
    }
}
