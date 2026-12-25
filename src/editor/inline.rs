//! One source line, shaped and wrapped: text of different fonts and sizes, boxes behind it, and
//! atoms (a bullet, a checkbox, a link's arrow) on shared rows.
//!
//! GPUI shapes a line at one font size and wraps it by itself, so this does what a browser's inline
//! layout does instead:
//!
//! 1. [`Lines::new`] cuts the text into *segments* of one size, or one atom, and shapes each once.
//! 2. It breaks the row of segments where Unicode's line breaking rules allow, or anywhere in a
//!    word longer than a row.
//! 3. Every row puts its pieces on one baseline and grows if a piece needs more room.
//!
//! Offsets here are byte offsets into the drawn text. Points are relative to the first row's left
//! edge, not counting the hanging indent.

use super::style::{Decoration, Face, LineStyle, faces};
use crate::display::DisplayLine;
use crate::markdown::Atom;
use crate::theme::Theme;
use gpui::{App, Bounds, Hsla, Pixels, Point, ShapedLine, SharedString, TextAlign, Window, point, px, size};
use std::ops::Range;

/// Text of one size, or one atom.
struct Segment {
    range: Range<usize>,
    face: Face,
    content: Content,
    /// Including the box's padding.
    width: Pixels,
    ascent: Pixels,
    descent: Pixels,
}

#[derive(Clone)]
enum Content {
    Text(Box<ShapedLine>),
    Atom(Atom),
}

/// The part of a segment on one row.
struct Piece {
    segment: usize,
    range: Range<usize>,
    content: Content,
    /// Where its box starts; the text starts after `pad`.
    x: Pixels,
    width: Pixels,
    pad: Pixels,
}

struct Row {
    range: Range<usize>,
    top: Pixels,
    height: Pixels,
    /// From the row's top.
    baseline: Pixels,
    pieces: Vec<Piece>,
}

/// An atom as it was laid out, for drawing it and for clicks.
pub(super) struct PlacedAtom {
    pub atom: Atom,
    /// Its place in the drawn text.
    pub offset: usize,
    pub bounds: Bounds<Pixels>,
    /// The y of the baseline.
    pub baseline: Pixels,
}

pub(super) struct Lines {
    segments: Vec<Segment>,
    rows: Vec<Row>,
    decorations: Vec<Decoration>,
    /// The height of the cursor: the body text's own height, less than a row's.
    caret: Pixels,
    ascent: Pixels,
    pub height: Pixels,
}

/// The widest `display` gets, on one row of any length.
pub(super) fn natural_width(
    display: &DisplayLine,
    style: &LineStyle,
    theme: &Theme,
    window: &mut Window,
) -> Pixels {
    let lines = Lines::new(display, style, px(1e6), None, &[], theme, window);
    lines.segments.iter().map(|s| s.width).sum()
}

impl Lines {
    /// Shapes `display` in `style`, wrapped to `width`. `marked` is the input method's composition
    /// and `tokens` the colours of code, both in the drawn text.
    pub fn new(
        display: &DisplayLine,
        style: &LineStyle,
        width: Pixels,
        marked: Option<Range<usize>>,
        tokens: &[(Range<usize>, Hsla, bool)],
        theme: &Theme,
        window: &mut Window,
    ) -> Self {
        let text_system = window.text_system().clone();
        let font_id = text_system.resolve_font(&style.font);
        let (ascent, descent) =
            (text_system.ascent(font_id, style.size), text_system.descent(font_id, style.size).abs());
        let (faces, decorations) = faces(display, style, marked, tokens, theme);

        let mut segments = Vec::new();
        let mut at = 0;
        for (len, face) in faces {
            let range = at..at + len;
            at += len;
            let (content, width, ascent, descent) = match face.atom {
                Some(atom) => (Content::Atom(atom), face.atom_width, px(0.), px(0.)),
                None => {
                    let text = SharedString::from(display.text[range.clone()].to_owned());
                    let shaped = text_system.shape_line(text, face.size, &face.runs, None);
                    let width = shaped.width() + face.pad() * 2.;
                    let (ascent, descent) = (shaped.ascent, shaped.descent.abs());
                    (Content::Text(Box::new(shaped)), width, ascent, descent)
                }
            };
            segments.push(Segment { range, face, content, width, ascent, descent });
        }

        let ranges = break_rows(&display.text, &segments, width, style.hang);
        let mut lines =
            Self { segments, rows: Vec::new(), decorations, caret: ascent + descent, ascent, height: px(0.) };
        for range in ranges {
            let left = if lines.rows.is_empty() { -style.hang } else { px(0.) };
            let row = lines.row(range, left, lines.height, (ascent, descent), style);
            lines.height += row.height;
            lines.rows.push(row);
        }
        let slack = match style.align {
            TextAlign::Left => 0.,
            TextAlign::Center => 0.5,
            TextAlign::Right => 1.,
        };
        for row in &mut lines.rows {
            let end = row.pieces.last().map_or(px(0.), |p| p.x + p.width);
            for piece in &mut row.pieces {
                piece.x += (width - end).max(px(0.)) * slack;
            }
        }
        lines
    }

