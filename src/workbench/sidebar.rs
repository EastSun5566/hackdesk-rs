//! The sidebar: the search box, and the tree of folders and notes or the
//! search results. The account and settings buttons under it are in [`super::chrome`].
//!
//! The tree is one keyboard stop with a cursor of its own: Up and Down move it, Right and Left open
//! and close folders, Enter opens, F2 renames, and typing letters goes to the next row that starts
//! with them. Clicking a note shows it in a preview tab; double-clicking keeps the tab.

use super::cards::Card;
use super::dragging::{self, Dragged, DraggedFolder, DraggedNote, DropPlace, Side};
use super::history::Panel;
use super::notes::Renaming;
use super::selecting::{Extend, Selection};
use super::{MenuPlace, Workbench};
use crate::assets::Icon;
use crate::finder::{self, View};
use crate::scrollbar::{self, edge_fades, scrollbar};
use crate::theme::{ActiveTheme, Theme};
use crate::tree::{Row, RowKind, TreeItems};
use crate::ui;
use gpui::{
    AnyElement, App, Axis, Context, DragMoveEvent, ExternalPaths, FontWeight, IntoElement, KeyBinding,
    KeyDownEvent, MouseButton, MouseDownEvent, ScrollHandle, ScrollStrategy, SharedString, StyledText,
    UniformListScrollHandle, Window, actions, div, prelude::*, px, uniform_list,
};
use std::time::{Duration, Instant};

actions!(
    sidebar,
    [
        TreeNext,
        TreePrevious,
        TreeFirst,
        TreeLast,
        TreeOpen,
        TreeExpand,
        TreeCollapse,
        TreeRename,
        TreeDelete,
        ExtendUp,
        ExtendDown,
        ExtendToFirst,
        ExtendToLast,
        SelectAllRows,
        EndSelection,
        UndoMove,
        RedoMove,
        CopyFiles,
        PasteFiles,
        FinderNext,
        FinderPrevious,
        FinderOpen,
        FinderLeave,
        KeepName,
        DropName,
    ]
);

pub(super) fn bind_keys(cx: &mut App) {
    let (tree, finder, name) = (Some("Tree"), Some("NoteFinder"), Some("RowName"));
    let secondary =
        |mac: &'static str, other: &'static str| if cfg!(target_os = "macos") { mac } else { other };
    cx.bind_keys([
        KeyBinding::new("down", TreeNext, tree),
        KeyBinding::new("ctrl-n", TreeNext, Some("Tree && mac")),
        KeyBinding::new("up", TreePrevious, tree),
        KeyBinding::new("ctrl-p", TreePrevious, Some("Tree && mac")),
        KeyBinding::new("home", TreeFirst, tree),
        KeyBinding::new("end", TreeLast, tree),
        KeyBinding::new("enter", TreeOpen, tree),
        KeyBinding::new("right", TreeExpand, tree),
        KeyBinding::new("left", TreeCollapse, tree),
        KeyBinding::new("f2", TreeRename, tree),
        KeyBinding::new(secondary("cmd-backspace", "ctrl-backspace"), TreeDelete, tree),
        KeyBinding::new("shift-up", ExtendUp, tree),
        KeyBinding::new("shift-down", ExtendDown, tree),
        KeyBinding::new("shift-home", ExtendToFirst, tree),
        KeyBinding::new("shift-end", ExtendToLast, tree),
        KeyBinding::new(secondary("cmd-a", "ctrl-a"), SelectAllRows, tree),
        KeyBinding::new("escape", EndSelection, tree),
        KeyBinding::new(secondary("cmd-z", "ctrl-z"), UndoMove, tree),
        KeyBinding::new(secondary("cmd-shift-z", "ctrl-shift-z"), RedoMove, tree),
        KeyBinding::new("ctrl-y", RedoMove, tree),
        KeyBinding::new(secondary("cmd-c", "ctrl-c"), CopyFiles, tree),
        KeyBinding::new(secondary("cmd-v", "ctrl-v"), PasteFiles, tree),
        KeyBinding::new("down", FinderNext, finder),
        KeyBinding::new("up", FinderPrevious, finder),
        KeyBinding::new("enter", FinderOpen, finder),
        KeyBinding::new("escape", FinderLeave, finder),
        KeyBinding::new("enter", KeepName, name),
        KeyBinding::new("escape", DropName, name),
    ]);
}

pub(super) const DEFAULT_WIDTH: f32 = 400.;
const MIN_WIDTH: f32 = 300.;
const MAX_WIDTH: f32 = 560.;
/// Rows are 32 px high with 2 px between them.
pub(super) const ROW: f32 = 34.;
/// How far each level is indented.
const INDENT: f32 = 20.;

/// What the tree's cursor can be on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Item {
    #[default]
    Root,
    Folder(String),
    /// A group of notes with this first tag.
    Tag(String),
    Note(String),
}

impl Item {
    pub(super) fn of(row: &Row) -> Self {
        match &row.kind {
            RowKind::Folder { id, .. } => Self::Folder(id.clone()),
            RowKind::Tag { tag, .. } => Self::Tag(tag.clone()),
            RowKind::Note { id, .. } => Self::Note(id.clone()),
        }
    }
}

pub(super) struct Sidebar {
    pub width: f32,
    pub collapsed: bool,
    /// Whether the root row is closed, which hides the whole tree.
    root_closed: bool,
    pub cursor: Item,
    /// A ring shows the cursor once keys move it, not after a click.
    cursor_shown: bool,
    /// Whether the sidebar was used yet. Until then, no row looks as if it has the keyboard.
    used: bool,
    scroll: UniformListScrollHandle,
    pub results_scroll: gpui::ScrollHandle,
    /// The search box is in place of the workspace switcher.
    searching: bool,
    pub renaming: Option<Renaming>,
    /// What was dragged last, and where it would go.
    pub dragged: Option<Dragged>,
    pub drop: Option<DropPlace>,
    /// Opens the folder that files are held over, after a while.
    pub held: Option<gpui::Task<()>>,
    pub selection: Selection,
    /// What is shown in place of the tree.
    pub panel: Option<Panel>,
    pub history_view: View,
    pub card: Option<Card>,
    /// Letters typed to find a row, and when the last one was.
    typed: Option<(String, Instant)>,
}

impl Default for Sidebar {
    fn default() -> Self {
        Self {
            width: DEFAULT_WIDTH,
            collapsed: false,
            root_closed: false,
            cursor: Item::Root,
            cursor_shown: false,
            used: false,
            scroll: UniformListScrollHandle::new(),
            results_scroll: gpui::ScrollHandle::new(),
            searching: false,
            renaming: None,
            dragged: None,
            drop: None,
            held: None,
            selection: Selection::default(),
            panel: None,
            history_view: View::default(),
            card: None,
            typed: None,
        }
    }
}

