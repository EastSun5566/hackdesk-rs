//! The Outline view: a note's headings as a tree, in the note's tab. A click goes to a section, and a
//! drag or Alt with an arrow key moves it.
//!
//! What moves where is worked out in [`crate::markdown::sections`]. This view reads its note from the
//! tab's editor and changes it there, so undo and saving work as they do for typing.

use crate::assets::Icon;
use crate::editor::Editor;
use crate::markdown::sections::Sections;
use crate::scrollbar::scrollbar;
use crate::theme::{ActiveTheme, Theme};
use crate::ui;
use gpui::{
    App, Bounds, BoxShadow, Context, DragMoveEvent, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    Hsla, IntoElement, KeyBinding, MouseButton, MouseDownEvent, Pixels, Point, Render, ScrollHandle,
    SharedString, Subscription, Window, actions, div, point, prelude::*, px, relative,
};
use serde::Serialize;
use serde_json::Value;
use std::cell::Cell;
use std::rc::Rc;

actions!(
    outline,
    [Next, Previous, First, Last, Fold, Unfold, Reveal, MoveUp, MoveDown, Raise, Lower, StopDrag, Undo, Redo]
);

const ROW_HEIGHT: f32 = 32.;
const INDENT: f32 = 22.;
/// What is left of a title at the outermost level: the grip, the arrow and the space around them.
const TITLE_START: f32 = 48.;
/// Close to the top or bottom, a drag scrolls the list, at most this far per frame.
const SCROLL_EDGE: f32 = 40.;
const SCROLL_STEP: f32 = 12.;

pub fn bind_keys(cx: &mut App) {
    let outline = Some("Outline");
    let mac = cfg!(target_os = "macos");
    cx.bind_keys([
        KeyBinding::new("down", Next, outline),
        KeyBinding::new("up", Previous, outline),
        KeyBinding::new("home", First, outline),
        KeyBinding::new("end", Last, outline),
        KeyBinding::new("left", Fold, outline),
        KeyBinding::new("right", Unfold, outline),
        KeyBinding::new("enter", Reveal, outline),
        KeyBinding::new("alt-up", MoveUp, outline),
        KeyBinding::new("alt-down", MoveDown, outline),
        KeyBinding::new("alt-left", Raise, outline),
        KeyBinding::new("alt-right", Lower, outline),
        KeyBinding::new("escape", StopDrag, outline),
        KeyBinding::new(if mac { "cmd-z" } else { "ctrl-z" }, Undo, outline),
        KeyBinding::new(if mac { "cmd-shift-z" } else { "ctrl-shift-z" }, Redo, outline),
        KeyBinding::new("ctrl-y", Redo, outline),
    ]);
}

pub enum OutlineEvent {
    /// Asks the tab to show the note's text at this offset.
    ShowText(usize),
    /// What [`Outline::state`] returns changed.
    Kept,
}

/// What a tab keeps of its outline.
#[derive(Default, Serialize)]
struct State {
    /// The keys of the folded sections.
    folded: Vec<String>,
    /// The key of the selected section.
    #[serde(skip_serializing_if = "Option::is_none")]
    selected: Option<String>,
}

impl State {
    /// Leaves out what it cannot read.
    fn read(kept: &Value) -> Self {
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let folded = kept["folded"].as_array().into_iter().flatten().filter_map(text).collect();
        Self { folded, selected: text(&kept["selected"]) }
    }
}

pub struct Outline {
    editor: Entity<Editor>,
    sections: Sections,
    kept: State,
    drag: Option<Drag>,
    /// Why a section could not move.
    problem: Option<String>,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
    /// Where the rows are, for the drag.
    rows_at: Rc<Cell<Bounds<Pixels>>>,
    /// Where the pointer was pressed: a drag's levels count from there.
    pressed: Point<Pixels>,
    _editor_changes: Subscription,
}

/// The section a drag started on.
#[derive(Clone)]
struct DraggedSection {
    key: String,
}

struct Drag {
    key: String,
    pointer: Point<Pixels>,
}

/// Where a dragged section goes when it is let go of.
struct Drop {
    index: usize,
    gap: usize,
    level: usize,
    /// The row it is drawn above.
    row: usize,
}

impl EventEmitter<OutlineEvent> for Outline {}

impl Outline {
    pub fn scroll_handle(&self) -> &ScrollHandle {
        &self.scroll
    }
}

