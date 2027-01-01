//! The editor view: GPUI glue around `Document`, `markdown` and `display`.
//!
//! - `Editor` is the GPUI entity. It owns the document, handles key actions and mouse events,
//!   and implements `EntityInputHandler`, which is how the platform's input method (IME)
//!   inserts and composes text. That part follows gpui's `examples/input.rs`.
//! - `EditorElement` (`element.rs`) paints the note. `Layout` (`layout.rs`) says where every line
//!   is, and maps between pixels and source offsets for clicks and the cursor. `style.rs` has the
//!   look of each kind of line and text, `inline.rs` puts text of several sizes on one row, and
//!   `atoms.rs` and `table.rs` draw what is not text.
//!
//! The completion menu (`Menu`) floats under the word being completed. While it is open, Up,
//! Down, Enter and Escape act on it instead of the text.
//!
//! Each frame re-parses nothing: `analysis` is refreshed after each edit, in `analyze`.

use crate::completion::Menu;
use crate::document::completions::{Host, LocalTime};
use crate::document::{Document, EditKind};
use crate::markdown::code::Highlighter;
use crate::markdown::{self, Active, Analysis, Atom};
use crate::rich::Pictures;
use crate::scrollbar::{self, scrollbar};
use crate::theme::ActiveTheme;
pub use ai::{AiEvent, AiResult};
use ai::{AiState, DiscardAnswer};
use cards::Cards;
pub use cards::{CardSource, Embed, NoteCard};
use cell::Cell;
use element::EditorElement;
use find::{CloseFind, Find, FindNext, FindPrevious, FindState};
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, EntityInputHandler, FocusHandle, Focusable,
    IntoElement, KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    Render, ScrollHandle, UTF16Selection, UniformListScrollHandle, Window, actions, div, point, prelude::*,
    px, size,
};
use images::Images;
pub use images::{ImageLoader, decode_image};
use layout::{Heights, Layout, WidgetKind};
use modes::Modes;
use reveal::Shown;
use std::cell::RefCell;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

mod ai;
mod atoms;
mod cards;
mod cell;
mod completions;
mod element;
mod find;
mod images;
mod inline;
mod layout;
mod modes;
mod reveal;
mod style;
mod table;

actions!(
    editor,
    [
        Backspace,
        Delete,
        Enter,
        ShiftEnter,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        Home,
        End,
        SelectHome,
        SelectEnd,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        DeleteWordLeft,
        DeleteWordRight,
        DeleteToLineStart,
        DocumentStart,
        DocumentEnd,
        SelectDocumentStart,
        SelectDocumentEnd,
        SelectAll,
        Copy,
        Cut,
        Paste,
        Undo,
        Redo,
        Save,
        ShowCompletions,
        CloseCompletions,
        PageUp,
        PageDown,
        SelectPageUp,
        SelectPageDown,
        LineStart,
        LineEnd,
        SelectLineStart,
        SelectLineEnd,
        DeleteToLineEnd,
        Indent,
        Outdent,
        NewLineBelow,
        SplitLine,
        MoveLinesUp,
        MoveLinesDown,
        CopyLinesUp,
        CopyLinesDown,
        DeleteLines,
        SelectLines,
        Transpose,
        ToggleComment,
        ToggleBlockComment,
    ]
);

/// `secondary!("s")` is Cmd-S on macOS and Ctrl-S elsewhere.
macro_rules! secondary {
    ($keys:literal) => {
        if cfg!(target_os = "macos") { concat!("cmd-", $keys) } else { concat!("ctrl-", $keys) }
    };
}

/// Keys that edit text the same way in a note and in a one-line text box, for the key context
/// `context`.
pub(crate) fn bind_text_keys(context: &'static str, cx: &mut App) {
    let editor = Some(context);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, editor),
        KeyBinding::new("shift-backspace", Backspace, editor),
        KeyBinding::new("delete", Delete, editor),
        KeyBinding::new("left", Left, editor),
        KeyBinding::new("right", Right, editor),
        KeyBinding::new("shift-left", SelectLeft, editor),
        KeyBinding::new("shift-right", SelectRight, editor),
        KeyBinding::new("home", Home, editor),
        KeyBinding::new("end", End, editor),
        KeyBinding::new("shift-home", SelectHome, editor),
        KeyBinding::new("shift-end", SelectEnd, editor),
        KeyBinding::new(secondary!("a"), SelectAll, editor),
        KeyBinding::new(secondary!("c"), Copy, editor),
        KeyBinding::new(secondary!("x"), Cut, editor),
        KeyBinding::new(secondary!("v"), Paste, editor),
        KeyBinding::new(secondary!("z"), Undo, editor),
        KeyBinding::new(secondary!("shift-z"), Redo, editor),
    ]);
    if cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("cmd-left", Home, editor),
            KeyBinding::new("cmd-right", End, editor),
            KeyBinding::new("cmd-shift-left", SelectHome, editor),
            KeyBinding::new("cmd-shift-right", SelectEnd, editor),
            KeyBinding::new("ctrl-a", LineStart, editor),
            KeyBinding::new("ctrl-e", LineEnd, editor),
            KeyBinding::new("ctrl-shift-a", SelectLineStart, editor),
            KeyBinding::new("ctrl-shift-e", SelectLineEnd, editor),
            KeyBinding::new("ctrl-b", Left, editor),
            KeyBinding::new("ctrl-f", Right, editor),
            KeyBinding::new("ctrl-shift-b", SelectLeft, editor),
            KeyBinding::new("ctrl-shift-f", SelectRight, editor),
            KeyBinding::new("ctrl-d", Delete, editor),
            KeyBinding::new("ctrl-h", Backspace, editor),
            KeyBinding::new("ctrl-k", DeleteToLineEnd, editor),
            KeyBinding::new("ctrl-t", Transpose, editor),
            KeyBinding::new("ctrl-alt-h", DeleteWordLeft, editor),
            KeyBinding::new("alt-left", WordLeft, editor),
            KeyBinding::new("alt-right", WordRight, editor),
            KeyBinding::new("alt-shift-left", SelectWordLeft, editor),
            KeyBinding::new("alt-shift-right", SelectWordRight, editor),
            KeyBinding::new("alt-backspace", DeleteWordLeft, editor),
            KeyBinding::new("alt-delete", DeleteWordRight, editor),
            KeyBinding::new("cmd-backspace", DeleteToLineStart, editor),
            KeyBinding::new("cmd-delete", DeleteToLineEnd, editor),
        ]);
    } else {
        cx.bind_keys([
            KeyBinding::new("ctrl-left", WordLeft, editor),
            KeyBinding::new("ctrl-right", WordRight, editor),
            KeyBinding::new("ctrl-shift-left", SelectWordLeft, editor),
            KeyBinding::new("ctrl-shift-right", SelectWordRight, editor),
            KeyBinding::new("ctrl-backspace", DeleteWordLeft, editor),
            KeyBinding::new("ctrl-delete", DeleteWordRight, editor),
            KeyBinding::new("ctrl-y", Redo, editor),
        ]);
    }
}

