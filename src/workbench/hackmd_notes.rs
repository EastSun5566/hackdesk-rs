//! Changes to the notes and folders of the HackMD workspace shown: renaming, moving, deleting and
//! restoring them. [`super::notes`] does the same in a Local Vault and asks here for HackMD.
//!
//! Each change is sent in the background. The sidebar shows a new name or place at once; when
//! HackMD answers, its lists are read again, which also puts back what a failed change showed.

use super::notes::deleted;
use super::{ToastKind, Workbench};
use crate::hackmd::{
    CreateFolder, CreateNote, Document, Error, Fetched, HackmdService, RestoreFailure, Restored,
    UpdateFolder, UpdateNote, Workspace,
};
use crate::tree::TreeItems;
use gpui::{Context, Window};
use hackdesk_workspace::{Identity, Note};
use std::fmt::Display;
use std::sync::Arc;
use std::time::Duration;

/// How long a deleted note can be brought back with a click.
const UNDO_FOR: Duration = Duration::from_secs(10);
/// HackMD brings back at most this many notes at once.
const RESTORE_BATCH: usize = 100;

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

    /// Deletes notes and folders and closes the tabs of the notes, with any unsaved text. HackMD moves
    /// the notes of a deleted folder out of it. Personal notes go to HackMD's trash, and can be brought
    /// back for a few seconds.
    pub(super) fn delete_on_hackmd(&mut self, items: TreeItems, window: &mut Window, cx: &mut Context<Self>) {
        let Some((service, team)) = self.hackmd_place() else { return };
        let (scope, next) = (self.scope(), self.row_after(&items));
        // A note in the history can be from another workspace.
        let notes: Vec<_> = items
            .notes
            .iter()
            .map(|id| (id.clone(), self.team_of(id), self.find_note(id).map(|n| n.title.clone())))
            .collect();
        let parents: Vec<_> =
            items.folders.iter().map(|id| self.tree.folder(id).and_then(|f| f.parent.clone())).collect();
        cx.spawn_in(window, async move |this, cx| {
            let (mut gone, mut failed) = (TreeItems::default(), None);
            let (mut closed, mut titles, mut selected) = (Vec::new(), Vec::new(), None);
            for (id, team, title) in notes {
                match service.delete_note(team.as_deref(), &id).await {
                    Ok(_) => {
                        closed.push(Identity::new("hackmd", team.as_deref(), &id));
                        titles.push((id.clone(), title.unwrap_or_default()));
                        gone.notes.push(id);
                    }
                    Err(e) => failed = failed.or_else(|| Some(format!("Failed to delete note. {e}"))),
                }
            }
            for (id, parent) in items.folders.into_iter().zip(parents) {
                match service.delete_folder(team.as_deref(), &id).await {
                    Ok(_) => {
                        selected = Some(parent);
                        gone.folders.push(id);
                    }
                    Err(e) => failed = failed.or_else(|| Some(format!("Failed to delete folder. {e}"))),
                }
            }
            this.update_in(cx, |this, window, cx| {
                if let Some(failed) = failed {
                    this.error(failed, cx);
                }
                if gone.count() == 0 {
                    return;
                }
                if let Some(desk) = this.desk_mut(&scope) {
                    closed.iter().for_each(|note| desk.tabs.close_note(note));
                    if let Some(selected) = selected {
                        desk.selected_folder = selected;
                    }
                }
                if this.scope() == scope {
                    this.focus_row(next, window, cx);
                    this.load_notes(cx);
                }
                let can_restore = gone.folders.is_empty() && closed.iter().all(|n| n.workspace.is_none());
                if !can_restore {
                    return this.notice(ToastKind::Success, deleted(&gone), cx);
                }
                let undo = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                    this.restore_hackmd_notes(titles.clone(), cx)
                };
                this.notice_with(deleted(&gone), "Undo", undo, UNDO_FOR, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Brings deleted notes back, given with their titles.
    fn restore_hackmd_notes(&mut self, notes: Vec<(String, String)>, cx: &mut Context<Self>) {
        let Some(service) = self.account.as_ref().map(|a| a.service.clone()) else { return };
        self.change_hackmd(
            "Failed to restore note.",
            async move {
                let (mut restored, mut failed) = (Vec::new(), None);
                for batch in notes.chunks(RESTORE_BATCH) {
                    let ids: Vec<String> = batch.iter().map(|(id, _)| id.clone()).collect();
                    let outcomes = service.restore_notes(&ids).await?;
                    for (id, title) in batch {
                        match outcomes.get(id) {
                            Some(Restored::Success) => restored.push(title.clone()),
                            Some(Restored::Failure(failure)) => failed = Some(*failure),
                            None => failed = Some(RestoreFailure::Unknown),
                        }
                    }
                }
                Ok::<_, Error>((restored, failed))
            },
            |this, (restored, failed), cx| {
                let what = match &restored[..] {
                    [] => None,
                    [title] => Some(format!("“{}”", super::documents::shown_title(title))),
                    notes => Some(format!("{} notes", notes.len())),
                };
                if let Some(what) = what {
                    this.notice(ToastKind::Success, format!("Restored {what}."), cx);
                }
                if let Some(failed) = failed {
                    this.error(why_not_restored(failed), cx);
                }
            },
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
