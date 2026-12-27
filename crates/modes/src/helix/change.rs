// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of
// the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
//! Changing text. See `commands.rs` for where this comes from.

use super::commands::*;
use super::motion::last_line;
use super::select::{column, line_bounds};
use super::typing::open_above;
use hackdesk_document::Document;
use helix_core::comment;
use helix_core::line_ending::line_end_char_index;
use helix_core::movement;
use helix_core::syntax::config::BlockCommentToken;
use helix_core::{Range, Selection, Tendril, Transaction, increment, match_brackets, surround};
use helix_stdx::rope::RopeSliceExt;
use std::borrow::Cow;

pub fn undo(cx: &mut Context) {
    step_history(cx, Document::undo, "Already at oldest change");
}

pub fn redo(cx: &mut Context) {
    step_history(cx, Document::redo, "Already at newest change");
}

fn step_history(cx: &mut Context, step: fn(&mut Document), end: &str) {
    for _ in 0..cx.count() {
        step(cx.doc);
        if !cx.helix.follow(cx.doc) {
            return cx.say(end);
        }
        let selection = cx.helix.selected.get(&cx.helix.text_key()).cloned();
        let of_document = || {
            let text = cx.text();
            let selected = &cx.doc.selection;
            Selection::single(text.byte_to_char(selected.start), text.byte_to_char(selected.end))
        };
        let selection = selection.unwrap_or_else(of_document);
        cx.select(selection);
    }
}

fn change_text(cx: &mut Context, change: impl Fn(Cow<str>) -> String) {
    let text = cx.text();
    let transaction = Transaction::change_by_selection(&text, cx.selection(), |range| {
        (range.from(), range.to(), Some(change(range.fragment(text.slice(..))).into()))
    });
    cx.apply(&transaction);
    cx.exit_select_mode();
}

pub fn switch_case(cx: &mut Context) {
    change_text(cx, |text| {
        let switch = |c: char| -> String {
            if c.is_lowercase() { c.to_uppercase().collect() } else { c.to_lowercase().collect() }
        };
        text.chars().map(switch).collect()
    });
}

pub fn switch_to_lowercase(cx: &mut Context) {
    change_text(cx, |text| text.to_lowercase());
}

pub fn switch_to_uppercase(cx: &mut Context) {
    change_text(cx, |text| text.to_uppercase());
}

pub fn replace(cx: &mut Context) {
    cx.helix.next = Some(Next::Replace);
}

pub fn surround_add(cx: &mut Context) {
    cx.helix.next = Some(Next::SurroundAdd);
}

pub fn surround_replace(cx: &mut Context) {
    cx.helix.next = Some(Next::SurroundReplace { count: cx.count() });
}

pub fn surround_delete(cx: &mut Context) {
    cx.helix.next = Some(Next::SurroundDelete { count: cx.count() });
}

impl Context<'_> {
    pub fn replace_with(&mut self, c: char) {
        let text = self.text();
        let transaction = Transaction::change_by_selection(&text, self.selection(), |range| {
            let new: Tendril = range.slice(text.slice(..)).graphemes().map(|_| c).collect();
            (range.from(), range.to(), Some(new))
        });
        self.apply(&transaction);
        self.exit_select_mode();
    }

    pub fn surround_with(&mut self, c: char) {
        let (open, close) = match_brackets::get_pair(c);
        let selection = self.selection().clone();
        let (mut changes, mut ranges) = (Vec::new(), Ranges::new());
        for (i, range) in selection.iter().enumerate() {
            changes.push((range.from(), range.from(), Some(Tendril::from_iter([open]))));
            changes.push((range.to(), range.to(), Some(Tendril::from_iter([close]))));
            let range =
                Range::new(2 * i + range.from(), 2 * i + range.to() + 2).with_direction(range.direction());
            ranges.push(range);
        }
        let transaction = Transaction::change(&self.text(), changes.into_iter());
        self.apply(&transaction.with_selection(Selection::new(ranges, selection.primary_index())));
        self.exit_select_mode();
    }

    /// Where the pairs around the selections are: each opening one, and then the closing one.
    pub fn pairs_around(&mut self, c: char, count: usize) -> Option<Vec<usize>> {
        let c = (c != 'm').then_some(c);
        let text = self.text();
        match surround::get_surround_pos(None, text.slice(..), self.selection(), c, count) {
            Ok(places) => Some(places),
            Err(error) => {
                self.fail(error.to_string());
                None
            }
        }
    }

    /// The lines that are selected.
    pub fn lines(&self) -> Vec<usize> {
        let text = self.text();
        let ranges = self.selection().iter().map(|range| range.line_range(text.slice(..)));
        let mut lines: Vec<_> = ranges.flat_map(|(first, last)| first..=last).collect();
        lines.dedup();
        lines
    }
}

