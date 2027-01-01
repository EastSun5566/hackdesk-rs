//! The line at the bottom in Helix mode: `:` with its commands, and the patterns that select.

use super::commands::Context;
use super::keymap::aligned;
use super::registers::shared;
use super::yank::{Paste, yank_main_to_clipboard};
use super::{change, motion, select};
use crate::{Line, Panel};
use helix_core::{Selection, fuzzy::fuzzy_match, movement::Direction, selection};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    Command,
    Search(Direction),
    Select,
    Split,
    Keep,
    Remove,
}

pub struct Prompt {
    ask: Ask,
    /// The register with what was asked before.
    register: char,
    text: String,
    cursor: usize,
    /// Which older text it shows.
    older: Option<usize>,
    /// What the text can become, and which of that it is.
    menu: Vec<String>,
    selected: Option<usize>,
    /// The selection before.
    before: Selection,
    /// What it searches for so far.
    pub searched: Option<regex::Regex>,
    /// What an input method composes.
    pub composed: String,
}

type Typed = fn(&mut Context, &[&str]) -> Result<(), String>;

struct Typable {
    name: &'static str,
    aliases: &'static [&'static str],
    about: &'static str,
    run: Typed,
}

const COMMANDS: &[Typable] = &[
    Typable {
        name: "clear-register",
        aliases: &[],
        about: "Clear given register. If no argument is provided, clear all registers.",
        run: clear_register,
    },
    Typable {
        name: "clipboard-paste-after",
        aliases: &[],
        about: "Paste system clipboard after selections.",
        run: |cx, _| {
            cx.paste('+', Paste::After);
            Ok(())
        },
    },
    Typable {
        name: "clipboard-paste-before",
        aliases: &[],
        about: "Paste system clipboard before selections.",
        run: |cx, _| {
            cx.paste('+', Paste::Before);
            Ok(())
        },
    },
    Typable {
        name: "clipboard-paste-replace",
        aliases: &[],
        about: "Replace selections with content of system clipboard.",
        run: |cx, _| {
            cx.replace_from('+');
            Ok(())
        },
    },
    Typable {
        name: "clipboard-yank",
        aliases: &[],
        about: "Yank main selection into system clipboard.",
        run: |cx, _| {
            yank_main_to_clipboard(cx);
            Ok(())
        },
    },
    Typable {
        name: "echo",
        aliases: &[],
        about: "Prints the given arguments to the statusline.",
        run: |cx, words| {
            cx.say(words.join(" "));
            Ok(())
        },
    },
    Typable { name: "goto", aliases: &["g"], about: "Goto line number.", run: goto },
    Typable { name: "sort", aliases: &[], about: "Sort ranges in selection.", run: sort },
    Typable { name: "write", aliases: &["w"], about: "Save the note.", run: write },
];

fn clear_register(cx: &mut Context, words: &[&str]) -> Result<(), String> {
    let [name] = words else {
        shared(|shared| shared.clear(None));
        cx.say("All registers cleared");
        return Ok(());
    };
    let mut characters = name.chars();
    let (Some(register), None) = (characters.next(), characters.next()) else {
        return Err(format!("Invalid register {name}"));
    };
    if !shared(|shared| shared.clear(Some(register))) {
        return Err(format!("Register {register} not found"));
    }
    cx.say(format!("Register {register} cleared"));
    Ok(())
}

fn goto(cx: &mut Context, words: &[&str]) -> Result<(), String> {
    let line = words.first().ok_or("Line number required")?;
    cx.count = Some(line.parse().map_err(|_| "Invalid line number")?);
    motion::goto_line(cx);
    Ok(())
}

fn sort(cx: &mut Context, words: &[&str]) -> Result<(), String> {
    if cx.selection().len() == 1 {
        return Err("Sorting requires multiple selections. Hint: split selection first".into());
    }
    let has = |long: &str, short: &str| words.contains(&long) || words.contains(&short);
    change::sort_contents(cx, has("--reverse", "-r"), has("--insensitive", "-i"));
    Ok(())
}

fn write(cx: &mut Context, words: &[&str]) -> Result<(), String> {
    if !words.is_empty() {
        return Err("a note cannot be saved under another name here".into());
    }
    cx.screen.run(crate::Command::Save);
    Ok(())
}

fn typable(name: &str) -> Option<&'static Typable> {
    COMMANDS.iter().find(|command| command.name == name || command.aliases.contains(&name))
}

impl Prompt {
    pub fn new(ask: Ask, register: char, before: Selection) -> Self {
        let mut prompt = Self {
            ask,
            register: if ask == Ask::Command { ':' } else { register },
            text: String::new(),
            cursor: 0,
            older: None,
            menu: Vec::new(),
            selected: None,
            before,
            searched: None,
            composed: String::new(),
        };
        prompt.complete();
        prompt
    }

