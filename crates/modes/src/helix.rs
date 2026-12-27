//! Helix's keys. What moves, selects and changes text is Helix's own `helix-core`; the commands and
//! the keys for them, which Helix has in its terminal program, are here.
//!
//! Selections are Helix's: they always cover the character under the cursor. The document's selection
//! is the same, but empty where just that character is covered.
//!
//! Helix wants text to end with a line feed, so its copy of the note has one more.

mod change;
mod commands;
mod keymap;
mod motion;
mod prompt;
mod registers;
mod select;
mod typing;
mod yank;

use crate::keys::Key;
use crate::text::difference;
use crate::{CursorShape, Mode, Panel, Screen, Status};
use commands::{Context, Next};
use hackdesk_document::Document;
use helix_core::{Range, Rope, Selection, Transaction, graphemes, movement::Direction};
use prompt::Prompt;
use registers::{Event, shared};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range as Bytes;

/// The jumps, and the texts whose selections are known, that are kept.
const JUMPS: usize = 30;
const REMEMBERED: usize = 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Normal,
    /// Moving extends the selection.
    Select,
    Insert,
}

/// Where the cursors were when they began to move by rows, so that they keep their column.
struct Rows {
    from: Vec<usize>,
    rows: isize,
    /// What was selected then. After anything else, they begin again.
    to: Selection,
}

pub struct Helix {
    /// The note, and a line feed.
    rope: Rope,
    selection: Selection,
    state: State,
    /// The document's selection as it was left here, and whether it is reversed.
    known: (Bytes<usize>, bool),
    /// The keys of a command that is not finished.
    keys: Vec<String>,
    count: Option<usize>,
    register: Option<char>,
    /// What the next key is for.
    next: Option<Next>,
    prompt: Option<Prompt>,
    message: Option<(String, bool)>,
    /// Text is typed after the selection, so the cursor goes back into it.
    appends: bool,
    /// Only white space was put into the line so far, and not by the user.
    indented: bool,
    jumps: Vec<Selection>,
    jump: usize,
    rows: Option<Rows>,
    last_change: Option<usize>,
    /// What was selected in a text, for undo.
    selected: HashMap<u64, Selection>,
}

impl Default for Helix {
    fn default() -> Self {
        Self {
            rope: Rope::from("\n"),
            selection: Selection::point(0),
            state: State::default(),
            known: (0..0, false),
            keys: Vec::new(),
            count: None,
            register: None,
            next: None,
            prompt: None,
            message: None,
            appends: false,
            indented: false,
            jumps: Vec::new(),
            jump: 0,
            rows: None,
            last_change: None,
            selected: HashMap::new(),
        }
    }
}

/// A key as Helix writes it, such as `C-d`, `ret` or `a`.
fn key_name(key: &str) -> String {
    let Some(Key { control, alt, shift, name }) = Key::parse(key) else {
        return match key {
            " " => "space".into(),
            "-" => "minus".into(),
            _ => key.to_owned(),
        };
    };
    let name = match name.as_str() {
        "cr" => "ret",
        "bs" => "backspace",
        "-" => "minus",
        name => name,
    };
    let held = [(control, "C-"), (alt, "A-"), (shift, "S-")];
    held.into_iter().filter_map(|(held, name)| held.then_some(name)).collect::<String>() + name
}

/// A key among others, such as in a macro: `a` or `<esc>`.
fn written(key: &str) -> String {
    if key.chars().count() == 1 && key != "<" { key.to_owned() } else { format!("<{key}>") }
}

/// The character that a key types.
fn character(key: &str) -> Option<char> {
    match key {
        "space" => Some(' '),
        "minus" => Some('-'),
        _ => key.chars().next().filter(|c| key.len() == c.len_utf8()),
    }
}

impl Helix {
    fn len(&self) -> usize {
        self.rope.len_chars()
    }

    /// The offset in the note of a character.
    fn byte(&self, char: usize) -> usize {
        self.rope.char_to_byte(char.min(self.len() - 1))
    }

    fn bytes(&self, range: &Range) -> Bytes<usize> {
        self.byte(range.from())..self.byte(range.to())
    }

    fn cursor_of(&self, range: &Range) -> usize {
        self.byte(range.cursor(self.rope.slice(..)))
    }

    /// A range with the cursor moved to `place`, as typing there does.
    fn typed_at(&self, range: &Range, place: usize) -> Range {
        if range.cursor(self.rope.slice(..)) > range.anchor && range.anchor < place {
            Range::new(range.anchor, graphemes::next_grapheme_boundary(self.rope.slice(..), place))
        } else if range.anchor > place {
            Range::new(range.anchor, place)
        } else {
            Range::point(place)
        }
    }

    fn text_key(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.rope.chunks().for_each(|chunk| hasher.write(chunk.as_bytes()));
        self.rope.len_bytes().hash(&mut hasher);
        hasher.finish()
    }

    fn remember(&mut self) {
        if self.selected.len() >= REMEMBERED {
            self.selected.clear();
        }
        self.selected.insert(self.text_key(), self.selection.clone());
    }

