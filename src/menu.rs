//! A menu: a list of actions that opens beside a button or where the pointer is.
//!
//! The view that opens a [`Menu`] keeps it, draws it next to its button with [`Menu::below`] (or
//! at a point with [`Menu::at`]), and drops it on [`Dismiss`]. Arrow keys, Home and End move, Enter
//! runs, Escape closes, and so does a click elsewhere.

use crate::assets::Icon;
use crate::theme::{ActiveTheme, Theme};
use crate::ui;
use gpui::{
    Anchor, AnyElement, App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, KeyBinding, Pixels, Point, Render, SharedString, Window, actions, anchored, deferred, div,
    prelude::*, px,
};
use std::rc::Rc;

actions!(menu, [Next, Previous, First, Last, Choose, Dismiss]);

pub fn bind_keys(cx: &mut App) {
    let menu = Some("Menu");
    cx.bind_keys([
        KeyBinding::new("down", Next, menu),
        KeyBinding::new("up", Previous, menu),
        KeyBinding::new("home", First, menu),
        KeyBinding::new("end", Last, menu),
        KeyBinding::new("enter", Choose, menu),
        KeyBinding::new("space", Choose, menu),
        KeyBinding::new("escape", Dismiss, menu),
        KeyBinding::new("tab", Dismiss, menu),
    ]);
}

type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

/// One line of a menu.
#[derive(Clone)]
pub enum Entry {
    Item(Item),
    Separator,
    /// A heading over the items after it.
    Label(SharedString),
}

#[derive(Clone)]
pub struct Item {
    pub label: SharedString,
    icon: Option<Icon>,
    keys: Option<SharedString>,
    enabled: bool,
    destructive: bool,
    /// Whether a choice is on; it then shows a check instead of an icon.
    checked: Option<bool>,
    run: Handler,
}

impl Item {
    pub fn new(label: impl Into<SharedString>, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self {
            label: label.into(),
            icon: None,
            keys: None,
            enabled: true,
            destructive: false,
            checked: None,
            run: Rc::new(run),
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The keys that do the same.
    pub fn keys(mut self, keys: Option<String>) -> Self {
        self.keys = keys.map(Into::into);
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }
}

impl From<Item> for Entry {
    fn from(item: Item) -> Self {
        Self::Item(item)
    }
}

pub struct Menu {
    focus_handle: FocusHandle,
    entries: Vec<Entry>,
    /// The highlighted item, by its place in `entries`.
    selected: Option<usize>,
}

impl EventEmitter<DismissEvent> for Menu {}

impl Focusable for Menu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Menu {
    /// A menu with the keyboard focus.
    pub fn open(entries: Vec<Entry>, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let menu = cx.new(|cx| Self { focus_handle: cx.focus_handle(), entries, selected: None });
        window.focus(&menu.focus_handle(cx), cx);
        menu
    }

    /// The menu under the element this is a child of, which must be `relative()`: from its left
    /// edge, or up to its right edge with `align_end`.
    pub fn below(menu: &Entity<Self>, align_end: bool) -> AnyElement {
        let (anchor, slot) = match align_end {
            true => (Anchor::TopRight, div().right_0()),
            false => (Anchor::TopLeft, div().left_0()),
        };
        let floating =
            deferred(anchored().anchor(anchor).snap_to_window_with_margin(px(4.)).child(menu.clone()));
        slot.absolute().top_full().pt(px(6.)).child(floating.with_priority(2)).into_any_element()
    }

    /// The menu over the element this is a child of, which must be `relative()`, from its left edge.
    pub fn above(menu: &Entity<Self>) -> AnyElement {
        let floating = anchored().anchor(Anchor::BottomLeft).snap_to_window_with_margin(px(4.));
        let floating = deferred(floating.child(menu.clone())).with_priority(2);
        div().absolute().left(px(8.)).top(px(4.)).child(floating).into_any_element()
    }

    /// The menu with its corner at `position` in the window.
    pub fn at(menu: &Entity<Self>, position: Point<Pixels>) -> AnyElement {
        let floating = anchored().position(position).snap_to_window_with_margin(px(4.)).child(menu.clone());
        deferred(floating).with_priority(2).into_any_element()
    }

    /// The items' names, top to bottom.
    pub fn labels(&self) -> Vec<SharedString> {
        self.items().map(|(_, item)| item.label.clone()).collect()
    }

    fn items(&self) -> impl DoubleEndedIterator<Item = (usize, &Item)> {
        self.entries.iter().enumerate().filter_map(|(i, entry)| match entry {
            Entry::Item(item) => Some((i, item)),
            _ => None,
        })
    }

    fn enabled(&self) -> Vec<usize> {
        self.items().filter(|(_, item)| item.enabled).map(|(i, _)| i).collect()
    }

    fn step(&mut self, step: isize, cx: &mut Context<Self>) {
        let enabled = self.enabled();
        if enabled.is_empty() {
            return;
        }
        let at = self.selected.and_then(|selected| enabled.iter().position(|i| *i == selected));
        let next = match at {
            Some(at) => (at as isize + step).rem_euclid(enabled.len() as isize) as usize,
            None if step > 0 => 0,
            None => enabled.len() - 1,
        };
        self.selected = Some(enabled[next]);
        cx.notify();
    }

    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Entry::Item(item)) = self.entries.get(index) else { return };
        if !item.enabled {
            return;
        }
        let run = item.run.clone();
        cx.emit(DismissEvent);
        // Once the menu is gone and focus is back where it was, so the action can move it.
        window.defer(cx, move |window, cx| run(window, cx));
    }

