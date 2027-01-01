//! Emacs's keys. There is no engine to embed, and the keys are few, so they are our own: the ones
//! HackDesk has, doing what they do in Emacs.
//!
//! Most keys belong to the editor as it is. This mode takes those with Ctrl and Alt, and movement while
//! the mark is active.

use crate::keys::Key;
use crate::text::{self, difference};
use crate::{Command, CursorShape, Mode, Screen, Status};
use hackdesk_document::{Document, EditKind};
use std::cell::RefCell;
use std::ops::Range;

/// How many kills, and how many marks, are kept.
const MOST: usize = 30;

thread_local! {
    /// What was killed or copied, the newest last. All notes share it.
    static KILLED: RefCell<Kills> = RefCell::default();
}

#[derive(Default)]
struct Kills {
    texts: Vec<String>,
    /// What was last seen on the clipboard.
    clipboard: Option<String>,
}

/// What the last command was, for those that go on with it.
#[derive(Default)]
enum Last {
    #[default]
    Other,
    Kill,
    /// What it put in, and how many kills ago that is.
    Yank(Range<usize>, usize),
    /// Where `C-l` put the cursor's line.
    Recenter(usize),
}

/// The number before a command.
#[derive(Clone, Copy)]
struct Count {
    number: usize,
    /// Digits were typed: more of them go on with it. `C-u` alone means 4.
    typed: bool,
}

#[derive(Default)]
pub struct Emacs {
    /// The mark, while it is active: moving the cursor selects from it.
    mark: Option<usize>,
    /// Earlier marks, the newest last.
    marks: Vec<usize>,
    count: Option<Count>,
    /// `C-x` was pressed.
    prefix: bool,
    last: Last,
    /// The text that the marks are for.
    text: String,
}

/// Where a key moves the cursor.
enum Motion {
    To(usize),
    /// Rows of the screen, which the editor knows.
    Rows(isize),
}

impl Emacs {
    /// Moves the marks with the text. A change ends the region, as in Emacs.
    fn follow(&mut self, doc: &Document) {
        if self.text == doc.text {
            return;
        }
        let (range, new) = difference(&self.text, &doc.text, doc.cursor());
        let moved = |at: usize| match at {
            _ if at <= range.start => at,
            _ if at < range.end => range.start,
            _ => at - range.len() + new.len(),
        };
        self.marks.iter_mut().for_each(|at| *at = moved(*at));
        self.mark = None;
        self.text.clone_from(&doc.text);
    }

    fn push_mark(&mut self, at: usize) {
        self.marks.retain(|mark| *mark != at);
        self.marks.push(at);
        if self.marks.len() > MOST {
            self.marks.remove(0);
        }
    }

    fn collapse(&mut self, doc: &mut Document) {
        self.mark = None;
        doc.move_to(doc.cursor(), false);
    }

    fn motion(&self, doc: &Document, screen: &mut dyn Screen, key: &str, count: usize) -> Option<Motion> {
        let at = doc.cursor();
        let repeat = |step: &dyn Fn(usize) -> usize| (0..count).fold(at, |at, _| step(at));
        Some(Motion::To(match key {
            "up" | "C-p" => return Some(Motion::Rows(-(count as isize))),
            "down" | "C-n" => return Some(Motion::Rows(count as isize)),
            "left" | "C-b" => repeat(&|at| doc.previous_boundary(at)),
            "right" | "C-f" => repeat(&|at| doc.next_boundary(at)),
            "C-left" | "M-left" | "M-b" => repeat(&|at| doc.word_left(at)),
            "C-right" | "M-right" | "M-f" => repeat(&|at| doc.word_right(at)),
            "home" | "C-a" => text::line_start(&doc.text, at),
            "end" | "C-e" => text::line_end(&doc.text, at),
            "C-home" | "M-<" => 0,
            "C-end" | "M->" => doc.text.len(),
            "pagedown" | "C-v" | "C-down" => screen.move_page(doc, at, count as f32),
            "pageup" | "M-v" | "C-up" => screen.move_page(doc, at, -(count as f32)),
            _ => return None,
        }))
    }

    /// Takes `range` out of the note. Kills in a row are one text.
    fn kill(&mut self, doc: &mut Document, screen: &mut dyn Screen, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        let backward = range.end <= doc.cursor();
        let killed = doc.text[range.clone()].to_owned();
        KILLED.with_borrow_mut(|kills| match kills.texts.last_mut() {
            Some(last) if matches!(self.last, Last::Kill) => {
                last.insert_str(if backward { 0 } else { last.len() }, &killed);
                kills.copy(screen);
            }
            _ => kills.add(killed, screen),
        });
        doc.replace(range, "", EditKind::Other);
        self.last = Last::Kill;
    }

