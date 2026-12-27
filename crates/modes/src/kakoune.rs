//! Kakoune's keys. Kakoune itself decides what they do ([`hackdesk_kakoune`]); this keeps its copy of
//! the note and the [`Document`] the same.
//!
//! Its selections include the characters at both ends. The document's selection ends after the last
//! one, and is empty where Kakoune has just the character under the cursor.

use crate::{CursorShape, Line, Mode, Panel, Screen, Status, text};
use hackdesk_document::Document;
use hackdesk_kakoune::{Change, Place, Selection, Session, State};
use regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;
use std::time::Duration;

/// Waits longer than this are for nothing that shows.
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// The lines in view until the note was drawn.
const ROWS: usize = 24;
/// The keys with Ctrl that do something in normal and in insert mode. Others are the application's.
const NORMAL_CONTROLS: &str = "bcdfgijklosu";
const INSERT_CONTROLS: &str = "cgnoprtuvx";

#[derive(Default)]
pub struct Kakoune {
    session: Option<Session>,
    /// The note as Kakoune has it.
    text: String,
    state: State,
    /// The document's selection as it was left here, and whether it is reversed.
    known: (Range<usize>, bool),
    wait: Option<Duration>,
    composed: String,
}

/// Where each line starts, to turn offsets into places and back.
struct Lines<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    fn new(text: &'a str) -> Self {
        let after = text.bytes().enumerate().filter(|(_, byte)| *byte == b'\n').map(|(at, _)| at + 1);
        Self { text, starts: std::iter::once(0).chain(after).collect() }
    }

    /// Kakoune's text has one line feed more, which is at the end of the note.
    fn offset(&self, place: Place) -> usize {
        let start = self.starts.get(place.line).copied().unwrap_or(self.text.len());
        let mut at = (start + place.column).min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    fn place(&self, offset: usize) -> Place {
        let line = self.starts.partition_point(|start| *start <= offset) - 1;
        Place { line, column: offset - self.starts[line] }
    }

    /// The offset after the character at `offset`.
    fn after(&self, offset: usize) -> usize {
        offset + self.text[offset..].chars().next().map_or(0, char::len_utf8)
    }

    /// The offsets of a selection's anchor and cursor.
    fn ends(&self, selection: &Selection) -> (usize, usize) {
        (self.offset(selection.anchor), self.offset(selection.cursor))
    }

    /// What a selection covers. Nothing, if it is just the character under the cursor.
    fn range(&self, selection: &Selection) -> Range<usize> {
        let (anchor, cursor) = self.ends(selection);
        if anchor == cursor { cursor..cursor } else { anchor.min(cursor)..self.after(anchor.max(cursor)) }
    }

    /// The change of lines as a change of the note, which does not have the last line feed.
    fn change(&self, change: &Change) -> (Range<usize>, String) {
        let end = self.text.len();
        let start = |line: usize| self.starts.get(line).copied().unwrap_or(end + 1);
        let (from, to) = (start(change.lines.start), start(change.lines.end));
        let new = change.text.as_str();
        if to <= end {
            return (from..to, new.to_owned());
        }
        let without_last = new.strip_suffix('\n').unwrap_or(new);
        if from > end {
            // Lines after the last one.
            (end..end, if new.is_empty() { String::new() } else { format!("\n{without_last}") })
        } else if new.is_empty() && from > 0 {
            // The line before the last lines loses its line feed.
            (from - 1..end, String::new())
        } else {
            (from..end, without_last.to_owned())
        }
    }
}

/// What differs between two texts: a range in the old one, and what is there now.
fn difference<'a>(old: &str, new: &'a str) -> (Range<usize>, &'a str) {
    let same = |a: &mut dyn Iterator<Item = char>, b: &mut dyn Iterator<Item = char>| -> usize {
        a.zip(b).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum()
    };
    let start = same(&mut old.chars(), &mut new.chars());
    let end = same(&mut old[start..].chars().rev(), &mut new[start..].chars().rev());
    (start..old.len() - end, &new[start..new.len() - end])
}

/// A key as Kakoune writes it, from how Vim writes it.
fn key_name(key: &str) -> String {
    let Some(inner) = key.strip_prefix('<').and_then(|key| key.strip_suffix('>')) else {
        return typed_keys(key);
    };
    let mut name = inner;
    let (mut control, mut alt, mut shift) = (false, false, false);
    while let Some((modifier @ ("C" | "A" | "S"), rest)) = name.split_once('-').filter(|(_, r)| !r.is_empty())
    {
        match modifier {
            "C" => control = true,
            "A" => alt = true,
            _ => shift = true,
        }
        name = rest;
    }
    let mut name = match name {
        "Esc" => "esc".to_owned(),
        "CR" => "ret".into(),
        "BS" => "backspace".into(),
        "Del" => "del".into(),
        "Ins" => "ins".into(),
        _ if name.chars().count() > 1 => name.to_lowercase(),
        _ => name.to_owned(),
    };
    if name.chars().count() == 1 {
        if shift {
            name = shifted(&name);
            shift = false;
        }
        name = match name.as_str() {
            "<" => "lt".into(),
            ">" => "gt".into(),
            "-" => "minus".into(),
            "+" => "plus".into(),
            _ => name,
        };
    }
    let modifiers: String = [(control, "c-"), (alt, "a-"), (shift, "s-")]
        .into_iter()
        .filter_map(|(held, name)| held.then_some(name))
        .collect();
    format!("<{modifiers}{name}>")
}

