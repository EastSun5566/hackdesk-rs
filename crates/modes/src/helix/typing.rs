// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of
// the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
//! What keys do while text is typed. See `commands.rs` for where this comes from.

use super::State;
use super::commands::*;
use helix_core::auto_pairs::{self};
use helix_core::line_ending::line_end_char_index;
use helix_core::movement;
use helix_core::{Range, RopeSlice, Selection, Tendril, Transaction, graphemes};
use helix_stdx::rope::RopeSliceExt;

impl Context<'_> {
    pub fn enter_insert_mode(&mut self) {
        self.helix.remember();
        self.doc.begin_group();
        self.helix.state = State::Insert;
    }

    pub fn leave_insert_mode(&mut self) {
        let text = self.text();
        let slice = text.slice(..);
        if std::mem::take(&mut self.helix.indented) {
            // Nothing was typed into the new line, so its white space goes again.
            let changes = self.selection().iter().filter_map(|range| {
                let (cursor, line) = (range.cursor(slice), range.cursor_line(slice));
                let start = slice.line_to_char(line);
                (start < cursor && cursor == line_end_char_index(&slice, line))
                    .then_some((start, cursor, None))
            });
            let changes: Vec<_> = changes.collect();
            self.apply(&Transaction::change(&text, changes.into_iter()));
        }
        if std::mem::take(&mut self.helix.appends) {
            let text = self.text();
            let text = text.slice(..);
            self.each(|range| {
                let head = if range.head > range.anchor {
                    graphemes::prev_grapheme_boundary(text, range.to())
                } else {
                    range.to()
                };
                Range::new(range.from(), head)
            });
        }
        self.doc.end_group();
        self.helix.remember();
    }

    /// Changes the text at each cursor. `edit` gets the number of the range, its cursor and the end of
    /// the text, and says what to replace, with what, and where in that the cursor goes.
    pub fn edit_at_cursors(
        &mut self,
        mut edit: impl FnMut(usize, usize, usize) -> (usize, usize, String, usize),
    ) {
        let (text, selection) = (self.text(), self.selection().clone());
        let slice = text.slice(..);
        let (mut ranges, mut offset, mut done) = (Ranges::new(), 0isize, 0);
        let mut index = 0;
        let transaction = Transaction::change_by_selection(&text, &selection, |range| {
            let cursor = range.cursor(slice);
            let (from, to, new, place) = edit(index, cursor, text.len_chars() - 1);
            index += 1;
            // Cursors can be close to each other.
            let from = from.max(done);
            let to = to.max(from);
            done = to;
            let head = from.saturating_add_signed(offset) + place;
            let before = range.anchor.saturating_add_signed(offset);
            offset += new.chars().count() as isize - (to - from) as isize;
            // A selection grows with the text at its end, or moves with the text before it.
            ranges.push(if cursor > range.anchor && range.anchor <= from {
                Range::new(before, head + 1)
            } else if cursor < range.anchor && range.anchor >= to {
                Range::new(range.anchor.saturating_add_signed(offset), head)
            } else {
                Range::point(head)
            });
            (from, to, Some(new.into()))
        });
        self.apply(&transaction.with_selection(Selection::new(ranges, selection.primary_index())));
    }

    pub fn insert_char(&mut self, c: char) {
        let text = self.text();
        let transaction = Transaction::change_by_and_with_selection(&text, self.selection(), |range| {
            if let Some((change, range)) = auto_pairs::hook_insert(&text, range, c, &PAIRS) {
                return (change, Some(range));
            }
            let cursor = range.cursor(text.slice(..));
            ((cursor, cursor, Some(Tendril::from_iter([c]))), None)
        });
        self.apply(&transaction);
    }

    pub fn delete_while_typing(&mut self, forward: bool, part: impl Fn(RopeSlice, &Range) -> (usize, usize)) {
        let text = self.text();
        let slice = text.slice(..);
        // The last line feed is not in the note.
        let end = text.len_chars() - 1;
        let mut ranges = Ranges::new();
        let transaction = Transaction::delete_by_selection(&text, self.selection(), |range| {
            let (from, to) = part(slice, range);
            // The selection does not become smaller when text moves to it.
            let grows = usize::from(forward && range.head > range.anchor);
            ranges.push(Range::new(range.anchor, range.head + grows));
            (from.min(end), to.min(end))
        });
        if forward {
            let primary = self.selection().primary_index();
            self.helix.selection = Selection::new(ranges, primary);
        }
        self.apply(&transaction);
    }
}

pub fn insert_mode(cx: &mut Context) {
    cx.enter_insert_mode();
    cx.each(|range| Range::new(range.to(), range.from()));
}

pub fn append_mode(cx: &mut Context) {
    cx.enter_insert_mode();
    cx.helix.appends = true;
    let text = cx.text();
    let text = text.slice(..);
    // At the very end, there is no character for the cursor.
    let last = text.len_chars() - 1;
    cx.each(|range| {
        if range.to() > last {
            return Range::point(last);
        }
        Range::new(range.from(), graphemes::next_grapheme_boundary(text, range.to()))
    });
}

pub fn insert_at_line_start(cx: &mut Context) {
    cx.enter_insert_mode();
    let text = cx.text();
    let text = text.slice(..);
    cx.each(|range| {
        let line = range.cursor_line(text);
        let first = text.line(line).first_non_whitespace_char();
        let start = text.line_to_char(line);
        Range::point(first.map_or(line_end_char_index(&text, line), |first| start + first))
    });
}

