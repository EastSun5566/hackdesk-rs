//! Settings › Shortcuts: the keyboard options, and the keys of every command, which a click records.

use super::SettingsDialog;
use super::parts::{Section, field, switch};
use crate::assets::Icon;
use crate::hints::Control;
use crate::keymap;
use crate::settings::{KeyboardNavigation, Update};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{ActiveTheme, Theme};
use crate::ui::{self, ButtonKind};
use gpui::{AnyElement, App, Context, Entity, KeystrokeEvent, Subscription, Window, div, prelude::*, px};
use hackdesk_commands::keys::{conflicts, display, shown};
use hackdesk_commands::{Command, all, find};
use hackdesk_settings::shortcut::{Platform, is_reserved, is_valid_custom};

const GROUPS: [(&str, &str, &str); 6] = [
    ("create", "Create", "Clear custom create shortcuts"),
    ("navigation", "Navigation", "Clear custom navigation shortcuts"),
    ("view", "View", "Clear custom view shortcuts"),
    ("note", "Note", "Clear custom note shortcuts"),
    ("folder", "Folder", "Clear custom folder shortcuts"),
    ("app", "App", "Clear custom app shortcuts"),
];

pub(super) struct Shortcuts {
    filter: Entity<TextField>,
    /// The command whose keys are being recorded; every key goes there meanwhile.
    recording: Option<(&'static str, Subscription)>,
    /// Why the last keys pressed cannot be used.
    problem: Option<String>,
}

impl Shortcuts {
    pub fn new(events: &mut Vec<Subscription>, cx: &mut Context<SettingsDialog>) -> Self {
        let filter = cx.new(|cx| TextField::new("", "Search shortcuts", cx).form_field());
        events.push(cx.subscribe(&filter, |_, _, TextFieldEvent::Changed, cx| cx.notify()));
        Self { filter, recording: None, problem: None }
    }
}

/// The commands that can have keys and match `filter`, in the page's order, each with the number of
/// its group among the groups that have any.
pub(super) fn listed(filter: &str) -> Vec<(usize, &'static Command)> {
    grouped(|command| words(command).contains(filter))
        .into_iter()
        .enumerate()
        .flat_map(|(i, (_, commands))| commands.into_iter().map(move |command| (i, command)))
        .collect()
}

/// What the filter looks in.
fn words(command: &Command) -> String {
    let keywords = command.keywords.join(" ");
    format!("{} {} {} {keywords}", command.name(), command.description, command.category).to_lowercase()
}

type Group = (&'static str, &'static str, &'static str);

fn grouped(matches: impl Fn(&Command) -> bool) -> Vec<(Group, Vec<&'static Command>)> {
    let in_group = |group: &str| {
        let here = |c: &&Command| c.category == group && crate::workbench::is_available(&c.id) && matches(c);
        all().iter().filter(here).collect::<Vec<_>>()
    };
    GROUPS
        .iter()
        .map(|group| (*group, in_group(group.0)))
        .filter(|(_, commands)| !commands.is_empty())
        .collect()
}

/// The keys pressed, as settings write them: `mod+shift+n`. `None` for a modifier alone.
fn recorded(event: &KeystrokeEvent, platform: Platform) -> Option<String> {
    let keystroke = &event.keystroke;
    let modifiers = keystroke.modifiers;
    let key = match keystroke.key.as_str() {
        "" | "shift" | "control" | "alt" | "platform" | "function" | "fn" | "cmd" => return None,
        "up" => "arrowup",
        "down" => "arrowdown",
        "left" => "arrowleft",
        "right" => "arrowright",
        "," => "comma",
        "-" => "minus",
        "+" => "plus",
        " " => "space",
        key => key,
    };
    let mac = platform == Platform::Mac;
    let held = [
        (if mac { modifiers.platform } else { modifiers.control }, "mod"),
        (mac && modifiers.control, "ctrl"),
        (!mac && modifiers.platform, "meta"),
        (modifiers.alt, "alt"),
        (modifiers.shift, "shift"),
    ];
    let mut parts: Vec<&str> = held.iter().filter(|(held, _)| *held).map(|(_, name)| *name).collect();
    parts.push(key);
    Some(parts.join("+"))
}

impl SettingsDialog {
    pub(super) fn clear_shortcut_filter(&mut self, cx: &mut Context<Self>) {
        self.shortcuts.filter.update(cx, |field, cx| field.set_text("", cx));
    }

    pub(super) fn is_recording(&self) -> bool {
        self.shortcuts.recording.is_some()
    }

    pub(super) fn stop_recording(&mut self, cx: &mut Context<Self>) {
        self.shortcuts.recording = None;
        self.shortcuts.problem = None;
        cx.notify();
    }

    /// Why the last keys pressed for a command cannot be used.
    pub fn shortcut_problem(&self) -> Option<&str> {
        self.shortcuts.problem.as_deref()
    }

    /// Takes the next keys pressed as the keys of a command.
    pub fn record_shortcut(&mut self, id: &'static str, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, _, cx| {
            cx.stop_propagation();
            this.update(cx, |this, cx| this.take_keys(event, cx)).ok();
        });
        self.shortcuts.problem = None;
        self.shortcuts.recording = Some((id, keys));
        cx.notify();
    }