    /// Places the pieces of `range` on one row at `top`, starting at `left`.
    fn row(
        &self,
        range: Range<usize>,
        left: Pixels,
        top: Pixels,
        (ascent, descent): (Pixels, Pixels),
        style: &LineStyle,
    ) -> Row {
        // How far a run of text reaches above and below the baseline with its share of the leading.
        let reach = |ascent: Pixels, descent: Pixels, line_height: Pixels| {
            let leading = (line_height - ascent - descent) / 2.;
            (leading + ascent, leading + descent)
        };
        let (mut above, mut below) = reach(ascent, descent, style.size * style.line_height);
        let mut x = left;
        let mut pieces = Vec::new();
        for (i, segment) in self.segments.iter().enumerate() {
            let part = segment.range.start.max(range.start)..segment.range.end.min(range.end);
            if part.is_empty() {
                continue;
            }
            let face = &segment.face;
            let (content, width, pad) = match &segment.content {
                Content::Atom(atom) => (Content::Atom(*atom), segment.width, px(0.)),
                Content::Text(shaped) => {
                    let mut shaped = (**shaped).clone();
                    if part.end < segment.range.end {
                        shaped = shaped.split_at(part.end - segment.range.start).0;
                    }
                    if part.start > segment.range.start {
                        shaped = shaped.split_at(part.start - segment.range.start).1;
                    }
                    let (a, b) = reach(segment.ascent, segment.descent, face.size * style.line_height);
                    above = above.max(a + face.rise);
                    below = below.max(b - face.rise + face.room_below);
                    let width = shaped.width() + face.pad() * 2.;
                    (Content::Text(Box::new(shaped)), width, face.pad())
                }
            };
            pieces.push(Piece { segment: i, range: part, content, x, width, pad });
            x += width;
        }
        Row { range, top, height: above + below, baseline: above, pieces }
    }

    /// The first row's baseline.
    pub fn baseline(&self) -> Pixels {
        self.rows[0].baseline
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// The row the cursor is on at `offset`. The end of a wrapped row is the start of the next one.
    pub fn row_of(&self, offset: usize) -> usize {
        self.rows.iter().position(|r| offset < r.range.end).unwrap_or(self.rows.len() - 1)
    }

    /// The top-left of the cursor at `offset`, and its height.
    pub fn caret(&self, offset: usize) -> (Point<Pixels>, Pixels) {
        let row = &self.rows[self.row_of(offset)];
        (point(row.x_of(offset), row.top + row.baseline - self.ascent), self.caret)
    }

    /// The offset nearest to `p`.
    pub fn offset_at(&self, p: Point<Pixels>) -> usize {
        let row = self.rows.iter().position(|r| p.y < r.top + r.height);
        self.offset_in_row(row.unwrap_or(self.rows.len() - 1), p.x)
    }

    /// The offset on `row` nearest to `x`.
    pub fn offset_in_row(&self, row: usize, x: Pixels) -> usize {
        let wrapped = row + 1 < self.rows.len();
        let row = &self.rows[row];
        let last = row.pieces.len().saturating_sub(1);
        for (i, piece) in row.pieces.iter().enumerate() {
            if x >= piece.x + piece.width && i < last {
                continue;
            }
            return match &piece.content {
                Content::Text(shaped) => {
                    let offset = piece.range.start + shaped.closest_index_for_x(x - piece.x - piece.pad);
                    // Past the end of a wrapped row is before its last character, not on the next row.
                    if wrapped && offset >= row.range.end {
                        let last = shaped.text.char_indices().last();
                        last.map_or(offset, |(at, _)| piece.range.start + at)
                    } else {
                        offset
                    }
                }
                Content::Atom(_) if x < piece.x + piece.width / 2. => piece.range.start,
                Content::Atom(_) => piece.range.end,
            };
        }
        row.range.start
    }

    /// The atoms, with `origin` as the first row's left edge.
    pub fn atoms(&self, origin: Point<Pixels>) -> impl Iterator<Item = PlacedAtom> + '_ {
        self.rows.iter().flat_map(move |row| {
            row.pieces.iter().filter_map(move |p| match p.content {
                Content::Atom(atom) => Some(PlacedAtom {
                    atom,
                    offset: p.range.start,
                    bounds: Bounds::new(origin + point(p.x, row.top), size(p.width, row.height)),
                    baseline: origin.y + row.top + row.baseline,
                }),
                Content::Text(_) => None,
            })
        })
    }