    fn history(&self) -> Vec<String> {
        shared(|shared| shared.get(self.register))
    }

    /// Looks up what the text can become.
    fn complete(&mut self) {
        self.selected = None;
        self.menu = match self.ask {
            Ask::Command if !self.text.contains(' ') => {
                let names = COMMANDS.iter().map(|command| command.name);
                fuzzy_match(&self.text, names, false).into_iter().map(|(name, _)| name.to_owned()).collect()
            }
            Ask::Search(_) => {
                let mut texts = self.history();
                texts.retain(|text| text.starts_with(&self.text));
                texts.sort_unstable();
                texts.dedup();
                texts
            }
            _ => Vec::new(),
        };
    }

    fn set(&mut self, text: String) {
        self.cursor = text.len();
        self.text = text;
    }

    fn insert(&mut self, text: &str) {
        self.text.insert_str(self.cursor, text);
        self.cursor += text.len();
    }

    fn before_cursor(&self) -> usize {
        self.text[..self.cursor].grapheme_indices(true).next_back().map_or(0, |(at, _)| at)
    }

    fn after_cursor(&self) -> usize {
        self.cursor + self.text[self.cursor..].graphemes(true).next().map_or(0, str::len)
    }

    fn word_before(&self) -> usize {
        self.text[..self.cursor].unicode_word_indices().next_back().map_or(0, |(at, _)| at)
    }

    fn word_after(&self) -> usize {
        let after = &self.text[self.cursor..];
        self.cursor + after.unicode_word_indices().next().map_or(after.len(), |(at, word)| at + word.len())
    }

    fn delete(&mut self, from: usize, to: usize) {
        self.text.replace_range(from..to, "");
        self.cursor = from;
    }

    /// Goes through the menu.
    fn step(&mut self, forward: bool) {
        let len = self.menu.len();
        if len == 0 {
            return;
        }
        let selected = match self.selected {
            Some(selected) if forward => (selected + 1) % len,
            Some(selected) => (selected + len - 1) % len,
            None if forward => 0,
            None => len - 1,
        };
        self.selected = Some(selected);
        self.set(self.menu[selected].clone());
    }

    /// Goes through what was asked before.
    fn recall(&mut self, older: bool) {
        let history = self.history();
        let index = match (self.older, older) {
            (None, true) => Some(0),
            (Some(index), true) => Some((index + 1).min(history.len().saturating_sub(1))),
            (index, false) => index.and_then(|index| index.checked_sub(1)),
        };
        if let Some(text) = index.and_then(|index| history.get(index)) {
            self.set(text.clone());
            self.older = index;
        }
        self.complete();
    }

    pub fn panel(&self) -> Panel {
        let label = match self.ask {
            Ask::Command => ":",
            Ask::Search(_) => "search:",
            Ask::Select => "select:",
            Ask::Split => "split:",
            Ask::Keep => "keep:",
            Ask::Remove => "remove:",
        };
        let hint = self.history().into_iter().next();
        let command = self.text.split(' ').next().filter(|_| self.ask == Ask::Command).and_then(typable);
        let about = command.map(|command| {
            let aliases = command.aliases.iter().map(|alias| ("Aliases:", *alias)).collect::<Vec<_>>();
            [command.about.to_owned(), aligned(&aliases)].join("\n").trim_end().to_owned()
        });
        Panel {
            line: Some(Line {
                label: label.into(),
                text: self.text.clone(),
                cursor: self.cursor,
                hint: hint.unwrap_or_default(),
                composed: self.composed.clone(),
            }),
            menu: self.menu.clone(),
            selected: self.selected,
            about,
            help: None,
        }
    }
}

