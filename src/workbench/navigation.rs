//! Holding ⌘ (Ctrl on Windows and Linux): after a moment each thing the keyboard can reach shows a code
//! (see [`crate::hints`]), and typing the code goes there. Tabs, folders and notes open; a button only
//! gets the keyboard, so that Enter presses it.
//!
//! Every shortcut begins the same way, so the codes wait until the key has been held alone, they use no
//! letter that a shortcut has, and any other key makes them go away and does what it always does.

use super::Workbench;
use crate::hints::{self, Destination, Layer, Scope, Target};
use crate::keymap::{self, Platform};
use crate::theme::{ActiveTheme, Theme};
use crate::ui;
use gpui::{
    AnyElement, App, Context, Div, FocusHandle, IntoElement, Keystroke, Modifiers, SharedString, Stateful,
    Subscription, Task, Window, div, prelude::*, px,
};
use hackdesk_commands::hints::Place;
use hackdesk_commands::navigation::letters;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

/// How long the key is held before the codes show, so that quick shortcuts never flash them.
pub const HINT_DELAY: Duration = Duration::from_millis(400);

/// What is kept between holds.
#[derive(Default)]
pub(super) struct Navigation {
    held: Option<Held>,
    /// The codes things had, for each list of them: a workspace, or a page of the settings.
    codes: HashMap<String, HashMap<String, String>>,
    /// The button that a code led to. It can have the keyboard until that goes elsewhere.
    reached: Option<(SharedString, FocusHandle)>,
}

/// The key is down.
struct Held {
    state: State,
    /// Keys, and the window losing the keyboard.
    _watch: [Subscription; 2],
}

enum State {
    /// The codes show when this ends.
    Waiting { _timer: Task<()> },
    Shown {
        layer: Rc<RefCell<Layer>>,
        list: String,
        /// What had the keyboard.
        origin: Option<FocusHandle>,
    },
    /// The codes are gone, or never came. Nothing happens until the key goes up.
    Over,
}

impl Workbench {
    /// Whether the codes of the workbench show.
    pub(super) fn shows_hints(&self) -> bool {
        self.hint_layer().is_some_and(|layer| layer.borrow().scope() == Scope::Workbench)
    }

    /// The hints that show: what each is for, its code and its shortcut.
    pub fn navigation_hints(&self) -> Vec<(String, String, Option<String>)> {
        self.hint_layer().map(|layer| layer.borrow().hints()).unwrap_or_default()
    }

    fn hint_layer(&self) -> Option<&Rc<RefCell<Layer>>> {
        match &self.navigation.held.as_ref()?.state {
            State::Shown { layer, .. } => Some(layer),
            _ => None,
        }
    }

