//! What changed between two texts, as lines to show: from a unified patch, which is what HackMD
//! answers for two versions of a note, or from the texts themselves.

use similar::{ChangeTag, DiffOp, TextDiff};
use std::ops::Range;

const MAX_LINES: usize = 5_000;
const MAX_BYTES: usize = 1024 * 1024;
/// How many unchanged lines show around a change.
const CONTEXT: usize = 3;
/// Longer lines are not compared word by word.
const MAX_WORDS_LINE: usize = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Same,
    Removed,
    Added,
}

/// A line of the comparison.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub kind: LineKind,
    /// Its number in the text it is from: the old one for a removed line, or else the new one.
    pub number: usize,
    /// Its number in the old text, for an unchanged line.
    pub old_number: usize,
    pub text: String,
    /// The words that differ from the line it replaces, or that replaces it.
    pub words: Vec<Range<usize>>,
    /// The text ends with it, without a newline.
    pub unfinished: bool,
}

/// Changed lines and the unchanged ones around them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hunk {
    /// How many unchanged lines are left out before it.
    pub skipped: usize,
    pub lines: Vec<Line>,
}

/// Whether texts are too long to compare line by line.
pub fn too_large(texts: &[&str]) -> bool {
    let lines: usize = texts.iter().map(|t| t.lines().count()).sum();
    lines > MAX_LINES || texts.iter().map(|t| t.len()).sum::<usize>() > MAX_BYTES
}

/// Reads a unified patch of one text. `None` if it is not one.
pub fn from_patch(patch: &str) -> Option<Vec<Hunk>> {
    let patch = patch.replace("\r\n", "\n");
    if patch.trim().is_empty() {
        return Some(Vec::new());
    }
    let mut hunks: Vec<Hunk> = Vec::new();
    // The next line of the old and of the new text, and how many lines of each the hunk still has.
    let (mut old, mut new) = (1, 1);
    let (mut old_left, mut new_left) = (0, 0);
    for line in patch.lines() {
        if old_left == 0 && new_left == 0 {
            if let Some((from, to)) = hunk_header(line) {
                // A side without lines names the line before it.
                let start = if from.1 == 0 { from.0 + 1 } else { from.0 };
                hunks.push(Hunk { skipped: start.checked_sub(old)?, lines: Vec::new() });
                (old, new) = (start, if to.1 == 0 { to.0 + 1 } else { to.0 });
                (old_left, new_left) = (from.1, to.1);
            } else if line.starts_with('\\') {
                hunks.last_mut()?.lines.last_mut()?.unfinished = true;
            } else if !(hunks.is_empty() && is_file_header(line)) {
                return None;
            }
            continue;
        }
        let (kind, text) = match line.split_at_checked(1) {
            Some(("-", text)) => (LineKind::Removed, text),
            Some(("+", text)) => (LineKind::Added, text),
            Some((" ", text)) => (LineKind::Same, text),
            Some(("\\", _)) => {
                hunks.last_mut()?.lines.last_mut()?.unfinished = true;
                continue;
            }
            None => (LineKind::Same, ""),
            _ => return None,
        };
        let number = if kind == LineKind::Removed { old } else { new };
        let text = text.to_owned();
        let line = Line { kind, number, old_number: old, text, words: Vec::new(), unfinished: false };
        hunks.last_mut()?.lines.push(line);
        if kind != LineKind::Added {
            old += 1;
            old_left = usize::checked_sub(old_left, 1)?;
        }
        if kind != LineKind::Removed {
            new += 1;
            new_left = usize::checked_sub(new_left, 1)?;
        }
    }
    if hunks.is_empty() || old_left + new_left > 0 {
        return None;
    }
    hunks.iter_mut().for_each(mark_words);
    Some(hunks)
}

fn is_file_header(line: &str) -> bool {
    ["--- ", "+++ ", "diff --git ", "index "].iter().any(|start| line.starts_with(start))
}

/// `@@ -3,1 +3,4 @@`: the first line and the number of lines, in the old and in the new text.
fn hunk_header(line: &str) -> Option<((usize, usize), (usize, usize))> {
    let (ranges, _) = line.strip_prefix("@@ -")?.split_once(" @@")?;
    let (from, to) = ranges.split_once(" +")?;
    let range = |text: &str| match text.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((text.parse().ok()?, 1)),
    };
    Some((range(from)?, range(to)?))
}

/// Compares two texts.
pub fn from_texts(before: &str, after: &str) -> Vec<Hunk> {
    let diff = TextDiff::from_lines(before, after);
    let mut shown = 0;
    let hunk = |ops: Vec<DiffOp>| {
        let start = ops.first().map_or(0, |op| op.old_range().start);
        let skipped = start.saturating_sub(shown);
        shown = ops.last().map_or(shown, |op| op.old_range().end);
        let changes = ops.iter().flat_map(|op| diff.iter_changes(op));
        let lines = changes.map(|change| {
            let kind = match change.tag() {
                ChangeTag::Equal => LineKind::Same,
                ChangeTag::Delete => LineKind::Removed,
                ChangeTag::Insert => LineKind::Added,
            };
            let old = change.old_index().map_or(0, |i| i + 1);
            let number = change.new_index().map_or(old, |i| i + 1);
            let text = change.value().trim_end_matches(['\n', '\r']).to_owned();
            let unfinished = change.missing_newline();
            Line { kind, number, old_number: old, text, words: Vec::new(), unfinished }
        });
        let mut hunk = Hunk { skipped, lines: lines.collect() };
        mark_words(&mut hunk);
        hunk
    };
    diff.grouped_ops(CONTEXT).into_iter().map(hunk).collect()
}

