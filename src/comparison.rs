//! Shows what changed between two texts: the changed lines with the ones around them, in one column or
//! side by side, or the plain text to copy.
//!
//! [`crate::document::comparison`] finds the changes; this draws them.

use crate::document::comparison::{Hunk, Line, LineKind, from_patch, from_texts, too_large};
use crate::markdown::source::{Mark, marks};
use crate::theme::{ActiveTheme, Theme};
use crate::ui::{self, ButtonKind};
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Div, EventEmitter, FontStyle, FontWeight,
    HighlightStyle, Hsla, IntoElement, Pixels, Render, SharedString, StyledText, TextLayout, UnderlineStyle,
    Window, canvas, combine_highlights, div, fill, point, prelude::*, px, size,
};
use std::ops::Range;

/// How wide the view must be to offer two columns.
const WIDE: f32 = 720.;
/// How much of a long text shows as plain text.
const PREVIEW_BYTES: usize = 64_000;
const PREVIEW_LINES: usize = 500;

/// What to compare.
pub enum Input {
    /// A unified patch.
    Patch(String),
    Texts {
        before: String,
        after: String,
    },
}

/// Says that a text was copied.
pub struct Copied;

pub struct Comparison {
    input: Input,
    /// What the two sides are called.
    before: SharedString,
    after: SharedString,
    /// The changes. `None` if they cannot be shown.
    hunks: Option<Vec<Hunk>>,
    too_large: bool,
    plain: bool,
    split: bool,
    width: f32,
}

impl EventEmitter<Copied> for Comparison {}

impl Comparison {
    pub fn new(input: Input, before: impl Into<SharedString>, after: impl Into<SharedString>) -> Self {
        let too_large = match &input {
            Input::Patch(patch) => too_large(&[patch]),
            Input::Texts { before, after } => too_large(&[before, after]),
        };
        let hunks = match &input {
            _ if too_large => None,
            Input::Patch(patch) => from_patch(patch),
            Input::Texts { before, after } => Some(from_texts(before, after)),
        };
        let (before, after) = (before.into(), after.into());
        Self { input, before, after, hunks, too_large, plain: false, split: false, width: 0. }
    }

    /// Tells how wide it is shown, which decides whether two columns fit.
    pub fn set_width(&mut self, width: f32) {
        self.width = width;
    }

