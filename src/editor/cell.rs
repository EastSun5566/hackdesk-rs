//! Editing a table's cell where it is drawn, as in HackDesk: a click starts it, Tab and Enter go to
//! the next cell and add a row after the last one, and the table never turns into its source.
//!
//! The selection is in the cell's source meanwhile, so typing, input methods and undo work as they
//! do elsewhere. What differs is here: the cursor stays in the cell, pipes are escaped, and the
//! whole table is written again after each edit ([`tables::edit_cell`]).

use super::Editor;
use super::layout::Layout;
use crate::document::EditKind;
use crate::markdown::{Active, TableBlock, tables};
use gpui::{Context, Pixels, Point, Window};
use std::ops::Range;

/// The cell being edited.
#[derive(Clone)]
pub(super) struct Cell {
    /// The first line of its table.
    pub table: usize,
    /// 0 is the header.
    pub row: usize,
    pub column: usize,
    /// Its source. Spaces typed at its ends are part of it until the cursor leaves.
    pub range: Range<usize>,
    /// Where the cursor was before. That line looks as if the cursor were still on it.
    back: usize,
}

/// A place in a table's cell.
pub(super) struct Place {
    pub table: usize,
    pub row: usize,
    pub column: usize,
    /// The offset in the cell's source.
    pub offset: usize,
}

impl Editor {
    /// Where the cursor is, for what shows because of it: outside the table while a cell is edited.
    pub(super) fn cursor_outside_tables(&self) -> usize {
        self.cell.as_ref().map_or(self.drawn_cursor().0, |cell| cell.back.min(self.doc.text.len()))
    }

    /// What shows its source now.
    pub(super) fn active(&self) -> Active {
        if self.cell.is_some() {
            return Active::new(
                self.cursor_outside_tables()..self.cursor_outside_tables(),
                &self.line_ranges,
            );
        }
        // A mode can have more selections than the document's.
        let mut selections = self.mode_places();
        selections.push(self.doc.selection.clone());
        Active::many(selections, &self.line_ranges)
    }

    fn table_at(&self, line: usize) -> Option<&TableBlock> {
        self.analysis.tables.iter().find(|table| table.lines.start == line)
    }

    fn table_source(&self, table: &TableBlock) -> Range<usize> {
        self.line_ranges[table.lines.start].start..self.line_ranges[table.lines.end - 1].end
    }

    /// Forgets the cell if the selection left it or it is gone.
    pub(super) fn check_cell(&mut self) {
        let Some(cell) = &self.cell else { return };
        let selection = &self.doc.selection;
        let inside = cell.range.start <= selection.start && selection.end <= cell.range.end;
        if !inside || self.table_at(cell.table).is_none_or(|table| table.rows.len() <= cell.row) {
            self.cell = None;
        }
    }

    /// Makes a change to the text as a whole, such as undoing. If a cell is being edited, the one
    /// the cursor is in after it is.
    pub(super) fn keep_cell(&mut self, change: impl FnOnce(&mut Self)) {
        let was = self.cell.take();
        let len = self.doc.text.len();
        change(self);
        let Some(was) = was else { return };
        let text = &self.doc.text;
        let after = was.back > was.range.end;
        let mut back = if after { (was.back + text.len()).saturating_sub(len) } else { was.back };
        while !text.is_char_boundary(back.min(text.len())) {
            back -= 1;
        }
        self.find_cell(back);
    }

    /// Edits the cell the cursor is in, if it is in one.
    fn find_cell(&mut self, back: usize) {
        let selection = self.doc.selection.clone();
        let line = self.line_of(selection.start);
        let Some(table) = self.analysis.tables.iter().find(|table| table.lines.contains(&line)) else {
            return;
        };
        let row = match line - table.lines.start {
            1 => return,
            0 => 0,
            n => n - 1,
        };
        let start = self.line_ranges[line].start;
        let ranges = tables::row_cell_ranges(&self.doc.text[self.line_ranges[line].clone()]);
        let cells = ranges.iter().map(|r| start + r.start..start + r.end).take(table.rows[0].len());
        // The nearest one, as the cursor may be after spaces that are not part of the trimmed cell.
        let distance =
            |r: &Range<usize>| r.start.saturating_sub(selection.start) + selection.end.saturating_sub(r.end);
        let Some((column, range)) = cells.enumerate().min_by_key(|(_, r)| distance(r)) else { return };
        let range = range.start.min(selection.start)..range.end.max(selection.end);
        self.cell = Some(Cell { table: table.lines.start, row, column, range, back });
        self.revealed = Some(self.active());
    }

