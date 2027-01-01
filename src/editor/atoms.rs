//! Drawing the things in a line that are not text: bullets, numbers, checkboxes, the arrow after a
//! link, the icons of alerts and tags.
//!
//! An atom's place comes from [`super::inline`]. Its size and distance from the baseline are what
//! HackDesk's CSS gives it, in ems of the line's text size.

use super::inline::PlacedAtom;
use super::style::LineStyle;
use crate::assets::Icon;
use crate::markdown::Atom;
use crate::markdown::hfm::TagName;
use crate::markdown::lists::BulletStyle;
use crate::theme::{Colors, Theme};
use gpui::{
    App, BorderStyle, Bounds, Font, FontWeight, Hsla, Pixels, SharedString, TextAlign, TextRun,
    TransformationMatrix, Window, fill, font, point, px, quad, rgb, size, transparent_black,
};

const PERSON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#000" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="5" r="3"/><path d="M2.5 14.5c.6-3 2.8-4.5 5.5-4.5s4.9 1.5 5.5 4.5"/></svg>"##;
const CLOCK: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#000" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="6.5"/><path d="M8 4.5V8l2.5 1.5"/></svg>"##;

/// Whether a click on the atom does something, besides placing the cursor.
pub(super) fn clickable(atom: Atom) -> bool {
    matches!(atom, Atom::Checkbox(_) | Atom::OpenLink(_))
}

/// Draws `placed`, in a line that looks like `line`. `hovered` is whether the pointer is over it.
pub(super) fn paint(
    placed: &PlacedAtom,
    line: &LineStyle,
    hovered: bool,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) {
    let colors = &theme.colors;
    let em = line.size;
    let left = placed.bounds.left();
    let baseline = placed.baseline;
    let square =
        |x: Pixels, bottom: Pixels, side: Pixels| Bounds::new(point(x, bottom - side), size(side, side));
    match placed.atom {
        Atom::Bullet(style) => {
            let (side, radius) = match style {
                BulletStyle::Square => (em * 0.32, px(1.)),
                _ => (em * 0.36, em * 0.18),
            };
            // In the middle of its 0.9em box, raised by 0.16em. HackDesk's box inherits the line's
            // hanging indent of 1.2em, which moves what is centred in it half as far to the left.
            let bounds = square(left + (em * 0.9 - side) / 2. - em * 0.6, baseline - em * 0.16, side);
            let ink = colors.text_subtle;
            window.paint_quad(match style {
                BulletStyle::Circle => {
                    let width = (em * 0.075).max(px(1.));
                    quad(bounds, radius, transparent_black(), width, ink, BorderStyle::Solid)
                }
                _ => fill(bounds, ink).corner_radii(radius),
            });
        }
        Atom::Number { value, delimiter } => {
            let text = format!("{value}{delimiter}");
            let right = left + em * 0.9;
            text_at(
                text,
                &line.font,
                em,
                colors.text_subtle,
                TextAlign::Right,
                (right, baseline),
                window,
                cx,
            );
        }
        Atom::Checkbox(checked) => {
            paint_checkbox(square(left, baseline + em * 0.15, em * 0.9), checked, colors, window, cx);
        }
        Atom::OpenLink(_) => {
            let em = em * 0.95;
            let side = em * 1.35;
            // The arrow's own baseline, a third below the middle of its box, sits on the line's.
            let bounds = square(left + em * 0.24, baseline + side / 2. - em * 0.38, side);
            let ink = if hovered {
                let tint = colors.link_text_default.opacity(0.1);
                window.paint_quad(fill(bounds, tint).corner_radii(px(3.)));
                colors.link_text_default
            } else {
                colors.icon_subtle.opacity(0.72)
            };
            let at = (bounds.center().x, baseline);
            text_at("↗".into(), &font(theme.editor_font.clone()), em, ink, TextAlign::Center, at, window, cx);
        }
        Atom::AlertIcon(variant) => {
            let ink = colors.alert(variant);
            // An "i" or "!" in a circle, before a title of 0.92em.
            let em = em * 0.92 * 0.78;
            let side = em * 1.15;
            let middle = baseline - line.size * 0.92 * 0.36;
            let bounds = square(left, middle + side / 2., side);
            window.paint_quad(quad(bounds, side / 2., transparent_black(), px(1.5), ink, BorderStyle::Solid));
            let letter = if matches!(variant, "note" | "tip") { "i" } else { "!" };
            let bold = Font { weight: FontWeight::EXTRA_BOLD, ..font(theme.editor_font.clone()) };
            let at = (bounds.center().x, middle + em * 0.36);
            text_at(letter.into(), &bold, em, ink, TextAlign::Center, at, window, cx);
        }
        Atom::Disclosure { .. } | Atom::Summary => {
            let mark = if placed.atom == (Atom::Disclosure { open: true }) { "▾" } else { "▸" };
            let ink = colors.text_subtle;
            text_at(mark.into(), &line.font, em, ink, TextAlign::Left, (left, baseline), window, cx);
        }
        Atom::LineBreak => {
            let at = (placed.bounds.center().x, baseline);
            let ink = colors.text_subtle.opacity(0.7);
            text_at("↵".into(), &line.font, em * 0.85, ink, TextAlign::Center, at, window, cx);
        }
        Atom::TagIcon(tag) => {
            let side = em * 0.85;
            let svg = if tag == TagName::Time { CLOCK } else { PERSON };
            let bounds = square(left, baseline + side * 0.125, side);
            paint_svg(bounds, tag_path(tag), Some(svg), colors.text_subtle, window, cx);
        }
        // `inline` draws these with the text.
        Atom::Math(_) | Atom::Icon(_) => {}
        Atom::NewRow => {}
    }
}