    fn render_plain(&self, why: Option<&'static str>, cx: &mut Context<Self>) -> AnyElement {
        let sections = match &self.input {
            Input::Patch(patch) => vec![("Original patch".into(), "Copy full text".into(), patch)],
            Input::Texts { before, after } => vec![
                (self.before.clone(), format!("Copy {}", self.before), before),
                (self.after.clone(), format!("Copy {}", self.after), after),
            ],
        };
        let sections = sections.into_iter().enumerate().map(|(i, (heading, copy, text))| {
            let preview = preview(text);
            let limited = (preview.len() < text.len()).then(|| {
                let says = "Text preview is limited. Copy full text to read everything.";
                ui::subtle(says, cx).text_size(cx.theme().xs()).line_height(px(16.))
            });
            let text = text.clone();
            let copy = ui::small_button(("copy-text", i), None, copy, 28., ButtonKind::Default, cx)
                .tab_index(0)
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    cx.emit(Copied);
                }));
            div()
                .child(div().mb(px(4.)).font_weight(FontWeight::MEDIUM).child(heading))
                .child(div().flex().mb(px(8.)).child(copy))
                .child(text_box(preview, 16., cx))
                .children(limited)
        });
        let sections: Vec<_> = sections.collect();
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .children(why.map(|why| ui::subtle(why, cx)))
            .children(sections)
            .into_any_element()
    }

    fn render_changes(&self, hunks: &[Hunk], cx: &mut Context<Self>) -> AnyElement {
        let changed = |hunk: &Hunk| hunk.lines.iter().any(|line| line.kind != LineKind::Same);
        if !hunks.iter().any(changed) {
            return ui::subtle("No changes.", cx).py(px(24.)).text_center().into_any_element();
        }
        let colors = cx.colors().clone();
        let wide = self.width >= WIDE;
        let toggle = wide.then(|| {
            let toggle = ui::small_button("split-view", None, "Split view", 28., ButtonKind::Default, cx)
                .tab_index(0)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.split = !this.split;
                    cx.notify();
                }));
            div().flex().mb(px(8.)).child(toggle)
        });
        let split = wide && self.split;
        let highest = hunks.iter().flat_map(|hunk| &hunk.lines).map(|line| line.number.max(line.old_number));
        let digits = highest.max().unwrap_or(1).to_string().len();
        let hunks = hunks.iter().map(|hunk| {
            let space = (hunk.skipped > 0).then(|| separator(hunk.skipped, split, cx));
            let rows: Vec<AnyElement> = match split {
                true => pairs(&hunk.lines)
                    .into_iter()
                    .map(|(old, new)| {
                        let side = |line: Option<&Line>, old| {
                            let line = match line {
                                Some(line) => {
                                    let number = if old { line.old_number } else { line.number };
                                    render_line(line, number, digits, cx)
                                }
                                // Only its column of numbers shows, in dark mode.
                                None => div().w(number_width(digits, cx)).bg(gpui::white().opacity(0.03)),
                            };
                            div().flex_1().min_w_0().flex().child(line)
                        };
                        div()
                            .flex()
                            .gap(px(2.))
                            .child(side(old, true))
                            .child(side(new, false))
                            .into_any_element()
                    })
                    .collect(),
                false => hunk
                    .lines
                    .iter()
                    .flat_map(|line| {
                        let end = line.unfinished.then(|| line_end(line.kind, digits, cx));
                        std::iter::once(render_line(line, line.number, digits, cx)).chain(end)
                    })
                    .map(IntoElement::into_any_element)
                    .collect(),
            };
            div().children(space).children(rows).children(line_ends(&hunk.lines, split, digits, cx))
        });
        let hunks: Vec<_> = hunks.collect();
        let first_is_line = self.hunks.as_ref().and_then(|h| h.first()).is_some_and(|h| h.skipped == 0);
        let font = cx.theme();
        let changes = div()
            .pb(px(8.))
            .when(first_is_line, |d| d.pt(px(8.)))
            .border_1()
            .border_color(colors.border_default)
            .rounded(px(Theme::RADIUS))
            .bg(colors.background_default)
            .overflow_hidden()
            .font_family(font.editor_font.clone())
            .text_size(px(font.editor_size))
            .line_height(px(font.editor_size * 1.5))
            .children(hunks);
        div().children(toggle).child(changes).into_any_element()
    }
}

impl Render for Comparison {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let plain = self.plain || self.hunks.is_none();
        let toggle = self.hunks.is_some().then(|| {
            let says = if self.plain { "Show changes" } else { "Plain text" };
            ui::small_button("plain-text", None, says, 28., ButtonKind::Ghost, cx).tab_index(0).on_click(
                cx.listener(|this, _, _, cx| {
                    this.plain = !this.plain;
                    cx.notify();
                }),
            )
        });
        let why = match (&self.hunks, self.too_large) {
            (Some(_), _) => None,
            (_, true) => {
                Some("This comparison exceeds 5,000 lines or 1 MiB. Showing a limited text preview.")
            }
            _ => Some("Could not render this comparison. The original text is available below."),
        };
        let legend = format!("{} → {} · − Removed / + Added", self.before, self.after);
        let head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .text_size(cx.theme().xs())
            .line_height(px(16.))
            .text_color(cx.colors().text_subtle)
            .child(legend)
            .children(toggle);
        let body = match &self.hunks {
            Some(hunks) if !plain => self.render_changes(hunks, cx),
            _ => self.render_plain(why, cx),
        };
        div().flex().flex_col().gap(px(12.)).child(head).child(body)
    }
}

/// Text in a box, as wide as fits, in the font of code. Lines are `line_height` pixels high.
pub fn text_box(text: impl Into<SharedString>, line_height: f32, cx: &App) -> Div {
    let text: SharedString = text.into();
    // A newline at the end starts no line.
    let text = text.strip_suffix('\n').map_or_else(|| text.clone(), |text| text.to_owned().into());
    div()
        .p(px(12.))
        .border_1()
        .border_color(cx.colors().border_default)
        .rounded(px(Theme::RADIUS))
        .font_family(cx.theme().code_font.clone())
        .text_size(cx.theme().xs())
        .line_height(px(line_height))
        .child(text)
}

