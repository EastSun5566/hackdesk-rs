//! Quick Open, the command palette and the folder picker: one search box over a list.
//!
//! An outline of HackDesk's `WorkbenchPicker`:
//! - Quick Open (Cmd-P) lists the notes opened lately. Typing ranks notes with
//!   [`fuzzy`](crate::search::fuzzy), by title and then by folder, and adds the folders that match.
//!   Each group shows at most [`RESULT_LIMIT`] rows.
//! - The command palette (Cmd-K) lists the commands this port can run. One that cannot run now says
//!   why.
//! - Move Note and Move Folder list the folders, Root first.
//! - Up and Down move the selection, Enter chooses it, Escape closes the list. Escape in a Quick
//!   Open opened from the command palette goes back to the commands.
//!
//! The rows ([`results`]) are plain data, so tests can check them without a window.

use crate::assets::Icon;
use crate::keymap::Platform;
use crate::scrollbar::{self, scrollbar};
use crate::search::fuzzy::{FuzzySearch, SearchFields};
use crate::search::highlight::find_match_ranges;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{ActiveTheme, Theme};
use crate::tree::{Sort, Tree};
use crate::ui;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyBinding, MouseButton, Render, ScrollHandle, Subscription, Window, actions, div, prelude::*, px,
};
use hackdesk_commands::keys::{Overrides, shown};

actions!(palette, [SelectPrevious, SelectNext, Choose, Dismiss]);

/// The palette's key bindings.
pub fn bind_keys(cx: &mut App) {
    let context = Some("Palette");
    cx.bind_keys([
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("ctrl-p", SelectPrevious, Some("Palette && mac")),
        KeyBinding::new("ctrl-n", SelectNext, Some("Palette && mac")),
        KeyBinding::new("enter", Choose, context),
        KeyBinding::new("escape", Dismiss, context),
    ]);
}

/// HackDesk shows at most this many notes, and as many folders.
pub const RESULT_LIMIT: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    QuickOpen,
    Commands,
    /// The folders to move a note into, by the note's id.
    MoveNote(String),
    /// The folders to move a folder into, by its id.
    MoveFolder(String),
}

/// What a result opens or runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A note, by id.
    Note(String),
    /// A folder, by id; `None` is the root.
    Folder(Option<String>),
    /// A command, by id.
    Command(&'static str),
    /// Moves a note, by id, into a folder; `None` is the root.
    MoveNote(String, Option<String>),
    MoveFolder(String, Option<String>),
    /// Shows what was typed in the sidebar's search.
    Finder(String),
}

/// What the lists are made from, as it was when the palette opened.
#[derive(Clone, Default)]
pub struct Source {
    pub tree: Tree,
    /// Notes opened lately, newest first.
    pub recent: Vec<String>,
    pub workspace: String,
    pub open_note: Option<String>,
    pub context: hackdesk_commands::Context,
    pub overrides: Overrides,
    pub character_keys: bool,
    pub mac: bool,
}

/// One row of the results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// The heading of the row's group, such as "Notes".
    pub group: &'static str,
    pub icon: Option<Icon>,
    pub title: String,
    /// The note's folder, the folder's path, or why a command cannot run now.
    pub detail: String,
    pub shortcut: Option<String>,
    pub disabled: bool,
    /// The note that is open.
    pub current: bool,
    pub target: Target,
}