    fn render_item(&self, index: usize, item: &Item, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let selected = self.selected == Some(index);
        let (text, icon) = match item.destructive {
            true => (colors.destructive_default, colors.destructive_default),
            false if selected => (colors.text_emphasize, colors.icon_default),
            false => (colors.text_default, colors.icon_default),
        };
        let mark = match (item.checked, item.icon) {
            (Some(true), _) => Some(ui::icon(Icon::Check, 16, colors.icon_default).into_any_element()),
            (Some(false), _) => Some(div().size(px(16.)).flex_none().into_any_element()),
            (None, shows) => shows.map(|shows| ui::icon(shows, 16, icon).into_any_element()),
        };
        div()
            .id(("item", index))
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(20.))
            .py(px(6.))
            .text_color(text)
            .when(selected, |d| d.bg(colors.element_bg_hover))
            .when(!item.enabled, |d| d.opacity(0.5))
            .children(mark)
            .child(item.label.clone())
            .when_some(item.keys.clone(), |d, keys| {
                d.child(
                    div()
                        .ml_auto()
                        .pl(px(16.))
                        .text_size(cx.theme().xs())
                        .text_color(colors.text_subtler)
                        .font_family(cx.theme().key_font())
                        .child(keys),
                )
            })
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                let enabled = matches!(&this.entries[index], Entry::Item(item) if item.enabled);
                if this.selected != Some(index) && enabled {
                    this.selected = Some(index);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.choose(index, window, cx)))
    }
}

impl Render for Menu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors().clone();
        let entries = self.entries.clone();
        let rows = entries.iter().enumerate().map(|(i, entry)| match entry {
            Entry::Item(item) => self.render_item(i, item, cx).into_any_element(),
            Entry::Separator => div().h(px(1.)).my(px(6.)).bg(colors.border_default).into_any_element(),
            Entry::Label(label) => div()
                .px(px(20.))
                .py(px(8.))
                .text_size(cx.theme().xs())
                .line_height(px(16.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(colors.text_subtle)
                .child(label.clone())
                .into_any_element(),
        });
        let rows: Vec<AnyElement> = rows.collect();
        div()
            .id("menu")
            .key_context("Menu")
            .track_focus(&self.focus_handle)
            .occlude()
            .on_action(cx.listener(|this, _: &Next, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &Previous, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| {
                this.selected = None;
                this.step(1, cx);
            }))
            .on_action(cx.listener(|this, _: &Last, _, cx| {
                this.selected = None;
                this.step(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &Choose, window, cx| {
                if let Some(selected) = this.selected {
                    this.choose(selected, window, cx);
                }
            }))
            .on_action(cx.listener(|_, _: &Dismiss, _, cx| cx.emit(DismissEvent)))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .min_w(px(208.))
            .max_h(px(600.))
            .overflow_y_scroll()
            .py(px(6.))
            .bg(colors.background_raised)
            .border_1()
            .border_color(colors.border_default)
            .rounded(px(Theme::RADIUS_SMALL))
            .shadow(ui::raised_shadow())
            .font_family(cx.theme().ui_font.clone())
            .text_size(cx.theme().menu())
            .line_height(px(20.))
            .text_color(colors.text_default)
            .children(rows)
    }
}
