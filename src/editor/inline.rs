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

use super::style::{Decoration, Face, Ink, LineStyle, faces};
use crate::display::DisplayLine;
use crate::markdown::{Atom, Math};
use crate::rich::{self, Picture, Pictures};
use crate::theme::Theme;
use gpui::{
    App, Bounds, Corners, Hsla, Pixels, Point, ShapedLine, SharedString, TextAlign, TextRun, Window, font,
    point, px, rgb, size,
};
use std::cell::RefCell;
use std::ops::Range;

/// What shaping a line needs besides the line.
#[derive(Clone, Copy)]
pub(super) struct Tools<'a> {
    pub theme: &'a Theme,
    /// The formulas drawn earlier.
    pub pictures: &'a RefCell<Pictures>,
}

/// Text of one size, or one atom.
struct Segment {
    range: Range<usize>,
    face: Face,
    content: Content,
    /// Including the box's padding.
    width: Pixels,
    ascent: Pixels,
    descent: Pixels,
    /// It has a row to itself, in the middle: display math.
    alone: bool,
}

#[derive(Clone)]
enum Content {
    Text(Box<ShapedLine>),
    Atom(Atom, Option<Drawn>),
}

/// What an atom looks like, for one that is drawn here and not by [`super::atoms`].
#[derive(Clone)]
enum Drawn {
    Picture(Picture),
    /// The source of a formula that is wrong.
    Text(Box<ShapedLine>),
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
    tools: Tools,
    window: &mut Window,
) -> Pixels {
    Lines::new(display, style, px(1e6), None, &[], tools, window).natural_width()
}