/// The rows for `query`, grouped as the palette shows them.
pub fn results(mode: &Mode, query: &str, source: &Source) -> Vec<Item> {
    match mode {
        Mode::QuickOpen if query.trim().is_empty() => recent(source),
        Mode::QuickOpen => {
            let mut items = notes(source, query);
            items.extend(
                folders(&source.tree, query)
                    .into_iter()
                    .take(RESULT_LIMIT)
                    .map(|folder| folder.item("Folders", Target::Folder)),
            );
            items
        }
        Mode::Commands => commands(source, query),
        Mode::MoveNote(note) => {
            let to = |folder| Target::MoveNote(note.clone(), folder);
            folders(&source.tree, query).into_iter().map(|f| f.item("Move to", to)).collect()
        }
        Mode::MoveFolder(moved) => {
            let to = |folder| Target::MoveFolder(moved.clone(), folder);
            // A folder cannot go inside itself.
            let inside = |id: Option<&str>| source.tree.path(id).iter().any(|f| f.id == *moved);
            let folders = folders(&source.tree, query).into_iter();
            folders.filter(|f| !inside(f.id.as_deref())).map(|f| f.item("Move to", to)).collect()
        }
    }
}

fn recent(source: &Source) -> Vec<Item> {
    let notes = source.recent.iter().filter_map(|id| source.tree.note(id));
    notes
        .take(RESULT_LIMIT)
        .map(|note| Item {
            group: "Recent notes",
            icon: Some(Icon::History),
            title: note.title.clone(),
            detail: source.workspace.clone(),
            shortcut: None,
            disabled: false,
            current: source.open_note.as_ref() == Some(&note.id),
            target: Target::Note(note.id.clone()),
        })
        .collect()
}

/// A folder's names from the outermost: `Work / Planning`.
fn label(tree: &Tree, folder: Option<&str>) -> String {
    tree.path(folder).iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(" / ")
}

fn notes(source: &Source, query: &str) -> Vec<Item> {
    let mut notes: Vec<_> = source.tree.notes.iter().collect();
    notes.sort_by(|a, b| Sort::UpdatedNewest.compare(a, b));
    let places: Vec<String> = notes.iter().map(|n| label(&source.tree, n.folder.as_deref())).collect();
    let search = FuzzySearch::new(notes.iter().zip(&places).map(|(note, place)| SearchFields {
        primary: vec![note.title.as_str()],
        // "Root" is shown for a note at the root, but not searched.
        secondary: Some(place.as_str()).filter(|p| !p.is_empty()).into_iter().collect(),
    }));
    let found = search.search(query).into_iter().take(RESULT_LIMIT);
    found
        .map(|i| {
            let place = if places[i].is_empty() { "Root" } else { &places[i] };
            Item {
                group: "Notes",
                icon: Some(ui::note_icon(notes[i].kind)),
                title: notes[i].title.clone(),
                detail: format!("{} · {place}", source.workspace),
                shortcut: None,
                disabled: false,
                current: source.open_note.as_ref() == Some(&notes[i].id),
                target: Target::Note(notes[i].id.clone()),
            }
        })
        .collect()
}

struct FoundFolder {
    id: Option<String>,
    name: String,
    label: String,
    notes: usize,
}

impl FoundFolder {
    fn item(self, group: &'static str, target: impl Fn(Option<String>) -> Target) -> Item {
        let detail = match self.notes {
            0 => self.label,
            1 => format!("{} · 1 note", self.label),
            n => format!("{} · {n} notes", self.label),
        };
        Item {
            group,
            icon: Some(Icon::Folder),
            title: self.name,
            detail,
            shortcut: None,
            disabled: false,
            current: false,
            target: target(self.id),
        }
    }
}

/// The root, then every folder, ranked by name and path.
fn folders(tree: &Tree, query: &str) -> Vec<FoundFolder> {
    let count = |id: Option<&str>| tree.notes.iter().filter(|n| n.folder.as_deref() == id).count();
    let root = FoundFolder { id: None, name: "Root".into(), label: "Root".into(), notes: count(None) };
    let mut all: Vec<Option<FoundFolder>> = vec![Some(root)];
    all.extend(tree.folders.iter().map(|f| {
        Some(FoundFolder {
            id: Some(f.id.clone()),
            name: f.name.clone(),
            label: label(tree, Some(&f.id)),
            notes: count(Some(&f.id)),
        })
    }));
    let search = FuzzySearch::new(
        all.iter()
            .flatten()
            .map(|f| SearchFields { primary: vec![&f.name, &f.label], secondary: Vec::new() }),
    );
    search.search(query).into_iter().filter_map(|i| all[i].take()).collect()
}

