//! Reading a note as a book: its headings and bulleted links are a table of contents, shown left of
//! the note, and its chapters open one after another in the same tab.
//!
//! - A workspace has one open book, read in the tab it was opened in. The same note in another tab
//!   is a note like any other. Closing the tab closes the book.
//! - A note HackMD publishes as a book opens as one by itself, once each time the user turns to it.
//! - The contents follow what is saved to the book.

use super::{ToastKind, Workbench};
use crate::assets::Icon;
use crate::editor::Embed;
use crate::scrollbar::{self, scrollbar};
use crate::search::book::{Book, BookNode, parse_book};
use crate::search::{LinkKind, LinkTarget};
use crate::theme::{ActiveTheme, Theme};
use crate::tree::NoteKind;
use crate::ui::{self, ButtonKind};
use gpui::{
    AnyElement, Context, FocusHandle, FontWeight, IntoElement, KeyDownEvent, ScrollHandle, SharedString,
    Stateful, Window, div, prelude::*, px,
};
use hackdesk_workspace::{Identity, Note, Tab, TabId};
use url::Url;

/// How wide the contents are.
const WIDTH: f32 = 256.;

pub(super) struct OpenBook {
    note: Identity,
    pub title: SharedString,
    /// The tab it is read in, which its chapters turn.
    tab: TabId,
    /// The text `contents` were read from.
    text: String,
    contents: Book,
    /// The note each chapter opens, once known.
    chapter_notes: Vec<Option<Identity>>,
    /// The chapter opened last. It is the current one when the book lists its note twice.
    last_chapter: Option<usize>,
    /// The user hid the contents. They show again when the book changes or is opened again.
    pub hidden: bool,
    scroll: ScrollHandle,
    /// The rows of the contents: the book itself, then its chapters.
    rows: Vec<FocusHandle>,
}

/// Where the note of a tab is in the open book.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BookPlace {
    /// It is the book itself.
    Contents,
    Chapter(usize),
}

/// A chapter being opened: what its link leads to is shown in the book's tab.
#[derive(Clone)]
pub(super) struct ChapterLink {
    tab: TabId,
    index: usize,
    target: String,
}

impl Workbench {
    /// The open book, if the tab it is read in is still there.
    pub(super) fn book(&self) -> Option<&OpenBook> {
        self.desk.book.as_ref().filter(|book| self.desk.tabs.tab(book.tab).is_some())
    }

    pub(super) fn book_place(&self, tab: &Tab) -> Option<BookPlace> {
        let book = self.book().filter(|book| book.tab == tab.id)?;
        let note = tab.note()?;
        if *note == book.note {
            return Some(BookPlace::Contents);
        }
        let is_it = |index: &usize| book.chapter_notes[*index].as_ref() == Some(note);
        let chapter = book.last_chapter.filter(is_it);
        chapter.or_else(|| (0..book.chapter_notes.len()).find(is_it)).map(BookPlace::Chapter)
    }

    /// Opens the active note as a book, in its tab.
    pub(super) fn open_as_book(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.desk.tabs.active_tab().map(|tab| tab.id) else { return };
        self.read_book(tab, cx);
    }

    /// Opens a book the user turned to, and brings the contents of the open one in line with its text.
    pub(super) fn follow_book(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.desk.tabs.active_tab() else { return self.desk.turned_to = None };
        let (id, note) = (tab.id, tab.note().cloned());
        let text = self.desk.saved(tab).map(|saved| &saved.text);
        if note.is_some() && text.is_none() {
            // Its text is still being read.
            return;
        }
        let open = self.book().filter(|book| Some(&book.note) == note.as_ref());
        let changed = open.filter(|book| Some(&book.text) != text).map(|book| book.tab);
        let is_open = open.is_some();
        let turned = self.desk.turned_to != note;
        let is_book = |note: &Identity| self.tree.kind(&note.id) == NoteKind::Book;
        let opens = turned && !is_open && note.as_ref().is_some_and(is_book);
        self.desk.turned_to = note;
        if let Some(tab) = changed.or(opens.then_some(id)) {
            self.read_book(tab, cx);
        }
    }

