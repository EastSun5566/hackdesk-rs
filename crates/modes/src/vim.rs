//! Vim's keys, as far as HackDesk's editor has them.
//!
//! A command is read key by key (`"a2dw`: a register, a count, an operator, a motion). Then it runs
//! at once. What was typed in insert mode is not seen here: it is found by comparing the text after
//! with the text before. So `.` and macros replay keys, and between them whole pieces of typed text.

// One range is a common case of several.
#![allow(clippy::single_range_in_vec_init)]

mod ex;
mod motion;
mod operator;
mod registers;

use crate::text::*;
use crate::{CursorShape, Mode, Prompt, Screen, Status};
use hackdesk_document::Document;
use operator::Operator;
use regex::{Regex, RegexBuilder};
use registers::{Register, shared};
use std::collections::HashMap;
use std::ops::Range;

/// The shape of a selection, or of the text in a register.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Shape {
    #[default]
    Chars,
    Lines,
    Block,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Normal,
    /// From `anchor` to `head`, both included.
    Visual {
        anchor: usize,
        head: usize,
        shape: Shape,
    },
    Insert,
    /// Typing goes over the text.
    Replace,
}

/// One thing the user did, to do again.
#[derive(Clone, Debug)]
enum Input {
    Key(String),
    /// What an insert mode changed, relative to the cursor it started with.
    Typed(Typed),
    /// What was entered in a prompt.
    Submit(String),
}

/// The text between `before` and `after` bytes around the cursor became `text`. The cursor ended
/// `back` bytes before its end.
#[derive(Clone, Debug, Default)]
struct Typed {
    before: usize,
    after: usize,
    text: String,
    back: usize,
}

/// A stay in insert mode.
struct Session {
    /// The text and the cursor it started with.
    text: String,
    at: usize,
    count: usize,
    /// `o` and `O`: with a count, each goes on a line of its own.
    new_line: Option<String>,
    /// Where else to insert the same: the other lines of a block.
    others: Vec<usize>,
}