pub fn insert_at_line_end(cx: &mut Context) {
    cx.enter_insert_mode();
    let text = cx.text();
    let text = text.slice(..);
    cx.each(|range| Range::point(line_end_char_index(&text, range.cursor_line(text))));
}

fn line_indent(text: RopeSlice, line: usize) -> String {
    text.line(line).chars().take_while(|c| matches!(c, ' ' | '\t')).collect()
}

fn open(cx: &mut Context, below: bool) {
    let count = cx.count();
    cx.enter_insert_mode();
    let (text, selection) = (cx.text(), cx.selection().clone());
    let slice = text.slice(..);
    let (mut ranges, mut offset) = (Ranges::new(), 0);
    let transaction = Transaction::change_by_selection(&text, &selection, |range| {
        let (first, last) = range.line_range(slice);
        let line = if below { last } else { first };
        let indent = line_indent(slice, line);
        let width = indent.chars().count();
        let (at, new, start) = if below {
            (line_end_char_index(&slice, line), format!("\n{indent}"), 1)
        } else {
            (text.line_to_char(line), format!("{indent}\n"), 0)
        };
        for i in 0..count {
            ranges.push(Range::point(offset + at + i * (width + 1) + start + width));
        }
        offset += count * (width + 1);
        (at, at, Some(new.repeat(count).into()))
    });
    // Helix keeps the number of the first selection, not of its last line.
    let primary = selection.primary_index() * count;
    cx.apply(&transaction.with_selection(Selection::new(ranges, primary)));
    cx.helix.indented = true;
}

pub fn open_below(cx: &mut Context) {
    open(cx, true);
}

pub fn open_above(cx: &mut Context) {
    open(cx, false);
}

pub fn commit_undo_checkpoint(cx: &mut Context) {
    cx.doc.end_group();
    cx.doc.begin_group();
}

pub fn insert_tab(cx: &mut Context) {
    cx.edit_at_cursors(|_, cursor, _| (cursor, cursor, INDENT.into(), INDENT.len()));
}

pub fn insert_newline(cx: &mut Context) {
    let text = cx.text();
    let slice = text.slice(..);
    cx.edit_at_cursors(|_, cursor, _| {
        let line = text.char_to_line(cursor);
        let start = text.line_to_char(line);
        // A line with only white space stays behind empty.
        let Some(last) = slice.slice(start..cursor).last_non_whitespace_char() else {
            return (start, start, "\n".into(), 1 + cursor - start);
        };
        let indent = line_indent(slice, line);
        let before = cursor.checked_sub(1).map(|at| text.char(at));
        let pair = before.and_then(|c| PAIRS.get(c));
        let inside = pair.is_some_and(|pair| Some(pair.open) == before && pair.close == text.char(cursor));
        let mut new = format!("\n{indent}{}", if inside { INDENT } else { "" });
        let place = new.chars().count();
        if inside {
            new += &format!("\n{indent}");
        }
        (start + last + 1, cursor, new, place)
    });
    cx.helix.indented = true;
}

pub fn delete_char_backward(cx: &mut Context) {
    let text = cx.text();
    let slice = text.slice(..);
    let transaction = Transaction::delete_by_and_with_selection(&text, cx.selection(), |range| {
        let cursor = range.cursor(slice);
        let start = text.line_to_char(range.cursor_line(slice));
        let before = slice.slice(start..cursor);
        // White space before the line goes by a step of the indent.
        if before.len_chars() > 0 && before.chars().all(|c| c == ' ') {
            let step = (before.len_chars() - 1) % INDENT.len() + 1;
            return ((cursor - step, cursor), None);
        }
        if cursor > 0
            && let Some((part, range)) = auto_pairs::hook_delete(&text, range, &PAIRS)
        {
            return (part, Some(range));
        }
        ((graphemes::prev_grapheme_boundary(slice, cursor), cursor), None)
    });
    cx.apply(&transaction);
}

pub fn delete_char_forward(cx: &mut Context) {
    cx.delete_while_typing(true, |text, range| {
        let cursor = range.cursor(text);
        (cursor, graphemes::next_grapheme_boundary(text, cursor))
    });
}

pub fn delete_word_backward(cx: &mut Context) {
    cx.delete_while_typing(false, |text, range| {
        let cursor = range.cursor(text);
        (movement::move_prev_word_start(text, *range, 1).from().min(cursor), cursor)
    });
}

pub fn delete_word_forward(cx: &mut Context) {
    cx.delete_while_typing(true, |text, range| {
        (range.cursor(text), movement::move_next_word_end(text, *range, 1).to())
    });
}

pub fn kill_to_line_start(cx: &mut Context) {
    cx.delete_while_typing(false, |text, range| {
        let (cursor, line) = (range.cursor(text), range.cursor_line(text));
        let start = text.line_to_char(line);
        let from = if cursor == start && line > 0 {
            line_end_char_index(&text, line - 1)
        } else {
            let first = text.line(line).first_non_whitespace_char().map(|first| start + first);
            first.filter(|first| *first < cursor).unwrap_or(start)
        };
        (from, cursor)
    });
}

pub fn kill_to_line_end(cx: &mut Context) {
    cx.delete_while_typing(true, |text, range| {
        let (cursor, line) = (range.cursor(text), range.cursor_line(text));
        let end = line_end_char_index(&text, line);
        (cursor, if cursor == end { text.line_to_char(line + 1) } else { end })
    });
}
