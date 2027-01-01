//! Where every line of a note is, and which text is where in it.
//!
//! [`Layout::new`] stacks the lines. Only lines in view, and those around the cursor, are shaped.
//! The others take the height they had when last shaped, or an estimate, so a long note costs what
//! a screenful does.

use super::Editor;
use super::ai::Marks;
use super::cards;
use super::cards::Card;
use super::cell::Place;
use super::images::Figure;
use super::inline::{Lines, PlacedAtom, Tools};
use super::style::{Ink, LineStyle, PANEL_GAP, token_ink};
use super::table::{self, CellLink, Grid, Table};
use crate::display::{DisplayLine, Piece, Style as RunStyle};
use crate::markdown::code::LineRole;
use crate::markdown::hfm::BlockKind;
use crate::markdown::{Inline, LineInfo, Rich, RichBlock};
use crate::rich::{self, Picture};
use crate::theme::Theme;
use gpui::{Bounds, Pixels, Point, Window, point, px, size};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

/// The space above and below a table, a diagram or a formula.
const WIDGET_GAP: Pixels = px(8.);

/// One source line.
pub(super) struct LaidLine {
    /// Absolute byte range of the line in the source.
    pub source: Range<usize>,
    pub info: LineInfo,
    /// Whether it shows its source.
    pub shown: bool,
    pub top: Pixels,
    pub height: Pixels,
    /// `None` for a line out of view, or in a block drawn as a widget.
    pub shaped: Option<Shaped>,
    /// The widget of the block that ends on this line, drawn under it.
    pub widget: Option<Widget>,
    /// What AI shows under the passage that ends on this line.
    pub answer: Option<Answer>,
}

/// An answer of AI that is not in the note, and what can be done with it.
pub(super) struct Answer {
    /// Text that goes below the passage, in its box.
    pub text: Option<(Lines, Bounds<Pixels>)>,
    /// Where the buttons go.
    pub status: Bounds<Pixels>,
}

/// A line's text as it is drawn.
pub(super) struct Shaped {
    pub style: LineStyle,
    pub display: DisplayLine,
    pub text: Lines,
    /// The first row's left edge, not counting its hanging indent.
    pub origin: Point<Pixels>,
    /// The colours behind what AI changes, in the drawn text.
    pub tints: Vec<(Range<usize>, Tint)>,
}

/// A block drawn as something else than its text.
pub(super) struct Widget {
    pub kind: WidgetKind,
    pub bounds: Bounds<Pixels>,
    /// Where a click on the widget puts the cursor, unless it lands on a table cell. The source of
    /// the block shows then.
    pub cursor: usize,
    /// The space between it and the next line.
    pub below: Pixels,
}