/// The character on a key with Shift. With Alt held, the system does not say; it is taken for a US
/// keyboard.
fn shifted(key: &str) -> String {
    const PLAIN: &str = "`1234567890-=[]\\;',./";
    const SHIFTED: &str = "~!@#$%^&*()_+{}|:\"<>?";
    match PLAIN.find(key) {
        Some(at) => SHIFTED[at..at + 1].to_owned(),
        None => key.to_uppercase(),
    }
}

/// The keys that type `text`.
fn typed_keys(text: &str) -> String {
    text.replace('<', "<lt>").replace('\n', "<ret>").replace('\t', "<tab>").replace(' ', "<space>")
}

impl Kakoune {
    fn inserts(&self) -> bool {
        self.state.mode == "insert"
    }

    fn asks(&self) -> bool {
        self.state.mode == "prompt"
    }

    fn main(&self) -> Selection {
        self.state.selections.get(self.state.main).copied().unwrap_or_default()
    }

    /// Whether a key is the application's.
    fn leaves(&self, doc: &Document, key: &str) -> bool {
        if self.asks() {
            return false;
        }
        if let Some(control) = key.strip_prefix("<C-").and_then(|key| key.strip_suffix('>')) {
            let known = if self.inserts() { INSERT_CONTROLS } else { NORMAL_CONTROLS };
            return control.chars().count() != 1 || !known.contains(control);
        }
        if !self.inserts() {
            return false;
        }
        // Typed characters come as text, so that an input method can compose them.
        if !key.starts_with('<') || key == "<" {
            return true;
        }
        // In a list, these keys make and indent items.
        static ITEM: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^\s*(?:>\s*)*(?:[-*+]|\d+[.)])\s|^\s*>").unwrap());
        matches!(key, "<CR>" | "<Tab>" | "<S-Tab>")
            && self.state.selections.len() == 1
            && ITEM.is_match(&doc.text[doc.line_bounds(doc.cursor())])
    }

    /// Lets Kakoune do `run`, and then does it to the document.
    fn run(&mut self, doc: &mut Document, screen: &mut dyn Screen, run: impl FnOnce(&mut Session)) {
        self.sync(doc);
        let Some(session) = &mut self.session else { return };
        let (first, last) = (screen.row_at(0.), screen.row_at(1.));
        let lines = Lines::new(&doc.text);
        let (first, last) = (lines.place(first).line, lines.place(last).line);
        session.view(first, if last > first { last - first + 1 } else { ROWS });
        run(session);
        let viewed = self.state.mode == "next-key[view]";
        self.read(doc);
        if viewed {
            let rows = (last - first).max(1);
            let below = self.main().cursor.line.saturating_sub(self.state.top_line);
            screen.scroll_to_cursor((below as f32 / rows as f32).min(1.));
        }
        if self.state.save {
            screen.save();
        }
    }

    /// Takes what is new in Kakoune.
    fn read(&mut self, doc: &mut Document) {
        let Some(session) = &mut self.session else { return };
        let (state, wait) = session.read();
        self.wait = wait.filter(|wait| *wait < LONGEST_WAIT);
        self.state = state;
        if !self.asks() {
            self.composed.clear();
        }
        // What is typed at one go is undone at one go.
        if self.inserts() {
            doc.begin_group();
        }
        if !self.state.changes.is_empty() {
            let lines = Lines::new(&doc.text);
            let changes: Vec<_> = self.state.changes.iter().map(|change| lines.change(change)).collect();
            doc.apply(&changes, 0..0);
            self.text.clone_from(&doc.text);
        }
        if !self.inserts() {
            doc.end_group();
        }
        let (lines, main) = (Lines::new(&self.text), self.main());
        let (anchor, cursor) = lines.ends(&main);
        doc.selection = if self.inserts() { cursor..cursor } else { lines.range(&main) };
        doc.reversed = cursor < anchor && !doc.selection.is_empty();
        self.known = (doc.selection.clone(), doc.reversed);
    }
}

impl Mode for Kakoune {
    fn key(&mut self, doc: &mut Document, screen: &mut dyn Screen, key: &str) -> bool {
        self.sync(doc);
        if self.leaves(doc, key) {
            return false;
        }
        let key = key_name(key);
        self.run(doc, screen, |session| session.keys(&key));
        true
    }

    fn types(&self) -> bool {
        self.inserts() || self.asks()
    }

