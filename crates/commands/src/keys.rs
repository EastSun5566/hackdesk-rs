//! Which keys run a command: its own, or the ones the user picked in Settings.

use crate::{Command, all};
use hackdesk_settings::shortcut::{Platform, Shortcut, overlap, parse};
use std::collections::BTreeMap;

/// The keys the user picked, by command id. `none` turns a command's keys off.
pub type Overrides = BTreeMap<String, String>;

const BOTH: [Platform; 2] = [Platform::Mac, Platform::Other];

/// The keys that run `command`, as Settings writes them, or `None` when no key does.
/// `character_keys` is off when the user turned off `?`, `/` and Space.
pub fn resolve<'a>(command: &'a Command, overrides: &'a Overrides, character_keys: bool) -> Option<&'a str> {
    let chosen = overrides.get(&command.id).map(String::as_str);
    if chosen.is_none() && !character_keys && command.keyboard_context.as_deref() == Some("character") {
        return None;
    }
    let keys = chosen.or(command.keys.as_deref())?;
    // A default added after someone saved the same keys for another command yields to their choice.
    let taken = |other: &str| BOTH.into_iter().any(|p| overlap(other, keys, p));
    let taken = chosen.is_none() && overrides.iter().any(|(id, other)| *id != command.id && taken(other));
    (keys != "none" && !taken).then_some(keys)
}

/// The keys that run `command`, as people read them: `⇧⌘N` on a Mac, `Ctrl+Shift+N` elsewhere.
pub fn shown(
    command: &Command,
    overrides: &Overrides,
    character_keys: bool,
    platform: Platform,
) -> Option<String> {
    let keys = display(resolve(command, overrides, character_keys)?, platform);
    (!keys.is_empty()).then_some(keys)
}

/// Every combination in `config`, as people read it.
pub fn display(config: &str, platform: Platform) -> String {
    parse(config, platform).iter().map(|s| display_one(s, platform)).collect::<Vec<_>>().join(", ")
}

fn display_one(shortcut: &Shortcut, platform: Platform) -> String {
    let mac = platform == Platform::Mac;
    let modifiers = [
        (shortcut.ctrl, "⌃", "Ctrl"),
        (shortcut.alt, "⌥", "Alt"),
        (shortcut.shift, "⇧", "Shift"),
        (shortcut.meta, "⌘", "Meta"),
    ];
    let mut parts: Vec<String> = modifiers
        .into_iter()
        .filter(|(on, ..)| *on)
        .map(|(_, symbol, name)| if mac { symbol } else { name }.to_owned())
        .collect();
    parts.push(key_name(&shortcut.key));
    parts.join(if mac { "" } else { "+" })
}

fn key_name(key: &str) -> String {
    match key {
        "arrowdown" => "↓",
        "arrowleft" => "←",
        "arrowright" => "→",
        "arrowup" => "↑",
        "backspace" => "Backspace",
        "comma" => ",",
        "delete" => "Delete",
        "enter" => "Enter",
        "escape" => "Esc",
        "minus" => "-",
        "plus" => "+",
        "space" => "Space",
        "tab" => "Tab",
        key if key.chars().count() == 1 || is_function_key(key) => return key.to_uppercase(),
        key => key,
    }
    .to_owned()
}

fn is_function_key(key: &str) -> bool {
    key.strip_prefix('f').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The other commands that already use a combination in `config`, by name.
pub fn conflicts(id: &str, config: &str, overrides: &Overrides, platform: Platform) -> Vec<&'static str> {
    all()
        .iter()
        .filter(|c| c.id != id)
        .filter(|c| resolve(c, overrides, true).is_some_and(|keys| overlap(keys, config, platform)))
        .map(Command::name)
        .collect()
}
