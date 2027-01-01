//! A passage of a note that is being rewritten, as AI does it: the passage goes along when the note
//! changes elsewhere, and the answer takes its place or goes below it. Ported from HackDesk's
//! `inline/state.ts` and `inline/diff.ts`.

use crate::Document;
use similar::{Algorithm, ChangeTag, TextDiff};
use std::ops::Range;
use std::time::Duration;

/// Texts with more changed words than this have little in common: the change shows whole.
const MAX_CHANGED_WORDS: usize = 3_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Passage {
    pub range: Range<usize>,
    pub text: String,
}

/// What an answer does to the note, and what of it is selected then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
    pub selection: Range<usize>,
}

impl Passage {
    /// The selection, or the whole note if nothing is selected.
    pub fn of(doc: &Document) -> Self {
        let selected = !doc.selected_text().trim().is_empty();
        let range = if selected { doc.selection.clone() } else { 0..doc.text.len() };
        Self { text: doc.text[range.clone()].to_owned(), range }
    }

    /// Goes along with a change of the note. `false` if the passage itself changed.
    pub fn follow(&mut self, before: &str, after: &str) -> bool {
        let common = |a: &mut dyn Iterator<Item = (u8, u8)>| a.take_while(|(a, b)| a == b).count();
        if common(&mut before.bytes().zip(after.bytes())) >= self.range.end {
            return true;
        }
        let same_end = common(&mut before.bytes().rev().zip(after.bytes().rev()));
        if before.len() - same_end > self.range.start {
            return false;
        }
        let end = after.len() - (before.len() - self.range.end);
        self.range = end - self.text.len()..end;
        true
    }

    /// Where text below the passage goes: the end of its last line. One that ends at the start of a
    /// line, as when a paragraph is selected with its line break, ends on the line before.
    pub fn below(&self, note: &str) -> usize {
        let at_line_start = self.text.ends_with('\n');
        let last = if at_line_start { self.range.end - 1 } else { self.range.end };
        note[last..].find('\n').map_or(note.len(), |line| last + line)
    }

    /// What puts `answer` in place of the passage, or `below` it. `None` without an answer.
    pub fn edit(&self, note: &str, answer: &str, below: bool) -> Option<Edit> {
        let answer = clean(answer);
        if answer.is_empty() || note.get(self.range.clone()) != Some(&self.text) {
            return None;
        }
        let at = if below { self.below(note) } else { self.range.start };
        let start = if below { at + 2 } else { at };
        Some(Edit {
            range: if below { at..at } else { self.range.clone() },
            selection: start..start + answer.len(),
            text: if below { format!("\n\n{answer}") } else { answer },
        })
    }
}

/// An answer without the space around it, and with the line breaks of notes.
pub fn clean(answer: &str) -> String {
    answer.trim().replace("\r\n", "\n").replace('\r', "\n")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Same,
    Deleted,
    Inserted,
}

/// What changed word by word. The same and the deleted parts make up `before`, the same and the
/// inserted ones `after`.
pub fn changed_words(before: &str, after: &str) -> Vec<(Change, String)> {
    let (old, new) = (words(before), words(after));
    let diff = TextDiff::configure()
        .algorithm(Algorithm::Myers)
        .timeout(Duration::from_millis(300))
        .diff_slices(&old, &new);
    let changes = || diff.iter_all_changes();
    let whole = changes().filter(|change| change.tag() != ChangeTag::Equal).count() > MAX_CHANGED_WORDS;
    let mut parts = Parts::default();
    if whole {
        (parts.deleted, parts.inserted) = (before.into(), after.into());
    } else {
        for change in changes() {
            match change.tag() {
                ChangeTag::Delete => parts.add(Change::Deleted, change.value()),
                ChangeTag::Insert => parts.add(Change::Inserted, change.value()),
                ChangeTag::Equal => parts.add(Change::Same, change.value()),
            }
        }
    }
    parts.finish()
}

#[derive(Default)]
struct Parts {
    parts: Vec<(Change, String)>,
    /// The change being read, and a space after it that may belong to it.
    deleted: String,
    inserted: String,
    space: String,
}

impl Parts {
    fn add(&mut self, change: Change, text: &str) {
        let in_change = !self.deleted.is_empty() || !self.inserted.is_empty();
        if change == Change::Same {
            if in_change && self.space.is_empty() && text.trim().is_empty() {
                self.space.push_str(text);
            } else {
                self.flush();
                self.push(Change::Same, text);
            }
            return;
        }
        // A space between two changes is part of them, so that they read as one.
        let space = std::mem::take(&mut self.space);
        self.deleted.push_str(&space);
        self.inserted.push_str(&space);
        match change {
            Change::Deleted => self.deleted.push_str(text),
            _ => self.inserted.push_str(text),
        }
    }

    fn push(&mut self, change: Change, text: &str) {
        match self.parts.last_mut() {
            _ if text.is_empty() => {}
            Some((last, all)) if *last == change => all.push_str(text),
            _ => self.parts.push((change, text.to_owned())),
        }
    }

    fn flush(&mut self) {
        let texts = [&mut self.deleted, &mut self.inserted, &mut self.space].map(std::mem::take);
        for (change, text) in [Change::Deleted, Change::Inserted, Change::Same].into_iter().zip(texts) {
            self.push(change, &text);
        }
    }

    fn finish(mut self) -> Vec<(Change, String)> {
        self.flush();
        self.parts
    }
}

