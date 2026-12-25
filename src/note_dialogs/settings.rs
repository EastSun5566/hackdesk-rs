//! A note's tags, folder and description, and facts about it.

use super::{NoteDialogEvent, fact, footer, frame, row, shown_title, small, top_row};
use crate::assets::Icon;
use crate::dialog::Confirm;
use crate::editor::Backspace;
use crate::hackmd::{Note, PublishType, UpdateNote};
use crate::menu::{Item, Menu};
use crate::settings_dialog::{Section, caption, select_box, text_area};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{ActiveTheme, Theme};
use crate::ui::{self, ButtonKind};
use gpui::{
    AnyElement, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    IntoElement, Render, SharedString, Subscription, Window, div, prelude::*, px,
};

/// How wide the controls are, for the list of folders.
const CONTROL: f32 = 344.;

pub struct NoteSettings {
    focus_handle: FocusHandle,
    note: Note,
    /// Where the note is: its workspace and folders.
    place: String,
    /// The workspace's folders, by id, each with the folders it is in.
    folders: Vec<(String, String)>,
    length: String,
    tags: Vec<String>,
    /// The tag being typed.
    tag: Entity<TextField>,
    folder: Option<String>,
    description: Entity<TextField>,
    advanced: bool,
    saving: bool,
    menu: Option<(Entity<Menu>, Subscription)>,
    _events: [Subscription; 3],
}

impl EventEmitter<NoteDialogEvent> for NoteSettings {}

impl NoteSettings {
    pub fn new(
        note: Note,
        place: String,
        folders: Vec<(String, String)>,
        length: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tag = cx.new(|cx| TextField::new("", "", cx).form_field());
        let description = cx.new(|cx| {
            TextField::new(note.description.clone(), "Add a brief summary…", cx).form_field().multiline()
        });
        let _events = [
            cx.subscribe(&tag, |this, tag, TextFieldEvent::Changed, cx| {
                let typed = tag.read(cx).text().to_owned();
                if typed.contains(',') {
                    typed.split(',').for_each(|tag| this.add_tag(tag, cx));
                }
                cx.notify();
            }),
            cx.subscribe(&description, |_, _, TextFieldEvent::Changed, cx| cx.notify()),
            cx.on_blur(&tag.focus_handle(cx), window, |this, _, cx| this.add_typed_tag(cx)),
        ];
        let mut dialog = Self {
            focus_handle: cx.focus_handle(),
            place,
            folders,
            length,
            tags: note.tags.clone(),
            tag,
            folder: note.folder_paths.last().map(|f| f.id.clone()),
            note,
            description,
            advanced: false,
            saving: false,
            menu: None,
            _events,
        };
        dialog.hint(cx);
        dialog
    }

    /// The box for tags asks for one while it has none.
    fn hint(&mut self, cx: &mut Context<Self>) {
        let hint = if self.tags.is_empty() { "Add tag…" } else { "" };
        self.tag.update(cx, |tag, _| tag.set_placeholder(hint));
    }

    fn add_typed_tag(&mut self, cx: &mut Context<Self>) {
        let typed = self.tag.read(cx).text().to_owned();
        self.add_tag(&typed, cx);
    }

    /// Adds a tag, without the spaces and `#` around it, unless it is there.
    fn add_tag(&mut self, tag: &str, cx: &mut Context<Self>) {
        let tag = tag.trim().trim_start_matches('#').trim();
        self.tag.update(cx, |field, cx| field.set_text("", cx));
        if tag.is_empty() {
            return;
        }
        if self.tags.iter().any(|t| t.to_lowercase() == tag.to_lowercase()) {
            return cx.emit(NoteDialogEvent::Info("Tag already exists."));
        }
        self.tags.push(tag.to_owned());
        self.hint(cx);
        cx.notify();
    }

    fn remove_tag(&mut self, at: usize, cx: &mut Context<Self>) {
        self.tags.remove(at);
        self.hint(cx);
        cx.notify();
    }

