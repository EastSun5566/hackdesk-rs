// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of
// the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
//! Helix's commands. They follow `helix-term/src/commands.rs` of Helix
//! (<https://github.com/helix-editor/helix>), so this file is under its license.

use super::keymap::{self, Found, aligned};
use super::registers::{Event, shared};
use super::yank::Paste;
use super::{Helix, State, character};
use crate::Screen;
use hackdesk_document::Document;
use helix_core::auto_pairs::AutoPairs;
use helix_core::movement::Movement;
use helix_core::textobject::TextObject;
use helix_core::{Range, Rope, Selection, SmallVec, Tendril, Transaction, match_brackets};
use std::sync::LazyLock;

pub type Command = fn(&mut Context);
pub type Ranges = SmallVec<[Range; 1]>;

/// Markdown's indent in Helix.
pub const INDENT: &str = "  ";
pub const TAB_WIDTH: usize = 4;

pub static PAIRS: LazyLock<AutoPairs> = LazyLock::new(|| {
    let pairs = [('(', ')'), ('{', '}'), ('[', ']'), ('"', '"'), ('\'', '\''), ('`', '`')];
    AutoPairs::new(pairs.iter().chain(&[('‘', '’'), ('«', '»'), ('“', '”')]))
});

/// What a command works on.
pub struct Context<'a> {
    pub helix: &'a mut Helix,
    pub doc: &'a mut Document,
    pub screen: &'a mut dyn Screen,
    pub count: Option<usize>,
    pub register: Option<char>,
}

/// What the key after a command is for.
#[derive(Clone)]
pub enum Next {
    Find {
        forward: bool,
        inclusive: bool,
        count: usize,
    },
    Replace,
    Register,
    InsertRegister,
    TextObject {
        kind: TextObject,
        count: usize,
    },
    SurroundAdd,
    SurroundReplace {
        count: usize,
    },
    /// Where the pairs are, and what was selected.
    SurroundReplaceWith {
        places: Vec<usize>,
        selection: Selection,
    },
    SurroundDelete {
        count: usize,
    },
}

/// A motion that `A-.` does again.
#[derive(Clone)]
pub enum Motion {
    Find { character: char, forward: bool, inclusive: bool, extend: bool, count: usize },
    Paragraph { forward: bool, extend: bool, count: usize },
    TextObject { name: char, kind: TextObject, count: usize },
}

impl Next {
    pub fn help(&self) -> Option<(String, String)> {
        const SURROUND: [(&str, &str); 6] = [
            ("m", "Nearest matching pair"),
            ("( or )", "Parentheses"),
            ("{ or }", "Curly braces"),
            ("< or >", "Angled brackets"),
            ("[ or ]", "Square brackets"),
            (" ", "... or any character"),
        ];
        const OBJECTS: [(&str, &str); 5] = [
            ("w", "Word"),
            ("W", "WORD"),
            ("p", "Paragraph"),
            ("m", "Closest surrounding pair"),
            (" ", "... or any character acting as a pair"),
        ];
        let registers = || {
            let list = shared(|shared| shared.list());
            aligned(&list.into_iter().map(|(name, about)| (name.to_string(), about)).collect::<Vec<_>>())
        };
        let (title, lines) = match self {
            Self::Find { .. } | Self::Replace => return None,
            Self::Register => ("Select register", registers()),
            Self::InsertRegister => ("Insert register", registers()),
            Self::TextObject { kind: TextObject::Around, .. } => ("Match around", aligned(&OBJECTS)),
            Self::TextObject { .. } => ("Match inside", aligned(&OBJECTS)),
            Self::SurroundAdd => ("Surround selections with", aligned(&SURROUND[1..])),
            Self::SurroundReplace { .. } => ("Replace surrounding pair of", aligned(&SURROUND)),
            Self::SurroundReplaceWith { .. } => ("Replace with a pair of", aligned(&SURROUND[1..])),
            Self::SurroundDelete { .. } => ("Delete surrounding pair of", aligned(&SURROUND)),
        };
        Some((title.to_owned(), lines))
    }
}

// Keys.

