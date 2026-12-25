//! Changes to the notes and folders of the HackMD workspace shown: renaming, moving, deleting and
//! restoring them. [`super::notes`] does the same in a Local Vault and asks here for HackMD.
//!
//! Each change is sent in the background. The sidebar shows a new name or place at once; when
//! HackMD answers, its lists are read again, which also puts back what a failed change showed.

use super::{ToastKind, Workbench};
use crate::hackmd::{
    CreateFolder, CreateNote, Document, Error, Fetched, HackmdService, RestoreFailure, Restored,
    UpdateFolder, UpdateNote, Workspace, folders,
};
use gpui::{Context, Window};
use hackdesk_workspace::{Identity, Note};
use std::fmt::Display;
use std::sync::Arc;
use std::time::Duration;

/// How long a deleted note can be brought back with a click.
const UNDO_FOR: Duration = Duration::from_secs(10);

/// A HackMD workspace: the client to reach it, and its team (`None`: My Workspace).
pub(super) type Place = (Arc<HackmdService>, Option<String>);

impl Workbench {
    /// The HackMD workspace shown, or `None` for a Local Vault.
    pub(super) fn hackmd_place(&self) -> Option<Place> {
        let Workspace::Hackmd { team, .. } = &self.workspace else { return None };
        Some((self.account.as_ref()?.service.clone(), team.clone()))
    }

    /// The HackMD workspace of a note, which in the history can be another one than the one shown.
    pub(super) fn hackmd_place_of(&self, note: &str) -> Option<Place> {
        Some((self.hackmd_place()?.0, self.team_of(note)))
    }