impl Sidebar {
    /// How far the tree is scrolled.
    pub fn scroll_handle(&self) -> ScrollHandle {
        self.scroll.0.borrow().base_handle.clone()
    }

    /// The keyboard comes to the cursor, `by_key` or by a click.
    pub fn take_keyboard(&mut self, by_key: bool) {
        self.cursor_shown = by_key;
        self.used = true;
    }

    pub fn leave_search(&mut self) {
        self.searching = false;
    }
}

/// The sidebar's edge, while it is dragged.
struct SidebarEdge;

impl Workbench {
    /// Opens a folder and the folders around it.
    pub(super) fn reveal_folder(&mut self, folder: Option<&str>) {
        let path: Vec<String> = self.tree.path(folder).iter().map(|f| f.id.clone()).collect();
        self.desk.open_folders.extend(path);
    }

    /// Shows the sidebar, which Hack Mode hides too.
    pub(super) fn show_sidebar(&mut self) {
        self.sidebar.collapsed = false;
        self.hack_mode = false;
    }

    /// Opens and selects a folder, with the keyboard in the tree: from Quick Open or a breadcrumb.
    pub(super) fn show_folder(&mut self, folder: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_folder(folder);
        self.desk.selected_folder = folder.map(str::to_owned);
        self.show_sidebar();
        self.sidebar.leave_search();
        self.move_cursor(folder.map_or(Item::Root, |id| Item::Folder(id.to_owned())), cx);
        window.focus(&self.focus_handle, cx);
    }

    pub fn toggle_folder(&mut self, folder: &str, cx: &mut Context<Self>) {
        if !self.desk.open_folders.remove(folder) {
            self.desk.open_folders.insert(folder.to_owned());
        }
        cx.notify();
    }

    /// Opens every folder, or closes them all once they are open.
    fn toggle_all_folders(&mut self, cx: &mut Context<Self>) {
        let all: std::collections::HashSet<_> = self.tree.folders.iter().map(|f| f.id.clone()).collect();
        self.desk.open_folders = if self.all_folders_open() { Default::default() } else { all };
        cx.notify();
    }

    fn all_folders_open(&self) -> bool {
        !self.tree.folders.is_empty()
            && self.tree.folders.iter().all(|f| self.desk.open_folders.contains(&f.id))
    }

    // Keys in the tree.

    /// Moves on to another row, which ends the selection.
    fn move_cursor(&mut self, to: Item, cx: &mut Context<Self>) {
        self.sidebar.selection.clear();
        self.put_cursor(to, cx);
    }

    pub(super) fn put_cursor(&mut self, to: Item, cx: &mut Context<Self>) {
        let row = self.rows().iter().position(|row| Item::of(row) == to);
        if let Some(row) = row {
            self.sidebar.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        match &to {
            Item::Note(id) => self.row_hovered(id, true, cx),
            _ => self.sidebar.card = None,
        }
        self.sidebar.cursor = to;
        self.sidebar.take_keyboard(true);
        cx.notify();
    }

    /// The root and the rows, as places the cursor can be.
    pub(super) fn items(&self) -> Vec<Item> {
        std::iter::once(Item::Root).chain(self.shown_rows().iter().map(Item::of)).collect()
    }

    /// The rows under the root row.
    pub(super) fn shown_rows(&self) -> Vec<Row> {
        if self.sidebar.root_closed { Vec::new() } else { self.rows() }
    }

    /// Where the keyboard goes when these are deleted. For a note, it is the one after it, unless the
    /// note was the one shown. For anything else, it is the folder around, or the row after.
    pub(super) fn row_after(&self, deleted: &TreeItems) -> Option<Item> {
        let items = self.items();
        if let ([note], []) = (&deleted.notes[..], &deleted.folders[..]) {
            if self.active_note_id().as_ref() == Some(note) {
                return None;
            }
            let at = items.iter().position(|item| matches!(item, Item::Note(id) if id == note))?;
            let is_note = |item: &&Item| matches!(item, Item::Note(_));
            let next = items[at + 1..].iter().find(is_note);
            return next.or_else(|| items[..at].iter().rfind(is_note)).cloned();
        }
        let gone = |item: &Item| match item {
            Item::Note(id) => {
                deleted.notes.contains(id)
                    || !self.tree.can_take(self.tree.note(id).and_then(|n| n.folder.as_deref()), deleted)
            }
            Item::Folder(id) => !self.tree.can_take(Some(id), deleted),
            Item::Root | Item::Tag(_) => false,
        };
        let first = items.iter().position(gone)?;
        let parent = self.parent(&items[first]);
        if matches!(parent, Item::Folder(_)) {
            return Some(parent);
        }
        let after = items[first..].iter().find(|item| !gone(item));
        after.or_else(|| items[..first].last()).cloned()
    }

    /// Gives the keyboard to a row, or to the note shown.
    pub(super) fn focus_row(&mut self, row: Option<Item>, window: &mut Window, cx: &mut Context<Self>) {
        match row {
            Some(row) => {
                self.clicked(row, window, cx);
                self.sidebar.take_keyboard(window.last_input_was_keyboard());
            }
            None => self.focus_content(window, cx),
        }
    }

    fn step_cursor(&mut self, step: isize, cx: &mut Context<Self>) {
        let items = self.items();
        let at = items.iter().position(|i| *i == self.sidebar.cursor).unwrap_or(0);
        let next = at.saturating_add_signed(step).min(items.len() - 1);
        self.move_cursor(items[next].clone(), cx);
    }

    /// Right: opens a closed folder, or goes to the first row in an open one.
    fn expand(&mut self, cx: &mut Context<Self>) {
        self.sidebar.selection.clear();
        match self.sidebar.cursor.clone() {
            Item::Root if self.sidebar.root_closed => self.sidebar.root_closed = false,
            Item::Folder(id) if !self.desk.open_folders.contains(&id) => {
                self.desk.open_folders.insert(id);
            }
            Item::Tag(tag) if self.preferences.closed_tags.contains(&tag) => self.toggle_tag(&tag, cx),
            Item::Root | Item::Folder(_) | Item::Tag(_) => {
                let inside = self.items();
                let at = inside.iter().position(|i| *i == self.sidebar.cursor).unwrap_or(0);
                if let Some(next) = inside.get(at + 1)
                    && self.parent(next) == self.sidebar.cursor
                {
                    self.move_cursor(next.clone(), cx);
                }
            }
            Item::Note(_) => {}
        }
        cx.notify();
    }

    /// Left: closes an open folder, or goes to the folder around.
    fn collapse(&mut self, cx: &mut Context<Self>) {
        self.sidebar.selection.clear();
        match self.sidebar.cursor.clone() {
            Item::Root => self.sidebar.root_closed = true,
            Item::Folder(id) if self.desk.open_folders.remove(&id) => {}
            Item::Tag(tag) if !self.preferences.closed_tags.contains(&tag) => self.toggle_tag(&tag, cx),
            item => {
                let parent = self.parent(&item);
                self.move_cursor(parent, cx);
            }
        }
        cx.notify();
    }

    fn parent(&self, item: &Item) -> Item {
        let parent = match item {
            Item::Root | Item::Tag(_) => None,
            Item::Folder(id) => self.tree.folder(id).and_then(|f| f.parent.clone()),
            Item::Note(id) => match self.tree.note(id) {
                Some(note) if note.folder.is_none() && self.workspace.is_hackmd() => {
                    let grouped = self.preferences.tag_groups;
                    return if grouped { Item::Tag(note.first_tag().to_owned()) } else { Item::Root };
                }
                note => note.and_then(|n| n.folder.clone()),
            },
        };
        parent.map_or(Item::Root, Item::Folder)
    }

    /// Enter: selects a folder, or shows a note and gives it the keyboard.
    fn open_at_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.selection.clear();
        match self.sidebar.cursor.clone() {
            Item::Root => self.desk.selected_folder = None,
            Item::Folder(id) => {
                self.desk.open_folders.insert(id.clone());
                self.desk.selected_folder = Some(id);
            }
            Item::Tag(tag) => self.toggle_tag(&tag, cx),
            Item::Note(id) => {
                self.preview_note(&id, cx);
                self.focus_opened(window, cx);
            }
        }
        cx.notify();
    }