pub fn indent(cx: &mut Context) {
    let (text, indent) = (cx.text(), INDENT.repeat(cx.count()));
    let changes = cx.lines().into_iter().filter_map(|line| {
        // Lines with only white space stay.
        let offset = text.line(line).first_non_whitespace_char()? % INDENT.len();
        let start = text.line_to_char(line);
        Some((start, start, Some(indent[offset..].into())))
    });
    cx.apply(&Transaction::change(&text, changes));
    cx.exit_select_mode();
}

pub fn unindent(cx: &mut Context) {
    let (text, wanted) = (cx.text(), cx.count() * INDENT.len());
    let changes = cx.lines().into_iter().filter_map(|line| {
        let (mut width, mut len) = (0, 0);
        for c in text.line(line).chars() {
            match c {
                ' ' => width += 1,
                '\t' => width = (width / TAB_WIDTH + 1) * TAB_WIDTH,
                _ => break,
            }
            len += 1;
            if width >= wanted {
                break;
            }
        }
        let start = text.line_to_char(line);
        (len > 0).then_some((start, start + len, None))
    });
    cx.apply(&Transaction::change(&text, changes));
    cx.exit_select_mode();
}

fn join(cx: &mut Context, select_spaces: bool) {
    let text = cx.text();
    let slice = text.slice(..);
    let last = last_line(slice);
    let mut changes = Vec::new();
    for range in cx.selection().iter() {
        let (first, end) = range.line_range(slice);
        for line in first..end.max(first + 1).min(last) {
            let start = line_end_char_index(&slice, line);
            let next = text.line_to_char(line + 1);
            let next = movement::skip_while(slice, next, |c| matches!(c, ' ' | '\t')).unwrap_or(next);
            // A blank line adds no space.
            let blank = next == line_end_char_index(&slice, line + 1);
            changes.push((start, next, (!blank).then(|| Tendril::from(" "))));
        }
    }
    if changes.is_empty() {
        return;
    }
    changes.sort_unstable_by_key(|(from, ..)| *from);
    changes.dedup();
    let (mut offset, mut spaces) = (0, Ranges::new());
    for (from, to, space) in &changes {
        if space.is_some() {
            spaces.push(Range::point(from - offset));
        }
        offset += to - from - usize::from(space.is_some());
    }
    let transaction = Transaction::change(&text, changes.into_iter());
    cx.apply(&if select_spaces && !spaces.is_empty() {
        transaction.with_selection(Selection::new(spaces, 0))
    } else {
        transaction
    });
}

pub fn join_selections(cx: &mut Context) {
    join(cx, false);
}

pub fn join_selections_space(cx: &mut Context) {
    join(cx, true);
}

pub fn align_selections(cx: &mut Context) {
    let text = cx.text();
    let slice = text.slice(..);
    let selection = cx.selection().clone();
    // Per range: its line, the how-manieth there, and the column of its head.
    let mut places: Vec<(usize, usize, usize)> = Vec::new();
    for range in selection.iter() {
        let line = text.char_to_line(range.head);
        if line != text.char_to_line(range.anchor) {
            return cx.fail("align cannot work with multi line selections");
        }
        let index = places.last().filter(|(last, ..)| *last == line).map_or(0, |(_, index, _)| index + 1);
        places.push((line, index, column(slice, range.head)));
    }
    let columns = places.iter().map(|(_, index, _)| index + 1).max().unwrap_or(0);
    let mut added = vec![0; places.len()];
    for index in 0..columns {
        // What was added before in the line moves this one too.
        let moved = |i: usize, added: &[usize]| -> usize {
            let line = places[i].0;
            places.iter().zip(added).take(i).filter(|(place, _)| place.0 == line).map(|(_, n)| n).sum()
        };
        let here: Vec<_> = (0..places.len()).filter(|i| places[*i].1 == index).collect();
        let to = here.iter().map(|i| places[*i].2 + moved(*i, &added)).max().unwrap_or(0);
        for i in here {
            added[i] = to - places[i].2 - moved(i, &added);
        }
    }
    let changes = selection.iter().zip(added);
    let changes = changes.map(|(range, added)| (range.from(), range.from(), Some(" ".repeat(added).into())));
    cx.apply(&Transaction::change(&text, changes));
    cx.exit_select_mode();
}

fn rotate_contents(cx: &mut Context, forward: bool) {
    let selection = cx.selection().clone();
    let mut contents = cx.fragments();
    let len = contents.len();
    let by = cx.count().min(len);
    if forward {
        contents.rotate_right(by);
    } else {
        contents.rotate_left(by);
    }
    let primary = (selection.primary_index() + if forward { by } else { len - by }) % len;
    let contents = selection.iter().zip(contents);
    let changes = contents.map(|(range, content)| (range.from(), range.to(), Some(content.into())));
    let transaction = Transaction::change(&cx.text(), changes);
    cx.select(Selection::new(selection.ranges().into(), primary));
    cx.apply(&transaction);
}

pub fn rotate_contents_forward(cx: &mut Context) {
    rotate_contents(cx, true);
}

pub fn rotate_contents_backward(cx: &mut Context) {
    rotate_contents(cx, false);
}

