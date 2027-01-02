//! What the pages of the settings dialog are made of: a section is a small heading over a card, and
//! the card's rows hold a label and a control.

use crate::assets::Icon;
use crate::hints::{Control, tab_stop};
use crate::text_field::TextField;
use crate::theme::{ActiveTheme, Theme};
use crate::ui;
use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, Entity, Focusable, FontWeight, IntoElement, KeyDownEvent,
    SharedString, Stateful, Window, div, prelude::*, px,
};
use std::rc::Rc;

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A titled group of settings: a heading over a bordered card, whose rows are ruled off.
pub struct Section {
    title: &'static str,
    description: Option<&'static str>,
    revert: Option<(&'static str, OnClick)>,
    action: Option<AnyElement>,
    rows: Vec<AnyElement>,
}

impl Section {
    pub fn new(title: &'static str) -> Self {
        Self { title, description: None, revert: None, action: None, rows: Vec::new() }
    }

    /// Only the card.
    pub fn untitled() -> Self {
        Self::new("")
    }

    pub fn description(mut self, text: &'static str) -> Self {
        self.description = Some(text);
        self
    }

    /// Puts a button beside the title that sets the group back to its defaults; `says` is its tooltip.
    pub fn revert(
        mut self,
        says: &'static str,
        run: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.revert = Some((says, Box::new(run)));
        self
    }

    /// The group's main action, at the far end of the title.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }

    pub fn row(self, row: impl IntoElement) -> Self {
        self.flush(div().px(px(16.)).py(px(12.)).child(row))
    }

    /// A row that pads itself.
    pub fn flush(mut self, row: impl IntoElement) -> Self {
        self.rows.push(row.into_any_element());
        self
    }

    pub fn flush_all(self, rows: impl IntoIterator<Item = impl IntoElement>) -> Self {
        rows.into_iter().fold(self, Self::flush)
    }

    pub fn render(self, cx: &App) -> AnyElement {
        let colors = cx.colors().clone();
        let revert = self.revert.map(|(says, run)| {
            ui::icon_button(("revert", hash(self.title)), Icon::RotateCcw, 20., 14, true, cx)
                .control(cx)
                .focus_visible(ui::ringed(cx))
                .tooltip(ui::tooltip(says, None))
                .on_click(run)
        });
        let title = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div().font_weight(FontWeight::SEMIBOLD).text_color(colors.text_emphasize).child(self.title),
            )
            .children(revert)
            .children(self.action.map(|action| div().ml_auto().child(action)));
        let rows = self.rows.into_iter().enumerate().map(|(i, row)| {
            div().when(i > 0, |d| d.border_t_1().border_color(colors.border_subtle)).child(row)
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(8.))
            .when(!self.title.is_empty(), |d| {
                d.child(div().child(title).children(self.description.map(|text| caption(text, cx))))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .border_1()
                    .border_color(colors.border_default)
                    .rounded(px(Theme::RADIUS_LARGE))
                    .children(rows),
            )
            .into_any_element()
    }
}

fn hash(text: &str) -> u64 {
    text.bytes().fold(7, |hash, byte| hash.wrapping_mul(31).wrapping_add(byte.into()))
}

/// The small text under a label.
pub fn caption(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_size(cx.theme().xs()).text_color(cx.colors().text_subtle).child(text.into())
}

/// A row's name, with a line about it below.
pub fn label(name: impl Into<SharedString>, about: Option<SharedString>, cx: &App) -> Div {
    div()
        .min_w_0()
        .child(div().font_weight(FontWeight::MEDIUM).child(name.into()))
        .children(about.map(|about| caption(about, cx)))
}

/// A label with its control under it.
pub fn stacked(name: &'static str, control: impl IntoElement, cx: &App) -> Div {
    div().flex().flex_col().gap(px(8.)).child(label(name, None, cx)).child(control)
}

/// A label with something at the row's end.
pub fn beside(
    name: impl Into<SharedString>,
    about: Option<&'static str>,
    end: impl IntoElement,
    cx: &App,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .child(label(name, about.map(Into::into), cx))
        .child(div().flex().flex_none().items_center().child(end))
}

/// An on/off setting. `set` gets the new value.
pub fn switch(
    name: &'static str,
    about: Option<&'static str>,
    on: bool,
    set: impl Fn(bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let control = ui::switch(name, on, cx).control(cx).on_click(move |_, window, cx| set(!on, window, cx));
    beside(name, about, control, cx)
}

/// One choice of several, a row for each. The whole list is one stop for Tab; Up and Down choose.
pub fn radio_list<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &'static [(T, &'static str, Option<&'static str>)],
    chosen: T,
    choose: impl Fn(T, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let focus = window.use_keyed_state(id, cx, |_, cx| cx.focus_handle().tab_index(0).tab_stop(true));
    let focus = focus.read(cx).clone();
    let ringed = focus.is_focused(window) && window.last_input_was_keyboard();
    let choose = Rc::new(choose);
    let colors = cx.colors().clone();
    let last = options.len() - 1;
    let rows = options.iter().enumerate().map(|(i, &(value, name, about))| {
        let choose = choose.clone();
        let checked = value == chosen;
        let round = px(Theme::RADIUS);
        div()
            .id((id, i))
            .flex()
            .gap(px(12.))
            .px(px(16.))
            .py(px(12.))
            .when(i == 0, |d| d.rounded_t(round))
            .when(i == last, |d| d.rounded_b(round))
            .when(i < last, |d| d.border_b_1().border_color(colors.border_subtle))
            .hover(|d| d.bg(colors.background_hover))
            .when(ringed && checked, |d| d.shadow(ui::inner_focus_ring(cx)))
            .child(div().pt(px(2.)).child(ui::radio_dot(checked, cx)))
            .child(label(name, about.map(Into::into), cx))
            .on_click(move |_, window, cx| choose(value, window, cx))
    });
    let at = options.iter().position(|(value, ..)| *value == chosen).unwrap_or(0);
    div()
        .id(id)
        .track_focus(&focus)
        .children(tab_stop(0., cx))
        .children(rows.collect::<Vec<_>>())
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            let next = match event.keystroke.key.as_str() {
                "down" | "right" => (at + 1) % options.len(),
                "up" | "left" => (at + last) % options.len(),
                _ => return,
            };
            cx.stop_propagation();
            choose(options[next].0, window, cx);
        })
        .into_any_element()
}

/// One choice of a few, side by side: `width` pixels each, or as wide as fits. One stop for Tab; Left and
/// Right choose.
#[expect(clippy::too_many_arguments, reason = "a control and how it looks")]
pub fn segments<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &'static [(T, &'static str, Icon)],
    chosen: T,
    width: Option<f32>,
    icon_size: u32,
    choose: impl Fn(T, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let colors = cx.colors().clone();
    let focus = window.use_keyed_state(id, cx, |_, cx| cx.focus_handle().tab_index(0).tab_stop(true));
    let focus = focus.read(cx).clone();
    let ringed = focus.is_focused(window) && window.last_input_was_keyboard();
    let choose = Rc::new(choose);
    let segments = options.iter().map(|&(value, name, icon)| {
        let checked = value == chosen;
        let ink = if checked { colors.text_default } else { colors.text_subtle };
        let choose = choose.clone();
        div()
            .id(name)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .map(|d| match width {
                Some(width) => d.w(px(width)),
                None => d.flex_1(),
            })
            .h(px(28.))
            .rounded(px(Theme::RADIUS_SMALL))
            .text_size(cx.theme().xs())
            .text_color(ink)
            .when(checked, |d| d.bg(colors.background_selected).font_weight(FontWeight::MEDIUM))
            .when(checked && ringed, |d| d.shadow(ui::inner_focus_ring(cx)))
            .when(!checked, |d| d.hover(|d| d.text_color(colors.text_default)))
            .child(ui::icon(icon, icon_size, ink))
            .child(name)
            .on_click(move |_, window, cx| choose(value, window, cx))
    });
    let segments: Vec<_> = segments.collect();
    let at = options.iter().position(|(value, ..)| *value == chosen).unwrap_or(0);
    div()
        .id(id)
        .track_focus(&focus)
        .flex()
        .flex_none()
        .gap(px(2.))
        .p(px(2.))
        .border_1()
        .border_color(colors.border_default)
        .rounded(px(Theme::RADIUS))
        .bg(colors.background_muted)
        .children(tab_stop(-1., cx))
        .children(segments)
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            let next = match event.keystroke.key.as_str() {
                "right" | "down" => (at + 1) % options.len(),
                "left" | "up" => (at + options.len() - 1) % options.len(),
                _ => return,
            };
            cx.stop_propagation();
            choose(options[next].0, window, cx);
        })
}