impl Context<'_> {
    pub fn count(&self) -> usize {
        self.count.unwrap_or(1).max(1)
    }

    pub fn extends(&self) -> bool {
        self.helix.state == State::Select
    }

    pub fn movement(&self) -> Movement {
        if self.extends() { Movement::Extend } else { Movement::Move }
    }

    /// The text, which is cheap to copy.
    pub fn text(&self) -> Rope {
        self.helix.rope.clone()
    }

    pub fn selection(&self) -> &Selection {
        &self.helix.selection
    }

    pub fn select(&mut self, selection: Selection) {
        self.helix.select(selection);
    }

    pub fn each(&mut self, change: impl FnMut(Range) -> Range) {
        self.select(self.selection().clone().transform(change));
    }

    pub fn apply(&mut self, transaction: &Transaction) {
        self.helix.apply(self.doc, transaction);
    }

    pub fn say(&mut self, message: impl Into<String>) {
        self.helix.message = Some((message.into(), false));
    }

    pub fn fail(&mut self, message: impl Into<String>) {
        self.helix.message = Some((message.into(), true));
    }

    pub fn exit_select_mode(&mut self) {
        if self.helix.state == State::Select {
            self.helix.state = State::Normal;
        }
    }

    /// Does what a key stands for.
    pub fn press(&mut self, key: &str) {
        if self.helix.prompt.is_some() {
            self.prompt_key(key);
        } else if let Some(next) = self.helix.next.take() {
            self.helix.keys.clear();
            self.answer(next, key);
        } else if self.helix.state == State::Insert {
            self.type_key(key);
        } else {
            self.command_key(key);
        }
    }

    pub fn command_key(&mut self, key: &str) {
        let digit = key.parse::<usize>().ok().filter(|_| key.len() == 1);
        if let Some(digit) = digit.filter(|digit| *digit > 0 || self.helix.count.is_some()) {
            let count = self.helix.count.unwrap_or(0) * 10 + digit;
            if count <= 100_000_000 {
                self.helix.count = Some(count);
            }
            return;
        }
        if key == "." && self.helix.keys.is_empty() {
            let count = self.helix.count.take().unwrap_or(1);
            (0..count).for_each(|_| self.repeat_last_insert());
            return;
        }
        if key == "esc" && !self.helix.keys.is_empty() {
            self.helix.keys.clear();
            self.helix.count = None;
            return;
        }
        self.helix.keys.push(key.to_owned());
        let sticky = self.helix.keys[0] == "Z";
        let found = keymap::find(self.helix.state, &self.helix.keys);
        if matches!(found, Found::Group) {
            return;
        }
        let keys = std::mem::take(&mut self.helix.keys);
        if sticky {
            self.helix.keys.push("Z".into());
        }
        (self.count, self.register) = (self.helix.count.take(), self.helix.register.take());
        if let Found::Command(command) = found {
            self.run(command);
            if self.helix.next.is_some() {
                self.helix.keys = keys;
            }
        }
    }

    pub fn run(&mut self, command: Command) {
        let from = self.helix.state;
        command(self);
        if from == State::Normal && self.helix.state == State::Insert {
            shared(|shared| shared.last_insert = (Some(command), Vec::new()));
        }
    }

    /// Does what a key does while text is typed.
    pub fn type_key(&mut self, key: &str) {
        shared(|shared| shared.last_insert.1.push(Event::Key(key.to_owned())));
        self.insert_key(key);
    }

    pub fn insert_key(&mut self, key: &str) {
        (self.count, self.register) = (None, None);
        match keymap::find(State::Insert, &[key.to_owned()]) {
            Found::Command(command) => {
                command(self);
                self.helix.indented &= matches!(key, "ret" | "C-j");
            }
            _ => {
                if let Some(c) = character(key) {
                    self.insert_char(c);
                    self.helix.indented = false;
                }
            }
        }
    }

    pub fn repeat_last_insert(&mut self) {
        let (command, events) = shared(|shared| shared.last_insert.clone());
        let Some(command) = command else { return };
        (self.count, self.register) = (None, None);
        command(self);
        for event in events {
            match event {
                Event::Key(key) => match self.helix.next.take() {
                    Some(next) => self.answer(next, &key),
                    None => self.insert_key(&key),
                },
                Event::Edit { before, after, text, place } => self.edit_at_cursors(|_, cursor, end| {
                    (cursor.saturating_sub(before), (cursor + after).min(end), text.clone(), place)
                }),
            }
        }
    }

    /// Does what a command waited for.
    pub fn answer(&mut self, next: Next, key: &str) {
        let typed = match key {
            "ret" => Some('\n'),
            "tab" => Some('\t'),
            _ => character(key),
        };
        let Some(c) = typed else {
            if let Next::SurroundReplaceWith { selection, .. } = next {
                self.select(selection);
            }
            return;
        };
        match next {
            Next::Find { forward, inclusive, count } => {
                let extend = self.extends();
                self.do_motion(Motion::Find { character: c, forward, inclusive, extend, count });
            }
            Next::Replace => self.replace_with(c),
            Next::Register => self.helix.register = Some(c),
            Next::InsertRegister => {
                if self.helix.state == State::Insert {
                    shared(|shared| shared.last_insert.1.push(Event::Key(key.to_owned())));
                }
                self.paste(c, Paste::Cursor);
            }
            Next::TextObject { kind, count } => self.do_motion(Motion::TextObject { name: c, kind, count }),
            Next::SurroundAdd => self.surround_with(c),
            Next::SurroundReplace { count } => {
                let Some(places) = self.pairs_around(c, count) else { return };
                let selection = self.selection().clone();
                let ranges: Ranges = places.iter().map(|at| Range::point(*at)).collect();
                self.select(Selection::new(ranges, selection.primary_index() * 2));
                self.helix.next = Some(Next::SurroundReplaceWith { places, selection });
            }
            Next::SurroundReplaceWith { places, selection } => {
                let (open, close) = match_brackets::get_pair(c);
                // Pairs can be in each other.
                let mut places: Vec<_> =
                    places.chunks(2).flat_map(|pair| [(pair[0], open), (pair[1], close)]).collect();
                places.sort_unstable();
                self.select(selection);
                let changes = places.into_iter().map(|(at, c)| (at, at + 1, Some(Tendril::from_iter([c]))));
                self.apply(&Transaction::change(&self.text(), changes));
                self.exit_select_mode();
            }
            Next::SurroundDelete { count } => {
                let Some(mut places) = self.pairs_around(c, count) else { return };
                places.sort_unstable();
                let changes = places.into_iter().map(|at| (at, at + 1, None));
                self.apply(&Transaction::change(&self.text(), changes));
                self.exit_select_mode();
            }
        }
    }
}
