//! The element that lays out a note and paints it, back to front: panels, the line with the
//! cursor, bars, the selection, text, widgets, the cursor.

use super::layout::{Answer, LaidLine, Layout, Widget, WidgetKind};
use super::style::{LineStyle, PANEL_RADIUS};
use super::{Editor, atoms};
use crate::markdown::Block;
use crate::theme::{ActiveTheme, Theme};
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Corners, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId, Pixels, Point,
    Style, TextAlign, Window, fill, point, px, relative, size,
};
use hackdesk_modes::CursorShape;
use std::ops::Range;
use std::rc::Rc;

/// How close to the edge of the view the cursor may get.
const CURSOR_MARGIN: Pixels = px(5.);

pub(super) struct EditorElement {
    pub editor: Entity<Editor>,
    /// The buttons for an answer of AI, which go under its passage.
    pub status: Option<AnyElement>,
}

impl EditorElement {
    /// Measures the buttons, so that the text makes room for them.
    fn measure_status(&mut self, width: Pixels, window: &mut Window, cx: &mut App) {
        if let Some(status) = &mut self.status {
            let room = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
            let height = status.layout_as_root(room, window, cx).height;
            self.editor.read(cx).set_ai_status_height(height);
        }
    }
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = (Rc<Layout>, Vec<Hitbox>);

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        // Its column hardly ever changes between frames.
        let width = self.editor.read(cx).layout.as_ref().map_or(px(690.), |layout| layout.bounds.size.width);
        self.measure_status(width, window, cx);
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let editor = self.editor.clone();
        // The height depends on how lines wrap at the width we are given.
        let id = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.unwrap_or(match available.width {
                gpui::AvailableSpace::Definite(w) => w,
                _ => px(800.),
            });
            // Nothing is in view yet: this only needs the total height.
            let theme = cx.theme().clone();
            Layout::new(editor.read(cx), Point::default(), width, px(0.)..px(0.), &theme, window).bounds.size
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let view = window.content_mask().bounds;
        let visible = view.top()..view.bottom();
        let theme = cx.theme().clone();
        let width = bounds.size.width;
        self.measure_status(width, window, cx);
        let follow = self.editor.update(cx, |editor, _| editor.take_followed());
        let editor = self.editor.read(cx);
        let mut layout = Layout::new(editor, bounds.origin, width, visible.clone(), &theme, window);
        // Scrolls the least that brings the cursor into view.
        if let Some((caret, height)) = follow.and_then(|at| layout.caret(at)) {
            let above = caret.y - CURSOR_MARGIN - visible.start;
            let below = caret.y + height + CURSOR_MARGIN - visible.end;
            let by = if above < px(0.) { above } else { below.max(px(0.)) };
            if by != px(0.) && visible.start < visible.end {
                let offset = editor.scroll.offset();
                editor.scroll.set_offset(point(offset.x, (offset.y - by).min(px(0.))));
                let origin = bounds.origin - point(px(0.), by);
                layout = Layout::new(editor, origin, width, visible.clone(), &theme, window);
            }
        }
        // Text shown from elsewhere goes near the top, and the cursor where a command puts it.
        let (shown, align) = self.editor.update(cx, |editor, _| (editor.take_shown(), editor.take_align()));
        let shown = shown.map(|at| (at, None)).or(align.map(|(at, part)| (at, Some(part))));
        if let Some((offset, part)) = shown
            && let Some((caret, height)) = layout.caret(offset)
            && visible.start < visible.end
        {
            let editor = self.editor.read(cx);
            let offset = editor.scroll.offset();
            let room = visible.end - visible.start - height;
            let below = part.map_or(super::reveal::BELOW_TOP, |part| room * part);
            let y = offset.y - (caret.y - below - visible.start);
            let y = y.clamp(-editor.scroll.max_offset().y, px(0.));
            editor.scroll.set_offset(point(offset.x, y));
            let origin = bounds.origin + point(px(0.), y - offset.y);
            layout = Layout::new(editor, origin, width, visible, &theme, window);
        }
        self.editor.update(cx, |editor, cx| editor.after_layout(window, cx));
        let answer = layout.lines.iter().find_map(|line| line.answer.as_ref());
        if let (Some(status), Some(answer)) = (&mut self.status, answer) {
            let room = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
            status.prepaint_as_root(answer.status_origin(), room, window, cx);
        }
        let atoms =
            layout.lines.iter().filter_map(|l| l.shaped.as_ref()).flat_map(|s| s.text.atoms(s.origin));
        let cards = layout.lines.iter().filter_map(|l| l.widget.as_ref()?.card()?.button());
        let links = layout.lines.iter().filter_map(|l| l.widget.as_ref()?.grid()).flat_map(|g| g.links());
        let hitboxes = atoms
            .filter(|a| atoms::clickable(a.atom))
            .map(|a| a.bounds)
            .chain(cards)
            .chain(links.map(|link| link.bounds))
            .map(|bounds| window.insert_hitbox(bounds, HitboxBehavior::Normal))
            .collect();
        (Rc::new(layout), hitboxes)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        (layout, hitboxes): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let theme = cx.theme().clone();
        let colors = &theme.colors;
        let editor = self.editor.read(cx);
        let focus = editor.focus_handle.clone();
        let selection = editor.doc.selection.clone();
        let cursor = editor.doc.cursor();
        let focused = focus.is_focused(window);
        let types = editor.types();
        if types {
            window.handle_input(&focus, ElementInputHandler::new(layout.bounds, self.editor.clone()), cx);
        }
        let editor = self.editor.read(cx);
        for hitbox in hitboxes.iter() {
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        }

