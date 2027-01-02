//! The Keyboard Shortcuts dialog: the commands and keys of the part of the window that had the
//! keyboard, or of the whole app, with a search box.
//!
//! It only shows them. "Customize in Settings" asks the workbench to open Settings › Shortcuts.

use crate::assets::Icon;
use crate::dialog::{CloseDialog, tab_inside};
use crate::keymap;
use crate::scrollbar::{gutter, scrollbar};
use crate::settings_dialog::field;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{ActiveTheme, Theme};
use crate::ui::{self, ButtonKind};
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, Render,
    ScrollHandle, SharedString, Subscription, Window, div, prelude::*, px,
};
use hackdesk_commands::hints::Place;
use hackdesk_commands::keys::{Overrides, resolve, shown};
use hackdesk_commands::{Command, all};

/// Keys that work inside a part of the window and belong to no command.
const WIDGET_KEYS: [(Place, &str, &str, &str); 6] = [
    (Place::Tabs, "Move tab focus", "← / → / Home / End", "Move focus without selecting a tab."),
    (Place::Tabs, "Select focused tab", "Enter", "Activate the focused tab."),
    (Place::Navigator, "Move tree focus", "↑ / ↓ / Home / End", "Move focus without opening a note."),
    (Place::Navigator, "Expand / collapse folder", "→ / ←", "Expand a folder or move to its parent."),
    (Place::Navigator, "Open focused tree item", "Enter", "Select a folder or open a note."),
    (Place::Navigator, "Find by name", "Type a name", "Focus the next matching tree item."),
];

pub enum ShortcutsDialogEvent {
    Close,
    /// Open Settings › Shortcuts.
    Customize,
}

/// One line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub label: SharedString,
    /// Where the keys work, or what they do.
    pub note: SharedString,
    pub keys: SharedString,
    /// The keys are shown without a box.
    plain: bool,
}

pub struct ShortcutsDialog {
    focus_handle: FocusHandle,
    search: Entity<TextField>,
    /// The part of the window that had the keyboard.
    region: Place,
    /// Only that part's commands are listed.
    current_only: bool,
    overrides: Overrides,
    character_keys: bool,
    scroll: ScrollHandle,
    _events: Subscription,
}

impl EventEmitter<ShortcutsDialogEvent> for ShortcutsDialog {}

impl ShortcutsDialog {
    pub fn new(place: Place, overrides: Overrides, character_keys: bool, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextField::new("", "Search keyboard shortcuts", cx).form_field());
        let _events = cx.subscribe(&search, |_, _, TextFieldEvent::Changed, cx| cx.notify());
        // The search box is part of the sidebar.
        let region = if place == Place::Finder { Place::Navigator } else { place };
        Self {
            focus_handle: cx.focus_handle(),
            search,
            region,
            current_only: true,
            overrides,
            character_keys,
            scroll: ScrollHandle::new(),
            _events,
        }
    }

    pub fn show_all(&mut self, all: bool, cx: &mut Context<Self>) {
        self.current_only = !all;
        cx.notify();
    }

    /// What the list shows.
    pub fn rows(&self, cx: &App) -> Vec<Row> {
        let query = self.search.read(cx).text().trim().to_lowercase();
        let platform = keymap::platform(cx);
        let commands = all().iter().filter(|c| crate::workbench::is_available(&c.id) && self.is_here(c));
        let commands = commands.filter_map(|command| {
            let keys = shown(command, &self.overrides, self.character_keys, platform);
            let words = format!(
                "{} {} {} {}",
                command.name(),
                command.description,
                command.keywords.join(" "),
                keys.as_deref().unwrap_or_default()
            );
            words.to_lowercase().contains(&query).then(|| Row {
                label: command.name().to_owned().into(),
                note: self.context(command).into(),
                keys: keys.map_or_else(|| self.without_keys(command).into(), Into::into),
                plain: false,
            })
        });
        let widgets = WIDGET_KEYS.into_iter().filter(|(region, label, keys, note)| {
            (!self.current_only || *region == self.region)
                && format!("{label} {note} {keys}").to_lowercase().contains(&query)
        });
        let widgets = widgets.map(|(_, label, keys, note)| Row {
            label: label.into(),
            note: note.into(),
            keys: keys.into(),
            plain: false,
        });
        let primary = if platform == keymap::Platform::Mac { "⌘" } else { "Ctrl+" };
        let here = !self.current_only || self.region == Place::Navigator;
        let workspaces = Row {
            label: "Go to Workspace".into(),
            note: "1: My Workspace · 2–9: pinned teams".into(),
            keys: format!("{primary}1…9").into(),
            plain: true,
        };
        let workspaces =
            (here && "go to workspace my workspace pinned teams".contains(&query)).then_some(workspaces);
        let hold =
            if platform == keymap::Platform::Mac { "Hold Cmd for hints" } else { "Hold Ctrl for hints" };
        let hold = Row {
            label: hold.into(),
            note: "Type a code. Enter activates focused buttons; Esc cancels.".into(),
            keys: "".into(),
            plain: true,
        };
        let hold = "hold keyboard navigation hints cmd ctrl".contains(&query).then_some(hold);
        commands.chain(widgets).chain(hold).chain(workspaces).collect()
    }

    /// Whether the list has a command, by the part of the window it belongs to.
    fn is_here(&self, command: &Command) -> bool {
        let scope = command.scope.as_str();
        !self.current_only
            || scope == "global"
            || match self.region {
                Place::Navigator | Place::Finder => scope == "navigator" || scope == "workspace",
                Place::Tabs | Place::Editor => scope == "editor",
                Place::Inspector => scope == "inspector",
            }
    }

    /// Where a command's keys work.
    fn context(&self, command: &Command) -> &'static str {
        let keys = resolve(command, &self.overrides, self.character_keys);
        match command.keyboard_context.as_deref() {
            Some("scroll") => "Non-editing UI",
            Some("region") => "Workbench",
            Some("character") if matches!(keys, Some("/" | "?")) => "Non-editing Workbench",
            _ => "App",
        }
    }

    /// What to show for a command no keys run: it may have had some.
    fn without_keys(&self, command: &Command) -> &'static str {
        let had = self.overrides.contains_key(&command.id) || command.keys.is_some();
        if had { "Disabled" } else { "Unassigned" }
    }

    fn region_name(&self) -> &'static str {
        match self.region {
            Place::Navigator | Place::Finder => "Sidebar",
            Place::Tabs => "Tabs",
            Place::Editor => "Editor",
            Place::Inspector => "Note Details",
        }
    }

    fn render_row(row: Row, cx: &App) -> impl IntoElement + use<> {
        let colors = cx.colors();
        let note = div().text_size(cx.theme().xs()).line_height(px(16.)).text_color(colors.text_subtle);
        let keys = div()
            .flex_none()
            .when(!row.plain, |d| {
                d.px(px(8.))
                    .py(px(4.))
                    .border_1()
                    .border_color(colors.border_default)
                    .rounded(px(Theme::RADIUS))
                    .bg(colors.background_muted)
            })
            .text_size(cx.theme().xs())
            .line_height(px(16.))
            .font_family(cx.theme().key_font())
            .child(row.keys);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(16.))
            .py(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_weight(FontWeight::MEDIUM).child(row.label))
                    .child(note.child(row.note)),
            )
            .child(keys)
    }

    /// The line at the edge of the list, which shows once there is more past it.
    fn edge(more: f32, cx: &App) -> gpui::Div {
        let color = cx.colors().border_subtle;
        div().absolute().left_0().right_0().h(px(1.)).bg(color).opacity((more / 16.).clamp(0., 1.))
    }
}

