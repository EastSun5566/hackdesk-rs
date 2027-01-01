//! Opens the dialogs of a note and saves what they change (see [`crate::note_dialogs`]).

use super::details::length_of;
use super::{ToastKind, Workbench};
use crate::dialog::Dialog;
use crate::hackmd::{Error, Fetched, Note, UpdateNote};
use crate::note_dialogs::{
    AiComparison, CommandDialog, CompareDialog, NoteDialogEvent, NoteSettings, ReadSource, ShareDialog,
    TemplatePicker, VersionsDialog,
};
use futures::FutureExt;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Subscription,
    Window, prelude::*,
};
use hackdesk_workspace::TabId;

/// The dialog that is open.
#[derive(Clone)]
pub enum NoteDialog {
    Share(Entity<ShareDialog>),
    Settings(Entity<NoteSettings>),
    Versions(Entity<VersionsDialog>),
    Compare(Entity<CompareDialog>),
    Templates(Entity<TemplatePicker>),
    AiComparison(Entity<AiComparison>),
    AiCommand(Entity<CommandDialog>),
}

impl NoteDialog {
    pub(super) fn element(&self) -> AnyElement {
        match self {
            Self::Share(dialog) => dialog.clone().into_any_element(),
            Self::Settings(dialog) => dialog.clone().into_any_element(),
            Self::Versions(dialog) => dialog.clone().into_any_element(),
            Self::Compare(dialog) => dialog.clone().into_any_element(),
            Self::Templates(dialog) => dialog.clone().into_any_element(),
            Self::AiComparison(dialog) => dialog.clone().into_any_element(),
            Self::AiCommand(dialog) => dialog.clone().into_any_element(),
        }
    }

    pub(super) fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Share(dialog) => dialog.focus_handle(cx),
            Self::Settings(dialog) => dialog.focus_handle(cx),
            Self::Versions(dialog) => dialog.focus_handle(cx),
            Self::Compare(dialog) => dialog.focus_handle(cx),
            Self::Templates(dialog) => dialog.focus_handle(cx),
            Self::AiComparison(dialog) => dialog.focus_handle(cx),
            Self::AiCommand(dialog) => dialog.focus_handle(cx),
        }
    }

    /// Its note was saved, or could not be.
    fn saved(&self, note: Option<Note>, cx: &mut App) {
        match self {
            Self::Share(dialog) => dialog.update(cx, |dialog, cx| dialog.saved(note, cx)),
            Self::Settings(dialog) => dialog.update(cx, |dialog, cx| dialog.saved(note, cx)),
            _ => {}
        }
    }
}

impl Workbench {
    pub fn note_dialog(&self) -> Option<&NoteDialog> {
        self.note_dialog.as_ref().map(|(dialog, _)| dialog)
    }

