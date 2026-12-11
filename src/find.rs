//! In-conversation search.
//!
//! Matching stays deliberately simple: one hit per message (the first
//! occurrence), compared case-insensitively and always on character
//! boundaries so CJK text and emoji can never split a byte sequence. The
//! reader jumps between these message-level hits; individual substrings are
//! not highlighted inside the rendered Markdown.

use crate::model::Message;

/// One message-level hit produced by [`find_matches`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FindMatch {
    /// Index of the message inside the conversation.
    pub message_index: usize,
    /// Short snippet around the first occurrence, for display next to a hit.
    pub preview: String,
    /// Offset of the hit measured in `char`s (not bytes) from the start of the
    /// message content.
    pub char_offset: usize,
    /// Zero-based occurrence index inside this message, used to reveal the
    /// exact line when a message contains several hits.
    pub occurrence_index: usize,
}

const PREVIEW_BEFORE: usize = 12;
const PREVIEW_AFTER: usize = 36;

/// Find the first case-insensitive occurrence of `query` in every message.
///
/// The query is trimmed; an empty query yields no matches. Messages without a
/// hit are skipped, so the result can be navigated as a flat list.
pub(crate) fn find_matches(messages: &[Message], query: &str) -> Vec<FindMatch> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }

    let needle: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let query_chars = query.chars().count();

    let mut matches = Vec::new();
    for (message_index, message) in messages.iter().enumerate() {
        // Lower-case character by character, remembering where each lowered
        // character came from. Lower-casing can expand one character into
        // several, so mapping back to the original text needs its own table.
        let mut haystack: Vec<char> = Vec::new();
        let mut origins: Vec<usize> = Vec::new();
        for (char_index, ch) in message.content.chars().enumerate() {
            for lowered in ch.to_lowercase() {
                haystack.push(lowered);
                origins.push(char_index);
            }
        }

        let mut occurrence_index = 0usize;
        let mut from = 0usize;
        while from + needle.len() <= haystack.len() {
            let Some(relative) = haystack[from..]
                .windows(needle.len())
                .position(|window| window == needle.as_slice())
            else {
                break;
            };
            let found = from + relative;
            let char_offset = origins[found];
            matches.push(FindMatch {
                message_index,
                preview: preview_around(&message.content, char_offset, query_chars),
                char_offset,
                occurrence_index,
            });
            occurrence_index += 1;
            from = found + needle.len().max(1);
        }
    }
    matches
}

/// Build a one-line snippet around the hit. Slicing happens on `char`s, so it
/// is safe for any UTF-8 content.
fn preview_around(content: &str, char_offset: usize, query_len: usize) -> String {
    let chars: Vec<char> = content.chars().collect();
    let total = chars.len();
    let start = char_offset.saturating_sub(PREVIEW_BEFORE);
    let end = (char_offset + query_len + PREVIEW_AFTER).min(total);

    let collapsed = chars[start..end]
        .iter()
        .map(|ch| if ch.is_whitespace() { ' ' } else { *ch })
        .collect::<String>();
    let snippet = collapsed.split_whitespace().collect::<Vec<_>>().join(" ");

    let mut preview = String::new();
    if start > 0 {
        preview.push('…');
    }
    preview.push_str(&snippet);
    if end < total {
        preview.push('…');
    }
    preview
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(index: usize) -> Message {
        Message::user(index.to_string())
    }

    #[test]
    fn matches_chinese_text_with_char_offsets() {
        let messages = vec![
            Message::user("你好，世界"),
            Message::assistant("世界很大，世界很小"),
        ];

        let hits = find_matches(&messages, "世界");

        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].message_index, 0);
        assert_eq!(hits[0].char_offset, 3);
        assert!(hits[0].preview.contains("世界"));
        assert_eq!(hits[1].message_index, 1);
        assert_eq!(hits[1].char_offset, 0);
        assert_eq!(hits[2].message_index, 1);
        assert_eq!(hits[2].char_offset, 5);
        assert_eq!(hits[1].occurrence_index, 0);
        assert_eq!(hits[2].occurrence_index, 1);
    }

    #[test]
    fn matches_case_insensitively() {
        let messages = vec![Message::assistant("Hello World, hello rust")];

        let upper = find_matches(&messages, "WORLD");
        let lower = find_matches(&messages, "hello");

        assert_eq!(upper.len(), 1);
        assert_eq!(upper[0].char_offset, 6);
        assert_eq!(lower.len(), 2);
        assert_eq!(lower[0].char_offset, 0);
        assert_eq!(lower[1].char_offset, 13);
    }

    #[test]
    fn trims_and_ignores_empty_queries() {
        let messages = vec![Message::user("rust")];

        assert!(find_matches(&messages, "").is_empty());
        assert!(find_matches(&messages, "   ").is_empty());
        // A missing needle never matches.
        assert!(find_matches(&messages, "python").is_empty());
    }

    #[test]
    fn finds_every_occurrence() {
        let messages = vec![
            Message::user("Rust is fun"),
            Message::assistant("No keyword here"),
            Message::user("rust rust rust, all day"),
        ];

        let hits = find_matches(&messages, "RUST");

        assert_eq!(hits.len(), 4);
        assert_eq!(hits[0].message_index, 0);
        assert_eq!(hits[1].message_index, 2);
        assert_eq!(hits[2].message_index, 2);
        assert_eq!(hits[3].message_index, 2);
    }

    #[test]
    fn preview_is_char_safe_for_wide_glyphs() {
        let content = format!("{}你好{}", "😀".repeat(20), "🙂".repeat(60));
        let messages = vec![Message::assistant(content)];

        let hits = find_matches(&messages, "你好");

        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].char_offset, 20);
        assert!(hits[0].preview.contains("你好"));
        // Context is clamped, so long content is abbreviated, never split.
        assert!(hits[0].preview.starts_with('…'));
        assert!(hits[0].preview.ends_with('…'));
    }

    #[test]
    fn message_index_tracks_skipped_messages() {
        let messages = vec![
            hit(0),
            Message::assistant("nope"),
            Message::assistant("nope"),
            Message::user("target"),
        ];

        let hits = find_matches(&messages, "target");

        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].message_index, 3);
    }
}