/// The beginning of a text.
fn preview(text: &str) -> SharedString {
    let start = &text[..text.floor_char_boundary(PREVIEW_BYTES)];
    let end = start.match_indices('\n').nth(PREVIEW_LINES - 1).map_or(start.len(), |(i, _)| i);
    start[..end].to_owned().into()
}

/// The lines side by side: a removed line beside the added one that takes its place.
fn pairs(lines: &[Line]) -> Vec<(Option<&Line>, Option<&Line>)> {
    let mut pairs = Vec::new();
    let mut rest = lines;
    while let Some(first) = rest.first() {
        if first.kind == LineKind::Same {
            pairs.push((Some(first), Some(first)));
            rest = &rest[1..];
            continue;
        }
        let of = |lines: &[Line], kind| lines.iter().take_while(|line| line.kind == kind).count();
        let removed = of(rest, LineKind::Removed);
        let added = of(&rest[removed..], LineKind::Added);
        let (old, new) = (&rest[..removed], &rest[removed..removed + added]);
        pairs.extend((0..removed.max(added)).map(|i| (old.get(i), new.get(i))));
        rest = &rest[removed + added..];
    }
    pairs
}

/// Says how many unchanged lines are left out.
fn separator(count: usize, split: bool, cx: &App) -> Div {
    let says = format!("{count} unmodified {}", if count == 1 { "line" } else { "lines" });
    let bar = || div().flex_1().h(px(32.)).flex().items_center().bg(cx.colors().background_muted);
    let text = ui::subtle(says, cx).pl(px(9.));
    let radius = px(Theme::RADIUS);
    let bars = match split {
        true => {
            div().flex().gap(px(2.)).child(bar().rounded_l(radius).child(text)).child(bar().rounded_r(radius))
        }
        false => div().flex().child(bar().rounded(radius).child(text)),
    };
    bars.m(px(8.))
}

/// How wide the column of line numbers is: the numbers, with two digits' space before and one after.
fn number_width(digits: usize, cx: &App) -> Pixels {
    px(cx.theme().editor_size * 0.633 * (digits + 3) as f32)
}

/// The sign, ink and fill of a line.
fn look(kind: LineKind, cx: &App) -> (&'static str, Hsla, Hsla) {
    let colors = cx.colors();
    match kind {
        LineKind::Same => (" ", colors.text_subtle, gpui::transparent_black()),
        LineKind::Removed => ("-", colors.destructive_default, colors.destructive_soft),
        LineKind::Added => ("+", colors.success_default, colors.success_soft),
    }
}

/// Says that a line is the end of its text and has no newline.
fn line_end(kind: LineKind, digits: usize, cx: &App) -> Div {
    let (sign, ink, soft) = look(kind, cx);
    let sign = div().flex_none().w(px(cx.theme().editor_size * 0.633)).text_color(ink).child(sign);
    let says = div().opacity(0.6).child("No newline at end of file");
    div()
        .w_full()
        .flex()
        .gap(px(2.))
        .child(div().flex_none().w(number_width(digits, cx)).bg(soft.opacity(0.15)))
        .child(div().flex_1().min_w_0().flex().bg(soft.opacity(0.2)).child(sign).child(says))
}

/// The [`line_end`]s after the lines in two columns. In one column each follows its own line.
fn line_ends(lines: &[Line], split: bool, digits: usize, cx: &App) -> Option<Div> {
    let end = |other| lines.iter().find(|line| line.unfinished && line.kind != other);
    let (old, new) = (end(LineKind::Added), end(LineKind::Removed));
    let side = |line: Option<&Line>| {
        let end = line.map(|line| line_end(line.kind, digits, cx));
        div().flex_1().min_w_0().flex().children(end)
    };
    (split && (old.is_some() || new.is_some()))
        .then(|| div().flex().gap(px(2.)).child(side(old)).child(side(new)))
}

