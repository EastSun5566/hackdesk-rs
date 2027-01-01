//! What a line of a note looks like: HackDesk's editor theme (`hackmd-preview-theme-sections.ts`
//! and `hackmd-syntax.ts`) as Rust.
//!
//! [`LineStyle`] is the look of a whole line, from the block it is in: its text size, the space
//! around the text, what is painted behind it. [`faces`] turns the runs of a line into fonts, sizes
//! and colours.

use crate::display::{DisplayLine, Size, Style as RunStyle};
use crate::markdown::code::{LineRole, Token};
use crate::markdown::hfm::BlockKind;
use crate::markdown::{Atom, Block, LineInfo, Look};
use crate::theme::{Colors, Theme};
use gpui::{
    BorderStyle, Bounds, Edges, Font, FontStyle, FontWeight, Hsla, Pixels, Point, Rgba, TextAlign, TextRun,
    Window, fill, font, point, px, quad, size,
};
use std::hash::{Hash, Hasher};
use std::ops::Range;

/// The look of a line.
#[derive(Clone, Debug)]
pub(super) struct LineStyle {
    pub size: Pixels,
    /// A multiple of `size`, and of every other size on the line.
    pub line_height: f32,
    pub font: Font,
    pub ink: Hsla,
    /// Space between the line's box and its text.
    pub left: Pixels,
    pub right: Pixels,
    pub top: Pixels,
    pub bottom: Pixels,
    /// How far the first row starts before the others, for a list marker.
    pub hang: Pixels,
    /// A bar at the left edge.
    pub bar: Option<(Pixels, Hsla)>,
    pub fill: Option<Hsla>,
    /// Whether the fill is rounded at the top and at the bottom, where a panel starts and ends. The
    /// fill of a line that is not a panel's last reaches down to the next line, so no seam shows.
    pub rounded: (bool, bool),
    pub align: TextAlign,
    /// The number of a line of code, and where it ends.
    pub number: Option<(u64, Pixels)>,
    /// The size of inline code, in em. It is as large as the text around it in a table.
    pub code_size: f32,
}

/// The corners of code panels, containers and tables.
pub(super) const PANEL_RADIUS: Pixels = px(6.);
/// The gap between a panel and a line that touches it.
pub(super) const PANEL_GAP: Pixels = px(12.);

impl LineStyle {
    /// Body text.
    pub fn body(theme: &Theme) -> Self {
        Self {
            size: px(theme.editor_size),
            line_height: 1.6,
            font: font(theme.editor_font.clone()),
            ink: theme.colors.text_default,
            left: px(0.),
            right: px(0.),
            top: px(0.),
            bottom: px(0.),
            hang: px(0.),
            bar: None,
            fill: None,
            rounded: (false, false),
            align: TextAlign::Left,
            number: None,
            code_size: 0.88,
        }
    }

