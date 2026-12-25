//! The completion menu under the word being typed. [`Menu`] has its state; this draws it like
//! HackDesk's other menus.

use super::{CloseCompletions, Editor, ShowCompletions};
use crate::completion::Menu;
use crate::document::completions;
use crate::scrollbar::{self, scrollbar};
use crate::theme::{ActiveTheme, Theme};
use crate::ui;
use gpui::{
    Anchor, App, Bounds, Context, CursorStyle, FontWeight, HighlightStyle, IntoElement, ListSizingBehavior,
    MouseButton, ScrollStrategy, SharedString, StyledText, Window, anchored, deferred, div, prelude::*, px,
    size, uniform_list,
};

/// How many of the options decide the menu's width: those HackDesk draws at first.
const MEASURED: usize = 100;
/// The menu is at most 16rem high, with 6 px above and below its rows.
const HEIGHT: f32 = 256.;
const PADDING: f32 = 6.;

impl Editor {
    /// There are none in a table's cell.
    pub(super) fn show_completions(&mut self, _: &ShowCompletions, _: &mut Window, cx: &mut Context<Self>) {
        if self.cell.is_some() {
            return;
        }
        self.ask_completions(true, cx);
        cx.notify();
    }
    pub(super) fn close_completions(&mut self, _: &CloseCompletions, _: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    /// Applies the picked option. Some options lead on to more, like `{%hackmd ` to notes.
    pub(super) fn accept(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else { return };
        let source = self.host.clone();
        let applied = completions::apply(&mut self.doc, menu.chosen(), &*source(cx));
        self.changed(w, cx);
        if applied.reopen {
            self.ask_completions(true, cx);
        }
    }

    /// Opens the menu if any source has something for the text before the cursor.
    pub(super) fn ask_completions(&mut self, explicit: bool, cx: &App) {
        let source = self.host.clone();
        self.menu = Menu::open(&self.doc.text, self.doc.cursor(), explicit, &*source(cx));
    }

    /// Filters `menu` again after the text changed.
    pub(super) fn refresh_completions(&mut self, menu: Menu, cx: &App) {
        let source = self.host.clone();
        self.menu = menu.refresh(&self.doc.text, self.doc.cursor(), &*source(cx));
    }

    /// Offers other forms for a web address that was just pasted: a link with a title, or a card.
    pub(super) fn offer_paste_formats(&mut self, pasted: &str, cx: &App) {
        let (text, end) = (&self.doc.text, self.doc.cursor());
        let Some(url) = completions::Paste::url_in(pasted).filter(|url| text[..end].ends_with(url)) else {
            return;
        };
        let start = end - url.len();
        if completions::in_code_or_front_matter(text, start) {
            return;
        }
        let paste = completions::Paste { url: url.to_owned(), range: start..end };
        let source = self.host.clone();
        let title = source(cx).title_for_url(url);
        self.menu = completions::paste_formats(text, &paste, title.as_deref())
            .and_then(|formats| Menu::offer(formats, text, end));
    }

    fn click_option(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.menu {
            menu.selected = index;
            self.accept(w, cx);
        }
    }

    /// Brings the picked option into view.
    pub(super) fn show_option(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = &self.menu {
            self.menu_scroll.scroll_to_item(menu.selected, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// The menu, hung under the start of the word it completes, or over it if there is no room.
    pub(super) fn render_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let colors = cx.colors().clone();
        let menu = self.menu.as_ref()?;
        let (caret, caret_height) = self.caret_position(menu.anchor())?;
        let rem = f32::from(cx.theme().sm()) / 14.;
        // 6 px above and below text of 1.2 lines.
        let row = 27.6 * rem;
        let letters = |c: &completions::Completion| {
            c.display_label.as_ref().unwrap_or(&c.label).chars().count() + c.detail.chars().count()
        };
        let widest = (0..menu.items.len().min(MEASURED)).max_by_key(|i| letters(&menu.items[*i].completion));
        let (content, room) = (row * menu.items.len() as f32, HEIGHT * rem - 2. * PADDING);
        let rows = uniform_list(
            "completions",
            menu.items.len(),
            cx.processor(move |editor, range: std::ops::Range<usize>, _, cx| {
                range.filter_map(|i| editor.render_option(i, row, cx)).collect::<Vec<_>>()
            }),
        )
        .with_width_from_item(widest)
        .with_sizing_behavior(ListSizingBehavior::Infer)
        .track_scroll(&self.menu_scroll)
        .h(px(content.min(room)));
        let scrolls = content > room;
        let menu = div()
            .occlude()
            .relative()
            .min_w(px(252.))
            .max_w(px(600.))
            .py(px(PADDING))
            .when(scrolls, |menu| menu.pr(scrollbar::gutter(cx)))
            .bg(colors.background_raised)
            .border_1()
            .border_color(colors.border_default)
            .rounded(px(Theme::RADIUS_SMALL))
            .shadow(ui::raised_shadow())
            .font_family(cx.theme().ui_font.clone())
            .text_size(px(13. * rem))
            .line_height(px(15.6 * rem))
            .text_color(colors.text_default)
            .cursor(CursorStyle::Arrow)
            .child(rows)
            .child(scrollbar("completions-scrollbar", &self.menu_scroll.0.borrow().base_handle));
        let word = Bounds::new(caret, size(px(0.), caret_height));
        Some(deferred(anchored().attach(word, Anchor::BottomLeft).child(menu)))
    }

    fn render_option(
        &self,
        i: usize,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let menu = self.menu.as_ref()?;
        let item = menu.items.get(i)?;
        let selected = i == menu.selected;
        let colors = cx.colors();
        let label = item.completion.display_label.as_ref().unwrap_or(&item.completion.label);
        let bold = HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
        let label = StyledText::new(SharedString::from(label.clone()))
            .with_highlights(item.matched.iter().map(|r| (r.clone(), bold)));
        let detail = SharedString::from(item.completion.detail.clone());
        let row = div()
            .id(i)
            .w_full()
            .h(px(height))
            .px(px(20.))
            .flex()
            .items_center()
            .gap(px(12.))
            .when(selected, |row| row.bg(colors.element_bg_hover).text_color(colors.text_emphasize))
            .child(div().flex_none().whitespace_nowrap().child(label))
            .child(
                div()
                    .ml_auto()
                    .flex_none()
                    .max_w(px(280.))
                    .truncate()
                    .text_size(cx.theme().xs())
                    .text_color(if selected { colors.text_subtle } else { colors.text_subtler })
                    .child(detail),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |editor, _, w, cx| {
                    cx.stop_propagation();
                    editor.click_option(i, w, cx);
                }),
            );
        Some(row)
    }
}