    fn typed(&mut self, doc: &mut Document, screen: &mut dyn Screen, text: &str) -> bool {
        // Kakoune does not know what was being composed.
        if let Some(composed) = doc.marked.take() {
            doc.apply(&[(composed.clone(), String::new())], composed.start..composed.start);
        }
        self.composed.clear();
        self.run(doc, screen, |session| session.keys(&typed_keys(text)));
        true
    }

    fn composing(&mut self, text: &str) -> bool {
        if self.asks() {
            self.composed = text.to_owned();
        }
        self.asks()
    }

    fn pasted(&mut self, doc: &mut Document, screen: &mut dyn Screen, text: &str) -> bool {
        self.run(doc, screen, |session| session.paste(text));
        true
    }

    fn sync(&mut self, doc: &mut Document) {
        // It is told when the text is composed.
        if doc.marked.is_some() {
            return;
        }
        let Some(session) = &mut self.session else {
            self.session = Session::open(&doc.text);
            self.text.clone_from(&doc.text);
            self.known = (0..0, false);
            if self.session.is_some() {
                let selection = (doc.selection.clone(), doc.reversed);
                self.read(doc);
                (doc.selection, doc.reversed) = selection;
                self.sync(doc);
            }
            return;
        };
        let changed = self.text != doc.text;
        if changed {
            let (range, new) = difference(&self.text, &doc.text);
            let lines = Lines::new(&self.text);
            session.replace(lines.place(range.start)..lines.place(range.end), new);
            self.text.clone_from(&doc.text);
        }
        let selection = (doc.selection.clone(), doc.reversed);
        if !changed && self.known == selection {
            return;
        }
        // After a change, Kakoune's cursors may already be where they belong.
        if changed {
            self.read(doc);
            if self.known == selection {
                return;
            }
        }
        let lines = Lines::new(&self.text);
        let (Range { start, end }, reversed) = selection;
        let last = if start == end { start } else { text::before(&self.text, end) };
        let (anchor, cursor) = if reversed { (last, start) } else { (start, last) };
        let selection = Selection { anchor: lines.place(anchor), cursor: lines.place(cursor) };
        if let Some(session) = &mut self.session {
            session.select(selection);
        }
        self.read(doc);
    }

    fn cursor(&self, doc: &Document) -> (usize, CursorShape) {
        if doc.marked.is_some() || self.session.is_none() {
            return (doc.cursor(), CursorShape::Bar);
        }
        let shape = if self.inserts() { CursorShape::Bar } else { CursorShape::Block };
        (Lines::new(&doc.text).offset(self.main().cursor), shape)
    }

    fn cursors(&self, doc: &Document) -> Vec<usize> {
        let lines = Lines::new(&doc.text);
        let others = self.state.selections.iter().enumerate().filter(|(i, _)| *i != self.state.main);
        others.map(|(_, selection)| lines.offset(selection.cursor)).collect()
    }

    fn blocks(&self, doc: &Document) -> Vec<Range<usize>> {
        let lines = Lines::new(&doc.text);
        // The document has the main one, but not while text is typed.
        let selections = self.state.selections.iter().enumerate();
        selections
            .filter(|(i, _)| *i != self.state.main || self.inserts())
            .map(|(_, selection)| lines.range(selection))
            .filter(|range| !range.is_empty())
            .collect()
    }

    fn wait(&self) -> Option<Duration> {
        self.wait
    }

    fn wake(&mut self, doc: &mut Document, screen: &mut dyn Screen) {
        self.run(doc, screen, |_| {});
    }

    fn panel(&self) -> Panel {
        let State { prompt, menu, info, .. } = &self.state;
        let line = prompt.clone().filter(|_| self.asks()).map(|prompt| Line {
            label: prompt.label,
            text: prompt.text,
            cursor: prompt.cursor,
            hint: prompt.hint,
            composed: self.composed.clone(),
        });
        let (menu, selected) = menu.clone().map_or_else(Default::default, |menu| (menu.items, menu.selected));
        let help = info.as_ref().map(|info| (info.title.clone(), info.lines.join("\n")));
        Panel { line, menu, selected, help }
    }

    fn status(&self) -> Status {
        let info = &self.state.mode_info;
        // One selection is nothing to tell.
        let info = info.strip_prefix("insert ").unwrap_or(info);
        let info = info.strip_prefix("1 sel").unwrap_or(info).trim();
        let State { message, error, .. } = &self.state;
        let message = message.clone().map(|text| (text, false));
        let shown = self.inserts() || self.state.mode == "normal";
        Status {
            state: if self.inserts() { "INS" } else { "SEL" }.into(),
            message: message.or_else(|| error.clone().map(|text| (text, true))),
            pending: if shown { info.into() } else { String::new() },
            error: None,
        }
    }

    fn leave(&mut self, doc: &mut Document) {
        doc.end_group();
        self.session = None;
    }
}

#[cfg(test)]
mod tests;
