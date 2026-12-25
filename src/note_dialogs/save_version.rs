//! The form at the top of the version history that saves the note as a named version, names one that
//! HackMD saved by itself, or edits a named one.

use crate::dialog::Confirm;
use crate::hackmd::{CreateVersion, CreatedVersion, HackmdService, NoteVersion, UpdateVersion, VersionRef};
use crate::settings_dialog::{field, text_area};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::ActiveTheme;
use crate::ui::{self, ButtonKind};
use gpui::{
    Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, Render,
    Subscription, Task, Window, div, prelude::*, px,
};
use std::sync::Arc;

const NAME_LENGTH: usize = 80;
const DESCRIPTION_LENGTH: usize = 500;

/// What the form is for.
pub enum Mode {
    /// Save the note as it is on HackMD.
    Create,
    /// Name a version that HackMD saved by itself.
    Name(NoteVersion),
    Edit(NoteVersion),
}

pub enum FormEvent {
    Cancel,
    /// It was done, as the word says, to this version.
    Saved(&'static str, NoteVersion),
    /// It failed in a way that means the versions shown may be out of date.
    Outdated,
}

pub struct SaveVersion {
    service: Arc<HackmdService>,
    note_id: String,
    mode: Mode,
    /// The note has edits that are not on HackMD.
    dirty: bool,
    name: Entity<TextField>,
    description: Entity<TextField>,
    /// Why it was not saved.
    message: Option<String>,
    saving: Option<Task<()>>,
    _changes: [Subscription; 2],
}

impl EventEmitter<FormEvent> for SaveVersion {}

impl SaveVersion {
    pub fn new(
        service: Arc<HackmdService>,
        note_id: String,
        mode: Mode,
        dirty: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let (name, description) = match &mode {
            Mode::Edit(version) => (version.name.clone(), version.description.clone().unwrap_or_default()),
            _ => Default::default(),
        };
        let name = cx.new(|cx| TextField::new(name, "Before launch", cx).form_field());
        let description = cx.new(|cx| TextField::new(description, "", cx).form_field().multiline());
        let limit = |field: &Entity<TextField>, longest: usize, cx: &mut Context<Self>| {
            cx.subscribe(field, move |_, field, TextFieldEvent::Changed, cx| {
                let text = field.read(cx).text();
                if let Some((end, _)) = text.char_indices().nth(longest) {
                    let text = text[..end].to_owned();
                    field.update(cx, |field, cx| field.set_text(&text, cx));
                }
                cx.notify();
            })
        };
        let _changes = [limit(&name, NAME_LENGTH, cx), limit(&description, DESCRIPTION_LENGTH, cx)];
        Self { service, note_id, mode, dirty, name, description, message: None, saving: None, _changes }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).text().trim().to_owned();
        let description = self.description.read(cx).text().trim().to_owned();
        if name.is_empty() || self.saving.is_some() {
            return;
        }
        self.message = None;
        let (service, note_id) = (self.service.clone(), self.note_id.clone());
        let (edits, base) = match &self.mode {
            Mode::Create => (None, None),
            Mode::Name(version) => (None, Some(VersionRef::Version(version.id.clone()))),
            Mode::Edit(version) => (Some(version.id.clone()), None),
        };
        self.saving = Some(cx.spawn(async move |this, cx| {
            let saved = match edits {
                Some(id) => {
                    let change = UpdateVersion { name, description };
                    service.update_note_version(&note_id, &id, &change).await.map(CreatedVersion::Created)
                }
                None => {
                    let description = Some(description).filter(|d| !d.is_empty());
                    service.create_note_version(&note_id, &CreateVersion { name, description, base }).await
                }
            };
            this.update(cx, |this, cx| {
                this.saving = None;
                match saved {
                    Ok(CreatedVersion::Created(version)) => {
                        let done = match this.mode {
                            Mode::Create => "Saved",
                            Mode::Name(_) => "Named",
                            Mode::Edit(_) => "Updated",
                        };
                        cx.emit(FormEvent::Saved(done, version));
                    }
                    Ok(CreatedVersion::NoContentChange { .. }) => {
                        let says = "Nothing has changed since the latest named version, so there is nothing new to save.";
                        this.message = Some(says.into());
                    }
                    Ok(CreatedVersion::VersionAlreadyNamed { .. }) => {
                        let which = if matches!(this.mode, Mode::Name(_)) { "This" } else { "The latest" };
                        this.message = Some(format!("{which} version already has a name."));
                    }
                    Err(e) => {
                        this.message = Some(e.to_string());
                        if matches!(this.mode, Mode::Edit(_)) {
                            cx.emit(FormEvent::Outdated);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }
}

impl Focusable for SaveVersion {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl Render for SaveVersion {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hint = match &self.mode {
            Mode::Name(version) => {
                Some(format!("Name the version auto-saved {}.", ui::date(version.created_at_millis)))
            }
            Mode::Create if self.dirty => Some("Save your note to include these edits.".into()),
            _ => None,
        };
        let labelled = |label: &'static str, control: Div| {
            let label = div().font_weight(FontWeight::SEMIBOLD).child(label);
            div().flex().flex_col().gap(px(6.)).child(label).child(control)
        };
        let name = labelled("Name", field(&self.name, None, window, cx));
        let optional = ui::subtle("Optional.", cx).text_size(cx.theme().xs());
        let description =
            labelled("Description", text_area(&self.description, 80., window, cx)).child(optional);

        let saving = self.saving.is_some();
        let can_save = !saving && !self.name.read(cx).text().trim().is_empty();
        let kind = ButtonKind::Primary.when(can_save);
        let says = match self.mode {
            Mode::Create => "Save Version",
            Mode::Name(_) => "Name Version",
            Mode::Edit(_) => "Save Changes",
        };
        let save = match saving {
            true => ui::dialog_button("save-version", None, "", kind, cx)
                .child(ui::spinner("saving", 16, cx.colors().primary_solid_foreground))
                .child(says),
            false => ui::dialog_button("save-version", None, says, kind, cx),
        };
        let save =
            save.when(can_save, |b| b.tab_index(0).on_click(cx.listener(|this, _, _, cx| this.submit(cx))));
        let cancel = ui::dialog_button("cancel-version", None, "Cancel", ButtonKind::Ghost, cx)
            .tab_index(0)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(FormEvent::Cancel)));
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(12.))
            .px(px(20.))
            .py(px(16.))
            .border_b_1()
            .border_color(cx.colors().border_default)
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.submit(cx)))
            .children(hint.map(|hint| ui::subtle(hint, cx).text_size(cx.theme().xs()).line_height(px(16.))))
            .child(name)
            .child(description)
            .children(self.message.clone())
            .child(div().flex().justify_end().gap(px(8.)).child(cancel).child(save))
    }
}
