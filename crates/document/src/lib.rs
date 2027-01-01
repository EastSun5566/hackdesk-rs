//! The document: the Markdown source, the selection, and undo history. No GUI here.
//!
//! The source `String` is the only truth. Every edit replaces a byte range of it, so saving writes
//! back exactly what was typed. Offsets are UTF-8 byte offsets and always sit on grapheme
//! boundaries (an emoji or `é` is one step for the arrow keys).
//!
//! Undo keeps whole snapshots, as Quiet does: simple, and cheap enough for notes. Typing that
//! follows typing is merged into one undo step.

mod brackets;
pub mod comparison;
pub mod completions;
pub mod excerpt;
pub mod images;
mod lines;
mod markup;
mod paste;
pub mod rewrite;
pub mod search;

pub use brackets::matching_bracket;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Snapshot {
    text: String,
    selection: Range<usize>,
}

#[derive(Debug, Default)]
pub struct Document {
    pub text: String,
    /// The selected bytes. Empty means a cursor. `reversed` puts the cursor at `start`.
    pub selection: Range<usize>,
    pub reversed: bool,
    /// Text the input method is still composing (underlined), if any.
    pub marked: Option<Range<usize>>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// True while the last edit was plain typing, so the next keystroke joins its undo step.
    typing: bool,
    /// Closing brackets that typing an opener added, by offset. Typing that closer moves over it.
    closers: Vec<usize>,
    /// Set while changes are one undo step ([`Document::begin_group`]).
    group: Option<Group>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Unchanged,
    Changed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    Typing,
    Other,
}

/// What a character is to word movement. CodeMirror's groups: runs of CJK count as one word.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Category {
    Line,
    Space,
    Word,
    Other,
}

impl Category {
    fn of(grapheme: &str) -> Self {
        match grapheme.chars().next() {
            Some('\n' | '\r') => Self::Line,
            Some(c) if c.is_whitespace() => Self::Space,
            Some(c) if c.is_alphanumeric() || c == '_' => Self::Word,
            _ => Self::Other,
        }
    }
}

