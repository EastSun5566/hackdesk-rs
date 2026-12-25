//! The cards under `{%hackmd … %}` and `{%preview … %}` lines, which name the note such a line
//! shows. Ported from HackDesk's `embed-cards.ts`. The line itself stays as it is typed.
//!
//! What a card says of its note comes from the app, through a [`CardSource`]. It is asked once for
//! each target, when a card comes into view.

use super::inline::{Lines, Tools};
use super::style::LineStyle;
use crate::display::{DisplayLine, Style};
use crate::markdown::{Block, LineInfo};
use crate::search::LinkKind;
use crate::search::links::{EmbedLine, parse_embed_line};
use crate::theme::Theme;
use gpui::{
    App, BorderStyle, Bounds, Corners, FontWeight, Pixels, Point, TruncateFrom, Window, font, point, px,
    quad, size,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

/// The space above and below a card.
pub(super) const GAP: Pixels = px(6.);
/// Its border and the space inside it.
const PAD: Point<Pixels> = point(px(13.), px(9.));
/// Between its rows, and between its text and the button.
const ROW_GAP: Pixels = px(2.);
const COLUMN_GAP: Pixels = px(12.);
/// What the browser gives the row of the snippet when there is none.
const NO_SNIPPET: Pixels = px(1.8);

/// What a card is for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Embed {
    pub kind: LinkKind,
    /// A name like `@owner/permalink`, or an address.
    pub target: String,
}

impl Embed {
    fn parse(line: &str) -> Option<Self> {
        Some(match parse_embed_line(line)? {
            EmbedLine::Embed { raw, .. } => Self { kind: LinkKind::Embed, target: raw },
            EmbedLine::Preview { url } => Self { kind: LinkKind::Url, target: url },
        })
    }
}

/// What the app knows of the note a card is for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NoteCard {
    pub title: String,
    pub snippet: Option<String>,
}

/// Looks up the note of a card: `Some(None)` if the app knows no such note, and `None` if it cannot
/// tell yet.
pub type CardSource = Rc<dyn Fn(&Embed, &App) -> Option<Option<NoteCard>>>;

/// The embeds of one note.
#[derive(Default)]
pub(super) struct Cards {
    pub source: Option<CardSource>,
    /// Each embed, by the number of its line, in order.
    embeds: Vec<(usize, Embed)>,
    known: HashMap<Embed, Option<NoteCard>>,
    /// Those that came into view and are not looked up yet.
    wanted: RefCell<Vec<Embed>>,
}

impl Cards {
    /// Finds the embeds in a text. Code and front matter have none.
    pub fn find(&mut self, text: &str, lines: &[Range<usize>], infos: &[LineInfo]) {
        let in_code = |info: &LineInfo| info.code.is_some() || info.block == Block::IndentedCode;
        self.embeds.clear();
        for (n, (range, info)) in lines.iter().zip(infos).enumerate() {
            let line = &text[range.clone()];
            if line.contains("{%") && !in_code(info) {
                self.embeds.extend(Embed::parse(line).map(|embed| (n, embed)));
            }
        }
    }

    fn on_line(&self, n: usize) -> Option<&Embed> {
        let index = self.embeds.binary_search_by_key(&n, |(line, _)| *line).ok()?;
        Some(&self.embeds[index].1)
    }

    /// Looks up the embeds that came into view. Returns whether anything was found out.
    pub fn read_wanted(&mut self, cx: &App) -> bool {
        let Some(source) = self.source.clone() else { return false };
        let before = self.known.len();
        for embed in std::mem::take(self.wanted.get_mut()) {
            if !self.known.contains_key(&embed)
                && let Some(found) = source(&embed, cx)
            {
                self.known.insert(embed, found);
            }
        }
        self.known.len() > before
    }
}

/// A card as it is laid out.
pub(super) struct Card {
    pub embed: Embed,
    pub bounds: Bounds<Pixels>,
    /// Nothing while out of view.
    shaped: Option<Shaped>,
}

struct Shaped {
    texts: Vec<(Lines, Point<Pixels>)>,
    button: Bounds<Pixels>,
}

