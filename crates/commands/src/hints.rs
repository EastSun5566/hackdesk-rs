//! The line of keys at the bottom of the window: the few most worth knowing where focus is.

use crate::keys::{Overrides, shown};
use crate::{Context, get};
use hackdesk_settings::shortcut::Platform;

/// Where keyboard focus is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Place {
    #[default]
    Navigator,
    /// The note search box in the sidebar.
    Finder,
    Tabs,
    Editor,
    /// Note details.
    Inspector,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hint {
    pub keys: String,
    pub label: &'static str,
}

enum Spec {
    /// Keys built into a part of the window.
    Keys(&'static str),
    /// Whichever keys open the leader menu here.
    Leader,
    /// A command's keys.
    Command(&'static str),
}

use Spec::{Command, Keys, Leader};

fn specs(place: Place) -> &'static [(Spec, &'static str)] {
    match place {
        Place::Navigator => &[
            (Keys("↑ ↓"), "Move"),
            (Keys("↵"), "Open"),
            (Leader, "Commands"),
            (Command("search-notes"), "Search"),
            (Command("new-note"), "New note"),
        ],
        Place::Finder => &[
            (Keys("Type"), "Filter notes"),
            (Keys("↑ ↓"), "Move"),
            (Keys("↵"), "Open"),
            (Keys("Esc"), "Clear, then back to the tree"),
        ],
        Place::Tabs => &[
            (Keys("← →"), "Move"),
            (Keys("↵"), "Select"),
            (Leader, "Commands"),
            (Command("close-tab"), "Close"),
            (Command("split-pane-right"), "Split right"),
        ],
        Place::Editor => &[
            (Leader, "Commands"),
            (Command("hackdesk.palette.show"), "Palette"),
            (Command("open-quick-open"), "Open note"),
            (Command("save-note"), "Save"),
            (Command("find-in-note"), "Find"),
        ],
        Place::Inspector => &[
            (Keys("Tab"), "Next field"),
            (Keys("Esc"), "Close"),
            (Command("focus-next-region"), "Next area"),
            (Leader, "Commands"),
        ],
    }
}

/// What decides the keys shown, besides where focus is.
pub struct Options<'a> {
    pub context: &'a Context,
    pub overrides: &'a Overrides,
    pub platform: Platform,
    /// Whether `?`, `/` and Space work outside text.
    pub character_keys: bool,
    /// Off, the leader menu is offered by its shortcut rather than Space.
    pub leader_space: bool,
}

/// The keys to show where focus is. Commands that cannot run now, or have no keys, are left out.
pub fn hints(place: Place, options: &Options) -> Vec<Hint> {
    let command_keys = |id: &str| {
        let keys = shown(get(id), options.overrides, options.character_keys, options.platform)?;
        keys.split(", ").next().map(str::to_owned)
    };
    let space =
        options.character_keys && options.leader_space && matches!(place, Place::Navigator | Place::Tabs);
    specs(place)
        .iter()
        .filter_map(|(spec, label)| {
            let keys = match spec {
                Keys(keys) => keys.to_string(),
                // Space opens the leader menu where it is not typed.
                Leader if space => "Space".into(),
                Leader => command_keys("open-leader-menu")?,
                Command(id) if get(id).disabled_reason(options.context).is_some() => return None,
                Command(id) => command_keys(id)?,
            };
            Some(Hint { keys, label })
        })
        .collect()
}
