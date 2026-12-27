//! Places in a text that modes move to: lines, words, paragraphs, brackets. Offsets are UTF-8 bytes
//! on grapheme boundaries. An offset of a character is where it starts.

use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// The offset of the character before `at`.
pub fn before(text: &str, at: usize) -> usize {
    text[..at].grapheme_indices(true).next_back().map_or(0, |(i, _)| i)
}

/// The offset after the character at `at`.
pub fn after(text: &str, at: usize) -> usize {
    text[at..].graphemes(true).next().map_or(at, |g| at + g.len())
}

pub fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

/// Where the line's text ends, before its line break.
pub fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |i| at + i)
}

/// The last character of the line, or its start if it is empty. Block cursors stop there.
pub fn line_last(text: &str, at: usize) -> usize {
    let (start, end) = (line_start(text, at), line_end(text, at));
    if start == end { start } else { before(text, end) }
}

pub fn first_nonblank(text: &str, at: usize) -> usize {
    let (start, end) = (line_start(text, at), line_end(text, at));
    let line = &text[start..end];
    match line.find(|c: char| !c.is_whitespace()) {
        Some(i) => start + i,
        None => line_last(text, at),
    }
}

/// The start of the line `lines` below (or above) that of `at`, as far as there are lines.
pub fn line_step(text: &str, at: usize, lines: isize) -> usize {
    let mut start = line_start(text, at);
    for _ in 0..lines.unsigned_abs() {
        let next = match lines > 0 {
            true => Some(line_end(text, start) + 1).filter(|next| *next <= text.len()),
            false => start.checked_sub(1).map(|end| line_start(text, end)),
        };
        let Some(next) = next else { break };
        start = next;
    }
    start
}

/// The start of line `number`, counted from 1, or of the last line.
pub fn line(text: &str, number: usize) -> usize {
    line_step(text, 0, number.saturating_sub(1) as isize)
}

/// How many characters are before `at` in its line.
pub fn column(text: &str, at: usize) -> usize {
    text[line_start(text, at)..at].graphemes(true).count()
}

/// The character `column` of the line of `at`, or its last one.
pub fn at_column(text: &str, at: usize, column: usize) -> usize {
    let start = line_start(text, at);
    let line = &text[start..line_end(text, at)];
    line.grapheme_indices(true).nth(column).map_or(line_last(text, at), |(i, _)| start + i)
}

pub fn is_empty_line(text: &str, at: usize) -> bool {
    line_start(text, at) == at && line_end(text, at) == at
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Blank,
    Word,
    Other,
}

/// What the character at `at` is to words. With `big`, words are parted by spaces only.
fn class(text: &str, at: usize, big: bool) -> Class {
    match text[at..].chars().next() {
        None => Class::Blank,
        Some(c) if c.is_whitespace() => Class::Blank,
        Some(c) if big || c.is_alphanumeric() || c == '_' => Class::Word,
        Some(_) => Class::Other,
    }
}

/// The start of the next word. An empty line is a word too.
pub fn next_word(text: &str, at: usize, big: bool) -> usize {
    let (mut to, here) = (at, class(text, at, big));
    while to < text.len() && here != Class::Blank && class(text, to, big) == here {
        to = after(text, to);
    }
    while to < text.len() && class(text, to, big) == Class::Blank && (to == at || !is_empty_line(text, to)) {
        to = after(text, to);
    }
    to
}

/// The last character of this word, or of the next one if `at` is there already.
pub fn word_end(text: &str, at: usize, big: bool) -> usize {
    let mut to = after(text, at);
    while to < text.len() && class(text, to, big) == Class::Blank {
        to = after(text, to);
    }
    if to >= text.len() {
        return before(text, text.len()).max(at);
    }
    let here = class(text, to, big);
    loop {
        let next = after(text, to);
        if next >= text.len() || class(text, next, big) != here {
            return to;
        }
        to = next;
    }
}

/// The start of this word, or of the one before if `at` is there already.
pub fn previous_word(text: &str, at: usize, big: bool) -> usize {
    let mut to = before(text, at);
    while to > 0 && class(text, to, big) == Class::Blank && !is_empty_line(text, to) {
        to = before(text, to);
    }
    let here = class(text, to, big);
    while to > 0 && here != Class::Blank && class(text, before(text, to), big) == here {
        to = before(text, to);
    }
    to
}

