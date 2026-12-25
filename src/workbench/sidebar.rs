//! The sidebar: the workspace switcher, the search box, and the tree of folders and notes or the
//! search results. The account and settings buttons under it are in [`super::chrome`].
//!
//! The tree is one keyboard stop with a cursor of its own: Up and Down move it, Right and Left open
//! and close folders, Enter opens, F2 renames, and typing letters goes to the next row that starts
//! with them. Clicking a note shows it in a preview tab; double-clicking keeps the tab.

use super::notes::Renaming;
use super::panes::{DragLabel, DraggedNote};
use super::{MenuPlace, Workbench, folder_name};
use crate::assets::Icon;
use crate::finder;
use crate::scrollbar::{self, edge_fades, scrollbar};
use crate::settings_dialog::Page;
use crate::theme::{ActiveTheme, Theme};
use crate::tree::{Row, RowKind};
use crate::ui;
use gpui::{
    AnyElement, App, Axis, Context, FontWeight, IntoElement, KeyBinding, KeyDownEvent, MouseButton,
    MouseDownEvent, ScrollHandle, ScrollStrategy, SharedString, StyledText, UniformListScrollHandle, Window,
    actions, div, prelude::*, px, uniform_list,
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
        TreeNewNote,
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
const ROW: f32 = 34.;
/// How far each level is indented.
const INDENT: f32 = 20.;

/// What the tree's cursor can be on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Item {
    #[default]
    Root,
    Folder(String),
    /// A group of notes with this first tag.
    Tag(String),
    Note(String),
}

impl Item {
    fn of(row: &Row) -> Self {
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
    /// The cursor shows once keys move it, not after a click.
    pub cursor_shown: bool,
    scroll: UniformListScrollHandle,
    results_scroll: gpui::ScrollHandle,
    /// The search box is in place of the workspace switcher.
    searching: bool,
    pub renaming: Option<Renaming>,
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
            scroll: UniformListScrollHandle::new(),
            results_scroll: gpui::ScrollHandle::new(),
            searching: false,
            renaming: None,
            typed: None,
        }
    }
}