/// A text box of the dialog, 34 pixels high, with an icon at its start if given one.
pub fn field(field: &Entity<TextField>, icon: Option<Icon>, window: &Window, cx: &App) -> Div {
    let color = cx.colors().icon_default;
    text_box(field, window, cx)
        .flex()
        .items_center()
        .h(px(34.))
        .when(icon.is_some(), |d| d.pl(px(32.)))
        .children(icon.map(|icon| div().absolute().left(px(8.)).top(px(8.)).child(ui::icon(icon, 16, color))))
        .child(div().flex_1().min_w_0().child(field.clone()))
}

/// A text box for more than one line, `height` pixels high.
pub fn text_area(field: &Entity<TextField>, height: f32, window: &Window, cx: &App) -> Div {
    text_box(field, window, cx).h(px(height)).py(px(8.)).child(field.clone())
}

/// The box around a [`TextField`].
fn text_box(field: &Entity<TextField>, window: &Window, cx: &App) -> Div {
    let colors = cx.colors();
    let focused = field.focus_handle(cx).is_focused(window);
    div()
        .relative()
        .w_full()
        .px(px(12.))
        .border_1()
        .border_color(if focused { colors.border_primary_subtler } else { colors.border_default })
        .rounded(px(Theme::RADIUS_SMALL))
        .children(tab_stop(-1., cx))
        // Drawn as a line of its own: a shadow would fill the box, which has no background.
        .when(focused && window.last_input_was_keyboard(), |d| {
            d.child(
                div()
                    .absolute()
                    .inset(px(-2.))
                    .border_1()
                    .border_color(colors.border_primary_subtler)
                    .rounded(px(Theme::RADIUS_SMALL + 1.)),
            )
        })
}

/// The closed box of a list to choose from, 34 pixels high: `shown`, then an icon.
pub fn select_box(
    id: impl Into<ElementId>,
    shown: impl IntoElement,
    icon: AnyElement,
    cx: &App,
) -> Stateful<Div> {
    let colors = cx.colors().clone();
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(34.))
        .w_full()
        .px(px(12.))
        .border_1()
        .border_color(colors.border_default)
        .rounded(px(Theme::RADIUS_SMALL))
        .hover(|d| d.bg(colors.element_bg_hover))
        .control(cx)
        .focus_visible(|d| {
            d.bg(colors.background_default).border_color(colors.border_primary_subtler).shadow(ui::glow(
                colors.border_primary_subtler,
                1.,
                false,
            ))
        })
        .child(div().flex_1().min_w_0().truncate().child(shown))
        .child(icon)
}
