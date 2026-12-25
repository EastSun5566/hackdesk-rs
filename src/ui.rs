//! The app's small set of building blocks, so every view draws buttons, inputs, rows and
//! dialogs the same way. Each is a plain function that returns a styled `div`, coloured from
//! the theme (see [`crate::theme`]); callers add children and handlers as usual:
//!
//! ```ignore
//! ui::button("save", "Save", ButtonKind::Primary, cx)
//!     .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.save(cx)))
//! ```

use crate::assets::Icon;
use crate::text_field::TextField;
use crate::theme::{ActiveTheme, Theme};
use crate::tree::NoteKind;
use gpui::{
    AnyElement, AnyView, App, BoxShadow, Context, Div, ElementId, Entity, FontWeight, Hsla, IntoElement,
    MouseButton, MouseDownEvent, Render, SharedString, Stateful, Svg, Window, deferred, div, prelude::*, px,
    svg,
};

/// An icon at `size` pixels, in the text colour around it unless given one.
pub fn icon(icon: Icon, size: u32, color: Hsla) -> Svg {
    svg().path(icon.path(size)).size(px(size as f32)).flex_none().text_color(color)
}

/// How much a button stands out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// Outlined, for most actions.
    Default,
    /// Filled, for the action a dialog is for.
    Primary,
    /// Filled red, for an action that removes something.
    Danger,
    /// No box until the pointer is over it.
    Ghost,
}

/// A button with text, 32 pixels high.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    cx: &App,
) -> Stateful<Div> {
    let colors = cx.colors().clone();
    let base = div()
        .id(id)
        .h(px(32.))
        .px(px(8.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .border_1()
        .rounded(px(Theme::RADIUS_SMALL))
        .text_size(cx.theme().sm())
        .line_height(px(20.))
        .child(label.into());
    match kind {
        ButtonKind::Default => {
            base.border_color(colors.border_default).text_color(colors.text_default).hover(move |b| {
                b.bg(colors.element_bg_hover)
                    .border_color(colors.element_border_hover)
                    .text_color(colors.text_emphasize)
            })
        }
        ButtonKind::Primary => base
            .bg(colors.primary_solid)
            .border_color(colors.primary_solid)
            .text_color(colors.primary_solid_foreground)
            .hover(move |b| b.bg(colors.primary_solid_hover).border_color(colors.primary_solid_hover)),
        ButtonKind::Danger => base
            .bg(colors.destructive_default)
            .border_color(colors.destructive_default)
            .text_color(colors.destructive_foreground)
            .hover(move |b| b.bg(colors.destructive_hover).border_color(colors.destructive_hover)),
        ButtonKind::Ghost => base
            .border_color(gpui::transparent_black())
            .text_color(colors.text_subtle)
            .hover(move |b| b.bg(colors.element_bg_hover).text_color(colors.text_emphasize)),
    }
}

/// A note's icon: a page, slides or a book.
pub fn note_icon(kind: NoteKind) -> Icon {
    match kind {
        NoteKind::Note => Icon::FileText,
        NoteKind::Slides => Icon::Presentation,
        NoteKind::Book => Icon::BookOpen,
    }
}

/// A square button that holds only an icon: `size` pixels wide, with an icon of `icon_size`.
/// A disabled one is dimmed and does not react to the pointer.
pub fn icon_button(
    id: impl Into<ElementId>,
    shows: Icon,
    size: f32,
    icon_size: u32,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    let ink = (cx.colors().text_subtle, cx.colors().text_emphasize);
    icon_button_in(id, shows, size, icon_size, enabled, ink, cx)
}

/// An [`icon_button`] in colours of its own: `ink`, and under the pointer.
pub fn icon_button_in(
    id: impl Into<ElementId>,
    shows: Icon,
    size: f32,
    icon_size: u32,
    enabled: bool,
    (ink, emphasized): (Hsla, Hsla),
    cx: &App,
) -> Stateful<Div> {
    let colors = cx.colors().clone();
    let id = id.into();
    let group: SharedString = format!("icon-button-{id}").into();
    div()
        .id(id)
        .group(group.clone())
        .size(px(size))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(if size == 28. { Theme::RADIUS } else { Theme::RADIUS_SMALL }))
        .when(enabled, |b| b.hover(move |b| b.bg(colors.element_bg_hover)))
        .when(!enabled, |b| b.opacity(0.65))
        .child(
            icon(shows, icon_size, ink)
                .when(enabled, |i| i.group_hover(group, move |i| i.text_color(emphasized))),
        )
}

/// A key, as the hint bar and menus show it: `⌘N`.
pub fn key_cap(keys: impl Into<SharedString>, cx: &App) -> Div {
    let colors = cx.colors();
    div()
        .flex_none()
        .px(px(4.))
        .border_1()
        .border_color(colors.border_default)
        .rounded(px(Theme::RADIUS_SMALL))
        .bg(colors.background_default)
        .text_color(colors.text_default)
        .text_size(cx.theme().xxs())
        .line_height(px(16.))
        .child(keys.into())
}

/// A line between groups, or beside buttons.
pub fn separator(cx: &App) -> Div {
    div().flex_none().h(px(1.)).bg(cx.colors().border_subtle)
}

/// A small box that names what is under the pointer, with its keys. Pass it to `.tooltip()`:
/// `.tooltip(ui::tooltip("Save", Some("⌘S".into())))`.
pub fn tooltip(
    text: impl Into<SharedString>,
    keys: Option<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| Tooltip { text: text.clone(), keys: keys.clone() }).into()
}