    fn select(&mut self, selection: Selection) {
        let selection = selection.ensure_invariants(self.rope.slice(..));
        // The last line feed is not in the note, so no cursor goes after it.
        let (text, end) = (self.rope.slice(..), self.len());
        self.selection = selection
            .transform(|range| if range.cursor(text) < end { range } else { Range::new(end - 1, end) });
    }

    /// Does a change to this copy, without the document.
    fn change(&mut self, transaction: &Transaction) {
        if let Some((from, ..)) = transaction.changes_iter().next() {
            self.last_change = Some(from);
        }
        let selection = transaction.selection().cloned();
        let selection = selection.unwrap_or_else(|| self.selection.clone().map(transaction.changes()));
        transaction.apply(&mut self.rope);
        if self.rope.len_chars() == 0 || self.rope.char(self.len() - 1) != '\n' {
            self.rope.insert_char(self.len(), '\n');
        }
        let end = self.len();
        self.last_change = self.last_change.map(|at| at.min(end - 1));
        for jump in &mut self.jumps {
            *jump = jump.clone().map(transaction.changes()).ensure_invariants(self.rope.slice(..));
        }
        self.select(selection);
    }

    /// Does a change to this copy and to the document.
    fn apply(&mut self, doc: &mut Document, transaction: &Transaction) {
        self.remember();
        self.change(transaction);
        let text = self.rope.byte_slice(..self.rope.len_bytes() - 1).to_string();
        let (range, new) = difference(&doc.text, &text, usize::MAX);
        if !range.is_empty() || !new.is_empty() {
            doc.apply(&[(range, new.to_owned())], 0..0);
        }
        self.remember();
    }

    /// Whether another part of the editor changed the text. If so, this copy is changed too.
    fn follow(&mut self, doc: &Document) -> bool {
        let same = self.rope.len_bytes() == doc.text.len() + 1
            && self.rope.byte_slice(..doc.text.len()) == doc.text.as_str();
        if same {
            return false;
        }
        let old = self.rope.byte_slice(..self.rope.len_bytes() - 1).to_string();
        let cursor = self.selection.primary().cursor(self.rope.slice(..));
        // The editor typed for this mode.
        let typed = self.state == State::Insert && self.selection.len() == 1 && doc.selection.is_empty();
        let before = if typed { self.byte(cursor).min(doc.cursor()) } else { usize::MAX };
        let (range, new) = difference(&old, &doc.text, before);
        let (from, to) = (self.rope.byte_to_char(range.start), self.rope.byte_to_char(range.end));
        let change = (from, to, Some(new.into()));
        self.change(&Transaction::change(&self.rope, std::iter::once(change)));
        if typed {
            let place = self.rope.byte_to_char(doc.cursor().min(doc.text.len()));
            let range = self.typed_at(&self.selection.primary(), place);
            self.select(range.into());
            if (from..=to).contains(&cursor) {
                shared(|shared| {
                    shared.last_insert.1.push(Event::Edit {
                        before: cursor - from,
                        after: to - cursor,
                        text: new.into(),
                        place: place.saturating_sub(from),
                    });
                });
            }
            self.indented = false;
        }
        true
    }

    /// Takes over what the editor did to the document.
    fn catch_up(&mut self, doc: &Document) {
        // It is told when the text is composed.
        if doc.marked.is_some() {
            return;
        }
        let changed = self.follow(doc);
        let selection = (doc.selection.clone(), doc.reversed);
        if !changed && self.known == selection {
            return;
        }
        self.known = selection;
        let Bytes { start, end } = doc.selection;
        let (start, end) = (self.rope.byte_to_char(start), self.rope.byte_to_char(end));
        let primary = self.selection.primary();
        if self.state == State::Insert && start == end {
            if primary.cursor(self.rope.slice(..)) != start {
                self.select(Range::point(start).into());
            }
            return;
        }
        let range = Range::new(start, end);
        let range = if doc.reversed { range.flip() } else { range };
        self.select(range.into());
    }

    /// Puts the selection into the document.
    fn show(&mut self, doc: &mut Document) {
        let primary = self.selection.primary();
        let cursor = self.cursor_of(&primary);
        let covers_one = primary.is_single_grapheme(self.rope.slice(..));
        doc.selection =
            if self.state == State::Insert || covers_one { cursor..cursor } else { self.bytes(&primary) };
        doc.reversed = primary.direction() == Direction::Backward && !doc.selection.is_empty();
        self.known = (doc.selection.clone(), doc.reversed);
    }

    /// Whether the editor does what a key does while text is typed: it knows lists, pairs and so on.
    fn is_editors(&self, key: &str) -> bool {
        if self.state != State::Insert || self.next.is_some() || self.prompt.is_some() {
            return false;
        }
        // Typed characters come as text, so that an input method can compose them.
        character(key).is_some()
            || self.selection.len() == 1
                && matches!(key, "ret" | "tab" | "S-tab" | "backspace" | "S-backspace" | "del")
    }