    /// Makes the active note the open book, read in `tab`.
    fn read_book(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let Some(active) = self.desk.tabs.active_tab() else { return };
        let (Some(note), Some(saved)) = (active.note().cloned(), self.desk.saved(active)) else { return };
        let title =
            if active.title.is_empty() { "Untitled book".into() } else { active.title.clone().into() };
        let text = saved.text.clone();
        let contents = parse_book(&text);
        let before = self.desk.book.take().filter(|book| book.note == note);
        // What is known about chapters whose links did not change stays known.
        let known = |target: &str| {
            let book = before.as_ref()?;
            let same = book.contents.chapters.iter().position(|chapter| chapter.target == target)?;
            book.chapter_notes[same].clone()
        };
        let mut chapter_notes = Vec::new();
        for chapter in &contents.chapters {
            let found = if chapter.new_tab { None } else { self.chapter_note(&note, &chapter.target) };
            chapter_notes.push(found.or_else(|| known(&chapter.target)));
        }
        let last_chapter =
            before.as_ref().and_then(|book| book.contents.same_chapter(book.last_chapter?, &contents));
        let row = |_| cx.focus_handle().tab_index(0).tab_stop(true);
        self.desk.book = Some(OpenBook {
            title,
            tab,
            rows: (0..=contents.chapters.len()).map(row).collect(),
            contents,
            chapter_notes,
            last_chapter,
            text,
            hidden: false,
            scroll: before.map(|book| book.scroll).unwrap_or_default(),
            note,
        });
        cx.notify();
    }

    /// The address a chapter's link leads to. On HackMD, links are relative to the book's own address.
    fn chapter_target(&self, book: &Identity, target: &str) -> String {
        let base = self.hackmd_note(&book.id).and_then(|note| Url::parse(&note.url()).ok());
        base.and_then(|base| base.join(target).ok()).map_or_else(|| target.into(), Into::into)
    }

    /// The note a chapter opens, if it is known on this computer.
    fn chapter_note(&self, book: &Identity, target: &str) -> Option<Identity> {
        let target = self.chapter_target(book, target);
        Some(match self.resolve(&target, LinkKind::Url, Some(book.id.clone()))? {
            LinkTarget::Local { vault_id, note_id, .. } => Identity::new("vault", Some(&vault_id), &note_id),
            LinkTarget::Hackmd { team_path, note_id, .. } => {
                Identity::new("hackmd", team_path.as_deref(), &note_id)
            }
        })
    }

    pub(super) fn open_chapter(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(book) = self.book() else { return };
        let Some(chapter) = book.contents.chapters.get(index) else { return };
        let target = self.chapter_target(&book.note, &chapter.target);
        if chapter.new_tab {
            return cx.open_url(&target);
        }
        let link = ChapterLink { tab: book.tab, index, target: chapter.target.clone() };
        let from = Some(book.note.id.clone());
        self.follow_link(Embed { kind: LinkKind::Url, target }, from, Some(link), window, cx);
    }

    /// Shows a chapter's note in the book's tab. Returns whether it could: the book may have been
    /// closed, or changed, while the note was looked for.
    pub(super) fn turn_to(&mut self, chapter: &ChapterLink, note: &Note) -> bool {
        let tabs = &self.desk.tabs;
        let is_open = |book: &&mut OpenBook| book.tab == chapter.tab && tabs.tab(book.tab).is_some();
        let Some(book) = self.desk.book.as_mut().filter(is_open) else { return false };
        if book.contents.chapters.get(chapter.index).is_none_or(|c| c.target != chapter.target) {
            return false;
        }
        book.chapter_notes[chapter.index] = Some(note.identity.clone());
        book.last_chapter = Some(chapter.index);
        self.desk.tabs.open_in_place(note, None, Some(chapter.tab));
        true
    }

    /// Opens the chapter before or after the one shown. After the book itself comes the first one.
    pub(super) fn open_adjacent_chapter(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let index = match self.desk.tabs.active_tab().and_then(|tab| self.book_place(tab)) {
            None => return self.notice(ToastKind::Info, "Open a book and one of its chapters first.", cx),
            Some(BookPlace::Contents) => (step > 0).then_some(0),
            Some(BookPlace::Chapter(at)) => at.checked_add_signed(step),
        };
        if let Some(index) = index {
            self.open_chapter(index, window, cx);
        }
    }