/// The last character of the word before.
pub fn previous_word_end(text: &str, at: usize, big: bool) -> usize {
    let (mut to, here) = (at, class(text, at, big));
    while to > 0 && here != Class::Blank && class(text, to, big) == here {
        to = before(text, to);
    }
    while to > 0 && class(text, to, big) == Class::Blank && (to == at || !is_empty_line(text, to)) {
        to = before(text, to);
    }
    to
}

/// The empty line after (or before) the paragraph at `at`, or the end (start) of the text.
pub fn paragraph(text: &str, at: usize, forward: bool) -> usize {
    let mut line = line_start(text, at);
    let mut left_blank = !is_empty_line(text, line);
    loop {
        let next = line_step(text, line, if forward { 1 } else { -1 });
        if next == line {
            return if forward { text.len() } else { 0 };
        }
        line = next;
        if !is_empty_line(text, line) {
            left_blank = true;
        } else if left_blank {
            return line;
        }
    }
}

/// Where a sentence starts in `text`: after `.`, `!` or `?` and a space, and at paragraphs.
fn sentence_starts(text: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let (mut ended, mut line_break) = (true, false);
    for (i, c) in text.char_indices() {
        if c == '\n' && line_break {
            starts.push(i);
            ended = true;
        } else if !c.is_whitespace() {
            if ended {
                starts.push(i);
            }
            ended = false;
        }
        let closes = matches!(c, ')' | ']' | '"' | '\'') && ended;
        let next_is_space = text[i + c.len_utf8()..].chars().next().is_none_or(char::is_whitespace);
        if closes || matches!(c, '。' | '！' | '？') || (matches!(c, '.' | '!' | '?') && next_is_space) {
            ended = true;
        }
        line_break = c == '\n';
    }
    starts
}

pub fn sentence(text: &str, at: usize, forward: bool) -> usize {
    let starts = sentence_starts(text);
    match forward {
        true => starts.into_iter().find(|start| *start > at).unwrap_or(line_last(text, text.len())),
        false => starts.into_iter().rev().find(|start| *start < at).unwrap_or(0),
    }
}

/// The `count`th `wanted` after (or before) `at` in its line.
pub fn find_in_line(text: &str, at: usize, wanted: &str, forward: bool, count: usize) -> Option<usize> {
    match forward {
        true => {
            let from = after(text, at).min(line_end(text, at));
            let rest = &text[from..line_end(text, at)];
            rest.grapheme_indices(true).filter(|(_, g)| *g == wanted).nth(count - 1).map(|(i, _)| from + i)
        }
        false => {
            let start = line_start(text, at);
            let rest = &text[start..at];
            rest.grapheme_indices(true)
                .rev()
                .filter(|(_, g)| *g == wanted)
                .nth(count - 1)
                .map(|(i, _)| start + i)
        }
    }
}

const PAIRS: [(char, char); 4] = [('(', ')'), ('[', ']'), ('{', '}'), ('<', '>')];

/// The bracket that belongs to the one at `at`.
fn partner(text: &str, at: usize) -> Option<usize> {
    let here = text[at..].chars().next()?;
    let (open, close) = PAIRS.into_iter().find(|(open, close)| here == *open || here == *close)?;
    let mut depth = 0;
    let mut step = |c: char, opens: char, closes: char| {
        depth += isize::from(c == opens) - isize::from(c == closes);
        depth == 0
    };
    if here == open {
        text[at..].char_indices().find(|(_, c)| step(*c, open, close)).map(|(i, _)| at + i)
    } else {
        text[..=at].char_indices().rev().find(|(_, c)| step(*c, close, open)).map(|(i, _)| i)
    }
}

/// `%`: the partner of the first bracket at or after `at` in its line.
pub fn matching(text: &str, at: usize) -> Option<usize> {
    let rest = &text[at..line_end(text, at)];
    let bracket = rest.find(|c| "()[]{}".contains(c))?;
    partner(text, at + bracket)
}

