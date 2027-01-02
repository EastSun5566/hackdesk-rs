//! What a pane shows under its tabs: a note's header and editor, the New Tab page, or why there is
//! no note.

use super::book::BookPlace;
use super::documents::{CHANGED_ON_DISK, CHANGED_ON_HACKMD, Document, Status, Sync};
use super::views::View;
use super::{MenuPlace, Workbench};
use crate::assets::Icon;
use crate::menu::Menu;
use crate::scrollbar;
use crate::theme::{ActiveTheme, Theme};
use crate::ui::{self, ButtonKind};
use gpui::{
    AnyElement, App, Context, Div, FontWeight, IntoElement, MouseButton, SharedString, Window, div,
    prelude::*, px,
};
use hackdesk_workspace::{PaneId, Tab};

impl Workbench {
    /// The active tab of a pane.
    pub(super) fn render_page(
        &mut self,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(tab) = self.desk.tabs.pane_tab(pane).cloned() else { return self.render_no_note(cx) };
        if tab.is_blank() {
            return self.render_new_tab(cx);
        }
        let view = self.desk.view(&tab).cloned();
        let content = match (self.desk.editor(&tab), self.desk.document(&tab)) {
            (Some(editor), _) => match view {
                Some(View::Outline(outline)) => outline.into_any_element(),
                Some(View::Slides(slides)) => slides.into_any_element(),
                None => editor.clone().into_any_element(),
            },
            (None, Some(Document::Unreadable(error))) => {
                let id = tab.id;
                let retry = ui::button("read-again", "Try Again", ButtonKind::Default, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.read_again(id, cx)));
                message(Icon::CircleAlert, "Cannot open this note", Some(error.clone()), cx)
                    .child(retry)
                    .into_any_element()
            }
            _ => message(Icon::FileText, "Loading note…", None, cx).into_any_element(),
        };
        let place = self.book_place(&tab);
        let book_note = (place == Some(BookPlace::Contents)).then(|| self.render_book_note(cx));
        let note = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .children((!self.hack_mode).then(|| self.render_header(pane, &tab, window, cx)))
            .children(book_note)
            .children(self.render_conflict(&tab, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(content)
                    .children(self.editor_target(pane, cx))
                    .children(self.render_details(pane, &tab, cx)),
            )
            .children(place.and_then(|place| self.render_chapter_buttons(place, cx)));
        div()
            .flex()
            .size_full()
            .children(place.and_then(|place| self.render_book_contents(place, cx)))
            .child(note)
            .into_any_element()
    }