    /// What differs from the note, if anything.
    pub fn changes(&self, cx: &App) -> Option<UpdateNote> {
        let description = self.description.read(cx).text();
        let folder = self.note.folder_paths.last().map(|f| &f.id);
        let changes = UpdateNote {
            tags: (self.tags != self.note.tags).then(|| self.tags.clone()),
            description: (description != self.note.description).then(|| description.to_owned()),
            parent_folder_id: (self.folder.as_ref() != folder).then(|| self.folder.clone()),
            ..Default::default()
        };
        (changes != UpdateNote::default()).then_some(changes)
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if let Some(changes) = self.changes(cx).filter(|_| !self.saving) {
            self.saving = true;
            cx.emit(NoteDialogEvent::Save(changes));
            cx.notify();
        }
    }

    /// The changes were saved as `note`, or could not be.
    pub fn saved(&mut self, note: Option<Note>, cx: &mut Context<Self>) {
        self.saving = false;
        self.note = note.unwrap_or_else(|| self.note.clone());
        cx.notify();
    }

    fn open_folders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = (None, "Root".to_owned());
        let folders = self.folders.iter().map(|(id, name)| (Some(id.clone()), name.clone()));
        let entries = std::iter::once(root).chain(folders).map(|(id, name)| {
            let (this, checked) = (cx.weak_entity(), id == self.folder);
            let choose = move |_: &mut Window, cx: &mut App| {
                let id = id.clone();
                this.update(cx, |this, cx| {
                    this.folder = id;
                    cx.notify();
                })
                .ok();
            };
            Item::new(name, choose).checked(checked).into()
        });
        let entries = entries.collect();
        let before = window.focused(cx);
        let menu = Menu::open(entries, window, cx);
        menu.update(cx, |menu, _| menu.choices(CONTROL));
        let closed = cx.subscribe_in(&menu, window, move |this, _, _: &DismissEvent, window, cx| {
            this.menu = None;
            window.focus(before.as_ref().unwrap_or(&this.focus_handle), cx);
            cx.notify();
        });
        self.menu = Some((menu, closed));
        cx.notify();
    }

    fn render_tags(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let chips = self.tags.iter().enumerate().map(|(i, tag)| {
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .h(px(24.))
                .pl(px(8.))
                .pr(px(4.))
                .rounded(px(Theme::RADIUS))
                .bg(colors.background_selected)
                .text_size(cx.theme().xs())
                .child(SharedString::from(tag.clone()))
                .child(
                    ui::icon_button(("remove-tag", i), Icon::X, 24., 12, true, cx)
                        .tab_index(0)
                        .focus_visible(ui::ringed(cx))
                        .on_click(cx.listener(move |this, _, _, cx| this.remove_tag(i, cx))),
                )
        });
        let chips: Vec<_> = chips.collect();
        let focused = self.tag.focus_handle(cx).is_focused(window);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .min_h(px(36.))
            .px(px(8.))
            .py(px(4.))
            .border_1()
            .border_color(if focused { colors.focus_ring } else { colors.border_default })
            .rounded(px(Theme::RADIUS))
            .bg(colors.background_default)
            .when(focused, |d| d.shadow(ui::inner_focus_ring(cx)))
            .children(chips)
            .child(div().flex_1().min_w(px(80.)).child(self.tag.clone()))
            .capture_action(cx.listener(|this, _: &Backspace, _, cx| {
                if this.tag.read(cx).text().is_empty() && !this.tags.is_empty() {
                    this.remove_tag(this.tags.len() - 1, cx);
                }
            }))
            // Enter adds the tag, and does not save.
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.add_typed_tag(cx)))
    }

    fn render_folder(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let shown = self.folders.iter().find(|(id, _)| Some(id) == self.folder.as_ref());
        let shown = shown.map_or("Root".into(), |(_, name)| SharedString::from(name.clone()));
        let chevron = ui::icon(Icon::ChevronDown, 16, cx.colors().text_subtle).into_any_element();
        let boxed = select_box("folder", shown, chevron, cx)
            .h(px(36.))
            .px(px(10.))
            .bg(cx.colors().background_default)
            .on_click(cx.listener(|this, _, window, cx| this.open_folders(window, cx)));
        div().relative().child(boxed).children(self.menu.as_ref().map(|(menu, _)| Menu::over(menu, 36., cx)))
    }

    /// The card of facts, closed until asked for.
    fn render_facts(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.colors().clone();
        let open = self.advanced;
        let chevron = if open { Icon::ChevronDown } else { Icon::ChevronRight };
        let head = div()
            .id("advanced")
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .px(px(16.))
            .py(px(12.))
            .hover(|d| d.bg(colors.background_hover.opacity(0.6)))
            .tab_index(0)
            .focus_visible(|d| d.shadow(ui::inner_focus_ring(cx)))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.))
                    .child(ui::icon(chevron, 16, colors.text_subtle))
                    .child(div().flex_none().font_weight(FontWeight::MEDIUM).child("Advanced Info"))
                    .child(caption(self.length.clone(), cx).truncate()),
            )
            .child(caption(if open { "Hide" } else { "Show" }, cx).flex_none())
            .on_click(cx.listener(|this, _, _, cx| {
                this.advanced = !this.advanced;
                cx.notify();
            }));
        let versions = ui::small_button(
            "open-versions",
            Some(Icon::History),
            "Open Version History",
            28.,
            ButtonKind::Default,
            cx,
        )
        .tab_index(0)
        .on_click(cx.listener(|_, _, _, cx| cx.emit(NoteDialogEvent::OpenVersions)));
        let mode = match self.note.publish_type {
            PublishType::Edit => "edit",
            PublishType::View => "view",
            PublishType::Slide => "slide",
            PublishType::Book => "book",
        };
        let id = small(format!("{} · {mode}", self.note.short_id), cx);
        let id = div().min_w_0().font_family(cx.theme().code_font.clone()).child(id);
        let (created, updated) =
            (ui::date(self.note.created_at_millis), ui::date(self.note.updated_at_millis));
        let dates = small(format!("{created} · {updated}"), cx);
        let mut card = Section::untitled().flush(head);
        if open {
            card = card
                .row(fact("Version History", versions, cx))
                .row(fact("Note ID & Publish Mode", id, cx))
                .row(fact("Created / Updated", dates, cx));
        }
        card.render(cx)
    }
}