    fn toggle_tag(&mut self, tag: &str, cx: &mut Context<Self>) {
        self.keep_preference(
            |p| {
                if !p.closed_tags.remove(tag) {
                    p.closed_tags.insert(tag.to_owned());
                }
            },
            cx,
        );
    }

    /// Goes to the next row that starts with the letters typed, within 0.7 s of each other.
    fn type_ahead(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        let Some(typed) = event.keystroke.key_char.as_deref() else { return };
        if modifiers.control
            || modifiers.platform
            || modifiers.alt
            || !typed.chars().all(char::is_alphanumeric)
        {
            return;
        }
        let now = Instant::now();
        let before = match self.sidebar.typed.take() {
            Some((text, at)) if now - at < Duration::from_millis(700) => text,
            _ => String::new(),
        };
        let text = before + typed.to_lowercase().as_str();
        let rows = self.rows();
        let at = rows.iter().position(|r| Item::of(r) == self.sidebar.cursor);
        // One letter starts after the cursor, so typing it again goes on; more letters keep the row.
        let start = at.map_or(0, |at| if text.chars().count() == 1 { at + 1 } else { at });
        let found = (0..rows.len())
            .map(|i| &rows[(start + i) % rows.len()])
            .find(|row| row.label.to_lowercase().starts_with(&text))
            .map(Item::of);
        self.sidebar.typed = Some((text, now));
        if let Some(found) = found {
            self.move_cursor(found, cx);
        }
    }

    // Searching.

