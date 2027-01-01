//! Selecting several rows of the sidebar's tree, to do one thing with all of them.
//!
//! Cmd or Ctrl with a click adds or removes a row, and Shift selects the rows from where the selection
//! started. So does Shift with the arrow keys, Home and End. A click on a row, a key that moves on or
//! Escape goes back to one. Any selected row then drags all of them, and its menu is for all of them.
//! Without a selection, the tree highlights the open note or folder, and that is where one starts.

use super::sidebar::Item;
use super::{MenuPlace, Workbench};
use crate::assets::Icon;
use crate::menu::Entry;
use crate::palette::Mode;
use crate::tree::TreeItems;
use gpui::{Context, Modifiers, Pixels, Point, Window};
use std::collections::HashSet;

/// The selected rows; none while the tree highlights what is open.
#[derive(Default)]
pub(super) struct Selection {
    rows: HashSet<Item>,
    /// Where Shift selects from.
    anchor: Option<Item>,
    /// What was highlighted when these were selected.
    highlighted: Option<Item>,
}

/// Where Shift with a key takes the end of the selection.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Extend {
    Up,
    Down,
    First,
    Last,
}

fn is_selectable(item: &Item) -> bool {
    matches!(item, Item::Note(_) | Item::Folder(_))
}

impl Selection {
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn contains(&self, item: &Item) -> bool {
        self.rows.contains(item)
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Ends the selection once something else is open, or one of its rows is gone or in a closed
    /// folder: what is done with it is never for a row that cannot be seen.
    fn check(&mut self, shown: &[Item], highlighted: Option<&Item>) {
        if self.is_empty() {
            return;
        }
        let seen = shown.iter().filter(|item| self.rows.contains(item)).count();
        if seen < self.rows.len() || self.highlighted.as_ref() != highlighted {
            self.clear();
        }
    }

    /// Adds a row, or takes it out.
    fn toggle(&mut self, item: &Item, highlighted: Option<Item>) {
        if self.is_empty() {
            self.rows.extend(highlighted.clone());
        }
        if !self.rows.remove(item) {
            self.rows.insert(item.clone());
        }
        self.anchor = Some(item.clone());
        self.highlighted = highlighted;
    }

    /// Selects from where the selection started, or else from `start`, to `item`.
    fn to(&mut self, item: &Item, start: Option<&Item>, shown: &[Item], highlighted: Option<Item>) {
        let rows: Vec<&Item> = shown.iter().filter(|item| is_selectable(item)).collect();
        let place = |item: &Item| rows.iter().position(|row| *row == item);
        let Some(end) = place(item) else { return };
        let anchor = self.anchor.as_ref().filter(|_| !self.rows.is_empty());
        let from = anchor.and_then(place).or_else(|| start.and_then(place)).unwrap_or(end);
        let anchor = rows[from].clone();
        self.rows = rows[from.min(end)..=from.max(end)].iter().map(|row| (*row).clone()).collect();
        self.anchor = Some(anchor);
        self.highlighted = highlighted;
    }

    fn all(&mut self, shown: &[Item], highlighted: Option<Item>) {
        self.rows = shown.iter().filter(|item| is_selectable(item)).cloned().collect();
        self.highlighted = highlighted;
    }
}

/// The row that Shift with a key goes to from `cursor`.
fn next(shown: &[Item], cursor: &Item, way: Extend) -> Option<Item> {
    let at = shown.iter().position(|item| item == cursor);
    let (before, after) = (&shown[..at.unwrap_or(0)], &shown[at.map_or(0, |at| at + 1)..]);
    let found = match way {
        Extend::Up => before.iter().rfind(|item| is_selectable(item)),
        Extend::First => before.iter().find(|item| is_selectable(item)),
        Extend::Down => after.iter().find(|item| is_selectable(item)),
        Extend::Last => after.iter().rfind(|item| is_selectable(item)),
    };
    found.cloned()
}

impl Workbench {
    /// The row that shows what is open. The open note's row also stands for its folder.
    pub(super) fn highlighted(&self) -> Option<Item> {
        let folder = self.desk.selected_folder.as_ref();
        let note = self.active_note_id().filter(|id| {
            // The history is a list, without folders.
            let inside = self.tree.note(id).and_then(|note| note.folder.as_ref());
            self.shows_history() || folder.is_none() || inside == folder
        });
        note.map(Item::Note).or_else(|| folder.cloned().map(Item::Folder))
    }