    /// The look of line `n`. `shown` is whether the line shows its source; `gutter` is how many
    /// digits the numbers of its code block have.
    pub fn new(n: usize, info: &LineInfo, shown: bool, gutter: usize, theme: &Theme) -> Self {
        let colors = &theme.colors;
        let base = px(theme.editor_size);
        let mut style = Self::body(theme);
        if info.quote_depth > 0 {
            // However deep a quote is nested, it has one bar.
            let color = info.quote_color.map_or(colors.border_bold, rgb);
            style.bar = Some((px(3.), color));
            style.left = px(15.);
            style.ink = colors.text_subtle;
        }
        match info.look {
            Look::Plain => {}
            Look::Subtle => style.ink = colors.text_subtle,
            Look::Band => (style.ink, style.fill) = (colors.text_subtle, Some(colors.background_muted)),
            Look::Embed => {
                style.ink = colors.text_subtle;
                style.fill = Some(colors.editor_container_info);
                style.bar = Some((px(2.), colors.border_bold.blend(colors.primary_default.opacity(0.55))));
                style.left = px(14.);
            }
        }
        if let Some(panel) = info.panel {
            let (start, end) = (n == panel.first as usize, n == panel.last as usize);
            style.top = if start { px(1.92) } else { px(0.) };
            style.bottom = if end { px(1.92) } else { px(0.) };
            if panel.kind == BlockKind::Alert {
                style.bar = Some((base * 0.25, colors.alert(panel.variant)));
                (style.left, style.right) = (base * 0.25 + px(16.), px(12.));
            } else {
                style.fill = Some(colors.container(panel.variant));
                style.rounded = (start, end);
                (style.left, style.right) = (px(16.), px(16.));
            }
        }
        if let Some(depth) = info.list {
            // Markers stand in a 1.2em alcove, so wrapped text lines up with the text above it.
            style.left = base * (2. + 0.6 * f32::from(depth));
            style.hang = base * 1.2;
        }
        match info.block {
            Block::Paragraph | Block::Rule => {}
            Block::Heading(level) => {
                let (scale, line_height, top) = match level {
                    1 => (1.464, 1.35, 0.24),
                    2 => (1.232, 1.4, 0.165),
                    3 => (1.1025, 1.45, 0.),
                    4 => (1., 1.6, 0.),
                    _ => (0.9, 1.6, 0.),
                };
                style.size = base * scale;
                style.line_height = line_height;
                style.top += base * top;
                style.font.weight = FontWeight::SEMIBOLD;
                style.ink = if level > 4 { colors.text_subtle } else { colors.text_default };
            }
            Block::Code | Block::Fence | Block::IndentedCode => {
                style.size = base * 0.88;
                style.font = code_font(theme);
                style.fill = Some(colors.editor_code_panel);
                (style.left, style.right) = (px(16.), px(16.));
                let indented = info.block == Block::IndentedCode;
                style.ink = if indented { colors.text_subtle } else { colors.text_default };
            }
        }
        if let Some(code) = info.code {
            style.rounded = (n == code.first as usize, n == code.last as usize);
            let size = style.size;
            match code.role {
                // Away from the cursor the fences are a slim header, with the language's name, and
                // the panel's bottom edge.
                LineRole::Header if !shown => {
                    style.font = font(theme.editor_font.clone());
                    style.size = base * 0.75;
                    style.line_height = 1.5;
                    style.top = style.size * 0.45;
                    style.align = TextAlign::Right;
                    style.ink = colors.text_subtle;
                }
                LineRole::Footer if !shown => {
                    style.size = base * 0.5;
                    style.line_height = 1.;
                    style.top = px(1.);
                    style.bottom = style.size * 0.6;
                }
                LineRole::Header => style.top = size * 0.2,
                LineRole::Footer => style.bottom = size * 0.2,
                LineRole::Content { last, number } => {
                    if last {
                        style.bottom = size * 0.2;
                    }
                    if let Some(number) = number {
                        // Source Code Pro is 0.6em wide.
                        let digits = size * 0.6 * gutter as f32;
                        style.number = Some((number, style.left + digits));
                        style.left += digits + size * 0.9;
                    }
                }
            }
        }
        style
    }

    /// Makes room for an alert's title: `own` is whether the note gives it, rather than "Note".
    pub fn make_heading(&mut self, own: bool) {
        self.top += px(1.5);
        self.bottom += if own { px(-0.7) } else { px(4.1) };
    }

    /// The fill of the line with the cursor.
    pub fn active_fill(&self, info: &LineInfo, colors: &Colors) -> Option<Hsla> {
        if info.code.is_some() {
            return self.fill.map(|panel| panel.blend(colors.primary_default.opacity(0.08)));
        }
        let alert = info.panel.is_some_and(|p| p.kind == BlockKind::Alert);
        self.fill.or((!alert).then(|| colors.background_selected.opacity(0.18)))
    }

    /// What of this look decides a line's height.
    pub fn hash_height(&self, hasher: &mut impl Hasher) {
        let sizes = [self.size, self.left, self.right, self.top, self.bottom, self.hang];
        sizes.map(|p| f32::from(p).to_bits()).hash(hasher);
        self.line_height.to_bits().hash(hasher);
    }