    pub(super) fn search_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_sidebar();
        self.sidebar.searching = true;
        window.focus(&gpui::Focusable::focus_handle(self.finder.read(cx), cx), cx);
        cx.notify();
    }

    fn step_result(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.lists_results(cx) {
            // Without a search, the tree is the list.
            if step > 0 {
                self.leave_for_tree(window, cx);
            }
            return;
        }
        let len = self.finder_results.len() as isize;
        if len > 0 {
            self.finder_selected = (self.finder_selected as isize + step).rem_euclid(len) as usize;
            self.sidebar.results_scroll.scroll_to_item(self.finder_selected);
            cx.notify();
        }
    }

    fn open_result(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(result) = self.finder_results.get(self.finder_selected) {
            let id = result.note_id.clone();
            self.open_note(&id, window, cx);
        }
    }

    /// Escape: clears the search, then the filters, then goes back to the tree.
    fn clear_or_leave_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finder.read(cx).text().is_empty() {
            if self.view().is_filtered() {
                return self.change_view(finder::View::clear_filters, cx);
            }
            self.leave_for_tree(window, cx);
        } else {
            self.finder.update(cx, |field, cx| field.set_text("", cx));
        }
        self.refresh_finder(cx);
    }

    fn leave_for_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.leave_search();
        self.sidebar.take_keyboard(true);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    // Drawing.

    pub(super) fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.check_selection();
        let content = self.render_notes(window, cx);
        let width = px(self.sidebar.width);
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .w(width)
            .h_full()
            .child(self.render_sidebar_title(window, cx))
            .child(self.render_sidebar_header(window, cx))
            .children(self.render_connect(cx))
            .children(self.render_problems(cx))
            .child(content)
            .children(self.render_panel_rows(cx))
            .child(self.render_footer(window, cx))
            .child(self.render_sidebar_edge(cx))
            .into_any_element()
    }

    /// The line to drag to make the sidebar wider or narrower. A double click resets it.
    fn render_sidebar_edge(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let line = cx.colors().primary_solid;
        div()
            .id("sidebar-edge")
            .group("sidebar-edge")
            .absolute()
            .top(px(40.))
            .bottom_0()
            .right(px(-3.))
            .w(px(6.))
            .cursor_col_resize()
            .child(
                div()
                    .absolute()
                    .left(px(3.))
                    .w(px(1.))
                    .h_full()
                    .group_hover("sidebar-edge", move |d| d.bg(line)),
            )
            .on_drag(SidebarEdge, |_, _, _, cx| cx.new(|_| gpui::Empty))
            .on_drag_move::<SidebarEdge>(cx.listener(
                |this, event: &gpui::DragMoveEvent<SidebarEdge>, _, cx| {
                    this.sidebar.width = f32::from(event.event.position.x).clamp(MIN_WIDTH, MAX_WIDTH);
                    cx.notify();
                },
            ))
            .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.sidebar.width = DEFAULT_WIDTH;
                    cx.notify();
                }
            }))
    }

    /// The workspace switcher and the search button, or the search box over them.
    fn render_sidebar_header(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let header = div().relative().flex_none().h(px(52.)).pt(px(10.)).px(px(8.));
        if self.sidebar.searching {
            let typed = !self.finder.read(cx).text().is_empty();
            let clear = ui::icon_button("clear-search", Icon::X, 24., 14, true, cx)
                .on_click(cx.listener(|this, _, window, cx| this.clear_or_leave_search(window, cx)));
            return header.child(
                div()
                    .key_context("NoteFinder")
                    .on_action(
                        cx.listener(|this, _: &FinderNext, window, cx| this.step_result(1, window, cx)),
                    )
                    .on_action(
                        cx.listener(|this, _: &FinderPrevious, window, cx| this.step_result(-1, window, cx)),
                    )
                    .on_action(cx.listener(|this, _: &FinderOpen, window, cx| this.open_result(window, cx)))
                    .on_action(
                        cx.listener(|this, _: &FinderLeave, window, cx| {
                            this.clear_or_leave_search(window, cx)
                        }),
                    )
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        if this.finder.read(cx).text().is_empty() {
                            this.sidebar.leave_search();
                            cx.notify();
                        }
                    }))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(32.))
                    .pl(px(7.))
                    .pr(px(8.))
                    .bg(colors.background_default)
                    .border_1()
                    .border_color(colors.primary_default)
                    .rounded(px(Theme::RADIUS))
                    .shadow(ring(colors.focus_ring))
                    .child(ui::icon(Icon::Search, 16, colors.text_subtle))
                    .child(
                        div().flex_1().min_w_0().font_weight(FontWeight::SEMIBOLD).child(self.finder.clone()),
                    )
                    .when(typed, |d| d.child(clear)),
            );
        }
        let switcher = self.render_switcher_button(cx);
        // Its place is kept, so nothing moves when it shows.
        let busy = div().flex().flex_none().items_center().justify_center().size(px(24.));
        let busy = match self.loading.is_some() {
            true => {
                let says = if self.tree.notes.is_empty() { "Loading notes…" } else { "Syncing notes…" };
                busy.id("busy")
                    .tooltip(ui::tooltip(says, None))
                    .child(ui::spinner("loading-notes", 14, cx.colors().icon_subtle))
                    .into_any_element()
            }
            false => busy.into_any_element(),
        };
        let search = ui::icon_button("search-notes", Icon::Search, 32., 16, true, cx)
            .tooltip(ui::tooltip("Search notes", self.keys("search-notes", cx).map(Into::into)))
            .on_click(cx.listener(|this, _, window, cx| this.search_notes(window, cx)))
            .children(self.target("finder", Self::search_notes, cx).inset(1., 1.).mark(cx));
        header
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(div().flex().flex_1().min_w_0().child(switcher))
                    .child(busy)
                    .child(search),
            )
            .children(self.render_switcher(window, cx))
            .children(self.render_workspace_numbers(cx).filter(|_| self.switcher.is_none()))
    }

    /// The list of notes: the tree, results, or what says why there are none.
    fn render_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(trash) = self.render_trash(window, cx) {
            return trash;
        }
        if self.shows_history() {
            return self.render_tree(window, cx);
        }
        let empty = self.tree.folders.is_empty() && self.tree.notes.is_empty();
        if empty && self.is_loading() && self.workspace.is_hackmd() {
            return self.render_loading(cx);
        }
        let results = self.lists_results(cx);
        if !results && !empty {
            return self.render_tree(window, cx);
        }
        let list = match self.finder_results.is_empty() {
            true => self.render_no_notes(cx),
            false => self.render_results(cx),
        };
        let header = (results || !self.workspace.is_hackmd()).then(|| self.render_list_header(cx));
        div()
            .id("notes")
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(header)
            .children(self.render_filters(cx))
            .child(div().flex().flex_col().flex_1().min_h_0().pt(px(8.)).child(list))
            .when(empty, |d| {
                d.on_drag_move(cx.listener(|this, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                    let paths = event.drag(cx).paths().to_vec();
                    let inside = event.bounds.contains(&event.event.position);
                    this.files_over_tree(&paths, inside.then_some(0.), cx)
                }))
                .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| {
                    this.drop_files(files.paths(), window, cx)
                }))
                .when(self.drop_shown(cx).is_some(), |d| {
                    d.bg(cx.colors().background_primary_subtler.opacity(0.6))
                })
            })
            .into_any_element()
    }

    fn render_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mac = Self::is_mac(cx);
        let count = self.shown_rows().len();
        let list = uniform_list(
            "tree-rows",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                let rows = this.rows();
                let lit = this.drop_rows_lit(&rows, cx);
                range
                    .filter_map(|i| rows.get(i).map(|row| this.render_row(i, row, lit.as_ref(), window, cx)))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.sidebar.scroll)
        .size_full()
        .pl(px(8.))
        .pr(px(8.) + scrollbar::gutter(cx));
        let handle = self.sidebar.scroll_handle();
        let fades = list_fades(&handle, cx);
        let bar = scrollbar("tree-scrollbar", &handle);
        // Files light up the rows they go among, and a note the whole tree.
        let opacity = match self.sidebar.dragged {
            Some(Dragged::Row(Item::Note(_)) | Dragged::Items(_)) => 0.4,
            Some(Dragged::Files) => 0.6,
            _ => 0.,
        };
        let to_root = opacity > 0. && self.drop_shown(cx).is_some_and(|drop| drop.folder.is_none());
        // Below the last row: a click selects the top level.
        let history = self.shows_history();
        let blank = (!history).then(|| {
            div()
                .id("tree-blank")
                .absolute()
                .inset_0()
                .top(px(ROW * count as f32))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.sidebar.selection.clear();
                    this.desk.selected_folder = None;
                    this.clicked(Item::Root, window, cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, event: &MouseDownEvent, window, cx| {
                        this.open_blank_menu(event.position, window, cx)
                    }),
                )
        });
        let head = if history {
            let options = self.view_options_button(cx).into_any_element();
            self.render_panel_header("History", options, cx)
        } else {
            self.render_root(window, cx).into_any_element()
        };
        let rows = match self.render_no_history(cx) {
            Some(none) => div().flex().flex_1().min_h_0().child(none),
            None => div().relative().flex_1().min_h_0().children(blank).child(list).child(fades),
        };
        div()
            .id("tree")
            .relative()
            .key_context(if mac { "Tree mac" } else { "Tree" })
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &TreeNext, _, cx| this.step_cursor(1, cx)))
            .on_action(cx.listener(|this, _: &TreePrevious, _, cx| this.step_cursor(-1, cx)))
            .on_action(cx.listener(|this, _: &TreeFirst, _, cx| this.move_cursor(Item::Root, cx)))
            .on_action(cx.listener(|this, _: &TreeLast, _, cx| this.step_cursor(isize::MAX, cx)))
            .on_action(cx.listener(|this, _: &TreeOpen, window, cx| this.open_at_cursor(window, cx)))
            .on_action(cx.listener(|this, _: &TreeExpand, _, cx| this.expand(cx)))
            .on_action(cx.listener(|this, _: &TreeCollapse, _, cx| this.collapse(cx)))
            .on_action(cx.listener(|this, _: &TreeRename, window, cx| {
                this.start_rename(this.sidebar.cursor.clone(), window, cx)
            }))
            .on_action(cx.listener(|this, _: &TreeDelete, window, cx| {
                if let Some(items) = this.items_at_cursor() {
                    this.ask_delete_items(items, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ExtendUp, _, cx| this.extend_selection(Extend::Up, cx)))
            .on_action(cx.listener(|this, _: &ExtendDown, _, cx| this.extend_selection(Extend::Down, cx)))
            .on_action(cx.listener(|this, _: &ExtendToFirst, _, cx| this.extend_selection(Extend::First, cx)))
            .on_action(cx.listener(|this, _: &ExtendToLast, _, cx| this.extend_selection(Extend::Last, cx)))
            .on_action(cx.listener(|this, _: &SelectAllRows, _, cx| this.select_all_rows(cx)))
            .on_action(cx.listener(|this, _: &EndSelection, _, cx| {
                if !this.end_selection(cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &UndoMove, _, cx| this.undo_move(cx)))
            .on_action(cx.listener(|this, _: &RedoMove, _, cx| this.redo_move(cx)))
            .on_action(cx.listener(|this, _: &CopyFiles, _, cx| this.copy_at_cursor(cx)))
            .on_action(cx.listener(|this, _: &PasteFiles, window, cx| this.paste_at_cursor(window, cx)))
            .on_key_down(cx.listener(|this, event, _, cx| this.type_ahead(event, cx)))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<DraggedNote>, _, cx| {
                this.drag_row_over_tree(this.tree_y(event), cx)
            }))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<DraggedFolder>, _, cx| {
                this.drag_row_over_tree(this.tree_y(event), cx)
            }))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                let paths = event.drag(cx).paths().to_vec();
                this.files_over_tree(&paths, this.tree_y(event), cx)
            }))
            .on_drop(cx.listener(|this, _: &DraggedNote, _, cx| this.drop_rows(cx)))
            .on_drop(cx.listener(|this, _: &DraggedFolder, _, cx| this.drop_rows(cx)))
            .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| {
                this.drop_files(files.paths(), window, cx)
            }))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(head)
            .child(rows)
            .child(bar)
            .children(to_root.then(|| {
                let bg = cx.colors().background_primary_subtler.opacity(opacity);
                div().absolute().inset_0().rounded(px(Theme::RADIUS)).bg(bg)
            }))
            .into_any_element()
    }

    /// How far something dragged over the tree is from the top of the first row.
    fn tree_y<T>(&self, event: &DragMoveEvent<T>) -> Option<f32> {
        let at = event.event.position;
        let list = self.sidebar.scroll_handle();
        event.bounds.contains(&at).then(|| f32::from(at.y - list.bounds().top() - list.offset().y))
    }

    /// The Files row over the tree.
    fn render_root(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let local = !self.workspace.is_hackmd();
        let (icon, name) = self.root_label();
        let label = if local { "Files".into() } else { name };
        let selected = self.desk.selected_folder.is_none()
            && self.active_note_id().is_none()
            && self.sidebar.selection.is_empty();
        let ring = self.cursor_ring(&Item::Root, window);
        let action = |id: &'static str, icon, tip: &'static str, cx: &App| {
            let keys = (id == "new-note").then(|| self.keys(id, cx)).flatten();
            tree_button(id, icon, 28., cx).tooltip(ui::tooltip(tip, keys.map(Into::into)))
        };
        let expand = if self.all_folders_open() {
            action("collapse-all", Icon::ChevronsDownUp, "Collapse all folders", cx)
        } else {
            action("expand-all", Icon::ChevronsUpDown, "Expand all folders", cx)
        }
        .on_click(cx.listener(|this, _, _, cx| this.toggle_all_folders(cx)));
        let menu_open = (self.menu.as_ref())
            .is_some_and(|m| matches!(m.place, MenuPlace::ViewOptions | MenuPlace::Root(_)));
        let view = self.view_options_button(cx);
        let folder = action("new-folder", Icon::FolderPlus, "New Folder", cx).on_click(cx.listener(
            |this, _, window, cx| {
                this.desk.selected_folder = None;
                this.ask_new_folder(None, window, cx);
            },
        ));
        let note =
            action("new-note", Icon::Plus, "New Note", cx).on_click(cx.listener(|this, _, window, cx| {
                this.desk.selected_folder = None;
                this.run("new-note", window, cx);
            }));
        let actions = div()
            .flex()
            .flex_none()
            .when(!menu_open, |d| d.invisible().group_hover("root", |d| d.visible()))
            // Not a click on the row.
            .id("root-actions")
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(expand)
            .child(view)
            .child(folder)
            .child(note);
        let open = !self.sidebar.root_closed;
        let dropping = self.drop_shown(cx).is_some_and(|drop| drop.folder.is_none());
        // Its menu keeps the row as it is under the pointer.
        let arrow = if open { Icon::ChevronDown } else { Icon::ChevronRight };
        let icon = if menu_open { arrow } else { icon };
        div()
            .id("root")
            .group("root")
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(px(36.))
            .mb(px(4.))
            .ml(px(8.))
            .mr(px(8.) + scrollbar::gutter(cx))
            .pl(px(8.))
            .pr(px(8.))
            .rounded(px(Theme::RADIUS_SMALL))
            .text_color(if selected || menu_open { colors.text_default } else { colors.text_subtle })
            .when(menu_open, |d| d.bg(colors.background_hover))
            .hover(move |d| d.bg(colors.background_hover).text_color(colors.text_default))
            .child(arrow_icon("root", "toggle-root", icon, open, 14, cx).on_click(cx.listener(
                |this, _, _, cx| {
                    cx.stop_propagation();
                    this.sidebar.root_closed = !this.sidebar.root_closed;
                    cx.notify();
                },
            )))
            .child(div().ml(px(6.)).flex_1().truncate().child(label))
            .child(actions)
            .children(ring.then(|| cursor_ring(cx)))
            .when(dropping || self.has_keyboard(&Item::Root, window), |d| {
                d.bg(colors.background_primary_subtler).text_color(colors.text_emphasize)
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.open_root_menu(event.position, window, cx)
                }),
            )
            .children(self.row_target(&Item::Root, cx))
            .on_click(cx.listener(|this, _, window, cx| this.choose_row(&Item::Root, window, cx)))
    }

    /// Opens a note, or opens or closes a folder or a tag, as a click on its row does.
    fn choose_row(&mut self, item: &Item, window: &mut Window, cx: &mut Context<Self>) {
        match item {
            Item::Root => {
                self.sidebar.selection.clear();
                self.desk.selected_folder = None;
                self.sidebar.root_closed = false;
            }
            Item::Folder(id) => {
                let empty = self
                    .rows()
                    .iter()
                    .any(|row| matches!(&row.kind, RowKind::Folder { id: of, empty: true, .. } if of == id));
                if !empty || !self.desk.open_folders.contains(id) {
                    self.toggle_folder(id, cx);
                }
                self.desk.selected_folder = Some(id.clone());
            }
            Item::Tag(tag) => {
                self.sidebar.selection.clear();
                self.toggle_tag(tag, cx);
            }
            Item::Note(id) => self.preview_note(id, cx),
        }
        self.clicked(item.clone(), window, cx);
    }

    /// Where a code leads to a row, beside its buttons or its date.
    fn row_target(&self, item: &Item, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, inset) = match item {
            Item::Root => ("tree".into(), (8., 126.)),
            Item::Folder(id) => (format!("folder:{id}"), (6., 86.)),
            Item::Tag(tag) => (format!("tag:{tag}"), (6., 8.)),
            Item::Note(id) => (format!("note-row:{id}"), (6., 8.)),
        };
        let item = item.clone();
        let choose = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.choose_row(&item, window, cx);
            if matches!(item, Item::Note(_)) {
                this.focus_opened(window, cx);
            }
        };
        self.target(id, choose, cx).inset(inset.0, inset.1).mark(cx)
    }

    /// After a click in the tree: the keyboard goes there, without showing the cursor.
    pub(super) fn clicked(&mut self, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.cursor = item;
        self.sidebar.card = None;
        self.sidebar.take_keyboard(false);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Whether the keyboard is on a row.
    fn has_keyboard(&self, item: &Item, window: &Window) -> bool {
        self.sidebar.used && self.sidebar.cursor == *item && self.focus_handle.is_focused(window)
    }

    fn cursor_ring(&self, item: &Item, window: &Window) -> bool {
        self.sidebar.cursor_shown && self.has_keyboard(item, window)
    }

    /// `lit` are the rows that what is dragged goes among, and how far they are in.
    fn render_row(
        &self,
        index: usize,
        row: &Row,
        lit: Option<&(std::ops::Range<usize>, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.colors().clone();
        let group: SharedString = format!("row-{index}").into();
        let item = Item::of(row);
        // The history is a list, not a tree.
        let flat = self.shows_history();
        let selected = match self.sidebar.selection.is_empty() {
            true => self.highlighted().as_ref() == Some(&item),
            false => self.sidebar.selection.contains(&item),
        };
        let lit = lit.filter(|(rows, _)| rows.contains(&index)).map(|(rows, depth)| {
            let (first, last) = (index == rows.start, index + 1 == rows.end);
            let radius = px(Theme::RADIUS);
            div()
                .absolute()
                .top_0()
                .right_0()
                .left(px(INDENT * (depth + 1) as f32))
                .h(px(if last { ROW - 2. } else { ROW }))
                .bg(colors.background_primary_subtler.opacity(0.6))
                .when(first, |d| d.rounded_t(radius))
                .when(last, |d| d.rounded_b(radius))
        });
        let indent = if flat { 0. } else { INDENT * (row.depth + 1) as f32 };
        let guides = (0..=row.depth).map(|level| {
            div()
                .absolute()
                .left(px(14. + INDENT * level as f32))
                .top_0()
                .h_full()
                .w(px(1.))
                .bg(colors.border_subtle)
        });
        let renaming = self.sidebar.renaming.as_ref().filter(|r| r.item == item).map(|r| r.field.clone());
        let named = renaming.is_some();
        let label = match renaming {
            Some(field) => div()
                .key_context("RowName")
                .on_action(cx.listener(|this, _: &KeepName, window, cx| this.finish_rename(true, window, cx)))
                .on_action(
                    cx.listener(|this, _: &DropName, window, cx| this.finish_rename(false, window, cx)),
                )
                .on_mouse_down_out(cx.listener(|this, _, window, cx| this.finish_rename(false, window, cx)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .flex_1()
                .min_w_0()
                .text_color(colors.text_default)
                .child(field)
                .into_any_element(),
            None => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(SharedString::from(row.label.clone()))
                .into_any_element(),
        };
        let side = self.drop_shown(cx).filter(|drop| match &item {
            Item::Folder(id) => drop.folder.as_ref() == Some(id),
            _ => false,
        });
        let row_dragged = !matches!(self.sidebar.dragged, Some(Dragged::Files));
        let side = side.filter(|_| row_dragged).map(|drop| drop.side);
        // In the gap over the row, or under it.
        let line = side.filter(|side| *side != Side::Inside).map(|side| {
            let top = if side == Side::After {
                ROW - 2.
            } else if index == 0 {
                0.
            } else {
                -2.
            };
            let line = div().absolute().left(px(INDENT * (row.depth + 1) as f32)).right_0().top(px(top));
            line.h(px(2.)).rounded_full().bg(colors.primary_default)
        });
        let pill = div()
            .id(("row", index))
            .absolute()
            .left(px(indent))
            .right_0()
            .top_0()
            .h(px(32.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(Theme::RADIUS_SMALL))
            .text_color(if selected { colors.text_default } else { colors.text_subtle })
            .when(selected, |d| d.bg(colors.background_selected_solid))
            .when(named || side == Some(Side::Inside) || self.has_keyboard(&item, window), |d| {
                d.bg(colors.background_primary_subtler).text_color(colors.text_emphasize)
            })
            .when(!selected && !named, |d| {
                d.hover(move |d| d.bg(colors.background_hover).text_color(colors.text_default))
            });
        let pill = match &row.kind {
            _ if named => {
                let icon = match &row.kind {
                    RowKind::Note { id, .. } => {
                        let kind = self.listed().kind(id);
                        ui::icon(ui::note_icon(kind), 14, colors.icon_subtle).into_any_element()
                    }
                    RowKind::Folder { id, open, .. } => ui::folder_icon(self.tree.folder(id), *open, cx),
                    RowKind::Tag { .. } => ui::icon(Icon::Tag, 14, colors.icon_subtle).into_any_element(),
                };
                let ring = window.last_input_was_keyboard();
                pill.child(icon).child(label).children(ring.then(|| cursor_ring(cx)))
            }
            RowKind::Folder { id, open, empty } => {
                self.folder_row(pill, index, id, (*open, *empty), group.clone(), label, cx)
            }
            RowKind::Tag { tag, open, count } => {
                self.tag_row(pill, index, tag, *open, *count, group.clone(), label, cx)
            }
            RowKind::Note { id, updated_at } => self.note_row(pill, id, *updated_at, &row.label, label, cx),
        };
        let mark = self.row_target(&item, cx);
        div()
            .group(group)
            .relative()
            .h(px(ROW))
            .w_full()
            .children(lit)
            .when(self.preferences.tree_guides && !flat, |d| d.children(guides))
            .when(self.is_dragged(&item, cx), |d| d.opacity(0.4))
            .child(pill.children((!named && self.cursor_ring(&item, window)).then(|| cursor_ring(cx))))
            .children(mark)
            .children(line)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn folder_row(
        &self,
        pill: gpui::Stateful<gpui::Div>,
        index: usize,
        id: &str,
        (open, empty): (bool, bool),
        group: SharedString,
        label: AnyElement,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (note, folder, more) = (id.to_owned(), id.to_owned(), id.to_owned());
        let actions = div()
            .flex()
            .flex_none()
            .invisible()
            .group_hover(group.clone(), |d| d.visible())
            .child(
                tree_button(("new-note-in", index), Icon::Plus, 24., cx)
                    .tooltip(ui::tooltip("New Note", None))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.new_note_in(&note, window, cx);
                    })),
            )
            .child(
                tree_button(("new-folder-in", index), Icon::FolderPlus, 24., cx)
                    .tooltip(ui::tooltip("New Folder", None))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.ask_new_folder(Some(&folder), window, cx);
                    })),
            )
            .child(
                tree_button(("folder-menu", index), Icon::EllipsisVertical, 24., cx)
                    .tooltip(ui::tooltip("Folder actions", None))
                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.open_folder_menu(&more, event.position(), window, cx);
                    })),
            );
        let (toggle, click, menu) = (id.to_owned(), id.to_owned(), id.to_owned());
        let folder = self.tree.folder(id);
        let glyph = ui::folder_icon(folder, open, cx);
        // An empty folder has nothing to open, so it keeps its icon.
        let icon = if empty {
            glyph
        } else {
            let icon = arrow_over(group, ("toggle", index), glyph, open, 14, cx);
            icon.on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_folder(&toggle, cx);
            }))
            .into_any_element()
        };
        let (workbench, item) = (cx.entity(), Item::Folder(id.to_owned()));
        pill.child(icon)
            .child(label)
            .child(actions)
            .when_some(folder.cloned(), |pill, folder| {
                let (out, dragged) = (workbench.clone(), item.clone());
                pill.on_drag(DraggedFolder { folder, count: None }, move |folder, _, _, cx| {
                    let count = dragging::start(&workbench, &item, cx);
                    cx.new(|_| DraggedFolder { count, ..folder.clone() })
                })
                .external_drag_payload(move |_: &DraggedFolder, _, cx| out.read(cx).drag_out(&dragged))
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.clicked(Item::Folder(menu.clone()), window, cx);
                    this.open_folder_menu(&menu, event.position, window, cx)
                }),
            )
            // Selects the folder and opens it; clicking an open one closes it.
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                if this.select_row(Item::Folder(click.clone()), event.modifiers(), window, cx) {
                    return;
                }
                this.choose_row(&Item::Folder(click.clone()), window, cx);
            }))
    }

    /// A group of notes with the same first tag. It opens and closes like a folder, and nothing more.
    #[allow(clippy::too_many_arguments)]
    fn tag_row(
        &self,
        pill: gpui::Stateful<gpui::Div>,
        index: usize,
        tag: &str,
        open: bool,
        count: usize,
        group: SharedString,
        label: AnyElement,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (toggle, click) = (tag.to_owned(), tag.to_owned());
        let small = div().flex_none().text_size(cx.theme().xs()).text_color(cx.colors().text_subtle);
        let icon = arrow_icon(group, ("toggle", index), Icon::Tag, open, 14, cx);
        pill.child(icon.on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.toggle_tag(&toggle, cx);
        })))
        .child(label)
        .child(small.font_features(ui::even_digits()).child(count.to_string()))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.choose_row(&Item::Tag(click.clone()), window, cx);
        }))
    }

    fn note_row(
        &self,
        pill: gpui::Stateful<gpui::Div>,
        id: &str,
        updated_at: Option<i64>,
        title: &str,
        label: AnyElement,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let colors = cx.colors().clone();
        let (click, menu) = (id.to_owned(), id.to_owned());
        let (tree, hovered) = (self.listed(), id.to_owned());
        let folder = tree.note(id).and_then(|n| n.folder.as_deref());
        let about = tree.path(folder).iter().map(|f| f.name.clone()).collect::<Vec<_>>().join(" / ");
        let dragged = DraggedNote {
            id: id.to_owned(),
            title: title.to_owned().into(),
            kind: tree.kind(id),
            about: about.into(),
            count: None,
        };
        let (workbench, item) = (cx.entity(), Item::Note(id.to_owned()));
        pill.child(ui::icon(ui::note_icon(tree.kind(id)), 14, colors.icon_subtle))
            .child(label)
            .child(date(updated_at, cx))
            .children(self.row_card(id, cx))
            .on_hover(cx.listener(move |this, over, _, cx| this.row_hovered(&hovered, *over, cx)))
            .when(!self.shows_history(), |d| {
                let (out, row) = (workbench.clone(), item.clone());
                d.on_drag(dragged, move |note, _, _, cx| {
                    let count = dragging::start(&workbench, &item, cx);
                    cx.new(|_| DraggedNote { count, ..note.clone() })
                })
                .external_drag_payload(move |_: &DraggedNote, _, cx| out.read(cx).drag_out(&row))
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.clicked(Item::Note(menu.clone()), window, cx);
                    this.open_note_menu(&menu, event.position, window, cx)
                }),
            )
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                if this.select_row(Item::Note(click.clone()), event.modifiers(), window, cx) {
                    return;
                }
                this.choose_row(&Item::Note(click.clone()), window, cx);
                if event.click_count() == 2
                    && let Some(tab) = this.active_tab_id()
                {
                    this.desk.tabs.keep(tab);
                }
                this.focus_opened(window, cx);
            }))
    }

    fn render_results(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.finder_results.len();
        let rows: Vec<AnyElement> = (0..count).map(|i| self.render_result(i, cx)).collect();
        // The text of HackMD notes is known only for those that were opened on this computer.
        let searched = self.workspace.is_hackmd() && !self.finder.read(cx).text().trim().is_empty();
        let searched = searched.then(|| {
            let notes = if self.texts_searched == 1 { "note" } else { "notes" };
            div()
                .px(px(8.))
                .pt(px(8.))
                .text_size(cx.theme().xs())
                .line_height(px(16.))
                .text_color(cx.colors().text_subtle)
                .child(format!("Searched the text of {} {notes} you've opened.", self.texts_searched))
        });
        let list = div()
            .id("results")
            .track_scroll(&self.sidebar.results_scroll)
            .flex()
            .flex_col()
            .gap(px(4.))
            .size_full()
            .overflow_y_scroll()
            .pl(px(8.))
            .pr(px(8.) + scrollbar::gutter(cx))
            .children(rows)
            .children(searched);
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(list)
            .child(list_fades(&self.sidebar.results_scroll, cx))
            .child(scrollbar("results-scrollbar", &self.sidebar.results_scroll))
            .into_any_element()
    }

    fn render_result(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.colors().clone();
        let result = &self.finder_results[index];
        let (open, menu) = (result.note_id.clone(), result.note_id.clone());
        let opened = self.active_note_id().as_ref() == Some(&result.note_id);
        let icon_color = if opened { colors.primary_default } else { colors.icon_subtle };
        let highlight = gpui::HighlightStyle {
            color: Some(colors.text_default),
            background_color: Some(colors.background_selected_solid),
            ..Default::default()
        };
        let under = match result.snippet.as_deref() {
            Some(snippet) => {
                let (text, matches) = finder::split_snippet(snippet);
                let runs = matches.into_iter().map(|range| (range, highlight));
                div().truncate().child(StyledText::new(text).with_highlights(runs))
            }
            None => div().truncate().child(SharedString::from(result.about.clone())),
        };
        div()
            .id(("result", index))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(50.))
            .px(px(10.))
            .rounded(px(Theme::RADIUS_SMALL))
            .map(|d| match opened {
                true => d.bg(colors.background_selected_solid).text_color(colors.text_default),
                false => d
                    .text_color(colors.text_subtle)
                    .hover(move |d| d.bg(colors.background_hover).text_color(colors.text_default)),
            })
            .child(ui::icon(ui::note_icon(self.tree.kind(&result.note_id)), 16, icon_color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(SharedString::from(result.title.clone())))
                    .child(
                        under.text_size(cx.theme().xs()).line_height(px(18.)).text_color(colors.text_subtle),
                    ),
            )
            .child(date(result.updated_at, cx))
            .children((self.sidebar.searching && index == self.finder_selected).then(|| cursor_ring(cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_note_menu(&menu, event.position, window, cx)
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.finder_selected = index;
                this.preview_note(&open, cx);
                this.focus_opened(window, cx);
            }))
            .into_any_element()
    }

    /// Asks for a folder of Markdown files, adds it to the settings and opens it.
    pub(super) fn choose_vault(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else { return };
            let Some(path) = paths.first() else { return };
            let change = crate::settings::VaultChange::Choose(path.to_string_lossy().into_owned());
            this.update(cx, |this, cx| this.change_vault(change, cx)).ok();
        })
        .detach();
    }

    pub(super) fn change_vault(&mut self, change: crate::settings::VaultChange, cx: &mut Context<Self>) {
        self.save_settings(crate::settings::Update { vault: Some(change), ..Default::default() }, cx);
        if self.workspace.is_hackmd() {
            self.switch_workspace(crate::hackmd::Workspace::Local, cx);
        }
    }
}