impl Focusable for Outline {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Outline {
    /// `state` is what [`Self::state`] returned earlier for the tab.
    pub fn new(editor: Entity<Editor>, state: Option<&Value>, cx: &mut Context<Self>) -> Self {
        let changes = cx.observe(&editor, |outline, _, cx| outline.read(cx));
        let mut outline = Self {
            editor,
            sections: Sections::default(),
            kept: state.map(State::read).unwrap_or_default(),
            drag: None,
            problem: None,
            focus_handle: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            rows_at: Rc::default(),
            pressed: Point::default(),
            _editor_changes: changes,
        };
        outline.read(cx);
        outline
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.sections = Sections::of(&self.editor.read(cx).doc.text);
        cx.notify();
    }

    /// What to give [`Self::new`] to show the outline the same way later.
    pub fn state(&self) -> Value {
        serde_json::to_value(&self.kept).unwrap_or_default()
    }

    /// The rows as text, such as `1 Trip`: the level from the outermost one, and the title.
    pub fn rows_as_text(&self) -> Vec<String> {
        let outermost = self.outermost();
        let row = |i: usize| format!("{} {}", self.sections[i].level - outermost + 1, self.sections[i].title);
        self.rows().into_iter().map(row).collect()
    }

    pub fn selected_title(&self) -> Option<&str> {
        self.sections.get(self.selected()).map(|s| s.title.as_str())
    }

    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Where a dragged section would go: the row it is drawn above, and `H2 → H3` if its level changes.
    pub fn drop_place(&self) -> Option<(usize, String)> {
        let Drop { index, level, row, .. } = self.find_drop()?;
        let own = self.sections[index].level;
        Some((row, if level == own { String::new() } else { format!("H{own} → H{level}") }))
    }

    /// The sections to show: all but those under a folded one.
    fn rows(&self) -> Vec<usize> {
        let mut rows = Vec::new();
        let mut at = 0;
        while at < self.sections.len() {
            rows.push(at);
            at = if self.is_folded(at) { self.sections.end(at) } else { at + 1 };
        }
        rows
    }

    fn is_folded(&self, index: usize) -> bool {
        self.kept.folded.contains(&self.sections[index].key)
    }

    fn outermost(&self) -> usize {
        self.sections.iter().map(|s| s.level).min().unwrap_or(1)
    }

    fn selected(&self) -> usize {
        let find = |key: &String| self.sections.iter().position(|s| s.key == *key);
        self.kept.selected.as_ref().and_then(find).unwrap_or(0)
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.problem = None;
        self.kept.selected = self.sections.get(index).map(|s| s.key.clone());
        let row = self.rows().iter().position(|i| *i == index).unwrap_or(0) as f32;
        self.show_row(row);
        cx.emit(OutlineEvent::Kept);
        cx.notify();
    }

    /// Scrolls the least that brings a row into view.
    fn show_row(&self, row: f32) {
        let view = self.scroll.bounds();
        let top = self.rows_at.get().top() + px(row * ROW_HEIGHT);
        let above = top - view.top();
        let below = top + px(ROW_HEIGHT) - view.bottom();
        let by = if above < px(0.) { above } else { below.max(px(0.)) };
        self.scroll_by(by);
    }

    fn scroll_by(&self, by: Pixels) -> bool {
        let offset = self.scroll.offset();
        let y = (offset.y - by).clamp(-self.scroll.max_offset().y, px(0.));
        self.scroll.set_offset(point(offset.x, y));
        y != offset.y
    }

    /// Selects the row `by` rows from the selected one, if there is one.
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let rows = self.rows();
        let at = rows.iter().position(|i| *i == self.selected()).unwrap_or(0);
        if let Some(index) = at.checked_add_signed(by).and_then(|at| rows.get(at)) {
            self.select(*index, cx);
        }
    }

    fn set_folded(&mut self, index: usize, folded: bool, cx: &mut Context<Self>) {
        self.problem = None;
        let key = self.sections[index].key.clone();
        self.kept.folded.retain(|k| *k != key);
        if folded {
            // The selected row stays in sight.
            if (index + 1..self.sections.end(index)).contains(&self.selected()) {
                self.kept.selected = Some(key.clone());
            }
            self.kept.folded.push(key);
        }
        cx.emit(OutlineEvent::Kept);
        cx.notify();
    }

    fn fold(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected();
        if self.sections.is_empty() {
        } else if self.has_under(selected) && !self.is_folded(selected) {
            self.set_folded(selected, true, cx);
        } else if let Some(above) = self.sections.above(selected).first() {
            self.select(*above, cx);
        }
    }

