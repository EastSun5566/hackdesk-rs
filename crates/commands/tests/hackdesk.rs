//! Compares every answer with the ones HackDesk gave (`answers.json`, `palette.json`): labels,
//! reasons, keys and hints for random window states. Covers HackDesk's `electron-actions.test.ts`,
//! `key-hints.test.ts`, `leader-keys.test.ts` and the palette's `items.test.ts`.

use hackdesk_commands::hints::{Options, Place, hints};
use hackdesk_commands::keys::{Overrides, conflicts, shown};
use hackdesk_commands::{Context, all, find, get, leader, palette};
use hackdesk_settings::shortcut::Platform;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Answer {
    context: Context,
    platform: String,
    character_shortcuts_enabled: bool,
    leader_space_enabled: bool,
    shortcuts: Overrides,
    reasons: HashMap<String, String>,
    labels: HashMap<String, String>,
    keys: Option<HashMap<String, String>>,
    hints: HashMap<String, Vec<(String, String)>>,
}

fn answers() -> Vec<Answer> {
    serde_json::from_str(include_str!("answers.json")).unwrap()
}

fn platform(answer: &Answer) -> Platform {
    if answer.platform == "darwin" { Platform::Mac } else { Platform::Other }
}

#[test]
fn labels_and_reasons_match_hackdesk() {
    for answer in answers() {
        for command in all() {
            let id = command.id.as_str();
            let reason = command.disabled_reason(&answer.context);
            assert_eq!(reason.as_deref(), answer.reasons.get(id).map(String::as_str), "{id}");
            let label = answer.labels.get(id).map_or(command.name(), String::as_str);
            assert_eq!(command.label(&answer.context), label, "{id}");
        }
    }
}

#[test]
fn keys_match_hackdesk() {
    for answer in answers() {
        let Some(keys) = &answer.keys else { continue };
        for command in all() {
            let actual =
                shown(command, &answer.shortcuts, answer.character_shortcuts_enabled, platform(&answer));
            assert_eq!(actual.as_ref(), keys.get(&command.id), "{}", command.id);
        }
    }
}

#[test]
fn hints_match_hackdesk() {
    let places = [
        ("navigator", Place::Navigator),
        ("finder", Place::Finder),
        ("tabs", Place::Tabs),
        ("editor", Place::Editor),
        ("inspector", Place::Inspector),
    ];
    for answer in answers() {
        let options = Options {
            context: &answer.context,
            overrides: &answer.shortcuts,
            platform: platform(&answer),
            character_keys: answer.character_shortcuts_enabled,
            leader_space: answer.leader_space_enabled,
        };
        for (name, place) in places {
            let actual: Vec<_> =
                hints(place, &options).into_iter().map(|h| (h.keys, h.label.to_owned())).collect();
            assert_eq!(actual, answer.hints[name], "{name}");
        }
    }
}

#[test]
fn the_palette_lists_what_hackdesk_lists() {
    #[derive(Deserialize)]
    struct Case {
        query: String,
        items: Vec<(String, String, String)>,
    }
    let context = &answers()[1].context;
    let cases: Vec<Case> = serde_json::from_str(include_str!("palette.json")).unwrap();
    // The export leaves out themes, settings pages and the account.
    let actions = |c: &hackdesk_commands::Command| {
        !["account", "settings", "appearance", "theme"].contains(&c.category.as_str())
    };
    for case in cases {
        let actual: Vec<_> = palette::items(&case.query, context, actions)
            .into_iter()
            .map(|i| {
                let id = if i.group == "Finder" { "finder" } else { &i.command.id };
                (i.group.to_owned(), id.to_owned(), i.title)
            })
            .collect();
        assert_eq!(actual, case.items, "{:?}", case.query);
    }
}

#[test]
fn the_palette_finds_themes_and_settings_only_while_searching() {
    let context = Context::default();
    assert!(palette::items("", &context, |_| true).iter().all(|i| i.command.category != "theme"));
    let found = palette::items("dracula", &context, |_| true);
    assert!(found.iter().any(|i| i.group == "Appearance" && i.command.id == "use-theme.dracula"));
}

#[test]
fn each_command_has_its_own_id_and_default_keys() {
    let mut ids = HashSet::new();
    for command in all() {
        assert!(ids.insert(&command.id), "{}", command.id);
        if let Some(keys) = &command.keys {
            let none = Vec::<&str>::new();
            assert_eq!(conflicts(&command.id, keys, &Overrides::new(), Platform::Mac), none);
        }
    }
    assert!(find("no-such-command").is_none());
}

fn level(path: &[&str], context: &Context) -> Option<leader::Level> {
    let path: Vec<String> = path.iter().map(|s| s.to_string()).collect();
    leader::level(&path, context, &Overrides::new(), true, Platform::Mac)
}

#[test]
fn the_leader_menu_lists_groups_then_commands_with_their_keys() {
    let context = Context { pane_count: 1, open_tab_count: 1, ..Context::default() };
    let top = level(&[], &context).unwrap();
    let keys: Vec<_> = top.items.iter().map(|i| i.key).collect();
    assert_eq!(keys, ["n", "t", "p", "g", "v", "a", "f", "k", "?", ","]);
    assert_eq!((top.items[0].label.as_str(), top.items[0].command), ("Note", None));

    let pane = level(&["p"], &context).unwrap();
    assert_eq!(pane.title, ["Commands", "Pane"]);
    let split = &pane.items[0];
    assert_eq!((split.command, split.shortcut.as_deref()), (Some("split-pane-right"), Some("⌘\\")));
    let zoom = pane.items.iter().find(|i| i.key == "z").unwrap();
    assert_eq!(zoom.label, "Zoom Pane");
    assert_eq!(zoom.disabled_reason.as_deref(), Some("Split the editor first."));
}

#[test]
fn the_leader_menu_has_no_level_past_a_command_or_an_unknown_letter() {
    let context = Context::default();
    assert_eq!(level(&["k"], &context), None);
    assert_eq!(level(&["q"], &context), None);
}

#[test]
fn a_saved_shortcut_keeps_keys_that_a_later_default_also_uses() {
    let overrides = Overrides::from([("refresh".into(), "mod+t".into())]);
    assert_eq!(shown(get("new-tab"), &overrides, true, Platform::Mac), None);
    assert_eq!(shown(get("refresh"), &overrides, true, Platform::Mac).as_deref(), Some("⌘T"));
}
