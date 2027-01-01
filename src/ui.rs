//! The app's small set of building blocks, so every view draws buttons, inputs, rows and
//! dialogs the same way. Each is a plain function that returns a styled `div`, coloured from
//! the theme (see [`crate::theme`]); callers add children and handlers as usual:
//!
//! ```ignore
//! ui::button("save", "Save", ButtonKind::Primary, cx)
//!     .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.save(cx)))
//! ```

use crate::assets::Icon;
use crate::theme::{ActiveTheme, Theme};
use crate::tree::{Folder, NoteKind};
use gpui::{
    Animation, AnimationExt, AnyElement, AnyView, App, BoxShadow, Context, Div, ElementId, FontFeatures,
    FontWeight, HighlightStyle, Hsla, IntoElement, MouseButton, MouseDownEvent, ObjectFit, Render,
    RenderImage, SharedString, Stateful, StyleRefinement, StyledText, Svg, Transformation, Window, deferred,
    div, img, percentage, prelude::*, px, rgba, svg,
};
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

/// Digits of the same width, so numbers under each other line up.
pub fn even_digits() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

/// An icon at `size` pixels, in the text colour around it unless given one.
pub fn icon(icon: Icon, size: u32, color: Hsla) -> Svg {
    svg().path(icon.path(size)).size(px(size as f32)).flex_none().text_color(color)
}

/// Turns for as long as something takes.
pub fn spinner(id: impl Into<ElementId>, size: u32, color: Hsla) -> AnyElement {
    turning(id, Icon::LoaderCircle, size, color)
}

/// An icon that turns.
pub fn turning(id: impl Into<ElementId>, shows: Icon, size: u32, color: Hsla) -> AnyElement {
    let turn = Animation::new(Duration::from_secs(1)).repeat();
    icon(shows, size, color)
        .with_animation(id, turn, |icon, turned| {
            icon.with_transformation(Transformation::rotate(percentage(turned)))
        })
        .into_any_element()
}

/// How much a button stands out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// Outlined, for most actions.
    Default,
    /// An outlined one that cannot be used now.
    DefaultDisabled,
    /// Outlined, with quiet text.
    Quiet,
    /// Filled, for the action a dialog is for.
    Primary,
    /// A primary one that cannot be used now.
    PrimaryDisabled,
    /// Filled red, for an action that removes something.
    Danger,
    /// Outlined in red, for a button that asks before it removes something.
    DangerOutline,
    /// Filled in the warning colour, for the safe way out of a problem.
    Warning,
    /// Outlined in the warning colour.
    WarningOutline,
    /// No box until the pointer is over it.
    Ghost,
    /// A ghost one that cannot be used now.
    GhostDisabled,
}

impl ButtonKind {
    /// The kind for a button that can be used, or not.
    pub fn when(self, enabled: bool) -> Self {
        match self {
            _ if enabled => self,
            ButtonKind::Default => ButtonKind::DefaultDisabled,
            ButtonKind::Primary => ButtonKind::PrimaryDisabled,
            ButtonKind::Ghost => ButtonKind::GhostDisabled,
            other => other,
        }
    }
}

/// A button with text, 32 pixels high. With no text, for what is added to it.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    cx: &App,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    button_box(id, kind, cx).children((!label.is_empty()).then_some(label))
}

/// A [`button`] with an icon before its text.
pub fn button_with_icon(
    id: impl Into<ElementId>,
    shows: Icon,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    cx: &App,
) -> Stateful<Div> {
    button_box(id, kind, cx).child(icon(shows, 14, ink(kind, cx))).child(label.into())
}

/// A smaller button in small text: 28 pixels high, or 24.
pub fn small_button(
    id: impl Into<ElementId>,
    shows: Option<Icon>,
    label: impl Into<SharedString>,
    height: f32,
    kind: ButtonKind,
    cx: &App,
) -> Stateful<Div> {
    let (size, gap, padding) = if height < 28. { (12, 4., 6.) } else { (14, 6., 8.) };
    button_box(id, kind, cx)
        .h(px(height))
        .gap(px(gap))
        .px(px(padding))
        .text_size(cx.theme().xs())
        .children(shows.map(|shows| icon(shows, size, ink(kind, cx))))
        .child(label.into())
}