struct Tooltip {
    text: SharedString,
    keys: Option<SharedString>,
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors();
        // The gap keeps the pointer off the box.
        div().pt(px(4.)).font_family(cx.theme().ui_font.clone()).child(
            div()
                .flex()
                .gap(px(8.))
                .max_w(px(256.))
                .px(px(8.))
                .py(px(4.))
                .bg(colors.background_raised)
                .border_1()
                .border_color(colors.border_default)
                .rounded(px(Theme::RADIUS_SMALL))
                .shadow(raised_shadow())
                .text_size(cx.theme().xs())
                .line_height(px(16.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.text_default)
                .child(self.text.clone())
                .children(self.keys.clone().map(|keys| div().text_color(colors.text_subtle).child(keys))),
        )
    }
}

/// The shadow under menus, tooltips and other floating boxes.
pub fn raised_shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: gpui::black().opacity(0.15),
        offset: gpui::point(px(0.), px(3.)),
        // CSS blurs half as much for the same number.
        blur_radius: px(7.5),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// A one-line text box with its frame.
pub fn input(field: Entity<TextField>, cx: &App) -> Div {
    div()
        .px(px(10.))
        .py(px(6.))
        .border_1()
        .border_color(cx.colors().border_default)
        .rounded(px(Theme::RADIUS))
        .bg(cx.colors().background_default)
        .child(field)
}

/// A row in a list, a menu or the sidebar: padded, highlighted under the pointer, and marked when
/// `selected`.
pub fn list_item(id: impl Into<ElementId>, selected: bool, cx: &App) -> Stateful<Div> {
    let colors = cx.colors();
    let hover = colors.background_hover;
    div()
        .id(id)
        .px(px(8.))
        .py(px(4.))
        .rounded(px(4.))
        .hover(move |d| d.bg(hover))
        .when(selected, |d| d.bg(colors.background_selected_solid))
}

/// A choice among several, drawn as a radio button and its label.
pub fn radio(id: impl Into<ElementId>, label: &'static str, checked: bool, cx: &App) -> Stateful<Div> {
    list_item(id, false, cx)
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(10.))
        .py(px(5.))
        .rounded(px(Theme::RADIUS))
        .child(div().w(px(16.)).child(if checked { "●" } else { "○" }))
        .child(label)
}

/// A titled group of settings or fields.
pub fn section(title: &'static str, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(div().pb(px(4.)).text_size(px(13.)).text_color(cx.colors().text_subtle).child(title))
}

/// A label on the left and its control on the right.
pub fn row(label: &'static str, control: impl IntoElement) -> Div {
    div().flex().items_center().gap(px(16.)).child(div().w(px(120.)).child(label)).child(control)
}

/// Secondary text.
pub fn subtle(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_color(cx.colors().text_subtle).child(text.into())
}

/// The surface of a dialog or a palette: raised, bordered and rounded. Clicks on it stay on it,
/// so they do not reach the backdrop of an [`overlay`].
pub fn panel(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    let colors = cx.colors();
    div()
        .id(id)
        .bg(colors.background_default)
        .border_1()
        .border_color(colors.border_default)
        .rounded(px(Theme::RADIUS_LARGE))
        .shadow_lg()
        .text_size(cx.theme().sm())
        .text_color(colors.text_default)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// Shows `child` above everything, near the top or in the middle, over a dimmed backdrop.
/// Clicking the backdrop runs `dismiss`.
pub fn overlay(
    child: impl IntoElement,
    near_top: bool,
    dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    deferred(
        div()
            .absolute()
            .size_full()
            .flex()
            .justify_center()
            .when(near_top, |d| d.items_start().pt(px(108.)))
            .when(!near_top, |d| d.items_center())
            .bg(cx.colors().background_overlay)
            .child(child)
            .on_mouse_down(MouseButton::Left, dismiss),
    )
    .with_priority(1)
    .into_any_element()
}