    fn unfold(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected();
        if self.sections.is_empty() || !self.has_under(selected) {
        } else if self.is_folded(selected) {
            self.set_folded(selected, false, cx);
        } else {
            self.step(1, cx);
        }
    }

    fn has_under(&self, index: usize) -> bool {
        self.sections.end(index) > index + 1
    }

    fn move_section(
        &mut self,
        index: usize,
        gap: usize,
        level: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = &self.editor.read(cx).doc.text;
        let Some(moved) = self.sections.move_to(text, index, gap, level) else {
            let title = &self.sections[index].title;
            self.problem = Some(format!(
                "“{title}” can't go there: its text and another section would run into each other."
            ));
            return cx.notify();
        };
        if moved.edits.is_empty() {
            return;
        }
        self.editor.update(cx, |editor, cx| editor.edit(&moved.edits, window, cx));
        let above = moved.sections.above(moved.index);
        self.kept.folded.retain(|key| !above.iter().any(|i| moved.sections[*i].key == *key));
        self.sections = moved.sections;
        self.select(moved.index, cx);
    }

    /// Moves the selected section past the next place, up or down, where it can keep its level.
    fn move_by(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.selected();
        let Some(level) = self.sections.get(index).map(|s| s.level) else { return };
        let fits = |gap: &usize| self.sections.levels_at(index, *gap).is_some_and(|l| l.contains(&level));
        let gap = if up {
            (0..index).rev().find(fits)
        } else {
            (self.sections.end(index) + 1..=self.sections.len()).find(fits)
        };
        if let Some(gap) = gap {
            self.move_section(index, gap, level, window, cx);
        }
    }

    fn change_level(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.selected();
        let level = self.sections.get(index).and_then(|s| s.level.checked_add_signed(by));
        if let Some(level) = level
            && self.sections.levels_at(index, index).is_some_and(|l| l.contains(&level))
        {
            self.move_section(index, index, level, window, cx);
        }
    }

    /// Where the dragged section would go. `None` when nothing would change.
    fn find_drop(&self) -> Option<Drop> {
        let Drag { key, pointer } = self.drag.as_ref()?;
        let index = self.sections.iter().position(|s| s.key == *key)?;
        let rows = self.rows();
        let row = f32::from(pointer.y - self.rows_at.get().top()) / ROW_HEIGHT;
        let row = (row.round().max(0.) as usize).min(rows.len());
        let gap = rows.get(row).copied().unwrap_or(self.sections.len());
        let allowed = self.sections.levels_at(index, gap)?;
        let own = self.sections[index].level;
        let levels = (f32::from(pointer.x - self.pressed.x) / INDENT).round() as isize;
        let level = own.saturating_add_signed(levels).clamp(*allowed.start(), *allowed.end());
        let in_place = (index..=self.sections.end(index)).contains(&gap);
        if in_place && level == own {
            return None;
        }
        let row = if in_place { rows.iter().position(|i| *i == index)? } else { row };
        Some(Drop { index, gap, level, row })
    }

    /// Scrolls while a drag is held close to the top or the bottom.
    fn scroll_for_drag(&self, window: &mut Window) {
        let Some(drag) = &self.drag else { return };
        let view = self.scroll.bounds();
        let below = f32::from(drag.pointer.y - view.bottom()) + SCROLL_EDGE;
        let above = f32::from(view.top() - drag.pointer.y) + SCROLL_EDGE;
        let past = below.max(0.) - above.max(0.);
        if past != 0. && self.scroll_by(px(past.signum() * (past.abs() / 3.).min(SCROLL_STEP))) {
            window.request_animation_frame();
        }
    }

