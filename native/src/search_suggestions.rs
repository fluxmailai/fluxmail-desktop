//! Filter suggestions for the search field, ported from the Electron renderer's
//! `search-autocomplete.ts`. Keep the two in step: `tests/search-autocomplete.test.ts` and the
//! tests below check the same cases. Offsets here are byte offsets into the field's text, where
//! the TypeScript uses UTF-16 offsets.

use std::ops::Range;

const MAX_SUGGESTIONS: usize = 8;

/// Operators that portable search supports, with the description each suggestion shows.
const FILTERS: [(&str, &str); 8] = [
    ("from", "Messages from a sender"),
    ("to", "Messages sent to a recipient"),
    ("subject", "Words in the subject"),
    ("is", "Read, unread, or starred"),
    ("has", "Messages with attachments"),
    ("in", "Folder"),
    ("after", "Received on or after YYYY-MM-DD"),
    ("before", "Received before YYYY-MM-DD"),
];

fn values(operator: &str) -> &'static [(&'static str, &'static str)] {
    match operator {
        "is" => &[
            ("unread", "Unread messages"),
            ("read", "Read messages"),
            ("starred", "Starred messages"),
            ("unstarred", "Unstarred messages"),
        ],
        "has" => &[("attachment", "Messages with attachments")],
        "in" => &[
            ("inbox", "Inbox"),
            ("sent", "Sent"),
            ("drafts", "Drafts"),
            ("archive", "Archive"),
            ("spam", "Spam"),
            ("trash", "Trash"),
            ("all", "All mail"),
        ],
        _ => &[],
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub label: String,
    pub description: &'static str,
    replacement: String,
    append_space: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Autocomplete {
    range: Range<usize>,
    /// The token at the caret without a leading `-`. Empty when the caret isn't in a word.
    pub fragment: String,
    pub suggestions: Vec<Suggestion>,
}

/// The suggestions for the token at `cursor`: operators while it has no `:`, then the values the
/// operator takes.
pub fn autocomplete(input: &str, cursor: usize) -> Autocomplete {
    let range = active_token_range(input, cursor);
    let token = &input[range.start..cursor.clamp(range.start, input.len())];
    let negated = token.starts_with('-');
    let fragment = if negated { &token[1..] } else { token };
    let sign = if negated { "-" } else { "" };

    let Some((operator, value)) = fragment.split_once(':') else {
        let normalized = fragment.to_lowercase();
        let suggestions = if ["and", "or", "not"].contains(&normalized.as_str()) {
            Vec::new()
        } else {
            FILTERS
                .iter()
                .filter(|(operator, _)| operator.starts_with(&normalized))
                .take(MAX_SUGGESTIONS)
                .map(|(operator, description)| Suggestion {
                    label: format!("{operator}:"),
                    description,
                    replacement: format!("{sign}{operator}:"),
                    append_space: false,
                })
                .collect()
        };
        return Autocomplete {
            range,
            fragment: fragment.to_string(),
            suggestions,
        };
    };

    let operator = operator.to_lowercase();
    let wanted = unquote(value).to_lowercase();
    let suggestions = values(&operator)
        .iter()
        .filter(|(value, _)| value.to_lowercase().contains(&wanted))
        .take(MAX_SUGGESTIONS)
        .map(|(value, description)| {
            let value = quote(value);
            Suggestion {
                label: format!("{operator}:{value}"),
                description,
                replacement: format!("{sign}{operator}:{value}"),
                append_space: true,
            }
        })
        .collect();
    Autocomplete {
        range,
        fragment: fragment.to_string(),
        suggestions,
    }
}

/// The field's text with the token replaced by the suggestion, and where the caret goes.
pub fn apply(input: &str, autocomplete: &Autocomplete, suggestion: &Suggestion) -> (String, usize) {
    let suffix = &input[autocomplete.range.end..];
    let space = suggestion.append_space
        && !suffix.starts_with(|character: char| character.is_whitespace() || character == ')');
    let replacement = format!("{}{}", suggestion.replacement, if space { " " } else { "" });
    let cursor = autocomplete.range.start + replacement.len();
    (
        format!(
            "{}{replacement}{suffix}",
            &input[..autocomplete.range.start]
        ),
        cursor,
    )
}

/// The word around the caret. Spaces and parentheses end a word unless they are inside quotes.
fn active_token_range(input: &str, cursor: usize) -> Range<usize> {
    let cursor = floor_char_boundary(input, cursor);
    let is_break = |character: char| character.is_whitespace() || matches!(character, '(' | ')');
    let mut start = 0;
    let mut quoted = false;
    let mut escaped = false;
    let mut end = input.len();
    for (index, character) in input.char_indices() {
        if index >= cursor && !quoted && !escaped && is_break(character) {
            end = index;
            break;
        }
        if escaped {
            escaped = false;
        } else if quoted && character == '\\' {
            escaped = true;
        } else if character == '"' {
            quoted = !quoted;
        } else if index < cursor && !quoted && is_break(character) {
            start = index + character.len_utf8();
        }
    }
    start..end.max(cursor)
}

fn floor_char_boundary(input: &str, offset: usize) -> usize {
    let mut offset = offset.min(input.len());
    while !input.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

fn quote(value: &str) -> String {
    if !value.contains(|character: char| character.is_whitespace() || "()\"".contains(character)) {
        return value.to_string();
    }
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn unquote(value: &str) -> &str {
    let value = value.strip_prefix('"').unwrap_or(value);
    value.strip_suffix('"').unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(input: &str, cursor: usize) -> Vec<String> {
        autocomplete(input, cursor)
            .suggestions
            .into_iter()
            .map(|suggestion| suggestion.label)
            .collect()
    }

    #[test]
    fn suggests_filters_for_the_token_at_the_cursor() {
        let result = autocomplete("hello su", 8);
        assert_eq!(labels("hello su", 8), ["subject:"]);
        assert_eq!(
            apply("hello su", &result, &result.suggestions[0]),
            ("hello subject:".to_string(), 14)
        );
    }

    #[test]
    fn keeps_attachment_negation() {
        let result = autocomplete("hello -ha", 9);
        let attachment = result
            .suggestions
            .iter()
            .find(|suggestion| suggestion.label == "has:")
            .unwrap();
        assert_eq!(
            apply("hello -ha", &result, attachment),
            ("hello -has:".to_string(), 11)
        );
    }

    #[test]
    fn offers_values_for_status_and_attachment_filters() {
        assert_eq!(labels("is:u", 4), ["is:unread", "is:unstarred"]);
        assert_eq!(labels("has:", 4)[0], "has:attachment");
    }

    #[test]
    fn only_advertises_operators_supported_by_portable_search() {
        for operator in [
            "account", "label", "cc", "bcc", "filename", "filetype", "newer", "older",
        ] {
            assert!(labels(operator, operator.len()).is_empty(), "{operator}");
        }
        assert!(labels("after:", 6).is_empty());
        assert!(!labels("in:", 3).contains(&"in:starred".to_string()));
    }

    #[test]
    fn counts_bytes_after_text_with_accents() {
        let input = "café 日本 su";
        let result = autocomplete(input, input.len());
        assert_eq!(result.fragment, "su");
        assert_eq!(
            apply(input, &result, &result.suggestions[0]),
            ("café 日本 subject:".to_string(), "café 日本 subject:".len())
        );
    }

    #[test]
    fn replaces_the_whole_word_around_the_caret() {
        let result = autocomplete("is:un today", 3);
        assert_eq!(result.fragment, "is:");
        let unread = &result.suggestions[0];
        assert_eq!(unread.label, "is:unread");
        // The rest of the word goes, and no second space is added before "today".
        assert_eq!(
            apply("is:un today", &result, unread),
            ("is:unread today".to_string(), 9)
        );
    }

    #[test]
    fn skips_spaces_inside_quotes_and_suggests_nothing_for_boolean_words() {
        assert_eq!(autocomplete("subject:\"a b", 12).fragment, "subject:\"a b");
        assert!(labels("OR", 2).is_empty());
        assert_eq!(labels("", 0).len(), FILTERS.len());
    }
}
