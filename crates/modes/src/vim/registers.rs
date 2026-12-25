//! What all notes share in Vim mode: registers, macros and what was typed in prompts.

use super::{Input, Shape};
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub(super) struct Register {
    /// Whole lines end with a line break.
    pub text: String,
    pub shape: Shape,
}

#[derive(Default)]
pub(super) struct Shared {
    registers: HashMap<char, Register>,
    macros: HashMap<char, Vec<Input>>,
    last_macro: Option<char>,
    /// The text typed in the last insert mode.
    pub inserted: String,
    /// Oldest first.
    pub commands: Vec<String>,
    pub searches: Vec<String>,
}

thread_local! {
    static SHARED: RefCell<Shared> = RefCell::default();
}

pub(super) fn shared<T>(with: impl FnOnce(&mut Shared) -> T) -> T {
    SHARED.with_borrow_mut(with)
}

fn remember(past: &mut Vec<String>, text: &str) {
    past.retain(|old| old != text);
    if !text.is_empty() {
        past.push(text.to_owned());
    }
}

impl Shared {
    pub fn remember_command(&mut self, text: &str) {
        remember(&mut self.commands, text);
    }

    pub fn remember_search(&mut self, text: &str) {
        remember(&mut self.searches, text);
    }

    pub fn get(&self, name: char) -> Register {
        let plain =
            |text: Option<&String>| Register { text: text.cloned().unwrap_or_default(), shape: Shape::Chars };
        match name {
            '.' => plain(Some(&self.inserted)),
            ':' => plain(self.commands.last()),
            '/' => plain(self.searches.last()),
            _ => self.registers.get(&name.to_ascii_lowercase()).cloned().unwrap_or_default(),
        }
    }

    pub fn set(&mut self, name: char, register: Register) {
        self.registers.insert(name, register);
    }

    /// Keeps yanked or deleted text in the registers Vim keeps it in.
    pub fn keep(&mut self, name: Option<char>, yanked: bool, mut register: Register) {
        if register.shape == Shape::Lines && !register.text.ends_with('\n') {
            register.text.push('\n');
        }
        match name {
            Some('_') => return,
            Some(name) if name.is_ascii_alphanumeric() || "-+*".contains(name) => {
                if name.is_ascii_uppercase() {
                    let old = self.get(name);
                    if register.shape == Shape::Lines && !old.text.ends_with('\n') && !old.text.is_empty() {
                        register.text.insert(0, '\n');
                    }
                    register.text.insert_str(0, &old.text);
                    if old.shape == Shape::Lines {
                        register.shape = Shape::Lines;
                    }
                }
                self.set(name.to_ascii_lowercase(), register.clone());
            }
            _ if yanked => self.set('0', register.clone()),
            _ if register.text.contains('\n') => {
                for to in ('2'..='9').rev() {
                    let from = char::from(to as u8 - 1);
                    if let Some(older) = self.registers.get(&from).cloned() {
                        self.set(to, older);
                    }
                }
                self.set('1', register.clone());
            }
            _ => self.set('-', register.clone()),
        }
        self.set('"', register);
    }

    pub fn record(&mut self, name: char, inputs: Vec<Input>) {
        self.macros.insert(name.to_ascii_lowercase(), inputs);
        self.last_macro = Some(name);
    }

    /// The macro `name`; `@` is the last one played.
    pub fn recorded(&mut self, name: char) -> Option<Vec<Input>> {
        let name = if name == '@' { self.last_macro? } else { name.to_ascii_lowercase() };
        self.last_macro = Some(name);
        self.macros.get(&name).cloned()
    }
}