    fn run(&mut self, doc: &mut Document, screen: &mut dyn Screen, run: impl FnOnce(&mut Context)) {
        run(&mut Context { helix: self, doc, screen, count: None, register: None });
        self.show(doc);
    }
}

impl Mode for Helix {
    fn key(&mut self, doc: &mut Document, screen: &mut dyn Screen, key: &str) -> bool {
        self.catch_up(doc);
        let key = key_name(key);
        let known = self.prompt.is_some() || self.next.is_some() || !self.keys.is_empty();
        let others = key.contains("C-") || (self.state == State::Insert && character(&key).is_none());
        if !known && others && !keymap::has(self.state, &key) {
            return false;
        }
        let left = self.is_editors(&key);
        // What is typed is recorded where it comes in.
        if !left || character(&key).is_none() {
            shared(|shared| shared.record(&key));
        }
        if !left {
            self.message = None;
            self.run(doc, screen, |cx| cx.press(&key));
        }
        !left
    }

    fn types(&self) -> bool {
        self.state == State::Insert || self.prompt.is_some()
    }

    fn typed(&mut self, doc: &mut Document, screen: &mut dyn Screen, text: &str) -> bool {
        text.chars().for_each(|c| shared(|shared| shared.record(&key_name(&c.to_string()))));
        if let Some(prompt) = &mut self.prompt {
            prompt.composed.clear();
            self.run(doc, screen, |cx| cx.type_in_prompt(text));
            return true;
        }
        if self.selection.len() == 1 {
            return false;
        }
        // Only the document has what was being composed.
        if let Some(composed) = doc.marked.take() {
            doc.apply(&[(composed.clone(), String::new())], composed.start..composed.start);
        }
        self.message = None;
        self.run(doc, screen, |cx| text.chars().for_each(|c| cx.type_key(&key_name(&c.to_string()))));
        true
    }

    fn composing(&mut self, text: &str) -> bool {
        let Some(prompt) = &mut self.prompt else { return false };
        prompt.composed = text.to_owned();
        true
    }

    fn pasted(&mut self, doc: &mut Document, screen: &mut dyn Screen, text: &str) -> bool {
        self.catch_up(doc);
        if self.prompt.is_some() {
            self.run(doc, screen, |cx| cx.type_in_prompt(text.lines().next().unwrap_or_default()));
            return true;
        }
        if self.state == State::Insert && self.selection.len() == 1 {
            return false;
        }
        self.run(doc, screen, |cx| cx.paste_text(text));
        true
    }

    fn sync(&mut self, doc: &mut Document) {
        self.catch_up(doc);
    }

    fn cursor(&self, doc: &Document) -> (usize, CursorShape) {
        if doc.marked.is_some() {
            return (doc.cursor(), CursorShape::Bar);
        }
        (self.cursor_of(&self.selection.primary()).min(doc.text.len()), CursorShape::Block)
    }

    fn cursors(&self, _: &Document) -> Vec<usize> {
        let primary = self.selection.primary_index();
        let others = self.selection.iter().enumerate().filter(|(i, _)| *i != primary);
        others.map(|(_, range)| self.cursor_of(range)).collect()
    }

    fn blocks(&self, _: &Document) -> Vec<Bytes<usize>> {
        let (primary, text) = (self.selection.primary_index(), self.rope.slice(..));
        // The document has the main one, but not while text is typed.
        let ranges = self.selection.iter().enumerate();
        ranges
            .filter(|(i, _)| *i != primary || self.state == State::Insert)
            .filter(|(_, range)| !range.is_single_grapheme(text))
            .map(|(_, range)| self.bytes(range))
            .collect()
    }

    fn panel(&self) -> Panel {
        let help = match &self.next {
            Some(next) => next.help(),
            None => keymap::help(self.state, &self.keys),
        };
        match &self.prompt {
            Some(prompt) => prompt.panel(),
            None => Panel { help, ..Panel::default() },
        }
    }

    fn status(&self) -> Status {
        let state = match self.state {
            State::Normal => "NOR",
            State::Select => "SEL",
            State::Insert => "INS",
        };
        let (text, primary) = (self.rope.slice(..), self.selection.primary());
        let line = primary.cursor_line(text);
        let column = primary.cursor(text) - text.line_to_char(line);
        Status {
            state: state.into(),
            register: self.register.map_or_else(String::new, |name| format!("reg={name}")),
            message: self.message.clone(),
            pending: self
                .count
                .iter()
                .map(usize::to_string)
                .chain(self.keys.iter().map(|key| written(key)))
                .collect(),
            place: format!("{}:{}", line + 1, column + 1),
            error: None,
        }
    }

    fn searched(&self) -> Option<&regex::Regex> {
        self.prompt.as_ref()?.searched.as_ref()
    }

    fn leave(&mut self, doc: &mut Document) {
        doc.end_group();
    }
}

#[cfg(test)]
mod tests;