    /// The keys held with others changed.
    pub(super) fn modifiers_changed(&mut self, held: Modifiers, window: &mut Window, cx: &mut Context<Self>) {
        let primary = match keymap::platform(cx) {
            Platform::Mac => Modifiers::command(),
            Platform::Other => Modifiers::control(),
        };
        if !primary.is_subset_of(&held) {
            self.end_hints(cx);
            self.navigation.held = None;
        } else if held != primary {
            self.hold(State::Over, window, cx);
        } else if self.navigation.held.is_none() && self.preferences.hold_hints {
            let _timer = cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(HINT_DELAY).await;
                this.update_in(cx, |this, window, cx| this.start_hints(window, cx)).ok();
            });
            self.hold(State::Waiting { _timer }, window, cx);
        }
    }

    fn hold(&mut self, state: State, window: &mut Window, cx: &mut Context<Self>) {
        self.end_hints(cx);
        if self.navigation.held.is_none() {
            let (this, handle) = (cx.weak_entity(), window.window_handle());
            let keys = cx.intercept_keystrokes(move |event, window, cx| {
                if window.window_handle() == handle {
                    this.update(cx, |this, cx| this.hint_key(&event.keystroke, window, cx)).ok();
                }
            });
            let active = cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.end_hints(cx);
                    this.navigation.held = None;
                }
            });
            self.navigation.held = Some(Held { state: State::Over, _watch: [keys, active] });
        }
        if let Some(held) = &mut self.navigation.held {
            held.state = state;
        }
    }

    /// Takes the codes away, or the wait for them, until the key goes up.
    pub(super) fn end_hints(&mut self, cx: &mut Context<Self>) {
        let Some(held) = &mut self.navigation.held else { return };
        if let State::Shown { layer, list, .. } = std::mem::replace(&mut held.state, State::Over) {
            let codes = std::mem::take(&mut layer.borrow_mut().codes);
            if !codes.is_empty() {
                self.navigation.codes.insert(list, codes);
            }
            Layer::hide(cx);
            cx.notify();
        }
    }

    fn start_hints(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let popup = self.menu.is_some()
            || self.switcher.is_some()
            || self.leader.is_some()
            || self.palette.is_some()
            || self.shortcuts_dialog.is_some()
            || self.dialog.is_some()
            || self.note_dialog.is_some();
        let settings = self.settings_dialog().map(|dialog| dialog.read(cx));
        let busy = settings.is_some_and(|dialog| dialog.is_busy());
        if popup || busy || cx.has_active_drag() {
            return self.hold(State::Over, window, cx);
        }
        let (scope, list) = match settings {
            Some(dialog) => (Scope::Settings, format!("settings:{}", dialog.page().label())),
            None => (Scope::Workbench, self.scope()),
        };
        // The editor has keys of its own, so there only the shortcuts of things show.
        let writes = scope == Scope::Workbench && self.editor_is_focused(window, cx);
        let characters = self.keyboard_navigation().character_shortcuts_enabled;
        let letters = match writes {
            true => Vec::new(),
            false => letters(keymap::platform(cx), &self.shortcut_overrides(), characters),
        };
        let before = self.navigation.codes.get(&list).filter(|_| !writes).cloned().unwrap_or_default();
        let origin = window.focused(cx);
        let layer = Layer::show(scope, letters, before, cx);
        self.hold(State::Shown { layer, list, origin }, window, cx);
        cx.notify();
    }

    /// A key while the primary one is held.
    fn hint_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let Some(layer) = self.hint_layer().cloned() else {
            // A shortcut, pressed before the codes showed.
            return self.end_hints(cx);
        };
        let others = Modifiers { platform: false, control: false, ..key.modifiers };
        let both = key.modifiers.platform && key.modifiers.control;
        let letter = key.key.chars().next().filter(|_| key.key.chars().count() == 1);
        let typed = !layer.borrow().typed.is_empty();
        match key.key.as_str() {
            _ if both || others != Modifiers::default() => return self.end_hints(cx),
            "escape" => self.end_hints(cx),
            "backspace" if typed => drop(layer.borrow_mut().typed.pop()),
            _ => {
                let Some(letter) = letter.filter(|letter| layer.borrow().leads_on(*letter)) else {
                    return self.end_hints(cx);
                };
                layer.borrow_mut().typed.push(letter);
                let destination = layer.borrow().destination();
                if let Some(destination) = destination {
                    self.end_hints(cx);
                    self.go_to(destination, window, cx);
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn go_to(&mut self, destination: Destination, window: &mut Window, cx: &mut Context<Self>) {
        match destination {
            // Runs on its own, as it may need the workbench.
            Destination::Run(run) => window.defer(cx, move |window, cx| run(window, cx)),
            Destination::Tab(after) => {
                let Some(dialog) = self.settings_dialog() else { return };
                window.focus(&dialog.read(cx).panel_focus(), cx);
                for _ in 0..=after {
                    window.focus_next(cx);
                }
            }
        }
    }

    /// Before a frame is drawn: the codes go when the keyboard went elsewhere.
    pub(super) fn follow_hints(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let held = self.navigation.held.as_ref();
        if let Some(State::Shown { layer, origin, .. }) = held.map(|held| &held.state) {
            layer.borrow_mut().start_frame();
            if *origin != window.focused(cx) {
                self.end_hints(cx);
            }
        }
        // A menu or dialog that the button opened gives the keyboard back to it.
        let covered = self.menu.is_some() || self.switcher.is_some() || self.dialog.is_some();
        if self.navigation.reached.as_ref().is_some_and(|(_, focus)| !covered && !focus.is_focused(window)) {
            self.navigation.reached = None;
        }
    }

    pub(super) fn render_hints(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let gone = Self::handler(cx, |this, _, cx| this.end_hints(cx));
        Some(hints::overlay(self.hint_layer()?.clone(), gone))
    }

    /// Something a code leads to.
    pub(super) fn target(
        &self,
        id: impl Into<SharedString>,
        reach: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Target {
        Target::new(id, Self::handler(cx, reach))
    }

    /// Makes `button` one that a code leads to. `command` is what it runs, for its shortcut.
    pub(super) fn reachable(
        &self,
        button: Stateful<Div>,
        id: impl Into<SharedString>,
        command: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id: SharedString = id.into();
        let reached = self.navigation.reached.as_ref().filter(|(of, _)| *of == id);
        let button = button.when_some(reached, |button, (_, focus)| {
            button.key_context("Button").track_focus(focus).focus_visible(ui::ringed(cx))
        });
        let target = self.target(
            id.clone(),
            move |this, window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                this.navigation.reached = Some((id.clone(), focus));
                cx.notify();
            },
            cx,
        );
        let keys = command.and_then(|command| self.keys(command, cx));
        button.children(target.keys(keys).mark(cx))
    }

    /// Whether a button whose id starts with `group` has the keyboard.
    pub(super) fn reached_in(&self, group: &str) -> bool {
        self.navigation.reached.as_ref().is_some_and(|(id, _)| id.starts_with(group))
    }

    /// The part of the window that the button with the keyboard is in.
    pub(super) fn reached_place(&self) -> Option<Place> {
        let places = [("note:", Place::Editor), ("pane:", Place::Tabs)];
        places.into_iter().find(|(group, _)| self.reached_in(group)).map(|(_, place)| place)
    }

    /// Beside the sidebar, which workspace each number opens.
    pub(super) fn render_workspace_numbers(&self, cx: &App) -> Option<AnyElement> {
        if !self.shows_hints() {
            return None;
        }
        let colors = cx.colors();
        let rows = self.numbered_workspaces(cx).into_iter().enumerate().map(|(i, (picture, name))| {
            let number = i + 1;
            let keys = if Self::is_mac(cx) { format!("⌘{number}") } else { format!("Ctrl+{number}") };
            let keys = div().text_size(cx.theme().xxs()).text_color(colors.text_subtle).child(keys);
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(32.))
                .px(px(6.))
                .child(picture)
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(keys)
        });
        let card = div()
            .absolute()
            .left(px(self.sidebar.width + 8.))
            .top(px(10.))
            .w(px(256.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(6.))
            .border_1()
            .border_color(colors.border_default)
            .rounded(px(Theme::RADIUS))
            .bg(colors.background_default)
            .shadow(ui::large_shadow())
            .children(rows);
        Some(gpui::deferred(card).with_priority(2).into_any_element())
    }
}