/// An icon that turns into an arrow while the pointer is over its row.
fn arrow_icon(
    group: impl Into<SharedString>,
    id: impl Into<gpui::ElementId>,
    icon: Icon,
    open: bool,
    size: u32,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    arrow_over(group, id, ui::icon(icon, size, cx.colors().icon_subtle).into_any_element(), open, size, cx)
}

/// `shown`, which turns into an arrow while the pointer is over its row.
fn arrow_over(
    group: impl Into<SharedString>,
    id: impl Into<gpui::ElementId>,
    shown: AnyElement,
    open: bool,
    size: u32,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let (color, hovered) = (cx.colors().icon_subtle, cx.colors().text_default);
    let group = group.into();
    let arrow = if open { Icon::ChevronDown } else { Icon::ChevronRight };
    div()
        .id(id)
        .relative()
        .flex_none()
        .size(px(size as f32))
        .child(div().group_hover(group.clone(), |d| d.invisible()).child(shown))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .invisible()
                .group_hover(group, |d| d.visible())
                .group("tree-button")
                .child(
                    ui::icon(arrow, size, color).group_hover("tree-button", move |d| d.text_color(hovered)),
                ),
        )
}

/// A quiet button in the tree: only its icon, which darkens under the pointer.
pub(super) fn tree_button(
    id: impl Into<gpui::ElementId>,
    icon: Icon,
    size: f32,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    tree_button_in(id, icon, size, cx.colors().icon_subtle, cx)
}