    pub(super) fn open_share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.active_hackmd_note().cloned() else { return };
        let id = note.id.clone();
        let dialog = cx.new(|cx| ShareDialog::new(note, self.team_of(&id), cx));
        self.open_note_dialog(id, NoteDialog::Share(dialog.clone()), &dialog, window, cx);
    }

    pub(super) fn open_note_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.active_hackmd_note().cloned() else { return };
        let id = note.id.clone();
        let named = |folder| self.tree.path(folder).iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        let place = self.team_of(&id).map_or("My Workspace".into(), |team| format!("@{team}"));
        let place = std::iter::once(place).chain(note.folder_paths.iter().map(|f| f.name.clone()));
        let place = place.collect::<Vec<_>>().join(" / ");
        let folders = self.tree.folders.iter().map(|f| (f.id.clone(), named(Some(&f.id)).join(" / ")));
        let folders = folders.collect();
        let editor = self.active_editor();
        let length = length_of(editor.map_or("", |editor| &editor.read(cx).doc.text));
        let dialog = cx.new(|cx| NoteSettings::new(note, place, folders, length, window, cx));
        self.open_note_dialog(id, NoteDialog::Settings(dialog.clone()), &dialog, window, cx);
    }

    pub(super) fn open_versions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.active_hackmd_note().cloned() else { return };
        let id = note.id.clone();
        let Some((service, _)) = self.hackmd_place_of(&id) else { return };
        let dirty = self.desk.tabs.active_tab().is_some_and(|tab| self.desk.is_dirty(tab));
        let dialog = cx.new(|cx| VersionsDialog::new(service, note, dirty, cx));
        self.open_note_dialog(id, NoteDialog::Versions(dialog.clone()), &dialog, window, cx);
    }

    /// Compares a note's unsaved text with the note as it is now where it is kept.
    pub(super) fn open_comparison(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.desk.tabs.tab(tab) else { return };
        let (Some(note), Some(draft)) = (tab.note().cloned(), self.desk.tabs.draft(tab).cloned()) else {
            return;
        };
        let id = note.id.clone();
        let service = self.account.as_ref().map(|account| account.service.clone());
        let vault = self.vault.clone();
        let hackmd = self.workspace.is_hackmd();
        let read: ReadSource = Box::new(move |_| {
            if !hackmd {
                let read = vault.read_note(&note.id);
                let read = read.map(|read| (read.note.title, read.content)).map_err(|e| e.to_string());
                return std::future::ready(read).boxed();
            }
            let (service, note) = (service.clone(), note.clone());
            let read = async move {
                let Some(service) = service else { return Err("Connect HackMD to open this note.".into()) };
                match service.note(note.workspace.as_deref(), &note.id).await {
                    Fetched::Remote(read) => Ok((read.note.title, read.content)),
                    // A copy from the cache is not the latest one.
                    Fetched::Failed { cached: Some(_), .. } => {
                        Err("Could not load the latest note. Your draft is kept.".into())
                    }
                    Fetched::Failed { error, .. } => Err(error.to_string()),
                }
            };
            read.boxed()
        });
        let source = if hackmd { "HackMD" } else { "disk" };
        let dialog = cx.new(|cx| CompareDialog::new(source, draft.title, draft.content, read, cx));
        self.open_note_dialog(id, NoteDialog::Compare(dialog.clone()), &dialog, window, cx);
    }

    /// Puts the text of a version in the active tab, not saved yet. Asks first if that loses edits.
    fn restore_version(
        &mut self,
        title: String,
        content: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.desk.tabs.active_tab().is_some_and(|tab| self.desk.is_dirty(tab)) {
            return self.load_version(&title, &content, window, cx);
        }
        let message = "Replace your unsaved changes with this version?";
        let detail = "Your current edits in this note will be lost.";
        let dialog = cx.new(|cx| Dialog::confirm(message, detail, "Replace", cx));
        let replace = move |this: &mut Self, _: String, window: &mut Window, cx: &mut Context<Self>| {
            this.load_version(&title, &content, window, cx)
        };
        self.open_dialog(dialog, replace, window, cx);
    }

    fn load_version(&mut self, title: &str, content: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.desk.tabs.active_tab().map(|tab| tab.id) else { return };
        let Some(editor) = self.active_editor().cloned() else { return };
        editor.update(cx, |editor, cx| editor.set_text(content, cx));
        let scope = self.scope();
        self.edited(&scope, tab, &editor, cx);
        self.close_note_dialog(window, cx);
        self.notice(ToastKind::Success, format!("Loaded “{title}” into the editor."), cx);
        if let Some(toast) = self.toasts.last_mut() {
            toast.detail = Some("Save the note to keep it.".into());
        }
    }

    pub(super) fn open_note_dialog<T: EventEmitter<NoteDialogEvent> + Focusable>(
        &mut self,
        note_id: String,
        dialog: NoteDialog,
        view: &Entity<T>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let events: Subscription =
            cx.subscribe_in(view, window, move |this, _, event: &NoteDialogEvent, window, cx| match event {
                NoteDialogEvent::Close => this.close_note_dialog(window, cx),
                NoteDialogEvent::Save(change) => this.save_from_dialog(&note_id, change.clone(), cx),
                NoteDialogEvent::Done(says) => this.notice(ToastKind::Success, says.to_string(), cx),
                NoteDialogEvent::Info(says) => this.notice(ToastKind::Info, *says, cx),
                NoteDialogEvent::OpenVersions => {
                    this.close_note_dialog(window, cx);
                    this.run("show-note-versions", window, cx);
                }
                NoteDialogEvent::Restore { title, content } => {
                    this.restore_version(title.clone(), content.clone(), window, cx)
                }
                NoteDialogEvent::OpenDraft { title, content } => {
                    this.note_dialog = None;
                    this.open_draft(title, content, window, cx)
                }
                NoteDialogEvent::UseTemplate(id) => this.use_template(id, window, cx),
                NoteDialogEvent::SaveCommand(command) => this.save_ai_command(command, window, cx),
            });
        self.close_popups();
        window.focus(&view.focus_handle(cx), cx);
        self.note_dialog = Some((dialog, events));
        cx.notify();
    }

    pub(super) fn close_note_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_dialog = None;
        // The form of an AI command can lie over the settings.
        match self.settings_dialog() {
            Some(settings) => window.focus(&settings.focus_handle(cx), cx),
            None => self.focus_content(window, cx),
        }
        cx.notify();
    }

    /// Saves changes to a note. It goes on once the dialog is closed.
    fn save_from_dialog(&mut self, note_id: &str, change: UpdateNote, cx: &mut Context<Self>) {
        let Some((service, team)) = self.hackmd_place_of(note_id) else { return };
        let (id, scope) = (note_id.to_owned(), self.scope());
        // Only a change to who can see the note is worth a word: the dialog shows the rest.
        let sharing = change.read_permission.is_some()
            || change.write_permission.is_some()
            || change.permalink.is_some();
        cx.spawn(async move |this, cx| {
            let saved: Result<_, Error> = service.update_note(team.as_deref(), &id, &change).await;
            this.update(cx, |this, cx| {
                let shown = this.scope() == scope;
                let dialog = this.note_dialog().cloned();
                match saved {
                    Ok(document) => {
                        if shown {
                            this.hackmd_note_changed(&document, cx);
                        }
                        if let Some(dialog) = dialog {
                            dialog.saved(Some(document.note), cx);
                        }
                        if sharing {
                            this.notice(ToastKind::Success, "Sharing settings updated.", cx);
                        }
                    }
                    Err(e) => {
                        if let Some(dialog) = dialog {
                            dialog.saved(None, cx);
                        }
                        this.error(e.to_string(), cx);
                    }
                }
                if shown {
                    this.load_notes(cx);
                }
            })
            .ok();
        })
        .detach();
    }
}