impl Focusable for ShortcutsDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl Render for ShortcutsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors().clone();
        let room = window.viewport_size();
        let rows = self.rows(cx);
        let above = f32::from(-self.scroll.offset().y);
        let below = f32::from(self.scroll.max_offset().y) - above;
        let empty = rows.is_empty().then(|| ui::subtle("No matching shortcuts.", cx));
        let rows: Vec<_> = rows.into_iter().map(|row| Self::render_row(row, cx)).collect();
        let current = format!("Current Region: {}", self.region_name());
        let choices = div()
            .flex()
            .gap(px(8.))
            .child(
                ui::toggle("current-region", current, self.current_only, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.show_all(false, cx))),
            )
            .child(
                ui::toggle("all-actions", "All Actions", !self.current_only, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.show_all(true, cx))),
            );
        let title = div()
            .ml(px(20.))
            .mr(px(48.))
            .mt(px(20.))
            .flex_none()
            .text_size(cx.theme().lg())
            .line_height(px(24.))
            .font_weight(FontWeight::BOLD)
            .text_color(colors.text_emphasize)
            .child("Keyboard Shortcuts");
        let header = div()
            .relative()
            .mt(px(16.))
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(12.))
            .px(px(20.))
            .pt(px(16.))
            .pb(px(12.))
            .child(field(&self.search, None, window, cx))
            .child(choices)
            .child(Self::edge(above, cx).bottom_0());
        let list = div()
            .relative()
            .mt(px(16.))
            .flex()
            .flex_col()
            .flex_shrink_1()
            .min_h_0()
            .child(
                div()
                    .id("shortcuts")
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .pl(px(20.))
                    .pr(px(20.) + gutter(cx))
                    .pb(px(16.))
                    .children(empty)
                    .children(rows),
            )
            .child(scrollbar("shortcuts-scrollbar", &self.scroll));
        let customize =
            ui::dialog_button("customize-shortcuts", None, "Customize in Settings", ButtonKind::Default, cx)
                .tab_index(0)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ShortcutsDialogEvent::Customize)));
        let footer = div()
            .relative()
            .mt(px(16.))
            .flex()
            .flex_none()
            .justify_end()
            .p(px(16.))
            .child(customize)
            .child(Self::edge(below, cx).top_0());
        let close = ui::icon_button("close-shortcuts", Icon::X, 24., 16, true, cx)
            .absolute()
            .top(px(16.))
            .right(px(16.))
            .tab_index(0)
            .focus_visible(ui::ringed(cx))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ShortcutsDialogEvent::Close)));
        ui::panel("shortcuts-dialog", cx)
            .key_context("Dialog")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &CloseDialog, _, cx| cx.emit(ShortcutsDialogEvent::Close)))
            .map(|panel| tab_inside(panel, &self.focus_handle))
            .relative()
            .w(px(720.).min(room.width - px(48.)))
            .max_h(px(760.).min(room.height - px(64.)))
            .flex()
            .flex_col()
            .text_size(cx.theme().sm())
            .line_height(px(20.))
            .child(title)
            .child(header)
            .child(list)
            .child(footer)
            .child(close)
    }
}