/// The editor's key bindings.
pub fn bind_keys(cx: &mut App) {
    bind_text_keys("Editor", cx);
    find::bind_keys(cx);
    modes::bind_keys(cx);
    let editor = Some("Editor");
    let mac = cfg!(target_os = "macos");
    let pick = |mac_keys: &'static str, keys: &'static str| if mac { mac_keys } else { keys };
    cx.bind_keys([
        KeyBinding::new("enter", Enter, editor),
        KeyBinding::new("shift-enter", ShiftEnter, editor),
        KeyBinding::new(secondary!("enter"), NewLineBelow, editor),
        KeyBinding::new("tab", Indent, editor),
        KeyBinding::new("shift-tab", Outdent, editor),
        KeyBinding::new("pageup", PageUp, editor),
        KeyBinding::new("pagedown", PageDown, editor),
        KeyBinding::new("shift-pageup", SelectPageUp, editor),
        KeyBinding::new("shift-pagedown", SelectPageDown, editor),
        KeyBinding::new("alt-up", MoveLinesUp, editor),
        KeyBinding::new("alt-down", MoveLinesDown, editor),
        KeyBinding::new("alt-shift-up", CopyLinesUp, editor),
        KeyBinding::new("alt-shift-down", CopyLinesDown, editor),
        KeyBinding::new(secondary!("shift-k"), DeleteLines, editor),
        KeyBinding::new(pick("ctrl-l", "alt-l"), SelectLines, editor),
        KeyBinding::new(secondary!("/"), ToggleComment, editor),
        KeyBinding::new("alt-shift-a", ToggleBlockComment, editor),
        KeyBinding::new("up", Up, editor),
        KeyBinding::new("down", Down, editor),
        KeyBinding::new("shift-up", SelectUp, editor),
        KeyBinding::new("shift-down", SelectDown, editor),
        KeyBinding::new(pick("cmd-up", "ctrl-home"), DocumentStart, editor),
        KeyBinding::new(pick("cmd-down", "ctrl-end"), DocumentEnd, editor),
        KeyBinding::new(pick("cmd-shift-up", "ctrl-shift-home"), SelectDocumentStart, editor),
        KeyBinding::new(pick("cmd-shift-down", "ctrl-shift-end"), SelectDocumentEnd, editor),
        // In the workbench, saving is a command with keys of its own.
        KeyBinding::new(secondary!("s"), Save, Some("Editor && !Workbench")),
        // CodeMirror's completion keys: Ctrl-Space on every platform, and Alt-` on macOS.
        KeyBinding::new("ctrl-space", ShowCompletions, editor),
        KeyBinding::new("alt-`", ShowCompletions, editor),
        KeyBinding::new("escape", CloseCompletions, editor),
    ]);
    if mac {
        cx.bind_keys([
            KeyBinding::new("ctrl-up", PageUp, editor),
            KeyBinding::new("ctrl-down", PageDown, editor),
            KeyBinding::new("ctrl-shift-up", SelectPageUp, editor),
            KeyBinding::new("ctrl-shift-down", SelectPageDown, editor),
            KeyBinding::new("ctrl-v", PageDown, editor),
            KeyBinding::new("ctrl-p", Up, editor),
            KeyBinding::new("ctrl-n", Down, editor),
            KeyBinding::new("ctrl-shift-p", SelectUp, editor),
            KeyBinding::new("ctrl-shift-n", SelectDown, editor),
            KeyBinding::new("ctrl-o", SplitLine, editor),
            KeyBinding::new("cmd-home", DocumentStart, editor),
            KeyBinding::new("cmd-end", DocumentEnd, editor),
        ]);
    }
    // Of two bindings in the same context the later one counts, and an answer of AI comes first.
    ai::bind_keys(cx);
}

pub struct Editor {
    focus_handle: FocusHandle,
    pub doc: Document,
    pub path: Option<PathBuf>,
    analysis: Analysis,
    /// The byte range of each line of the text.
    line_ranges: Vec<Range<usize>>,
    /// Where the cursor is, for what shows its source. It stays put while the mouse selects, so text
    /// does not move under the pointer.
    revealed: Option<Active>,
    /// Opened without the keyboard: nothing shows where the cursor is until the editor gets it.
    pub quiet: bool,
    scroll: ScrollHandle,
    /// Bring the cursor into view in the next frame.
    follow_cursor: bool,
    /// The checkbox or link arrow under the pointer, by its place in the source.
    hovered: Option<usize>,
    /// What was painted last frame, for hit-testing and IME bounds.
    layout: Option<Rc<Layout>>,
    selecting: bool,
    /// Not 0 for a moment after the mouse is released: which release that was.
    settling: usize,
    /// The x the cursor aims for when moving up and down through lines of different lengths.
    goal_x: Option<Pixels>,
    dirty: bool,
    /// The line that was copied without a selection. Pasting it makes it a line again.
    copied_line: Option<String>,
    /// The note's diagrams and formulas, kept between frames.
    pictures: RefCell<Pictures>,
    images: Images,
    cards: Cards,
    /// Heights of lines shaped earlier, for laying out lines that are not in view.
    heights: RefCell<Heights>,
    /// The colours of the note's code.
    highlighter: RefCell<Highlighter>,
    /// The open completion menu.
    menu: Option<Menu>,
    menu_scroll: UniformListScrollHandle,
    find: FindState,
    /// The text that [`Self::show`] marks for a moment.
    shown: Option<Shown>,
    /// What completions read from the app: notes, tags, the user's name, the time.
    host: HostSource,
    /// The table cell being edited, which the selection is in.
    cell: Option<Cell>,
    /// HackMD's decorations of each line, kept between edits.
    lines: markdown::LineCache,
    /// Vim and the like.
    modes: Modes,
    ai: AiState,
}