    pub(super) fn check_selection(&mut self) {
        if !self.sidebar.selection.is_empty() {
            let (shown, highlighted) = (self.items(), self.highlighted());
            self.sidebar.selection.check(&shown, highlighted.as_ref());
        }
    }

    /// The notes and folders selected, or `None` while there is no selection.
    pub(super) fn selected_items(&self) -> Option<TreeItems> {
        let selection = &self.sidebar.selection;
        if selection.is_empty() {
            return None;
        }
        let notes = self.tree.notes.iter().map(|note| note.id.clone());
        let folders = self.tree.folders.iter().map(|folder| folder.id.clone());
        Some(self.tree.outermost(TreeItems {
            notes: notes.filter(|id| selection.contains(&Item::Note(id.clone()))).collect(),
            folders: folders.filter(|id| selection.contains(&Item::Folder(id.clone()))).collect(),
        }))
    }

    /// All that is selected when this row is one of several, or `None` when it is on its own. A note
    /// selected with its folder is one item.
    pub(super) fn selected_with(&self, item: &Item) -> Option<TreeItems> {
        let several = self.sidebar.selection.rows.len() > 1 && self.sidebar.selection.contains(item);
        several.then(|| self.selected_items()).flatten()
    }

    /// The names of the rows the tree shows as selected, in order.
    pub fn selected_rows(&self) -> Vec<String> {
        let highlighted = self.highlighted();
        let is_selected = |item: &Item| match self.sidebar.selection.is_empty() {
            true => highlighted.as_ref() == Some(item),
            false => self.sidebar.selection.contains(item),
        };
        let rows = self.shown_rows();
        rows.into_iter().filter(|row| is_selected(&Item::of(row))).map(|row| row.label).collect()
    }

    /// Takes a click with Shift, Cmd or Ctrl on a row. Any other ends the selection and goes on to open
    /// what is clicked.
    pub(super) fn select_row(
        &mut self,
        item: Item,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.check_selection();
        if self.shows_history() || !(modifiers.shift || modifiers.secondary(cx)) {
            self.sidebar.selection.clear();
            return false;
        }
        let highlighted = self.highlighted();
        if modifiers.shift {
            let shown = self.items();
            self.sidebar.selection.to(&item, highlighted.as_ref(), &shown, highlighted.clone());
        } else {
            self.sidebar.selection.toggle(&item, highlighted);
        }
        self.clicked(item, window, cx);
        true
    }

    /// Extends the selection from the row with the keyboard, which goes along.
    pub(super) fn extend_selection(&mut self, way: Extend, cx: &mut Context<Self>) {
        if self.shows_history() {
            return;
        }
        self.check_selection();
        let (shown, cursor, highlighted) = (self.items(), self.sidebar.cursor.clone(), self.highlighted());
        if let Some(item) = next(&shown, &cursor, way) {
            self.sidebar.selection.to(&item, Some(&cursor), &shown, highlighted);
            self.put_cursor(item, cx);
        }
    }

    pub(super) fn select_all_rows(&mut self, cx: &mut Context<Self>) {
        if !self.shows_history() {
            let (shown, highlighted) = (self.items(), self.highlighted());
            self.sidebar.selection.all(&shown, highlighted);
            cx.notify();
        }
    }

    /// Escape: back to one row. Returns whether there was a selection.
    pub(super) fn end_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let was = !self.sidebar.selection.is_empty();
        self.sidebar.selection.clear();
        if was {
            cx.notify();
        }
        was
    }

    /// What is under the keyboard, or all that is selected.
    pub(super) fn items_at_cursor(&mut self) -> Option<TreeItems> {
        self.check_selection();
        self.selected_items().or_else(|| match &self.sidebar.cursor {
            Item::Note(id) => Some(TreeItems::note(id)),
            Item::Folder(id) => Some(TreeItems::folder(id)),
            Item::Root | Item::Tag(_) => None,
        })
    }