fn commands(source: &Source, query: &str) -> Vec<Item> {
    let platform = if source.mac { Platform::Mac } else { Platform::Other };
    let found = hackdesk_commands::palette::items(query, &source.context, |command| {
        crate::workbench::is_available(&command.id)
    });
    found
        .into_iter()
        .map(|found| {
            let reason = found.command.disabled_reason(&source.context);
            let shortcut = shown(found.command, &source.overrides, source.character_keys, platform);
            let finder = found.group == "Finder";
            Item {
                group: found.group,
                icon: Icon::named(&found.command.icon),
                title: found.title,
                disabled: reason.is_some(),
                detail: reason.map(Into::into).unwrap_or_default(),
                shortcut: shortcut
                    .and_then(|keys| keys.split(", ").next().map(str::to_owned))
                    .filter(|_| !finder),
                current: false,
                target: if finder {
                    Target::Finder(query.trim().to_owned())
                } else {
                    Target::Command(&found.command.id)
                },
            }
        })
        .collect()
}

fn placeholder(mode: &Mode) -> &'static str {
    match mode {
        Mode::QuickOpen => "Search notes and folders…",
        Mode::Commands => "Search commands…",
        Mode::MoveNote(_) | Mode::MoveFolder(_) => "Search folders…",
    }
}

fn nothing_found(mode: &Mode) -> &'static str {
    match mode {
        Mode::QuickOpen => "No notes or folders found.",
        Mode::Commands => "No commands found.",
        Mode::MoveNote(_) | Mode::MoveFolder(_) => "No folders found.",
    }
}

/// What the palette tells the workbench.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteEvent {
    Chose(Target),
    /// Closed without a choice.
    Dismissed,
}

/// The palette's search box and results.
pub struct Palette {
    field: Entity<TextField>,
    _field_events: Subscription,
    pub mode: Mode,
    pub query: String,
    pub items: Vec<Item>,
    pub selected: usize,
    source: Source,
    scroll: ScrollHandle,
    /// Escape goes back to the commands, as in a Quick Open run from the command palette.
    back_to_commands: bool,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Palette {
    pub fn new(mode: Mode, source: Source, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| TextField::new("", placeholder(&mode), cx));
        let field_events = cx.subscribe(&field, |this, field, TextFieldEvent::Changed, cx| {
            this.query = field.read(cx).text().to_owned();
            this.refresh();
            cx.notify();
        });
        let mut palette = Self {
            field,
            _field_events: field_events,
            mode,
            query: String::new(),
            items: Vec::new(),
            selected: 0,
            source,
            scroll: ScrollHandle::new(),
            back_to_commands: false,
        };
        palette.refresh();
        palette
    }

    fn refresh(&mut self) {
        self.items = results(&self.mode, &self.query, &self.source);
        self.selected = self.items.iter().position(|i| !i.disabled).unwrap_or(0);
        self.scroll.set_offset(gpui::Point::default());
    }

    fn switch(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.back_to_commands = self.mode == Mode::Commands && mode == Mode::QuickOpen;
        self.field.update(cx, |field, cx| {
            field.set_placeholder(placeholder(&mode));
            field.set_text("", cx);
        });
        self.mode = mode;
        self.query.clear();
        self.refresh();
        cx.notify();
    }

    /// Moves to the next row that can be chosen, past the end to the start.
    fn step(&mut self, step: isize, cx: &mut Context<Self>) {
        let len = self.items.len() as isize;
        let next = (1..=len)
            .map(|n| (self.selected as isize + step * n).rem_euclid(len) as usize)
            .find(|i| !self.items[*i].disabled);
        if let Some(next) = next {
            self.selected = next;
            // Headings are children of the list too.
            let headings = (0..=next).filter(|i| self.starts_group(*i)).count();
            self.scroll.scroll_to_item(if next == 0 { 0 } else { next + headings });
            cx.notify();
        }
    }