    /// Waits for a change on HackMD, runs `done` with its result, and reads the lists again. Another
    /// workspace shown meanwhile is left alone.
    pub(super) fn change_hackmd<T: 'static, E: Display + 'static>(
        &mut self,
        failed: &'static str,
        change: impl Future<Output = Result<T, E>> + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let scope = self.scope();
        cx.spawn(async move |this, cx| {
            let changed = change.await;
            this.update(cx, |this, cx| {
                let shown = this.scope() == scope;
                match changed {
                    Ok(value) if shown => done(this, value, cx),
                    Ok(_) => {}
                    Err(e) => this.error(format!("{failed} {e}"), cx),
                }
                if shown {
                    this.load_notes(cx);
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    // Notes.

    pub(super) fn rename_hackmd_note(
        &mut self,
        (service, team): Place,
        id: &str,
        title: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(note) = self.tree.notes.iter_mut().find(|n| n.id == id) {
            note.title = title.to_owned();
        }
        let id = id.to_owned();
        let change = UpdateNote { title: Some(title.to_owned()), ..Default::default() };
        self.change_hackmd(
            "Failed to rename note.",
            async move { service.update_note(team.as_deref(), &id, &change).await },
            |this, note, cx| this.hackmd_note_changed(&note, cx),
            cx,
        );
    }

    /// Moves a note into a folder (`None`: the top level).
    pub(super) fn move_hackmd_note(
        &mut self,
        (service, team): Place,
        id: &str,
        folder: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if let Some(note) = self.tree.notes.iter_mut().find(|n| n.id == id) {
            note.folder = folder.map(str::to_owned);
        }
        let (id, folder) = (id.to_owned(), folder.map(str::to_owned));
        let change = UpdateNote { parent_folder_id: Some(folder.clone()), ..Default::default() };
        self.change_hackmd(
            "Failed to move note.",
            async move { service.update_note(team.as_deref(), &id, &change).await },
            move |this, note, cx| {
                this.hackmd_note_changed(&note, cx);
                this.reveal_folder(folder.as_deref());
                this.desk.selected_folder = folder;
                this.preview_note(&note.note.id, cx);
            },
            cx,
        );
    }

    /// Shows a changed note's title in its tabs.
    pub(super) fn hackmd_note_changed(&mut self, changed: &Document, cx: &mut Context<Self>) {
        let mut note = Note::new(self.identity(&changed.note.id), &changed.note.title);
        note.updated_at = changed.note.updated_at_millis;
        self.desk.tabs.note_changed(&note);
        self.settle(cx);
    }

    /// Creates a note and opens it.
    pub(super) fn create_hackmd_note(
        &mut self,
        failed: &'static str,
        note: impl Future<Output = Result<CreateNote, Error>> + 'static,
        done: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        let Some((service, team)) = self.hackmd_place() else { return };
        self.change_hackmd(
            failed,
            async move { service.create_note(team.as_deref(), &note.await?).await },
            move |this, created, cx| {
                this.tree.notes.push(crate::tree::Note {
                    id: created.note.id.clone(),
                    title: created.note.title.clone(),
                    ..Default::default()
                });
                this.preview_note(&created.note.id, cx);
                if let Some(done) = done {
                    this.notice(ToastKind::Success, done, cx);
                }
            },
            cx,
        );
    }

    pub(super) fn duplicate_hackmd_note(&mut self, place: Place, id: &str, cx: &mut Context<Self>) {
        let (service, team) = place;
        let (id, folder) = (id.to_owned(), self.find_note(id).and_then(|n| n.folder.clone()));
        let copy = async move {
            let read = match service.note(team.as_deref(), &id).await {
                Fetched::Remote(read) => read,
                Fetched::Failed { error, .. } => return Err(error),
            };
            let title = Some(read.note.title.trim()).filter(|t| !t.is_empty()).unwrap_or("Untitled");
            Ok(CreateNote {
                title: Some(format!("Copy of {title}")),
                content: Some(read.content),
                description: Some(read.note.description),
                tags: Some(read.note.tags),
                read_permission: Some(read.note.read_permission),
                write_permission: Some(read.note.write_permission),
                parent_folder_id: folder,
                ..Default::default()
            })
        };
        self.create_hackmd_note("Failed to duplicate note.", copy, None, cx);
    }

    /// Moves a note to HackMD's trash and closes its tabs, with any unsaved text. A personal note can
    /// be brought back for a few seconds.
    pub(super) fn delete_hackmd_note(
        &mut self,
        (service, team): Place,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (id, scope) = (id.to_owned(), self.scope());
        let title = self.find_note(&id).map(|n| n.title.clone()).unwrap_or_default();
        let deleted = Identity::new("hackmd", team.as_deref(), &id);
        let next = self.row_after(&id);
        cx.spawn_in(window, async move |this, cx| {
            let result = service.delete_note(team.as_deref(), &id).await;
            this.update_in(cx, |this, window, cx| {
                if let Err(e) = result {
                    return this.error(format!("Failed to delete note. {e}"), cx);
                }
                if let Some(desk) = this.desk_mut(&scope) {
                    desk.tabs.close_note(&deleted);
                }
                if this.scope() == scope {
                    this.focus_row(next, window, cx);
                    this.load_notes(cx);
                }
                if team.is_some() {
                    return this.notice(ToastKind::Success, "Note deleted.", cx);
                }
                let undo = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                    this.restore_hackmd_note(&id, &title, cx)
                };
                this.notice_with("Note deleted.", "Undo", undo, UNDO_FOR, cx);
            })
            .ok();
        })
        .detach();
    }

    fn restore_hackmd_note(&mut self, id: &str, title: &str, cx: &mut Context<Self>) {
        let Some(service) = self.account.as_ref().map(|a| a.service.clone()) else { return };
        let (id, title) = (id.to_owned(), super::documents::shown_title(title).to_owned());
        self.change_hackmd(
            "Failed to restore note.",
            async move {
                let restored = service.restore_notes(std::slice::from_ref(&id)).await;
                match restored.map_err(|e| e.to_string())?.get(&id) {
                    Some(Restored::Success) => Ok(()),
                    Some(Restored::Failure(failure)) => Err(why_not_restored(*failure).to_owned()),
                    None => Err(why_not_restored(RestoreFailure::Unknown).to_owned()),
                }
            },
            move |this, (), cx| this.notice(ToastKind::Success, format!("Restored “{title}”."), cx),
            cx,
        );
    }

    // Folders.

    /// Creates a folder in `parent` (`None`: the top level) and selects it.
    pub(super) fn create_hackmd_folder(
        &mut self,
        (service, team): Place,
        folder: CreateFolder,
        cx: &mut Context<Self>,
    ) {
        let parent = folder.parent_folder_id.clone();
        self.change_hackmd(
            "Failed to create folder.",
            async move { service.create_folder(team.as_deref(), &folder).await },
            move |this, created, _| {
                this.reveal_folder(parent.as_deref());
                this.desk.selected_folder = Some(created.id).filter(|id| !id.is_empty());
            },
            cx,
        );
    }

    /// Changes a folder's name, or also its description, icon and colour.
    pub(super) fn update_hackmd_folder(
        &mut self,
        (service, team): Place,
        id: &str,
        change: UpdateFolder,
        cx: &mut Context<Self>,
    ) {
        if let Some(folder) = self.tree.folders.iter_mut().find(|f| f.id == id) {
            folder.name = change.name.clone().unwrap_or_else(|| folder.name.clone());
            folder.icon = change.icon.clone().unwrap_or_else(|| folder.icon.clone());
            folder.color = change.color.clone().unwrap_or_else(|| folder.color.clone());
            folder.description = change.description.clone().unwrap_or_else(|| folder.description.clone());
        }
        let folder = id.to_owned();
        self.change_hackmd(
            "Failed to rename folder.",
            async move { service.update_folder(team.as_deref(), &folder, &change).await },
            |this, folder, _| {
                this.desk.selected_folder = Some(folder.id).filter(|id| !id.is_empty());
            },
            cx,
        );
    }

    /// Moves a folder into another (`None`: the top level). `siblings` is the order of the folders
    /// there, with this one in its new place; without it, HackMD keeps the order it has.
    pub(super) fn move_hackmd_folder(
        &mut self,
        (service, team): Place,
        id: &str,
        to: Option<&str>,
        siblings: Option<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        let from = self.tree.folder(id).and_then(|f| f.parent.clone());
        self.tree.place_folder(id, to, siblings.as_deref());
        let (id, to) = (id.to_owned(), to.map(str::to_owned));
        let opened = to.clone();
        self.change_hackmd(
            "Failed to move folder.",
            async move {
                let team = team.as_deref();
                if from != to {
                    let change = UpdateFolder { parent_folder_id: Some(to.clone()), ..Default::default() };
                    service.update_folder(team, &id, &change).await?;
                }
                let Some(siblings) = siblings else { return Ok(()) };
                // HackMD takes the order of every folder at once, so it is read just before.
                let order = match service.folder_order(team).await {
                    Fetched::Remote(order) => order,
                    Fetched::Failed { error, .. } => return Err(error),
                };
                let order = folders::place_folder(order, &id, to.as_deref(), &siblings);
                service.update_folder_order(team, &order).await
            },
            move |this, (), _| this.reveal_folder(opened.as_deref()),
            cx,
        );
    }

    /// Deletes a folder. HackMD moves its notes out of it.
    pub(super) fn delete_hackmd_folder(&mut self, (service, team): Place, id: &str, cx: &mut Context<Self>) {
        let parent = self.tree.folder(id).and_then(|f| f.parent.clone());
        let id = id.to_owned();
        self.change_hackmd(
            "Failed to delete folder.",
            async move { service.delete_folder(team.as_deref(), &id).await },
            move |this, (), cx| {
                this.desk.selected_folder = parent;
                this.notice(ToastKind::Success, "Folder deleted.", cx);
            },
            cx,
        );
    }
}

/// Why HackMD did not restore a note.
pub(super) fn why_not_restored(failure: RestoreFailure) -> &'static str {
    match failure {
        RestoreFailure::NotFound => "Already removed or restored.",
        RestoreFailure::PermissionDenied => "You can’t restore this note.",
        RestoreFailure::InternalError => "HackMD couldn’t restore it. Try again.",
        RestoreFailure::Unknown => "HackMD didn’t restore it. Try again.",
    }
}