    /// Draws the text with the boxes behind it and the lines under and through it. The caller draws
    /// the atoms.
    pub fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        for row in &self.rows {
            let baseline = origin.y + row.top + row.baseline;
            for piece in &row.pieces {
                let segment = &self.segments[piece.segment];
                if let Some(boxed) = &segment.face.boxed {
                    let top = baseline - segment.face.rise - segment.ascent;
                    let bounds = Bounds::new(
                        point(origin.x + piece.x, top),
                        size(piece.width, segment.ascent + segment.descent),
                    );
                    boxed.paint(bounds, window);
                }
            }
            for piece in &row.pieces {
                let Content::Text(shaped) = &piece.content else { continue };
                let face = &self.segments[piece.segment].face;
                let top = baseline - face.rise - shaped.ascent;
                let at = point(origin.x + piece.x + piece.pad, top);
                let height = shaped.ascent + shaped.descent;
                for offset in face.echoes() {
                    let _ = shaped.paint(at + offset, height, TextAlign::Left, None, window, cx);
                }
            }
            for decoration in &self.decorations {
                let part =
                    decoration.range.start.max(row.range.start)..decoration.range.end.min(row.range.end);
                if part.is_empty() {
                    continue;
                }
                let (from, to) = (row.x_of(part.start), row.x_before(part.end));
                decoration.paint(point(origin.x + from, baseline), to - from, window);
            }
        }
    }
}

impl Row {
    /// Where `offset` is on this row: at the start of the piece after it, if it is between two.
    fn x_of(&self, offset: usize) -> Pixels {
        let piece = self.pieces.iter().find(|p| offset < p.range.end).or(self.pieces.last());
        piece.map_or(px(0.), |p| p.x_of(offset))
    }

    /// Where `offset` is, at the end of the piece before it.
    fn x_before(&self, offset: usize) -> Pixels {
        let piece = self.pieces.iter().find(|p| offset <= p.range.end).or(self.pieces.last());
        piece.map_or(px(0.), |p| p.x_of(offset))
    }
}

impl Piece {
    fn x_of(&self, offset: usize) -> Pixels {
        match &self.content {
            Content::Text(shaped) => {
                self.x + self.pad + shaped.x_for_index(offset.saturating_sub(self.range.start))
            }
            Content::Atom(_) if offset <= self.range.start => self.x,
            Content::Atom(_) => self.x + self.width,
        }
    }
}

/// Where rows start and end. The first row has `hang` more room than the rest.
fn break_rows(text: &str, segments: &[Segment], width: Pixels, hang: Pixels) -> Vec<Range<usize>> {
    let total: Pixels = segments.iter().map(|s| s.width).sum();
    if text.is_empty() || total <= width + hang {
        return Vec::from([Range { start: 0, end: text.len() }]);
    }
    // The x of every character on one endless row.
    let mut stops: Vec<(usize, Pixels)> = Vec::new();
    let mut x = px(0.);
    for segment in segments {
        match &segment.content {
            Content::Text(shaped) => {
                let start = x + segment.face.pad();
                for glyph in shaped.runs.iter().flat_map(|r| &r.glyphs) {
                    stops.push((segment.range.start + glyph.index, start + glyph.position.x));
                }
            }
            Content::Atom(_) => stops.push((segment.range.start, x)),
        }
        x += segment.width;
    }
    stops.push((text.len(), x));
    stops.sort_by_key(|(at, _)| *at);
    let x_of = |offset: usize| {
        let i = stops.partition_point(|(at, _)| *at < offset);
        stops.get(i).map_or(x, |(_, x)| *x)
    };

    let mut rows = Vec::new();
    let mut start = 0;
    let mut last_fit = 0;
    let room = |start: usize| if start == 0 { width + hang } else { width };
    for (at, _) in unicode_linebreak::linebreaks(text) {
        // Spaces at the end of a row hang past its edge.
        let end = text[..at].trim_end().len().max(start);
        while x_of(end) - x_of(start) > room(start) + px(0.01) {
            let next = if last_fit > start {
                last_fit
            } else {
                // One word fills more than a row: cut it where it stops fitting.
                let limit = x_of(start) + room(start);
                let i = stops.partition_point(|(_, x)| *x <= limit);
                let cut = stops.get(i.saturating_sub(1)).map_or(end, |(at, _)| *at);
                if cut > start && text.is_char_boundary(cut) { cut } else { next_char(text, start) }
            };
            if next >= at {
                break;
            }
            rows.push(start..next);
            (start, last_fit) = (next, next);
        }
        last_fit = at;
    }
    rows.push(start..text.len());
    rows
}

fn next_char(text: &str, at: usize) -> usize {
    text[at..].chars().next().map_or(text.len(), |c| at + c.len_utf8())
}