pub(super) fn tree_button_in(
    id: impl Into<gpui::ElementId>,
    icon: Icon,
    size: f32,
    color: gpui::Hsla,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let hovered = cx.colors().text_default;
    div()
        .id(id)
        .group("tree-button")
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(Theme::RADIUS_SMALL))
        .child(ui::icon(icon, 14, color).group_hover("tree-button", move |d| d.text_color(hovered)))
}

/// When a note changed, such as "Nov 20".
pub(super) fn date(millis: Option<i64>, cx: &App) -> gpui::Div {
    let text = millis
        .and_then(|m| jiff::Timestamp::from_millisecond(m).ok())
        .map(|time| time.to_zoned(jiff::tz::TimeZone::system()).strftime("%b %-d").to_string());
    div()
        .flex_none()
        .font_features(ui::even_digits())
        .text_size(cx.theme().xs())
        .text_color(cx.colors().text_subtle)
        .children(text)
}

/// The outline of the row the keyboard is on.
pub(super) fn cursor_ring(cx: &App) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .border_2()
        .border_color(cx.colors().focus_ring.opacity(0.8))
        .rounded(px(Theme::RADIUS_SMALL))
}

/// The glow around a focused text box.
fn ring(color: gpui::Hsla) -> Vec<gpui::BoxShadow> {
    vec![gpui::BoxShadow {
        color: color.opacity(0.6),
        offset: gpui::point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: false,
    }]
}

/// Fades the rows at the ends of a list in the sidebar, beside its scrollbar.
pub(super) fn list_fades(handle: &ScrollHandle, cx: &App) -> impl IntoElement + use<> {
    let fades = edge_fades(handle, Axis::Vertical, 32., cx.colors().background_muted);
    div().absolute().top_0().bottom_0().left_0().right(scrollbar::gutter(cx)).child(fades)
}