/// The brackets around `at`: where each is.
pub fn enclosing(text: &str, at: usize, open: char, close: char) -> Option<(usize, usize)> {
    let here = text[at..].chars().next();
    let start = match here {
        Some(c) if c == open => at,
        _ => {
            let mut depth = 0;
            text[..at]
                .char_indices()
                .rev()
                .find(|(_, c)| {
                    depth += isize::from(*c == open) - isize::from(*c == close);
                    depth > 0
                })?
                .0
        }
    };
    partner(text, start).map(|end| (start, end))
}

/// The text object `name`, as in `iw` or `a(`, around `at`. `true`: it is made of whole lines.
pub fn object(text: &str, at: usize, name: char, inner: bool, count: usize) -> Option<(Range<usize>, bool)> {
    let chars = |range| Some((range, false));
    match name {
        'w' | 'W' => chars(word_object(text, at, name == 'W', inner, count)),
        'p' => Some((paragraph_object(text, at, inner, count), true)),
        's' => {
            let starts = sentence_starts(text);
            let first = starts.iter().rposition(|start| *start <= at)?;
            let end = starts.get(first + count).copied().unwrap_or(text.len());
            let end = if inner { starts[first] + text[starts[first]..end].trim_end().len() } else { end };
            chars(starts[first]..end)
        }
        '"' | '\'' | '`' | '*' | '_' => {
            let (start, end) = (line_start(text, at), line_end(text, at));
            let quotes: Vec<_> = text[start..end].match_indices(name).map(|(i, _)| start + i).collect();
            let pair = quotes.as_chunks::<2>().0.iter().find(|pair| pair[1] >= at)?;
            chars(if inner { pair[0] + 1..pair[1] } else { pair[0]..pair[1] + 1 })
        }
        't' => tag_object(text, at, inner).and_then(chars),
        _ => {
            let (open, close) = match name {
                'b' => ('(', ')'),
                'B' => ('{', '}'),
                _ => PAIRS.into_iter().find(|(open, close)| name == *open || name == *close)?,
            };
            let (mut start, mut end) = enclosing(text, at, open, close)?;
            for _ in 1..count {
                let outer = enclosing(text, start.checked_sub(1).map(|_| before(text, start))?, open, close);
                (start, end) = outer?;
            }
            chars(if inner { start + 1..end } else { start..end + 1 })
        }
    }
}

fn word_object(text: &str, at: usize, big: bool, inner: bool, count: usize) -> Range<usize> {
    let line = line_start(text, at)..line_end(text, at);
    let run_end = |mut to: usize| {
        let here = class(text, to, big);
        while to < line.end && class(text, to, big) == here {
            to = after(text, to);
        }
        to
    };
    let here = class(text, at, big);
    let mut start = at;
    while start > line.start && class(text, before(text, start), big) == here {
        start = before(text, start);
    }
    let mut end = at;
    for _ in 0..if inner { count } else { count * 2 } {
        let next = run_end(end);
        if !inner && next == line.end && class(text, end, big) != Class::Blank {
            // No space after the word: take the one before it.
            end = next;
            while start > line.start && class(text, before(text, start), big) == Class::Blank {
                start = before(text, start);
            }
            break;
        }
        end = next;
    }
    start..end
}

fn paragraph_object(text: &str, at: usize, inner: bool, count: usize) -> Range<usize> {
    let blank = |line: usize| text[line..line_end(text, line)].trim().is_empty();
    let here = blank(line_start(text, at));
    let mut start = line_start(text, at);
    while start > 0 && blank(line_step(text, start, -1)) == here {
        start = line_step(text, start, -1);
    }
    let mut last = line_start(text, at);
    let mut kind = here;
    for i in 0..if inner { count } else { count * 2 } {
        loop {
            let next = line_step(text, last, 1);
            if next == last || (blank(next) != kind) {
                break;
            }
            last = next;
        }
        let next = line_step(text, last, 1);
        if next == last || i + 1 == if inner { count } else { count * 2 } {
            break;
        }
        kind = !kind;
        last = next;
    }
    start..line_end(text, last)
}

