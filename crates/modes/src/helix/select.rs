// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of
// the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
//! Selecting and searching. See `commands.rs` for where this comes from.

use super::State;
use super::commands::*;
use super::motion::last_line;
use super::prompt::{Ask, Prompt};
use super::registers::shared;
use helix_core::line_ending::line_end_char_index;
use helix_core::movement::{self, Direction};
use helix_core::{Range, RopeSlice, Selection, chars::char_is_word, graphemes, selection};
use helix_stdx::rope::{self, RopeSliceExt};
use std::borrow::Cow;

pub fn normal_mode(cx: &mut Context) {
    if cx.helix.state == State::Insert {
        cx.leave_insert_mode();
    }
    cx.helix.state = State::Normal;
}

pub fn select_mode(cx: &mut Context) {
    cx.helix.state = State::Select;
}

pub fn select_all(cx: &mut Context) {
    cx.select(Selection::single(0, cx.helix.len()));
}

pub fn collapse_selection(cx: &mut Context) {
    let text = cx.text();
    cx.each(|range| Range::point(range.cursor(text.slice(..))));
}

pub fn flip_selections(cx: &mut Context) {
    cx.each(|range| range.flip());
}

pub fn ensure_selections_forward(cx: &mut Context) {
    cx.each(|range| range.with_direction(Direction::Forward));
}

pub fn keep_primary_selection(cx: &mut Context) {
    cx.select(cx.selection().primary().into());
}

pub fn remove_primary_selection(cx: &mut Context) {
    let selection = cx.selection().clone();
    if selection.len() == 1 {
        return cx.fail("no selections remaining");
    }
    let index = selection.primary_index();
    cx.select(selection.remove(index));
}

pub fn merge_selections(cx: &mut Context) {
    cx.select(cx.selection().clone().merge_ranges());
}

pub fn merge_consecutive_selections(cx: &mut Context) {
    cx.select(cx.selection().clone().merge_consecutive_ranges());
}

pub fn split_selection_on_newline(cx: &mut Context) {
    cx.select(selection::split_on_newline(cx.text().slice(..), cx.selection()));
}

fn rotate_selections(cx: &mut Context, by: usize) {
    let mut selection = cx.selection().clone();
    selection.set_primary_index((selection.primary_index() + by) % selection.len());
    cx.select(selection);
}

pub fn rotate_selections_forward(cx: &mut Context) {
    rotate_selections(cx, cx.count());
}

pub fn rotate_selections_backward(cx: &mut Context) {
    let len = cx.selection().len();
    rotate_selections(cx, len - cx.count() % len);
}

/// The first and the last line of a range, as offsets: the start of one, and the end of the other.
pub fn line_bounds(text: RopeSlice, range: &Range) -> (usize, usize) {
    let (first, last) = range.line_range(text);
    (text.line_to_char(first), text.line_to_char((last + 1).min(text.len_lines())))
}

pub fn extend_line_below(cx: &mut Context) {
    let (text, count) = (cx.text(), cx.count());
    let text = text.slice(..);
    cx.each(|range| {
        let (start, end) = line_bounds(text, &range);
        let whole = range.from() == start && range.to() == end;
        let last = range.line_range(text).1 + count + usize::from(whole);
        Range::new(start, text.line_to_char(last.min(text.len_lines())))
    });
}

pub fn extend_to_line_bounds(cx: &mut Context) {
    let text = cx.text();
    cx.each(|range| {
        let (start, end) = line_bounds(text.slice(..), &range);
        Range::new(start, end).with_direction(range.direction())
    });
}

pub fn shrink_to_line_bounds(cx: &mut Context) {
    let text = cx.text();
    let text = text.slice(..);
    cx.each(|range| {
        let (first, last) = range.line_range(text);
        if first == last {
            return range;
        }
        let (mut start, mut end) = line_bounds(text, &range);
        if start != range.from() {
            start = text.line_to_char((first + 1).min(text.len_lines()));
        }
        if end != range.to() {
            end = text.line_to_char(last);
        }
        Range::new(start, end).with_direction(range.direction())
    });
}