impl Sidebar {
    /// How far the tree is scrolled.
    pub fn scroll_handle(&self) -> ScrollHandle {
        self.scroll.0.borrow().base_handle.clone()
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

    /// Opens and selects a folder, with the keyboard in the tree: from Quick Open or a breadcrumb.
    pub(super) fn show_folder(&mut self, folder: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_folder(folder);
        self.desk.selected_folder = folder.map(str::to_owned);
        self.sidebar.collapsed = false;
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

    fn move_cursor(&mut self, to: Item, cx: &mut Context<Self>) {
        let row = self.rows().iter().position(|row| Item::of(row) == to);
        if let Some(row) = row {
            self.sidebar.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        self.sidebar.cursor = to;
        self.sidebar.cursor_shown = true;
        cx.notify();
    }

    /// The root and the rows, as places the cursor can be.
    fn items(&self) -> Vec<Item> {
        let rows = if self.sidebar.root_closed { Vec::new() } else { self.rows() };
        std::iter::once(Item::Root).chain(rows.iter().map(Item::of)).collect()
    }

    fn step_cursor(&mut self, step: isize, cx: &mut Context<Self>) {
        let items = self.items();
        let at = items.iter().position(|i| *i == self.sidebar.cursor).unwrap_or(0);
        let next = at.saturating_add_signed(step).min(items.len() - 1);
        self.move_cursor(items[next].clone(), cx);
    }

    /// Right: opens a closed folder, or goes to the first row in an open one.
    fn expand(&mut self, cx: &mut Context<Self>) {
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
        let text = before + &typed.to_lowercase();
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
        self.sidebar.collapsed = false;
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
        self.sidebar.cursor_shown = true;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    // Drawing.

    pub(super) fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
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
            .child(content)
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
    fn render_sidebar_header(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
        let icon = if self.workspace.is_hackmd() { Icon::Folder } else { Icon::FolderOpen };
        let switcher = div()
            .id("workspace-switcher")
            .flex()
            .items_center()
            .h(px(32.))
            .max_w(px(self.sidebar.width - 56.))
            .px(px(8.))
            .rounded(px(Theme::RADIUS_SMALL))
            .hover(|d| d.bg(colors.element_bg_hover))
            .when(self.switcher.is_some(), |d| d.bg(colors.element_bg_hover))
            .child(ui::icon(icon, 16, colors.text_subtle))
            .child(
                div()
                    .ml(px(10.))
                    .mr(px(8.))
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(self.workspace_name())),
            )
            .child(ui::icon(Icon::ChevronsUpDown, 14, colors.text_subtle))
            .on_click(cx.listener(|this, _, window, cx| this.open_switcher(window, cx)));
        let search = ui::icon_button("search-notes", Icon::Search, 32., 16, true, cx)
            .tooltip(ui::tooltip("Search notes", self.keys("search-notes", cx).map(Into::into)))
            .on_click(cx.listener(|this, _, window, cx| this.search_notes(window, cx)));
        header
            .child(div().flex().items_center().justify_between().child(switcher).child(search))
            .children(self.render_switcher(cx))
    }

    /// The list of notes: the tree, results, or what says why there are none.
    fn render_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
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
            .into_any_element()
    }

    fn render_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mac = Self::is_mac(cx);
        let rows = if self.sidebar.root_closed { Vec::new() } else { self.rows() };
        let count = rows.len();
        let list = uniform_list(
            "tree-rows",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                let rows = this.rows();
                range
                    .filter_map(|i| rows.get(i).map(|row| this.render_row(i, row, window, cx)))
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
                if !this.workspace.is_hackmd() {
                    this.start_rename(this.sidebar.cursor.clone(), window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &TreeDelete, window, cx| match this.sidebar.cursor.clone() {
                _ if this.workspace.is_hackmd() => {}
                Item::Note(id) => this.ask_delete(&id, window, cx),
                Item::Folder(id) => this.ask_delete_folder(&id, window, cx),
                Item::Root | Item::Tag(_) => {}
            }))
            .on_key_down(cx.listener(|this, event, _, cx| this.type_ahead(event, cx)))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.render_root(window, cx))
            .child(div().relative().flex_1().min_h_0().child(list).child(fades))
            .child(bar)
            .into_any_element()
    }

    /// The Files row over the tree.
    fn render_root(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let local = !self.workspace.is_hackmd();
        let (icon, name) = self.root_label();
        let label = if local { "Files".into() } else { name };
        let selected = self.desk.selected_folder.is_none() && self.active_note_id().is_none();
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
        let view_open = self.menu.as_ref().is_some_and(|m| m.place == MenuPlace::ViewOptions);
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
            .when(!view_open, |d| d.invisible().group_hover("root", |d| d.visible()))
            .child(expand)
            .child(view)
            .when(local, |d| d.child(folder))
            .child(note);
        let open = !self.sidebar.root_closed;
        // Its menu keeps the row as it is under the pointer.
        let arrow = if open { Icon::ChevronDown } else { Icon::ChevronRight };
        let icon = if view_open { arrow } else { icon };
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
            .text_color(if selected || view_open { colors.text_default } else { colors.text_subtle })
            .when(view_open, |d| d.bg(colors.element_bg_hover))
            .hover(move |d| d.bg(colors.element_bg_hover).text_color(colors.text_emphasize))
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
            .drag_over::<DraggedNote>(move |d, _, _, _| d.bg(colors.primary_soft))
            .on_drop(cx.listener(|this, dragged: &DraggedNote, _, cx| this.drop_on_folder(dragged, None, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.open_root_menu(event.position, window, cx)
                }),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.desk.selected_folder = None;
                this.sidebar.root_closed = false;
                this.clicked(Item::Root, window, cx);
            }))
    }

    /// After a click in the tree: the keyboard goes there, without showing the cursor.
    fn clicked(&mut self, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.cursor = item;
        self.sidebar.cursor_shown = false;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn cursor_ring(&self, item: &Item, window: &Window) -> bool {
        self.sidebar.cursor_shown && self.sidebar.cursor == *item && self.focus_handle.is_focused(window)
    }

    fn drop_on_folder(&mut self, dragged: &DraggedNote, folder: Option<&str>, cx: &mut Context<Self>) {
        if !self.workspace.is_hackmd() {
            self.move_note(&dragged.id, folder, cx);
        }
    }

    fn render_row(&self, index: usize, row: &Row, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.colors().clone();
        let group: SharedString = format!("row-{index}").into();
        let item = Item::of(row);
        let active = self.active_note_id();
        let active_folder = active.as_deref().and_then(|id| self.tree.note(id)).map(|n| n.folder.clone());
        let selected_folder = &self.desk.selected_folder;
        let selected = match &item {
            Item::Note(id) => {
                Some(id) == active.as_ref()
                    && (selected_folder.is_none() || active_folder.as_ref() == Some(selected_folder))
            }
            // The selected note's row stands for its folder.
            Item::Folder(id) => {
                Some(id) == selected_folder.as_ref() && active_folder.as_ref() != Some(selected_folder)
            }
            Item::Root | Item::Tag(_) => false,
        };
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
        let label = match renaming {
            Some(field) => div()
                .key_context("RowName")
                .on_action(cx.listener(|this, _: &KeepName, window, cx| this.finish_rename(true, window, cx)))
                .on_action(
                    cx.listener(|this, _: &DropName, window, cx| this.finish_rename(false, window, cx)),
                )
                .on_mouse_down_out(cx.listener(|this, _, window, cx| this.finish_rename(true, window, cx)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .flex_1()
                .min_w_0()
                .h(px(24.))
                .px(px(4.))
                .ml(px(-5.))
                .border_1()
                .border_color(colors.primary_default)
                .rounded(px(Theme::RADIUS_SMALL))
                .bg(colors.background_default)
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
        let pill = div()
            .id(("row", index))
            .absolute()
            .left(px(INDENT * (row.depth + 1) as f32))
            .right_0()
            .top_0()
            .h(px(32.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(Theme::RADIUS_SMALL))
            .text_color(if selected { colors.text_emphasize } else { colors.text_subtle })
            .when(selected, |d| d.bg(colors.background_selected_solid))
            .when(!selected, |d| {
                d.hover(move |d| d.bg(colors.background_hover).text_color(colors.text_emphasize))
            });
        let pill = match &row.kind {
            RowKind::Folder { id, open } => self.folder_row(pill, index, id, *open, group.clone(), label, cx),
            RowKind::Tag { tag, open, count } => {
                self.tag_row(pill, index, tag, *open, *count, group.clone(), label, cx)
            }
            RowKind::Note { id, updated_at } => self.note_row(pill, id, *updated_at, &row.label, label, cx),
        };
        div()
            .group(group)
            .relative()
            .h(px(ROW))
            .w_full()
            .when(self.preferences.tree_guides, |d| d.children(guides))
            .child(pill.children(self.cursor_ring(&item, window).then(|| cursor_ring(cx))))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn folder_row(
        &self,
        pill: gpui::Stateful<gpui::Div>,
        index: usize,
        id: &str,
        open: bool,
        group: SharedString,
        label: AnyElement,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let accent = cx.colors().primary_soft;
        let local = !self.workspace.is_hackmd();
        let actions = div()
            .flex()
            .flex_none()
            .mr(px(-8.))
            .invisible()
            .group_hover(group.clone(), |d| d.visible())
            .when(local, |d| {
                let (note, folder, menu) = (id.to_owned(), id.to_owned(), id.to_owned());
                d.child(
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
                        .tooltip(ui::tooltip("More actions", None))
                        .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_folder_menu(&menu, event.position(), window, cx);
                        })),
                )
            });
        let (toggle, click, menu, drop) = (id.to_owned(), id.to_owned(), id.to_owned(), id.to_owned());
        pill.child(folder_icon(group, ("toggle", index), open, 14, cx).on_click(cx.listener(
            move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_folder(&toggle, cx);
            },
        )))
        .child(label)
        .child(actions)
        .drag_over::<DraggedNote>(move |d, _, _, _| d.bg(accent))
        .on_drop(cx.listener(move |this, dragged: &DraggedNote, _, cx| {
            this.drop_on_folder(dragged, Some(&drop), cx)
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.open_folder_menu(&menu, event.position, window, cx)
            }),
        )
        // Selects the folder and opens it; clicking an open one closes it.
        .on_click(cx.listener(move |this, _, window, cx| {
            this.toggle_folder(&click, cx);
            this.desk.selected_folder = Some(click.clone());
            this.clicked(Item::Folder(click.clone()), window, cx);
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
            this.toggle_tag(&click, cx);
            this.clicked(Item::Tag(click.clone()), window, cx);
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
        let dragged = DraggedNote { id: id.to_owned(), title: title.to_owned().into() };
        pill.child(ui::icon(ui::note_icon(self.tree.kind(id)), 14, colors.icon_subtle))
            .child(label)
            .child(date(updated_at, cx))
            .on_drag(dragged, |note, _, _, cx| DragLabel::show(note.title.clone(), cx))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_note_menu(&menu, event.position, window, cx)
                }),
            )
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                this.preview_note(&click, cx);
                this.clicked(Item::Note(click.clone()), window, cx);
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
            .children(rows);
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
            .text_color(colors.text_subtle)
            .hover(move |d| d.bg(colors.background_hover).text_color(colors.text_emphasize))
            .child(ui::icon(ui::note_icon(self.tree.kind(&result.note_id)), 16, colors.icon_subtle))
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

    // The workspace switcher.

    pub(super) fn open_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.switcher.take().is_some() {
            return self.focus_content(window, cx);
        }
        self.close_popups();
        self.sidebar.collapsed = false;
        self.sidebar.leave_search();
        let handle = cx.focus_handle();
        window.focus(&handle, cx);
        self.switcher = Some(handle);
        cx.notify();
    }

    pub fn switcher_is_open(&self) -> bool {
        self.switcher.is_some()
    }

    fn close_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.switcher = None;
        self.focus_content(window, cx);
        cx.notify();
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

    fn change_vault(&mut self, change: crate::settings::VaultChange, cx: &mut Context<Self>) {
        self.save_settings(crate::settings::Update { vault: Some(change), ..Default::default() }, cx);
        if self.workspace.is_hackmd() {
            self.switch_workspace(crate::hackmd::Workspace::Local, cx);
        }
    }

    fn render_switcher(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let handle = self.switcher.as_ref()?;
        let colors = cx.colors().clone();
        let mac = Self::is_mac(cx);
        let hackmd = self.hackmd_workspaces();
        let no_account = hackmd.is_empty();
        let mut rows: Vec<AnyElement> = Vec::new();
        let personal = if no_account { vec![crate::hackmd::Workspace::personal()] } else { hackmd };
        for (i, workspace) in personal.into_iter().enumerate() {
            let selected = workspace == self.workspace;
            let keys = (i < 9).then(|| if mac { format!("⌘{}", i + 1) } else { format!("Ctrl+{}", i + 1) });
            let name = workspace.name().to_owned();
            rows.push(
                switcher_row(("workspace", i), selected, cx)
                    .pl(px(10.))
                    .child(ui::icon(Icon::Folder, 18, colors.icon_default))
                    .child(div().flex_1().truncate().child(name))
                    .children(keys.map(|keys| {
                        div()
                            .font_weight(FontWeight::NORMAL)
                            .text_size(cx.theme().xxs())
                            .text_color(colors.text_subtle)
                            .child(keys)
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_switcher(window, cx);
                        if no_account {
                            this.open_settings(Page::Hackmd, window, cx);
                        } else {
                            this.switch_workspace(workspace.clone(), cx);
                        }
                    }))
                    .into_any_element(),
            );
        }
        let manage = ui::icon_button("manage-folders", Icon::Settings2, 24., 14, true, cx)
            .tooltip(ui::tooltip("Manage local folders", None))
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_switcher(window, cx);
                this.open_settings(Page::Vault, window, cx);
            }));
        let add = ui::icon_button("add-folder", Icon::FolderPlus, 24., 14, true, cx)
            .tooltip(ui::tooltip("Add local folder", None))
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_switcher(window, cx);
                this.choose_vault(cx);
            }));
        let heading = div()
            .flex()
            .items_center()
            .mt(px(6.))
            .pt(px(4.))
            .pl(px(8.))
            .pr(px(2.))
            .border_t_1()
            .border_color(colors.border_subtle)
            .child(
                div()
                    .flex_1()
                    .text_size(cx.theme().xxs())
                    .line_height(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.text_subtle)
                    .child("LOCAL FOLDERS"),
            )
            .child(manage)
            .child(add);
        // The folder this run was started with may not be in the settings.
        let mut folders: Vec<(Option<String>, std::path::PathBuf)> = self
            .settings
            .iter()
            .flat_map(|s| &s.saved().local_vault.vaults)
            .map(|v| (Some(v.id.clone()), v.path.clone().into()))
            .collect();
        if let Some(started) = &self.started_with
            && !folders.iter().any(|(_, path)| path == started)
        {
            folders.insert(0, (None, started.clone()));
        }
        let folders = folders.into_iter().enumerate().map(|(i, (id, path))| {
            let selected = !self.workspace.is_hackmd() && self.root.as_ref() == Some(&path);
            let name = folder_name(&path);
            switcher_row(("folder", i), selected, cx)
                .pl(px(12.))
                .child(ui::icon(
                    Icon::FolderOpen,
                    14,
                    if selected { colors.primary_default } else { colors.icon_default },
                ))
                .child(div().ml(px(2.)).flex_1().truncate().child(name))
                .children(selected.then(|| ui::icon(Icon::Check, 14, colors.text_subtle)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    match &id {
                        Some(id) => {
                            this.change_vault(crate::settings::VaultChange::Activate(id.clone()), cx);
                        }
                        None => this.switch_workspace(crate::hackmd::Workspace::Local, cx),
                    }
                    this.close_switcher(window, cx);
                }))
        });
        let popup = div()
            .id("switcher")
            .key_context("Switcher")
            .track_focus(handle)
            .occlude()
            .on_action(
                cx.listener(|this, _: &crate::menu::Dismiss, window, cx| this.close_switcher(window, cx)),
            )
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close_switcher(window, cx)))
            .w(px(288.))
            .p(px(6.))
            .bg(colors.background_raised)
            .border_1()
            .border_color(colors.border_default)
            .rounded(px(Theme::RADIUS_SMALL))
            .shadow(ui::raised_shadow())
            .children(rows)
            .child(heading)
            .children(folders);
        let place = div().absolute().left(px(8.)).top(px(48.));
        Some(place.child(gpui::deferred(popup).with_priority(2)).into_any_element())
    }
}

