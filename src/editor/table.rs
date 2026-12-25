//! Tables drawn as a grid while the cursor is outside their source: GFM tables, as HackDesk's
//! `hackmd-tables.ts` draws them, and ```` ```csvpreview ```` fences. A cell of a GFM table shows
//! its Markdown with `tables::cell_line` and keeps its source range, so a click lands on the right
//! source offset. `cell.rs` edits it there.
//!
//! Columns start at their widest cell (at least 8rem, or 7rem in CSV, as HackDesk's CSS sets) and
//! stretch or shrink in proportion to fill the width; cells wrap within their column.

use super::atoms;
use super::cell;
use super::inline::{Lines, Tools, natural_width};
use super::style::{LineStyle, PANEL_RADIUS};
use crate::display::{DisplayLine, Style as RunStyle};
use crate::markdown::csv::Csv;
use crate::markdown::{Atom, TableBlock, tables};
use crate::theme::{ActiveTheme, Theme};
use gpui::{
    App, BorderStyle, Bounds, Corners, FontWeight, Pixels, Point, TextAlign, Window, fill, point, px, quad,
    size,
};
use std::ops::Range;

/// What a grid shows.
pub(super) enum Table<'a> {
    Markdown {
        table: &'a TableBlock,
        /// The note's text.
        text: &'a str,
        edited: Option<&'a cell::Cell>,
        /// The input method's composition in the edited cell.
        marked: Option<Range<usize>>,
    },
    Csv(&'a Csv),
}

impl Table<'_> {
    fn has_header(&self) -> bool {
        match self {
            Table::Markdown { .. } => true,
            Table::Csv(csv) => csv.header.is_some(),
        }
    }

    fn min_column(&self) -> Pixels {
        match self {
            Table::Markdown { .. } => px(128.),
            Table::Csv(_) => px(112.),
        }
    }

    fn row_count(&self) -> usize {
        match self {
            Table::Markdown { table, .. } => table.rows.len(),
            Table::Csv(csv) => csv.rows.len() + usize::from(csv.header.is_some()),
        }
    }

    /// Every cell's text and, in a GFM table, where it is in the source.
    fn cells(&self) -> Vec<Vec<(DisplayLine, Range<usize>)>> {
        match self {
            Table::Markdown { table, text, edited, .. } => {
                let cell = |r: usize, c: usize, range: &Range<usize>| {
                    // While it is edited, spaces at its ends are part of it.
                    let edited = edited.filter(|cell| (cell.row, cell.column) == (r, c));
                    let range = edited.map_or(range, |cell| &cell.range).clone();
                    (tables::cell_line(&text[range.clone()]), range)
                };
                let row = |(r, row): (usize, &Vec<Range<usize>>)| {
                    row.iter().enumerate().map(|(c, range)| cell(r, c, range)).collect()
                };
                table.rows.iter().enumerate().map(row).collect()
            }
            Table::Csv(csv) => {
                let plain = |cell: &String| {
                    let text = cell.replace('\n', " ");
                    let runs = vec![(text.len(), RunStyle::default())];
                    (DisplayLine { text, runs, ..Default::default() }, 0..0)
                };
                let columns = csv.header.iter().chain(&csv.rows).map(Vec::len).max().unwrap_or(0);
                let row = |row: &Vec<String>| {
                    let empty = (DisplayLine::default(), 0..0);
                    row.iter().map(plain).chain(std::iter::repeat(empty)).take(columns).collect()
                };
                csv.header.iter().chain(&csv.rows).map(row).collect()
            }
        }
    }

    fn cell_style(&self, row: usize, theme: &Theme) -> LineStyle {
        let mut style = LineStyle::body(theme);
        if let Table::Markdown { .. } = self {
            style.code_size = 1.;
        }
        // In rem, so it does not grow with the note's text.
        (style.left, style.top) = match self {
            Table::Markdown { .. } => (px(9.6), px(7.2)),
            Table::Csv(_) => (px(9.28), px(6.72)),
        };
        if row == 0 && self.has_header() {
            style.font.weight = FontWeight::SEMIBOLD;
            style.align = TextAlign::Center;
        } else if let Table::Csv(_) = self {
            style.ink = theme.colors.text_subtle;
        }
        style
    }

    /// The height it will take before it is shaped: one line per row.
    pub fn estimate_height(&self, theme: &Theme) -> Pixels {
        let style = self.cell_style(1, theme);
        (style.row() + style.top * 2. + RULE) * self.row_count() as f32 + RULE
    }
}

/// The frame around the table and the rules between its cells.
const RULE: Pixels = px(1.);

pub(super) struct Cell {
    pub bounds: Bounds<Pixels>,
    text: Lines,
    display: DisplayLine,
    style: LineStyle,
    /// The cell's Markdown in the source. Empty in CSV.
    pub source: Range<usize>,
}

