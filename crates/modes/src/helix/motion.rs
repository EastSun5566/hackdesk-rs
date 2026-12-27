// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of
// the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
//! Moving, and scrolling. See `commands.rs` for where this comes from.

use super::commands::*;
use super::registers::shared;
use super::{JUMPS, Rows};
use helix_core::line_ending::line_end_char_index;
use helix_core::movement::{self, Direction, Movement};
use helix_core::text_annotations::TextAnnotations;
use helix_core::textobject::{self, TextObject};
use helix_core::{Range, RopeSlice, Selection, graphemes, match_brackets, search};
use helix_stdx::rope::RopeSliceExt;

fn horizontally(cx: &mut Context, direction: Direction) {
    let (text, count, movement) = (cx.text(), cx.count(), cx.movement());
    let format = Default::default();
    cx.each(|range| {
        let notes = &mut TextAnnotations::default();
        movement::move_horizontally(text.slice(..), range, direction, count, movement, &format, notes)
    });
}

pub fn left(cx: &mut Context) {
    horizontally(cx, Direction::Backward);
}

pub fn right(cx: &mut Context) {
    horizontally(cx, Direction::Forward);
}

/// Moves by lines of the text.
fn by_lines(cx: &mut Context, direction: Direction) {
    let (text, count, movement) = (cx.text(), cx.count(), cx.movement());
    let format = Default::default();
    cx.each(|range| {
        let notes = &mut TextAnnotations::default();
        movement::move_vertically(text.slice(..), range, direction, count, movement, &format, notes)
    });
}

pub fn line_up(cx: &mut Context) {
    by_lines(cx, Direction::Backward);
}

pub fn line_down(cx: &mut Context) {
    by_lines(cx, Direction::Forward);
}

/// Moves by rows of the screen.
fn by_rows(cx: &mut Context, by: isize) {
    let helix = &mut *cx.helix;
    let begun = helix.rows.take().filter(|rows| rows.to == helix.selection);
    let Rows { from, rows, .. } = begun.unwrap_or_else(|| Rows {
        from: helix.selection.iter().map(|range| helix.cursor_of(range)).collect(),
        rows: 0,
        to: helix.selection.clone(),
    });
    let mut rows = rows + by;
    let last = from[cx.helix.selection.primary_index()];
    let end = cx.screen.move_rows(cx.doc, last, rows);
    // The rows beyond the note do not count.
    if cx.screen.move_rows(cx.doc, last, rows - rows.signum()) == end {
        let (mut few, mut many) = (0, rows.abs());
        while few < many {
            let middle = (few + many) / 2;
            if cx.screen.move_rows(cx.doc, last, middle * rows.signum()) == end {
                many = middle;
            } else {
                few = middle + 1;
            }
        }
        rows = few * rows.signum();
    }
    let text = cx.text();
    let places: Vec<_> =
        from.iter().map(|at| text.byte_to_char(cx.screen.move_rows(cx.doc, *at, rows))).collect();
    let mut places = places.into_iter();
    let extend = cx.extends();
    // Cursors that meet become one, and then none has to keep its column.
    cx.each(|range| match places.next() {
        Some(place) => range.put_cursor(text.slice(..), place, extend),
        None => range,
    });
    if cx.selection().len() == from.len() {
        cx.helix.rows = Some(Rows { from, rows, to: cx.selection().clone() });
    }
}

pub fn row_up(cx: &mut Context) {
    by_rows(cx, -(cx.count() as isize));
}

pub fn row_down(cx: &mut Context) {
    by_rows(cx, cx.count() as isize);
}

fn by_pages(cx: &mut Context, pages: f32) {
    let (text, extend, movement) = (cx.text(), cx.extends(), cx.movement());
    let slice = text.slice(..);
    let primary = cx.selection().primary();
    let at = cx.helix.cursor_of(&primary);
    let to = text.byte_to_char(cx.screen.move_page(cx.doc, at, pages));
    let (line, was) = (text.char_to_line(to), primary.cursor_line(slice));
    let direction = if line < was { Direction::Backward } else { Direction::Forward };
    let format = Default::default();
    cx.each(|range| {
        if range == primary {
            return range.put_cursor(slice, to, extend);
        }
        let notes = &mut TextAnnotations::default();
        movement::move_vertically(slice, range, direction, line.abs_diff(was), movement, &format, notes)
    });
}

pub fn page_up(cx: &mut Context) {
    by_pages(cx, -1.);
}

pub fn page_down(cx: &mut Context) {
    by_pages(cx, 1.);
}

pub fn half_page_up(cx: &mut Context) {
    by_pages(cx, -0.5);
}

pub fn half_page_down(cx: &mut Context) {
    by_pages(cx, 0.5);
}

/// Puts each cursor where `place` says.
fn to_places(cx: &mut Context, place: impl Fn(RopeSlice, &Range) -> usize) {
    let (text, extend) = (cx.text(), cx.extends());
    cx.each(|range| range.put_cursor(text.slice(..), place(text.slice(..), &range), extend));
}

pub fn goto_line_start(cx: &mut Context) {
    to_places(cx, |text, range| text.line_to_char(range.cursor_line(text)));
}