/// A button of a dialog: 38 pixels high, with an icon before its text if given one. With no text, for
/// what is added to it.
pub fn dialog_button(
    id: impl Into<ElementId>,
    shows: Option<Icon>,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    cx: &App,
) -> Stateful<Div> {
    let shows = shows.map(|shows| icon(shows, 16, ink(kind, cx)));
    let label: SharedString = label.into();
    let label = (!label.is_empty()).then_some(label);
    button_box(id, kind, cx).h(px(38.)).px(px(10.)).children(shows).children(label)
}

/// The colour of a button's text and icon.
fn ink(kind: ButtonKind, cx: &App) -> Hsla {
    let colors = cx.colors();
    match kind {
        ButtonKind::Default => colors.text_default,
        ButtonKind::DefaultDisabled => dimmed(colors.element_text_disabled, cx),
        ButtonKind::Quiet | ButtonKind::Ghost => colors.text_subtle,
        ButtonKind::GhostDisabled => dimmed(colors.text_subtle, cx),
        ButtonKind::Primary => colors.primary_solid_foreground,
        ButtonKind::PrimaryDisabled => dimmed(colors.primary_solid_foreground, cx),
        ButtonKind::Danger => colors.destructive_foreground,
        ButtonKind::DangerOutline => colors.destructive_default,
        ButtonKind::Warning => colors.warning_foreground,
        ButtonKind::WarningOutline => colors.text_default,
    }
}

/// A colour mixed with the one behind dialogs' buttons. The button is not see-through itself: its border
/// lies over its background and would show.
fn dimmed(color: Hsla, cx: &App) -> Hsla {
    cx.colors().background_raised.blend(color.opacity(0.65))
}

/// A button that stays pressed, for one of a few choices.
pub fn toggle(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    pressed: bool,
    cx: &App,
) -> Stateful<Div> {
    let colors = cx.colors().clone();
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .h(px(36.))
        .px(px(12.))
        .border_1()
        .border_color(colors.border_default)
        .rounded(px(Theme::RADIUS_SMALL))
        .text_color(if pressed { colors.text_default } else { colors.text_subtle })
        .when(pressed, |d| d.bg(colors.background_selected))
        .when(!pressed, |d| {
            d.hover(|d| {
                d.bg(colors.element_bg_hover)
                    .border_color(colors.element_border_hover)
                    .text_color(colors.text_emphasize)
            })
        })
        .tab_index(0)
        .focus_visible(ringed(cx))
        .child(label.into())
}

fn button_box(id: impl Into<ElementId>, kind: ButtonKind, cx: &App) -> Stateful<Div> {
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
        .focus_visible({
            let filled = matches!(kind, ButtonKind::Primary | ButtonKind::Danger | ButtonKind::Warning);
            let ring = ringed(cx);
            let shadow = focus_ring(cx);
            move |b| if filled { b.shadow(shadow) } else { ring(b) }
        });
    match kind {
        ButtonKind::Default | ButtonKind::Quiet => {
            base.border_color(colors.border_default).text_color(ink(kind, cx)).hover(move |b| {
                b.bg(colors.element_bg_hover)
                    .border_color(colors.element_border_hover)
                    .text_color(colors.text_emphasize)
            })
        }
        ButtonKind::DefaultDisabled => base
            .bg(dimmed(colors.element_bg_disabled, cx))
            .border_color(dimmed(colors.element_border_disabled, cx))
            .text_color(ink(kind, cx)),
        ButtonKind::Primary => base
            .bg(colors.primary_solid)
            .border_color(colors.primary_solid)
            .text_color(colors.primary_solid_foreground)
            .hover(move |b| b.bg(colors.primary_solid_hover).border_color(colors.primary_solid_hover)),
        ButtonKind::PrimaryDisabled => {
            let fill = dimmed(colors.primary_solid, cx);
            base.bg(fill).border_color(fill).text_color(ink(kind, cx))
        }
        ButtonKind::Danger => base
            .bg(colors.destructive_default)
            .border_color(colors.destructive_default)
            .text_color(colors.destructive_foreground)
            .hover(move |b| b.bg(colors.destructive_hover).border_color(colors.destructive_hover)),
        ButtonKind::DangerOutline => base
            .border_color(colors.destructive_default)
            .text_color(colors.destructive_default)
            .hover(move |b| b.bg(colors.destructive_soft)),
        ButtonKind::Warning => base
            .bg(colors.warning_default)
            .border_color(colors.warning_default)
            .text_color(colors.warning_foreground)
            .hover(|b| b.opacity(0.9)),
        ButtonKind::WarningOutline => base
            .border_color(colors.border_warning)
            .text_color(colors.text_default)
            .hover(move |b| b.bg(colors.warning_soft)),
        ButtonKind::Ghost => base
            .border_color(gpui::transparent_black())
            .text_color(colors.text_subtle)
            .hover(move |b| b.bg(colors.element_bg_hover).text_color(colors.text_emphasize)),
        ButtonKind::GhostDisabled => base.border_color(gpui::transparent_black()).text_color(ink(kind, cx)),
    }
}