pub fn trim_selections(cx: &mut Context) {
    let text = cx.text();
    let text = text.slice(..);
    let trimmed = cx.selection().iter().filter_map(|range| {
        if range.slice(text).chars().all(char::is_whitespace) {
            return None;
        }
        let space = |c: char| c.is_whitespace();
        let start = movement::skip_while(text, range.from(), space).unwrap_or(range.from());
        let end = movement::backwards_skip_while(text, range.to(), space).unwrap_or(range.to());
        Some(Range::new(start, end).with_direction(range.direction()))
    });
    let ranges: Ranges = trimmed.collect();
    if ranges.is_empty() {
        collapse_selection(cx);
        return keep_primary_selection(cx);
    }
    let primary = cx.selection().primary();
    let index = ranges.iter().position(|range| range.overlaps(&primary)).unwrap_or(ranges.len() - 1);
    cx.select(Selection::new(ranges, index));
}

/// The column that a character is drawn at.
pub fn column(text: RopeSlice, at: usize) -> usize {
    let line = text.slice(text.line_to_char(text.char_to_line(at))..at);
    line.graphemes().fold(0, |column, grapheme| column + width(grapheme, column))
}

fn width(grapheme: RopeSlice, column: usize) -> usize {
    let grapheme = Cow::from(grapheme);
    if grapheme == "\t" { TAB_WIDTH - column % TAB_WIDTH } else { graphemes::grapheme_width(&grapheme) }
}

/// The character at a column of a line. `None` if the line is shorter.
pub fn at_column(text: RopeSlice, line: usize, wanted: usize) -> Option<usize> {
    let (mut at, mut column) = (text.line_to_char(line), 0);
    let end = line_end_char_index(&text, line);
    for grapheme in text.slice(at..end).graphemes() {
        if column >= wanted {
            break;
        }
        column += width(grapheme, column);
        at += grapheme.len_chars();
    }
    (column == wanted).then_some(at)
}

fn copy_selection_on_line(cx: &mut Context, direction: Direction) {
    let (text, count) = (cx.text(), cx.count());
    let text = text.slice(..);
    let selection = cx.selection().clone();
    let mut ranges = Ranges::from_slice(selection.ranges());
    let mut primary = 0;
    for range in selection.iter() {
        let is_primary = *range == selection.primary();
        // Both ends as characters that are in the range.
        let (head, anchor) = if range.anchor < range.head {
            (range.head - 1, range.anchor)
        } else {
            (range.head, range.anchor.saturating_sub(1))
        };
        let (head_line, anchor_line) = (text.char_to_line(head), text.char_to_line(anchor));
        let height = head_line.abs_diff(anchor_line) + 1;
        if is_primary {
            primary = ranges.len();
        }
        ranges.push(*range);
        let mut copies = 0;
        for i in 1.. {
            let to = |line: usize| match direction {
                Direction::Forward => Some(line + i * height).filter(|line| *line <= last_line(text)),
                Direction::Backward => line.checked_sub(i * height),
            };
            let (Some(head_line), Some(anchor_line)) = (to(head_line), to(anchor_line)) else { break };
            // Lines that are too short are skipped.
            let head = at_column(text, head_line, column(text, head));
            let anchor = at_column(text, anchor_line, column(text, anchor));
            if let (Some(head), Some(anchor)) = (head, anchor) {
                if is_primary {
                    primary = ranges.len();
                }
                ranges.push(Range::point(anchor).put_cursor(text, head, true));
                copies += 1;
            }
            if copies == count {
                break;
            }
        }
    }
    cx.select(Selection::new(ranges, primary));
}

pub fn copy_selection_on_next_line(cx: &mut Context) {
    copy_selection_on_line(cx, Direction::Forward);
}

pub fn copy_selection_on_prev_line(cx: &mut Context) {
    copy_selection_on_line(cx, Direction::Backward);
}

// Searching.

fn ask(cx: &mut Context, ask: Ask) {
    let register = cx.register.unwrap_or('/');
    cx.helix.prompt = Some(Prompt::new(ask, register, cx.selection().clone()));
}

pub fn command_mode(cx: &mut Context) {
    ask(cx, Ask::Command);
}

pub fn search(cx: &mut Context) {
    ask(cx, Ask::Search(Direction::Forward));
}