impl Context<'_> {
    pub fn type_in_prompt(&mut self, text: &str) {
        let Some(prompt) = &mut self.helix.prompt else { return };
        prompt.insert(text);
        prompt.complete();
        self.preview();
    }

    pub fn prompt_key(&mut self, key: &str) {
        let Some(prompt) = &mut self.helix.prompt else { return };
        match key {
            "esc" | "C-c" => return self.close_prompt(),
            "ret" | "C-j" => return self.submit(),
            "left" | "C-b" => prompt.cursor = prompt.before_cursor(),
            "right" | "C-f" => prompt.cursor = prompt.after_cursor(),
            "home" | "C-a" => prompt.cursor = 0,
            "end" | "C-e" => prompt.cursor = prompt.text.len(),
            "A-b" | "C-left" => prompt.cursor = prompt.word_before(),
            "A-f" | "C-right" => prompt.cursor = prompt.word_after(),
            "tab" => {
                prompt.step(true);
                return self.preview();
            }
            "S-tab" => {
                prompt.step(false);
                return self.preview();
            }
            "up" | "C-p" => prompt.recall(true),
            "down" | "C-n" => prompt.recall(false),
            _ => {
                match key {
                    // An empty line has nothing more to delete.
                    "backspace" | "S-backspace" | "C-h" if prompt.text.is_empty() => {
                        return self.close_prompt();
                    }
                    "backspace" | "S-backspace" | "C-h" => {
                        prompt.delete(prompt.before_cursor(), prompt.cursor)
                    }
                    "del" | "C-d" => prompt.delete(prompt.cursor, prompt.after_cursor()),
                    "C-w" | "A-backspace" | "C-backspace" => {
                        prompt.delete(prompt.word_before(), prompt.cursor)
                    }
                    "A-d" | "A-del" | "C-del" => prompt.delete(prompt.cursor, prompt.word_after()),
                    "C-u" => prompt.delete(0, prompt.cursor),
                    "C-k" => prompt.text.truncate(prompt.cursor),
                    _ => match super::character(key) {
                        Some(c) => prompt.insert(c.encode_utf8(&mut [0; 4])),
                        None => return,
                    },
                }
                prompt.complete();
            }
        }
        self.preview();
    }

    fn close_prompt(&mut self) {
        if let Some(prompt) = self.helix.prompt.take() {
            self.select(prompt.before);
        }
    }

    /// Shows what the pattern would select.
    fn preview(&mut self) {
        let Some(Prompt { ask, text, before, .. }) = &self.helix.prompt else { return };
        let (ask, text, before) = (*ask, text.clone(), before.clone());
        self.select(before);
        // A pattern that is not finished can be wrong.
        let found = !text.is_empty() && self.look_for(ask, &text).is_ok();
        let searched = (found && matches!(ask, Ask::Search(_))).then(|| {
            let any_case = if text.chars().any(char::is_uppercase) { "" } else { "i" };
            regex::Regex::new(&format!("(?m{any_case}){text}")).ok()
        });
        if let Some(prompt) = &mut self.helix.prompt {
            prompt.searched = searched.flatten();
        }
    }

    /// Selects with a pattern. An error is what to say about it.
    fn look_for(&mut self, ask: Ask, pattern: &str) -> Result<(), String> {
        if ask == Ask::Command {
            return Ok(());
        }
        let regex = select::pattern(pattern)?;
        let text = self.text();
        let text = text.slice(..);
        let (selected, nothing) = match ask {
            Ask::Command => return Ok(()),
            Ask::Search(direction) => {
                self.search_for(&regex, direction, false);
                return Ok(());
            }
            Ask::Select => (selection::select_on_matches(text, self.selection(), &regex), "nothing selected"),
            Ask::Split => (Some(selection::split_on_matches(text, self.selection(), &regex)), ""),
            Ask::Keep | Ask::Remove => {
                let remove = ask == Ask::Remove;
                let kept = selection::keep_or_remove_matches(text, self.selection(), &regex, remove);
                (kept, "no selections remaining")
            }
        };
        self.select(selected.ok_or(nothing)?);
        Ok(())
    }

    fn submit(&mut self) {
        let Some(prompt) = self.helix.prompt.take() else { return };
        let Prompt { ask, register, text, before, .. } = prompt;
        self.select(before.clone());
        let last = shared(|shared| shared.get(register)).into_iter().next().unwrap_or_default();
        // Nothing typed is what was asked last.
        let text = if text.is_empty() { last.clone() } else { text };
        if text.is_empty() {
            return;
        }
        if text != last {
            self.push(register, text.clone());
        }
        let done = if ask == Ask::Command {
            self.run_typed(&text)
        } else {
            if matches!(ask, Ask::Search(_)) {
                shared(|shared| shared.searched = register);
            }
            self.push_jump_to(before);
            self.look_for(ask, &text)
        };
        if let Err(error) = done {
            self.fail(error);
        }
    }

    fn run_typed(&mut self, text: &str) -> Result<(), String> {
        let words: Vec<_> = text.split_whitespace().collect();
        let Some((name, rest)) = words.split_first() else { return Ok(()) };
        // Just a number is a line.
        if name.parse::<usize>().is_ok() && rest.is_empty() {
            return goto(self, &words);
        }
        let command = typable(name).ok_or_else(|| format!("no such command: '{name}'"))?;
        (command.run)(self, rest).map_err(|error| format!("'{name}': {error}"))
    }
}