/// The HTML element around `at`.
fn tag_object(text: &str, at: usize, inner: bool) -> Option<Range<usize>> {
    let mut open: Vec<(String, Range<usize>)> = Vec::new();
    let mut from = 0;
    while let Some(i) = text[from..].find('<') {
        let start = from + i;
        let end = start + text[start..].find('>')? + 1;
        let tag = &text[start + 1..end - 1];
        let name =
            |tag: &str| tag.split(|c: char| !c.is_alphanumeric() && c != '-').next().unwrap_or("").to_owned();
        from = end;
        if let Some(tag) = tag.strip_prefix('/') {
            let Some(which) = open.iter().rposition(|(opened, _)| *opened == name(tag)) else { continue };
            let opened = open[which].1.clone();
            open.truncate(which);
            if opened.start <= at && at < end {
                return Some(if inner { opened.end..start } else { opened.start..end });
            }
        } else if !tag.ends_with('/') && !name(tag).is_empty() {
            open.push((name(tag), start..end));
        }
    }
    None
}

/// What differs between two texts: a range in the old one, and what is there now. It does not start
/// after `cursor`: a typed `a` in `aaa` can only be found that way.
pub(crate) fn difference<'a>(old: &str, new: &'a str, cursor: usize) -> (Range<usize>, &'a str) {
    let same = |a: &mut dyn Iterator<Item = char>, b: &mut dyn Iterator<Item = char>| -> usize {
        a.zip(b).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum()
    };
    let start = same(&mut old.chars(), &mut new.chars()).min(cursor);
    let end = same(&mut old[start..].chars().rev(), &mut new[start..].chars().rev());
    (start..old.len() - end, &new[start..new.len() - end])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every stop of a movement, from `at` on.
    fn stops(step: impl Fn(usize) -> usize, mut at: usize) -> Vec<usize> {
        let mut stops = Vec::new();
        while step(at) != at {
            at = step(at);
            stops.push(at);
        }
        stops
    }

    #[test]
    fn words_end_at_spaces_and_punctuation_and_empty_lines_are_words() {
        let text = "one, two\n\n  中文 x";
        assert_eq!(stops(|at| next_word(text, at, false), 0), [3, 5, 9, 12, 19, 20]);
        assert_eq!(stops(|at| next_word(text, at, true), 0), [5, 9, 12, 19, 20]);
        assert_eq!(stops(|at| word_end(text, at, false), 0), [2, 3, 7, 15, 19]);
        assert_eq!(stops(|at| previous_word(text, at, false), 19), [12, 9, 5, 3, 0]);
        assert_eq!(stops(|at| previous_word_end(text, at, false), 19), [15, 9, 7, 3, 2, 0]);
    }

    #[test]
    fn lines_and_columns() {
        let text = "one\n\nthree";
        assert_eq!([1, 2, 3, 9].map(|n| line(text, n)), [0, 4, 5, 5]);
        assert_eq!((line_step(text, 8, -2), line_step(text, 0, 5)), (0, 5));
        assert_eq!((column(text, 7), at_column(text, 0, 9), at_column(text, 4, 2)), (2, 2, 4));
    }

    #[test]
    fn objects_around_a_place() {
        let at = |text: &str, name, inner| {
            let at = text.find('|').unwrap();
            let text = text.replace('|', "");
            object(&text, at, name, inner, 1).map(|(range, _)| text[range].to_owned())
        };
        assert_eq!(at("one tw|o three", 'w', true).unwrap(), "two");
        assert_eq!(at("one tw|o three", 'w', false).unwrap(), "two ");
        assert_eq!(at("one tw|o", 'w', false).unwrap(), " two");
        assert_eq!(at("f(a, (b|), c)", ')', true).unwrap(), "b");
        assert_eq!(at("f(a|, (b), c)", '(', false).unwrap(), "(a, (b), c)");
        assert_eq!(at("say \"h|i\" now", '"', true).unwrap(), "hi");
        assert_eq!(at("say |now", '"', true), None);
        assert_eq!(at("<p>a <b>b|</b></p>", 't', true).unwrap(), "b");
        assert_eq!(at("a\nb|\n\n\nc", 'p', true).unwrap(), "a\nb");
        assert_eq!(at("a\nb|\n\n\nc", 'p', false).unwrap(), "a\nb\n\n");
        assert_eq!(at("One. Tw|o two. Three.", 's', true).unwrap(), "Two two.");
    }

    #[test]
    fn brackets_belong_together() {
        let text = "a (b [c] d) e";
        assert_eq!([0, 2, 3, 10].map(|at| matching(text, at)), [Some(10), Some(10), Some(7), Some(2)]);
        assert_eq!(matching(text, 11), None);
    }
}