fn tag_path(tag: TagName) -> SharedString {
    if tag == TagName::Time { "tag/time".into() } else { "tag/name".into() }
}

/// A checkbox as Chromium draws one with an accent colour.
fn paint_checkbox(bounds: Bounds<Pixels>, checked: bool, colors: &Colors, window: &mut Window, cx: &mut App) {
    let radius = px(2.5);
    if checked {
        window.paint_quad(fill(bounds, colors.primary_default).corner_radii(radius));
        let check = bounds.inset(bounds.size.width * 0.08);
        paint_svg(check, Icon::Check.path(8), None, colors.background_default, window, cx);
    } else {
        // Chromium's own colours, whatever the theme.
        let (ink, ground) = if colors.dark { (0x858585, 0x3b3b3b) } else { (0x767676, 0xffffff) };
        window.paint_quad(quad(bounds, radius, rgb(ground), px(1.), rgb(ink), BorderStyle::Solid));
    }
}

fn paint_svg(
    bounds: Bounds<Pixels>,
    path: SharedString,
    svg: Option<&str>,
    color: Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    let _ = window.paint_svg(bounds, path, svg.map(str::as_bytes), TransformationMatrix::unit(), color, cx);
}

/// Draws a short text whose left, middle or right (by `align`) and baseline are at `at`.
#[allow(clippy::too_many_arguments)]
pub(super) fn text_at(
    text: String,
    font: &Font,
    size: Pixels,
    color: Hsla,
    align: TextAlign,
    (x, baseline): (Pixels, Pixels),
    window: &mut Window,
    cx: &mut App,
) {
    let run = TextRun {
        len: text.len(),
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window.text_system().shape_line(text.into(), size, &[run], None);
    let left = match align {
        TextAlign::Left => x,
        TextAlign::Center => x - shaped.width() / 2.,
        TextAlign::Right => x - shaped.width(),
    };
    let height = shaped.ascent + shaped.descent.abs();
    let _ = shaped.paint(point(left, baseline - shaped.ascent), height, TextAlign::Left, None, window, cx);
}
