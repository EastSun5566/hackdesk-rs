//! The leader menu: Space, then a letter or two, runs a command. Groups take one letter and their
//! commands a second, so Space N N makes a note.

use crate::keys::{Overrides, shown};
use crate::{Context, get};
use hackdesk_settings::shortcut::Platform;
use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Debug, Deserialize)]
struct Entry {
    key: String,
    /// The command it runs; a group has none.
    command: Option<String>,
    #[serde(default)]
    label: String,
    #[serde(default)]
    items: Vec<Entry>,
}

static ENTRIES: LazyLock<Vec<Entry>> =
    LazyLock::new(|| serde_json::from_str(include_str!("leader.json")).expect("leader.json"));

/// One line of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub key: &'static str,
    pub label: String,
    /// The command it runs. A group has none, and opens the next level.
    pub command: Option<&'static str>,
    /// The command's own keys, so the menu teaches them too.
    pub shortcut: Option<String>,
    pub disabled_reason: Option<String>,
}

/// The menu after typing some letters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Level {
    /// `Commands`, then the groups opened.
    pub title: Vec<&'static str>,
    pub items: Vec<Item>,
}

/// The menu at `path`, the letters typed so far, or `None` when they lead to no menu.
pub fn level(
    path: &[String],
    context: &Context,
    overrides: &Overrides,
    character_keys: bool,
    platform: Platform,
) -> Option<Level> {
    let mut entries: &'static [Entry] = &ENTRIES;
    let mut title = vec!["Commands"];
    for key in path {
        let group = entries.iter().find(|e| e.key == *key && e.command.is_none())?;
        entries = &group.items;
        title.push(&group.label);
    }
    let items = entries.iter().map(|entry| match &entry.command {
        None => Item {
            key: &entry.key,
            label: entry.label.clone(),
            command: None,
            shortcut: None,
            disabled_reason: None,
        },
        Some(id) => {
            let command = get(id);
            let shortcut = shown(command, overrides, character_keys, platform);
            Item {
                key: &entry.key,
                label: command.label(context).to_owned(),
                command: Some(id),
                shortcut: shortcut.and_then(|keys| keys.split(", ").next().map(str::to_owned)),
                disabled_reason: command.disabled_reason(context).map(|r| r.into_owned()),
            }
        }
    });
    Some(Level { title, items: items.collect() })
}