pub(super) enum WidgetKind {
    Picture(Picture),
    /// What is wrong with the source of a picture.
    Error(Lines),
    /// A GFM table. `None` while out of view: it takes its estimated height and is not shaped.
    Table(Option<Grid>),
    Csv(Option<Grid>),
    Image(Figure),
    /// The card of an embedded or previewed note.
    Card(Card),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tint {
    /// The passage that is being rewritten.
    Target,
    Deleted,
    Inserted,
}

impl LaidLine {
    pub fn bottom(&self) -> Pixels {
        let widget = self.widget.as_ref().map(|w| w.bounds.bottom());
        self.answer.as_ref().map(|a| a.status.bottom()).or(widget).unwrap_or(self.top + self.height)
    }
}

/// Heights of lines shaped earlier, by a hash of what decides them, at one width.
#[derive(Default)]
pub(super) struct Heights {
    width: Pixels,
    by_key: HashMap<u64, Pixels>,
}

impl Heights {
    fn key(text: &str, shown: bool, inserted: &[(usize, &str)], style: Option<&LineStyle>) -> u64 {
        let mut hasher = DefaultHasher::new();
        (text, shown, inserted).hash(&mut hasher);
        if let Some(style) = style {
            style.hash_height(&mut hasher);
        }
        hasher.finish()
    }
}

pub struct Layout {
    pub(super) bounds: Bounds<Pixels>,
    pub(super) lines: Vec<LaidLine>,
    /// The line with the table whose cell is being edited.
    edited: Option<usize>,
}

impl Layout {
    /// Lays out every source line at `width`, stacked from `origin`. Lines that overlap `visible`
    /// (a range of window y) are shaped.
    pub(super) fn new(
        editor: &Editor,
        origin: Point<Pixels>,
        width: Pixels,
        visible: Range<Pixels>,
        theme: &Theme,
        window: &mut Window,
    ) -> Self {
        let analysis = &editor.analysis;
        let text = &editor.doc.text;
        let sources = &editor.line_ranges;
        let active = editor.revealed.as_ref();
        let tools = Tools { theme, pictures: &editor.pictures };
        tools.pictures.borrow_mut().use_theme(theme);
        let mut heights = editor.heights.borrow_mut();
        if heights.width != width || heights.by_key.len() > 4 * sources.len() + 64 {
            *heights = Heights { width, by_key: HashMap::new() };
        }
        let cursor_line = editor.line_of(editor.cursor_outside_tables());
        let edited = editor.cell.as_ref();
        let edits = |table: &Range<usize>| edited.is_some_and(|cell| cell.table == table.start);
        let mut edited_line = None;
        let marks = editor.ai_marks();
        let below = editor.ai_below().map(|offset| editor.line_of(offset));
        // The line under which the answer still has to go.
        let mut waits = false;

        // For each line, the table or other block it is part of.
        let mut block_of = vec![None; sources.len()];
        for block in &analysis.blocks {
            block_of[block.lines.clone()].fill(Some(block));
        }
        let mut table_of = vec![None; sources.len()];
        for table in &analysis.tables {
            table_of[table.lines.clone()].fill(Some(table));
        }

        // Images up to a screen away are loaded.
        let reach = visible.end - visible.start;
        let image = |block: &RichBlock, at: Point<Pixels>, cursor: usize, window: &mut Window| {
            let Rich::Image(image) = &block.content else { unreachable!("only called for images") };
            let near = reach > px(0.) && at.y > visible.start - reach && at.y < visible.end + reach;
            let figure = Figure::new(image, &editor.images, near, at, width, tools, window);
            // Its own space is part of it.
            Widget { bounds: figure.bounds, kind: WidgetKind::Image(figure), cursor, below: px(0.) }
        };

        let mut highlight = Highlight::default();
        let mut y = origin.y;
        let mut lines = Vec::with_capacity(sources.len());
        for (n, source) in sources.iter().cloned().enumerate() {
            waits |= below == Some(n);
            let info = analysis.lines.get(n).copied().unwrap_or_default();
            let shown = info.shows_source(n, active);
            let being_edited = |lines: &Range<usize>| active.is_some_and(|a| a.on(lines));

            // Lays out a grid that starts on line `first`, with its height from earlier if out of view.
            let mut grid = |table: Table, first: usize, window: &mut Window| {
                let start = sources[first].start;
                let key = Heights::key(&text[start..source.end], false, &[], None);
                let top = y + WIDGET_GAP;
                let known = heights.by_key.get(&key).copied();
                let estimate = known.unwrap_or_else(|| table.estimate_height(theme));
                let edit = matches!(table, Table::Markdown { edited: Some(_), .. });
                let grid = (edit || top + estimate > visible.start && top < visible.end)
                    .then(|| Grid::new(table, point(origin.x, top), width, tools, window));
                let height = grid.as_ref().map_or(estimate, |g| g.bounds.size.height);
                if grid.is_some() {
                    heights.by_key.insert(key, height);
                }
                (grid, Bounds::new(point(origin.x, top), size(width, height)), start)
            };

            // A table is a grid, and a diagram or formula a picture, unless the cursor is in it. Their
            // lines take no height; the widget hangs under the last one.
            let replaced = match (table_of[n], block_of[n]) {
                (Some(table), _) if edits(&table.lines) || !being_edited(&table.lines) => {
                    let widget = (n + 1 == table.lines.end).then(|| {
                        let edited = edited.filter(|_| edits(&table.lines));
                        if edited.is_some() {
                            edited_line = Some(n);
                        }
                        let marked = edited.and(editor.doc.marked.clone());
                        let shown = Table::Markdown { table, text, edited, marked };
                        let (grid, bounds, cursor) = grid(shown, table.lines.start, window);
                        Widget { kind: WidgetKind::Table(grid), bounds, cursor, below: WIDGET_GAP }
                    });
                    Some(widget)
                }
                (_, Some(block)) if !being_edited(&block.lines) => {
                    let widget = (n + 1 == block.lines.end).then(|| match &block.content {
                        Rich::Csv(csv) => {
                            let (grid, bounds, cursor) = grid(Table::Csv(csv), block.lines.start, window);
                            Widget { kind: WidgetKind::Csv(grid), bounds, cursor, below: WIDGET_GAP }
                        }
                        Rich::Image(_) => image(block, point(origin.x, y), source.end, window),
                        Rich::Mermaid(source) => {
                            let text = window.text_system().clone();
                            let drawn = tools.pictures.borrow_mut().mermaid(source, width.into(), &text);
                            let start = sources[block.lines.start].start;
                            picture_widget(drawn, false, point(origin.x, y), width, start, tools, window)
                        }
                        Rich::Math(tex) => {
                            let drawn =
                                tools.pictures.borrow_mut().math(tex, theme.editor_size, Some(width.into()));
                            let start = sources[block.lines.start].start;
                            picture_widget(drawn, true, point(origin.x, y), width, start, tools, window)
                        }
                    });
                    Some(widget)
                }
                _ => None,
            };
            if let Some(widget) = replaced {
                let top = y;
                y = widget.as_ref().map_or(y, Widget::end);
                let wants = waits && widget.is_some();
                let answer =
                    wants.then(|| Answer::new(editor, point(origin.x, y), width, tools, window)).flatten();
                waits &= !wants;
                y = answer.as_ref().map_or(y, |a| a.status.bottom());
                lines.push(LaidLine {
                    source,
                    info,
                    shown,
                    top,
                    height: px(0.),
                    shaped: None,
                    widget,
                    answer,
                });
                continue;
            }

            if info.gap_above {
                y += PANEL_GAP;
            }
            let fence = info.code.and_then(|c| c.fence).and_then(|f| analysis.fences.get(f as usize));
            let gutter = fence.and_then(|f| f.numbering).map_or(0, |numbers| numbers.width);
            let mut style = LineStyle::new(n, &info, shown, gutter, theme);
            if !shown && info.panel.is_some_and(|p| p.kind == BlockKind::Alert && p.opener as usize == n) {
                style.make_heading(analysis.spans_on(n).any(|s| matches!(s.style, Inline::AlertTitle(_))));
            }
            let column = (width - style.left - style.right).max(px(1.));
            let top = y;
            let marks = Marks::on(&marks, &source);
            let key = Heights::key(&text[source.clone()], shown, marks.inserted(), Some(&style));
            let height = heights.by_key.get(&key).copied().unwrap_or_else(|| {
                // A letter is about 0.45em wide, and a CJK character of three bytes 1em.
                let rows = (style.size * 0.4 * source.len() as f32 / column).ceil().max(1.);
                style.row() * rows + style.padding()
            });
            let in_view = y + height > visible.start && y < visible.end;
            let (shaped, height) = if in_view || n.abs_diff(cursor_line) <= 1 {
                let mut display = match (info.code, shown) {
                    // A closed fence shows its language in place of its first line.
                    (Some(code), false) if code.role == LineRole::Header => {
                        label_line(fence.map_or("Metadata", |f| &f.label), source.len())
                    }
                    (Some(code), false) if code.role == LineRole::Footer => label_line("", source.len()),
                    _ => DisplayLine::build(text, n, source.clone(), analysis, active),
                };
                let (mut inks, tints) = marks.show(&mut display, &theme.colors);
                inks.extend(highlight.line(editor, n, &info, theme).into_iter().map(|ink| {
                    // The colours of code are of its text without what AI inserts.
                    let Range { start, end } = ink.range;
                    Ink { range: display.to_display(start)..display.to_display(end), ..ink }
                }));
                let marked =
                    editor.doc.marked.clone().filter(|m| source.start <= m.start && m.end <= source.end);
                let marked = marked.map(|m| {
                    display.to_display(m.start - source.start)..display.to_display(m.end - source.start)
                });
                let lines = Lines::new(&display, &style, column, marked, &inks, tools, window);
                let height = lines.height + style.padding();
                heights.by_key.insert(key, height);
                let origin = point(origin.x + style.left, y + style.top);
                (Some(Shaped { style, display, text: lines, origin, tints }), height)
            } else {
                (None, height)
            };
            y += height;
            // An image stays under its source while that is edited.
            let widget = block_of[n]
                .filter(|b| matches!(b.content, Rich::Image(_)))
                .map(|block| image(block, point(origin.x, y), source.end, window))
                .or_else(|| {
                    let at = point(origin.x, y);
                    let card = Card::new(n, &editor.cards, at, width, &visible, tools, window)?;
                    let bounds = card.bounds;
                    Some(Widget {
                        kind: WidgetKind::Card(card),
                        bounds,
                        cursor: source.end,
                        below: cards::GAP,
                    })
                });
            y = widget.as_ref().map_or(y, Widget::end);
            if info.gap_below {
                y += PANEL_GAP;
            }
            let answer = std::mem::take(&mut waits)
                .then(|| Answer::new(editor, point(origin.x, y), width, tools, window));
            let answer = answer.flatten();
            y = answer.as_ref().map_or(y, |a| a.status.bottom());
            lines.push(LaidLine { source, info, shown, top, height, shaped, widget, answer });
        }
        Self { bounds: Bounds::new(origin, size(width, y - origin.y)), lines, edited: edited_line }
    }