pub fn rsearch(cx: &mut Context) {
    ask(cx, Ask::Search(Direction::Backward));
}

pub fn select_regex(cx: &mut Context) {
    ask(cx, Ask::Select);
}

pub fn split_selection(cx: &mut Context) {
    ask(cx, Ask::Split);
}

pub fn keep_selections(cx: &mut Context) {
    ask(cx, Ask::Keep);
}

pub fn remove_selections(cx: &mut Context) {
    ask(cx, Ask::Remove);
}

/// A pattern without capitals finds them too.
pub fn pattern(text: &str) -> Result<rope::Regex, String> {
    let config = rope::Config::new().case_insensitive(!text.chars().any(char::is_uppercase)).multi_line(true);
    rope::RegexBuilder::new().syntax(config).build(text).map_err(|error| error.to_string())
}

impl Context<'_> {
    pub fn search_for(&mut self, regex: &rope::Regex, direction: Direction, tell: bool) {
        let text = self.text();
        let text = text.slice(..);
        let primary = self.selection().primary();
        let from = match direction {
            Direction::Forward => graphemes::ensure_grapheme_boundary_next(text, primary.to()),
            Direction::Backward => graphemes::ensure_grapheme_boundary_prev(text, primary.from()),
        };
        let from = text.char_to_byte(from);
        let mut found = match direction {
            Direction::Forward => regex.find(text.regex_input_at_bytes(from..)),
            Direction::Backward => regex.find_iter(text.regex_input_at_bytes(..from)).last(),
        };
        if found.is_none() {
            found = match direction {
                Direction::Forward => regex.find(text.regex_input()),
                Direction::Backward => regex.find_iter(text.regex_input_at_bytes(from..)).last(),
            };
            match found {
                _ if !tell => {}
                Some(_) => self.say("Wrapped around document"),
                None => self.fail("No more matches"),
            }
        }
        let Some(found) = found else { return };
        let (start, end) = (text.byte_to_char(found.start()), text.byte_to_char(found.end()));
        if end == 0 {
            return;
        }
        let range = Range::new(start, end).with_direction(primary.direction());
        let selection = self.selection().clone();
        self.select(if self.extends() {
            selection.push(range)
        } else {
            let index = selection.primary_index();
            selection.replace(index, range)
        });
    }
}

fn search_again(cx: &mut Context, direction: Direction) {
    let register = cx.register.unwrap_or_else(|| shared(|shared| shared.searched));
    let Some(searched) = cx.read(register).into_iter().next() else { return };
    match pattern(&searched) {
        Ok(regex) => (0..cx.count()).for_each(|_| cx.search_for(&regex, direction, true)),
        Err(_) => cx.fail(format!("Invalid regex: {searched}")),
    }
}

pub fn search_next(cx: &mut Context) {
    search_again(cx, Direction::Forward);
}

pub fn search_prev(cx: &mut Context) {
    search_again(cx, Direction::Backward);
}

fn search_selected(cx: &mut Context, words: bool) {
    let text = cx.text();
    let text = text.slice(..);
    let is_word = |at: Option<usize>| at.and_then(|at| text.get_char(at)).is_some_and(char_is_word);
    let mut patterns: Vec<String> = Vec::new();
    for range in cx.selection().iter() {
        let (from, to) = (range.from(), range.to());
        let begins = words && is_word(Some(from)) && !is_word(from.checked_sub(1));
        let ends = words && is_word(to.checked_sub(1)) && !is_word(Some(to));
        let bound = |is: bool| if is { "\\b" } else { "" };
        let pattern = format!("{}{}{}", bound(begins), regex::escape(&range.fragment(text)), bound(ends));
        if !patterns.contains(&pattern) {
            patterns.push(pattern);
        }
    }
    let (register, pattern) = (cx.register.unwrap_or('/'), patterns.join("|"));
    let message = format!("register '{register}' set to '{pattern}'");
    if cx.push(register, pattern) {
        shared(|shared| shared.searched = register);
        cx.say(message);
    }
}

pub fn search_selection(cx: &mut Context) {
    search_selected(cx, false);
}

pub fn search_selection_words(cx: &mut Context) {
    search_selected(cx, true);
}
