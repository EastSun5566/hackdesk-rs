//! A one-line text box, as the palette's search box and the settings' fields use it.
//!
//! It edits a [`Document`] with the same actions as the note editor (see [`crate::editor`]), takes
//! text from the platform's input method (IME), and scrolls sideways to keep the cursor in view.
//! Each change emits [`TextFieldEvent::Changed`]; the keys a field leaves alone (Enter, Escape,
//! Up, Down, Tab) go on to the view around it.

use crate::document::{Document, EditKind};
use crate::editor::{self, *};
use crate::theme::ActiveTheme;
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Render, ShapedLine,
    SharedString, Style, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, div, fill, point,
    prelude::*, px, relative, size,
};
use std::ops::Range;

pub fn bind_keys(cx: &mut App) {
    editor::bind_text_keys("TextField", cx);
}

pub struct TextField {
    focus_handle: FocusHandle,
    doc: Document,
    placeholder: SharedString,
    faint_placeholder: bool,
    selecting: bool,
    /// How far the text is scrolled left, so the cursor stays in view.
    scroll: Pixels,
    /// What was painted last frame, for clicks and the input method's window.
    drawn: Option<(ShapedLine, Bounds<Pixels>)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextFieldEvent {
    Changed,
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl TextField {
    pub fn new(
        text: impl Into<String>,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut field = Self {
            focus_handle: cx.focus_handle(),
            doc: Document::default(),
            placeholder: placeholder.into(),
            faint_placeholder: false,
            selecting: false,
            scroll: px(0.),
            drawn: None,
        };
        field.set_text(text, cx);
        field
    }

    /// Makes it a field of a form, as in the settings: Tab reaches it, and its placeholder steps back.
    pub fn form_field(mut self) -> Self {
        self.focus_handle = self.focus_handle.clone().tab_index(0).tab_stop(true);
        self.faint_placeholder = true;
        self
    }

    pub fn text(&self) -> &str {
        &self.doc.text
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>) {
        self.placeholder = placeholder.into();
    }

    /// Replaces the text, as a reset does, with the cursor at its end. Emits no event.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.doc = Document::new(text);
        self.doc.move_to(self.doc.text.len(), false);
        cx.notify();
    }

    /// Selects everything, so typing replaces it.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.doc.select_all();
        cx.notify();
    }

    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    fn go(&mut self, offset: usize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.doc.move_to(offset, extend);
        self.moved(window, cx);
    }

    fn moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn delete_to(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.doc.delete_to(offset);
        self.changed(window, cx);
    }

    fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        // A pasted line break would make a second line: it becomes a space.
        let line = match text.contains('\n') {
            true => text.lines().map(str::trim_end).collect::<Vec<_>>().join(" "),
            false => text.to_owned(),
        };
        self.doc.replace(self.doc.selection.clone(), &line, EditKind::Typing);
        self.changed(window, cx);
    }

    fn copy(&mut self, cx: &mut Context<Self>) -> bool {
        let selected = self.doc.selected_text();
        if !selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected.to_owned()));
        }
        !selected.is_empty()
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        let offset = self.offset_at(event.position);
        match event.click_count {
            1 => {
                self.selecting = true;
                self.doc.move_to(offset, event.modifiers.shift);
            }
            2 => {
                let word = self.doc.word_at(offset);
                self.doc.move_to(word.start, false);
                self.doc.move_to(word.end, true);
            }
            _ => self.doc.select_all(),
        }
        self.moved(window, cx);
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            self.go(self.offset_at(event.position), true, window, cx);
        }
    }

    fn offset_at(&self, position: Point<Pixels>) -> usize {
        let Some((line, bounds)) = &self.drawn else { return self.doc.text.len() };
        if self.doc.text.is_empty() {
            return 0;
        }
        line.closest_index_for_x(position.x - bounds.left() + self.scroll).min(self.doc.text.len())
    }

    /// The range an input method event applies to: the one given, else the composition, else the
    /// selection.
    fn input_range(&self, utf16: Option<Range<usize>>) -> Range<usize> {
        utf16
            .map(|r| self.doc.from_utf16(r.start)..self.doc.from_utf16(r.end))
            .or(self.doc.marked.clone())
            .unwrap_or(self.doc.selection.clone())
    }
}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TextField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        macro_rules! moves {
            ($div:expr, $($action:ident => $to:expr, $extend:literal;)*) => {
                $div$(.on_action(cx.listener(|this, _: &$action, window, cx| {
                    let to: fn(&Document) -> usize = $to;
                    this.go(to(&this.doc), $extend, window, cx);
                })))*
            };
        }
        let field = moves!(
            div(),
            Home => |_| 0, false;
            End => |doc| doc.text.len(), false;
            SelectHome => |_| 0, true;
            SelectEnd => |doc| doc.text.len(), true;
            WordLeft => |doc| doc.word_left(doc.cursor()), false;
            WordRight => |doc| doc.word_right(doc.cursor()), false;
            SelectWordLeft => |doc| doc.word_left(doc.cursor()), true;
            SelectWordRight => |doc| doc.word_right(doc.cursor()), true;
        );
        macro_rules! edits {
            ($div:expr, $($action:ident => |$this:ident, $window:ident, $cx:ident| $body:expr;)*) => {
                $div$(.on_action(cx.listener(|$this, _: &$action, $window, $cx| { $body; })))*
            };
        }
        edits!(
            field,
            Left => |this, window, cx| { this.doc.left(false); this.moved(window, cx) };
            Right => |this, window, cx| { this.doc.right(false); this.moved(window, cx) };
            SelectLeft => |this, window, cx| { this.doc.left(true); this.moved(window, cx) };
            SelectRight => |this, window, cx| { this.doc.right(true); this.moved(window, cx) };
            SelectAll => |this, window, cx| { this.doc.select_all(); this.moved(window, cx) };
            Backspace => |this, window, cx| this.delete_to(this.doc.previous_boundary(this.doc.cursor()), window, cx);
            Delete => |this, window, cx| this.delete_to(this.doc.next_boundary(this.doc.cursor()), window, cx);
            DeleteWordLeft => |this, window, cx| this.delete_to(this.doc.word_left(this.doc.cursor()), window, cx);
            DeleteWordRight => |this, window, cx| this.delete_to(this.doc.word_right(this.doc.cursor()), window, cx);
            DeleteToLineStart => |this, window, cx| this.delete_to(0, window, cx);
            Copy => |this, _window, cx| this.copy(cx);
            Cut => |this, window, cx| if this.copy(cx) { this.insert("", window, cx) };
            Paste => |this, window, cx| {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    this.insert(&text, window, cx);
                }
            };
            Undo => |this, window, cx| { this.doc.undo(); this.changed(window, cx) };
            Redo => |this, window, cx| { this.doc.redo(); this.changed(window, cx) };
        )
        .id("text-field")
        .key_context("TextField")
        .track_focus(&self.focus_handle)
        .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
        .on_mouse_move(cx.listener(Self::mouse_move))
        .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.selecting = false))
        .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, _| this.selecting = false))
        .cursor(CursorStyle::IBeam)
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .child(Line { field: cx.entity() })
    }
}

/// Draws a field's text, selection and cursor.
struct Line {
    field: Entity<TextField>,
}