    /// The table cell being edited.
    pub(super) fn edited(&self) -> Option<&table::Cell> {
        self.lines[self.edited?].widget.as_ref()?.grid()?.edited()
    }

    /// The cell of a GFM table under a window position.
    pub(super) fn cell_at(&self, p: Point<Pixels>) -> Option<Place> {
        let n = self.lines.partition_point(|l| l.bottom() <= p.y);
        let line = self.lines.get(n)?;
        let WidgetKind::Table(Some(grid)) = &line.widget.as_ref()?.kind else { return None };
        let (row, column, offset) = grid.cell_at(p)?;
        // The delimiter row is not in the grid.
        Some(Place { table: n + 1 - (grid.cells.len() + 1), row, column, offset })
    }

    /// The arrow of a link in a table under a window position.
    pub(super) fn cell_link_at(&self, p: Point<Pixels>) -> Option<&CellLink> {
        let n = self.lines.partition_point(|l| l.bottom() <= p.y);
        self.lines.get(n)?.widget.as_ref()?.grid()?.links().find(|link| link.bounds.contains(&p))
    }

    /// The index of the line that holds source offset `offset`.
    fn line_at(&self, offset: usize) -> usize {
        self.lines.partition_point(|l| l.source.end < offset).min(self.lines.len().saturating_sub(1))
    }