impl Cell {
    /// The height its own text takes. Its row is as high as the highest cell.
    fn own_height(&self) -> Pixels {
        self.text.height + self.style.top * 2.
    }

    fn text_origin(&self) -> Point<Pixels> {
        self.bounds.origin + padding(&self.style)
    }

    /// The source offset nearest to a window position.
    pub fn offset_at(&self, p: Point<Pixels>) -> usize {
        self.source.start + self.display.to_source(self.text.offset_at(p - self.text_origin()))
    }

    fn to_display(&self, offset: usize) -> usize {
        self.display.to_display(offset - self.source.start)
    }

    /// The top-left of the cursor at source offset `offset`, and its height.
    pub fn caret(&self, offset: usize) -> (Point<Pixels>, Pixels) {
        let (p, height) = self.text.caret(self.to_display(offset));
        (self.text_origin() + p, height)
    }

    /// The boxes around the text of a range of the source.
    pub fn spans(&self, range: &Range<usize>) -> impl Iterator<Item = Bounds<Pixels>> + '_ {
        let origin = self.text_origin();
        let shown = self.to_display(range.start)..self.to_display(range.end);
        self.text.spans(shown).map(move |b| Bounds::new(origin + b.origin, b.size))
    }

    /// The offset one row above the one at `offset` (`down` false) or below it, nearest to window
    /// position `x`. `None` if there is no such row.
    pub fn next_row(&self, offset: usize, x: Pixels, down: bool) -> Option<usize> {
        let row = self.text.row_of(self.to_display(offset));
        let row = if down { row + 1 } else { row.checked_sub(1)? };
        let at =
            (row < self.text.row_count()).then(|| self.text.offset_in_row(row, x - self.text_origin().x));
        Some(self.source.start + self.display.to_source(at?))
    }
}

/// The arrow after a link in a cell.
pub(super) struct CellLink {
    pub url: String,
    pub bounds: Bounds<Pixels>,
    /// Where the link's cell is in the source, and which of its links it is: a key for hovering.
    pub source: usize,
}

pub(super) struct Grid {
    pub bounds: Bounds<Pixels>,
    /// Row by row, header first.
    pub cells: Vec<Vec<Cell>>,
    header: bool,
    /// The row and column of the cell being edited.
    edited: Option<(usize, usize)>,
    links: Vec<CellLink>,
}

/// The space around a cell's text.
fn padding(style: &LineStyle) -> Point<Pixels> {
    point(style.left, style.top)
}

impl Grid {
    /// Lays out `table` with its top-left at `origin`, `width` wide.
    pub fn new(
        table: Table,
        origin: Point<Pixels>,
        width: Pixels,
        tools: Tools,
        window: &mut Window,
    ) -> Self {
        let theme = tools.theme;
        let rows = table.cells();
        let columns = rows.first().map_or(0, Vec::len);

        // Each column's natural width: its widest cell on one line.
        let mut natural = vec![table.min_column(); columns];
        for (r, row) in rows.iter().enumerate() {
            let style = table.cell_style(r, theme);
            for (c, (display, _)) in row.iter().enumerate() {
                let width = natural_width(display, &style, tools, window) + style.left * 2.;
                natural[c] = natural[c].max(width);
            }
        }
        // Stretch or shrink every column alike to fill the width inside the frame.
        let inner = width - RULE * 2.;
        let total: Pixels = natural.iter().copied().sum();
        let scale = if total > px(0.) { inner / total } else { 1. };

        let (note, edited, marked) = match &table {
            Table::Markdown { text, edited, marked, .. } => {
                (*text, edited.map(|cell| (cell.row, cell.column)), marked.clone())
            }
            Table::Csv(_) => ("", None, None),
        };
        let mut cells = Vec::new();
        let mut links = Vec::new();
        let mut y = origin.y + RULE;
        for (r, row) in rows.into_iter().enumerate() {
            let mut x = origin.x + RULE;
            let mut laid = Vec::new();
            for (c, (display, source)) in row.into_iter().enumerate() {
                let style = table.cell_style(r, theme);
                let width = natural[c] * scale;
                let room = (width - style.left * 2.).max(px(1.));
                let marked = marked.as_ref().filter(|_| edited == Some((r, c))).map(|m| {
                    let shown =
                        |at: usize| display.to_display(at.clamp(source.start, source.end) - source.start);
                    shown(m.start)..shown(m.end)
                });
                let text = Lines::new(&display, &style, room, marked, &[], tools, window);
                let bounds = Bounds::new(point(x, y), size(width, text.height + style.top * 2.));
                let cell = Cell { bounds, text, display, style, source };
                if cell.text.atoms(cell.text_origin()).next().is_some() {
                    let urls = tables::cell_links(&note[cell.source.clone()]);
                    let arrows = cell.text.atoms(cell.text_origin());
                    links.extend(arrows.filter_map(|arrow| {
                        let Atom::OpenLink(i) = arrow.atom else { return None };
                        let url = urls.get(i as usize)?.to_string();
                        let source = cell.source.start + i as usize;
                        Some(CellLink { url, bounds: arrow.bounds, source })
                    }));
                }
                laid.push(cell);
                x += width;
            }
            let height = laid.iter().map(|c| c.bounds.size.height).fold(px(0.), Pixels::max);
            for cell in &mut laid {
                cell.bounds.size.height = height;
            }
            y += height + RULE;
            cells.push(laid);
        }
        let bounds = Bounds::new(origin, size(width, y - origin.y));
        Self { bounds, cells, header: table.has_header(), edited, links }
    }