impl Element for Line {
    type RequestLayoutState = ();
    type PrepaintState = ShapedLine;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> ShapedLine {
        let style = window.text_style();
        let selected_ink = cx.colors().selection_foreground;
        let field = self.field.read(cx);
        let faint = field.faint_placeholder;
        let subtle = if faint { cx.colors().text_subtler } else { cx.colors().text_subtle };
        let doc = &field.doc;
        let focused = field.focus_handle.is_focused(window);
        let run = |len, color| TextRun {
            len,
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let (text, runs) = if doc.text.is_empty() {
            (field.placeholder.clone(), vec![run(field.placeholder.len(), subtle)])
        } else {
            let marked = doc.marked.clone().unwrap_or(0..0);
            let selected = if focused { doc.selection.clone() } else { 0..0 };
            let mut ends = [marked.start, marked.end, selected.start, selected.end, doc.text.len()];
            ends.sort_unstable();
            let mut at = 0;
            let runs = ends.into_iter().filter_map(|end| {
                let start = std::mem::replace(&mut at, end);
                let ink = if selected.contains(&start) { selected_ink } else { style.color };
                let line = UnderlineStyle { thickness: px(1.), color: Some(ink), wavy: false };
                let underline = marked.contains(&start).then_some(line);
                (start < end).then(|| TextRun { underline, ..run(end - start, ink) })
            });
            (doc.text.clone().into(), runs.collect())
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window.text_system().shape_line(text, font_size, &runs, None);
        // Scroll just enough to keep the cursor in view, and no further than the text's end.
        let caret = if doc.text.is_empty() { px(0.) } else { line.x_for_index(doc.cursor()) };
        let width = bounds.size.width - px(2.);
        self.field.update(cx, |field, _| {
            let scroll = field.scroll.min(caret).max(caret - width);
            field.scroll = scroll.min((line.width() - width).max(px(0.))).max(px(0.));
        });
        line
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        line: &mut ShapedLine,
        window: &mut Window,
        cx: &mut App,
    ) {
        let colors = cx.colors().clone();
        let field = self.field.read(cx);
        let focus = field.focus_handle.clone();
        let origin = point(bounds.left() - field.scroll, bounds.top());
        let empty = field.doc.text.is_empty();
        let x = |offset| origin.x + if empty { px(0.) } else { line.x_for_index(offset) };
        let (selection, cursor) = (field.doc.selection.clone(), field.doc.cursor());
        let (start, end, caret) = (x(selection.start), x(selection.end), x(cursor));
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.field.clone()), cx);

        let height = bounds.size.height;
        if !selection.is_empty() && focus.is_focused(window) {
            let selected = Bounds::new(point(start, origin.y), size(end - start, height));
            window.paint_quad(fill(selected, colors.selection_background));
        }
        let _ = line.paint(origin, height, TextAlign::Left, None, window, cx);
        if focus.is_focused(window) && selection.is_empty() {
            window.paint_quad(fill(
                Bounds::new(point(caret, origin.y), size(px(1.), height)),
                colors.text_default,
            ));
        }
        let drawn = (line.clone(), bounds);
        self.field.update(cx, |field, _| field.drawn = Some(drawn));
    }
}

// Input method support. The platform speaks UTF-16 offsets.
impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.doc.from_utf16(range.start)..self.doc.from_utf16(range.end);
        actual.replace(self.doc.to_utf16(range.start)..self.doc.to_utf16(range.end));
        Some(self.doc.text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let s = &self.doc.selection;
        let range = self.doc.to_utf16(s.start)..self.doc.to_utf16(s.end);
        Some(UTF16Selection { range, reversed: self.doc.reversed })
    }

    fn set_selected_text_range(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.doc.selection = self.doc.from_utf16(range.start)..self.doc.from_utf16(range.end);
        self.doc.reversed = false;
        self.moved(window, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.doc.to_utf16(self.doc.text.len()))
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.doc.marked.as_ref().map(|r| self.doc.to_utf16(r.start)..self.doc.to_utf16(r.end))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.doc.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.doc.selection = self.input_range(range);
        self.insert(text, window, cx);
    }

    /// IME composition in progress: replace and keep the new text marked (underlined).
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.input_range(range);
        self.doc.replace(range.clone(), text, EditKind::Typing);
        self.doc.marked = (!text.is_empty()).then(|| range.start..range.start + text.len());
        if let Some(selected) = selected {
            let base = self.doc.to_utf16(range.start);
            let len = text.encode_utf16().count();
            let at = |offset: usize| self.doc.from_utf16(base + offset.min(len));
            self.doc.selection = at(selected.start)..at(selected.end);
        }
        self.changed(window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (line, _) = self.drawn.as_ref()?;
        let x = line.x_for_index(self.doc.from_utf16(range.start)) - self.scroll;
        Some(Bounds::new(point(bounds.left() + x, bounds.top()), size(px(1.), bounds.size.height)))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.doc.to_utf16(self.offset_at(position)))
    }
}