    /// The top-left of the cursor at `offset`, and its height.
    pub(super) fn caret(&self, offset: usize) -> Option<(Point<Pixels>, Pixels)> {
        if let Some(cell) = self.edited()
            && cell.source.start <= offset
            && offset <= cell.source.end
        {
            return Some(cell.caret(offset));
        }
        let line = self.lines.get(self.line_at(offset))?;
        let shaped = line.shaped.as_ref()?;
        let (p, height) = shaped.text.caret(shaped.display.to_display(offset - line.source.start));
        Some((shaped.origin + p, height))
    }

    /// The boxes around the text of a range of the source, where it shows.
    pub(super) fn spans(&self, range: &Range<usize>) -> Vec<Bounds<Pixels>> {
        let first = self.line_at(range.start);
        let lines = self.lines[first..].iter().take_while(|l| l.source.start < range.end);
        lines
            .filter_map(|line| {
                let shaped = line.shaped.as_ref()?;
                let place = |at: usize| {
                    let within = at.clamp(line.source.start, line.source.end) - line.source.start;
                    shaped.display.to_display(within)
                };
                Some((shaped, place(range.start)..place(range.end)))
            })
            .flat_map(|(shaped, shown)| {
                shaped.text.spans(shown).map(|b| Bounds::new(shaped.origin + b.origin, b.size))
            })
            .collect()
    }

    /// The source of the lines in `view`.
    pub(super) fn source_in_view(&self, view: Bounds<Pixels>) -> Option<Range<usize>> {
        let mut lines = self.lines.iter().filter(|l| l.bottom() > view.top() && l.top < view.bottom());
        let first = lines.next()?;
        Some(first.source.start..lines.next_back().unwrap_or(first).source.end)
    }

    /// The source offset nearest to a window position.
    pub(super) fn offset_at(&self, p: Point<Pixels>) -> usize {
        let n = self.lines.partition_point(|l| l.bottom() <= p.y).min(self.lines.len().saturating_sub(1));
        let Some(line) = self.lines.get(n) else { return 0 };
        if line.answer.as_ref().is_some_and(|answer| p.y >= answer.top()) {
            return line.source.end;
        }
        if let Some(widget) = &line.widget
            && p.y >= line.top + line.height
        {
            return match &widget.kind {
                WidgetKind::Table(Some(grid)) => grid.offset_at(p).unwrap_or(widget.cursor),
                _ => widget.cursor,
            };
        }
        let Some(shaped) = &line.shaped else { return line.source.start };
        line.source.start + shaped.display.to_source(shaped.text.offset_at(p - shaped.origin))
    }