impl Card {
    /// The card of line `n`, if it has one, under `at`.
    pub fn new(
        n: usize,
        cards: &Cards,
        at: Point<Pixels>,
        width: Pixels,
        visible: &Range<Pixels>,
        tools: Tools,
        window: &mut Window,
    ) -> Option<Self> {
        let embed = cards.on_line(n)?.clone();
        let theme = tools.theme;
        let known = cards.known.get(&embed);
        let note = known.cloned().flatten().unwrap_or_default();
        let title = if note.title.is_empty() { embed.target.clone() } else { note.title };
        let snippet = note.snippet.unwrap_or_default();
        let snippet = snippet.split_whitespace().collect::<Vec<_>>().join(" ");

        let style = |size: f32, weight, ink| LineStyle {
            size: px(size),
            font: gpui::Font { weight, ..font(theme.ui_font.clone()) },
            ink,
            ..LineStyle::body(theme)
        };
        let colors = &theme.colors;
        let small = style(11., FontWeight::NORMAL, colors.text_subtle);
        let strong = style(theme.editor_size, FontWeight::SEMIBOLD, colors.text_default);
        let quiet = style(12., FontWeight::NORMAL, colors.text_subtle);
        let last = if snippet.is_empty() { NO_SNIPPET } else { quiet.row() };
        let height = small.row() + strong.row() + last + ROW_GAP * 2. + PAD.y * 2.;
        let bounds = Bounds::new(at + point(px(0.), GAP), size(width, height));
        if bounds.bottom() < visible.start || bounds.top() > visible.end {
            return Some(Self { embed, bounds, shaped: None });
        }
        if known.is_none() {
            cards.wanted.borrow_mut().push(embed.clone());
        }

        let mut shape = |text: &str, style: &LineStyle, room: Pixels| {
            let mut wrapper = window.text_system().line_wrapper(style.font.clone(), style.size);
            let (text, _) = wrapper.truncate_line(text.to_owned().into(), room, "…", &[], TruncateFrom::End);
            drop(wrapper);
            let runs = vec![(text.len(), Style::default())];
            let line = DisplayLine { text: text.to_string(), runs, ..Default::default() };
            Lines::new(&line, style, px(1e6), None, &[], tools, window)
        };
        let open_style = style(12., FontWeight::NORMAL, colors.text_default);
        let open = shape("Open", &open_style, px(1e6));
        let button = size(open.natural_width() + px(22.), open.height + px(6.));
        let corner = point(bounds.right() - PAD.x - button.width, bounds.center().y - button.height / 2.);
        let button = Bounds::new(corner, button);
        let room = (button.left() - COLUMN_GAP - bounds.left() - PAD.x).max(px(1.));

        let label = if embed.kind == LinkKind::Embed { "Embedded note" } else { "Link preview" };
        let mut place = bounds.origin + PAD;
        let mut texts = Vec::new();
        for (text, style) in [(label, &small), (&title, &strong), (&snippet, &quiet)] {
            if !text.is_empty() {
                texts.push((shape(text, style, room), place));
                place.y += style.row() + ROW_GAP;
            }
        }
        texts.push((open, button.origin + point(px(11.), px(3.))));
        Some(Self { embed, bounds, shaped: Some(Shaped { texts, button }) })
    }

    pub fn button(&self) -> Option<Bounds<Pixels>> {
        Some(self.shaped.as_ref()?.button)
    }

    pub fn on_button(&self, p: Point<Pixels>) -> bool {
        self.button().is_some_and(|button| button.contains(&p))
    }

    pub fn paint(&self, theme: &Theme, window: &mut Window, cx: &mut App) {
        let Some(shaped) = &self.shaped else { return };
        let colors = &theme.colors;
        let pointer = window.mouse_position();
        let mut frame = |bounds, radius, fill| {
            let border = colors.border_default;
            window.paint_quad(quad(bounds, Corners::all(radius), fill, px(1.), border, BorderStyle::Solid));
        };
        frame(self.bounds, px(6.), colors.background_muted);
        let hovered = shaped.button.contains(&pointer);
        let fill = if hovered { colors.background_selected } else { colors.background_default };
        frame(shaped.button, shaped.button.size.height / 2., fill);
        for (line, at) in &shaped.texts {
            line.paint(*at, window, cx);
        }
    }
}
