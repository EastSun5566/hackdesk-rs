//! The list of installed fonts under a font box, each shown in itself, with a box to filter them or
//! to type a font stack such as `Inter, sans-serif`.

use crate::settings::is_safe_font_stack;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{ActiveTheme, Theme};
use crate::ui;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent,
    Render, ScrollStrategy, SharedString, Subscription, UniformListScrollHandle, Window, anchored, deferred,
    div, prelude::*, px, uniform_list,
};

pub enum FontPickerEvent {
    /// A font stack, as settings keep it.
    Chosen(String),
    Dismissed,
}

pub struct FontPicker {
    filter: Entity<TextField>,
    /// The font stack in use, and the default one.
    current: String,
    default: &'static str,
    installed: Vec<String>,
    /// What the list shows: its text, and the stack it stands for.
    rows: Vec<(SharedString, String)>,
    selected: usize,
    scroll: UniformListScrollHandle,
    _events: Subscription,
}

impl EventEmitter<FontPickerEvent> for FontPicker {}

/// The first font of a stack: what the box shows.
pub fn first_font(stack: &str) -> SharedString {
    let first = stack.split(',').next().unwrap_or_default().trim();
    first.trim_matches(['"', '\'']).to_owned().into()
}

/// A stack for one font, with a generic font of the same kind after it.
fn stack_of(family: &str) -> String {
    let name = family.to_lowercase();
    let fixed = ["mono", "code", "consol", "courier", "menlo", "terminal", "fixed"];
    let fixed = name.split([' ', '-']).any(|word| fixed.iter().any(|start| word.starts_with(start)));
    let rest = if fixed { "ui-monospace, monospace" } else { "system-ui, sans-serif" };
    format!("\"{}\", {rest}", family.replace('"', ""))
}

impl FontPicker {
    pub fn new(current: String, default: &'static str, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| TextField::new("", "Filter fonts or type a font stack", cx));
        let events = cx.subscribe(&filter, |this, _, TextFieldEvent::Changed, cx| this.refresh(cx));
        let installed = cx.text_system().all_font_names();
        // Names that start with a dot are the system's own, not fonts to pick.
        let installed = installed.into_iter().filter(|name| !name.starts_with('.'));
        let mut picker = Self {
            filter,
            current,
            default,
            installed: installed.filter(|name| is_safe_font_stack(&stack_of(name))).collect(),
            rows: Vec::new(),
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            _events: events,
        };
        picker.refresh(cx);
        picker
    }

    /// The picker under the box it is a child of, which must be `relative()`.
    pub fn below(picker: &Entity<Self>) -> AnyElement {
        let floating = anchored().snap_to_window_with_margin(px(4.)).child(picker.clone());
        div()
            .absolute()
            .left_0()
            .top_full()
            .pt(px(6.))
            .child(deferred(floating).with_priority(2))
            .into_any_element()
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let typed = self.filter.read(cx).text().trim().to_owned();
        let query = typed.to_lowercase();
        let matches = |name: &str| name.to_lowercase().contains(&query);
        let fonts: Vec<&String> = self.installed.iter().filter(|name| matches(name)).collect();
        self.rows.clear();
        // What was typed is a stack of its own once it lists fallbacks or matches no font.
        if is_safe_font_stack(&typed) && (typed.contains(',') || fonts.is_empty()) {
            self.rows.push((format!("Use “{typed}”").into(), typed));
        }
        if matches(self.default) {
            let name = format!("{} · Default", first_font(self.default));
            self.rows.push((name.into(), self.default.to_owned()));
        }
        self.rows.extend(fonts.into_iter().map(|name| (name.clone().into(), stack_of(name))));
        self.selected = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some((_, stack)) = self.rows.get(index) {
            cx.emit(FontPickerEvent::Chosen(stack.clone()));
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "enter" => self.choose(self.selected, cx),
            "down" => self.selected = (self.selected + 1).min(self.rows.len().saturating_sub(1)),
            "up" => self.selected = self.selected.saturating_sub(1),
            _ => return,
        }
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }

    fn render_row(&self, index: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let (name, stack) = &self.rows[index];
        let current = *stack == self.current;
        div()
            .id(index)
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .px(px(20.))
            .when(index == self.selected, |d| d.bg(colors.element_bg_hover).text_color(colors.text_emphasize))
            .child(div().flex_1().min_w_0().truncate().font_family(first_font(stack)).child(name.clone()))
            .when(current, |d| d.child(ui::icon(crate::assets::Icon::Check, 16, colors.icon_default)))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.selected != index {
                    this.selected = index;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.choose(index, cx)))
    }
}

impl Focusable for FontPicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.filter.focus_handle(cx)
    }
}

impl Render for FontPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors().clone();
        let count = self.rows.len();
        let list = uniform_list(
            "fonts",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                range.map(|i| this.render_row(i, cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .h(px(32. * count.min(9) as f32));
        div()
            .id("font-picker")
            .occlude()
            .w(px(420.))
            .bg(colors.background_raised)
            .border_1()
            .border_color(colors.border_default)
            .rounded(px(Theme::RADIUS_SMALL))
            .shadow(ui::raised_shadow())
            .font_family(cx.theme().ui_font.clone())
            .text_size(cx.theme().menu())
            .line_height(px(20.))
            .text_color(colors.text_default)
            .on_action(cx.listener(|_, _: &super::CloseSettings, _, cx| cx.emit(FontPickerEvent::Dismissed)))
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(FontPickerEvent::Dismissed)))
            .child(
                div()
                    .px(px(20.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(colors.border_subtle)
                    .child(self.filter.clone()),
            )
            .child(
                div().py(px(6.)).child(list).when(count == 0, |d| {
                    d.child(ui::subtle("No matching fonts.", cx).px(px(20.)).py(px(6.)))
                }),
            )
    }
}