    /// The menu of a row that is selected with others. Returns whether it is; a row on its own has its
    /// own menu, and ends the selection.
    pub(super) fn open_selection_menu(
        &mut self,
        item: &Item,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.check_selection();
        let Some(items) = self.selected_with(item) else {
            self.sidebar.selection.clear();
            return false;
        };
        let what = match items.count() {
            1 => "1 Item".to_owned(),
            count => format!("{count} Items"),
        };
        let files = !self.workspace.is_hackmd();
        let mut entries: Vec<Entry> = Vec::new();
        if files {
            let copied = items.clone();
            let copy = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                this.copy_as_files(&copied, cx)
            };
            entries.push(self.copy_item(format!("Copy {what}"), copy, cx).into());
        }
        let moved = items.clone();
        let move_to =
            Self::item(cx, Icon::FolderOpen, format!("Move {what} to…"), move |this, window, cx| {
                this.open_palette(Mode::Move(moved.clone()), window, cx)
            });
        entries.push(move_to.into());
        let label = if files { format!("Move {what} to Trash") } else { format!("Delete {what}") };
        let delete = Self::item(cx, Icon::Trash2, label, move |this, window, cx| {
            this.ask_delete_items(items.clone(), window, cx)
        });
        entries.push(delete.destructive().into());
        self.open_menu(MenuPlace::At(at), entries, window, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown() -> Vec<Item> {
        let note = |id: &str| Item::Note(id.into());
        vec![Item::Root, Item::Folder("f".into()), note("a"), Item::Tag("t".into()), note("b"), note("c")]
    }

    fn rows(selection: &Selection) -> String {
        let name = |item: &Item| match item {
            Item::Note(id) | Item::Folder(id) | Item::Tag(id) => id.clone(),
            Item::Root => "root".into(),
        };
        shown().iter().filter(|item| selection.contains(item)).map(name).collect()
    }

    #[test]
    fn a_selection_starts_at_what_is_open() {
        let note = |id: &str| Item::Note(id.into());
        let mut selection = Selection::default();
        selection.toggle(&note("c"), Some(note("a")));
        assert_eq!(rows(&selection), "ac");
        selection.toggle(&note("a"), Some(note("a")));
        assert_eq!(rows(&selection), "c");
        // From the row last added or taken out.
        selection.to(&Item::Folder("f".into()), None, &shown(), Some(note("a")));
        assert_eq!(rows(&selection), "fa");

        selection.clear();
        selection.to(&note("c"), Some(&note("a")), &shown(), Some(note("a")));
        assert_eq!(rows(&selection), "abc");
        selection.to(&note("b"), None, &shown(), Some(note("a")));
        assert_eq!(rows(&selection), "ab", "the other end stays");
    }

    #[test]
    fn a_selection_ends_when_a_row_is_hidden_or_something_opens() {
        let open = Item::Note("a".into());
        let mut selection = Selection::default();
        selection.all(&shown(), Some(open.clone()));
        assert_eq!(rows(&selection), "fabc");
        selection.check(&shown(), Some(&open));
        assert_eq!(rows(&selection), "fabc");
        selection.check(&shown()[..4], Some(&open));
        assert!(selection.is_empty());
        selection.all(&shown(), Some(open));
        selection.check(&shown(), None);
        assert!(selection.is_empty());
    }

    #[test]
    fn shift_passes_rows_that_cannot_be_selected() {
        let note = |id: &str| Item::Note(id.into());
        assert_eq!(next(&shown(), &note("a"), Extend::Down), Some(note("b")));
        assert_eq!(next(&shown(), &note("b"), Extend::Up), Some(note("a")));
        assert_eq!(next(&shown(), &note("b"), Extend::First), Some(Item::Folder("f".into())));
        assert_eq!(next(&shown(), &Item::Root, Extend::Last), Some(note("c")));
        assert_eq!(next(&shown(), &note("c"), Extend::Down), None);
    }
}