    fn take_keys(&mut self, event: &KeystrokeEvent, cx: &mut Context<Self>) {
        let Some((id, _)) = self.shortcuts.recording else { return };
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => return self.stop_recording(cx),
            "backspace" | "delete" => {
                self.set_shortcut(id, Some("none"), cx);
                return self.stop_recording(cx);
            }
            _ => {}
        }
        let platform = keymap::platform(cx);
        let Some(keys) = recorded(event, platform) else { return };
        let taken = conflicts(id, &keys, &self.settings.shortcuts, platform);
        self.shortcuts.problem = if !is_valid_custom(&keys) {
            Some(if is_reserved(&keys) {
                "This shortcut is reserved by the editor or operating system.".into()
            } else {
                "Use a shortcut with a modifier key.".into()
            })
        } else if !taken.is_empty() {
            Some(format!("{} is already assigned to {}.", display(&keys, platform), taken.join(", ")))
        } else {
            self.set_shortcut(id, Some(&keys), cx);
            return self.stop_recording(cx);
        };
        cx.notify();
    }

    /// Gives a command other keys, or its own again with `None`.
    fn set_shortcut(&mut self, id: &str, keys: Option<&str>, cx: &mut Context<Self>) {
        let mut shortcuts = self.settings.shortcuts.clone();
        match keys {
            Some(keys) => shortcuts.insert(id.to_owned(), keys.to_owned()),
            None => shortcuts.remove(id),
        };
        self.shortcuts.problem = None;
        self.save(Update { shortcuts: Some(shortcuts), ..Update::default() }, cx);
    }

    fn set_navigation(&mut self, change: impl FnOnce(&mut KeyboardNavigation), cx: &mut Context<Self>) {
        let mut navigation = self.settings.keyboard_navigation.clone();
        change(&mut navigation);
        self.save(Update { keyboard_navigation: Some(navigation), ..Update::default() }, cx);
    }

    pub(super) fn shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let colors = cx.colors().clone();
        let navigation = self.settings.keyboard_navigation.clone();
        let set = |change: fn(&mut Self, bool, &mut Context<Self>), cx: &Context<Self>| {
            let this = cx.weak_entity();
            move |on: bool, _: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| change(this, on, cx)).ok();
            }
        };
        let characters =
            set(|this, on, cx| this.set_navigation(|n| n.character_shortcuts_enabled = on, cx), cx);
        let hints = set(|this, on, cx| this.set_navigation(|n| n.key_hints_visible = on, cx), cx);
        let leader = set(|this, on, cx| this.prefer(|p| p.leader_space = on, cx), cx);
        let hold = set(|this, on, cx| this.prefer(|p| p.hold_hints = on, cx), cx);
        let hold_label = match crate::keymap::platform(cx) {
            crate::keymap::Platform::Mac => "Hold ⌘ to show navigation hints",
            crate::keymap::Platform::Other => "Hold Ctrl to show navigation hints",
        };
        let keyboard = Section::new("Keyboard")
            .revert(
                "Reset keyboard options to defaults",
                cx.listener(|this, _, _, cx| {
                    this.set_navigation(|n| *n = KeyboardNavigation::default(), cx);
                    this.prefer(
                        |p| {
                            p.leader_space = true;
                            p.hold_hints = true;
                        },
                        cx,
                    );
                }),
            )
            .row(switch(
                "Enable ?, / and Space outside text editing",
                None,
                navigation.character_shortcuts_enabled,
                characters,
                cx,
            ))
            .row(switch("Show key hints", None, navigation.key_hints_visible, hints, cx))
            .row(switch("Space opens the leader menu", None, self.preferences.leader_space, leader, cx))
            .row(switch(hold_label, None, self.preferences.hold_hints, hold, cx));

        let problem = self.shortcuts.problem.clone().map(|problem| {
            div()
                .mt(px(28.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(Theme::RADIUS))
                .border_1()
                .border_color(colors.destructive_default.opacity(0.6))
                .bg(colors.destructive_default.opacity(0.1))
                .text_color(colors.destructive_default)
                .child(problem)
        });
        let search = div()
            .flex_none()
            .child(field(&self.shortcuts.filter, Some(Icon::Search), window, cx))
            .children(problem);

        let platform = keymap::platform(cx);
        let filter = self.shortcuts.filter.read(cx).text().trim().to_lowercase();
        let keys_of = |command: &Command| {
            shown(command, &self.settings.shortcuts, navigation.character_shortcuts_enabled, platform)
        };
        let groups = grouped(|command| {
            let keys = keys_of(command).unwrap_or_default().to_lowercase();
            format!("{} {keys}", words(command)).contains(&filter)
        });
        let groups = groups.into_iter().map(|((id, name, clears), commands)| {
            let rows = commands.into_iter().map(|command| {
                let own = self.settings.shortcuts.get(&command.id);
                let shows = keys_of(command).unwrap_or_else(|| {
                    if own.is_some_and(|keys| keys == "none") { "Disabled" } else { "Unassigned" }.into()
                });
                self.shortcut_row(command, shows, own.is_some(), cx)
            });
            Section::new(name)
                .revert(clears, cx.listener(move |this, _, _, cx| this.clear_group(id, cx)))
                .flush_all(rows.collect::<Vec<_>>())
                .render(cx)
        });
        let groups: Vec<_> = groups.collect();
        [keyboard.render(cx), search.into_any_element()].into_iter().chain(groups).collect()
    }

    fn clear_group(&mut self, group: &str, cx: &mut Context<Self>) {
        let mut shortcuts = self.settings.shortcuts.clone();
        shortcuts.retain(|id, _| find(id).is_none_or(|command| command.category != group));
        self.shortcuts.problem = None;
        self.save(Update { shortcuts: Some(shortcuts), ..Update::default() }, cx);
    }

    fn shortcut_row(
        &self,
        command: &'static Command,
        shows: String,
        changed: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let id = command.id.as_str();
        let recording = self.shortcuts.recording.as_ref().is_some_and(|(of, _)| *of == id);
        let shows = if recording { "Press keys…".into() } else { shows };
        let recorder = ui::button(("record", index_of(id)), shows, ButtonKind::Default, cx)
            .px(px(12.))
            .min_w(px(112.))
            .control(cx)
            .when(recording, |b| b.border_color(colors.focus_ring).bg(colors.background_selected))
            .on_click(cx.listener(move |this, _, _, cx| this.record_shortcut(id, cx)));
        let reset = ui::icon_button(("reset-shortcut", index_of(id)), Icon::RotateCcw, 32., 14, changed, cx)
            .when(changed, |b| {
                b.control(cx)
                    .focus_visible(ui::ringed(cx))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_shortcut(id, None, cx)))
            });
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .py(px(8.))
            .pl(px(16.))
            .pr(px(8.))
            .child(div().flex_1().min_w_0().truncate().child(command.name()))
            .child(recorder)
            .child(reset)
    }
}

fn index_of(id: &str) -> usize {
    all().iter().position(|command| command.id == id).unwrap_or(0)
}
