//! Editing whole lines, with the rules of CodeMirror's default keys: indenting, moving, copying,
//! deleting and commenting the lines of the selection, and starting a new one.

use crate::{Document, EditKind};
use std::ops::Range;

/// One step of indentation.
const INDENT: &str = "  ";
const COMMENT: (&str, &str) = ("<!--", "-->");

/// Where `offset` is after `changes`. Text inserted right there goes before it.
fn after(changes: &[(Range<usize>, &str)], offset: usize) -> usize {
    let mut to = offset as isize;
    for (range, new) in changes {
        if range.end <= offset {
            to += new.len() as isize - range.len() as isize;
        } else if range.start < offset {
            to += (range.start + new.len()) as isize - offset as isize;
        }
    }
    to as usize
}

fn leading_space(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

impl Document {
    /// The lines the selection touches. One it only reaches the start of does not count.
    pub fn selected_lines(&self) -> Range<usize> {
        let Range { start, end } = self.selection;
        let from = self.line_bounds(start).start;
        let mut last = self.line_bounds(end);
        if start < end && end == last.start {
            last = self.line_bounds(end - 1);
        }
        from..last.end
    }

    /// The start of each line of the selection.
    fn line_starts(&self) -> Vec<usize> {
        let lines = self.selected_lines();
        let after_breaks = self.text[lines.clone()].match_indices('\n').map(|(i, _)| lines.start + i + 1);
        std::iter::once(lines.start).chain(after_breaks).collect()
    }

    /// Makes changes and selects the text that was selected before, wherever it went.
    fn change_around(&mut self, changes: &[(Range<usize>, &str)]) {
        let selection = after(changes, self.selection.start)..after(changes, self.selection.end);
        self.change_selected(changes, selection);
    }

    /// Makes changes, and keeps the cursor on the same side of the selection.
    fn change_selected(&mut self, changes: &[(Range<usize>, &str)], selection: Range<usize>) {
        let reversed = self.reversed;
        self.change(changes, selection, EditKind::Other);
        self.reversed = reversed;
    }

    /// Starts a new line with the indentation of this one. Between brackets, `(|)`, the closing one
    /// goes on a line of its own.
    pub fn new_line(&mut self) {
        let Range { start: mut from, end: mut to } = self.selection;
        let line = self.line_bounds(from);
        let indent = leading_space(&self.text[line.clone()]).to_owned();
        let around = self.text.get(from.saturating_sub(1)..from + 1);
        let between = from == to && matches!(around, Some("()" | "[]" | "{}"));
        // Spaces around the break go away.
        let rest = &self.text[to..self.line_bounds(to).end];
        to += leading_space(rest).len();
        if self.text[line.start..from].trim().is_empty() {
            from = line.start;
        }
        let mut insert = format!("\n{indent}");
        let cursor = from + insert.len();
        if between {
            insert += &insert.clone();
        }
        self.change(&[(from..to, &insert)], cursor..cursor, EditKind::Other);
    }

    /// Starts a new line under this one, wherever in it the cursor is.
    pub fn new_line_below(&mut self) {
        let line = self.line_bounds(self.selection.end);
        let insert = format!("\n{}", leading_space(&self.text[line.clone()]));
        self.replace(line.end..line.end, &insert, EditKind::Other);
    }

    /// Breaks the line at the cursor, which stays before the break.
    pub fn split_line(&mut self) {
        let at = self.selection.start;
        self.change(&[(self.selection.clone(), "\n")], at..at, EditKind::Other);
    }

    /// Indents the lines of the selection one step.
    pub fn indent(&mut self) {
        let changes: Vec<_> = self.line_starts().into_iter().map(|at| (at..at, INDENT)).collect();
        self.change_around(&changes);
    }

    /// Takes a step of indentation away from the lines of the selection.
    pub fn outdent(&mut self) {
        let mut changes = Vec::new();
        for at in self.line_starts() {
            let space = leading_space(&self.text[self.line_bounds(at)]);
            if space.is_empty() {
                continue;
            }
            let width = crate::markup::columns(space, space.len());
            let wanted = " ".repeat(width.saturating_sub(INDENT.len()));
            let same = space.bytes().zip(wanted.bytes()).take_while(|(a, b)| a == b).count();
            changes.push((at + same..at + space.len(), wanted[same..].to_owned()));
        }
        if !changes.is_empty() {
            let changes: Vec<_> = changes.iter().map(|(range, new)| (range.clone(), new.as_str())).collect();
            self.change_around(&changes);
        }
    }

    /// Moves the lines of the selection over the one above them, or under the one below.
    pub fn move_lines(&mut self, down: bool) {
        let lines = self.selected_lines();
        let Range { start, end } = self.selection;
        if down {
            if lines.end == self.text.len() {
                return;
            }
            let next = self.line_bounds(lines.end + 1);
            let text = format!("{}\n", &self.text[next.clone()]);
            let changes = [(lines.start..lines.start, text.as_str()), (lines.end..next.end, "")];
            self.change_selected(&changes, start + text.len()..end + text.len());
        } else {
            if lines.start == 0 {
                return;
            }
            let previous = self.line_bounds(lines.start - 1);
            let text = format!("\n{}", &self.text[previous.clone()]);
            let changes = [(previous.start..lines.start, ""), (lines.end..lines.end, text.as_str())];
            self.change_selected(&changes, start - text.len()..end - text.len());
        }
    }

    /// Copies the lines of the selection. The selection goes to the lower copy, or stays.
    pub fn copy_lines(&mut self, down: bool) {
        let lines = self.selected_lines();
        let text = &self.text[lines.clone()];
        let selection = self.selection.clone();
        if down {
            let copy = format!("{text}\n");
            let selection = selection.start + copy.len()..selection.end + copy.len();
            self.change_selected(&[(lines.start..lines.start, &copy)], selection);
        } else {
            let copy = format!("\n{text}");
            self.change_selected(&[(lines.end..lines.end, &copy)], selection);
        }
    }

    /// Deletes the lines of the selection. The cursor goes to the same place in the line after.
    pub fn delete_lines(&mut self) {
        let lines = self.selected_lines();
        let column = self.text[self.line_bounds(self.cursor()).start..self.cursor()].chars().count();
        let mut range = lines.clone();
        if range.start > 0 {
            range.start -= 1;
        } else if range.end < self.text.len() {
            range.end += 1;
        }
        self.change(&[(range.clone(), "")], range.start..range.start, EditKind::Other);
        if range.start == self.text.len() {
            return;
        }
        let line = self.line_bounds(range.start + usize::from(lines.start > 0));
        let at = self.text[line.clone()].char_indices().nth(column).map_or(line.end, |(i, _)| line.start + i);
        self.move_to(at, false);
    }

    /// Selects whole lines, with the break after them.
    pub fn select_lines(&mut self) {
        let lines = self.selected_lines();
        self.selection = lines.start..(lines.end + 1).min(self.text.len());
        self.reversed = false;
    }

    /// Swaps the characters around the cursor.
    pub fn transpose(&mut self) {
        let at = self.cursor();
        if !self.selection.is_empty() || at == 0 || at == self.text.len() {
            return;
        }
        let (from, to) = (self.previous_boundary(at), self.next_boundary(at));
        let swapped = format!("{}{}", &self.text[at..to], &self.text[from..at]);
        self.replace(from..to, &swapped, EditKind::Other);
    }

    /// Puts the selected lines in an HTML comment, or takes them out of one.
    pub fn toggle_comment(&mut self) {
        let lines = self.selected_lines();
        let first = &self.text[self.line_bounds(lines.start)];
        let range = lines.start + leading_space(first).len()..lines.end;
        self.toggle_comment_of(range);
    }

    /// Puts the selected text in an HTML comment, or takes it out of one.
    pub fn toggle_block_comment(&mut self) {
        self.toggle_comment_of(self.selection.clone());
    }

    fn toggle_comment_of(&mut self, range: Range<usize>) {
        let (open, close) = COMMENT;
        let (before, after) = (&self.text[..range.start], &self.text[range.end..]);
        let space_before = before.len() - before.trim_end().len();
        let space_after = leading_space(after).len();
        // The marks are around the range, or in it.
        let outside = before.trim_end().ends_with(open) && after.trim_start().starts_with(close);
        let text = &self.text[range.clone()];
        let (start, end) = (leading_space(text).len(), text.trim_end().len());
        let inside = text.trim().strip_prefix(open).and_then(|t| t.strip_suffix(close));
        let changes = if outside {
            let (from, to) = (range.start - space_before, range.end + space_after);
            [
                (from - open.len()..from + space_before.min(1), String::new()),
                (to - space_after.min(1)..to + close.len(), String::new()),
            ]
        } else if let Some(commented) = inside {
            let margin = |blank: bool| usize::from(blank && !commented.trim().is_empty());
            let (from, to) = (range.start + start, range.start + end);
            let before = margin(commented.starts_with(char::is_whitespace));
            let after = margin(commented.ends_with(char::is_whitespace));
            [(from..from + open.len() + before, String::new()), (to - close.len() - after..to, String::new())]
        } else {
            [(range.start..range.start, format!("{open} ")), (range.end..range.end, format!(" {close}"))]
        };
        let changes = changes.each_ref().map(|(range, new)| (range.clone(), new.as_str()));
        // The end of the selection stays inside the comment.
        let end = after_open(&changes, self.selection.end);
        let start = after(&changes, self.selection.start);
        self.change_selected(&changes, start.min(end)..end);
    }
}

/// Where `offset` is after a comment's marks change, before the closing one.
fn after_open(changes: &[(Range<usize>, &str); 2], offset: usize) -> usize {
    after(&changes[..1], offset).min(after(&changes[..1], changes[1].0.start))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `[` and `]` mark the selection, `|` a cursor.
    fn run(marked: &str, act: impl Fn(&mut Document)) -> String {
        let mut doc = match marked.find('|') {
            Some(at) => {
                let mut doc = Document::new(marked.replace('|', ""));
                doc.move_to(at, false);
                doc
            }
            None => {
                let start = marked.find('[').unwrap();
                let end = marked.find(']').unwrap() - 1;
                let mut doc = Document::new(marked.replace(['[', ']'], ""));
                doc.move_to(start, false);
                doc.move_to(end, true);
                doc
            }
        };
        act(&mut doc);
        let mut text = doc.text.clone();
        if doc.selection.is_empty() {
            text.insert(doc.cursor(), '|');
        } else {
            text.insert(doc.selection.end, ']');
            text.insert(doc.selection.start, '[');
        }
        text
    }

    #[test]
    fn a_new_line_keeps_the_indentation() {
        assert_eq!(run("  one| two", Document::new_line), "  one\n  |two");
        assert_eq!(run("  |", Document::new_line), "\n  |", "a blank line keeps no spaces");
        assert_eq!(run("f(|)", Document::new_line), "f(\n|\n)");
        assert_eq!(run("a [b] c", Document::new_line), "a \n|c");
        assert_eq!(run("  o|ne\ntwo", Document::new_line_below), "  one\n  |\ntwo");
        assert_eq!(run("on|e", Document::split_line), "on|\ne");
    }

    #[test]
    fn indenting_takes_every_selected_line() {
        assert_eq!(run("- a|", Document::indent), "  - a|");
        assert_eq!(run("[one\ntwo]\nthree", Document::indent), "  [one\n  two]\nthree");
        assert_eq!(run("[one\n]two", Document::indent), "  [one\n]two");
        assert_eq!(run("  - a|", Document::outdent), "- a|");
        assert_eq!(run(" a|", Document::outdent), "a|");
        assert_eq!(run("a|", Document::outdent), "a|");
        assert_eq!(run("\ta|", Document::outdent), "  a|");
    }

    #[test]
    fn lines_move_and_copy() {
        let down = |doc: &mut Document| doc.move_lines(true);
        let up = |doc: &mut Document| doc.move_lines(false);
        assert_eq!(run("o|ne\ntwo", down), "two\no|ne");
        assert_eq!(run("one\nt|wo", up), "t|wo\none");
        assert_eq!(run("one\nt|wo", down), "one\nt|wo");
        assert_eq!(run("a\n[b\nc]\nd", down), "a\nd\n[b\nc]");
        assert_eq!(run("a\n[b\nc]\nd", up), "[b\nc]\na\nd");
        assert_eq!(run("o|ne\ntwo", |doc| doc.copy_lines(true)), "one\no|ne\ntwo");
        assert_eq!(run("o|ne\ntwo", |doc| doc.copy_lines(false)), "o|ne\none\ntwo");
    }

    #[test]
    fn deleting_lines_keeps_the_column() {
        assert_eq!(run("one\nt|wo\nthree", Document::delete_lines), "one\nt|hree");
        assert_eq!(run("on|e\ntwo", Document::delete_lines), "tw|o");
        assert_eq!(run("one\nt|wo", Document::delete_lines), "one|");
        assert_eq!(run("on|e", Document::delete_lines), "|");
    }

    #[test]
    fn comments_come_and_go() {
        assert_eq!(run("  on|e", Document::toggle_comment), "  <!-- on|e -->");
        assert_eq!(run("  <!-- on|e -->", Document::toggle_comment), "  on|e");
        assert_eq!(run("one|", Document::toggle_comment), "<!-- one| -->");
        assert_eq!(run("a [b] c", Document::toggle_block_comment), "a <!-- [b] --> c");
        assert_eq!(run("a <!-- [b] --> c", Document::toggle_block_comment), "a [b] c");
    }

    #[test]
    fn other_edits() {
        assert_eq!(run("ab|c", Document::transpose), "acb|");
        assert_eq!(run("o|ne\ntwo", Document::select_lines), "[one\n]two");
    }
}