/// A folder's icon in a list, 14 pixels wide: its emoji with a dot in its colour, or a folder.
pub fn folder_icon(folder: Option<&Folder>, open: bool, cx: &App) -> AnyElement {
    let color = folder.and_then(Folder::rgba).map(rgba);
    let Some(emoji) = folder.and_then(Folder::emoji) else {
        let shows = if open { Icon::FolderOpen } else { Icon::Folder };
        return icon(shows, 14, color.map_or(cx.colors().icon_subtle, Into::into)).into_any_element();
    };
    let dot = |color| div().absolute().right(px(-2.)).bottom(px(-2.)).size(px(6.)).rounded_full().bg(color);
    let emoji = div().text_size(px(14.)).line_height(px(14.)).child(emoji);
    let glyph = div().relative().flex().items_center().justify_center().size(px(16.)).child(emoji);
    div().flex_none().size(px(14.)).child(glyph.m(px(-1.)).children(color.map(dot))).into_any_element()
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

/// The round picture of a person or a team, or their letters without one.
#[derive(Clone)]
pub struct Avatar {
    letters: SharedString,
    picture: Option<Arc<RenderImage>>,
    team: bool,
}

impl Avatar {
    /// The first letters of a person's first and last names.
    pub fn person(name: &str, username: &str, picture: Option<Arc<RenderImage>>) -> Self {
        let name = if name.trim().is_empty() { username } else { name };
        let mut words = name.split_whitespace().filter_map(|word| word.chars().next());
        let first = words.next().unwrap_or('U');
        let letters: String = std::iter::once(first).chain(words.next_back()).collect();
        Self { letters: letters.to_uppercase().into(), picture, team: false }
    }

    pub fn team(name: &str, picture: Option<Arc<RenderImage>>) -> Self {
        let first = name.trim().chars().next().unwrap_or('T');
        Self { letters: first.to_uppercase().to_string().into(), picture, team: true }
    }

    pub fn show(&self, size: f32, cx: &App) -> Div {
        let colors = cx.colors();
        let edge = div().absolute().inset_0().rounded_full().border_1();
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(size))
            .rounded_full()
            .bg(colors.background_selected_solid)
            .text_size(cx.theme().xxs())
            .line_height(px(14.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if self.team { colors.text_subtle } else { colors.text_default })
            .map(|d| match self.picture.clone() {
                Some(picture) => {
                    d.child(img(picture).size(px(size)).rounded_full().object_fit(ObjectFit::Cover))
                }
                None => d.child(self.letters.clone()),
            })
            .child(edge.border_color(gpui::white().opacity(0.1)))
    }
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
        .font_family(cx.theme().key_font())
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
                .children(self.keys.clone().map(|keys| {
                    div().font_family(cx.theme().key_font()).text_color(colors.text_subtle).child(keys)
                })),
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

/// Tailwind's `shadow-lg`. CSS blurs half as much for the same number.
pub fn large_shadow() -> Vec<BoxShadow> {
    let layer = |y: f32, blur: f32, spread: f32| BoxShadow {
        color: gpui::black().opacity(0.1),
        offset: gpui::point(px(0.), px(y)),
        blur_radius: px(blur / 2.),
        spread_radius: px(spread),
        inset: false,
    };
    vec![layer(10., 15., -3.), layer(4., 6., -4.)]
}

/// The dot of a radio button.
pub fn radio_dot(checked: bool, cx: &App) -> Div {
    let colors = cx.colors();
    div()
        .size(px(16.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(if checked { colors.primary_default } else { colors.border_default })
        .bg(colors.background_default)
        .when(checked, |d| d.child(div().size(px(8.)).rounded_full().bg(colors.primary_default)))
}

/// An on/off switch.
pub fn switch(id: impl Into<ElementId>, on: bool, cx: &App) -> Stateful<Div> {
    let colors = cx.colors();
    div()
        .id(id)
        .w(px(36.))
        .h(px(20.))
        .flex_none()
        .p(px(1.))
        .rounded_full()
        .border_1()
        .border_color(if on { colors.primary_solid } else { colors.border_default })
        .bg(if on { colors.primary_solid } else { colors.background_selected })
        .focus_visible(|d| d.shadow(focus_ring(cx)))
        .child(
            div()
                .size(px(16.))
                .rounded_full()
                .bg(colors.background_default)
                .shadow_sm()
                .when(on, |d| d.ml(px(16.))),
        )
}

/// A line of `color` around a box, `width` pixels wide: outside its edge, or inside.
pub fn glow(color: Hsla, width: f32, inside: bool) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color,
        offset: gpui::point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(width),
        inset: inside,
    }]
}

/// The ring around a control that has the keyboard.
pub fn focus_ring(cx: &App) -> Vec<BoxShadow> {
    glow(cx.colors().focus_ring, 2., false)
}

/// The style of a control without a background of its own while it has the keyboard. It gets one: the
/// ring is a shadow, which would show through.
pub fn ringed(cx: &App) -> impl FnOnce(StyleRefinement) -> StyleRefinement + use<> {
    let (ring, behind) = (focus_ring(cx), cx.colors().background_raised);
    move |style| style.bg(behind).shadow(ring)
}

/// A [`focus_ring`] inside the edge, for a control that fills its box.
pub fn inner_focus_ring(cx: &App) -> Vec<BoxShadow> {
    glow(cx.colors().focus_ring, 2., true)
}

/// A heading in small capitals over a list.
pub fn small_heading(text: impl Into<SharedString>, cx: &App) -> Div {
    subtle(text, cx).font_weight(FontWeight::MEDIUM).whitespace_nowrap()
}

/// Such as `Nov 20, 12:00 PM`.
pub fn date(millis: Option<i64>) -> String {
    let time = millis.and_then(|m| jiff::Timestamp::from_millisecond(m).ok());
    let shown = |t: jiff::Timestamp| t.to_zoned(jiff::tz::TimeZone::system()).strftime("%b %-d, %-I:%M %p");
    time.map_or("No date".into(), |t| shown(t).to_string())
}

/// Text with the parts a search matched in bold, in `color`.
pub fn highlighted(text: &str, matched: Vec<Range<usize>>, color: Hsla) -> StyledText {
    let style =
        HighlightStyle { color: Some(color), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    StyledText::new(text.to_owned()).with_highlights(matched.into_iter().map(|range| (range, style)))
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
        .bg(colors.background_raised)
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
    overlay_in(cx.colors().background_overlay, child, near_top, dismiss)
}

/// An [`overlay`] over another one, which is not dimmed.
pub fn second_overlay(
    child: impl IntoElement,
    dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    overlay_in(gpui::transparent_black(), child, false, dismiss)
}

fn overlay_in(
    backdrop: Hsla,
    child: impl IntoElement,
    near_top: bool,
    dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    deferred(
        div()
            .absolute()
            .size_full()
            .flex()
            .justify_center()
            .when(near_top, |d| d.items_start().pt(px(108.)))
            .when(!near_top, |d| d.items_center())
            .bg(backdrop)
            .child(child)
            .on_mouse_down(MouseButton::Left, dismiss),
    )
    .with_priority(1)
    .into_any_element()
}