impl Focusable for NoteSettings {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for NoteSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tags = self.render_tags(window, cx);
        let folder = self.render_folder(cx);
        let description = text_area(&self.description, 78., window, cx).bg(cx.colors().background_default);
        let description = div().pb(px(5.)).child(description.px(px(10.)));
        let metadata = Section::new("Metadata")
            .row(top_row(6., "Tags", "Filter & group notes", tags, cx))
            .row(row("Folder", Some("Workspace location"), folder, cx))
            .row(top_row(4., "Description", "Search & share summary", description, cx));

        let changed = self.changes(cx).is_some();
        let status = match (self.saving, changed) {
            (true, _) => "Saving settings…",
            (_, true) => "Unsaved changes",
            _ => "All changes saved",
        };
        let can_save = changed && !self.saving;
        let submit = |this: &mut Self, cx: &mut Context<Self>| this.submit(cx);
        let footer = footer(status, "Cancel", "Save Settings", can_save, self.saving, submit, cx);
        let about = format!("{} · {}", shown_title(&self.note.title), self.place);
        frame(Icon::SlidersHorizontal, "Note Settings", about, 580., &self.focus_handle, cx)
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.submit(cx)))
            .child(metadata.render(cx))
            .child(div().mt(px(16.)).child(self.render_facts(cx)))
            .child(footer.mt(px(20.)))
    }
}
