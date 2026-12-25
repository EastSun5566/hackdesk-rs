//! Finding text in a note, as CodeMirror's search does: letters match whatever their case, and
//! however they are encoded (`é` as one character or as `e` and an accent).
//!
//! ```
//! use hackdesk_document::search::Query;
//! let query = Query::new("CAFÉ", false);
//! assert_eq!(query.matches("a café, a Cafe\u{301}").collect::<Vec<_>>(), [2..7, 11..17]);
//! ```

use std::ops::Range;
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    folded: String,
    case_sensitive: bool,
}

impl Query {
    pub fn new(text: &str, case_sensitive: bool) -> Self {
        let mut folded = String::new();
        text.chars().for_each(|c| fold(c, case_sensitive, &mut folded));
        Self { folded, case_sensitive }
    }

    /// What was typed in a one-line box, where `\n`, `\t` and `\\` stand for a line break, a tab and
    /// a backslash.
    pub fn typed(text: &str) -> Self {
        let mut plain = String::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            let escaped = match chars.peek() {
                Some('n') if c == '\\' => '\n',
                Some('t') if c == '\\' => '\t',
                Some('r') if c == '\\' => '\r',
                Some('\\') if c == '\\' => '\\',
                _ => {
                    plain.push(c);
                    continue;
                }
            };
            chars.next();
            plain.push(escaped);
        }
        Self::new(&plain, false)
    }

    pub fn is_empty(&self) -> bool {
        self.folded.is_empty()
    }

    /// The places in `text` that match, in order. They do not overlap.
    pub fn matches(&self, text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
        let mut folded = String::with_capacity(text.len());
        // Where each character starts in the folded text and in the text.
        let mut starts = Vec::with_capacity(text.len() + 1);
        for (at, c) in text.char_indices() {
            starts.push((folded.len(), at));
            fold(c, self.case_sensitive, &mut folded);
        }
        starts.push((folded.len(), text.len()));
        let mut from = 0;
        std::iter::from_fn(move || {
            while !self.is_empty() {
                let start = from + folded[from..].find(&self.folded)?;
                let end = start + self.folded.len();
                let source = |at| starts.binary_search_by_key(&at, |s| s.0).ok().map(|i| starts[i].1);
                if let (Some(start), Some(stop)) = (source(start), source(end)) {
                    from = end;
                    return Some(start..stop);
                }
                // It starts or ends within a character.
                from = start + folded[start..].chars().next().map_or(1, char::len_utf8);
            }
            None
        })
    }
}

fn fold(c: char, case_sensitive: bool, to: &mut String) {
    if c.is_ascii() {
        to.push(if case_sensitive { c } else { c.to_ascii_lowercase() });
    } else if case_sensitive {
        to.extend(std::iter::once(c).nfkd());
    } else {
        to.extend(std::iter::once(c).nfkd().flat_map(char::to_lowercase));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(query: Query, text: &str) -> Vec<&str> {
        query.matches(text).map(|r| &text[r]).collect()
    }

    #[test]
    fn letters_match_in_any_case_unless_told_otherwise() {
        assert_eq!(found(Query::new("note", false), "Note, NOTE, note"), ["Note", "NOTE", "note"]);
        assert_eq!(found(Query::new("note", true), "Note, NOTE, note"), ["note"]);
        assert_eq!(found(Query::new("筆記", false), "我的筆記，筆記"), ["筆記", "筆記"]);
    }

    #[test]
    fn matches_do_not_overlap_and_nothing_matches_an_empty_query() {
        assert_eq!(Query::new("aa", false).matches("aaaaa").collect::<Vec<_>>(), [0..2, 2..4]);
        assert!(found(Query::default(), "text").is_empty());
    }

    #[test]
    fn a_character_matches_whole_or_not_at_all() {
        // `ﬁ` is one character that reads as `f` and `i`.
        assert_eq!(found(Query::new("fi", false), "ﬁn"), ["ﬁ"]);
        assert!(found(Query::new("f", false), "ﬁn").is_empty());
        assert_eq!(found(Query::new("i", false), "ﬁn, in"), ["i"]);
    }

    #[test]
    fn a_typed_query_can_hold_line_breaks() {
        assert_eq!(found(Query::typed(r"a\nb"), "a\nb"), ["a\nb"]);
        assert_eq!(found(Query::typed(r"C:\\new"), r"c:\new"), [r"c:\new"]);
        assert_eq!(found(Query::typed(r"\d"), r"\d"), [r"\d"]);
    }
}