/// Marks the words that changed in lines that replace others: the first removed line of a change is
/// compared with the first added one, and so on.
fn mark_words(hunk: &mut Hunk) {
    let mut at = 0;
    while at < hunk.lines.len() {
        let run = |from: usize, kind| hunk.lines[from..].iter().take_while(|l| l.kind == kind).count();
        let removed = run(at, LineKind::Removed);
        let added = run(at + removed, LineKind::Added);
        for i in 0..removed.min(added) {
            let (old, new) = (at + i, at + removed + i);
            let (from, to) = changed_words(&hunk.lines[old].text, &hunk.lines[new].text);
            (hunk.lines[old].words, hunk.lines[new].words) = (from, to);
        }
        at += (removed + added).max(1);
    }
}

/// The parts of two lines that differ. Changes with only a space between them are one.
fn changed_words(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    if old.len().max(new.len()) > MAX_WORDS_LINE {
        return Default::default();
    }
    fn add(ranges: &mut Vec<Range<usize>>, text: &str, range: Range<usize>) {
        match ranges.last_mut() {
            Some(last)
                if text[last.end..range.start].chars().count() <= 1
                    && text[last.end..range.start].trim().is_empty() =>
            {
                last.end = range.end
            }
            _ => ranges.push(range),
        }
    }
    let (mut from, mut to) = (Vec::new(), Vec::new());
    let (mut old_at, mut new_at) = (0, 0);
    for change in TextDiff::from_unicode_words(old, new).iter_all_changes() {
        let length = change.value().len();
        if change.tag() != ChangeTag::Insert {
            if change.tag() == ChangeTag::Delete {
                add(&mut from, old, old_at..old_at + length);
            }
            old_at += length;
        }
        if change.tag() != ChangeTag::Delete {
            if change.tag() == ChangeTag::Insert {
                add(&mut to, new, new_at..new_at + length);
            }
            new_at += length;
        }
    }
    (from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hunks as text: `3-What to do.`, with changed words in braces.
    fn shown(hunks: &[Hunk]) -> Vec<String> {
        let line = |line: &Line| {
            let mut text = line.text.clone();
            for word in line.words.iter().rev() {
                text.insert(word.end, '}');
                text.insert(word.start, '{');
            }
            let sign = match line.kind {
                LineKind::Same => ' ',
                LineKind::Removed => '-',
                LineKind::Added => '+',
            };
            format!("{}{sign}{text}{}", line.number, if line.unfinished { "∎" } else { "" })
        };
        let hunk = |h: &Hunk| {
            let skipped = (h.skipped > 0).then(|| format!("… {}", h.skipped));
            skipped.into_iter().chain(h.lines.iter().map(line)).collect::<Vec<_>>()
        };
        hunks.iter().flat_map(hunk).collect()
    }

    #[test]
    fn reads_a_bare_hunk() {
        let patch =
            "@@ -3,1 +3,4 @@\n-What to do.\n+What to do this week.\n+\n+- [x] Sketch\n+- [ ] Review\n";
        assert_eq!(
            shown(&from_patch(patch).unwrap()),
            ["… 2", "3-What to do.", "3+What to do{ this week}.", "4+", "5+- [x] Sketch", "6+- [ ] Review"]
        );
    }

    #[test]
    fn reads_a_patch_with_file_names_and_more_hunks() {
        let patch = "--- a/note.md\n+++ b/note.md\n@@ -1,2 +1,3 @@\n # A\n+new\n \n@@ -9 +10 @@\n-old\n+new\n\\ No newline at end of file\n";
        assert_eq!(
            shown(&from_patch(patch).unwrap()),
            ["1 # A", "2+new", "3 ", "… 6", "9-{old}", "10+{new}∎"]
        );
        assert_eq!(from_patch(" \n"), Some(vec![]));
        assert_eq!(from_patch("not a patch"), None);
        assert_eq!(from_patch("@@ -1,2 +1,2 @@\n a\n"), None);
    }

    #[test]
    fn reads_a_hunk_that_only_adds() {
        let hunks = from_patch("@@ -2,0 +3,1 @@\n+new\n").unwrap();
        assert_eq!(shown(&hunks), ["… 2", "3+new"]);
    }

    #[test]
    fn compares_texts_with_the_lines_around_a_change() {
        let before = "1\n2\n3\n4\n5\none two\n7\n8\n9\n10\n11\n";
        let after = before.replace("one two", "one three");
        let lines = ["… 2", "3 3", "4 4", "5 5", "6-one {two}", "6+one {three}", "7 7", "8 8", "9 9"];
        assert_eq!(shown(&from_texts(before, &after)), lines);
        assert!(from_texts(before, before).is_empty());
    }

    #[test]
    fn joins_changed_words_with_a_space_between_them() {
        let lines = shown(&from_texts("a b c d\n", "a x y d\n"));
        assert_eq!(lines, ["1-a {b c} d", "1+a {x y} d"]);
    }

    #[test]
    fn knows_what_is_too_long() {
        assert!(!too_large(&["a\n".repeat(4_999).as_str()]));
        assert!(too_large(&["a\n".repeat(2_501).as_str(), "a\n".repeat(2_500).as_str()]));
        assert!(too_large(&["a".repeat(MAX_BYTES + 1).as_str()]));
    }
}