    /// Everything around the text, top and bottom.
    pub fn padding(&self) -> Pixels {
        self.top + self.bottom
    }

    /// The height of one row of plain text.
    pub fn row(&self) -> Pixels {
        self.size * self.line_height
    }
}

pub(super) fn rgb(color: u32) -> Hsla {
    Hsla::from(gpui::rgb(color) as Rgba)
}

pub(super) fn code_font(theme: &Theme) -> Font {
    // Code shows what was typed: `-->` stays three characters, not an arrow ligature.
    Font { features: gpui::FontFeatures::disable_ligatures(), ..font(theme.code_font.clone()) }
}

/// How a piece of text, or an atom, is drawn.
pub(super) struct Face {
    pub size: Pixels,
    /// How far above the baseline the text stands: up for superscript, down for subscript.
    pub rise: Pixels,
    /// Extra room the row needs under the text.
    pub room_below: Pixels,
    pub boxed: Option<Boxed>,
    pub runs: Vec<TextRun>,
    pub atom: Option<Atom>,
    pub atom_width: Pixels,
    /// Hidden text of a spoiler: drawn as a smudge.
    pub blurred: bool,
}

/// A box behind text.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Boxed {
    pub fill: Hsla,
    pub radius: Pixels,
    pub pad: Pixels,
    /// The border of a key cap, thicker at the bottom, and the space above and below its text.
    pub border: Option<Hsla>,
}

impl Boxed {
    pub fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let Some(border) = self.border else {
            window.paint_quad(fill(bounds, self.fill).corner_radii(self.radius));
            return;
        };
        let bounds = Bounds::from_corners(
            bounds.origin - point(px(0.), px(1.2)),
            bounds.bottom_right() + point(px(0.), px(1.8)),
        );
        let widths = Edges { top: px(1.), left: px(1.), right: px(1.), bottom: px(2.) };
        window.paint_quad(quad(bounds, self.radius, self.fill, widths, border, BorderStyle::Solid));
    }
}

impl Face {
    pub fn pad(&self) -> Pixels {
        self.boxed.as_ref().map_or(px(0.), |b| b.pad)
    }

    /// Where to draw the text: once, or for a blur many times, faintly, around its place.
    pub fn echoes(&self) -> Vec<Point<Pixels>> {
        if !self.blurred {
            return vec![Point::default()];
        }
        let turns = (0..8).map(|i| i as f32 * std::f32::consts::FRAC_PI_4);
        let ring = |r: f32| turns.clone().map(move |t| point(px(t.cos() * r), px(t.sin() * r)));
        ring(1.8).chain(ring(3.4)).chain([Point::default()]).collect()
    }

    fn joins(&self, other: &Face) -> bool {
        self.atom.is_none()
            && other.atom.is_none()
            && (self.size, self.rise, self.room_below, self.blurred)
                == (other.size, other.rise, other.room_below, other.blurred)
            && self.boxed == other.boxed
    }
}

/// A line under or through text.
pub(super) struct Decoration {
    pub range: Range<usize>,
    color: Hsla,
    /// From the baseline down to the line's top.
    offset: Pixels,
    thickness: Pixels,
    dotted: bool,
}

impl Decoration {
    pub fn paint(&self, start: Point<Pixels>, width: Pixels, window: &mut Window) {
        let start = start + point(px(0.), self.offset);
        let step = if self.dotted { self.thickness * 2. } else { width };
        let dash = if self.dotted { self.thickness } else { width };
        let mut x = px(0.);
        while x < width {
            let bounds = Bounds::new(start + point(x, px(0.)), size(dash.min(width - x), self.thickness));
            window.paint_quad(fill(bounds, self.color));
            x += step.max(px(1.));
        }
    }
}

