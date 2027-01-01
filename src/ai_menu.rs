//! The menu of what AI can do with a passage: the user's commands, HackDesk's own, or what is typed.

use crate::ai::{Action, Ai, Request};
use crate::assets::Icon;
use crate::search::command_score::command_score;
use crate::settings::AiCommand;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{ActiveTheme, Theme};
use crate::{scrollbar, ui};
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyBinding, MouseButton, Render, ScrollHandle, Subscription, Window, actions, div, prelude::*, px,
};
use hackdesk_ai::prompts::MAX_INSTRUCTION;

actions!(ai_menu, [SelectPrevious, SelectNext, Choose, Dismiss]);

pub(crate) fn bind_keys(cx: &mut App) {
    let menu = Some("AiMenu");
    cx.bind_keys([
        KeyBinding::new("up", SelectPrevious, menu),
        KeyBinding::new("down", SelectNext, menu),
        // cmdk's own keys.
        KeyBinding::new("ctrl-p", SelectPrevious, menu),
        KeyBinding::new("ctrl-n", SelectNext, menu),
        KeyBinding::new("ctrl-k", SelectPrevious, menu),
        KeyBinding::new("ctrl-j", SelectNext, menu),
        KeyBinding::new("enter", Choose, menu),
        KeyBinding::new("escape", Dismiss, menu),
    ]);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub group: &'static str,
    pub label: String,
    pub request: Request,
}

/// What the menu lists for what is typed: the user's commands and then the built-in
/// ones, each with the best match first, and then the typed words themselves as a request. `whole`: it is about the whole note.
pub fn items(typed: &str, commands: &[AiCommand], language: &str, whole: bool) -> Vec<Item> {
    let score = |item: &str, keywords: &[&str]| match typed {
        "" => 1.,
        typed => command_score(item, keywords, typed),
    };
    let saved = commands.iter().map(|command| {
        let item =
            Item { group: "Your commands", label: command.name.clone(), request: Request::saved(command) };
        (score(&format!("{} {}", command.name, command.id), &[&command.name]), item)
    });
    let group = if whole { "Edit the whole note" } else { "Edit the selection" };
    let own = Action::MENU.into_iter().map(|action| {
        let label = match action {
            Action::Translate => format!("Translate to {language}"),
            _ => action.label().to_owned(),
        };
        (score(&label, action.keywords()), Item { group, label, request: Request::new(action) })
    });
    let mut groups = [saved.collect::<Vec<_>>(), own.collect()];
    for group in &mut groups {
        group.retain(|(score, _)| *score > 0.);
        group.sort_by(|(a, _), (b, _)| b.total_cmp(a));
    }
    let mut items: Vec<Item> = groups.into_iter().flatten().map(|(_, item)| item).collect();

    let instruction: String = typed.trim().chars().take(MAX_INSTRUCTION).collect();
    if !instruction.is_empty() {
        let label = format!("Ask AI: {instruction}");
        items.push(Item { group: "Your request", label, request: Request::typed(instruction) });
    }
    items
}

const SEARCH_HEIGHT: f32 = 45.;
/// The height of an item, and of a heading.
const ROW_HEIGHT: f32 = 32.;
/// A longer list scrolls.
const LIST_HEIGHT: f32 = 300.;

pub enum AiMenuEvent {
    Chose(Request),
    Dismissed,
}

pub struct AiMenu {
    ai: Entity<Ai>,
    whole: bool,
    field: Entity<TextField>,
    pub items: Vec<Item>,
    pub selected: usize,
    scroll: ScrollHandle,
    _events: [Subscription; 2],
}

impl EventEmitter<AiMenuEvent> for AiMenu {}