    /// Where a code leads to the note's text, while codes show.
    fn editor_target(&self, pane: PaneId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let write = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.desk.tabs.focus_pane(pane);
            this.settle(cx);
            this.focus_content(window, cx);
        };
        let mark = self.target(format!("editor:{}", pane.0), write, cx).mark(cx)?;
        // Its column, with the room beside the text.
        let column = div().relative().w_full().max_w(px(786.)).child(mark);
        let room = div().absolute().inset_0().pr(scrollbar::gutter(cx)).flex().justify_center();
        Some(room.child(column).into_any_element())
    }

    /// Where the note is, and what to do with it. The buttons show under the pointer, and while
    /// there is something to save.
    fn render_header(
        &self,
        pane: PaneId,
        tab: &Tab,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let group: SharedString = format!("header-{}", pane.0).into();
        let folder = match tab.note() {
            Some(note) => self.tree.note(&note.id).and_then(|n| n.folder.clone()),
            None => self.desk.selected_folder.clone(),
        };
        let mut places = vec![(self.workspace_name(), None)];
        places.extend(self.tree.path(folder.as_deref()).iter().map(|f| (f.name.clone(), Some(f.id.clone()))));
        let hover = colors.text_emphasize;
        let crumbs = places.into_iter().enumerate().flat_map(|(i, (name, folder))| {
            let crumb = div()
                .id((gpui::ElementId::from(("crumb", i)), pane.0.to_string()))
                .flex_none()
                .max_w(px(200.))
                .truncate()
                .hover(move |d| d.text_color(hover))
                .child(SharedString::from(name))
                .on_click(
                    cx.listener(move |this, _, window, cx| this.show_folder(folder.as_deref(), window, cx)),
                );
            [crumb.into_any_element(), div().flex_none().w(px(5.)).opacity(0.6).child("/").into_any_element()]
        });
        let mut crumbs: Vec<AnyElement> = crumbs.collect();
        if let Some(BookPlace::Chapter(_)) = self.book_place(tab) {
            // A chapter's place is its book, not its folder.
            crumbs.clear();
            crumbs.extend(self.render_book_crumb(cx));
            crumbs.push(div().flex_none().w(px(5.)).opacity(0.6).child("/").into_any_element());
        }
        let title = if tab.is_draft() { "Unsaved draft".into() } else { tab.title.clone() };
        let dirty = self.desk.is_dirty(tab);
        let saving = self.desk.is_saving(tab);
        let menu = self.menu.as_ref().filter(|m| m.place == MenuPlace::Note(pane));
        let menu_open = menu.is_some();
        let status = self.desk.status(tab);
        let problem = matches!(status, Status::SaveFailed | Status::Conflict | Status::Cached);
        let shown = dirty || saving || menu_open || problem || tab.view.is_some();
        let id = tab.id;
        let tip = match (dirty, tab.is_draft()) {
            (false, _) => "No unsaved note changes.",
            (true, true) => "Save draft as note",
            (true, false) => "Save note",
        };
        let save_color = if dirty { colors.primary_solid_foreground } else { colors.text_subtle };
        let save_icon = match saving {
            true => ui::spinner(("saving", pane.0 as usize), 16, save_color).into_any_element(),
            false => ui::icon(Icon::Save, 16, save_color).into_any_element(),
        };
        let can_save = dirty && !saving;
        let save = div()
            .id(("save", pane.0 as usize))
            .flex()
            .size(px(32.))
            .items_center()
            .justify_center()
            .rounded(px(Theme::RADIUS_SMALL))
            .when(dirty, |d| d.bg(colors.primary_solid))
            .when(can_save, |d| d.hover(move |d| d.bg(colors.primary_solid_hover)))
            .when(!can_save, |d| d.opacity(0.65))
            .child(save_icon)
            .tooltip(ui::tooltip(tip, self.keys("save-note", cx).map(Into::into)))
            .on_click(cx.listener(move |this, _, _, cx| this.save(id, cx)));
        let (details_icon, details_tip) = match self.shows_details(pane) {
            true => (Icon::PanelRightClose, "Collapse note details"),
            false => (Icon::PanelRightOpen, "Expand note details"),
        };
        let details = ui::icon_button(("note-details", pane.0 as usize), details_icon, 32., 16, true, cx)
            .tooltip(ui::tooltip(details_tip, self.keys("toggle-inspector", cx).map(Into::into)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_details(pane, window, cx);
                if this.shows_details(pane) {
                    window.focus(&this.details[&pane].focus, cx);
                }
            }));
        let more = ui::icon_button(("note-actions", pane.0 as usize), Icon::Ellipsis, 32., 16, true, cx)
            .when(menu_open, |b| b.bg(colors.element_bg_hover))
            .tooltip(ui::tooltip("More actions", None))
            .on_click(cx.listener(move |this, _, window, cx| this.open_note_actions(pane, window, cx)));
        let more = div()
            .relative()
            .child(self.reachable(more, format!("note:{}:more", pane.0), None, cx))
            .children(menu.map(|m| Menu::below(&m.menu, true)));
        let group_id = format!("note:{}:", pane.0);
        let named = |name: &str| format!("{group_id}{name}");
        let shown = shown || self.shows_hints() || self.reached_in(&group_id);
        let save = match can_save {
            true => self.reachable(save, named("save"), Some("save-note"), cx),
            false => save,
        };
        let details = self.reachable(details, named("details"), Some("toggle-inspector"), cx);
        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .pl(px(8.))
            .when(!shown, |d| d.invisible().group_hover(group.clone(), |d| d.visible()))
            .children(self.render_status(tab, status, cx))
            .child(save)
            .children(self.render_view_buttons(pane, tab, cx))
            .when(!tab.is_draft(), |d| d.child(details).child(more));
        div()
            .group(group)
            .flex()
            .flex_none()
            .items_center()
            .h(px(50.))
            .pl(px(16.))
            .pr(px(16.))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.))
                    .text_color(colors.text_subtle)
                    .children(crumbs)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(colors.text_default)
                            .child(SharedString::from(title)),
                    ),
            )
            .child(toolbar)
    }

    /// What the header says about a note that has a problem, or was just saved.
    fn render_status(&self, tab: &Tab, status: Status, cx: &App) -> Option<Div> {
        let colors = cx.colors();
        let badge = |icon, color, says: &'static str| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .h(px(28.))
                .text_size(cx.theme().xs())
                .line_height(px(16.))
                .text_color(color)
                .child(ui::icon(icon, 12, color))
                .child(says)
        };
        let red = (Icon::CircleAlert, colors.destructive_default, colors.destructive_soft);
        let (says, (icon, ink, fill)) = match status {
            Status::SaveFailed => ("Save failed", red),
            Status::Conflict => ("Conflict", red),
            Status::Cached => ("Cached", (Icon::CloudOff, colors.primary_default, colors.primary_soft)),
            Status::Saved if self.just_saved.as_ref().map(|(key, _)| key) == tab.draft_key().as_ref() => {
                let saved = badge(Icon::CircleCheck, colors.text_subtle, "Saved").px(px(4.));
                return self.just_saved.is_some().then_some(saved);
            }
            _ => return None,
        };
        let badge = badge(icon, ink, says)
            .px(px(8.))
            .border_1()
            .border_color(ink.opacity(0.3))
            .rounded(px(Theme::RADIUS))
            .bg(fill)
            .font_weight(FontWeight::MEDIUM);
        Some(badge)
    }

    /// Says that a note changed where it is kept while it was edited here, and offers both texts.
    fn render_conflict(&self, tab: &Tab, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !matches!(self.desk.saved(tab)?.sync, Sync::Conflict { .. }) {
            return None;
        }
        let colors = cx.colors().clone();
        let id = tab.id;
        let hackmd = self.workspace.is_hackmd();
        let (text, source) = if hackmd { (CHANGED_ON_HACKMD, "HackMD") } else { (CHANGED_ON_DISK, "disk") };
        let compare = format!("Compare with {source}");
        let compare = ui::small_button("compare-note", None, compare, 28., ButtonKind::WarningOutline, cx)
            .tab_index(0)
            .on_click(cx.listener(move |this, _, window, cx| this.open_comparison(id, window, cx)));
        let reload = format!("Reload from {source}");
        let reload = ui::small_button(
            "reload-note",
            Some(Icon::RefreshCw),
            reload,
            28.,
            ButtonKind::WarningOutline,
            cx,
        )
        .tab_index(0)
        .on_click(cx.listener(move |this, _, _, cx| this.reload(id, cx)));
        let (icon, keep) =
            if hackmd { (Icon::FilePlus, "Open as new draft") } else { (Icon::Copy, "Save as copy") };
        let keep = ui::small_button("keep-edits", Some(icon), keep, 28., ButtonKind::Warning, cx)
            .tab_index(0)
            .on_click(cx.listener(move |this, _, window, cx| this.keep_edits(id, window, cx)));
        Some(
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .px(px(16.))
                .py(px(10.))
                .border_b_1()
                .border_color(colors.warning_default.opacity(0.3))
                .bg(colors.warning_soft)
                .child(ui::icon(Icon::CircleAlert, 16, colors.warning_default))
                .child(div().flex_1().min_w_0().child(text))
                .child(compare)
                .child(reload)
                .child(keep)
                .into_any_element(),
        )
    }

    /// A pane with no tabs.
    fn render_no_note(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.root.is_none() && !self.workspace.is_hackmd() {
            let choose = ui::button("choose-folder", "Choose Folder…", ButtonKind::Primary, cx)
                .on_click(cx.listener(|this, _, _, cx| this.choose_vault(cx)));
            return message(
                Icon::FolderOpen,
                "Open a folder of notes",
                Some("Markdown files in it stay where they are.".into()),
                cx,
            )
            .child(choose)
            .into_any_element();
        }
        let new = ui::button("empty-new-note", "New Note", ButtonKind::Primary, cx)
            .on_click(cx.listener(|this, _, window, cx| this.run("new-note", window, cx)));
        let search = ui::button("empty-search", "Search Notes", ButtonKind::Default, cx)
            .on_click(cx.listener(|this, _, window, cx| this.search_notes(window, cx)));
        message(Icon::FileText, "No note selected", None, cx)
            .child(div().flex().gap(px(8.)).child(new).child(search))
            .into_any_element()
    }

    /// The New Tab page: search, a new note, and the notes opened lately.
    fn render_new_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.colors().clone();
        let keys = |id: &str, cx: &mut Context<Self>| {
            self.keys(id, cx)
                .map(|keys| div().text_size(cx.theme().xs()).text_color(colors.text_subtle).child(keys))
        };
        let row = |id: gpui::ElementId, icon, size: u32, label: String| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(32.))
                .px(px(12.))
                .rounded(px(Theme::RADIUS_SMALL))
                .hover(move |d| d.bg(colors.element_bg_hover))
                .child(ui::icon(icon, size, colors.text_subtle))
                .child(div().flex_1().min_w_0().truncate().child(label))
        };
        let search = div()
            .id("new-tab-search")
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(36.))
            .px(px(12.))
            .border_1()
            .border_color(colors.border_default)
            .rounded(px(Theme::RADIUS_SMALL))
            .text_color(colors.text_subtle)
            .hover(move |d| d.bg(colors.element_bg_hover))
            .child(ui::icon(Icon::Search, 16, colors.text_subtle))
            .child(div().flex_1().child("Search notes"))
            .children(keys("open-quick-open", cx))
            .on_click(cx.listener(|this, _, window, cx| this.run("open-quick-open", window, cx)));
        let new = row("new-tab-note".into(), Icon::Plus, 16, "New Note".into())
            .children(keys("new-note", cx))
            .on_click(cx.listener(|this, _, window, cx| this.run("new-note", window, cx)));
        let recent: Vec<_> = self.desk.recent.iter().filter_map(|id| self.tree.note(id)).collect();
        let heading = (!recent.is_empty()).then(|| {
            div()
                .px(px(12.))
                .pt(px(12.))
                .pb(px(4.))
                .line_height(px(16.))
                .text_size(cx.theme().xs())
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.text_subtle)
                .child("Recently opened")
        });
        let notes = recent.into_iter().enumerate().map(|(i, note)| {
            let id = note.id.clone();
            row(("recent", i).into(), ui::note_icon(note.kind), 14, note.title.clone()).on_click(cx.listener(
                move |this, _, window, cx| {
                    if let Some(note) = this.note(&id) {
                        this.desk.tabs.open_in_place(&note, None, None);
                        this.settle(cx);
                        this.focus_opened(window, cx);
                    }
                },
            ))
        });
        let notes: Vec<AnyElement> = notes.map(|n| n.into_any_element()).collect();
        div()
            .id("new-tab-page")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .justify_center()
            .pt(px(96.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(384.))
                    .gap(px(12.))
                    .child(search)
                    .child(new)
                    .child(div().children(heading).children(notes)),
            )
            .on_mouse_down(MouseButton::Left, |_, _, _| {})
            .into_any_element()
    }
}

/// An icon and a line or two in the middle of a pane.
fn message(icon: Icon, title: &'static str, detail: Option<String>, cx: &gpui::App) -> gpui::Div {
    let colors = cx.colors();
    div()
        .flex()
        .flex_col()
        .size_full()
        .items_center()
        .justify_center()
        .gap(px(12.))
        .px(px(24.))
        .child(ui::icon(icon, 24, colors.icon_subtle))
        .child(div().font_weight(FontWeight::MEDIUM).child(title))
        .children(detail.map(|d| ui::subtle(d, cx).text_size(cx.theme().xs())))
}
