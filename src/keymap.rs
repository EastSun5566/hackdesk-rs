//! Keys that run commands. The command table (`hackdesk-commands`) names each command's keys, and
//! Settings can change them; this module gives them to GPUI as bindings for one action, [`Run`].
//!
//! Commands belong to the workbench. A part of the window that has focus, such as the editor or a
//! dialog, sees a key first. `?`, `/` and Space are typed in text, so they run commands elsewhere
//! only.

use crate::settings::KeyboardNavigation;
use gpui::{Action, App, Global, KeyBinding, KeyBindingContextPredicate};
use hackdesk_commands::keys::{Overrides, resolve};
pub use hackdesk_settings::shortcut::Platform;
use hackdesk_settings::shortcut::{Shortcut, parse};

/// Runs the command with this id.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = workbench, no_json)]
pub struct Run(pub &'static str);

/// Shows My Workspace (1) or a pinned team (2 to 9).
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = workbench, no_json)]
pub struct GoToWorkspace(pub usize);

struct Os(Platform);

impl Global for Os {}

/// The platform whose keys and window frame the app uses: the one it runs on, unless a test chose
/// another with [`set_platform`].
pub fn platform(cx: &App) -> Platform {
    let this = if cfg!(target_os = "macos") { Platform::Mac } else { Platform::Other };
    cx.try_global::<Os>().map_or(this, |os| os.0)
}

/// Uses another platform's keys and window frame. Call it before opening a window.
pub fn set_platform(platform: Platform, cx: &mut App) {
    cx.set_global(Os(platform));
}

/// Binds every key: each view's own, then the commands'. Bindings made before go away.
/// `leader_space` is whether Space opens the leader menu.
pub fn bind(overrides: &Overrides, navigation: &KeyboardNavigation, leader_space: bool, cx: &mut App) {
    let platform = platform(cx);
    cx.clear_key_bindings();
    crate::bind_view_keys(cx);
    let everywhere = predicate("Workbench");
    let outside_text =
        predicate("Workbench && !Editor && !TextField && !Menu && !Leader && !Switcher && !Dialog");
    let characters = navigation.character_shortcuts_enabled;
    for command in hackdesk_commands::all() {
        let Some(keys) = resolve(command, overrides, characters) else { continue };
        let context = match command.keyboard_context.as_deref() {
            Some("character") => &outside_text,
            _ => &everywhere,
        };
        for shortcut in parse(keys, platform) {
            for keystrokes in keystrokes(&shortcut) {
                let run = Box::new(Run(&command.id));
                match KeyBinding::load(&keystrokes, run, Some(context.clone()), false, None, cx) {
                    Ok(binding) => cx.bind_keys([binding]),
                    Err(error) => eprintln!("cannot bind {keystrokes}: {error}"),
                }
            }
        }
    }
    let primary = if platform == Platform::Mac { "cmd" } else { "ctrl" };
    for number in 1..=9 {
        let keys = format!("{primary}-{number}");
        let go = Box::new(GoToWorkspace(number));
        let binding = KeyBinding::load(&keys, go, Some(everywhere.clone()), false, None, cx);
        cx.bind_keys([binding.expect("valid keys")]);
    }
    if characters && leader_space {
        cx.bind_keys([KeyBinding::new(
            "space",
            Run("open-leader-menu"),
            // Space presses a button.
            Some("Workbench && !Button && !Editor && !TextField && !Menu && !Leader && !Switcher && !Dialog"),
        )]);
    }
}

fn predicate(source: &str) -> std::rc::Rc<KeyBindingContextPredicate> {
    KeyBindingContextPredicate::parse(source).expect("a valid key context").into()
}

/// How GPUI writes a shortcut. Shift with a symbol key arrives as the symbol it types (`shift-\` is
/// `|` on a US keyboard), so those get both forms.
fn keystrokes(shortcut: &Shortcut) -> Vec<String> {
    let key = match shortcut.key.as_str() {
        "arrowleft" => "left",
        "arrowright" => "right",
        "arrowup" => "up",
        "arrowdown" => "down",
        "comma" => ",",
        "minus" => "-",
        "plus" => "+",
        key => key,
    };
    let with = |shift: bool, key: &str| {
        let mut text = String::new();
        for (on, name) in
            [(shortcut.ctrl, "ctrl-"), (shortcut.alt, "alt-"), (shift, "shift-"), (shortcut.meta, "cmd-")]
        {
            if on {
                text.push_str(name);
            }
        }
        text + key
    };
    let mut all = vec![with(shortcut.shift, key)];
    if shortcut.shift
        && let Some(typed) = shifted(key)
    {
        all.push(with(false, typed));
    }
    all
}

/// What Shift types with a symbol key on a US keyboard.
fn shifted(key: &str) -> Option<&'static str> {
    Some(match key {
        "\\" => "|",
        "[" => "{",
        "]" => "}",
        "," => "<",
        "." => ">",
        "/" => "?",
        ";" => ":",
        "'" => "\"",
        "`" => "~",
        "-" => "_",
        "=" => "+",
        _ => return None,
    })
}