    fn let_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.find_drop();
        self.drag = None;
        if let Some(Drop { index, gap, level, .. }) = place {
            self.move_section(index, gap, level, window, cx);
        }
        cx.notify();
    }

    fn render_row(&self, index: usize, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let section = &self.sections[index];
        let depth = section.level - self.outermost();
        let end = self.sections.end(index);
        let selected = index == self.selected();
        let folded = self.is_folded(index);
        let words: usize = self.sections[index..end].iter().map(|s| s.words).sum();
        let dragged = self.drag.as_ref().is_some_and(|drag| {
            let from = self.sections.iter().position(|s| s.key == drag.key);
            from.is_some_and(|from| (from..self.sections.end(from)).contains(&index))
        });
        let focused = selected && self.focus_handle.is_focused(window) && window.last_input_was_keyboard();
        let title = SharedString::from(section.title.clone());
        let ghost = Ghost { title: title.clone(), under: end - index - 1, grabbed: Point::default() };
        let (start, key) = (section.heading.start, section.key.clone());
        let group: SharedString = format!("outline-row-{index}").into();
        let arrow = div()
            .id(("outline-fold", index))
            .flex()
            .flex_none()
            .size(px(24.))
            .items_center()
            .justify_center()
            .when(end == index + 1, |d| d.invisible())
            .child(ui::icon(
                if folded { Icon::ChevronRight } else { Icon::ChevronDown },
                14,
                colors.icon_subtle,
            ))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |outline, _, _, cx| {
                cx.stop_propagation();
                outline.set_folded(index, !folded, cx);
            }));
        div()
            .id(("outline-row", index))
            .group(group.clone())
            .flex()
            .flex_none()
            .items_center()
            .h(px(ROW_HEIGHT))
            .pr(px(10.))
            .rounded(px(Theme::RADIUS))
            .cursor_default()
            .when(selected, |d| d.bg(colors.background_selected))
            .when(!selected, |d| d.hover(|d| d.bg(colors.background_hover)))
            .when(focused, |d| d.shadow(vec![focus_ring(colors.focus_ring)]))
            .when(dragged, |d| d.opacity(0.4))
            .child(
                div()
                    .flex_none()
                    .size(px(14.))
                    .invisible()
                    .group_hover(group, |d| d.visible())
                    .child(ui::icon(Icon::GripVertical, 14, colors.icon_subtle)),
            )
            .child(div().flex_none().w(px(depth as f32 * INDENT)))
            .child(arrow)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(6.))
                    .truncate()
                    .when(depth == 0, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(depth == 1, |d| d.font_weight(FontWeight::MEDIUM))
                    .child(title),
            )
            .child(
                div()
                    .id(("outline-words", index))
                    .flex_none()
                    .text_size(cx.theme().xs())
                    .text_color(colors.text_subtle)
                    .child(words.to_string())
                    .tooltip(ui::tooltip(format!("{words} words"), None)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |outline, event: &MouseDownEvent, window, cx| {
                    outline.pressed = event.position;
                    window.focus(&outline.focus_handle, cx);
                }),
            )
            .on_drag(DraggedSection { key }, move |_, grabbed, _, cx| {
                cx.new(|_| Ghost { grabbed, ..ghost.clone() })
            })
            .on_click(cx.listener(move |outline, _, _, cx| {
                outline.select(index, cx);
                cx.emit(OutlineEvent::ShowText(start));
            }))
    }

    /// The line where the dragged section would go, with its new level if it gets one.
    fn render_drop(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let (row, change) = self.drop_place()?;
        let level = self.find_drop()?.level;
        let colors = cx.colors();
        let left = TITLE_START + (level as f32 - self.outermost() as f32) * INDENT;
        let dot = div()
            .absolute()
            .top(px(-3.))
            .left(px(-6.))
            .size(px(8.))
            .rounded_full()
            .border_2()
            .border_color(colors.primary_solid)
            .bg(colors.background_default);
        let label = (!change.is_empty()).then(|| {
            div()
                .absolute()
                .top(px(-10.))
                .right(px(4.))
                .px(px(6.))
                .rounded(px(4.))
                .bg(colors.primary_solid)
                .text_color(colors.primary_solid_foreground)
                .text_size(cx.theme().xs())
                .line_height(px(20.))
                .font_weight(FontWeight::MEDIUM)
                .child(change)
        });
        let line = div()
            .absolute()
            .top(px(row as f32 * ROW_HEIGHT - 1.))
            .left(px(left))
            .right_0()
            .h(px(2.))
            .rounded_full()
            .bg(colors.primary_solid);
        Some(line.child(dot).children(label))
    }
}

