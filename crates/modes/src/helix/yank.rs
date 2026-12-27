// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of
// the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
//! Registers, pasting and macros. See `commands.rs` for where this comes from.

use super::State;
use super::commands::*;
use super::registers::shared;
use super::select::line_bounds;
use helix_core::line_ending::get_line_ending_of_str;
use helix_core::{Range, Selection, Tendril, Transaction};
use std::borrow::Cow;

impl Context<'_> {
    pub fn read(&mut self, name: char) -> Vec<String> {
        let text = self.text();
        match name {
            '_' => Vec::new(),
            '#' => (1..=self.selection().len()).map(|i| i.to_string()).collect(),
            '.' => self.selection().fragments(text.slice(..)).map(Cow::into_owned).collect(),
            '+' | '*' => {
                // What was copied here can be more than one value.
                let copied = shared(|shared| shared.get(name));
                let Some(text) = self.screen.clipboard() else { return copied };
                if copied.join("\n") == text { copied } else { vec![text] }
            }
            _ => shared(|shared| shared.get(name)),
        }
    }

    pub fn write(&mut self, name: char, values: Vec<String>) -> bool {
        match name {
            '_' => return true,
            '#' | '.' => {
                self.fail(format!("Register {name} does not support writing"));
                return false;
            }
            '+' | '*' => self.screen.copy(&values.join("\n")),
            _ => {}
        }
        shared(|shared| shared.set(name, values));
        true
    }

    /// Adds a value to a history.
    pub fn push(&mut self, name: char, value: String) -> bool {
        let mut values = if matches!(name, '#' | '.') { Vec::new() } else { self.read(name) };
        values.insert(0, value);
        self.write(name, values)
    }

    pub fn fragments(&self) -> Vec<String> {
        self.selection().fragments(self.text().slice(..)).map(Cow::into_owned).collect()
    }

    pub fn yank_to(&mut self, register: char) {
        let values = self.fragments();
        let count = values.len();
        if self.write(register, values) {
            let s = if count == 1 { "" } else { "s" };
            self.say(format!("yanked {count} selection{s} to register {register}"));
        }
        self.exit_select_mode();
    }
}

pub fn select_register(cx: &mut Context) {
    cx.helix.next = Some(Next::Register);
}

pub fn insert_register(cx: &mut Context) {
    cx.helix.next = Some(Next::InsertRegister);
}

pub fn yank(cx: &mut Context) {
    cx.yank_to(cx.register.unwrap_or('"'));
}

pub fn yank_to_clipboard(cx: &mut Context) {
    cx.yank_to('+');
}

pub fn yank_main_to_clipboard(cx: &mut Context) {
    let selected = cx.selection().primary().fragment(cx.text().slice(..)).into_owned();
    cx.write('+', vec![selected]);
    cx.say("yanked primary selection to register +");
    cx.exit_select_mode();
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Paste {
    Before,
    After,
    Cursor,
}

impl Context<'_> {
    pub fn paste_values(&mut self, values: &[String], place: Paste) {
        let Some(last) = values.last() else { return };
        let count = self.count();
        // Whole lines go between lines.
        let lines = values.iter().any(|value| get_line_ending_of_str(value).is_some());
        let mut values = values.iter().chain(std::iter::repeat(last)).map(|value| value.repeat(count));
        let (text, selection) = (self.text(), self.selection().clone());
        let slice = text.slice(..);
        let (mut offset, mut ranges) = (0, Ranges::new());
        let transaction = Transaction::change_by_selection(&text, &selection, |range| {
            let at = match (place, lines) {
                (Paste::Before, true) => text.line_to_char(text.char_to_line(range.from())),
                (Paste::After, true) => line_bounds(slice, range).1,
                (Paste::Before, false) => range.from(),
                (Paste::After, false) => range.to(),
                (Paste::Cursor, _) => range.cursor(slice),
            };
            let value = values.next().unwrap_or_default();
            let (from, len) = (offset + at, value.chars().count());
            ranges.push(Range::new(from, from + len).with_direction(range.direction()));
            offset += len;
            (at, at, Some(value.into()))
        });
        self.apply(&if self.helix.state == State::Normal {
            transaction.with_selection(Selection::new(ranges, selection.primary_index()))
        } else {
            transaction
        });
        self.exit_select_mode();
    }

    pub fn paste(&mut self, register: char, place: Paste) {
        let values = self.read(register);
        self.paste_values(&values, place);
    }

    /// Pastes as a terminal does.
    pub fn paste_text(&mut self, text: &str) {
        let place = if self.helix.state == State::Normal { Paste::Before } else { Paste::Cursor };
        self.paste_values(&[text.replace("\r\n", "\n")], place);
    }

    pub fn replace_from(&mut self, register: char) {
        let values = self.read(register);
        let Some(last) = values.last() else { return };
        let count = self.count();
        let mut values = values.iter().chain(std::iter::repeat(last)).map(|value| value.repeat(count));
        let transaction = Transaction::change_by_selection(&self.text(), self.selection(), |range| {
            (range.from(), range.to(), values.next().map(Tendril::from))
        });
        self.apply(&transaction);
        self.exit_select_mode();
    }
}

