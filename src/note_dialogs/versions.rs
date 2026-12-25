//! The saved versions of a note: a list, and for the chosen one what changed since, its text, and buttons
//! to bring it back.

use super::save_version::{FormEvent, Mode, SaveVersion};
use super::{NoteDialogEvent, close_button, heading, shown_title, surface};
use crate::assets::Icon;
use crate::comparison::{Comparison, Copied, Input, text_box};
use crate::hackmd::{
    Error, HackmdService, NameSource, Note, NoteVersion, VERSIONS_UNAVAILABLE, VersionRef, VersionsQuery,
};
use crate::theme::{ActiveTheme, Theme};
use crate::ui::{self, ButtonKind};
use gpui::{
    AnyElement, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement,
    Render, SharedString, Stateful, Subscription, Task, Window, div, prelude::*, px,
};
use std::collections::HashMap;
use std::sync::Arc;

const PAGE_SIZE: u64 = 20;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Changes,
    FullText,
}

/// Something read from HackMD, or why it could not be.
type Read<T> = Option<Result<T, String>>;

pub struct VersionsDialog {
    focus_handle: FocusHandle,
    service: Arc<HackmdService>,
    note: Note,
    /// The note has edits that are not on HackMD.
    dirty: bool,
    named_only: bool,
    /// The versions, newest first, once they were read.
    versions: Read<Vec<NoteVersion>>,
    pages: u64,
    has_more: bool,
    reading: Option<Task<()>>,
    /// Whether what is read is one page more.
    reading_more: bool,
    /// The version chosen: `None` for the note as it is on HackMD. Nothing yet: the newest version.
    chosen: Option<Option<String>>,
    tab: Tab,
    /// By version: its text, `None` if HackMD no longer has it, and what changed since.
    contents: HashMap<String, Read<Option<SharedString>>>,
    comparisons: HashMap<String, Read<(Entity<Comparison>, Subscription)>>,
    form: Option<(Entity<SaveVersion>, Subscription)>,
}

impl EventEmitter<NoteDialogEvent> for VersionsDialog {}

impl VersionsDialog {
    pub fn new(service: Arc<HackmdService>, note: Note, dirty: bool, cx: &mut Context<Self>) -> Self {
        let mut dialog = Self {
            focus_handle: cx.focus_handle(),
            service,
            note,
            dirty,
            named_only: false,
            versions: None,
            pages: 1,
            has_more: false,
            reading: None,
            reading_more: false,
            chosen: None,
            tab: Tab::Changes,
            contents: HashMap::new(),
            comparisons: HashMap::new(),
            form: None,
        };
        dialog.read(1, cx);
        dialog
    }