impl Render for Outline {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.drag.is_some() && !cx.has_active_drag() {
            self.drag = None;
        }
        self.scroll_for_drag(window);
        let colors = cx.colors().clone();
        let frame = div()
            .id("outline")
            .key_context("Outline")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .overflow_hidden()
            .text_size(cx.theme().sm())
            .line_height(relative(1.4))
            .text_color(colors.text_default)
            .on_action(cx.listener(|o, _: &Next, _, cx| o.step(1, cx)))
            .on_action(cx.listener(|o, _: &Previous, _, cx| o.step(-1, cx)))
            .on_action(cx.listener(|o, _: &First, _, cx| o.select(0, cx)))
            .on_action(cx.listener(|o, _: &Last, _, cx| {
                if let Some(last) = o.rows().last() {
                    o.select(*last, cx);
                }
            }))
            .on_action(cx.listener(|o, _: &Fold, _, cx| o.fold(cx)))
            .on_action(cx.listener(|o, _: &Unfold, _, cx| o.unfold(cx)))
            .on_action(cx.listener(|o, _: &Reveal, _, cx| {
                if let Some(section) = o.sections.get(o.selected()) {
                    cx.emit(OutlineEvent::ShowText(section.heading.start));
                }
            }))
            .on_action(cx.listener(|o, _: &MoveUp, window, cx| o.move_by(true, window, cx)))
            .on_action(cx.listener(|o, _: &MoveDown, window, cx| o.move_by(false, window, cx)))
            .on_action(cx.listener(|o, _: &Raise, window, cx| o.change_level(-1, window, cx)))
            .on_action(cx.listener(|o, _: &Lower, window, cx| o.change_level(1, window, cx)))
            .on_action(cx.listener(|o, _: &StopDrag, window, cx| {
                if o.drag.take().is_none() || !cx.stop_active_drag(window) {
                    cx.propagate();
                }
                cx.notify();
            }))
            .on_action(cx.listener(|o, _: &Undo, window, cx| {
                o.editor.update(cx, |editor, cx| editor.step_history(true, window, cx));
            }))
            .on_action(cx.listener(|o, _: &Redo, window, cx| {
                o.editor.update(cx, |editor, cx| editor.step_history(false, window, cx));
            }));
        if self.sections.is_empty() {
            let hint = "No headings yet. In the editor, start a line with # and a space to add one.";
            let hint = ui::subtle(hint, cx).max_w(px(320.)).p(px(16.)).text_center();
            return frame.flex().items_center().justify_center().child(hint);
        }
        let rows: Vec<_> = self.rows().into_iter().map(|i| self.render_row(i, window, cx)).collect();
        let rows_at = self.rows_at.clone();
        let list = div()
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(672.))
            .mx_auto()
            .child(
                gpui::canvas(move |bounds, _, _| rows_at.set(bounds), |_, (), _, _| {}).absolute().inset_0(),
            )
            .children(rows)
            .children(self.render_drop(cx));
        let problem = self.problem.clone().map(|problem| {
            let note = div()
                .max_w(px(672.))
                .px(px(12.))
                .py(px(8.))
                .border_1()
                .border_color(colors.warning_default.opacity(0.4))
                .rounded(px(Theme::RADIUS))
                .bg(colors.background_default)
                .text_color(colors.warning_default)
                .shadow(ui::raised_shadow())
                .child(problem);
            div().absolute().left(px(12.)).right(px(12.)).bottom(px(12.)).flex().justify_center().child(note)
        });
        frame
            .on_drag_move::<DraggedSection>(cx.listener(|o, e: &DragMoveEvent<DraggedSection>, _, cx| {
                o.drag = Some(Drag { key: e.drag(cx).key.clone(), pointer: e.event.position });
                cx.notify();
            }))
            .on_drop(cx.listener(|o, _: &DraggedSection, window, cx| o.let_go(window, cx)))
            .child(
                div()
                    .id("outline-list")
                    .track_scroll(&self.scroll)
                    .size_full()
                    .overflow_y_scroll()
                    .px(px(12.))
                    .pt(px(8.))
                    .pb(px(32.))
                    .child(list),
            )
            .child(scrollbar("outline-scrollbar", &self.scroll))
            .children(problem)
    }
}

/// What a drag holds: the section's title and how many sections come along.
#[derive(Clone)]
struct Ghost {
    title: SharedString,
    under: usize,
    /// Where on the row the pointer is. GPUI draws a drag from the row's corner.
    grabbed: Point<Pixels>,
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors();
        div().pl(self.grabbed.x + px(14.)).pt(self.grabbed.y + px(6.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(32.))
                .max_w(px(256.))
                .px(px(12.))
                .border_1()
                .border_color(colors.border_default)
                .rounded(px(Theme::RADIUS_LARGE))
                .bg(colors.background_default)
                .shadow(ui::raised_shadow())
                .text_size(cx.theme().sm())
                .text_color(colors.text_default)
                .child(div().truncate().child(self.title.clone()))
                .when(self.under > 0, |d| {
                    let more = format!("+{}", self.under);
                    d.child(ui::subtle(more, cx).text_size(cx.theme().xs()))
                }),
        )
    }
}

/// The line around the row the keyboard is on.
fn focus_ring(color: Hsla) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: true,
    }
}
