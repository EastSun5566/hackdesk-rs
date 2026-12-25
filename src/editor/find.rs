//! Find in Note: the small panel at the top right, and the marks on what matches.
//!
//! It follows CodeMirror's search, which HackDesk uses. Opening it looks for the selected text, or
//! else for what was looked for last. Enter and Shift-Enter go to the next and previous match and
//! wrap around; Escape closes it. While text is selected, the same text elsewhere is marked too.

use super::Editor;
use super::layout::Layout;
use crate::assets::Icon;
use crate::document::matching_bracket;
use crate::document::search::Query;
use crate::markdown::Inline;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{ActiveTheme, Colors, Theme};
use crate::ui;
use gpui::{
    App, BoxShadow, Context, Entity, Focusable, Hsla, IntoElement, KeyBinding, MouseButton, SharedString,
    Subscription, TextAlign, Window, actions, div, fill, outline, point, prelude::*, px, relative, rgba,
};
use std::ops::Range;

actions!(find, [Find, FindNext, FindPrevious, CloseFind]);

/// Matches past this many are neither counted nor marked.
const MOST: usize = 9999;
/// The same text as the selection is marked up to this length, and this many times.
const LONGEST_SELECTION: usize = 200;
const MOST_SAME: usize = 100;

pub(super) fn bind_keys(cx: &mut App) {
    let mac = cfg!(target_os = "macos");
    let pick = |mac_keys: &'static str, keys: &'static str| if mac { mac_keys } else { keys };
    let (note, panel) = (Some("NoteEditor"), Some("Find"));
    cx.bind_keys([
        // In the workbench, finding is a command with keys of its own.
        KeyBinding::new(pick("cmd-f", "ctrl-f"), Find, Some("NoteEditor && !Workbench")),
        KeyBinding::new("f3", FindNext, note),
        KeyBinding::new("shift-f3", FindPrevious, note),
        KeyBinding::new(pick("cmd-g", "ctrl-g"), FindNext, note),
        KeyBinding::new(pick("cmd-shift-g", "ctrl-shift-g"), FindPrevious, note),
        KeyBinding::new("enter", FindNext, panel),
        KeyBinding::new("shift-enter", FindPrevious, panel),
        KeyBinding::new("escape", CloseFind, note),
    ]);
}

#[derive(Default)]
pub(super) struct FindState {
    panel: Option<Panel>,
    /// What was looked for last.
    last: String,
    query: Query,
    matches: Vec<Range<usize>>,
}

struct Panel {
    field: Entity<TextField>,
    _changed: Subscription,
}

impl FindState {
    /// Finds the matches again after the text changed.
    pub fn refresh(&mut self, text: &str) {
        self.matches =
            if self.panel.is_some() { self.query.matches(text).take(MOST).collect() } else { Vec::new() };
    }

    fn look_for(&mut self, typed: &str, text: &str) {
        self.last = typed.to_owned();
        self.query = Query::typed(typed);
        self.refresh(text);
    }

    fn count(&self) -> String {
        match self.matches.len() {
            _ if self.query.is_empty() => String::new(),
            0 => "No results".into(),
            MOST => format!("{MOST}+"),
            n => n.to_string(),
        }
    }
}

impl Editor {
    /// Opens the panel, or goes back to it.
    pub fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find_field().is_some_and(|f| f.focus_handle(cx).is_focused(window)) {
            return;
        }
        let selected = self.doc.selected_text();
        let wanted = if selected.is_empty() || selected.chars().count() > 100 {
            self.find.last.clone()
        } else {
            selected.replace('\n', "\\n")
        };
        if self.find.panel.is_none() {
            let field = cx.new(|cx| TextField::new("", "Find", cx));
            let _changed = cx.subscribe(&field, |editor, field, _: &TextFieldEvent, cx| {
                editor.find.look_for(field.read(cx).text(), &editor.doc.text);
                cx.notify();
            });
            self.find.panel = Some(Panel { field, _changed });
        }
        self.find.look_for(&wanted, &self.doc.text);
        if let Some(field) = self.find_field().cloned() {
            field.update(cx, |field, cx| {
                field.set_text(wanted, cx);
                field.select_all(cx);
            });
            window.focus(&field.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// The panel's text box, while the panel is open.
    pub fn find_field(&self) -> Option<&Entity<TextField>> {
        self.find.panel.as_ref().map(|p| &p.field)
    }

    /// How many matches the panel says there are.
    pub fn find_count(&self) -> String {
        self.find.count()
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.find.panel.take() else { return cx.propagate() };
        self.find.matches.clear();
        if panel.field.focus_handle(cx).is_focused(window) {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    /// Selects the match after the selection, or before it, from the other end if there is none.
    pub(super) fn find_step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.query.is_empty() {
            return self.find(window, cx);
        }
        let all: Vec<_>;
        let matches = if self.find.panel.is_some() {
            &self.find.matches
        } else {
            all = self.find.query.matches(&self.doc.text).take(MOST).collect();
            &all
        };
        let selection = &self.doc.selection;
        let found = if forward {
            matches.iter().find(|m| m.start >= selection.end).or(matches.first())
        } else {
            matches.iter().rev().find(|m| m.end <= selection.start).or(matches.last())
        };
        let Some(found) = found.cloned() else { return };
        self.goal_x = None;
        self.doc.move_to(found.start, false);
        self.doc.move_to(found.end, true);
        self.moved(window, cx);
        if let Some(field) = self.find_field()
            && field.focus_handle(cx).is_focused(window)
        {
            field.clone().update(cx, |field, cx| field.select_all(cx));
        }
    }

    pub(super) fn render_find(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let field = self.find_field()?.clone();
        let colors = cx.colors().clone();
        let focused = field.focus_handle(cx).is_focused(window);
        let sm = f32::from(cx.theme().sm());
        let mut shadow = ui::raised_shadow();
        if focused {
            shadow.insert(0, ring(colors.focus_ring.opacity(0.26)));
        }
        let button = |id, icon, label: &'static str, cx: &App| {
            let ink = (colors.icon_subtle, colors.icon_default);
            ui::icon_button_in(id, icon, 26., 14, true, ink, cx)
                .my(px(sm * 0.2))
                .mr(px(sm * 0.6))
                .tooltip(ui::tooltip(label, None))
        };
        let count = SharedString::from(self.find.count());
        Some(
            div()
                .id("find")
                .key_context("Find")
                .occlude()
                .absolute()
                .top(px(10.))
                .right(px(16.))
                .w(px(320.))
                .max_w(relative(0.95))
                .p(px(4.))
                .flex()
                .items_center()
                .gap(px(2.))
                .bg(colors.background_raised)
                .border_1()
                .border_color(if focused { colors.focus_ring } else { colors.border_default })
                .rounded(px(Theme::RADIUS))
                .shadow(shadow)
                .font_family(cx.theme().ui_font.clone())
                .text_color(colors.text_default)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(26.))
                        .px(px(7.))
                        .flex()
                        .items_center()
                        .text_size(px(sm - 1.))
                        .child(field),
                )
                .child(
                    div()
                        .flex_none()
                        .min_w(px(20.))
                        .px(px(4.))
                        .text_size(px(sm - 2.))
                        .text_color(colors.text_subtle)
                        .text_align(TextAlign::Right)
                        .whitespace_nowrap()
                        .child(count),
                )
                .child(
                    button("find-previous", Icon::ChevronUp, "Previous match", cx)
                        .on_click(cx.listener(|editor, _, window, cx| editor.find_step(false, window, cx))),
                )
                .child(
                    button("find-next", Icon::ChevronDown, "Next match", cx)
                        .on_click(cx.listener(|editor, _, window, cx| editor.find_step(true, window, cx))),
                )
                .child(
                    button("find-close", Icon::X, "Close search", cx)
                        .on_click(cx.listener(|editor, _, window, cx| editor.close_find(window, cx))),
                ),
        )
    }