/// The colour of a token of code, and whether it is slanted.
pub(super) fn token_ink(token: Token, colors: &Colors) -> (Hsla, bool) {
    let ink = match token {
        Token::Keyword => colors.code_keyword,
        Token::String => colors.code_string,
        Token::Number => colors.code_number,
        Token::Comment => return (colors.code_comment, true),
        Token::Type => colors.code_type,
        Token::Function => colors.code_function,
        Token::Property => colors.code_property,
        Token::Regexp => colors.code_regexp,
        Token::Escape => colors.code_escape,
        Token::Operator => colors.code_operator,
        Token::Variable => colors.code_variable,
        Token::Invalid => colors.code_invalid,
    };
    (ink, false)
}

/// The colour of a part of a line, whatever its style: that of code, and of text that AI changed.
#[derive(Clone, Debug)]
pub(super) struct Ink {
    /// In the drawn text.
    pub range: Range<usize>,
    pub color: Hsla,
    pub slanted: bool,
    /// Struck through.
    pub struck: bool,
}

/// The faces of a line's runs, joined where one shape can hold them, and the lines under and
/// through them.
pub(super) fn faces(
    display: &DisplayLine,
    line: &LineStyle,
    marked: Option<Range<usize>>,
    inks: &[Ink],
    theme: &Theme,
) -> (Vec<(usize, Face)>, Vec<Decoration>) {
    let mut faces: Vec<(usize, Face)> = Vec::new();
    let mut decorations: Vec<Decoration> = Vec::new();
    let mut at = 0;
    for &(len, style) in &display.runs {
        let range = at..at + len;
        at += len;
        // Cut where the colour changes.
        let mut cuts = vec![range.start, range.end];
        let ends = inks.iter().flat_map(|ink| [ink.range.start, ink.range.end]);
        cuts.extend(ends.filter(|c| range.start < *c && *c < range.end));
        cuts.sort_unstable();
        cuts.dedup();
        for pair in cuts.windows(2) {
            let ink = inks.iter().find(|ink| ink.range.start <= pair[0] && pair[1] <= ink.range.end);
            let face = face(style, pair[1] - pair[0], ink, line, theme);
            match faces.last_mut() {
                Some((len, last)) if last.joins(&face) => {
                    *len += pair[1] - pair[0];
                    last.runs.extend(face.runs);
                }
                _ => faces.push((pair[1] - pair[0], face)),
            }
        }
        decorate(style, range, line, theme, &mut decorations);
    }
    for Ink { range, color, .. } in inks.iter().filter(|ink| ink.struck) {
        let (offset, thickness) = (line.size * STRIKE, (line.size * 0.08).max(px(1.)));
        decorations.push(Decoration {
            range: range.clone(),
            color: *color,
            offset,
            thickness,
            dotted: false,
        });
    }
    if let Some(range) = marked {
        let color = theme.colors.text_default;
        decorations.push(Decoration { range, color, offset: px(2.), thickness: px(1.), dotted: false });
    }
    (faces, decorations)
}

/// How far below the baseline a line through text is, in em.
const STRIKE: f32 = -0.37;

fn decorate(
    style: RunStyle,
    range: Range<usize>,
    line: &LineStyle,
    theme: &Theme,
    decorations: &mut Vec<Decoration>,
) {
    let colors = &theme.colors;
    let mut add = |color: Hsla, em: f32, thickness: f32, dotted: bool| {
        let same = |d: &Decoration| {
            d.range.end == range.start && d.color == color && d.offset == line.size * em && d.dotted == dotted
        };
        match decorations.last_mut() {
            Some(last) if same(last) => last.range.end = range.end,
            _ => decorations.push(Decoration {
                range: range.clone(),
                color,
                offset: line.size * em,
                thickness: (line.size * thickness).max(px(1.)),
                dotted,
            }),
        }
    };
    if style.link {
        add(colors.link_text_default.opacity(0.7), 0.15, 0.08, false);
    }
    if style.insert {
        add(colors.success_default, 0.15, 0.08, false);
    }
    if style.underline {
        add(line.ink, 0.15, 0.08, false);
    }
    if style.math {
        add(colors.primary_default.opacity(0.32), 0.16, 0.08, false);
    }
    if style.abbr {
        add(line.ink, 0.15, 0.08, true);
    }
    if style.strikethrough {
        add(colors.text_subtle, STRIKE, 0.08, false);
    }
}