pub fn goto_line_end(cx: &mut Context) {
    to_places(cx, |text, range| {
        let line = range.cursor_line(text);
        let end = line_end_char_index(&text, line);
        graphemes::prev_grapheme_boundary(text, end).max(text.line_to_char(line))
    });
}

pub fn goto_line_end_newline(cx: &mut Context) {
    to_places(cx, |text, range| line_end_char_index(&text, range.cursor_line(text)));
}

pub fn goto_first_nonwhitespace(cx: &mut Context) {
    to_places(cx, |text, range| {
        let line = range.cursor_line(text);
        let first = text.line(line).first_non_whitespace_char();
        first.map_or(range.cursor(text), |at| text.line_to_char(line) + at)
    });
}

fn to_line(cx: &mut Context, line: usize) {
    cx.push_jump();
    to_places(cx, |text, _| text.line_to_char(line.min(last_line(text))));
}

pub fn last_line(text: RopeSlice) -> usize {
    // There is always a line feed at the end.
    text.len_lines().saturating_sub(2)
}

pub fn goto_file_start(cx: &mut Context) {
    to_line(cx, cx.count() - 1);
}

pub fn goto_line(cx: &mut Context) {
    if cx.count.is_some() {
        to_line(cx, cx.count() - 1);
    }
}

pub fn goto_last_line(cx: &mut Context) {
    to_line(cx, usize::MAX);
}

pub fn goto_column(cx: &mut Context) {
    let count = cx.count();
    cx.push_jump();
    to_places(cx, |text, range| {
        let line = range.cursor_line(text);
        let place = graphemes::nth_next_grapheme_boundary(text, text.line_to_char(line), count - 1);
        place.min(line_end_char_index(&text, line))
    });
}

fn goto_window(cx: &mut Context, part: f32) {
    let place = cx.text().byte_to_char(cx.screen.row_at(part).min(cx.doc.text.len()));
    to_places(cx, |_, _| place);
}

pub fn goto_window_top(cx: &mut Context) {
    goto_window(cx, 0.);
}

pub fn goto_window_center(cx: &mut Context) {
    goto_window(cx, 0.5);
}

pub fn goto_window_bottom(cx: &mut Context) {
    goto_window(cx, 1.);
}

pub fn goto_last_modification(cx: &mut Context) {
    if let Some(place) = cx.helix.last_change {
        cx.push_jump();
        to_places(cx, |_, _| place);
    }
}

pub fn match_brackets(cx: &mut Context) {
    to_places(cx, |text, range| {
        let at = range.cursor(text);
        match_brackets::find_matching_bracket_plaintext(text, at).unwrap_or(at)
    });
}

fn by_words(cx: &mut Context, word: fn(RopeSlice, Range, usize) -> Range) {
    let (text, count, extend) = (cx.text(), cx.count(), cx.extends());
    let text = text.slice(..);
    cx.each(|range| {
        let moved = word(text, range, count);
        if extend { range.put_cursor(text, moved.cursor(text), true) } else { moved }
    });
}

pub fn next_word_start(cx: &mut Context) {
    by_words(cx, movement::move_next_word_start);
}

pub fn prev_word_start(cx: &mut Context) {
    by_words(cx, movement::move_prev_word_start);
}

pub fn next_word_end(cx: &mut Context) {
    by_words(cx, movement::move_next_word_end);
}

pub fn next_long_word_start(cx: &mut Context) {
    by_words(cx, movement::move_next_long_word_start);
}

pub fn prev_long_word_start(cx: &mut Context) {
    by_words(cx, movement::move_prev_long_word_start);
}

pub fn next_long_word_end(cx: &mut Context) {
    by_words(cx, movement::move_next_long_word_end);
}

fn find_char(cx: &mut Context, forward: bool, inclusive: bool) {
    cx.helix.next = Some(Next::Find { forward, inclusive, count: cx.count() });
}

pub fn find_till_char(cx: &mut Context) {
    find_char(cx, true, false);
}

pub fn find_next_char(cx: &mut Context) {
    find_char(cx, true, true);
}

pub fn till_prev_char(cx: &mut Context) {
    find_char(cx, false, false);
}

pub fn find_prev_char(cx: &mut Context) {
    find_char(cx, false, true);
}

pub fn goto_prev_paragraph(cx: &mut Context) {
    cx.do_motion(Motion::Paragraph { forward: false, extend: cx.extends(), count: cx.count() });
}

pub fn goto_next_paragraph(cx: &mut Context) {
    cx.do_motion(Motion::Paragraph { forward: true, extend: cx.extends(), count: cx.count() });
}

pub fn select_textobject_around(cx: &mut Context) {
    cx.helix.next = Some(Next::TextObject { kind: TextObject::Around, count: cx.count() });
}

pub fn select_textobject_inner(cx: &mut Context) {
    cx.helix.next = Some(Next::TextObject { kind: TextObject::Inside, count: cx.count() });
}

pub fn repeat_last_motion(cx: &mut Context) {
    let motion = shared(|shared| shared.last_motion.clone());
    if let Some(motion) = motion {
        (0..cx.count()).for_each(|_| cx.do_motion(motion.clone()));
    }
}

