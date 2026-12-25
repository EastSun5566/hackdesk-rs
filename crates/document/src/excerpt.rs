//! Finds a piece of a note that was quoted elsewhere, such as the text a comment is about. Ported from
//! HackDesk's `initial-reveal.ts`.

use regex::RegexBuilder;
use std::ops::Range;

/// Where `excerpt` is in `text`. `at` is where it was in the saved note: its start and length in UTF-16
/// units, as HackMD counts. Unsaved edits can have moved it; then it is the first place with the same
/// text, or with one of its lines.
pub fn find_excerpt(text: &str, excerpt: &str, at: Option<(usize, usize)>) -> Option<Range<usize>> {
    let there =
        at.and_then(|(start, length)| Some(utf16_offset(text, start)?..utf16_offset(text, start + length)?));
    if let Some(range) = there.filter(|range| !range.is_empty() && text[range.clone()] == *excerpt) {
        return Some(range);
    }
    candidates(excerpt).into_iter().find_map(|candidate| {
        let same = RegexBuilder::new(&regex::escape(&candidate)).case_insensitive(true).build().ok()?;
        same.find(text).map(|found| found.range())
    })
}

fn utf16_offset(text: &str, units: usize) -> Option<usize> {
    let mut seen = 0;
    for (offset, c) in text.char_indices() {
        if seen >= units {
            return (seen == units).then_some(offset);
        }
        seen += c.len_utf16();
    }
    (seen == units).then_some(text.len())
}

/// What to look for, best first: the whole excerpt, each of its lines, then its start. Short pieces
/// would match anywhere.
fn candidates(excerpt: &str) -> Vec<String> {
    let whole = excerpt.trim();
    let collapsed = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut found = vec![whole.to_owned(), collapsed(whole)];
    for line in whole.lines().map(str::trim) {
        found.extend([line.to_owned(), collapsed(line)]);
    }
    for length in [140, 80] {
        let start: String = found[1].chars().take(length).collect();
        found.push(start.trim().to_owned());
    }
    found.retain(|text| !text.is_empty() && (text.chars().count() >= 12 || text == whole));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_text_where_it_was() {
        let text = "😀 again and again";
        assert_eq!(find_excerpt(text, "again", Some((13, 5))), Some(15..20));
        // It is not there any more.
        assert_eq!(find_excerpt(text, "again", Some((2, 5))), Some(5..10));
        assert_eq!(find_excerpt(text, "again", Some((900, 5))), Some(5..10));
        assert_eq!(find_excerpt(text, "never", None), None);
        assert_eq!(find_excerpt(text, " ", None), None);
    }

    #[test]
    fn falls_back_to_a_line_or_the_start() {
        let text = "One line that stays.\n\nAnother PARAGRAPH here.";
        assert_eq!(find_excerpt(text, "Gone\nanother paragraph here.", None), Some(22..45));
        // Too short to be sure.
        assert_eq!(find_excerpt(text, "Gone\nOne line", None), None);
        let long = "word ".repeat(40);
        let found = find_excerpt(&long[..100], &long, None).unwrap();
        assert_eq!(found, 0..79);
    }
}