    /// The offset one row above (`down` false) or below the one at `offset`, nearest to window
    /// position `x`.
    pub(super) fn next_row(&self, offset: usize, x: Pixels, down: bool) -> usize {
        let n = self.line_at(offset);
        let Some(line) = self.lines.get(n) else { return offset };
        let on_row = |line: &LaidLine, shaped: &Shaped, row: usize| {
            let at = shaped.text.offset_in_row(row, x - shaped.origin.x);
            line.source.start + shaped.display.to_source(at)
        };
        if let Some(shaped) = &line.shaped {
            let row = shaped.text.row_of(shaped.display.to_display(offset - line.source.start));
            let rows: Vec<usize> =
                if down { (row + 1..shaped.text.row_count()).collect() } else { (0..row).rev().collect() };
            // A row of text that AI inserts is not a place of its own in the source.
            let places = rows.into_iter().map(|row| on_row(line, shaped, row));
            if let Some(to) = { places }.find(|to| if down { *to > offset } else { *to < offset }) {
                return to;
            }
        }
        let next = if down { self.lines.get(n + 1) } else { n.checked_sub(1).map(|n| &self.lines[n]) };
        match next {
            None if down => line.source.end,
            None => line.source.start,
            Some(next) => match &next.shaped {
                Some(shaped) => on_row(next, shaped, if down { 0 } else { shaped.text.row_count() - 1 }),
                None => next.source.start,
            },
        }
    }

    /// The first or last offset of the row of a wrapped line that `offset` is on.
    pub(super) fn row_edge(&self, offset: usize, start: bool) -> Option<usize> {
        let (caret, height) = self.caret(offset)?;
        let x = if start { self.bounds.left() } else { self.bounds.right() };
        Some(self.offset_at(point(x, caret.y + height / 2.)))
    }

    /// The atom under a window position, and the source it stands for.
    pub(super) fn atom_at(&self, p: Point<Pixels>) -> Option<(PlacedAtom, Range<usize>)> {
        let n = self.lines.partition_point(|l| l.bottom() <= p.y);
        let line = self.lines.get(n)?;
        let shaped = line.shaped.as_ref()?;
        let atom = shaped.text.atoms(shaped.origin).find(|a| a.bounds.contains(&p))?;
        let piece = shaped.display.pieces.iter().find(|p| p.display.contains(&atom.offset))?;
        let source = line.source.start + piece.source.start..line.source.start + piece.source.end;
        Some((atom, source))
    }
}

impl Layout {
    /// The card under a window position, and where its line starts.
    pub(super) fn card_at(&self, p: Point<Pixels>) -> Option<(usize, &Card)> {
        let n = self.lines.partition_point(|l| l.bottom() <= p.y);
        let line = self.lines.get(n)?;
        let card = line.widget.as_ref().and_then(Widget::card)?;
        card.bounds.contains(&p).then_some((line.source.start, card))
    }
}

/// The space around an answer's box, and inside it; and above and below the buttons.
const ANSWER_GAP: Pixels = px(6.);
const ANSWER_PADDING: (Pixels, Pixels) = (px(8.), px(12.));
pub(super) const ANSWER_BAR: Pixels = px(3.);
const STATUS_PADDING: Pixels = px(4.);

impl Answer {
    /// Lays out what AI shows now, from `at` down. `None` if it shows nothing.
    fn new(
        editor: &Editor,
        at: Point<Pixels>,
        width: Pixels,
        tools: Tools,
        window: &mut Window,
    ) -> Option<Self> {
        let (answer, status) = editor.ai_answer()?;
        let mut y = at.y;
        let text = answer.map(|answer| {
            let mut line = DisplayLine::default();
            line.insert(0, answer);
            let (above, beside) = ANSWER_PADDING;
            let room = (width - beside * 2. - ANSWER_BAR).max(px(1.));
            let lines = Lines::new(&line, &LineStyle::body(tools.theme), room, None, &[], tools, window);
            let height = lines.height + above * 2.;
            let bounds = Bounds::new(point(at.x, y + ANSWER_GAP), size(width, height));
            y = bounds.bottom() + ANSWER_GAP;
            (lines, bounds)
        });
        let status = Bounds::new(point(at.x, y), size(width, status + STATUS_PADDING * 2.));
        Some(Self { text, status })
    }

    fn top(&self) -> Pixels {
        self.text.as_ref().map_or(self.status.top(), |(_, bounds)| bounds.top() - ANSWER_GAP)
    }