/// Gives what the editor asks the app for, at the moment it asks.
pub type HostSource = Rc<dyn for<'a> Fn(&'a App) -> Box<dyn Host + 'a>>;

/// The host of a lone editor: it knows only the local time.
struct LocalHost;

impl Host for LocalHost {
    fn now(&self) -> LocalTime {
        local_time()
    }
}

/// The time now, where the user is.
pub fn local_time() -> LocalTime {
    let now = jiff::Zoned::now();
    let part = |n: i8| n as u32;
    LocalTime {
        year: now.year().into(),
        month: part(now.month()),
        day: part(now.day()),
        hour: part(now.hour()),
        minute: part(now.minute()),
    }
}

impl Editor {
    pub fn new(text: String, path: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let mut doc = Document::new(text);
        doc.move_to(markdown::index::initial_cursor(&doc.text), false);
        let mut editor = Self {
            focus_handle: cx.focus_handle(),
            doc,
            path,
            analysis: Analysis::default(),
            line_ranges: Vec::new(),
            revealed: None,
            quiet: false,
            scroll: ScrollHandle::new(),
            follow_cursor: false,
            hovered: None,
            layout: None,
            selecting: false,
            settling: 0,
            goal_x: None,
            dirty: false,
            copied_line: None,
            pictures: RefCell::default(),
            images: Images::default(),
            heights: RefCell::default(),
            highlighter: RefCell::default(),
            menu: None,
            menu_scroll: UniformListScrollHandle::new(),
            find: FindState::default(),
            shown: None,
            host: Rc::new(|_| Box::new(LocalHost)),
            cards: Cards::default(),
            cell: None,
            lines: markdown::LineCache::default(),
            modes: Modes::default(),
            ai: AiState::default(),
        };
        editor.analyze();
        cx.on_release(|editor, cx| {
            let pictures = editor.pictures.get_mut();
            pictures.forget_all();
            for image in pictures.take_dropped().into_iter().chain(editor.images.take_all()) {
                cx.drop_image(image, None);
            }
        })
        .detach();
        editor
    }

    /// Reads the text again after a change.
    fn analyze(&mut self) {
        self.analysis = markdown::analyze_cached(&self.doc.text, &mut self.lines);
        self.line_ranges = markdown::line_ranges(&self.doc.text);
        self.cards.find(&self.doc.text, &self.line_ranges, &self.analysis.lines);
        // Forget the code of blocks that are gone.
        self.highlighter.get_mut().keep(self.analysis.fences.len());
        self.find.refresh(&self.doc.text);
        self.follow_ai();
        self.check_cell();
        // Where the source shows must fit the new text, even while the mouse is down.
        if self.revealed.is_some() {
            self.reveal();
        }
    }

    /// Shows the source of what the cursor is in now.
    fn reveal(&mut self) {
        self.revealed = Some(self.active());
    }

    /// The line that holds source offset `offset`.
    fn line_of(&self, offset: usize) -> usize {
        self.line_ranges.partition_point(|r| r.end < offset)
    }

