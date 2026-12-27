//! What all notes share in Helix mode: registers, macros and what `.` does again.

use super::commands::{Command, Motion};
use std::cell::RefCell;
use std::collections::HashMap;

/// What was done while text was typed.
#[derive(Clone, Debug)]
pub enum Event {
    Key(String),
    /// The editor replaced `before` characters before the cursor and `after` after it, and put the
    /// cursor at `place` in the new text.
    Edit {
        before: usize,
        after: usize,
        text: String,
        place: usize,
    },
}

pub struct Shared {
    /// The values of each register, the newest first where they are a history.
    registers: HashMap<char, Vec<String>>,
    /// The register that `n` searches for.
    pub searched: char,
    /// The macro that is recorded: its register, and the keys so far.
    pub recorded: Option<(char, Vec<String>)>,
    /// The registers of the macros that run.
    pub replayed: Vec<char>,
    pub last_motion: Option<Motion>,
    /// How typing began, and what was typed.
    pub last_insert: (Option<Command>, Vec<Event>),
}

thread_local! {
    static SHARED: RefCell<Shared> = RefCell::new(Shared {
        registers: HashMap::new(),
        searched: '/',
        recorded: None,
        replayed: Vec::new(),
        last_motion: None,
        last_insert: (None, Vec::new()),
    });
}

pub fn shared<T>(with: impl FnOnce(&mut Shared) -> T) -> T {
    SHARED.with_borrow_mut(with)
}

impl Shared {
    pub fn get(&self, name: char) -> Vec<String> {
        self.registers.get(&name).cloned().unwrap_or_default()
    }

    pub fn set(&mut self, name: char, values: Vec<String>) {
        self.registers.insert(name, values);
    }

    pub fn clear(&mut self, name: Option<char>) -> bool {
        match name {
            Some(name) => self.registers.remove(&name).is_some(),
            None => {
                self.registers.clear();
                true
            }
        }
    }

    pub fn record(&mut self, key: &str) {
        if let Some((_, keys)) = &mut self.recorded {
            keys.push(key.to_owned());
        }
    }

    /// The registers, and what they start with.
    pub fn list(&self) -> Vec<(char, String)> {
        let first = |values: &Vec<String>| {
            let line = values.first().and_then(|value| value.lines().next());
            line.unwrap_or("<empty>").to_owned()
        };
        let named = self.registers.iter().filter(|(name, _)| !matches!(name, '*' | '+'));
        let mut list: Vec<_> = named.map(|(name, values)| (*name, first(values))).collect();
        list.sort_unstable();
        let special = [
            ('_', "<empty>"),
            ('#', "<selection indices>"),
            ('.', "<selection contents>"),
            ('+', "<system clipboard>"),
        ];
        list.extend(special.map(|(name, about)| (name, about.to_owned())));
        list
    }
}