        // Only what is in view is painted.
        let view = window.content_mask().bounds;
        let in_view: Vec<&LaidLine> =
            layout.lines.iter().filter(|l| l.bottom() > view.top() && l.top < view.bottom()).collect();
        let column = layout.bounds.left()..layout.bounds.right();

        for (span, color, corners) in panels(&in_view) {
            let bounds = Bounds::from_corners(point(column.start, span.start), point(column.end, span.end));
            window.paint_quad(fill(bounds, color).corner_radii(corners));
        }
        let tinted = focused || !editor.quiet;
        let marked = editor.cursor_outside_tables();
        let cursor_line =
            in_view.iter().find(|l| tinted && l.source.start <= marked && marked <= l.source.end);
        if let Some(line) = cursor_line
            && let Some(shaped) = &line.shaped
            && let Some(color) = shaped.style.active_fill(&line.info, colors)
        {
            let bounds =
                Bounds::new(point(column.start, line.top), size(column.end - column.start, line.height));
            window.paint_quad(fill(bounds, color).corner_radii(corners(shaped.style.rounded)));
        }
        for (span, width, color) in bars(&in_view) {
            let bounds = Bounds::new(point(column.start, span.start), size(width, span.end - span.start));
            window.paint_quad(fill(bounds, color));
        }
        let in_cell = editor.cell.is_some();
        editor.paint_mode_marks(layout, colors, window);
        if !selection.is_empty() && !in_cell {
            for bounds in selected(layout, &selection, view) {
                window.paint_quad(fill(bounds, colors.selection()));
            }
        }

        editor.paint_ai(layout, colors, window);
        editor.paint_shown(layout, colors, window);
        editor.paint_matches(layout, colors, window);

        if focused && !in_cell {
            editor.paint_brackets(layout, colors, window);
        }
        for shaped in in_view.iter().filter_map(|line| line.shaped.as_ref()) {
            shaped.text.paint_boxes(shaped.origin, window);
        }
        editor.paint_mode(layout, true, focused, colors, window);

        let pointer = window.mouse_position();
        for line in &in_view {
            if let Some(shaped) = &line.shaped {
                if line.info.block == Block::Rule && !line.shown {
                    let y = line.top + line.height / 2.;
                    let rule = Bounds::new(point(column.start, y), size(column.end - column.start, px(1.)));
                    window.paint_quad(fill(rule, colors.border_default));
                }
                if let Some((number, right)) = shaped.style.number {
                    let LineStyle { size, font, .. } = &shaped.style;
                    let ink = colors.text_subtle.opacity(0.7);
                    let at = (column.start + right, shaped.origin.y + shaped.text.baseline());
                    let text = number.to_string();
                    atoms::text_at(text, font, *size, ink, TextAlign::Right, at, window, cx);
                }
                shaped.text.paint_text(shaped.origin, window, cx);
                for atom in shaped.text.atoms(shaped.origin) {
                    let hovered = atom.bounds.contains(&pointer);
                    atoms::paint(&atom, &shaped.style, hovered, &theme, window, cx);
                }
            }
            if let Some(widget) = &line.widget {
                paint_widget(widget, focused.then_some(&selection), &theme, window, cx);
            }
            if let Some((text, bounds)) = line.answer.as_ref().and_then(|answer| answer.text.as_ref()) {
                text.paint(Answer::text_origin(bounds), window, cx);
            }
        }