    /// Shows `text`, as another tab of the same note has it now. The cursor stays where it was in
    /// the text, and the change can be undone here too. Emits no event.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let old = &self.doc.text;
        if old == text {
            return;
        }
        // Only the part that differs changes, so a cursor outside it does not move.
        let common = |a: &mut dyn Iterator<Item = (char, char)>| -> usize {
            a.take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum()
        };
        let start = common(&mut old.chars().zip(text.chars()));
        let end = common(&mut old[start..].chars().rev().zip(text[start..].chars().rev()));
        let (old_end, new_end) = (old.len() - end, text.len() - end);
        let cursor = match self.doc.cursor() {
            cursor if cursor >= old_end => cursor - old_end + new_end,
            cursor => cursor.min(start),
        };
        self.menu = None;
        self.keep_cell(|editor| {
            editor.doc.replace(start..old_end, &text[start..new_end], EditKind::Other);
            editor.doc.move_to(cursor, false);
            editor.analyze();
        });
        cx.notify();
    }

    /// Puts `text` in place of the selection, and the cursor after it.
    pub fn insert(&mut self, text: &str, cx: &mut Context<Self>) {
        self.menu = None;
        self.shown = None;
        self.keep_cell(|editor| {
            editor.doc.replace(editor.doc.selection.clone(), text, EditKind::Other);
            editor.analyze();
        });
        self.follow_cursor = true;
        self.dirty = true;
        self.goal_x = None;
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    /// Lets completions read notes, tags and the user from the app.
    pub fn ask(&mut self, host: HostSource) {
        self.host = host;
    }

    /// The open completion menu.
    pub fn menu(&self) -> Option<&Menu> {
        self.menu.as_ref()
    }

    /// Call after the text changed. Closes the completion menu; typing reopens it after.
    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.shown = None;
        self.analyze();
        self.sync_mode();
        self.follow_cursor = true;
        self.dirty = true;
        self.goal_x = None;
        cx.emit(EditorEvent::Changed);
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    /// Undoes or redoes the last change.
    pub fn step_history(&mut self, undo: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_cell(|editor| {
            if undo {
                editor.doc.undo()
            } else {
                editor.doc.redo()
            }
            editor.changed(window, cx);
        });
    }

    /// Makes changes from outside the text, as one undo step.
    pub fn edit(&mut self, changes: &[(Range<usize>, String)], window: &mut Window, cx: &mut Context<Self>) {
        self.doc.edit(changes);
        self.changed(window, cx);
    }

    /// Call after only the selection changed.
    fn moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.offer_ai(false, cx);
        self.check_cell();
        self.sync_mode();
        self.follow_cursor = true;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    // Key actions.

    fn backspace(&mut self, _: &Backspace, w: &mut Window, cx: &mut Context<Self>) {
        if self.cell.is_some() {
            return self.delete_in_cell(self.next_in_cell(false), w, cx);
        }
        if let Some(table) = self.table_beside(true) {
            self.go(table.start, false, w, cx);
            return self.go(table.end, true, w, cx);
        }
        let menu = self.menu.take();
        if !self.doc.delete_markup() {
            self.doc.backspace();
        }
        self.changed(w, cx);
        // Deleting filters an open menu again, but does not open one.
        if let Some(menu) = menu {
            self.refresh_completions(menu, cx);
        }
    }
    fn delete(&mut self, _: &Delete, w: &mut Window, cx: &mut Context<Self>) {
        if self.cell.is_some() {
            return self.delete_in_cell(self.next_in_cell(true), w, cx);
        }
        if let Some(table) = self.table_beside(false) {
            self.go(table.start, false, w, cx);
            return self.go(table.end, true, w, cx);
        }
        self.doc.delete();
        self.changed(w, cx);
    }
    fn enter(&mut self, _: &Enter, w: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            return self.accept(w, cx);
        }
        if self.cell.is_some() {
            return self.go_to_next_cell(true, w, cx);
        }
        if !self.doc.continue_markup() {
            self.doc.new_line();
        }
        self.changed(w, cx);
    }
    /// Edits whole lines. Does nothing in a table's cell.
    fn edit_lines(&mut self, edit: impl FnOnce(&mut Document), w: &mut Window, cx: &mut Context<Self>) {
        if self.cell.is_some() {
            return;
        }
        edit(&mut self.doc);
        self.changed(w, cx);
    }
    /// Moves the cursor by a character.
    fn step(&mut self, forward: bool, extend: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.cell.is_some() {
            return self.step_in_cell(forward, extend, w, cx);
        }
        self.goal_x = None;
        if forward {
            self.doc.right(extend)
        } else {
            self.doc.left(extend)
        }
        self.moved(w, cx);
    }
    fn left(&mut self, _: &Left, w: &mut Window, cx: &mut Context<Self>) {
        self.step(false, false, w, cx);
    }
    fn right(&mut self, _: &Right, w: &mut Window, cx: &mut Context<Self>) {
        self.step(true, false, w, cx);
    }
    fn select_left(&mut self, _: &SelectLeft, w: &mut Window, cx: &mut Context<Self>) {
        self.step(false, true, w, cx);
    }
    fn select_right(&mut self, _: &SelectRight, w: &mut Window, cx: &mut Context<Self>) {
        self.step(true, true, w, cx);
    }
    fn up(&mut self, _: &Up, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.menu {
            menu.select(-1);
            return self.show_option(cx);
        }
        self.vertical(-1, false, w, cx);
    }
    fn down(&mut self, _: &Down, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.menu {
            menu.select(1);
            return self.show_option(cx);
        }
        self.vertical(1, false, w, cx);
    }
    fn select_up(&mut self, _: &SelectUp, w: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1, true, w, cx);
    }
    fn select_down(&mut self, _: &SelectDown, w: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1, true, w, cx);
    }
    fn home(&mut self, _: &Home, w: &mut Window, cx: &mut Context<Self>) {
        self.go_row_edge(true, false, w, cx);
    }
    fn end(&mut self, _: &End, w: &mut Window, cx: &mut Context<Self>) {
        self.go_row_edge(false, false, w, cx);
    }
    /// To the edge of the row the cursor is on, or if it is there, of its line.
    fn go_row_edge(&mut self, start: bool, extend: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.cell.is_some() {
            return self.go_line_edge(start, extend, w, cx);
        }
        let cursor = self.doc.cursor();
        let line = self.doc.line_bounds(cursor);
        let edge = if start { line.start } else { line.end };
        let row = self.layout.as_ref().and_then(|layout| layout.row_edge(cursor, start));
        let to = row.filter(|to| *to != cursor).unwrap_or(edge);
        let text = &self.doc.text[line.clone()];
        let text_start = line.start + text.len() - text.trim_start().len();
        // The start of a line is where its text starts, unless the cursor is there already.
        let to = if start && to == line.start && cursor != text_start { text_start } else { to };
        self.go(to, extend, w, cx);
    }
    fn go_line_edge(&mut self, start: bool, extend: bool, w: &mut Window, cx: &mut Context<Self>) {
        let line = self.doc.line_bounds(self.doc.cursor());
        self.go(if start { line.start } else { line.end }, extend, w, cx);
    }
    /// Moves the cursor by the height of the view, which scrolls along.
    fn go_page(&mut self, down: bool, extend: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.cell.is_some() {
            return;
        }
        let Some(layout) = self.layout.clone() else { return };
        let Some((caret, row)) = layout.caret(self.doc.cursor()) else { return };
        if !extend && !self.doc.selection.is_empty() {
            let Range { start, end } = self.doc.selection;
            return self.go(if down { end } else { start }, false, w, cx);
        }
        let page = (self.scroll.bounds().size.height - px(5.)).max(row);
        let by = if down { page } else { -page };
        let x = *self.goal_x.get_or_insert(caret.x);
        let to = point(x, caret.y + row / 2. + by);
        let bounds = layout.bounds;
        let theme = cx.theme().clone();
        // What is there now is not laid out yet.
        let there = Layout::new(self, bounds.origin, bounds.size.width, to.y..to.y + px(1.), &theme, w);
        let offset = if to.y < bounds.top() {
            0
        } else if to.y > there.bounds.bottom() {
            self.doc.text.len()
        } else {
            there.offset_at(to)
        };
        let scrolled = self.scroll.offset();
        let y = (scrolled.y - by).clamp(-self.scroll.max_offset().y, px(0.));
        self.scroll.set_offset(point(scrolled.x, y));
        self.doc.move_to(offset, extend);
        self.moved(w, cx);
    }
    /// Moves the cursor to `offset`, or as far as it gets in a table's cell; with `extend`, selects
    /// up to it.
    fn go(&mut self, offset: usize, extend: bool, w: &mut Window, cx: &mut Context<Self>) {
        let offset = self.cell.as_ref().map_or(offset, |c| offset.clamp(c.range.start, c.range.end));
        self.goal_x = None;
        self.doc.move_to(offset, extend);
        self.moved(w, cx);
    }
    fn delete_to(&mut self, offset: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.cell.is_some() {
            return self.delete_in_cell(offset, w, cx);
        }
        self.doc.delete_to(offset);
        self.changed(w, cx);
    }
    fn select_all(&mut self, _: &SelectAll, w: &mut Window, cx: &mut Context<Self>) {
        match &self.cell {
            Some(cell) => {
                self.doc.selection = cell.range.clone();
                self.doc.reversed = false;
            }
            None => self.doc.select_all(),
        }
        self.moved(w, cx);
    }
    /// Without a selection, copies the cursor's line. In a table's cell, copies nothing then.
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let line = self.doc.selection.is_empty();
        if line && self.cell.is_some() {
            return;
        }
        let range = if line { self.doc.selected_lines() } else { self.doc.selection.clone() };
        let text = self.doc.text[range].to_string();
        if !text.is_empty() {
            self.copied_line = line.then(|| text.clone());
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }
    fn cut(&mut self, _: &Cut, w: &mut Window, cx: &mut Context<Self>) {
        self.copy(&Copy, w, cx);
        if self.cell.is_some() {
            return self.delete_in_cell(self.doc.cursor(), w, cx);
        }
        if self.doc.selection.is_empty() {
            self.doc.select_lines();
        }
        self.doc.replace(self.doc.selection.clone(), "", EditKind::Other);
        self.changed(w, cx);
    }
    fn paste(&mut self, _: &Paste, w: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        let images = copied_images(&item);
        if !images.is_empty() {
            return cx.emit(EditorEvent::Attach(images));
        }
        let Some(text) = item.text() else { return };
        if self.cell.is_some() {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            self.replace_in_cell(self.doc.selection.clone(), &text, EditKind::Other, w, cx);
        } else if self.paste_in_mode(&text, w, cx) {
            if self.types() && !self.mode_asks() {
                self.offer_paste_formats(&text, cx);
            }
        } else if self.doc.selection.is_empty() && self.copied_line.as_ref() == Some(&text) {
            // A line that was copied whole goes over this one.
            let start = self.doc.line_bounds(self.doc.cursor()).start;
            let cursor = self.doc.cursor() + text.len() + 1;
            self.doc.replace(start..start, &(text + "\n"), EditKind::Other);
            self.doc.move_to(cursor, false);
            self.changed(w, cx);
        } else if self.doc.paste_link(&text) {
            self.changed(w, cx);
        } else {
            self.doc.replace(self.doc.selection.clone(), &text, EditKind::Other);
            self.changed(w, cx);
            self.offer_paste_formats(&text, cx);
        }
    }
    fn undo(&mut self, _: &Undo, w: &mut Window, cx: &mut Context<Self>) {
        self.step_history(true, w, cx);
    }
    fn redo(&mut self, _: &Redo, w: &mut Window, cx: &mut Context<Self>) {
        self.step_history(false, w, cx);
    }
    /// A note opened from a file saves to it; any other note asks its owner (`EditorEvent::Save`).
    fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        match &self.path {
            Some(path) => {
                match std::fs::write(path, &self.doc.text) {
                    Ok(()) => self.dirty = false,
                    Err(e) => eprintln!("save failed: {e}"),
                }
                cx.notify();
            }
            None => cx.emit(EditorEvent::Save),
        }
    }

    /// Whether the text changed since it was opened or last saved.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Call after the owner saved the text.
    pub fn mark_saved(&mut self, cx: &mut Context<Self>) {
        self.dirty = false;
        cx.notify();
    }

    /// Move the cursor one visual row up (-1) or down (1), keeping its x.
    fn vertical(&mut self, dir: i32, extend: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(layout) = self.layout.clone() else { return };
        let Some((caret, _)) = layout.caret(self.doc.cursor()) else { return };
        let x = *self.goal_x.get_or_insert(caret.x);
        if self.cell.is_some() {
            return self.vertical_in_cell(&layout, x, dir > 0, extend, w, cx);
        }
        let target = layout.next_row(self.doc.cursor(), x, dir > 0);
        self.doc.move_to(target, extend);
        self.moved(w, cx);
    }

    // Mouse.

    fn mouse_down(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus_handle, cx);
        let Some(layout) = self.layout.clone() else { return };
        if let Some((atom, source)) = layout.atom_at(e.position)
            && atoms::clickable(atom.atom)
        {
            return self.click_atom(atom.atom, source, w, cx);
        }
        if let Some((_, card)) = layout.card_at(e.position) {
            if card.on_button(e.position) {
                cx.emit(EditorEvent::OpenCard(card.embed.clone()));
            }
            return;
        }
        if let Some(url) = layout.cell_link_at(e.position).map(|link| link.url.clone()) {
            return cx.emit(EditorEvent::OpenLink(url));
        }
        let mut offset = layout.offset_at(e.position);
        let mut extend = e.modifiers.shift;
        let place = layout.cell_at(e.position);
        match place.as_ref().and_then(|place| Some((place, self.click_cell(place, w, cx)?))) {
            Some((place, same)) => {
                offset = self.cell.as_ref().map_or(offset, |cell| cell.range.start + place.offset);
                extend &= same;
            }
            None => offset = self.leave_cell(offset, w, cx),
        }
        self.goal_x = None;
        self.selecting = true;
        match e.click_count {
            2 | 3 => {
                let range =
                    if e.click_count == 2 { self.doc.word_at(offset) } else { self.doc.line_bounds(offset) };
                self.go(range.start, false, w, cx);
                self.go(range.end, true, w, cx);
            }
            _ => self.go(offset, extend, w, cx),
        }
        self.follow_cursor = false;
    }

    /// Ticks a checkbox, or opens a link.
    fn click_atom(&mut self, atom: Atom, source: Range<usize>, w: &mut Window, cx: &mut Context<Self>) {
        match atom {
            Atom::OpenLink(link) => {
                if let Some(link) = self.analysis.links.get(link as usize) {
                    cx.emit(EditorEvent::OpenLink(link.url.clone()));
                }
            }
            Atom::Checkbox(checked) => {
                let Some(mark) = self.doc.text[source.clone()].find('[') else { return };
                let mark = source.start + mark + 1;
                let len = self.doc.text[mark..].chars().next().map_or(0, char::len_utf8);
                let new = if checked { " " } else { "x" };
                self.doc.replace(mark..mark + len, new, EditKind::Other);
                self.doc.move_to(source.end, false);
                self.changed(w, cx);
            }
            _ => {}
        }
    }
    fn mouse_move(&mut self, e: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && self.cell.is_some() {
            return self.drag_in_cell(e.position, w, cx);
        }
        if self.selecting
            && let Some(layout) = self.layout.clone()
        {
            self.doc.move_to(layout.offset_at(e.position), true);
            return self.moved(w, cx);
        }
        let layout = self.layout.as_ref();
        let atom = layout.and_then(|l| l.atom_at(e.position));
        let atom = atom.filter(|(a, _)| atoms::clickable(a.atom)).map(|(_, source)| source.start);
        let button = || layout?.card_at(e.position).filter(|(_, card)| card.on_button(e.position));
        let link = || Some(layout?.cell_link_at(e.position)?.source);
        let hovered = atom.or_else(|| button().map(|(line, _)| line)).or_else(link);
        if self.hovered != hovered {
            self.hovered = hovered;
            cx.notify();
        }
    }
    /// Source shows a moment after the button is released, so the second click of a double click
    /// lands on the text the first one saw.
    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.selecting) {
            return;
        }
        self.sync_mode();
        self.offer_ai(true, cx);
        cx.notify();
        self.settling += 1;
        let press = self.settling;
        cx.spawn(async move |editor, cx| {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let _ = editor.update(cx, |editor, cx| {
                if editor.settling == press {
                    editor.settling = 0;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Where the cursor for source `offset` was last drawn: top-left and row height.
    pub fn caret_position(&self, offset: usize) -> Option<(Point<Pixels>, Pixels)> {
        self.layout.as_ref()?.caret(offset)
    }

    /// Where the table cell holding source offset `offset` was last drawn, while its table shows
    /// as a grid.
    pub fn table_cell_bounds(&self, offset: usize) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        layout.lines.iter().filter_map(|l| l.widget.as_ref()).find_map(|w| match &w.kind {
            WidgetKind::Table(Some(grid)) => grid
                .cells
                .iter()
                .flatten()
                .find(|c| c.source.start <= offset && offset <= c.source.end)
                .map(|c| c.bounds),
            _ => None,
        })
    }

    /// The source offset a click at window position `p` would put the cursor at.
    pub fn offset_at(&self, p: Point<Pixels>) -> Option<usize> {
        Some(self.layout.as_ref()?.offset_at(p))
    }

    /// Where the editor gets its note's images. Without one, it shows none.
    pub fn load_images_with(&mut self, loader: ImageLoader) {
        self.images.loader = Some(loader);
    }

    /// Frees the pictures the new layout does not use, and loads the images it lacks.
    fn after_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pictures = self.pictures.get_mut();
        pictures.forget_unused();
        for image in pictures.take_dropped() {
            cx.drop_image(image, Some(window));
        }
        for src in self.images.take_wanted() {
            let bytes = self.images.loader.clone().and_then(|load| load(&src, cx));
            self.images.set(src.clone(), images::State::Loading);
            let svg = cx.svg_renderer();
            let image = cx.background_spawn(async move { images::decode(bytes?.await?, svg) });
            cx.spawn(async move |editor, cx| {
                let state = image.await.map_or(images::State::Unavailable, images::State::Ready);
                let _ = editor.update(cx, |editor, cx| {
                    editor.images.set(src, state);
                    cx.notify();
                });
            })
            .detach();
        }
        if self.cards.read_wanted(cx) {
            cx.notify();
        }
    }

    /// Lets the cards of embedded and previewed notes read what they show from the app.
    pub fn read_cards_with(&mut self, source: CardSource) {
        self.cards.source = Some(source);
    }

    fn title(&self) -> String {
        let name =
            self.path.as_ref().and_then(|p| p.file_name()).map_or("Untitled".into(), |n| n.to_string_lossy());
        format!("{}{name}", if self.dirty { "• " } else { "" })
    }
}

/// What an editor tells its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    /// The text changed.
    Changed,
    /// Save was pressed in an editor with no file of its own.
    Save,
    /// The arrow after a link was clicked: the link's address.
    OpenLink(String),
    /// Open was clicked on the card of an embedded or previewed note.
    OpenCard(Embed),
    /// Images were pasted or dropped, to put at the cursor.
    Attach(Vec<ImageSource>),
    Ai(AiEvent),
}

/// An image to put in a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageSource {
    File(PathBuf),
    /// One that was copied as pixels, such as a screenshot.
    Copied(gpui::Image),
}