fn face(style: RunStyle, len: usize, ink: Option<&Ink>, line: &LineStyle, theme: &Theme) -> Face {
    let colors = &theme.colors;
    let em = line.size;
    let mut face = Face {
        size: em,
        rise: px(0.),
        room_below: px(0.),
        boxed: None,
        runs: Vec::new(),
        atom: style.atom,
        atom_width: px(0.),
        blurred: style.spoiler,
    };
    if let Some(atom) = style.atom {
        face.atom_width = atom_width(atom, em);
        return face;
    }

    let mut font = if style.code || style.kbd { code_font(theme) } else { line.font.clone() };
    if style.semibold {
        font.weight = FontWeight::SEMIBOLD;
    }
    if style.strong || style.alert.is_some() {
        font.weight = FontWeight::BOLD;
    }
    if style.emphasis || ink.is_some_and(|ink| ink.slanted) {
        font.style = FontStyle::Italic;
    }

    let boxed =
        |fill: Hsla, radius: f32, pad: Pixels| Some(Boxed { fill, radius: px(radius), pad, border: None });
    match style.size {
        Size::Normal => {}
        Size::Small => face.size = em * 0.85,
        Size::Sub => (face.size, face.rise) = (em * 0.82, em * -0.2),
        Size::Super => (face.size, face.rise) = (em * 0.82, em * 0.34),
    }
    if style.alert.is_some() {
        face.size = em * 0.92;
    }
    if style.kbd {
        face.size = em * 0.8;
        face.rise = em * 0.06;
        face.boxed = boxed(colors.background_muted, 4., em * 0.28 + px(1.));
        if let Some(b) = &mut face.boxed {
            b.border = Some(colors.border_default);
        }
    } else if style.spoiler {
        face.boxed = boxed(colors.background_muted, 3., px(0.));
    } else if let Some(color) = style.background {
        face.boxed = boxed(rgb(color), 0., px(0.));
    } else if style.highlight {
        face.boxed = boxed(colors.mark(), 3., px(0.));
    } else if style.code {
        face.size = em * line.code_size;
        face.boxed = if style.muted {
            boxed(colors.background_muted.opacity(0.7), 3., px(0.))
        } else {
            boxed(colors.primary_soft, 4., face.size * 0.2)
        };
    }

    let color = if let Some(ink) = ink {
        ink.color
    } else if let Some(color) = style.color.filter(|_| !style.syntax) {
        rgb(color)
    } else if let Some(variant) = style.alert {
        colors.alert(variant)
    } else if style.link {
        colors.link_text_default
    } else if let Some(token) = style.token {
        token_ink(token, colors).0
    } else if style.syntax || style.muted {
        colors.text_subtle
    } else if style.accent || style.math || style.code {
        colors.primary_default
    } else if style.spoiler {
        colors.text_default.opacity(0.06)
    } else if style.strong || style.emphasis || style.kbd || style.highlight {
        colors.text_default
    } else {
        line.ink
    };
    face.runs.push(TextRun {
        len,
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    });
    face
}

/// The width of an atom in text of size `em`, with the space around it.
fn atom_width(atom: Atom, em: Pixels) -> Pixels {
    match atom {
        // 0.9em for the marker and 0.3em after it.
        Atom::Bullet(_) | Atom::Number { .. } | Atom::Checkbox(_) => em * 1.2,
        Atom::OpenLink(_) => em * 0.95 * (0.24 + 1.35),
        Atom::AlertIcon(_) => em * 0.92 * 0.78 * 1.15 + px(8.8),
        Atom::Disclosure { .. } => em * 1.1,
        Atom::Summary => em,
        Atom::LineBreak => em * 0.85 * 1.3,
        Atom::TagIcon(_) => em * 0.85 * 1.3,
        // As wide as what `inline` draws for them.
        Atom::Math(_) | Atom::Icon(_) => px(0.),
        Atom::NewRow => px(0.),
    }
}
