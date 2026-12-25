//! The table widget: a GFM table drawn as a grid while the cursor is outside it, as HackDesk's
//! `hackmd-tables.ts` draws it. Each cell shows its Markdown with `tables::cell_line` and keeps
//! its source range, so a click lands on the right source offset.
//!
//! Columns start at their widest cell (at least 8rem, as HackDesk's CSS sets) and stretch or
//! shrink in proportion to fill the width; cells wrap within their column.

use super::atoms;
use super::inline::{Lines, natural_width};
use super::style::{LineStyle, PANEL_RADIUS};
use crate::display::DisplayLine;
use crate::markdown::{TableBlock, tables};
use crate::theme::{ActiveTheme, Theme};
use gpui::{
    App, BorderStyle, Bounds, Corners, FontWeight, Pixels, Point, TextAlign, Window, fill, point, px, quad,
    size,
};
use std::ops::Range;

const MIN_COLUMN: Pixels = px(128.);
/// The frame around the table and the rules between its cells.
const RULE: Pixels = px(1.);

pub(super) struct Cell {
    pub bounds: Bounds<Pixels>,
    text: Lines,
    display: DisplayLine,
    style: LineStyle,
    /// The cell's Markdown in the source.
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
}

/// The space around a cell's text.
fn padding(style: &LineStyle) -> Point<Pixels> {
    // 0.6rem and 0.45rem: rem, so it does not grow with the note's text.
    point(style.left, style.top)
}

fn cell_style(header: bool, theme: &Theme) -> LineStyle {
    let mut style = LineStyle::body(theme);
    (style.left, style.top) = (px(9.6), px(7.2));
    if header {
        style.font.weight = FontWeight::SEMIBOLD;
        style.align = TextAlign::Center;
    }
    style
}

/// The height a table will take before it is shaped: one line per row.
pub(super) fn estimate_height(table: &TableBlock, theme: &Theme) -> Pixels {
    let style = cell_style(false, theme);
    (style.row() + style.top * 2. + RULE) * table.rows.len() as f32 + RULE
}

impl Grid {
    /// Lays out `table` with its top-left at `origin`, `width` wide.
    pub fn new(
        table: &TableBlock,
        text: &str,
        origin: Point<Pixels>,
        width: Pixels,
        theme: &Theme,
        window: &mut Window,
    ) -> Self {
        let displays: Vec<Vec<DisplayLine>> = table
            .rows
            .iter()
            .map(|row| row.iter().map(|c| tables::cell_line(&text[c.clone()])).collect())
            .collect();
        let columns = table.rows.first().map_or(0, Vec::len);

        // Each column's natural width: its widest cell on one line.
        let mut natural = vec![MIN_COLUMN; columns];
        for (r, row) in displays.iter().enumerate() {
            let style = cell_style(r == 0, theme);
            for (c, display) in row.iter().enumerate() {
                let width = natural_width(display, &style, theme, window) + style.left * 2.;
                natural[c] = natural[c].max(width);
            }
        }
        // Stretch or shrink every column alike to fill the width inside the frame.
        let inner = width - RULE * 2.;
        let total: Pixels = natural.iter().copied().sum();
        let scale = if total > px(0.) { inner / total } else { 1. };

        let mut cells = Vec::new();
        let mut y = origin.y + RULE;
        for (r, row) in displays.into_iter().enumerate() {
            let mut x = origin.x + RULE;
            let mut laid = Vec::new();
            for (c, display) in row.into_iter().enumerate() {
                let style = cell_style(r == 0, theme);
                let width = natural[c] * scale;
                let room = (width - style.left * 2.).max(px(1.));
                let text = Lines::new(&display, &style, room, None, &[], theme, window);
                let bounds = Bounds::new(point(x, y), size(width, text.height + style.top * 2.));
                laid.push(Cell { bounds, text, display, style, source: table.rows[r][c].clone() });
                x += width;
            }
            let height = laid.iter().map(|c| c.bounds.size.height).fold(px(0.), Pixels::max);
            for cell in &mut laid {
                cell.bounds.size.height = height;
            }
            y += height + RULE;
            cells.push(laid);
        }
        Self { bounds: Bounds::new(origin, size(width, y - origin.y)), cells }
    }

    /// The source offset a click at `p` means, if it is on a cell.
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
        if let Some(header) = rows.first() {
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