impl AiMenu {
    pub fn new(ai: Entity<Ai>, whole: bool, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| TextField::new("", "Ask AI or pick a command…", cx));
        let events = [
            cx.subscribe(&field, |this, _, TextFieldEvent::Changed, cx| this.refresh(cx)),
            cx.observe(&ai, |this, _, cx| this.refresh(cx)),
        ];
        let scroll = ScrollHandle::new();
        let mut menu = Self { ai, whole, field, items: Vec::new(), selected: 0, scroll, _events: events };
        menu.refresh(cx);
        menu
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let settings = self.ai.read(cx).settings();
        let typed = self.field.read(cx).text();
        self.items = items(typed, &settings.custom_commands, &settings.translate_language, self.whole);
        self.selected = 0;
        self.scroll.set_offset(gpui::Point::default());
        cx.notify();
    }

    fn step(&mut self, step: isize, cx: &mut Context<Self>) {
        let count = self.items.len() as isize;
        if count == 0 {
            return;
        }
        self.selected = (self.selected as isize + step).rem_euclid(count) as usize;
        // Headings are children of the list too.
        let headings = (0..=self.selected).filter(|i| self.starts_group(*i)).count();
        self.scroll.scroll_to_item(if self.selected == 0 { 0 } else { self.selected + headings });
        cx.notify();
    }

    /// How high it is, as it is drawn: the search row, the list and the footer, in a border.
    pub fn height(&self) -> f32 {
        SEARCH_HEIGHT + self.rows_height().min(LIST_HEIGHT) + 29. + 2.
    }

    /// How high the items and their headings are together.
    fn rows_height(&self) -> f32 {
        let headings = (0..self.items.len()).filter(|i| self.starts_group(*i)).count();
        (self.items.len() + headings) as f32 * ROW_HEIGHT
    }

    fn starts_group(&self, index: usize) -> bool {
        index == 0 || self.items[index].group != self.items[index - 1].group
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(item) = self.items.get(index) {
            cx.emit(AiMenuEvent::Chose(item.request.clone()));
        }
    }

    fn render_item(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.colors();
        let item = &self.items[index];
        let selected = index == self.selected;
        let ink = if selected { colors.text_emphasize } else { colors.text_default };
        let typed = item.request.is_typed();
        div()
            .id(("ai-item", index))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(ROW_HEIGHT))
            .px(px(20.))
            .text_size(cx.theme().menu())
            .text_color(ink)
            .when(selected, |d| d.bg(colors.element_bg_hover))
            .children(typed.then(|| ui::icon(Icon::Sparkles, 16, colors.icon_default)))
            .child(div().min_w_0().truncate().child(item.label.clone()))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.selected != index {
                    this.selected = index;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.choose(index, cx)))
            .into_any_element()
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let ai = self.ai.read(cx);
        let name = ai.provider().map_or("No provider", |provider| provider.title());
        let several = ai.providers().len() > 1;
        let provider =
            div().id("ai-provider").child(if several { format!("{name} ⇄") } else { name.into() });
        let provider = provider.when(several, |d| {
            d.px(px(4.))
                .rounded(px(Theme::RADIUS_SMALL))
                .cursor_pointer()
                .hover(|style| style.bg(colors.background_selected).text_color(colors.text_default))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.ai.update(cx, |ai, cx| ai.switch_provider(cx));
                }))
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .px(px(12.))
            .py(px(6.))
            .border_t_1()
            .border_color(colors.border_default)
            .text_size(cx.theme().xs())
            .line_height(px(16.))
            .text_color(colors.text_subtle)
            .child(provider)
            .child("Esc to close")
    }
}

impl Focusable for AiMenu {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for AiMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors().clone();
        let search = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(SEARCH_HEIGHT))
            .px(px(20.))
            .border_b_1()
            .border_color(colors.border_subtle)
            .child(ui::icon(Icon::Search, 16, colors.text_subtle))
            .child(div().flex_1().min_w_0().text_size(cx.theme().sm()).child(self.field.clone()));
        let scrolls = self.rows_height() > LIST_HEIGHT;
        let mut list = div()
            .id("ai-items")
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .max_h(px(LIST_HEIGHT))
            .when(scrolls, |d| d.pr(scrollbar::gutter(cx)));
        for index in 0..self.items.len() {
            if self.starts_group(index) {
                let heading = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(ROW_HEIGHT))
                    .px(px(20.))
                    .text_size(cx.theme().xs())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.text_subtle);
                list = list.child(heading.child(self.items[index].group));
            }
            list = list.child(self.render_item(index, cx));
        }
        let bar = scrolls.then(|| scrollbar::scrollbar("ai-scrollbar", &self.scroll));
        let list = div().relative().child(list).children(bar);
        div()
            .id("ai-menu")
            .key_context("AiMenu")
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &Choose, _, cx| this.choose(this.selected, cx)))
            .on_action(cx.listener(|_, _: &Dismiss, _, cx| cx.emit(AiMenuEvent::Dismissed)))
            .occlude()
            // A press on what takes no keyboard leaves it in the search box.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .w(px(384.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(Theme::RADIUS_LARGE))
            .border_1()
            .border_color(colors.border_default)
            .bg(colors.background_default)
            .shadow(ui::large_shadow())
            .text_color(colors.text_default)
            .child(div().bg(colors.background_raised).child(search).child(list))
            .child(self.render_footer(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::AiDelivery;

    fn labels(typed: &str) -> Vec<Vec<String>> {
        let command = AiCommand {
            id: "6b6a1c1e-0000-4000-8000-000000000001".into(),
            name: "List the to-dos".into(),
            prompt: "List what is left to do.".into(),
            delivery: AiDelivery::InsertBelow,
        };
        let items = items(typed, &[command], "English", false);
        let groups = items.chunk_by(|a, b| a.group == b.group);
        groups.map(|group| group.iter().map(|item| item.label.clone()).collect()).collect()
    }

    // The orders are those HackDesk shows.
    #[test]
    fn what_matches_best_comes_first() {
        assert_eq!(labels("").iter().map(Vec::len).collect::<Vec<_>>(), [1, 8]);
        assert_eq!(
            labels("s"),
            [
                vec!["List the to-dos"],
                vec![
                    "Summarize",
                    "Fix spelling & grammar",
                    "Make shorter",
                    "Clean up dictation",
                    "Improve writing",
                    "Translate to English"
                ],
                vec!["Ask AI: s"]
            ]
        );
        assert_eq!(
            labels("sh"),
            [
                vec!["List the to-dos"],
                vec!["Make shorter", "Improve writing", "Translate to English", "Clean up dictation"],
                vec!["Ask AI: sh"]
            ]
        );
        assert_eq!(labels("sho"), [["List the to-dos"], ["Make shorter"], ["Ask AI: sho"]]);
        assert_eq!(labels("translate"), [["Translate to English"], ["Ask AI: translate"]]);
        assert_eq!(labels("zzz"), [["Summarize"], ["Ask AI: zzz"]]);
        assert_eq!(labels("the to"), [["List the to-dos"], ["Ask AI: the to"]]);
    }
}