    /// Starts editing a cell with the cursor at `offset` in it, or at its end. Returns whether
    /// there is such a cell to edit.
    pub(super) fn enter_cell(
        &mut self,
        table: usize,
        row: usize,
        column: usize,
        offset: Option<usize>,
    ) -> bool {
        let back = self.cursor_outside_tables();
        let block = self.table_at(table);
        let Some(range) = block.and_then(|t| t.rows.get(row)?.get(column)).cloned() else { return false };
        // The rows of a table in a quote start with `>`, which is not a cell.
        if self.doc.text[self.line_ranges[table].clone()].trim_start().starts_with('>') {
            return false;
        }
        self.doc.move_to(offset.map_or(range.end, |at| (range.start + at).min(range.end)), false);
        self.cell = Some(Cell { table, row, column, range, back });
        true
    }

    /// Drops the spaces that no longer are between words, before the cursor leaves the cell.
    fn tidy_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cell) = self.cell.clone() else { return };
        let raw = &self.doc.text[cell.range.clone()];
        let tidy = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if raw != tidy {
            self.replace_in_cell(cell.range, &tidy, EditKind::Typing, window, cx);
        }
    }

    /// Stops editing the cell. Returns where `offset` is now.
    pub(super) fn leave_cell(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let Some(cell) = &self.cell else { return offset };
        let after = offset > cell.range.end;
        let len = self.doc.text.len();
        self.tidy_cell(window, cx);
        self.cell = None;
        if after { offset + self.doc.text.len() - len } else { offset }
    }

    /// Edits the cell at `place`, which was clicked. Returns whether it can be edited, and whether
    /// it was being edited before.
    pub(super) fn click_cell(
        &mut self,
        place: &Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        if let Some(cell) = &self.cell
            && (cell.table, cell.row, cell.column) == (place.table, place.row, place.column)
        {
            return Some(true);
        }
        self.tidy_cell(window, cx);
        self.enter_cell(place.table, place.row, place.column, Some(place.offset)).then_some(false)
    }

    /// Replaces `range` of the cell's source, and selects the end of the new text. Returns where
    /// that is.
    pub(super) fn replace_in_cell(
        &mut self,
        range: Range<usize>,
        new: &str,
        kind: EditKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let cell = self.cell.clone()?;
        let range = range.start.clamp(cell.range.start, cell.range.end)
            ..range.end.clamp(cell.range.start, cell.range.end);
        if range.is_empty() && new.is_empty() {
            return None;
        }
        let new = new.replace(['\n', '\r', '\t'], " ");
        let source = self.table_source(self.table_at(cell.table)?);
        let text = &self.doc.text;
        let parts = [&text[cell.range.start..range.start], &new, &text[range.end..cell.range.end]];
        let edited = tables::edit_cell(&text[source.clone()], cell.row, cell.column, parts)?;
        let place = |r: Range<usize>| source.start + r.start..source.start + r.end;
        let (now, new) = (place(edited.cell), place(edited.new));
        self.rewrite_table(source, &edited.source, kind);
        self.doc.selection = new.end..new.end;
        let back = self.cell.as_ref().map_or(cell.back, |cell| cell.back);
        self.cell = Some(Cell { range: now, back, ..cell });
        self.changed(window, cx);
        Some(new)
    }

    fn rewrite_table(&mut self, source: Range<usize>, new: &str, kind: EditKind) {
        if let Some(cell) = &mut self.cell
            && cell.back >= source.end
        {
            cell.back = cell.back - source.len() + new.len();
        }
        self.doc.replace(source, new, kind);
    }

    /// Deletes the selection, or else from the cursor to `to`.
    pub(super) fn delete_in_cell(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let cursor = self.doc.cursor();
        let range = match self.doc.selection.clone() {
            range if range.is_empty() => cursor.min(to)..cursor.max(to),
            range => range,
        };
        self.replace_in_cell(range, "", EditKind::Other, window, cx);
    }

    /// Where the character before or after the cursor ends, in a cell. `\|` is one character.
    pub(super) fn next_in_cell(&self, forward: bool) -> usize {
        let (text, cursor) = (&self.doc.text, self.doc.cursor());
        if forward {
            let escaped = text[cursor..].starts_with("\\|");
            if escaped { cursor + 2 } else { self.doc.next_boundary(cursor) }
        } else {
            let escaped = text[..cursor].ends_with("\\|");
            if escaped { cursor - 2 } else { self.doc.previous_boundary(cursor) }
        }
    }

    /// Moves the cursor in the cell by what looks like one character: past what is hidden, too.
    pub(super) fn step_in_cell(
        &mut self,
        forward: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(cell) = &self.cell else { return };
        let range = cell.range.clone();
        let selection = self.doc.selection.clone();
        if !extend && !selection.is_empty() {
            return self.go(if forward { selection.end } else { selection.start }, false, window, cx);
        }
        let line = tables::cell_line(&self.doc.text[range.clone()]);
        let shown = |at: usize| line.to_display(at - range.start);
        let from = self.doc.cursor();
        let mut to = from;
        loop {
            to = if forward { self.doc.next_boundary(to) } else { self.doc.previous_boundary(to) };
            to = to.clamp(range.start, range.end);
            if to == range.start || to == range.end || shown(to) != shown(from) {
                return self.go(to, extend, window, cx);
            }
        }
    }

    /// Edits the next cell, or the one before. After the last one, adds a row. Before the first
    /// one, the cursor goes back to where it was.
    pub(super) fn go_to_next_cell(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.tidy_cell(window, cx);
        let Some(cell) = self.cell.clone() else { return };
        let Some(block) = self.table_at(cell.table) else { return };
        let (rows, columns) = (block.rows.len(), block.rows[0].len());
        let at = cell.row * columns + cell.column;
        let to = if forward { Some(at + 1) } else { at.checked_sub(1) };
        match to {
            None => {
                let back = self.cursor_outside_tables();
                self.cell = None;
                self.doc.move_to(back, false);
            }
            Some(to) => {
                if to == rows * columns {
                    let source = self.table_source(block);
                    let Some(new) = tables::add_row(&self.doc.text[source.clone()]) else { return };
                    self.rewrite_table(source, &new, EditKind::Other);
                    let back = self.cursor_outside_tables();
                    self.cell = None;
                    self.changed(window, cx);
                    // For `enter_cell`, which goes back there.
                    self.doc.move_to(back, false);
                }
                self.enter_cell(cell.table, to / columns, to % columns, None);
                self.revealed = Some(self.active());
            }
        }
        self.goal_x = None;
        self.moved(window, cx);
    }

    /// Moves the cursor a row up or down in the cell, from the first row to its start and from the
    /// last one to its end.
    pub(super) fn vertical_in_cell(
        &mut self,
        layout: &Layout,
        x: Pixels,
        down: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(cell) = &self.cell else { return };
        let edge = if down { cell.range.end } else { cell.range.start };
        let to = layout.edited().and_then(|cell| cell.next_row(self.doc.cursor(), x, down));
        self.doc.move_to(to.unwrap_or(edge), extend);
        self.moved(window, cx);
    }

    /// Selects in the cell up to a window position.
    pub(super) fn drag_in_cell(&mut self, p: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let layout = self.layout.clone();
        let Some(cell) = layout.as_ref().and_then(|layout| layout.edited()) else { return };
        let offset = cell.offset_at(p);
        self.go(offset, true, window, cx);
    }

    /// The table right before the cursor, or right after it. Deleting towards a table selects it
    /// first, so it is not taken apart from outside.
    pub(super) fn table_beside(&self, before: bool) -> Option<Range<usize>> {
        let cursor = self.doc.cursor();
        if !self.doc.selection.is_empty() {
            return None;
        }
        let sources = self.analysis.tables.iter().map(|table| self.table_source(table));
        let mut beside = sources.filter(|r| if before { r.end + 1 == cursor } else { r.start == cursor + 1 });
        beside.next()
    }
}
