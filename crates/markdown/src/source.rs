//! How a line of Markdown shows where its source is read rather than its result, as in a comparison:
//! every character stays, with a colour or a weight on some.

use fancy_regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Bold,
    Italic,
    /// Inline code, and the `-` or `1.` of a list.
    Code,
    /// The text of a link.
    LinkText,
    /// Where a link leads.
    Url,
}

/// In the order they win where two could start at the same place.
static MARKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x)
        (?P<code>`[^`]+`)
        | \[(?P<text>[^\[\]\s][^\[\]]*)\](?:\((?P<url>[^()\s]+)[^()]*\))?
        | (?P<bold>\*\*[^\s*](?:[^*]*[^\s*])?\*\*|__[^\s_](?:[^_]*[^\s_])?__)
        | (?P<italic>\*[^\s*](?:[^*]*[^\s*])?\*|\b_[^\s_](?:[^_]*[^\s_])?_\b)
        | (?P<bare>https?://[^\s)>]+)",
    )
    .expect("a valid pattern")
});

/// The marks in a line, in order and apart from each other. A heading is bold as a whole.
pub fn marks(line: &str) -> Vec<(Range<usize>, Mark)> {
    let hashes = line.len() - line.trim_start_matches('#').len();
    if (1..=6).contains(&hashes) && line[hashes..].starts_with(' ') {
        return vec![(0..line.len(), Mark::Bold)];
    }
    let kinds = [
        ("code", Mark::Code),
        ("text", Mark::LinkText),
        ("url", Mark::Url),
        ("bold", Mark::Bold),
        ("italic", Mark::Italic),
        ("bare", Mark::Url),
    ];
    let found = MARKS.captures_iter(line).flatten().flat_map(|captures| {
        let marks: Vec<_> =
            kinds.iter().filter_map(|&(name, mark)| Some((captures.name(name)?.range(), mark))).collect();
        marks
    });
    found.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(line: &str) -> Vec<(&str, Mark)> {
        marks(line).into_iter().map(|(range, mark)| (&line[range], mark)).collect()
    }

    #[test]
    fn marks_stand_apart_in_order() {
        assert_eq!(shown("## A *b*"), [("## A *b*", Mark::Bold)]);
        assert_eq!(shown("#tag and - [x] done"), [("x", Mark::LinkText)]);
        assert_eq!(shown("- [ ] open"), []);
        assert_eq!(
            shown("**a** _b_ `c *d*` [e f](https://g.h) https://i.j"),
            [
                ("**a**", Mark::Bold),
                ("_b_", Mark::Italic),
                ("`c *d*`", Mark::Code),
                ("e f", Mark::LinkText),
                ("https://g.h", Mark::Url),
                ("https://i.j", Mark::Url),
            ]
        );
        assert_eq!(shown("2 * 3 * 4, snake_case_name"), []);
    }
}