pub fn paste_after(cx: &mut Context) {
    cx.paste(cx.register.unwrap_or('"'), Paste::After);
}

pub fn paste_before(cx: &mut Context) {
    cx.paste(cx.register.unwrap_or('"'), Paste::Before);
}

pub fn paste_clipboard_after(cx: &mut Context) {
    cx.paste('+', Paste::After);
}

pub fn paste_clipboard_before(cx: &mut Context) {
    cx.paste('+', Paste::Before);
}

pub fn replace_with_yanked(cx: &mut Context) {
    cx.replace_from(cx.register.unwrap_or('"'));
}

pub fn replace_with_clipboard(cx: &mut Context) {
    cx.replace_from('+');
}

/// A macro is text: `<esc>` for a key with a name.
pub fn record_macro(cx: &mut Context) {
    let Some((register, mut keys)) = shared(|shared| shared.recorded.take()) else {
        let register = cx.register.take().unwrap_or('@');
        shared(|shared| shared.recorded = Some((register, Vec::new())));
        return cx.say(format!("Recording to register [{register}]"));
    };
    // The key that ends it.
    keys.pop();
    let keys = keys.iter().map(|key| super::written(key)).collect();
    if cx.write(register, vec![keys]) {
        cx.say(format!("Recorded to register [{register}]"));
    }
}

fn parse_macro(text: &str) -> Vec<String> {
    let (mut keys, mut rest) = (Vec::new(), text);
    while let Some(c) = rest.chars().next() {
        let named = rest.strip_prefix('<').and_then(|named| {
            let end = named.char_indices().skip(1).find(|(_, c)| *c == '>')?.0;
            Some((&named[..end], &named[end + 1..]))
        });
        let (key, after) = named.unwrap_or(rest.split_at(c.len_utf8()));
        keys.push(match key {
            " " => "space".into(),
            "\n" => "ret".into(),
            "-" => "minus".into(),
            key => key.to_owned(),
        });
        rest = after;
    }
    keys
}

pub fn replay_macro(cx: &mut Context) {
    let register = cx.register.unwrap_or('@');
    if shared(|shared| shared.replayed.contains(&register)) {
        return cx.fail(format!(
            "Cannot replay from register [{register}] because already replaying from same register"
        ));
    }
    let values = cx.read(register);
    let [keys] = values.as_slice() else {
        return cx.fail(format!("Register [{register}] empty"));
    };
    let keys = parse_macro(keys);
    shared(|shared| shared.replayed.push(register));
    for key in (0..cx.count()).flat_map(|_| &keys) {
        cx.press(key);
    }
    shared(|shared| shared.replayed.pop());
}