impl Context<'_> {
    pub fn do_motion(&mut self, motion: Motion) {
        let text = self.text();
        let text = text.slice(..);
        match motion {
            Motion::Find { character, forward, inclusive, extend, count } => self.each(|range| {
                let found = if character == '\n' {
                    find_line_end(text, &range, forward, inclusive, count)
                } else {
                    find_in_text(text, &range, character, forward, inclusive, count)
                };
                let from = if extend { range } else { Range::point(range.cursor(text)) };
                found.map_or(range, |place| from.put_cursor(text, place, true))
            }),
            Motion::Paragraph { forward, extend, count } => {
                let movement = if extend { Movement::Extend } else { Movement::Move };
                let by = if forward { movement::move_next_paragraph } else { movement::move_prev_paragraph };
                self.each(|range| by(text, range, count, movement));
            }
            Motion::TextObject { name, kind, count } => self.each(|range| match name {
                'w' | 'W' => textobject::textobject_word(text, range, kind, count, name == 'W'),
                'p' => textobject::textobject_paragraph(text, range, kind, count),
                'm' => textobject::textobject_pair_surround_closest(None, text, range, kind, count),
                name if !name.is_ascii_alphanumeric() => {
                    textobject::textobject_pair_surround(None, text, range, kind, name, count)
                }
                _ => range,
            }),
        }
        shared(|shared| shared.last_motion = Some(motion));
    }
}

fn find_in_text(
    text: RopeSlice,
    range: &Range,
    character: char,
    forward: bool,
    inclusive: bool,
    count: usize,
) -> Option<usize> {
    let cursor = range.cursor(text);
    let after = graphemes::next_grapheme_boundary(text, cursor);
    // `t` skips the character next to the cursor, so that it can be repeated.
    let (from, direction) = match (inclusive, forward) {
        (true, true) => (after, Direction::Forward),
        (true, false) => (cursor, Direction::Backward),
        (false, true) => (after + 1, Direction::Forward),
        (false, false) => (cursor.saturating_sub(1), Direction::Backward),
    };
    let found = search::find_nth_char(count, text, character, from, direction)?;
    Some(match (inclusive, forward) {
        (true, _) => found,
        (false, true) => found - 1,
        (false, false) => found + 1,
    })
}

fn find_line_end(
    text: RopeSlice,
    range: &Range,
    forward: bool,
    inclusive: bool,
    count: usize,
) -> Option<usize> {
    let cursor = range.cursor(text);
    let line = range.cursor_line(text);
    if forward {
        let end = line_end_char_index(&text, line);
        let after = graphemes::next_grapheme_boundary(text, cursor);
        let at_edge = end == cursor || (!inclusive && end == after);
        let line = line + count - 1 + usize::from(at_edge);
        (line < text.len_lines() - 1)
            .then(|| line_end_char_index(&text, line).saturating_sub(usize::from(!inclusive)))
    } else if inclusive {
        Some(line_end_char_index(&text, line.checked_sub(count)?))
    } else {
        let at_edge = text.line_to_char(line) == cursor;
        let line = (line + 1).checked_sub(count + usize::from(at_edge))?;
        (line > 0).then(|| text.line_to_char(line))
    }
}

// The view.

pub fn align_view_center(cx: &mut Context) {
    cx.screen.scroll_to_cursor(0.5);
}

pub fn align_view_top(cx: &mut Context) {
    cx.screen.scroll_to_cursor(0.);
}

pub fn align_view_bottom(cx: &mut Context) {
    cx.screen.scroll_to_cursor(1.);
}

pub fn scroll_up(cx: &mut Context) {
    cx.screen.scroll_rows(-(cx.count() as isize));
}

pub fn scroll_down(cx: &mut Context) {
    cx.screen.scroll_rows(cx.count() as isize);
}

impl Context<'_> {
    pub fn push_jump(&mut self) {
        self.push_jump_to(self.selection().clone());
    }

    pub fn push_jump_to(&mut self, selection: Selection) {
        let helix = &mut *self.helix;
        helix.jumps.truncate(helix.jump);
        if helix.jumps.last() != Some(&selection) {
            helix.jumps.push(selection);
            if helix.jumps.len() > JUMPS {
                helix.jumps.remove(0);
            }
        }
        helix.jump = helix.jumps.len();
    }
}

pub fn jump_forward(cx: &mut Context) {
    let to = cx.helix.jump + cx.count();
    if let Some(selection) = cx.helix.jumps.get(to).cloned() {
        cx.helix.jump = to;
        cx.select(selection);
    }
}

pub fn jump_backward(cx: &mut Context) {
    if cx.helix.jump == cx.helix.jumps.len() {
        // To come back here.
        cx.push_jump();
        cx.helix.jump -= 1;
    }
    let Some(to) = cx.helix.jump.checked_sub(cx.count()) else { return };
    cx.helix.jump = to;
    cx.select(cx.helix.jumps[to].clone());
}

pub fn save_selection(cx: &mut Context) {
    cx.push_jump();
    cx.say("Selection saved to jumplist");
}