    /// Reads the first `pages` pages of the list.
    fn read(&mut self, pages: u64, cx: &mut Context<Self>) {
        let (service, id, named_only) = (self.service.clone(), self.note.id.clone(), self.named_only);
        self.reading_more = pages > self.pages;
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = async {
                let mut versions = Vec::new();
                for page in 1.. {
                    let query = VersionsQuery { named_only, page: Some(page), limit: Some(PAGE_SIZE) };
                    let read = service.note_versions(&id, &query).await?;
                    versions.extend(read.versions);
                    let has_more = read.page < read.total_pages;
                    if !has_more || page >= pages {
                        return Ok((versions, page, has_more));
                    }
                }
                unreachable!("there is always another number")
            };
            let read: Result<_, Error> = read.await;
            this.update(cx, |this, cx| {
                this.reading = None;
                this.versions = Some(match read {
                    Ok((versions, pages, has_more)) => {
                        (this.pages, this.has_more) = (pages, has_more);
                        Ok(versions)
                    }
                    Err(e) => Err(e.to_string()),
                });
                this.read_shown(cx);
            })
            .ok();
        }));
        cx.notify();
    }

    /// The versions listed, newest first.
    pub fn versions(&self) -> &[NoteVersion] {
        self.versions.as_ref().and_then(|read| read.as_ref().ok()).map_or(&[], Vec::as_slice)
    }

    /// The version shown. `None` for the note as it is on HackMD.
    pub fn shown(&self) -> Option<&NoteVersion> {
        let versions = self.versions();
        match &self.chosen {
            None => versions.first(),
            Some(chosen) => versions.iter().find(|v| Some(&v.id) == chosen.as_ref()),
        }
    }

    /// The text of the version shown, once it was read.
    fn content(&self) -> Option<&SharedString> {
        self.contents.get(&self.shown()?.id)?.as_ref()?.as_ref().ok()?.as_ref()
    }

    /// Reads what is needed of the version shown.
    fn read_shown(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(version) = self.shown().cloned() else { return };
        let id = version.id.clone();
        if version.content_available && !self.contents.contains_key(&id) {
            self.contents.insert(id.clone(), None);
            let (service, note_id, id) = (self.service.clone(), self.note.id.clone(), id.clone());
            cx.spawn(async move |this, cx| {
                let read = service.note_version(&note_id, &id).await;
                let read = read.map(|v| v.content.map(SharedString::from)).map_err(|e| e.to_string());
                this.update(cx, |this, cx| {
                    this.contents.insert(id, Some(read));
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        if self.tab == Tab::Changes && !self.comparisons.contains_key(&id) {
            self.comparisons.insert(id.clone(), None);
            let (service, note_id) = (self.service.clone(), self.note.id.clone());
            cx.spawn(async move |this, cx| {
                let base = VersionRef::Version(id.clone());
                let patch = service.compare_note_versions(&note_id, &base, &VersionRef::NoteContent).await;
                this.update(cx, |this, cx| {
                    let read = patch.map_err(|e| e.to_string()).map(|patch| {
                        let view =
                            Comparison::new(Input::Patch(patch), title_of(&version), "Saved on HackMD");
                        let view = cx.new(|_| view);
                        let copied = cx.subscribe(&view, |_, _, _: &Copied, cx| {
                            cx.emit(NoteDialogEvent::Done("Copied original text.".into()))
                        });
                        (view, copied)
                    });
                    this.comparisons.insert(id, Some(read));
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    /// Shows a version, or the note as it is on HackMD.
    fn choose(&mut self, version: Option<String>, cx: &mut Context<Self>) {
        self.chosen = Some(version);
        self.tab = Tab::Changes;
        self.read_shown(cx);
    }

    fn open_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.read_shown(cx);
    }

    fn set_named_only(&mut self, named_only: bool, cx: &mut Context<Self>) {
        self.named_only = named_only;
        self.chosen = None;
        self.versions = None;
        self.pages = 1;
        self.read(1, cx);
    }

    fn open_form(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        let (service, id, dirty) = (self.service.clone(), self.note.id.clone(), self.dirty);
        let form = cx.new(|cx| SaveVersion::new(service, id, mode, dirty, cx));
        let events = cx.subscribe_in(&form, window, |this, _, event, window, cx| {
            match event {
                FormEvent::Outdated => return this.refresh(cx),
                FormEvent::Cancel => {}
                FormEvent::Saved(done, version) => {
                    let title = title_of(version);
                    cx.emit(NoteDialogEvent::Done(format!("{done} version “{title}”.").into()));
                    this.chosen = Some(Some(version.id.clone()));
                    this.tab = Tab::Changes;
                    this.refresh(cx);
                }
            }
            this.form = None;
            window.focus(&this.focus_handle, cx);
            cx.notify();
        });
        window.focus(&form.focus_handle(cx), cx);
        self.form = Some((form, events));
        cx.notify();
    }

    /// Reads everything again, and shows what was read until then.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.contents.clear();
        self.comparisons.clear();
        self.read(self.pages, cx);
    }

    fn restore(&mut self, cx: &mut Context<Self>) {
        if let (Some(version), Some(content)) = (self.shown(), self.content()) {
            cx.emit(NoteDialogEvent::Restore { title: title_of(version), content: content.to_string() });
        }
    }

    fn open_draft(&mut self, cx: &mut Context<Self>) {
        if let (Some(version), Some(content)) = (self.shown(), self.content()) {
            let title = format!("{} ({})", shown_title(&self.note.title), title_of(version));
            cx.emit(NoteDialogEvent::OpenDraft { title, content: content.to_string() });
        }
    }

    // Drawing.

    fn render_head(&self, unavailable: bool, cx: &mut Context<Self>) -> Div {
        let colors = cx.colors().clone();
        let save = (!unavailable && self.form.is_none()).then(|| {
            ui::button("save-a-version", "", ButtonKind::Default, cx)
                .child(ui::icon(Icon::BookmarkPlus, 16, colors.text_default))
                .child("Save Version…")
                .tab_index(0)
                .on_click(cx.listener(|this, _, window, cx| this.open_form(Mode::Create, window, cx)))
        });
        let title = heading(Icon::History, "Version History", colors.text_emphasize, cx);
        let note = ui::subtle(shown_title(&self.note.title).to_owned(), cx).truncate();
        div()
            .flex_none()
            .flex()
            .justify_between()
            .gap(px(12.))
            .py(px(16.))
            .pl(px(20.))
            .pr(px(56.))
            .border_b_1()
            .border_color(colors.border_default)
            .child(div().min_w_0().flex().flex_col().gap(px(6.)).child(title).child(note))
            .children(save)
    }

    fn render_row(
        &self,
        version: Option<&NoteVersion>,
        chosen: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = cx.colors().clone();
        let (title, about, line, fill) = match version {
            None => {
                let date = ui::date(self.note.updated_at_millis);
                ("Current".into(), date, colors.success_default, colors.success_default)
            }
            Some(v) if v.name_source == NameSource::User => {
                (title_of(v), byline(v), colors.primary_default, colors.primary_default)
            }
            Some(v) => (title_of(v), byline(v), colors.text_subtle, colors.background_default),
        };
        let id = version.map(|v| v.id.clone());
        let dot = div().flex_none().size(px(10.)).rounded_full().border_1().border_color(line).bg(fill);
        let title = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .font_weight(FontWeight::MEDIUM)
            .child(dot)
            .child(div().min_w_0().truncate().child(title));
        let about =
            ui::subtle(about, cx).pl(px(16.)).truncate().text_size(cx.theme().xs()).line_height(px(16.));
        div()
            .id(SharedString::from(id.clone().unwrap_or_else(|| "current".into())))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(8.))
            .py(px(6.))
            .rounded(px(Theme::RADIUS))
            .when(chosen, |d| d.bg(colors.background_selected))
            .when(!chosen, |d| d.hover(|d| d.bg(colors.element_bg_hover)))
            .tab_index(0)
            .focus_visible(|d| d.shadow(ui::inner_focus_ring(cx)))
            .child(title)
            .child(about)
            .on_click(cx.listener(move |this, _, _, cx| this.choose(id.clone(), cx)))
    }

    fn render_list(&self, versions: &[NoteVersion], cx: &mut Context<Self>) -> Div {
        let chosen = self.shown().map(|v| v.id.as_str());
        let current = self.render_row(None, chosen.is_none(), cx);
        let rows: Vec<_> =
            versions.iter().map(|v| self.render_row(Some(v), chosen == Some(&v.id), cx)).collect();
        let named_only = ui::toggle("named-only", "Named only", self.named_only, cx)
            .h(px(32.))
            .px(px(8.))
            .text_size(cx.theme().xs())
            .on_click(cx.listener(|this, _, _, cx| this.set_named_only(!this.named_only, cx)));
        let more = self.has_more.then(|| {
            let reading = self.reading.is_some() && self.reading_more;
            let kind = ButtonKind::Ghost.when(!reading);
            let button = match reading {
                true => ui::button("more-versions", "", kind, cx)
                    .child(ui::spinner("reading-more", 14, cx.colors().text_subtle))
                    .child("Load more"),
                false => ui::button("more-versions", "Load more", kind, cx),
            };
            button.when(!reading, |b| {
                b.tab_index(0).on_click(cx.listener(|this, _, _, cx| this.read(this.pages + 1, cx)))
            })
        });
        let list = div()
            .id("versions")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(2.))
            .pr(px(4.))
            .overflow_y_scroll()
            .child(current)
            .children(rows);
        div()
            .flex_none()
            .w(px(240.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().flex().child(named_only))
            .child(list)
            .children(more)
    }

    fn render_current(&self, cx: &mut Context<Self>) -> Div {
        let by = self.note.last_change_user.as_ref().map(|user| format!(" by {}", user.name));
        let changed =
            format!("Last changed {}{}.", ui::date(self.note.updated_at_millis), by.unwrap_or_default());
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().font_weight(FontWeight::MEDIUM).child("Current version on HackMD"))
            .child(ui::subtle(changed, cx))
            .when(self.dirty, |d| d.child(ui::subtle(NOT_INCLUDED, cx)))
    }

    fn render_version(&self, version: &NoteVersion, width: f32, cx: &mut Context<Self>) -> Div {
        let named = version.name_source == NameSource::User;
        let edit = self.form.is_none().then(|| {
            let (icon, says) =
                if named { (Icon::Pencil, "Edit…") } else { (Icon::BookmarkPlus, "Name Version…") };
            let version = version.clone();
            ui::small_button("edit-version", Some(icon), says, 28., ButtonKind::Ghost, cx)
                .tab_index(0)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let version = version.clone();
                    let mode = if named { Mode::Edit(version) } else { Mode::Name(version) };
                    this.open_form(mode, window, cx);
                }))
        });
        let title = div().truncate().font_weight(FontWeight::MEDIUM).child(title_of(version));
        let by = ui::subtle(byline(version), cx).truncate().text_size(cx.theme().xs()).line_height(px(16.));
        let about = version.description.clone().filter(|d| !d.is_empty());
        let about = about.map(|about| ui::subtle(about, cx).mt(px(4.)));
        let head = div()
            .flex_none()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(12.))
            .child(div().min_w_0().child(title).child(by).children(about))
            .children(edit);
        let tabs = div()
            .flex_none()
            .flex()
            .gap(px(4.))
            .mb(px(8.))
            .child(self.render_tab(Tab::Changes, "Changes", true, cx))
            .child(self.render_tab(Tab::FullText, "Full text", version.content_available, cx));
        let content = match self.tab {
            Tab::Changes => {
                let changes = match self.comparisons.get(&version.id).and_then(Option::as_ref) {
                    None => status("Comparing…", true, cx),
                    Some(Err(e)) => status(e, false, cx),
                    Some(Ok((view, _))) => {
                        view.update(cx, |view, _| view.set_width(width));
                        view.clone().into_any_element()
                    }
                };
                let note = self.dirty.then(|| {
                    ui::subtle(NOT_INCLUDED, cx).mb(px(8.)).text_size(cx.theme().xs()).line_height(px(16.))
                });
                div().children(note).child(changes)
            }
            Tab::FullText => div().child(match self.contents.get(&version.id).and_then(Option::as_ref) {
                None => status("Loading version…", true, cx),
                Some(Err(e)) => status(e, false, cx),
                Some(Ok(content)) => {
                    text_box(content.clone().unwrap_or_default(), 20., cx).into_any_element()
                }
            }),
        };
        let content = div().id("version").flex_1().min_h_0().overflow_y_scroll().child(content);
        div().flex_1().min_h_0().flex().flex_col().child(head).child(tabs.mt(px(12.))).child(content)
    }

    fn render_tab(
        &self,
        tab: Tab,
        name: &'static str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = cx.colors().clone();
        let open = self.tab == tab;
        div()
            .id(name)
            .h(px(32.))
            .px(px(10.))
            .flex()
            .items_center()
            .rounded(px(Theme::RADIUS_SMALL))
            .text_color(if open { colors.text_emphasize } else { colors.text_subtle })
            .when(open, |d| d.bg(colors.background_primary_subtler))
            .when(!enabled, |d| d.opacity(0.65))
            .when(enabled, |d| {
                d.when(!open, |d| d.hover(|d| d.bg(colors.background_hover).text_color(colors.text_default)))
                    .tab_index(0)
                    .focus_visible(ui::ringed(cx))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_tab(tab, cx)))
            })
            .child(name)
    }

    fn render_foot(&self, cx: &mut Context<Self>) -> Div {
        let ready = self.content().is_some();
        let draft = ui::dialog_button(
            "open-version",
            Some(Icon::FilePlus),
            "Open as New Draft",
            ButtonKind::Default.when(ready),
            cx,
        )
        .when(ready, |b| b.tab_index(0).on_click(cx.listener(|this, _, _, cx| this.open_draft(cx))));
        let restore = ui::dialog_button(
            "restore-version",
            Some(Icon::RotateCcw),
            "Restore into Editor",
            ButtonKind::Primary.when(ready),
            cx,
        )
        .when(ready, |b| b.tab_index(0).on_click(cx.listener(|this, _, _, cx| this.restore(cx))));
        div()
            .flex_none()
            .flex()
            .justify_end()
            .gap(px(8.))
            .px(px(20.))
            .py(px(12.))
            .border_t_1()
            .border_color(cx.colors().border_default)
            .child(draft)
            .child(restore)
    }
}