/// The last change, for `.`.
#[derive(Clone)]
struct Edit {
    inputs: Vec<Input>,
    /// How many lines and characters were selected.
    selected: Option<(Shape, usize, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asked {
    Command,
    Search { forward: bool },
}

pub struct Vim {
    state: State,
    /// The selection as this mode left it.
    known: (Range<usize>, bool),

    // The command being typed.
    register: Option<char>,
    count: Option<usize>,
    operator: Option<Operator>,
    /// The count before the operator.
    operator_count: Option<usize>,
    /// The first key of two, such as `g`.
    first: Option<String>,
    /// All keys of the command so far.
    typed: String,

    session: Option<Session>,
    /// Back to insert mode after one command (`<C-o>`).
    once: bool,
    /// The column that `j` and `k` keep to.
    column: Option<usize>,
    /// The last `f`, `F`, `t` or `T`.
    find: Option<(char, String)>,
    marks: HashMap<char, usize>,
    /// Where the cursor jumped from, and where among those places it is now.
    jumps: Vec<usize>,
    jump: usize,
    last_visual: Option<(usize, usize, Shape)>,
    last_insert: usize,

    /// The inputs of the command being typed.
    inputs: Vec<Input>,
    selected: Option<(Shape, usize, usize)>,
    edited: Option<Edit>,
    replaying: usize,
    recording: Option<(char, Vec<Input>)>,

    prompt: Option<(Prompt, Asked)>,
    history: Option<(String, usize)>,
    query: Option<Regex>,
    query_forward: bool,
    /// The search before the one being typed.
    old_query: Option<Regex>,
    marks_query: bool,
    error: Option<String>,
    /// The last `:s` replaced with this.
    replacement: Option<String>,
    /// Text to put in the clipboard once the window is at hand.
    to_clipboard: Option<String>,
}

impl Default for Vim {
    fn default() -> Self {
        Self {
            state: State::Normal,
            known: (0..0, false),
            register: None,
            count: None,
            operator: None,
            operator_count: None,
            first: None,
            typed: String::new(),
            session: None,
            once: false,
            column: None,
            find: None,
            marks: HashMap::new(),
            jumps: Vec::new(),
            jump: 0,
            last_visual: None,
            last_insert: 0,
            inputs: Vec::new(),
            selected: None,
            edited: None,
            replaying: 0,
            recording: None,
            prompt: None,
            history: None,
            query: None,
            query_forward: true,
            old_query: None,
            marks_query: false,
            error: None,
            replacement: None,
            to_clipboard: None,
        }
    }
}

/// `at`, or the closest place before it that is one in `text`.
fn valid(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// What differs between two texts: the range in the old one, and in the new one. It is around `at`
/// if it could be in several places.
fn difference(old: &str, new: &str, at: usize) -> (Range<usize>, Range<usize>) {
    let same = |a: &mut dyn Iterator<Item = (char, char)>| -> usize {
        a.take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum()
    };
    let start = same(&mut old[..at].chars().zip(new.chars()));
    let end = same(&mut old[at.max(start)..].chars().rev().zip(new[start..].chars().rev()));
    (start..old.len() - end, start..new.len() - end)
}

/// Where `at` went when `old` became `new`.
fn followed(at: usize, old: &Range<usize>, new: &Range<usize>) -> usize {
    match at {
        at if at >= old.end => at - old.end + new.end,
        at if at > old.start => at.min(new.end),
        at => at,
    }
}

impl Mode for Vim {
    fn key(&mut self, doc: &mut Document, screen: &mut dyn Screen, key: &str) -> bool {
        self.sync(doc);
        self.press(doc, screen, key)
    }

    fn types(&self) -> bool {
        matches!(self.state, State::Insert | State::Replace)
    }

    fn before_typing(&mut self, doc: &mut Document, text: &str) {
        if self.state == State::Replace && doc.selection.is_empty() && text != "\n" {
            let start = doc.cursor();
            let end = text.chars().fold(start, |at, _| after(&doc.text, at).min(line_end(&doc.text, start)));
            doc.selection = start..end;
        }
    }

    fn sync(&mut self, doc: &mut Document) {
        if self.types() || self.known == (doc.selection.clone(), doc.reversed) {
            return;
        }
        self.column = None;
        if doc.selection.is_empty() {
            self.state = State::Normal;
            self.place(doc, doc.cursor());
        } else {
            let last = before(&doc.text, doc.selection.end);
            let (anchor, head) =
                if doc.reversed { (last, doc.selection.start) } else { (doc.selection.start, last) };
            self.state = State::Visual { anchor, head, shape: Shape::Chars };
            self.known = (doc.selection.clone(), doc.reversed);
        }
    }

    fn cursor(&self, doc: &Document) -> (usize, CursorShape) {
        match self.state {
            State::Insert => (doc.cursor(), CursorShape::Bar),
            State::Visual { head, .. } => (valid(&doc.text, head), CursorShape::Block),
            _ if !self.typed.is_empty() => (doc.cursor(), CursorShape::HalfBlock),
            _ => (doc.cursor(), CursorShape::Block),
        }
    }

    fn blocks(&self, doc: &Document) -> Vec<Range<usize>> {
        match self.state {
            State::Visual { anchor, head, shape: Shape::Block } => self.block(&doc.text, anchor, head),
            _ => Vec::new(),
        }
    }

    fn status(&self) -> Status {
        let state = match self.state {
            State::Normal => "NORMAL",
            State::Visual { shape: Shape::Chars, .. } => "VISUAL",
            State::Visual { shape: Shape::Lines, .. } => "VISUAL LINE",
            State::Visual { shape: Shape::Block, .. } => "VISUAL BLOCK",
            State::Insert => "INSERT",
            State::Replace => "REPLACE",
        };
        let once = if self.once { "(C-O)" } else { "" };
        let recording = self.recording.as_ref().map(|(name, _)| format!("recording @{name}"));
        Status {
            state: format!("--{state}{once}--"),
            pending: if self.typed.is_empty() { recording.unwrap_or_default() } else { self.typed.clone() },
            error: self.error.clone(),
            ..Status::default()
        }
    }

    fn prompt(&self) -> Option<&Prompt> {
        self.prompt.as_ref().map(|(prompt, _)| prompt)
    }

    fn prompt_changed(&mut self, doc: &Document, text: &str) -> Option<usize> {
        let Some((_, Asked::Search { forward })) = self.prompt else { return None };
        self.query = pattern(text).ok().flatten();
        self.marks_query = self.query.is_some();
        let from = self.cursor(doc).0;
        self.find_query(&doc.text, from, forward).map(|found| found.start)
    }

    fn prompt_history(&mut self, typed: &str, older: bool) -> Option<String> {
        let command = matches!(self.prompt, Some((_, Asked::Command)));
        shared(|shared| {
            let past = if command { &shared.commands } else { &shared.searches };
            let (start, at) = self.history.get_or_insert((typed.to_owned(), past.len()));
            let found = match older {
                true => (0..*at).rev().find(|i| past[*i].starts_with(start.as_str())),
                false => (*at + 1..past.len()).find(|i| past[*i].starts_with(start.as_str())),
            };
            match found {
                Some(i) => {
                    *at = i;
                    Some(past[i].clone())
                }
                None if older => None,
                None => {
                    *at = past.len();
                    Some(start.clone())
                }
            }
        })
    }

    fn submit(&mut self, doc: &mut Document, screen: &mut dyn Screen, text: &str) {
        let Some((_, asked)) = self.prompt.take() else { return };
        self.history = None;
        self.note(Input::Submit(text.to_owned()));
        let before = doc.text.clone();
        match asked {
            Asked::Command => {
                shared(|shared| shared.remember_command(text));
                self.run_ex(doc, screen, text);
                self.finish(doc, false);
            }
            Asked::Search { forward } => {
                shared(|shared| shared.remember_search(text));
                match pattern(text) {
                    Ok(found) => {
                        self.query = found.or(self.old_query.take());
                        self.query_forward = forward;
                        self.marks_query = true;
                        self.motion_key(doc, screen, "n", None);
                    }
                    Err(_) => {
                        self.error = Some(format!("Invalid regex: {text}"));
                        self.finish(doc, false);
                    }
                }
            }
        }
        self.follow(&before, doc);
    }

    fn cancel_prompt(&mut self) {
        if let Some((_, Asked::Search { .. })) = self.prompt.take() {
            self.query = self.old_query.take();
            self.marks_query = false;
        }
        self.history = None;
        self.clear();
        self.inputs.clear();
    }

    fn searched(&self) -> Option<&Regex> {
        self.query.as_ref().filter(|_| self.marks_query)
    }

    fn leave(&mut self, doc: &mut Document) {
        if self.types() {
            self.end_insert(doc);
        }
        *self = Self::default();
        doc.move_to(doc.cursor(), false);
    }
}

/// The pattern a search is for: letters match both cases, unless one of them is upper case.
fn pattern(text: &str) -> Result<Option<Regex>, regex::Error> {
    // What follows an unescaped `/` are flags.
    let slash = text.char_indices().find(|(i, c)| *c == '/' && !text[..*i].ends_with('\\'));
    let (pattern, flags) = slash.map_or((text, ""), |(i, _)| text.split_at(i));
    if pattern.is_empty() {
        return Ok(None);
    }
    let ignore_case = flags.contains('i') || !pattern.contains(|c: char| c.is_ascii_uppercase());
    RegexBuilder::new(&pattern.replace("\\/", "/"))
        .case_insensitive(ignore_case)
        .multi_line(true)
        .build()
        .map(Some)
}

impl Vim {
    /// Does one key, of the user or of a replay.
    fn press(&mut self, doc: &mut Document, screen: &mut dyn Screen, key: &str) -> bool {
        self.error = None;
        if self.types() {
            return self.insert_key(doc, key);
        }
        let key = match key {
            "<Left>" | "<BS>" => "h",
            "<Right>" => "l",
            "<Up>" | "<C-p>" => "k",
            "<Down>" | "<C-n>" => "j",
            "<Del>" => "x",
            "<C-Space>" => "W",
            "<C-BS>" => "B",
            "<S-Space>" => "w",
            "<S-BS>" => "b",
            "<Home>" => "0",
            "<End>" => "$",
            "<PageUp>" => "<C-b>",
            "<PageDown>" => "<C-f>",
            "<C-[>" | "<C-c>" | "<C-Esc>" => "<Esc>",
            "<C-q>" => "<C-v>",
            key => key,
        };
        // Other keys go to the editor.
        let known = [
            "<Esc>", "<CR>", "<Ins>", "<C-a>", "<C-b>", "<C-d>", "<C-e>", "<C-f>", "<C-i>", "<C-o>", "<C-r>",
            "<C-u>", "<C-v>", "<C-w>", "<C-x>", "<C-y>",
        ];
        if key.chars().count() > 1 && !known.contains(&key) {
            return false;
        }
        if key == "<Esc>" {
            let typing = !self.typed.is_empty();
            self.clear();
            self.inputs.clear();
            if !typing {
                self.end_visual(doc);
            }
            return true;
        }
        if self.inputs.is_empty() {
            self.selected = self.selected_size(&doc.text);
        }
        self.note(Input::Key(key.to_owned()));
        self.typed += if key == "<CR>" { "" } else { key };

        let first = self.first.take();
        if first.is_none() && self.add_to_count(key) {
            return true;
        }
        let visual = matches!(self.state, State::Visual { .. });
        let takes_two = match key {
            "g" | "z" | "[" | "]" | "f" | "F" | "t" | "T" | "'" | "`" | "\"" | "@" | "m" | "r" => true,
            "q" => self.recording.is_none() && self.operator.is_none(),
            "i" | "a" => visual || self.operator.is_some(),
            _ => false,
        };
        if first.is_none() && takes_two {
            self.first = Some(key.to_owned());
            return true;
        }
        let before = doc.text.clone();
        self.command(doc, screen, first.as_deref(), key);
        if let Some(text) = self.to_clipboard.take() {
            screen.copy(&text);
        }
        self.follow(&before, doc);
        true
    }

    /// Keeps an input to do it again.
    fn note(&mut self, input: Input) {
        if self.replaying > 0 {
            return;
        }
        if let Some((_, inputs)) = &mut self.recording {
            inputs.push(input.clone());
        }
        self.inputs.push(input);
    }

    fn add_to_count(&mut self, key: &str) -> bool {
        let Some(digit) = key.chars().next().and_then(|c| c.to_digit(10)) else { return false };
        if digit == 0 && self.count.is_none() {
            return false;
        }
        self.count = Some((self.count.unwrap_or(0) * 10 + digit as usize).min(99_999));
        true
    }

    /// The count of the whole command, which `2d3w` gives twice.
    fn whole_count(&self) -> Option<usize> {
        match (self.operator_count, self.count) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(1) * b.unwrap_or(1)),
        }
    }

    /// Forgets the command being typed.
    fn clear(&mut self) {
        self.register = None;
        self.count = None;
        self.operator = None;
        self.operator_count = None;
        self.first = None;
        self.typed.clear();
    }

    /// The command is done. `edit`: `.` does it again.
    fn finish(&mut self, doc: &mut Document, edit: bool) {
        self.clear();
        // A command that starts insert mode goes on until its end.
        if self.types() {
            return;
        }
        let inputs = std::mem::take(&mut self.inputs);
        if edit && self.replaying == 0 {
            self.edited = Some(Edit { inputs, selected: self.selected });
        }
        if std::mem::take(&mut self.once) {
            match self.state {
                State::Normal => self.start_insert(doc, doc.cursor(), 1),
                _ => self.once = true,
            }
        }
    }

    /// Moves the places in the text that are kept, after `old` became the text of `doc`.
    fn follow(&mut self, old: &str, doc: &Document) {
        if old == doc.text {
            return;
        }
        let (was, is) = difference(old, &doc.text, valid(old, self.known.0.start));
        let visual = self.last_visual.iter_mut().flat_map(|(anchor, head, _)| [anchor, head]);
        for at in self.marks.values_mut().chain(&mut self.jumps).chain(visual) {
            *at = valid(&doc.text, followed(*at, &was, &is));
        }
    }

    // The cursor and the selection.

    /// Puts the cursor on a character. In normal mode it does not go behind the last one of a line.
    fn place(&mut self, doc: &mut Document, at: usize) {
        let at = valid(&doc.text, at);
        let at = if self.types() { at } else { at.min(line_last(&doc.text, at)) };
        doc.move_to(at, false);
        self.known = (doc.selection.clone(), doc.reversed);
    }

    fn select(&mut self, doc: &mut Document, anchor: usize, head: usize, shape: Shape) {
        self.state = State::Visual { anchor, head, shape };
        let (start, end) = (anchor.min(head), anchor.max(head));
        doc.selection = match shape {
            Shape::Chars => start..after(&doc.text, end),
            Shape::Lines => line_start(&doc.text, start)..line_end(&doc.text, end),
            Shape::Block => head..head,
        };
        doc.reversed = head < anchor && shape != Shape::Block;
        self.known = (doc.selection.clone(), doc.reversed);
    }

    fn end_visual(&mut self, doc: &mut Document) {
        if let State::Visual { anchor, head, shape } = self.state {
            self.last_visual = Some((anchor, head, shape));
            self.marks.insert('<', anchor.min(head));
            self.marks.insert('>', anchor.max(head));
            self.state = State::Normal;
            self.place(doc, head);
        }
    }

    /// The part of each line that a block selection holds.
    fn block(&self, text: &str, anchor: usize, head: usize) -> Vec<Range<usize>> {
        let (a, b) = (column(text, anchor), column(text, head));
        let (left, right) = (a.min(b), a.max(b));
        let to_end = self.column == Some(usize::MAX);
        let (start, end) = (anchor.min(head), anchor.max(head));
        let mut line = line_start(text, start);
        let mut ranges = Vec::new();
        loop {
            let ends = line_end(text, line);
            let place =
                |column: usize| (0..column).fold(line, |at, _| if at < ends { after(text, at) } else { at });
            ranges.push(place(left)..if to_end { ends } else { place(right + 1) });
            if ends >= end {
                return ranges;
            }
            line = ends + 1;
        }
    }

    /// How much is selected: lines, and characters in the last one.
    fn selected_size(&self, text: &str) -> Option<(Shape, usize, usize)> {
        let State::Visual { anchor, head, shape } = self.state else { return None };
        let (start, end) = (valid(text, anchor.min(head)), valid(text, anchor.max(head)));
        let lines = text[start..end].matches('\n').count();
        let from = if lines == 0 || shape == Shape::Block { column(text, start) } else { 0 };
        Some((shape, lines, column(text, end).abs_diff(from)))
    }

    // Insert mode.

    fn start_insert(&mut self, doc: &mut Document, at: usize, count: usize) {
        self.state = State::Insert;
        doc.begin_group();
        self.place(doc, at);
        self.session =
            Some(Session { text: doc.text.clone(), at, count, new_line: None, others: Vec::new() });
    }

    fn insert_key(&mut self, doc: &mut Document, key: &str) -> bool {
        // The register of `<C-r>`.
        if self.first.take().is_some() {
            if let Some(name) = key.chars().next().filter(|_| key.len() == 1) {
                doc.insert(&shared(|shared| shared.get(name)).text);
            }
            return true;
        }
        let cursor = doc.cursor();
        match key {
            "<Esc>" | "<C-[>" | "<C-c>" | "<C-Esc>" => {
                self.end_insert(doc);
                self.state = State::Normal;
                let at = doc.cursor();
                let at = if at > line_start(&doc.text, at) { before(&doc.text, at) } else { at };
                self.place(doc, at);
                self.note(Input::Key("<Esc>".into()));
                self.finish(doc, true);
            }
            "<C-o>" => {
                self.end_insert(doc);
                self.state = State::Normal;
                self.known = (doc.selection.clone(), doc.reversed);
                self.inputs.clear();
                self.once = true;
            }
            "<C-r>" => self.first = Some(key.into()),
            "<C-u>" => doc.delete_to(line_start(&doc.text, cursor)),
            "<C-w>" => doc.delete_to(previous_word(&doc.text, cursor, false)),
            "<C-t>" => doc.indent(),
            "<C-d>" => doc.outdent(),
            "<Ins>" => self.state = if self.state == State::Insert { State::Replace } else { State::Insert },
            // Over the text, going back does not delete.
            "<BS>" if self.state == State::Replace => {
                doc.move_to(cursor.max(1) - 1, false);
                doc.move_to(valid(&doc.text, doc.cursor()), false);
            }
            _ => return false,
        }
        true
    }

    /// Finds what was typed, and types it again as often as asked for.
    fn end_insert(&mut self, doc: &mut Document) {
        let Some(session) = self.session.take() else { return };
        let (was, is) = difference(&session.text, &doc.text, session.at.min(session.text.len()));
        let cursor = doc.cursor();
        let typed = Typed {
            before: session.at - was.start.min(session.at),
            after: was.end.max(session.at) - session.at,
            text: doc.text[is.clone()].to_owned(),
            back: is.end.saturating_sub(cursor).min(is.len()),
        };
        self.after_typing(doc, &session, &typed);
        // Marks and jumps are of the text before.
        let old = session.text;
        for at in self.marks.values_mut().chain(&mut self.jumps) {
            *at = valid(&doc.text, followed(valid(&old, *at), &was, &is));
        }
        self.last_insert = doc.cursor();
        self.note(Input::Typed(typed));
        doc.end_group();
    }

    /// Does what a finished insert mode still has to do: more copies, and the lines of a block.
    fn after_typing(&mut self, doc: &mut Document, session: &Session, typed: &Typed) {
        shared(|shared| shared.inserted = typed.text.clone());
        let cursor = doc.cursor();
        if session.count > 1 && !typed.text.is_empty() {
            let one = match &session.new_line {
                Some(indent) => format!("\n{indent}{}", typed.text),
                None => typed.text.clone(),
            };
            let more = one.repeat(session.count - 1);
            let at = cursor + typed.back;
            let to = at + more.len() - typed.back;
            doc.apply(&[(at..at, more)], to..to);
        }
        if !session.others.is_empty() && !typed.text.is_empty() && !typed.text.contains('\n') {
            // The other lines are after the first one, so they moved.
            let moved = doc.text.len() - session.text.len();
            let changes: Vec<_> =
                session.others.iter().map(|at| (at + moved..at + moved, typed.text.clone())).collect();
            let at = doc.cursor();
            doc.apply(&changes, at..at);
        }
    }

    // Doing it again.

    fn replay(&mut self, doc: &mut Document, screen: &mut dyn Screen, inputs: &[Input]) {
        self.replaying += 1;
        for input in inputs {
            match input {
                Input::Key(key) => {
                    if !self.press(doc, screen, key) && self.types() {
                        break;
                    }
                }
                Input::Submit(text) => self.submit(doc, screen, text),
                Input::Typed(typed) => {
                    let at = doc.cursor();
                    let start = valid(&doc.text, at.saturating_sub(typed.before));
                    let end = valid(&doc.text, at + typed.after);
                    let to = start + typed.text.len() - typed.back;
                    doc.apply(&[(start..end, typed.text.clone())], to..to);
                }
            }
            if self.error.is_some() {
                break;
            }
        }
        self.replaying -= 1;
    }

    /// `.`
    fn repeat_edit(&mut self, doc: &mut Document, screen: &mut dyn Screen, count: Option<usize>) {
        let Some(edit) = self.edited.clone() else { return };
        self.clear();
        let mut inputs = edit.inputs;
        if let Some(count) = count {
            // A new count replaces the one it had.
            while matches!(&inputs[0], Input::Key(key) if key.starts_with(|c: char| c.is_ascii_digit())) {
                inputs.remove(0);
            }
            let digits = count.to_string();
            inputs.splice(0..0, digits.chars().map(|c| Input::Key(c.into())));
        }
        if let Some((shape, lines, chars)) = edit.selected {
            let anchor = doc.cursor();
            let line = line_step(&doc.text, anchor, lines as isize);
            let from = if lines == 0 || shape == Shape::Block { column(&doc.text, anchor) } else { 0 };
            self.select(doc, anchor, at_column(&doc.text, line, from + chars), shape);
        }
        doc.begin_group();
        self.replay(doc, screen, &inputs);
        doc.end_group();
    }

    fn play_macro(&mut self, doc: &mut Document, screen: &mut dyn Screen, name: char, count: usize) {
        let Some(inputs) = shared(|shared| shared.recorded(name)) else { return };
        // A macro that plays itself has to end some time.
        if self.replaying > 100 {
            return;
        }
        self.clear();
        for _ in 0..count {
            let before = (doc.text.len(), doc.selection.clone());
            self.replay(doc, screen, &inputs);
            if self.error.is_some() || (before == (doc.text.len(), doc.selection.clone())) {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests;