    /// Turns the book's tab back to the book.
    fn open_book_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(book) = self.book() else { return };
        let (identity, title, tab) = (book.note.clone(), book.title.clone(), book.tab);
        let note = self.note(&identity.id).unwrap_or_else(|| Note::new(identity, &title));
        self.desk.tabs.open_in_place(&note, None, Some(tab));
        self.settle(cx);
        self.focus_opened(window, cx);
    }

    pub(super) fn close_book(&mut self, cx: &mut Context<Self>) {
        self.desk.book = None;
        cx.notify();
    }

    pub(super) fn toggle_book_contents(&mut self, cx: &mut Context<Self>) {
        if let Some(book) = &mut self.desk.book {
            book.hidden = !book.hidden;
            cx.notify();
        }
    }

    /// Down and Up go through the rows of the contents.
    fn move_in_book(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let step = match event.keystroke.key.as_str() {
            "down" => 1,
            "up" => -1,
            _ => return,
        };
        let Some(book) = self.book().filter(|_| !event.keystroke.modifiers.modified()) else { return };
        let Some(at) = book.rows.iter().position(|row| row.is_focused(window)) else { return };
        if let Some(row) = at.checked_add_signed(step).and_then(|next| book.rows.get(next)) {
            window.focus(&row.clone(), cx);
        }
        cx.stop_propagation();
    }

    // Drawing.

    /// The table of contents, left of the book or one of its chapters.
    pub(super) fn render_book_contents(
        &self,
        place: BookPlace,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let book = self.book()?;
        let colors = cx.colors().clone();
        let button = |id: &'static str, icon, says: &'static str, keys: Option<SharedString>| {
            ui::icon_button(id, icon, 32., 16, true, cx)
                .tab_index(0)
                .focus_visible(ui::ringed(cx))
                .tooltip(ui::tooltip(says, keys))
        };
        let toggle_keys = self.keys("toggle-book-contents", cx).map(SharedString::from);
        let toggle = cx.listener(|this, _: &gpui::ClickEvent, _, cx| this.toggle_book_contents(cx));
        let side = div()
            .flex()
            .flex_none()
            .flex_col()
            .h_full()
            .border_r_1()
            .border_color(colors.border_default)
            .bg(colors.background_muted);
        if book.hidden {
            let show = button("show-book", Icon::PanelLeftOpen, "Show book contents", toggle_keys);
            return Some(side.p(px(6.)).child(show.on_click(toggle)).into_any_element());
        }

        let edit = button("edit-book", Icon::FilePen, "Edit table of contents", None)
            .on_click(cx.listener(|this, _, window, cx| this.open_book_note(window, cx)));
        let hide = button("hide-book", Icon::PanelLeftClose, "Hide book contents", toggle_keys);
        let close =
            button("close-book", Icon::X, "Close book", self.keys("close-book", cx).map(SharedString::from));
        let header = div()
            .flex_none()
            .px(px(12.))
            .py(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(16.))
                            .line_height(px(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(book.title.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .gap(px(4.))
                            .children((place != BookPlace::Contents).then_some(edit))
                            .child(hide.on_click(toggle))
                            .child(close.on_click(cx.listener(|this, _, _, cx| this.close_book(cx)))),
                    ),
            )
            .child(ui::subtle("Book", cx).pt(px(2.)).text_size(cx.theme().xs()).line_height(px(16.)));

        let first = self
            .book_row(0, place == BookPlace::Contents, cx)
            .mb(px(4.))
            .child(ui::icon(Icon::List, 14, colors.icon_subtle))
            .child(div().min_w_0().truncate().child("Table of contents"))
            .on_click(cx.listener(|this, _, window, cx| this.open_book_note(window, cx)));
        let list = match book.contents.chapters.is_empty() {
            true => {
                ui::subtle("Add bulleted links to notes to make chapters.", cx).px(px(8.)).into_any_element()
            }
            false => self.render_book_nodes(&book.contents.nodes, place, cx),
        };
        let list = div()
            .id("book-list")
            .track_scroll(&book.scroll)
            .size_full()
            .overflow_y_scroll()
            .on_key_down(cx.listener(Self::move_in_book))
            .py(px(8.))
            .pl(px(8.))
            .pr(px(8.) + scrollbar::gutter(cx))
            .child(first)
            .child(list);
        // The header has a line under it only while the contents are scrolled under it.
        let scrolled = book.scroll.offset().y < px(-0.5);
        let line =
            scrolled.then(|| div().absolute().top_0().left_0().w_full().h(px(1.)).bg(colors.border_subtle));
        let side = side.w(px(WIDTH)).child(header).child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(list)
                .children(line)
                .child(scrollbar("book-scrollbar", &book.scroll)),
        );
        Some(side.into_any_element())
    }

    /// A row of the contents, without its text.
    fn book_row(&self, row: usize, current: bool, cx: &Context<Self>) -> Stateful<gpui::Div> {
        let colors = cx.colors().clone();
        let focus = self.book().and_then(|book| book.rows.get(row).cloned());
        div()
            .id(("book-row", row))
            .when_some(focus, |d, focus| d.track_focus(&focus))
            .flex()
            .w_full()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(Theme::RADIUS_SMALL))
            .text_size(cx.theme().sm())
            .line_height(px(20.))
            .when(current, |d| d.bg(colors.background_selected).font_weight(FontWeight::MEDIUM))
            .hover(move |d| d.bg(colors.background_selected))
            .focus_visible(ui::ringed(cx))
    }

    fn render_book_nodes(&self, nodes: &[BookNode], place: BookPlace, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.colors().clone();
        let mut rows: Vec<AnyElement> = Vec::new();
        for (i, node) in nodes.iter().enumerate() {
            // The space around a divider is not added to the one between rows.
            let after_divider = i > 0 && nodes[i - 1] == BookNode::Divider;
            let above = match node {
                BookNode::Divider => 8.,
                _ if after_divider => 8.,
                _ if i > 0 => 2.,
                _ => 0.,
            };
            let item = div().mt(px(above));
            let item = match node {
                BookNode::Divider => item.mx(px(8.)).h(px(1.)).bg(colors.border_default),
                BookNode::Section { title, children } => item
                    .pt(px(8.))
                    .child(
                        div()
                            .truncate()
                            .px(px(8.))
                            .pb(px(4.))
                            .text_size(cx.theme().xs())
                            .line_height(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colors.text_subtle)
                            .child(SharedString::from(title.clone())),
                    )
                    .child(self.render_book_nodes(children, place, cx)),
                BookNode::Chapter { index, children } => {
                    let index = *index;
                    let Some(chapter) = self.book().map(|book| &book.contents.chapters[index]) else {
                        continue;
                    };
                    let external =
                        chapter.new_tab.then(|| ui::icon(Icon::ExternalLink, 12, colors.text_subtle));
                    let row = self
                        .book_row(index + 1, place == BookPlace::Chapter(index), cx)
                        .child(div().min_w_0().truncate().child(SharedString::from(chapter.title.clone())))
                        .children(external)
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.open_chapter(index, window, cx)),
                        );
                    let inner = (!children.is_empty())
                        .then(|| div().pl(px(12.)).child(self.render_book_nodes(children, place, cx)));
                    item.child(row).children(inner)
                }
            };
            rows.push(item.into_any_element());
        }
        div().children(rows).into_any_element()
    }

    /// Says over the book's own text what it is.
    pub(super) fn render_book_note(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(16.))
            .py(px(6.))
            .border_b_1()
            .border_color(colors.border_subtle)
            .bg(colors.background_muted)
            .text_size(cx.theme().xs())
            .line_height(px(20.))
            .text_color(colors.text_subtle)
            .child(ui::icon(Icon::BookOpen, 14, colors.icon_subtle))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.text_default)
                    .child("Table of contents"),
            )
            // A space's width, in place of the gap.
            .child(
                div()
                    .ml(px(-5.))
                    .min_w_0()
                    .truncate()
                    .child("· Headings become sections, and bulleted links become chapters."),
            )
    }

    /// The previous and next chapter, under the note.
    pub(super) fn render_chapter_buttons(
        &self,
        place: BookPlace,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let chapters = &self.book()?.contents.chapters;
        let (previous, next) = match place {
            BookPlace::Contents => (None, 0),
            BookPlace::Chapter(at) => (at.checked_sub(1), at + 1),
        };
        let button = |id: &'static str, index: usize, forward: bool| {
            let title = SharedString::from(chapters.get(index)?.title.clone());
            let icon = |shows| ui::icon(shows, 16, cx.colors().text_subtle);
            let button = ui::button(id, "", ButtonKind::Ghost, cx)
                .min_w_0()
                .flex_shrink(1.)
                .text_size(cx.theme().sm())
                .tab_index(0)
                .focus_visible(ui::ringed(cx))
                .when(!forward, |b| b.child(icon(Icon::ChevronLeft)))
                .child(div().min_w_0().truncate().child(title))
                .when(forward, |b| b.child(icon(Icon::ChevronRight)))
                .on_click(cx.listener(move |this, _, window, cx| this.open_chapter(index, window, cx)));
            Some(button.into_any_element())
        };
        let previous = previous.and_then(|index| button("previous-chapter", index, false));
        let next = button("next-chapter", next, true);
        if previous.is_none() && next.is_none() {
            return None;
        }
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .px(px(16.))
            .py(px(8.))
            .border_t_1()
            .border_color(cx.colors().border_default)
            .child(previous.unwrap_or_else(|| div().into_any_element()))
            .children(next);
        Some(row.into_any_element())
    }

    /// Where a chapter is: its book, which a click goes back to.
    pub(super) fn render_book_crumb(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let title = self.book()?.title.clone();
        let colors = cx.colors().clone();
        let crumb = div()
            .id("book-crumb")
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .hover(move |d| d.text_color(colors.text_emphasize))
            .child(ui::icon(Icon::BookOpen, 14, colors.text_subtle))
            .child(div().min_w_0().truncate().child(title))
            .tooltip(ui::tooltip("Edit table of contents", None))
            .on_click(cx.listener(|this, _, window, cx| this.open_book_note(window, cx)));
        Some(crumb.into_any_element())
    }

    /// The titles of the open book's chapters, and the one shown: 0 for the book itself, 1 for the
    /// first chapter.
    pub fn open_chapters(&self) -> Option<(Vec<String>, usize)> {
        let place = self.book_place(self.desk.tabs.active_tab()?)?;
        let titles = self.book()?.contents.chapters.iter().map(|c| c.title.clone()).collect();
        Some((titles, if let BookPlace::Chapter(at) = place { at + 1 } else { 0 }))
    }
}