    fn yank(&mut self, doc: &mut Document, back: usize) {
        let texts = KILLED.with_borrow(|kills| kills.texts.clone());
        let Some(text) = texts.iter().rev().cycle().nth(back) else { return };
        let start = doc.selection.start;
        doc.replace(doc.selection.clone(), text, EditKind::Other);
        self.follow(doc);
        self.push_mark(start);
        self.last = Last::Yank(start..start + text.len(), back);
    }

    fn change_case(&mut self, doc: &mut Document, range: Range<usize>, case: Case) {
        let mut in_word = false;
        let change = |c: char| -> String {
            let first = !std::mem::replace(&mut in_word, c.is_alphanumeric());
            match case {
                Case::Upper => c.to_uppercase().collect(),
                Case::Capital if first => c.to_uppercase().collect(),
                _ => c.to_lowercase().collect(),
            }
        };
        let new: String = doc.text[range.clone()].chars().map(change).collect();
        if !range.is_empty() {
            doc.replace(range, &new, EditKind::Other);
        }
    }

    /// Swaps the characters around the cursor, or at a line's end the two before it.
    fn transpose(&self, doc: &mut Document) {
        let at = doc.cursor();
        let line = doc.line_bounds(at);
        let middle = if at == line.end { doc.previous_boundary(at) } else { at };
        if middle <= line.start {
            return;
        }
        let (start, end) = (doc.previous_boundary(middle), doc.next_boundary(middle));
        let swapped = format!("{}{}", &doc.text[middle..end], &doc.text[start..middle]);
        doc.replace(start..end, &swapped, EditKind::Other);
    }

    /// What `C-k` kills: the rest of the line, or its end if nothing else is left. With a count,
    /// that many lines.
    fn rest_of_line(doc: &Document, count: Option<Count>) -> Range<usize> {
        let at = doc.cursor();
        let end = text::line_end(&doc.text, at);
        let next = (end + 1).min(doc.text.len());
        match count {
            Some(count) => {
                let lines = (1..count.number)
                    .fold(next, |at, _| (text::line_end(&doc.text, at) + 1).min(doc.text.len()));
                at..if count.number == 0 { at } else { lines }
            }
            None if doc.text[at..end].trim().is_empty() => at..next,
            None => at..end,
        }
    }

    fn set_mark(&mut self, doc: &mut Document, count: Option<Count>) {
        if count.is_some() {
            // Goes back through the marks, around and around.
            self.collapse(doc);
            if let Some(mark) = self.marks.pop() {
                self.marks.insert(0, doc.cursor());
                doc.move_to(mark, false);
            }
        } else if self.mark.is_some() || !doc.selection.is_empty() {
            self.collapse(doc);
        } else {
            self.push_mark(doc.cursor());
            self.mark = Some(doc.cursor());
        }
    }

    /// Selects from the mark to the cursor, with the cursor at the other end than before.
    fn exchange(&mut self, doc: &mut Document) {
        let at = doc.cursor();
        if !doc.selection.is_empty() {
            doc.reversed = !doc.reversed;
        } else if let Some(mark) = self.marks.pop() {
            doc.move_to(at, false);
            doc.move_to(mark, true);
        } else {
            return;
        }
        self.push_mark(at);
        self.mark = Some(at);
    }

    fn select(&mut self, doc: &mut Document, from: usize, to: usize) {
        doc.move_to(from, false);
        doc.move_to(to, true);
        self.push_mark(from);
        self.mark = Some(from);
    }

    /// The keys after `C-x`.
    fn prefixed(&mut self, doc: &mut Document, screen: &mut dyn Screen, key: &str, count: Option<Count>) {
        match key {
            "h" | "C-p" => self.select(doc, 0, doc.text.len()),
            "u" => (0..number(count)).for_each(|_| doc.undo()),
            "C-x" => self.exchange(doc),
            "C-u" => self.change_case(doc, doc.selection.clone(), Case::Upper),
            "C-l" => self.change_case(doc, doc.selection.clone(), Case::Lower),
            "C-s" => screen.run(Command::Save),
            _ => {}
        }
    }