    fn starts_group(&self, index: usize) -> bool {
        index == 0 || self.items[index].group != self.items[index - 1].group
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(index).filter(|i| !i.disabled) else { return };
        match item.target {
            // Quick Open from the palette stays in the palette, as in HackDesk.
            Target::Command("open-quick-open") => self.switch(Mode::QuickOpen, cx),
            ref target => cx.emit(PaletteEvent::Chose(target.clone())),
        }
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.back_to_commands {
            self.switch(Mode::Commands, cx);
        } else {
            cx.emit(PaletteEvent::Dismissed);
        }
    }

    fn render_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.colors().clone();
        let item = &self.items[index];
        let (title, meta, matched) = if index == self.selected && !item.disabled {
            (colors.command_selected_title, colors.command_selected_meta, colors.command_selected_match)
        } else {
            (colors.command_item_title, colors.command_item_meta, colors.command_item_match)
        };
        // What matches is marked in titles and in the places of notes, but not in what offers to
        // search for the text itself.
        let marked = |text: &str, acronym: bool, marks: bool| {
            let query = if marks { &self.query } else { "" };
            ui::highlighted(text, find_match_ranges(text, query, acronym), matched)
        };
        let is_finder = matches!(item.target, Target::Finder(_));
        let is_note = matches!(item.target, Target::Note(_));
        div()
            .id(("result", index))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(ROW_HEIGHT))
            .px(px(10.))
            .rounded(px(Theme::RADIUS_SMALL))
            .when(index == self.selected && !item.disabled, |d| d.bg(colors.element_bg_hover))
            .when(item.disabled, |d| d.opacity(0.5))
            .child(
                div()
                    .size(px(20.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .children(item.icon.map(|icon| ui::icon(icon, 16, colors.icon_default))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(title)
                    .child(marked(&item.title, true, !is_finder)),
            )
            .when(!item.detail.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .max_w(px(220.))
                        .truncate()
                        .text_size(cx.theme().xs())
                        .text_color(meta)
                        .child(marked(&item.detail, false, is_note)),
                )
            })
            .children(item.shortcut.clone().map(|keys| {
                div()
                    .flex_none()
                    .font_family(cx.theme().key_font())
                    .text_size(cx.theme().xs())
                    .text_color(meta)
                    .child(keys)
            }))
            .children(item.current.then(|| ui::icon(Icon::Check, 16, colors.primary_default)))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.selected != index && !this.items[index].disabled {
                    this.selected = index;
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.choose(index, cx)))
            .into_any_element()
    }
}

/// The heights of the list, of its rows, and of the names of its groups.
const LIST_HEIGHT: f32 = 352.;
const ROW_HEIGHT: f32 = 32.;
const HEADING_HEIGHT: f32 = 28.;