impl Document {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Default::default() }
    }

    pub fn cursor(&self) -> usize {
        if self.reversed { self.selection.start } else { self.selection.end }
    }

    /// Replace `range` with `new`, leave the cursor after it, and record an undo step.
    pub fn replace(&mut self, range: Range<usize>, new: &str, kind: EditKind) {
        let end = range.start + new.len();
        self.change(&[(range, new)], end..end, kind);
    }

    /// Makes `changes` as one undo step and selects `selection` (forward). Changes must not
    /// overlap; their ranges are offsets before any of them.
    pub(crate) fn change(
        &mut self,
        changes: &[(Range<usize>, &str)],
        selection: Range<usize>,
        kind: EditKind,
    ) {
        let continues = match self.group {
            Some(group) => group == Group::Changed,
            None => kind == EditKind::Typing && self.typing,
        };
        if !continues {
            self.undo.push(self.snapshot());
        }
        self.group = self.group.map(|_| Group::Changed);
        self.redo.clear();
        self.typing = kind == EditKind::Typing;
        let mut sorted: Vec<_> = changes.iter().collect();
        sorted.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
        for (range, new) in sorted {
            self.text.replace_range(range.clone(), new);
            brackets::map_closers(&mut self.closers, range, new.len());
        }
        self.selection = selection;
        self.reversed = false;
        self.marked = None;
        self.keep_closers_on_cursor_line();
    }

    /// Makes `changes` as one undo step and selects `selection`, which is in the new text. Changes must
    /// not overlap; their ranges are offsets before any of them.
    pub fn apply(&mut self, changes: &[(Range<usize>, String)], selection: Range<usize>) {
        let changes: Vec<_> = changes.iter().map(|(range, new)| (range.clone(), new.as_str())).collect();
        self.change(&changes, selection, EditKind::Other);
    }

    /// From now on all changes are one undo step, until [`Self::end_group`].
    pub fn begin_group(&mut self) {
        self.group.get_or_insert(Group::Unchanged);
    }

    pub fn end_group(&mut self) {
        self.group = None;
        self.typing = false;
    }

    /// Makes changes from outside the text, such as moving a section, as one undo step. The cursor
    /// goes to the first of them.
    pub fn edit(&mut self, changes: &[(Range<usize>, String)]) {
        let Some(at) = changes.iter().map(|(range, _)| range.start).min() else { return };
        let changes: Vec<_> = changes.iter().map(|(range, new)| (range.clone(), new.as_str())).collect();
        self.change(&changes, at..at, EditKind::Other);
    }

    /// Type at the selection. A new line starts a new undo step.
    pub fn insert(&mut self, new: &str) {
        let kind = if new.contains('\n') { EditKind::Other } else { EditKind::Typing };
        self.replace(self.selection.clone(), new, kind);
    }

    /// Delete back. Between a bracket pair like `(|)`, delete both.
    pub fn backspace(&mut self) {
        if self.delete_bracket_pair() {
            return;
        }
        if self.selection.is_empty() {
            let start = self.previous_boundary(self.cursor());
            self.selection = start..self.cursor();
        }
        self.replace(self.selection.clone(), "", EditKind::Other);
    }

    pub fn delete(&mut self) {
        if self.selection.is_empty() {
            let end = self.next_boundary(self.cursor());
            self.selection = self.cursor()..end;
        }
        self.replace(self.selection.clone(), "", EditKind::Other);
    }

    /// Move the cursor to `offset`; with `extend`, move only the selection's moving end.
    pub fn move_to(&mut self, offset: usize, extend: bool) {
        self.typing = false;
        self.keep_closers_on_cursor_line_at(offset);
        if !extend {
            self.selection = offset..offset;
            self.reversed = false;
            return;
        }
        let anchor = if self.reversed { self.selection.end } else { self.selection.start };
        self.reversed = offset < anchor;
        self.selection = anchor.min(offset)..anchor.max(offset);
    }

    pub fn left(&mut self, extend: bool) {
        let to = if !extend && !self.selection.is_empty() {
            self.selection.start
        } else {
            self.previous_boundary(self.cursor())
        };
        self.move_to(to, extend);
    }

    pub fn right(&mut self, extend: bool) {
        let to = if !extend && !self.selection.is_empty() {
            self.selection.end
        } else {
            self.next_boundary(self.cursor())
        };
        self.move_to(to, extend);
    }

    /// Start and end of the source line holding the cursor.
    pub fn line_bounds(&self, offset: usize) -> Range<usize> {
        let start = self.text[..offset].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[offset..].find('\n').map_or(self.text.len(), |i| offset + i);
        start..end
    }

    /// Where moving a word left from `offset` stops: past spaces, then a run of letters, or of
    /// punctuation. A line's start is a stop of its own, as in CodeMirror.
    pub fn word_left(&self, offset: usize) -> usize {
        let mut graphemes = self.text[..offset].grapheme_indices(true).rev().peekable();
        let Some(&(at, first)) = graphemes.peek() else { return 0 };
        if first.contains('\n') {
            return at;
        }
        let mut to = offset;
        while let Some((i, _)) = graphemes.next_if(|(_, g)| Category::of(g) == Category::Space) {
            to = i;
        }
        let Some(&(_, next)) = graphemes.peek() else { return to };
        let category = Category::of(next);
        while let Some((i, _)) =
            graphemes.next_if(|(_, g)| Category::of(g) == category && category != Category::Line)
        {
            to = i;
        }
        to
    }

    /// Where moving a word right from `offset` stops.
    pub fn word_right(&self, offset: usize) -> usize {
        let mut graphemes = self.text[offset..].graphemes(true).peekable();
        let mut to = offset;
        let Some(first) = graphemes.peek() else { return to };
        if first.contains('\n') {
            return offset + first.len();
        }
        while let Some(g) = graphemes.next_if(|g| Category::of(g) == Category::Space) {
            to += g.len();
        }
        let Some(next) = graphemes.peek() else { return to };
        let category = Category::of(next);
        while let Some(g) = graphemes.next_if(|g| Category::of(g) == category && category != Category::Line) {
            to += g.len();
        }
        to
    }

    /// The word around `offset`, for a double click.
    pub fn word_at(&self, offset: usize) -> Range<usize> {
        let line = self.line_bounds(offset);
        let after = self.text[offset..line.end].graphemes(true).next().map(Category::of);
        let before = self.text[line.start..offset].graphemes(true).next_back().map(Category::of);
        // At a word's end, that word rather than the space after it.
        let category = match (before, after) {
            (Some(Category::Word), _) => Category::Word,
            (_, Some(c)) | (Some(c), None) => c,
            (None, None) => return offset..offset,
        };
        let run = |g: &&str| Category::of(g) == category;
        let start =
            self.text[line.start..offset].graphemes(true).rev().take_while(run).map(str::len).sum::<usize>();
        let end = self.text[offset..line.end].graphemes(true).take_while(run).map(str::len).sum::<usize>();
        offset - start..offset + end
    }

    /// Selects from the cursor to `offset` and deletes it, or deletes the selection if there is
    /// one.
    pub fn delete_to(&mut self, offset: usize) {
        if self.selection.is_empty() {
            let cursor = self.cursor();
            self.selection = cursor.min(offset)..cursor.max(offset);
        }
        self.replace(self.selection.clone(), "", EditKind::Other);
    }

    pub fn select_all(&mut self) {
        self.selection = 0..self.text.len();
        self.reversed = false;
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection.clone()]
    }

    pub fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.redo.push(self.snapshot());
            self.restore(s);
        }
    }

    pub fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.undo.push(self.snapshot());
            self.restore(s);
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot { text: self.text.clone(), selection: self.selection.clone() }
    }

    fn restore(&mut self, s: Snapshot) {
        self.closers.clear();
        self.text = s.text;
        self.selection = s.selection;
        self.reversed = false;
        self.marked = None;
        self.typing = false;
        self.group = self.group.map(|_| Group::Unchanged);
    }

    pub fn previous_boundary(&self, offset: usize) -> usize {
        self.text[..offset].grapheme_indices(true).next_back().map_or(0, |(i, _)| i)
    }

    pub fn next_boundary(&self, offset: usize) -> usize {
        self.text[offset..].graphemes(true).next().map_or(offset, |g| offset + g.len())
    }

    // UTF-16 conversions: the platform's input method speaks UTF-16 offsets.

    pub fn to_utf16(&self, offset: usize) -> usize {
        self.text[..offset.min(self.text.len())].encode_utf16().count()
    }

    pub fn from_utf16(&self, utf16: usize) -> usize {
        let mut count = 0;
        for (i, ch) in self.text.char_indices() {
            if count >= utf16 {
                return i;
            }
            count += ch.len_utf16();
        }
        self.text.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_is_one_undo_step() {
        let mut d = Document::new("");
        for c in ["a", "b", "c"] {
            d.insert(c);
        }
        d.insert("\n");
        d.insert("d");
        assert_eq!(d.text, "abc\nd");
        d.undo();
        assert_eq!(d.text, "abc\n");
        d.undo();
        assert_eq!(d.text, "abc");
        d.undo();
        assert_eq!(d.text, "");
        d.redo();
        assert_eq!(d.text, "abc");
    }

    #[test]
    fn a_group_of_changes_is_one_undo_step() {
        let mut d = Document::new("");
        d.insert("a");
        d.begin_group();
        d.insert("b\n");
        d.insert("c");
        d.end_group();
        d.insert("d");
        d.undo();
        assert_eq!(d.text, "ab\nc");
        d.undo();
        assert_eq!(d.text, "a");
    }

    #[test]
    fn arrows_step_over_graphemes() {
        let mut d = Document::new("a🙂é");
        d.move_to(0, false);
        d.right(false);
        d.right(false);
        assert_eq!(d.cursor(), "a🙂".len());
        d.backspace();
        assert_eq!(d.text, "aé");
    }

    #[test]
    fn extending_a_selection_backwards() {
        let mut d = Document::new("hello");
        d.move_to(3, false);
        d.left(true);
        d.left(true);
        assert_eq!(d.selection, 1..3);
        assert!(d.reversed);
        assert_eq!(d.cursor(), 1);
        d.right(true);
        assert_eq!(d.selection, 2..3);
    }

    #[test]
    fn utf16_offsets() {
        let d = Document::new("e🙂漢");
        assert_eq!(d.to_utf16(d.text.len()), 4);
        assert_eq!(d.from_utf16(3), "e🙂".len());
    }

    #[test]
    fn words_stop_at_spaces_punctuation_and_lines() {
        let d = Document::new("one, 二三 four\nfive");
        let stops = |step: &dyn Fn(usize) -> usize, mut at: usize| {
            let mut stops = Vec::new();
            while step(at) != at {
                at = step(at);
                stops.push(at);
            }
            stops
        };
        assert_eq!(stops(&|o| d.word_right(o), 0), [3, 4, 11, 16, 17, 21]);
        assert_eq!(stops(&|o| d.word_left(o), 21), [17, 16, 12, 5, 3, 0]);
        assert_eq!(d.word_at(1), 0..3);
        assert_eq!(d.word_at(3), 0..3, "just after a word");
        assert_eq!(d.word_at(8), 5..11);
    }

    #[test]
    fn deleting_a_word_deletes_the_selection_first() {
        let mut d = Document::new("one two");
        d.move_to(7, false);
        d.delete_to(d.word_left(7));
        assert_eq!(d.text, "one ");
        d.select_all();
        d.delete_to(0);
        assert_eq!(d.text, "");
    }

    #[test]
    fn line_bounds() {
        let d = Document::new("one\ntwo\n");
        assert_eq!(d.line_bounds(5), 4..7);
        assert_eq!(d.line_bounds(8), 8..8);
    }
}