    /// Where the text starts in its box.
    pub(super) fn text_origin(bounds: &Bounds<Pixels>) -> Point<Pixels> {
        bounds.origin + point(ANSWER_BAR + ANSWER_PADDING.1, ANSWER_PADDING.0)
    }

    /// Where the buttons start.
    pub(super) fn status_origin(&self) -> Point<Pixels> {
        self.status.origin + point(px(0.), STATUS_PADDING)
    }
}

impl Widget {
    pub(super) fn grid(&self) -> Option<&Grid> {
        match &self.kind {
            WidgetKind::Table(grid) | WidgetKind::Csv(grid) => grid.as_ref(),
            _ => None,
        }
    }

    pub(super) fn card(&self) -> Option<&Card> {
        match &self.kind {
            WidgetKind::Card(card) => Some(card),
            _ => None,
        }
    }

    /// Where the next line starts.
    fn end(&self) -> Pixels {
        self.bounds.bottom() + self.below
    }
}

/// A diagram or, if `math`, a formula under `at`, or what is wrong with it. Display math is in the
/// middle and has KaTeX's margin; diagrams start at the left.
fn picture_widget(
    picture: Result<Picture, String>,
    math: bool,
    at: Point<Pixels>,
    width: Pixels,
    cursor: usize,
    tools: Tools,
    window: &mut Window,
) -> Widget {
    let mut top = at + point(px(0.), WIDGET_GAP);
    let picture = match picture {
        Ok(picture) => picture,
        Err(message) => {
            let mut style = LineStyle::body(tools.theme);
            style.ink = tools.theme.colors.destructive_default;
            let runs = vec![(message.len(), RunStyle::default())];
            let line = DisplayLine { text: message, runs, ..Default::default() };
            let text = Lines::new(&line, &style, width, None, &[], tools, window);
            let bounds = Bounds::new(top, size(width, text.height));
            return Widget { kind: WidgetKind::Error(text), bounds, cursor, below: WIDGET_GAP };
        }
    };
    let margin = if math { px(tools.theme.editor_size) } else { px(0.) };
    if math {
        top += point((width - px(picture.width)) / 2., margin);
    }
    let mut below = WIDGET_GAP + margin;
    if math {
        let (above, under) = rich::math_room(tools.theme.editor_size);
        top.y += (px(above) - px(picture.baseline)).max(px(0.));
        below += (px(under) - px(picture.height - picture.baseline)).max(px(0.));
    }
    let bounds = Bounds::new(top, size(px(picture.width), px(picture.height)));
    Widget { kind: WidgetKind::Picture(picture), bounds, cursor, below }
}

/// A line that shows `label` instead of its source, `len` bytes long.
fn label_line(label: &str, len: usize) -> DisplayLine {
    let mut line = DisplayLine { text: label.to_owned(), ..Default::default() };
    if !label.is_empty() {
        line.runs.push((label.len(), RunStyle { muted: true, ..Default::default() }));
    }
    line.pieces.push(Piece { source: 0..len, display: 0..label.len(), kept: false });
    line
}

/// The colours of code for the fence being laid out.
#[derive(Default)]
struct Highlight<'a> {
    fence: Option<u32>,
    /// The number of its first line of code, and all of them.
    first: usize,
    code: Vec<&'a str>,
}

impl<'a> Highlight<'a> {
    fn line(&mut self, editor: &'a Editor, n: usize, info: &LineInfo, theme: &Theme) -> Vec<Ink> {
        let Some(code) = info.code else { return Vec::new() };
        let (Some(index), LineRole::Content { .. }) = (code.fence, code.role) else { return Vec::new() };
        let mut highlighter = editor.highlighter.borrow_mut();
        if self.fence != Some(index) {
            let fence = &editor.analysis.fences[index as usize];
            let last = code.last as usize + usize::from(!fence.closed);
            self.fence = Some(index);
            self.first = code.first as usize + 1;
            self.code =
                editor.line_ranges[self.first..last].iter().map(|r| &editor.doc.text[r.clone()]).collect();
            highlighter.sync(index as usize, &fence.label, &self.code);
        }
        let tokens = highlighter.line(index as usize, &self.code, n - self.first);
        tokens
            .iter()
            .map(|(range, token)| {
                let (color, slanted) = token_ink(*token, &theme.colors);
                Ink { range: range.clone(), color, slanted, struck: false }
            })
            .collect()
    }
}