impl Focusable for Palette {
    /// The search box's, so typing goes to it.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for Palette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors().clone();
        let mut list = div()
            .id("results")
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .h(px(LIST_HEIGHT))
            .p(px(6.));
        let groups = (0..self.items.len()).filter(|i| self.starts_group(*i)).count();
        if self.items.len() as f32 * ROW_HEIGHT + groups as f32 * HEADING_HEIGHT + 12. > LIST_HEIGHT {
            list = list.pr(px(6.) + scrollbar::gutter(cx));
        }
        for index in 0..self.items.len() {
            if self.starts_group(index) {
                list = list.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .h(px(HEADING_HEIGHT))
                        .px(px(10.))
                        .text_size(cx.theme().xs())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors.command_item_meta)
                        .child(self.items[index].group),
                );
            }
            list = list.child(self.render_row(index, cx));
        }
        if self.items.is_empty() {
            list = list.child(
                div()
                    .flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .text_color(colors.text_subtle)
                    .child(nothing_found(&self.mode)),
            );
        }
        let hint = |keys: &'static str, label: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(ui::key_cap(keys, cx).text_color(colors.text_subtle))
                .child(label)
        };
        let footer = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(16.))
            .h(px(32.))
            .px(px(16.))
            .border_t_1()
            .border_color(colors.border_default)
            .text_size(cx.theme().xxs())
            .text_color(colors.text_subtle)
            .child(hint("↑↓", "Navigate"))
            .child(hint("↵", "Select"))
            .child(div().flex_1())
            .child(hint("esc", if self.back_to_commands { "Commands" } else { "Close" }));
        let search = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(45.))
            .pl(px(16.))
            .pr(px(8.))
            .border_b_1()
            .border_color(colors.border_subtle)
            .child(div().w(px(20.)).flex().justify_center().child(ui::icon(
                Icon::Search,
                16,
                colors.text_subtle,
            )))
            .child(div().flex_1().min_w_0().text_size(cx.theme().sm()).child(self.field.clone()))
            .child(
                ui::icon_button("close-palette", Icon::X, 32., 16, true, cx)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PaletteEvent::Dismissed))),
            );
        ui::panel("palette", cx)
            .bg(colors.background_default)
            .key_context(if self.source.mac { "Palette mac" } else { "Palette" })
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &Choose, _, cx| this.choose(this.selected, cx)))
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| this.dismiss(cx)))
            .w(px(576.))
            .overflow_hidden()
            .flex()
            .flex_col()
            .text_size(cx.theme().menu())
            .child(search)
            .child(div().relative().child(list).child(scrollbar("palette-scrollbar", &self.scroll)))
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Folder, Note};

    fn source() -> Source {
        let folder = |id: &str, name: &str, parent: Option<&str>| Folder {
            id: id.into(),
            name: name.into(),
            parent: parent.map(Into::into),
            ..Folder::default()
        };
        let note = |id: &str, title: &str, folder: Option<&str>| Note {
            id: id.into(),
            title: title.into(),
            folder: folder.map(Into::into),
            updated_at: None,
            created_at: None,
            ..Note::default()
        };
        Source {
            tree: Tree {
                folders: vec![folder("w", "Work", None), folder("p", "Plans", Some("w"))],
                notes: vec![note("1", "Roadmap", Some("p")), note("2", "Groceries", None)],
            },
            recent: vec!["2".into(), "gone".into()],
            workspace: "Studio".into(),
            ..Default::default()
        }
    }

    fn titles(mode: Mode, query: &str) -> Vec<String> {
        results(&mode, query, &source()).into_iter().map(|i| i.title).collect()
    }

    #[test]
    fn quick_open_lists_recent_notes_then_finds_notes_and_folders() {
        assert_eq!(titles(Mode::QuickOpen, ""), ["Groceries"]);
        let found = results(&Mode::QuickOpen, "plans", &source());
        let rows: Vec<_> = found.iter().map(|i| (i.group, i.title.as_str(), i.detail.as_str())).collect();
        assert_eq!(
            rows,
            [("Notes", "Roadmap", "Studio · Work / Plans"), ("Folders", "Plans", "Work / Plans · 1 note")]
        );
    }

    #[test]
    fn a_folder_cannot_move_into_itself() {
        assert_eq!(titles(Mode::MoveNote("1".into()), ""), ["Root", "Work", "Plans"]);
        assert_eq!(titles(Mode::MoveFolder("w".into()), ""), ["Root"]);
    }

    #[test]
    fn commands_say_why_they_cannot_run() {
        let commands = results(&Mode::Commands, "", &source());
        assert!(commands.iter().all(|c| matches!(&c.target, Target::Command(id) if *id != "ai-assist")));
        let save = commands.iter().find(|c| c.title == "Save Note").unwrap();
        assert!(save.disabled && !save.detail.is_empty());
        let last = results(&Mode::Commands, "plan", &source()).pop().unwrap();
        assert_eq!(last.target, Target::Finder("plan".into()));
    }
}