    /// The row, the column and the offset in the cell's source that a click at `p` means, if it is
    /// on a cell. Below the cell's text, that is its end.
    pub fn cell_at(&self, p: Point<Pixels>) -> Option<(usize, usize, usize)> {
        self.cells.iter().enumerate().find_map(|(r, row)| {
            let c = row.iter().position(|cell| cell.bounds.contains(&p))?;
            let cell = &row[c];
            let below = p.y >= cell.bounds.top() + cell.own_height();
            Some((r, c, if below { cell.source.len() } else { cell.offset_at(p) - cell.source.start }))
        })
    }

    /// The source offset a click at `p` means, if it is on a cell. Only for a GFM table.
    pub fn offset_at(&self, p: Point<Pixels>) -> Option<usize> {
        let (row, column, offset) = self.cell_at(p)?;
        Some(self.cells[row][column].source.start + offset)
    }

    pub fn edited(&self) -> Option<&Cell> {
        let (row, column) = self.edited?;
        self.cells.get(row)?.get(column)
    }

    pub fn links(&self) -> impl Iterator<Item = &CellLink> {
        self.links.iter()
    }

    /// `selection` is the one in the cell being edited, while the editor has the keyboard.
    pub fn paint(&self, selection: Option<&Range<usize>>, window: &mut Window, cx: &mut App) {
        let theme = cx.theme().clone();
        let colors = &theme.colors;
        let frame = self.bounds;
        window.paint_quad(fill(frame, colors.background_default).corner_radii(PANEL_RADIUS));
        let rows: Vec<Bounds<Pixels>> =
            self.cells.iter().filter_map(|r| r.first()).map(|c| c.bounds).collect();
        if let Some(header) = rows.first().filter(|_| self.header) {
            let header = Bounds::from_corners(frame.origin, point(frame.right(), header.bottom()));
            let corners = Corners { top_left: PANEL_RADIUS, top_right: PANEL_RADIUS, ..Corners::default() };
            window.paint_quad(fill(header, colors.background_muted).corner_radii(corners));
        }
        for row in rows.iter().take(rows.len().saturating_sub(1)) {
            let rule = Bounds::new(point(frame.left(), row.bottom()), size(frame.size.width, RULE));
            window.paint_quad(fill(rule, colors.border_default));
        }
        let header = self.cells.first().map_or(&[][..], Vec::as_slice);
        for cell in header.iter().take(header.len().saturating_sub(1)) {
            let x = cell.bounds.right() - RULE;
            let rule = Bounds::new(point(x, frame.top()), size(RULE, frame.size.height));
            window.paint_quad(fill(rule, colors.border_default));
        }
        let outline = gpui::transparent_black();
        window.paint_quad(quad(
            frame,
            PANEL_RADIUS,
            outline,
            RULE,
            colors.border_default,
            BorderStyle::Solid,
        ));
        if let Some((cell, selection)) = self.edited().zip(selection) {
            let last = self.cells[0].len() - 1;
            let rule = if self.edited.is_some_and(|(_, column)| column == last) { px(0.) } else { RULE };
            let inside = size(cell.bounds.size.width - rule, cell.own_height());
            let bounds = Bounds::new(cell.bounds.origin, inside);
            let (tint, ring) = (colors.background_selected.opacity(0.36), colors.focus_ring);
            window.paint_quad(quad(bounds, px(0.), tint, px(2.), ring, BorderStyle::Solid));
            for bounds in cell.spans(selection) {
                window.paint_quad(fill(bounds, colors.selection()));
            }
        }
        let pointer = window.mouse_position();
        for cell in self.cells.iter().flatten() {
            let origin = cell.text_origin();
            cell.text.paint(origin, window, cx);
            for atom in cell.text.atoms(origin) {
                let hovered = atom.bounds.contains(&pointer);
                atoms::paint(&atom, &cell.style, hovered, &theme, window, cx);
            }
        }
    }
}