    /// Draws the marks on the matches in view, and on text that is the same as the selection.
    pub(super) fn paint_matches(&self, layout: &Layout, colors: &Colors, window: &mut Window) {
        let Some(view) = layout.source_in_view(window.content_mask().bounds) else { return };
        let selection = &self.doc.selection;
        let matches = &self.find.matches;
        let first = matches.partition_point(|m| m.end <= view.start);
        let marked = || matches[first..].iter().take_while(|m| m.start < view.end);

        let mut same = Vec::new();
        if !selection.is_empty() && selection.len() <= LONGEST_SELECTION {
            let query = Query::new(self.doc.selected_text(), true);
            same.extend(
                query
                    .matches(&self.doc.text[view.clone()])
                    .map(|m| m.start + view.start..m.end + view.start)
                    .filter(|m| m.end <= selection.start || m.start >= selection.end)
                    .take(MOST_SAME + 1),
            );
        }
        if same.len() <= MOST_SAME {
            for range in &same {
                if !marked().any(|m| m.start <= range.start && range.end <= m.end) {
                    paint(layout, range, rgba(0x99ff7780).into(), None, window);
                }
            }
        }
        for range in marked() {
            if range == selection {
                let line = colors.focus_ring.opacity(0.72);
                paint(layout, range, colors.primary_default.opacity(0.46), Some(line), window);
            } else {
                paint(layout, range, colors.primary_default.opacity(0.26), None, window);
            }
        }
    }
}

impl Editor {
    /// Marks the bracket at the cursor and the one that belongs to it.
    pub(super) fn paint_brackets(&self, layout: &Layout, colors: &Colors, window: &mut Window) {
        if !self.doc.selection.is_empty() {
            return;
        }
        let analysis = &self.analysis;
        let sort = |at: usize| {
            let line = self.line_of(at);
            let code = analysis.lines.get(line).and_then(|l| l.code).map(|code| code.first as usize + 3);
            let holds = |range: &Range<usize>| range.contains(&at);
            let inline = || {
                let code = analysis.spans_on(line).any(|s| s.style == Inline::Code && holds(&s.range));
                let mark = analysis.syntax_on(line).any(|s| holds(&s.range));
                if code { 2 } else { usize::from(mark) }
            };
            code.unwrap_or_else(inline)
        };
        let Some((at, other)) = matching_bracket(&self.doc.text, self.doc.cursor(), sort) else { return };
        for at in [Some(at), other].into_iter().flatten() {
            for bounds in layout.spans(&(at..at + 1)) {
                let color = if other.is_some() { 0x328c8252 } else { 0xbb555544 };
                window.paint_quad(fill(bounds, rgba(color)));
                if other.is_some() {
                    let around = bounds.dilate(px(1.));
                    window.paint_quad(outline(around, colors.focus_ring, gpui::BorderStyle::Solid));
                }
            }
        }
    }
}

/// Marks a range of the source where its text shows.
pub(super) fn paint(
    layout: &Layout,
    range: &Range<usize>,
    color: Hsla,
    line: Option<Hsla>,
    window: &mut Window,
) {
    for bounds in layout.spans(range) {
        window.paint_quad(fill(bounds, color).corner_radii(px(3.)));
        if let Some(line) = line {
            let around = bounds.dilate(px(1.));
            window.paint_quad(outline(around, line, gpui::BorderStyle::Solid).corner_radii(px(4.)));
        }
    }
}

/// A line of 2 pixels around a box.
fn ring(color: Hsla) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: false,
    }
}