        let editor = self.editor.read(cx);
        editor.paint_mode(layout, false, focused, colors, window);
        let bar = editor.drawn_cursor().1 == CursorShape::Bar;
        if focused
            && bar
            && let Some((p, height)) = layout.caret(cursor)
        {
            window.paint_quad(fill(Bounds::new(p, size(px(1.2), height)), colors.primary_default));
        }

        if let Some(status) = &mut self.status {
            status.paint(window, cx);
        }
        let layout = layout.clone();
        self.editor.update(cx, |editor, _| editor.layout = Some(layout));
    }
}

fn corners((top, bottom): (bool, bool)) -> Corners<Pixels> {
    let radius = |rounded: bool| if rounded { PANEL_RADIUS } else { px(0.) };
    Corners {
        top_left: radius(top),
        top_right: radius(top),
        bottom_left: radius(bottom),
        bottom_right: radius(bottom),
    }
}

/// The fills behind lines. Lines of one panel share one fill, so no seam shows between them.
fn panels(lines: &[&LaidLine]) -> Vec<(Range<Pixels>, Hsla, Corners<Pixels>)> {
    let mut panels: Vec<(Range<Pixels>, Hsla, (bool, bool))> = Vec::new();
    for line in lines {
        let Some((style, color)) = line.shaped.as_ref().and_then(|s| Some((&s.style, s.style.fill?))) else {
            continue;
        };
        let bottom = line.top + line.height;
        match panels.last_mut() {
            Some((span, fill, (_, ended)))
                if *fill == color && !*ended && !style.rounded.0 && line.top - span.end < px(0.5) =>
            {
                span.end = bottom;
                *ended = style.rounded.1;
            }
            _ => panels.push((line.top..bottom, color, style.rounded)),
        }
    }
    panels.into_iter().map(|(span, color, rounded)| (span, color, corners(rounded))).collect()
}

/// The bars at the left edge of quotes and alerts, each in one piece.
fn bars(lines: &[&LaidLine]) -> Vec<(Range<Pixels>, Pixels, Hsla)> {
    let mut bars: Vec<(Range<Pixels>, Pixels, Hsla)> = Vec::new();
    for line in lines {
        let Some((width, color)) = line.shaped.as_ref().and_then(|s| s.style.bar) else { continue };
        let bottom = line.top + line.height;
        match bars.last_mut() {
            Some((span, w, c)) if (*w, *c) == (width, color) && line.top - span.end < px(0.5) => {
                span.end = bottom;
            }
            _ => bars.push((line.top..bottom, width, color)),
        }
    }
    bars
}

/// The rectangles of the selection: the rest of the row it starts on, whole rows, and the start of
/// the row it ends on.
fn selected(layout: &Layout, selection: &Range<usize>, view: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
    let (left, right) = (layout.bounds.left(), layout.bounds.right());
    // An end out of view is above or below everything in it.
    let first = layout.lines.iter().find(|l| l.bottom() > view.top()).map_or(0, |l| l.source.start);
    let place = |offset: usize| {
        layout.caret(offset).unwrap_or_else(|| {
            let y = if offset < first { view.top() } else { view.bottom() };
            (point(left, y), px(0.))
        })
    };
    let ((from, from_height), (to, to_height)) = (place(selection.start), place(selection.end));
    if (from.y - to.y).abs() < px(1.) {
        return vec![Bounds::from_corners(from, point(to.x, to.y + to_height))];
    }
    let middle = from.y + from_height;
    vec![
        Bounds::from_corners(from, point(right, middle)),
        Bounds::from_corners(point(left, middle), point(right, to.y.max(middle))),
        Bounds::from_corners(point(left, to.y), point(to.x, to.y + to_height)),
    ]
}

/// Draws a table or a block's picture, or why there is no picture. `selection` is for the table
/// whose cell is being edited.
fn paint_widget(
    widget: &Widget,
    selection: Option<&Range<usize>>,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) {
    let bounds = widget.bounds;
    match &widget.kind {
        WidgetKind::Table(Some(grid)) | WidgetKind::Csv(Some(grid)) => grid.paint(selection, window, cx),
        WidgetKind::Table(None) | WidgetKind::Csv(None) => {}
        WidgetKind::Picture(picture) => {
            let _ = window.paint_image(bounds, bounds, Corners::default(), picture.image.clone(), 0, false);
        }
        WidgetKind::Error(text) => text.paint(bounds.origin, window, cx),
        WidgetKind::Image(figure) => figure.paint(theme, window, cx),
        WidgetKind::Card(card) => card.paint(theme, window, cx),
    }
}