/// The files that are images a note can show.
fn image_files(paths: &gpui::ExternalPaths) -> Vec<ImageSource> {
    let is_image = |path: &&PathBuf| {
        let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
        matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp")
    };
    paths.paths().iter().filter(is_image).cloned().map(ImageSource::File).collect()
}

/// The images in the clipboard. Text copied along with a picture of it, as from a spreadsheet, is
/// pasted as text.
fn copied_images(item: &ClipboardItem) -> Vec<ImageSource> {
    let entries = item.entries();
    let files = entries.iter().find_map(|entry| match entry {
        gpui::ClipboardEntry::ExternalPaths(paths) => Some(image_files(paths)),
        _ => None,
    });
    if files.is_some() || item.text().is_some() {
        return files.unwrap_or_default();
    }
    let image = entries.iter().find_map(|entry| match entry {
        gpui::ClipboardEntry::Image(image) => Some(ImageSource::Copied(image.clone())),
        _ => None,
    });
    image.into_iter().collect()
}

impl gpui::EventEmitter<EditorEvent> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors().clone();
        let focused = self.focus_handle.is_focused(window);
        let started = self.revealed.is_some() || focused || !self.quiet;
        if started && !self.selecting && self.settling == 0 {
            self.reveal();
        }
        // A lone editor names its window; in the workbench the workbench does.
        if self.path.is_some() {
            window.set_window_title(&self.title());
        }
        let status = self.render_ai_status(cx);
        let text = div()
            .id("editor")
            .key_context(if self.has_ai_status() { "Editor ai" } else { "Editor" })
            .track_focus(&self.focus_handle)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .cursor(CursorStyle::IBeam)
            .on_drop(cx.listener(|_, paths: &gpui::ExternalPaths, _, cx| {
                let images = image_files(paths);
                if !images.is_empty() {
                    cx.emit(EditorEvent::Attach(images));
                }
            }))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::ask_ai))
            .on_action(cx.listener(Self::accept_answer))
            .on_action(cx.listener(|this, _: &DiscardAnswer, w, cx| this.close_ai(w, cx)))
            .on_action(cx.listener(|this, _: &ShiftEnter, w, cx| match this.cell {
                Some(_) => this.go_to_next_cell(false, w, cx),
                None => this.enter(&Enter, w, cx),
            }))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(|this, _: &SelectHome, w, cx| this.go_row_edge(true, true, w, cx)))
            .on_action(cx.listener(|this, _: &SelectEnd, w, cx| this.go_row_edge(false, true, w, cx)))
            .on_action(cx.listener(|this, _: &LineStart, w, cx| this.go_line_edge(true, false, w, cx)))
            .on_action(cx.listener(|this, _: &LineEnd, w, cx| this.go_line_edge(false, false, w, cx)))
            .on_action(cx.listener(|this, _: &SelectLineStart, w, cx| this.go_line_edge(true, true, w, cx)))
            .on_action(cx.listener(|this, _: &SelectLineEnd, w, cx| this.go_line_edge(false, true, w, cx)))
            .on_action(cx.listener(|this, _: &PageUp, w, cx| this.go_page(false, false, w, cx)))
            .on_action(cx.listener(|this, _: &PageDown, w, cx| this.go_page(true, false, w, cx)))
            .on_action(cx.listener(|this, _: &SelectPageUp, w, cx| this.go_page(false, true, w, cx)))
            .on_action(cx.listener(|this, _: &SelectPageDown, w, cx| this.go_page(true, true, w, cx)))
            .on_action(cx.listener(|this, _: &Indent, w, cx| match this.cell {
                Some(_) => this.go_to_next_cell(true, w, cx),
                None => this.edit_lines(Document::indent, w, cx),
            }))
            .on_action(cx.listener(|this, _: &Outdent, w, cx| match this.cell {
                Some(_) => this.go_to_next_cell(false, w, cx),
                None => this.edit_lines(Document::outdent, w, cx),
            }))
            .on_action(cx.listener(|this, _: &NewLineBelow, w, cx| match this.cell {
                Some(_) => this.go_to_next_cell(true, w, cx),
                None => this.edit_lines(Document::new_line_below, w, cx),
            }))
            .on_action(cx.listener(|this, _: &SplitLine, w, cx| this.edit_lines(Document::split_line, w, cx)))
            .on_action(
                cx.listener(|this, _: &MoveLinesUp, w, cx| {
                    this.edit_lines(|doc| doc.move_lines(false), w, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &MoveLinesDown, w, cx| {
                this.edit_lines(|doc| doc.move_lines(true), w, cx)
            }))
            .on_action(
                cx.listener(|this, _: &CopyLinesUp, w, cx| {
                    this.edit_lines(|doc| doc.copy_lines(false), w, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &CopyLinesDown, w, cx| {
                this.edit_lines(|doc| doc.copy_lines(true), w, cx)
            }))
            .on_action(
                cx.listener(|this, _: &DeleteLines, w, cx| this.edit_lines(Document::delete_lines, w, cx)),
            )
            .on_action(cx.listener(|this, _: &Transpose, w, cx| this.edit_lines(Document::transpose, w, cx)))
            .on_action(
                cx.listener(|this, _: &ToggleComment, w, cx| {
                    this.edit_lines(Document::toggle_comment, w, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleBlockComment, w, cx| {
                this.edit_lines(Document::toggle_block_comment, w, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectLines, w, cx| {
                if this.cell.is_some() {
                    return;
                }
                this.doc.select_lines();
                this.moved(w, cx);
            }))
            .on_action(cx.listener(|this, _: &DeleteToLineEnd, w, cx| {
                let cursor = this.doc.cursor();
                let end = this.doc.line_bounds(cursor).end;
                let end = if end == cursor { this.doc.next_boundary(cursor) } else { end };
                this.delete_to(end, w, cx)
            }))
            .on_action(cx.listener(|this, _: &WordLeft, w, cx| {
                this.go(this.doc.word_left(this.doc.cursor()), false, w, cx)
            }))
            .on_action(cx.listener(|this, _: &WordRight, w, cx| {
                this.go(this.doc.word_right(this.doc.cursor()), false, w, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectWordLeft, w, cx| {
                this.go(this.doc.word_left(this.doc.cursor()), true, w, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectWordRight, w, cx| {
                this.go(this.doc.word_right(this.doc.cursor()), true, w, cx)
            }))
            .on_action(cx.listener(|this, _: &DocumentStart, w, cx| this.go(0, false, w, cx)))
            .on_action(cx.listener(|this, _: &DocumentEnd, w, cx| this.go(this.doc.text.len(), false, w, cx)))
            .on_action(cx.listener(|this, _: &SelectDocumentStart, w, cx| this.go(0, true, w, cx)))
            .on_action(
                cx.listener(|this, _: &SelectDocumentEnd, w, cx| this.go(this.doc.text.len(), true, w, cx)),
            )
            .on_action(cx.listener(|this, _: &DeleteWordLeft, w, cx| {
                this.delete_to(this.doc.word_left(this.doc.cursor()), w, cx)
            }))
            .on_action(cx.listener(|this, _: &DeleteWordRight, w, cx| {
                this.delete_to(this.doc.word_right(this.doc.cursor()), w, cx)
            }))
            .on_action(cx.listener(|this, _: &DeleteToLineStart, w, cx| {
                this.delete_to(this.doc.line_bounds(this.doc.cursor()).start, w, cx)
            }))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::show_completions))
            .on_action(cx.listener(Self::close_completions))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .child(
                div().pr(scrollbar::gutter(cx)).child(
                    div()
                        // HackDesk's column: 690 px of text, or the pane less 30 px on each side.
                        .max_w(px(750.))
                        .mx_auto()
                        .px(px(30.))
                        .pt(px(24.))
                        .pb(window.viewport_size().height * 0.36)
                        .child(EditorElement { editor: cx.entity(), status }),
                ),
            )
            .children(self.render_menu(cx));
        div()
            .key_context("NoteEditor")
            .relative()
            .size_full()
            .bg(colors.background_default)
            .on_action(cx.listener(|this, _: &Find, w, cx| this.find(w, cx)))
            .on_action(cx.listener(|this, _: &FindNext, w, cx| this.find_step(true, w, cx)))
            .on_action(cx.listener(|this, _: &FindPrevious, w, cx| this.find_step(false, w, cx)))
            .on_action(cx.listener(|this, _: &CloseFind, w, cx| this.close_find(w, cx)))
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(text)
                    .child(scrollbar("editor-scrollbar", &self.scroll))
                    .children(self.render_mode_help(cx)),
            )
            .children(self.render_ai(window, cx))
            .children(self.render_mode(window, cx))
            .children(self.render_find(window, cx))
    }
}

// Input method support. The platform speaks UTF-16 offsets into the whole document.
impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.doc.from_utf16(range.start)..self.doc.from_utf16(range.end);
        actual.replace(self.doc.to_utf16(range.start)..self.doc.to_utf16(range.end));
        Some(self.doc.text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let s = &self.doc.selection;
        Some(UTF16Selection {
            range: self.doc.to_utf16(s.start)..self.doc.to_utf16(s.end),
            reversed: self.doc.reversed,
        })
    }

    fn set_selected_text_range(&mut self, range: Range<usize>, w: &mut Window, cx: &mut Context<Self>) {
        self.doc.selection = self.doc.from_utf16(range.start)..self.doc.from_utf16(range.end);
        self.doc.reversed = false;
        self.moved(w, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.doc.to_utf16(self.doc.text.len()))
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let marked = self.doc.marked.as_ref();
        marked.map(|r| self.doc.to_utf16(r.start)..self.doc.to_utf16(r.end)).or_else(|| {
            // What is composed for a mode is not in the note. Only its length matters.
            let start = self.doc.to_utf16(self.doc.cursor());
            Some(start..start + self.composed_in_mode()?.encode_utf16().count())
        })
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.composed_in_mode() {
            self.type_in_mode(&(0..0), &text, window, cx);
        }
        self.doc.marked = None;
        cx.notify();
    }

    /// Commit text: typing, or the end of an IME composition.
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.input_range(range);
        if self.cell.is_some() {
            self.replace_in_cell(range, text, EditKind::Typing, w, cx);
            return;
        }
        let menu = self.menu.take();
        if self.type_in_mode(&range, text, w, cx) {
            if self.mode_asks() {
                return;
            }
            return match menu {
                Some(menu) => self.refresh_completions(menu, cx),
                None => self.ask_completions(false, cx),
            };
        }
        self.doc.selection = range.clone();
        self.before_typing(text);
        let range = self.doc.selection.clone();
        // Keys typed at the selection pair brackets; an IME commit is inserted as composed.
        let typed = self.doc.marked.is_none() && range == self.doc.selection;
        self.doc.selection = range;
        if typed {
            self.doc.type_text(text)
        } else {
            self.doc.insert(text)
        }
        self.changed(w, cx);
        match menu {
            Some(menu) => self.refresh_completions(menu, cx),
            None => self.ask_completions(false, cx),
        }
    }

    /// IME composition in progress: replace and keep the new text marked (underlined).
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.compose_in_mode(text, cx) {
            return;
        }
        let mut range = self.input_range(range);
        if self.cell.is_some() {
            let Some(new) = self.replace_in_cell(range, text, EditKind::Typing, w, cx) else { return };
            range = new;
        } else {
            self.doc.selection = range.clone();
            self.doc.insert(text);
            range.end = range.start + text.len();
        }
        if !text.is_empty() {
            self.doc.marked = Some(range.clone());
        }
        if let Some(sel) = selected {
            let base = self.doc.to_utf16(range.start);
            let len = text.encode_utf16().count();
            let a = self.doc.from_utf16(base + sel.start.min(len));
            let b = self.doc.from_utf16(base + sel.end.min(len));
            self.doc.selection = a..b;
        }
        self.changed(w, cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if self.mode_asks() {
            return Some(self.mode_caret());
        }
        let layout = self.layout.as_ref()?;
        let (p, line_height) = layout.caret(self.doc.from_utf16(range.start))?;
        Some(Bounds::new(p, size(px(2.), line_height)))
    }

    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let offset = self.layout.as_ref()?.offset_at(p);
        Some(self.doc.to_utf16(offset))
    }
}

impl Editor {
    /// The source range an input method event applies to: the one given, else the composition,
    /// else the selection.
    fn input_range(&self, utf16: Option<Range<usize>>) -> Range<usize> {
        utf16
            .map(|r| self.doc.from_utf16(r.start)..self.doc.from_utf16(r.end))
            .or(self.doc.marked.clone())
            .unwrap_or(self.doc.selection.clone())
    }
}