/// Cuts a text into spaces, words, and the characters of languages that put no spaces between words.
fn words(text: &str) -> Vec<&str> {
    #[derive(PartialEq)]
    enum Kind {
        Space,
        Alone,
        Word,
    }
    let kind = |c: char| match c {
        c if c.is_whitespace() => Kind::Space,
        '\u{3040}'..='\u{30ff}'
        | '\u{3400}'..='\u{9fff}'
        | '\u{ac00}'..='\u{d7af}'
        | '\u{f900}'..='\u{faff}'
        | '\u{ff00}'..='\u{ffef}' => Kind::Alone,
        _ => Kind::Word,
    };
    let mut words = Vec::new();
    let mut start = 0;
    let mut last = None;
    for (at, c) in text.char_indices() {
        let now = kind(c);
        if last.is_some_and(|last| last != now || last == Kind::Alone) {
            words.push(&text[start..at]);
            start = at;
        }
        last = Some(now);
    }
    if start < text.len() {
        words.push(&text[start..]);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::Change::*;
    use super::*;

    fn passage(note: &str, range: Range<usize>) -> Passage {
        Passage { text: note[range.clone()].into(), range }
    }

    fn changed(before: &str, after: &str) -> Vec<(Change, String)> {
        let parts = changed_words(before, after);
        let without = |other: Change| -> String {
            parts.iter().filter(|(change, _)| *change != other).map(|(_, text)| text.as_str()).collect()
        };
        assert_eq!((without(Inserted).as_str(), without(Deleted).as_str()), (before, after));
        parts
    }

    fn parts<const N: usize>(parts: [(Change, &str); N]) -> Vec<(Change, String)> {
        parts.map(|(change, text)| (change, text.to_owned())).to_vec()
    }

    // "marks only the changed words and keeps both texts recoverable" and "splits CJK text per
    // character so a one-character fix stays small"
    #[test]
    fn only_the_words_that_changed_are_marked() {
        assert_eq!(
            changed("This are a excelent editor.", "This is an excellent editor."),
            parts([
                (Same, "This "),
                (Deleted, "are a excelent"),
                (Inserted, "is an excellent"),
                (Same, " editor."),
            ])
        );
        assert_eq!(words("今天天氣好 ok"), ["今", "天", "天", "氣", "好", " ", "ok"]);
        assert_eq!(
            changed("我今天很開新", "我今天很開心"),
            parts([(Same, "我今天很開"), (Deleted, "新"), (Inserted, "心")])
        );
    }

    // "handles pure insertions, pure deletions and identical text"
    #[test]
    fn words_can_come_and_go() {
        assert_eq!(changed("a c", "a b c"), parts([(Same, "a "), (Inserted, "b "), (Same, "c")]));
        assert_eq!(changed("a b c", "a c"), parts([(Same, "a "), (Deleted, "b "), (Same, "c")]));
        assert_eq!(changed("same", "same"), parts([(Same, "same")]));
        assert_eq!(changed("", "new"), parts([(Inserted, "new")]));
    }

    // "shows a very long change whole instead of building a huge table"
    #[test]
    fn a_very_long_change_shows_whole() {
        let text = |letter: char| (0..4_000).map(|i| format!("{letter}{i}")).collect::<Vec<_>>().join(" ");
        let changes: Vec<_> = changed(&text('a'), &text('b')).into_iter().map(|(change, _)| change).collect();
        assert_eq!(changes, [Deleted, Inserted]);
    }

    // "keeps a preview when the note changes elsewhere and drops it when its text is edited"
    #[test]
    fn a_passage_goes_along_with_the_note() {
        let mut two = passage("one two three", 4..7);
        assert!(two.follow("one two three", "zero one two three"));
        assert_eq!(two.range, 9..12);
        assert!(two.follow("zero one two three", "zero one two three!"));
        assert!(!two.clone().follow("zero one two three!", "zero one tWo three!"));
        // Right before and after it, even with the letters it starts and ends with.
        assert!(two.follow("zero one two three!", "zero one ttwo three!"));
        assert_eq!(two.range, 10..13);
        assert!(two.follow("zero one ttwo three!", "zero one ttwoo three!"));
        assert_eq!(two.range, 10..13);
    }

    // "compares and accepts the same edit, with one undo" and "adds below the selected paragraph even
    // when the selection ends at the next line start"
    #[test]
    fn an_answer_replaces_the_passage_or_goes_below_it() {
        let apply = |note: &str, range: Range<usize>, answer: &str, below: bool| {
            let edit = passage(note, range).edit(note, answer, below).unwrap();
            let mut after = note.to_owned();
            after.replace_range(edit.range, &edit.text);
            assert_eq!(after[edit.selection], clean(answer));
            after
        };
        assert_eq!(apply("# A\n\nHelo\n\nB", 5..9, "  Hello\n ", false), "# A\n\nHello\n\nB");
        assert_eq!(apply("One\nTwo", 0..4, " \n摘要\n ", true), "One\n\n摘要\nTwo");
        assert_eq!(apply("One line\nTwo", 0..3, "- Sum", true), "One line\n\n- Sum\nTwo");
        assert_eq!(apply("舊內容", 0..9, " 新\r\n內容 ", false), "新\n內容");
        assert_eq!(passage("Helo", 0..4).edit("Helo", " \n", false), None);
    }
}