const NOT_INCLUDED: &str = "Unsaved edits are not included.";

fn title_of(version: &NoteVersion) -> String {
    match version.name_source {
        NameSource::User if !version.name.is_empty() => version.name.clone(),
        _ => "Auto-saved".into(),
    }
}

/// Who saved a version, and when.
fn byline(version: &NoteVersion) -> String {
    let date = ui::date(version.created_at_millis);
    version.created_by.as_ref().map_or(date.clone(), |by| format!("{} · {date}", by.display_name))
}

/// A message where there is nothing else to show.
fn status(says: &str, busy: bool, cx: &App) -> AnyElement {
    div()
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .px(px(16.))
        .py(px(40.))
        .text_color(cx.colors().text_subtle)
        .children(busy.then(|| ui::spinner("busy", 16, cx.colors().text_subtle)))
        .child(says.to_owned())
        .into_any_element()
}

impl Focusable for VersionsDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for VersionsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen = window.viewport_size();
        let width = 1200_f32.min(f32::from(screen.width) - 48.);
        let height = 760_f32.min(f32::from(screen.height) - 64.);
        // What the borders, the space around and the list leave.
        let beside_list = width - 2. - 32. - 240. - 16.;
        let error = self.versions.as_ref().and_then(|read| read.as_ref().err()).cloned();
        let unavailable = error.as_deref() == Some(VERSIONS_UNAVAILABLE);
        let versions = self.versions.as_ref().and_then(|read| read.as_ref().ok()).cloned();
        let body = match (error, versions) {
            (Some(error), _) if unavailable => status(&error, false, cx),
            (Some(error), _) => status(&format!("Could not load version history. {error}"), false, cx),
            (_, None) => status("Loading versions…", true, cx),
            (_, Some(versions)) => {
                let shown = self.shown().cloned();
                let details = match &shown {
                    Some(version) => self.render_version(version, beside_list, cx),
                    None => self.render_current(cx),
                };
                let none = versions.is_empty().then(|| {
                    let says = match self.named_only {
                        true => "No named versions yet.",
                        false => "HackMD has no saved versions of this note yet.",
                    };
                    ui::subtle(says, cx).mt(px(12.))
                });
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(px(16.))
                    .p(px(16.))
                    .child(self.render_list(&versions, cx))
                    .child(div().flex_1().min_w_0().min_h_0().flex().flex_col().child(details).children(none))
                    .into_any_element()
            }
        };
        surface(&self.focus_handle, cx)
            .w(px(width))
            .h(px(height))
            .child(self.render_head(unavailable, cx))
            .children(self.form.as_ref().map(|(form, _)| form.clone()))
            .child(div().flex_1().min_h_0().flex().flex_col().child(body))
            .child(self.render_foot(cx))
            .child(close_button(cx))
    }
}
