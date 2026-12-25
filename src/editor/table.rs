//! Tables drawn as a grid while the cursor is outside them: GFM tables, as HackDesk's
//! `hackmd-tables.ts` draws them, and ```` ```csvpreview ```` fences. A cell of a GFM table shows
//! its Markdown with `tables::cell_line` and keeps its source range, so a click lands on the right
//! source offset.
//!
//! Columns start at their widest cell (at least 8rem, or 7rem in CSV, as HackDesk's CSS sets) and
//! stretch or shrink in proportion to fill the width; cells wrap within their column.

use super::atoms;
use super::inline::{Lines, Tools, natural_width};
use super::style::{LineStyle, PANEL_RADIUS};
use crate::display::{DisplayLine, Style as RunStyle};
use crate::markdown::csv::Csv;
use crate::markdown::{TableBlock, tables};
use crate::theme::{ActiveTheme, Theme};
use gpui::{
    App, BorderStyle, Bounds, Corners, FontWeight, Pixels, Point, TextAlign, Window, fill, point, px, quad,
    size,
};
use std::ops::Range;

/// What a grid shows.
#[derive(Clone, Copy)]
pub(super) enum Table<'a> {
    /// A GFM table, and the note's text.
    Markdown(&'a TableBlock, &'a str),
    Csv(&'a Csv),
}

impl Table<'_> {
    fn has_header(&self) -> bool {
        match self {
            Table::Markdown(..) => true,
            Table::Csv(csv) => csv.header.is_some(),
        }
    }

    fn min_column(&self) -> Pixels {
        match self {
            Table::Markdown(..) => px(128.),
            Table::Csv(_) => px(112.),
        }
    }

    fn row_count(&self) -> usize {
        match self {
            Table::Markdown(table, _) => table.rows.len(),
            Table::Csv(csv) => csv.rows.len() + usize::from(csv.header.is_some()),
        }
    }

    /// Every cell's text and, in a GFM table, where it is in the source.
    fn cells(&self) -> Vec<Vec<(DisplayLine, Range<usize>)>> {
        match self {
            Table::Markdown(table, text) => {
                let cell = |c: &Range<usize>| (tables::cell_line(&text[c.clone()]), c.clone());
                table.rows.iter().map(|row| row.iter().map(cell).collect()).collect()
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
        // In rem, so it does not grow with the note's text.
        (style.left, style.top) = match self {
            Table::Markdown(..) => (px(9.6), px(7.2)),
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
    fn text_origin(&self) -> Point<Pixels> {
        self.bounds.origin + padding(&self.style)
    }
}

pub(super) struct Grid {
    pub bounds: Bounds<Pixels>,
    /// Row by row, header first.
    pub cells: Vec<Vec<Cell>>,
    header: bool,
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

        let mut cells = Vec::new();
        let mut y = origin.y + RULE;
        for (r, row) in rows.into_iter().enumerate() {
            let mut x = origin.x + RULE;
            let mut laid = Vec::new();
            for (c, (display, source)) in row.into_iter().enumerate() {
                let style = table.cell_style(r, theme);
                let width = natural[c] * scale;
                let room = (width - style.left * 2.).max(px(1.));
                let text = Lines::new(&display, &style, room, None, &[], tools, window);
                let bounds = Bounds::new(point(x, y), size(width, text.height + style.top * 2.));
                laid.push(Cell { bounds, text, display, style, source });
                x += width;
            }
            let height = laid.iter().map(|c| c.bounds.size.height).fold(px(0.), Pixels::max);
            for cell in &mut laid {
                cell.bounds.size.height = height;
            }
            y += height + RULE;
            cells.push(laid);
        }
        Self { bounds: Bounds::new(origin, size(width, y - origin.y)), cells, header: table.has_header() }
    }

    /// The source offset a click at `p` means, if it is on a cell. Only for a GFM table.
    pub fn offset_at(&self, p: Point<Pixels>) -> Option<usize> {
        let cell = self.cells.iter().flatten().find(|c| c.bounds.contains(&p))?;
        Some(cell.source.start + cell.display.to_source(cell.text.offset_at(p - cell.text_origin())))
    }

    pub fn paint(&self, window: &mut Window, cx: &mut App) {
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
        for cell in self.cells.iter().flatten() {
            let origin = cell.text_origin();
            cell.text.paint(origin, window, cx);
            for atom in cell.text.atoms(origin) {
                atoms::paint(&atom, &cell.style, false, &theme, window, cx);
            }
        }
    }
}