    /// `false`: there is no such key.
    fn command(
        &mut self,
        doc: &mut Document,
        screen: &mut dyn Screen,
        key: &str,
        count: Option<Count>,
    ) -> bool {
        let (times, at) = (number(count), doc.cursor());
        match key {
            "C-space" | "C-@" => self.set_mark(doc, count),
            "M-h" => {
                let paragraph = paragraph(&doc.text, at);
                self.select(doc, paragraph.start, paragraph.end);
            }
            "M-@" => {
                // Once more marks another word.
                let from = if doc.reversed { doc.selection.end } else { at };
                let end = (0..times).fold(from, |at, _| doc.word_right(at));
                self.select(doc, end, at);
            }
            "C-d" => (0..times).for_each(|_| doc.delete()),
            "delete" | "backspace" if count.is_some() => {
                (0..times).for_each(|_| if key == "delete" { doc.delete() } else { doc.backspace() });
            }
            "M-d" | "C-delete" => {
                self.collapse(doc);
                let end = (0..times).fold(at, |at, _| doc.word_right(at));
                self.kill(doc, screen, at..end);
            }
            "C-backspace" | "M-backspace" | "M-delete" => {
                self.collapse(doc);
                let start = (0..times).fold(at, |at, _| doc.word_left(at));
                self.kill(doc, screen, start..at);
            }
            "C-k" => {
                self.collapse(doc);
                self.kill(doc, screen, Self::rest_of_line(doc, count));
            }
            "C-w" => {
                self.last = Last::Other;
                self.kill(doc, screen, doc.selection.clone());
            }
            "M-w" => {
                let text = doc.selected_text().to_owned();
                if !text.is_empty() {
                    KILLED.with_borrow_mut(|kills| kills.add(text, screen));
                }
                self.collapse(doc);
            }
            "C-y" | "S-delete" => {
                KILLED.with_borrow_mut(|kills| kills.take_clipboard(screen));
                let back = count.filter(|count| count.typed).map_or(1, |count| count.number.max(1));
                self.yank(doc, back - 1);
            }
            "M-y" => {
                let Last::Yank(range, back) = std::mem::take(&mut self.last) else { return true };
                // Undone at one go with the yank.
                doc.undo();
                if doc.selection.is_empty() {
                    doc.move_to(range.start, false);
                }
                self.yank(doc, back + times);
            }
            "C-o" => {
                let start = doc.selection.start;
                doc.replace(doc.selection.clone(), &"\n".repeat(times), EditKind::Other);
                doc.move_to(start, false);
            }
            "C-t" => (0..times).for_each(|_| self.transpose(doc)),
            "M-u" | "M-l" | "M-c" => {
                let case = match key {
                    "M-u" => Case::Upper,
                    "M-l" => Case::Lower,
                    _ => Case::Capital,
                };
                self.collapse(doc);
                let end = (0..times).fold(at, |at, _| doc.word_right(at));
                self.change_case(doc, at..end, case);
            }
            "C-/" | "C-_" | "C-z" => (0..times).for_each(|_| doc.undo()),
            "C-?" | "C--" | "C-Z" => (0..times).for_each(|_| doc.redo()),
            "C-l" => {
                // The middle, the top, the bottom, and so on.
                let place = if let Last::Recenter(place) = self.last { (place + 1) % 3 } else { 0 };
                screen.scroll_to_cursor([0.5, 0., 1.][place]);
                self.last = Last::Recenter(place);
            }
            "M-s" => screen.scroll_to_cursor(0.5),
            "C-s" | "C-r" => screen.run(Command::Find),
            "C-M-s" => screen.run(Command::FindNext),
            "C-M-r" => screen.run(Command::FindPrevious),
            "C-m" => screen.run(Command::Enter),
            "M-;" => screen.run(Command::Comment),
            "M-/" => screen.run(Command::Complete),
            "C-g" => self.collapse(doc),
            _ => return false,
        }
        true
    }

    /// Adds to the number before a command. `false`: the key is not for that.
    fn take_count(&mut self, key: &str) -> bool {
        if key == "C-u" {
            let number = self.count.map_or(4, |count| count.number.saturating_mul(4)).min(9999);
            self.count = Some(Count { number, typed: false });
            return true;
        }
        let digit = key.strip_prefix("C-").or(key.strip_prefix("M-"));
        let digit = digit.or(self.count.map(|_| key)).filter(|digit| digit.len() == 1);
        let Some(digit) = digit.and_then(|digit| digit.parse::<usize>().ok()) else { return false };
        let before = self.count.filter(|count| count.typed).map_or(0, |count| count.number);
        self.count = Some(Count { number: (before * 10 + digit).min(9999), typed: true });
        true
    }
}

impl Kills {
    fn add(&mut self, text: String, screen: &mut dyn Screen) {
        self.texts.push(text);
        if self.texts.len() > MOST {
            self.texts.remove(0);
        }
        self.copy(screen);
    }

    fn copy(&mut self, screen: &mut dyn Screen) {
        if let Some(text) = self.texts.last() {
            screen.copy(text);
            self.clipboard = Some(text.clone());
        }
    }

    /// What was copied elsewhere since counts as the newest kill.
    fn take_clipboard(&mut self, screen: &mut dyn Screen) {
        let Some(text) = screen.clipboard().filter(|text| !text.is_empty()) else { return };
        if self.clipboard.as_ref() != Some(&text) {
            self.clipboard = Some(text.clone());
            self.texts.push(text);
        }
    }
}

#[derive(Clone, Copy)]
enum Case {
    Upper,
    Lower,
    Capital,
}

fn number(count: Option<Count>) -> usize {
    count.map_or(1, |count| count.number)
}