/// A line with its number and what happened to it.
fn render_line(line: &Line, number: usize, digits: usize, cx: &App) -> Div {
    let size = cx.theme().editor_size;
    let (sign, ink, soft) = look(line.kind, cx);
    let number = div()
        .flex_none()
        .w(number_width(digits, cx))
        .pr(px(size * 0.633))
        .text_right()
        .text_color(ink)
        .bg(soft.opacity(0.15))
        .child(number.to_string());
    let sign = div().flex_none().w(px(size * 1.266)).text_color(ink).child(sign);
    let text = div().flex_1().min_w_0().child(line_text(line, soft, cx));
    div()
        .w_full()
        .flex()
        .gap(px(2.))
        .child(number)
        .child(div().flex_1().min_w_0().flex().bg(soft.opacity(0.2)).child(sign).child(text))
}

/// The text of a line: coloured as Markdown, with the changed words in rounded boxes.
fn line_text(line: &Line, soft: Hsla, cx: &App) -> Div {
    if line.text.is_empty() {
        return div().child(" ");
    }
    let colors = cx.colors();
    let style = |mark| match mark {
        Mark::Bold => HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() },
        Mark::Italic => HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() },
        Mark::Code => HighlightStyle { color: Some(colors.code_string), ..Default::default() },
        Mark::LinkText => HighlightStyle { color: Some(colors.code_keyword), ..Default::default() },
        Mark::Url => {
            let underline = UnderlineStyle { thickness: px(1.), ..Default::default() };
            HighlightStyle { underline: Some(underline), ..Default::default() }
        }
    };
    let styles: Vec<_> = marks(&line.text).into_iter().map(|(range, mark)| (range, style(mark))).collect();
    let text = StyledText::new(line.text.clone()).with_highlights(combine_highlights(styles, []));
    let (layout, words, shown) = (text.layout().clone(), line.words.clone(), line.text.clone());
    // Drawn before the text, once the text knows its place.
    let boxes = canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            for word in &words {
                for bounds in word_bounds(&layout, &shown, word) {
                    window.paint_quad(fill(bounds, soft).corner_radii(px(3.)));
                }
            }
        },
    );
    div().relative().child(boxes.absolute().size_full()).child(text)
}

/// Where a stretch of a laid out text is: a box on each line it is on.
fn word_bounds(layout: &TextLayout, text: &str, range: &Range<usize>) -> Vec<Bounds<Pixels>> {
    let height = layout.line_height();
    let mut boxes: Vec<Bounds<Pixels>> = Vec::new();
    let chars =
        text[range.clone()].char_indices().map(|(i, c)| (range.start + i, range.start + i + c.len_utf8()));
    for (start, end) in chars {
        let (Some(from), Some(to)) = (layout.position_for_index(start), layout.position_for_index(end))
        else {
            continue;
        };
        // The character after the last one of a row is on the next row.
        let to = if to.y == from.y { to.x } else { from.x };
        let top = from.y + height * 0.1;
        match boxes.last_mut() {
            Some(last) if last.origin.y == top => last.size.width = to - last.origin.x,
            _ => boxes.push(Bounds::new(point(from.x, top), size(to - from.x, height * 0.8))),
        }
    }
    boxes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_removed_line_stands_beside_the_one_that_takes_its_place() {
        let hunks = from_texts("a\nb\nc\nd\n", "a\nB\nC\nC2\nd\n");
        let shown: Vec<_> = pairs(&hunks[0].lines)
            .into_iter()
            .map(|(old, new)| (old.map_or("", |l| &l.text), new.map_or("", |l| &l.text)))
            .collect();
        assert_eq!(shown, [("a", "a"), ("b", "B"), ("c", "C"), ("", "C2"), ("d", "d")]);
    }

    #[test]
    fn the_beginning_of_a_long_text_shows() {
        assert_eq!(preview("a\nb"), "a\nb");
        assert_eq!(preview(&"line\n".repeat(600)).lines().count(), PREVIEW_LINES);
        assert_eq!(preview(&"é".repeat(40_000)).len(), PREVIEW_BYTES);
    }
}
