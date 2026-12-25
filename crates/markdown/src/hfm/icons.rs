//! Font Awesome 4.7 icons, as HackMD notes write them: `<i class="fa fa-github"></i>`.

use super::{captures, regex};
use fancy_regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

/// An icon's character in the Font Awesome font, and how wide it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct IconGlyph {
    pub glyph: char,
    /// In thousandths of an em. `fa-fw` makes every icon 18/14 em wide, for a list of them.
    pub width: u32,
}

/// The icon `name`, without its `fa-`.
fn icon(name: &str) -> Option<IconGlyph> {
    // One `name code width` per line, sorted by name.
    static NAMES: LazyLock<Vec<(&str, &str)>> = LazyLock::new(|| {
        include_str!("font-awesome.txt").lines().filter_map(|l| l.split_once(' ')).collect()
    });
    let found = NAMES.binary_search_by_key(&name, |(name, _)| name).ok()?;
    let (code, width) = NAMES[found].1.split_once(' ')?;
    let glyph = char::from_u32(u32::from_str_radix(code, 16).ok()?)?;
    Some(IconGlyph { glyph, width: width.parse().ok()? })
}

/// The icons of a line, with the tags they replace.
///
/// ```
/// use hackdesk_markdown::hfm::find_icons;
/// let icons = find_icons(r#"a <i class="fa fa-github"></i>"#);
/// assert_eq!((icons[0].0.clone(), icons[0].1.glyph), (2..30, '\u{f09b}'));
/// ```
pub fn find_icons(line: &str) -> Vec<(Range<usize>, IconGlyph)> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| regex(r#"(?i)<i\s+class=(["'])([^"']+)\1\s*></i>"#));
    if !line.contains("<i") && !line.contains("<I") {
        return Vec::new();
    }
    captures(&TAG, line)
        .filter_map(|found| {
            let classes: Vec<&str> = found[2].split_whitespace().collect();
            let safe = |c: &&str| {
                c.strip_prefix("fa").is_some_and(|rest| {
                    rest.is_empty()
                        || rest.starts_with('-')
                            && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
            };
            if !classes.iter().all(safe) {
                return None;
            }
            let mut icon = classes.iter().filter_map(|c| icon(c.strip_prefix("fa-")?)).next()?;
            if classes.contains(&"fa-fw") {
                icon.width = 18_000 / 14;
            }
            Some((found.get(0)?.range(), icon))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_icons_by_their_font_awesome_name() {
        let one = |line: &str| find_icons(line).first().map(|(_, i)| (i.glyph, i.width));
        assert_eq!(one(r#"<i class="fa fa-pencil"></i>"#), Some(('\u{f040}', 857)));
        // The base class is sometimes left out.
        assert_eq!(one("<i class='fa-star fa-fw'></i>"), Some(('\u{f005}', 1285)));
        assert_eq!(one(r#"<i class="fa fa-no-such-icon"></i>"#), None);
        assert_eq!(one(r#"<i class="other fa-star"></i>"#), None);
        assert_eq!(one("<i>text</i>"), None);
    }
}