/// The lines around `at` up to blank ones, or if it is on a blank one, the next that are not.
fn paragraph(text: &str, at: usize) -> Range<usize> {
    let blank = |at: usize| text[text::line_start(text, at)..text::line_end(text, at)].trim().is_empty();
    let mut start = text::line_start(text, at);
    while blank(start) && text::line_end(text, start) < text.len() {
        start = text::line_end(text, start) + 1;
    }
    while start > 0 && !blank(start - 1) {
        start = text::line_start(text, start - 1);
    }
    let mut end = text::line_end(text, start.max(at));
    while end < text.len() && !blank(end + 1) {
        end = text::line_end(text, end + 1);
    }
    start..end
}

/// A key as Emacs writes it, such as `C-x` or `M-<`, and whether Shift selects with it.
fn emacs_name(key: &str) -> (String, bool) {
    let Some(Key { control, alt, shift, name }) = Key::parse(key) else { return (key.to_owned(), false) };
    let letter = name.len() == 1 && name.starts_with(|c: char| c.is_ascii_uppercase());
    let moves = letter && "PNBFAE".contains(name.as_str());
    let name = match name.as_str() {
        "bs" => "backspace".into(),
        "del" => "delete".into(),
        "lt" => "<".into(),
        _ if moves => name.to_lowercase(),
        "W" => "w".into(),
        _ => name,
    };
    let selects = moves || (shift && name != "delete");
    let held = [(control, "C-"), (alt, "M-"), (shift && !selects, "S-")];
    let held: String = held.iter().filter(|(held, _)| *held).map(|(_, name)| *name).collect();
    (held + name.as_str(), selects)
}

impl Mode for Emacs {
    fn key(&mut self, doc: &mut Document, screen: &mut dyn Screen, key: &str) -> bool {
        self.follow(doc);
        let (key, shift) = emacs_name(key);
        if std::mem::take(&mut self.prefix) {
            let count = self.count.take();
            self.last = Last::Other;
            self.prefixed(doc, screen, &key, count);
            self.follow(doc);
            return true;
        }
        if key == "C-x" {
            self.prefix = true;
            return true;
        }
        if self.take_count(&key) {
            return true;
        }
        if key.chars().count() == 1 {
            // It is typed, as often as the number says. `typed` comes next.
            self.last = Last::Other;
            if let Some(mark) = self.mark.take() {
                self.push_mark(mark);
            }
            return false;
        }
        let count = self.count.take();
        if key == "esc" {
            self.mark = None;
            return count.is_some();
        }
        let extend = shift || self.mark.is_some();
        // The editor moves with the keys it has anyway: it knows tables and its menus.
        let own = matches!(key.as_str(), "up" | "down" | "left" | "right" | "home" | "end");
        if own && count.is_none() && self.mark.is_none() {
            self.last = Last::Other;
            return false;
        }
        if let Some(motion) = self.motion(doc, screen, &key, number(count)) {
            self.last = Last::Other;
            match motion {
                Motion::To(to) => doc.move_to(to, extend),
                Motion::Rows(rows) => screen.run(Command::Rows { rows, extend }),
            }
            return true;
        }
        if !matches!(key.as_str(), "C-k" | "M-d" | "C-delete" | "C-backspace" | "M-backspace" | "M-delete")
            && matches!(self.last, Last::Kill)
        {
            self.last = Last::Other;
        }
        let yanked = matches!(key.as_str(), "C-y" | "M-y" | "S-delete");
        let done = self.command(doc, screen, &key, count);
        if matches!(self.last, Last::Yank(..)) && !yanked
            || matches!(self.last, Last::Recenter(_)) && key != "C-l"
        {
            self.last = Last::Other;
        }
        self.follow(doc);
        done
    }

    fn types(&self) -> bool {
        true
    }

    fn typed(&mut self, doc: &mut Document, _: &mut dyn Screen, text: &str) -> bool {
        let Some(count) = self.count.take() else { return false };
        doc.insert(&text.repeat(count.number));
        self.follow(doc);
        true
    }

    fn sync(&mut self, doc: &mut Document) {
        self.follow(doc);
        // The mouse, or a search, selected something else.
        let other = |mark: usize| doc.selection.start != mark && doc.selection.end != mark;
        if self.mark.is_some_and(other) {
            self.mark = None;
        }
    }

    fn cursor(&self, doc: &Document) -> (usize, CursorShape) {
        let shape = match doc.marked {
            Some(_) => CursorShape::Bar,
            None if self.prefix || self.count.is_some() => CursorShape::HalfBlock,
            None => CursorShape::Block,
        };
        (doc.cursor(), shape)
    }

    fn status(&self) -> Status {
        Status::default()
    }

    fn leave(&mut self, _: &mut Document) {}
}

#[cfg(test)]
mod tests;
