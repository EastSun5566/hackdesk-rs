//! Picks a note of the Templates folder to start a new note from.

use super::{NoteDialogEvent, close_button, surface, title_line};
use crate::assets::Icon;
use crate::palette::{Choose, SelectNext, SelectPrevious};
use crate::scrollbar::scrollbar;
use crate::search::fuzzy::{FuzzySearch, SearchFields};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::ActiveTheme;
use crate::tree::Template;
use crate::ui;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, MouseButton, Render,
    ScrollHandle, SharedString, Subscription, Window, div, prelude::*, px,
};

pub struct TemplatePicker {
    focus_handle: FocusHandle,
    templates: Vec<Template>,
    field: Entity<TextField>,
    _typed: Subscription,
    /// The templates the search finds.
    found: Vec<usize>,
    selected: usize,
    /// The template being read, by id.
    busy: Option<String>,
    scroll: ScrollHandle,
}

impl EventEmitter<NoteDialogEvent> for TemplatePicker {}

impl TemplatePicker {
    pub fn new(templates: Vec<Template>, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| TextField::new("", "Search templates…", cx));
        let typed = cx.subscribe(&field, |this, field, TextFieldEvent::Changed, cx| {
            this.search(field.read(cx).text().trim().to_owned());
            cx.notify();
        });
        let mut picker = Self {
            focus_handle: cx.focus_handle(),
            templates,
            field,
            _typed: typed,
            found: Vec::new(),
            selected: 0,
            busy: None,
            scroll: ScrollHandle::new(),
        };
        picker.search(String::new());
        picker
    }

    /// The titles listed.
    pub fn titles(&self) -> Vec<&str> {
        self.found.iter().map(|i| self.templates[*i].title.as_str()).collect()
    }

    /// The template could not be read, so another one can be chosen.
    pub(crate) fn failed(&mut self, cx: &mut Context<Self>) {
        self.busy = None;
        cx.notify();
    }

    fn search(&mut self, query: String) {
        let fields = self.templates.iter().map(|template| SearchFields {
            primary: vec![template.title.as_str()],
            secondary: vec![template.place.as_str()],
        });
        self.found = match query.is_empty() {
            true => (0..self.templates.len()).collect(),
            false => FuzzySearch::new(fields).search(&query),
        };
        self.selected = 0;
        self.scroll.set_offset(gpui::Point::default());
    }

    fn step(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.busy.is_none() && !self.found.is_empty() {
            self.selected = (self.selected as isize + step).rem_euclid(self.found.len() as isize) as usize;
            self.scroll.scroll_to_item(self.selected);
            cx.notify();
        }
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(template) = self.found.get(index).map(|i| &self.templates[*i]) else { return };
        if self.busy.is_none() {
            self.busy = Some(template.id.clone());
            cx.emit(NoteDialogEvent::UseTemplate(template.id.clone()));
            cx.notify();
        }
    }

    fn render_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.colors().clone();
        let template = &self.templates[self.found[index]];
        let selected = index == self.selected;
        let busy = self.busy.as_ref() == Some(&template.id);
        let icon = match busy {
            true => ui::spinner("reading-template", 16, colors.icon_default),
            false => ui::icon(Icon::FileText, 16, colors.icon_default).into_any_element(),
        };
        let title = if selected { colors.command_selected_title } else { colors.command_item_title };
        let name = SharedString::from(super::shown_title(&template.title).to_owned());
        div()
            .id(("template", index))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .px(px(20.))
            .py(px(6.))
            .text_size(cx.theme().menu())
            .when(selected, |d| d.bg(colors.element_bg_hover))
            .when(self.busy.is_some() && !busy, |d| d.opacity(0.5))
            .child(icon)
            .child(div().flex_1().min_w_0().truncate().text_color(title).child(name))
            .when(!template.place.is_empty(), |d| {
                let place = ui::subtle(template.place.clone(), cx);
                d.child(place.min_w_0().truncate().text_size(cx.theme().xs()).line_height(px(16.)))
            })
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.selected != index && this.busy.is_none() {
                    this.selected = index;
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.choose(index, cx)))
            .into_any_element()
    }
}

impl Focusable for TemplatePicker {
    /// The search box's, so typing goes to it.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for TemplatePicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors().clone();
        let title = title_line(cx).mx(px(16.)).mt(px(16.)).mb(px(8.)).child("New Note from Template");
        let search = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(45.))
            .px(px(20.))
            .border_b_1()
            .border_color(colors.border_subtle)
            .child(ui::icon(Icon::Search, 16, colors.text_subtle))
            .child(div().flex_1().min_w_0().text_size(cx.theme().sm()).child(self.field.clone()));
        let rows = (0..self.found.len()).map(|index| self.render_row(index, cx)).collect::<Vec<_>>();
        let nothing = match self.templates.is_empty() {
            true => "No templates yet. Use Save as Template to add one.",
            false => "No matching templates.",
        };
        let nothing = rows
            .is_empty()
            .then(|| div().py(px(24.)).flex().justify_center().text_size(cx.theme().sm()).child(nothing));
        let list = div()
            .id("templates")
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .max_h(px(320.))
            .flex()
            .flex_col()
            .children(nothing)
            .children(rows);
        surface(&self.focus_handle, cx)
            .key_context("Dialog Palette")
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &Choose, _, cx| this.choose(this.selected, cx)))
            .on_action(cx.listener(|_, _: &crate::palette::Dismiss, _, cx| cx.emit(NoteDialogEvent::Close)))
            .w(px(720.))
            .overflow_hidden()
            .child(title)
            .child(search)
            .child(div().relative().child(list).child(scrollbar("templates-scrollbar", &self.scroll)))
            .child(close_button(cx))
    }
}