fn switcher_row(id: impl Into<gpui::ElementId>, selected: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let colors = cx.colors().clone();
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(32.))
        .pr(px(10.))
        .rounded(px(Theme::RADIUS_SMALL))
        .text_size(cx.theme().xs())
        .font_weight(FontWeight::MEDIUM)
        .when(selected, |d| d.bg(colors.background_selected_solid))
        .when(!selected, |d| d.hover(move |d| d.bg(colors.element_bg_hover)))
}

/// A folder's icon, which turns into an arrow under the pointer and opens or closes the folder.
fn folder_icon(
    group: impl Into<SharedString>,
    id: impl Into<gpui::ElementId>,
    open: bool,
    size: u32,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let folder = if open { Icon::FolderOpen } else { Icon::Folder };
    arrow_icon(group, id, folder, open, size, cx)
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
    let (color, hovered) = (cx.colors().icon_subtle, cx.colors().text_default);
    let group = group.into();
    let arrow = if open { Icon::ChevronDown } else { Icon::ChevronRight };
    div()
        .id(id)
        .relative()
        .flex_none()
        .size(px(size as f32))
        .child(div().group_hover(group.clone(), |d| d.invisible()).child(ui::icon(icon, size, color)))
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
fn tree_button(id: impl Into<gpui::ElementId>, icon: Icon, size: f32, cx: &App) -> gpui::Stateful<gpui::Div> {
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
fn date(millis: Option<i64>, cx: &App) -> gpui::Div {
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
fn cursor_ring(cx: &App) -> gpui::Div {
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
fn list_fades(handle: &ScrollHandle, cx: &App) -> impl IntoElement + use<> {
    let fades = edge_fades(handle, Axis::Vertical, 32., cx.colors().background_muted);
    div().absolute().top_0().bottom_0().left_0().right(scrollbar::gutter(cx)).child(fades)
}