/// Puts the contents of the selections in order.
pub fn sort_contents(cx: &mut Context, reverse: bool, any_case: bool) {
    let mut contents = cx.fragments();
    contents.sort_by_key(|content| if any_case { content.to_lowercase() } else { content.clone() });
    if reverse {
        contents.reverse();
    }
    let contents = cx.selection().clone().into_iter().zip(contents).collect::<Vec<_>>();
    let changes = contents.into_iter().map(|(range, new)| (range.from(), range.to(), Some(new.into())));
    cx.apply(&Transaction::change(&cx.text(), changes));
}

fn add_newline(cx: &mut Context, below: bool) {
    let (text, new) = (cx.text(), "\n".repeat(cx.count()));
    let selection = cx.selection().clone();
    let changes = selection.iter().map(|range| {
        let (start, end) = line_bounds(text.slice(..), range);
        let at = if below { end } else { start };
        (at, at, Some(new.as_str().into()))
    });
    let changes: Vec<_> = changes.collect();
    cx.apply(&Transaction::change(&text, changes.into_iter()));
}

pub fn add_newline_above(cx: &mut Context) {
    add_newline(cx, false);
}

pub fn add_newline_below(cx: &mut Context) {
    add_newline(cx, true);
}

pub fn toggle_comments(cx: &mut Context) {
    comments(cx, true);
}

pub fn toggle_block_comments(cx: &mut Context) {
    comments(cx, false);
}

/// Markdown has only HTML's comments, so each line gets one.
fn comments(cx: &mut Context, by_lines: bool) {
    let tokens = [BlockCommentToken { start: "<!--".into(), end: "-->".into() }];
    let text = cx.text();
    let slice = text.slice(..);
    let toggle = |selection: &Selection, only_if_commented: bool| {
        let (commented, changes) = comment::find_block_comments(&tokens, slice, selection);
        (commented || !only_if_commented)
            .then(|| comment::create_block_comment_transaction(&text, selection, commented, changes).0)
    };
    let transaction = if by_lines {
        let lines = comment::split_lines_of_selection(slice, cx.selection());
        toggle(&lines, true).or_else(|| toggle(cx.selection(), true)).or_else(|| toggle(&lines, false))
    } else {
        toggle(cx.selection(), false)
    };
    if let Some(transaction) = transaction {
        cx.apply(&transaction);
    }
    cx.exit_select_mode();
}

fn increment_by(cx: &mut Context, sign: i64) {
    let mut amount = sign * cx.count() as i64;
    // With the register `#`, each selection gets one more.
    let more = if cx.register == Some('#') { sign } else { 0 };
    let (text, selection) = (cx.text(), cx.selection().clone());
    let (mut changes, mut ranges, mut offset) = (Vec::new(), Ranges::new(), 0isize);
    for range in selection.iter() {
        let old = range.fragment(text.slice(..));
        let new = increment::integer(&old, amount).or_else(|| increment::date_time(&old, amount));
        amount += more;
        let from = range.from().saturating_add_signed(offset);
        let len = new.as_ref().map_or(range.len(), |new| new.chars().count());
        offset += len as isize - range.len() as isize;
        ranges.push(Range::new(from, from + len));
        if let Some(new) = new {
            changes.push((range.from(), range.to(), Some(new.into())));
        }
    }
    if !changes.is_empty() {
        let transaction = Transaction::change(&text, changes.into_iter());
        cx.apply(&transaction.with_selection(Selection::new(ranges, selection.primary_index())));
        cx.exit_select_mode();
    }
}

pub fn increment(cx: &mut Context) {
    increment_by(cx, 1);
}

pub fn decrement(cx: &mut Context) {
    increment_by(cx, -1);
}

fn delete(cx: &mut Context, yank: bool, change: bool) {
    let text = cx.text();
    let slice = text.slice(..);
    let whole_lines = cx.selection().iter().all(|range| {
        range.slice(slice).len_lines() >= 2 && line_bounds(slice, range) == (range.from(), range.to())
    });
    if yank && cx.register != Some('_') {
        let values = cx.fragments();
        if !cx.write(cx.register.unwrap_or('"'), values) {
            return;
        }
    }
    if change {
        // To be undone with what is typed then.
        cx.doc.begin_group();
    }
    let delete = Transaction::delete_by_selection(&text, cx.selection(), |range| (range.from(), range.to()));
    cx.apply(&delete);
    match (change, whole_lines) {
        (false, _) => cx.exit_select_mode(),
        (true, true) => {
            cx.count = None;
            open_above(cx);
        }
        (true, false) => cx.enter_insert_mode(),
    }
}

pub fn delete_selection(cx: &mut Context) {
    delete(cx, true, false);
}

pub fn delete_selection_noyank(cx: &mut Context) {
    delete(cx, false, false);
}

pub fn change_selection(cx: &mut Context) {
    delete(cx, true, true);
}

pub fn change_selection_noyank(cx: &mut Context) {
    delete(cx, false, true);
}