impl Lines {
    /// Shapes `display` in `style`, wrapped to `width`. `marked` is the input method's composition,
    /// in the drawn text.
    pub fn new(
        display: &DisplayLine,
        style: &LineStyle,
        width: Pixels,
        marked: Option<Range<usize>>,
        inks: &[Ink],
        tools: Tools,
        window: &mut Window,
    ) -> Self {
        let text_system = window.text_system().clone();
        let font_id = text_system.resolve_font(&style.font);
        let (ascent, descent) =
            (text_system.ascent(font_id, style.size), text_system.descent(font_id, style.size).abs());
        let (faces, decorations) = faces(display, style, marked, inks, tools.theme);

        let mut segments = Vec::new();
        let mut at = 0;
        for (len, mut face) in faces {
            let range = at..at + len;
            at += len;
            let mut alone = false;
            let (content, width, ascent, descent) = match face.atom {
                Some(atom @ Atom::Math(i)) => {
                    let math = &display.math[i as usize];
                    alone = math.display;
                    // HackDesk's CSS lowers a formula a little.
                    face.rise = if alone { px(0.) } else { style.size * -0.15 };
                    let f = formula(math, style, width, tools, window);
                    // At either end of its line, HackDesk's display math has an empty row beside it.
                    let empty = |end: bool| if alone && end { style.row() } else { px(0.) };
                    let ascent = f.ascent + face.rise + empty(range.start == 0);
                    let descent = f.descent - face.rise + empty(range.end == display.text.len());
                    (Content::Atom(atom, Some(f.drawn)), f.width, ascent, descent)
                }
                Some(atom @ Atom::Icon(icon)) => {
                    let picture = tools.pictures.borrow_mut().icon(icon.glyph, face.size.into());
                    // At least 1em, and the glyph is in the middle of it.
                    let width = face.size * (icon.width as f32 / 1000.).max(1.);
                    (Content::Atom(atom, picture.ok().map(Drawn::Picture)), width, px(0.), px(0.))
                }
                Some(atom) => (Content::Atom(atom, None), face.atom_width, px(0.), px(0.)),
                None => {
                    let text = SharedString::from(display.text[range.clone()].to_owned());
                    let shaped = text_system.shape_line(text, face.size, &face.runs, None);
                    let width = shaped.width() + face.pad() * 2.;
                    let (ascent, descent) = (shaped.ascent, shaped.descent.abs());
                    (Content::Text(Box::new(shaped)), width, ascent, descent)
                }
            };
            segments.push(Segment { range, face, content, width, ascent, descent, alone });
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
            let alone = row.pieces.first().is_some_and(|p| lines.segments[p.segment].alone);
            let slack = if alone { 0.5 } else { slack };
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
        if self.segments.iter().any(|s| s.alone && s.range.start == range.start) {
            (above, below) = (px(0.), px(0.));
        }
        let mut x = left;
        let mut pieces = Vec::new();
        for (i, segment) in self.segments.iter().enumerate() {
            let part = segment.range.start.max(range.start)..segment.range.end.min(range.end);
            if part.is_empty() {
                continue;
            }
            let face = &segment.face;
            let (content, width, pad) = match &segment.content {
                Content::Atom(..) => {
                    above = above.max(segment.ascent);
                    below = below.max(segment.descent);
                    (segment.content.clone(), segment.width, px(0.))
                }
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

    /// The width of all of it on one row.
    pub fn natural_width(&self) -> Pixels {
        self.segments.iter().map(|s| s.width).sum()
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

    /// The boxes around the text of `range`: one on each row it is on.
    pub fn spans(&self, range: Range<usize>) -> impl Iterator<Item = Bounds<Pixels>> + '_ {
        self.rows.iter().filter_map(move |row| {
            let part = range.start.max(row.range.start)..range.end.min(row.range.end);
            let (from, to) = (row.x_of(part.start), row.x_before(part.end));
            let top = row.top + row.baseline - self.ascent;
            (!part.is_empty()).then(|| Bounds::new(point(from, top), size(to - from, self.caret)))
        })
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
                Content::Atom(..) if x < piece.x + piece.width / 2. => piece.range.start,
                Content::Atom(..) => piece.range.end,
            };
        }
        row.range.start
    }

    /// The atoms, with `origin` as the first row's left edge.
    pub fn atoms(&self, origin: Point<Pixels>) -> impl Iterator<Item = PlacedAtom> + '_ {
        self.rows.iter().flat_map(move |row| {
            row.pieces.iter().filter_map(move |p| match p.content {
                Content::Atom(atom, _) => Some(PlacedAtom {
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
        self.paint_boxes(origin, window);
        self.paint_text(origin, window, cx);
    }

    /// Draws only the boxes, such as the one behind inline code.
    pub fn paint_boxes(&self, origin: Point<Pixels>, window: &mut Window) {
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
        }
    }

    /// Draws all but the boxes.
    pub fn paint_text(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        for row in &self.rows {
            let baseline = origin.y + row.top + row.baseline;
            for piece in &row.pieces {
                let face = &self.segments[piece.segment].face;
                let shaped = match &piece.content {
                    Content::Text(shaped) => shaped,
                    Content::Atom(_, None) => continue,
                    Content::Atom(_, Some(drawn)) => {
                        drawn.paint(origin.x + piece.x, piece.width, baseline - face.rise, window, cx);
                        continue;
                    }
                };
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
            Content::Atom(..) if offset <= self.range.start => self.x,
            Content::Atom(..) => self.x + self.width,
        }
    }
}

/// Where rows start and end. The first row has `hang` more room than the rest.
fn break_rows(text: &str, segments: &[Segment], width: Pixels, hang: Pixels) -> Vec<Range<usize>> {
    let total: Pixels = segments.iter().map(|s| s.width).sum();
    let alone: Vec<&Range<usize>> = segments.iter().filter(|s| s.alone).map(|s| &s.range).collect();
    let new_row = |s: &&Segment| matches!(s.content, Content::Atom(Atom::NewRow, _));
    let new_rows: Vec<usize> = segments.iter().filter(new_row).map(|s| s.range.end).collect();
    if text.is_empty() || alone.is_empty() && new_rows.is_empty() && total <= width + hang {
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
            Content::Atom(..) => stops.push((segment.range.start, x)),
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
    let breaks = unicode_linebreak::linebreaks(text).map(|(at, _)| at);
    // Text may go on right after display math, even with a space.
    let mut breaks: Vec<usize> = breaks.chain(alone.iter().map(|r| r.end)).collect();
    breaks.sort_unstable();
    breaks.dedup();
    for at in breaks {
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
        // Display math ends the row before it, and its own.
        let ends = alone.iter().any(|r| at == r.start || at == r.end) || new_rows.contains(&at);
        if ends && at > start && at < text.len() {
            rows.push(start..at);
            start = at;
        }
    }
    rows.push(start..text.len());
    rows
}

/// Shapes a text in one font.
fn plain(text: String, family: SharedString, size: Pixels, color: Hsla, window: &Window) -> Box<ShapedLine> {
    let run = TextRun {
        len: text.len(),
        font: font(family),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    Box::new(window.text_system().shape_line(text.into(), size, &[run], None))
}

struct Formula {
    drawn: Drawn,
    width: Pixels,
    /// With the space around it.
    ascent: Pixels,
    descent: Pixels,
}

/// Draws `math` for a line of `style`, `room` wide. TeX that is wrong shows as it was written, in
/// red, as KaTeX shows it.
fn formula(math: &Math, style: &LineStyle, room: Pixels, tools: Tools, window: &Window) -> Formula {
    let em = style.size;
    let max_width = math.display.then_some(f32::from(room));
    match tools.pictures.borrow_mut().math(&math.tex, em.into(), max_width) {
        Ok(picture) => {
            let (ascent, descent) = (px(picture.baseline), px(picture.height - picture.baseline));
            let width = px(picture.width);
            // A quarter of an em around display math.
            let room = if math.display { em * 0.25 } else { px(0.) };
            let (above, below) = rich::math_room(em.into());
            let (ascent, descent) = (ascent.max(px(above)) + room, descent.max(px(below)) + room);
            Formula { drawn: Drawn::Picture(picture), width, ascent, descent }
        }
        Err(_) => {
            let red = rgb(0xcc0000).into();
            let line = plain(math.tex.clone(), tools.theme.editor_font.clone(), em, red, window);
            let (width, ascent, descent) = (line.width(), line.ascent, line.descent.abs());
            Formula { drawn: Drawn::Text(line), width, ascent, descent }
        }
    }
}

impl Drawn {
    /// Draws it in the middle of `width` from `left`, on `baseline`.
    fn paint(&self, left: Pixels, width: Pixels, baseline: Pixels, window: &mut Window, cx: &mut App) {
        match self {
            Drawn::Picture(picture) => {
                let at = point(left + (width - px(picture.width)) / 2., baseline - px(picture.baseline));
                let bounds = Bounds::new(at, size(px(picture.width), px(picture.height)));
                let image = picture.image.clone();
                let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
            }
            Drawn::Text(line) => {
                let at = point(left + (width - line.width()) / 2., baseline - line.ascent);
                let height = line.ascent + line.descent.abs();
                let _ = line.paint(at, height, TextAlign::Left, None, window, cx);
            }
        }
    }
}

fn next_char(text: &str, at: usize) -> usize {
    text[at..].chars().next().map_or(text.len(), |c| at + c.len_utf8())
}
