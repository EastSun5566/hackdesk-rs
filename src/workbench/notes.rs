//! Creating, renaming, moving and deleting notes and folders in a Local Vault.
//!
//! Each goes through `VaultService`, then the workbench takes the folder's new state and shows the
//! change in the note's tabs. As in HackDesk, renaming and moving a note name the revision it was
//! last read or saved at, so a file changed outside the app is not renamed under its new text.
//! Moving to the trash asks first.

use super::{ToastKind, Workbench};
use crate::dialog::Dialog;
use crate::menu::Menu;
use crate::text_field::TextField;
use crate::tree::{vault_folder_id, vault_folder_path};
use crate::vault::{Changed, Document as VaultDocument, NewNote, Revision, VaultError};
use gpui::{AppContext, Context, Entity, Focusable, PathPromptOptions, Window};
use hackdesk_workspace::Note;
use std::path::Path;

/// Moves a file to the system trash. Tests use one that does not.
pub type Trash = Box<dyn Fn(&Path) -> std::io::Result<()>>;

/// The system trash.
pub(super) fn system_trash() -> Trash {
    Box::new(|path| trash::delete(path).map_err(std::io::Error::other))
}

/// A row of the sidebar whose name is being edited.
pub(super) struct Renaming {
    pub item: super::sidebar::Item,
    pub field: Entity<TextField>,
}

impl Workbench {
    /// Replaces how files are moved to the trash.
    pub fn set_trash(&mut self, trash: impl Fn(&Path) -> std::io::Result<()> + 'static) {
        self.trash = Box::new(trash);
    }

    /// The selected folder's path in the vault; `None` at the root.
    pub(super) fn selected_vault_path(&self) -> Option<String> {
        self.desk.selected_folder.as_deref().and_then(vault_folder_path).map(str::to_owned)
    }

    // Notes.

    /// Asks for the title of a new note in a folder.
    pub(super) fn ask_new_note(&mut self, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.desk.selected_folder = Some(folder.to_owned());
        let dialog =
            cx.new(|cx| Dialog::prompt("New Note", "The first line of the note.", "", "Create Note", cx));
        self.open_dialog(
            dialog,
            |this, title, window, cx| {
                let title = title.trim();
                if !title.is_empty() {
                    this.create_note(title, &format!("# {title}\n\n"), window, cx);
                }
            },
            window,
            cx,
        );
    }

    /// Creates a note in the selected folder, and opens it.
    fn create_note(&mut self, title: &str, content: &str, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.selected_vault_path();
        let input =
            NewNote { title: Some(title), parent_path: folder.as_deref(), content, ..Default::default() };
        match self.vault.create_note(input) {
            Ok(changed) => {
                self.take_snapshot(changed.snapshot, cx);
                self.open_note(&changed.value.note.id, window, cx);
            }
            Err(e) => self.fail("Failed to create note.", &e, cx),
        }
    }

    pub(super) fn duplicate_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let note = match self.vault.read_note(id) {
            Ok(note) => note,
            Err(e) => return self.fail("Failed to duplicate note.", &e, cx),
        };
        let folder = note.note.parent_path.as_deref().map(vault_folder_id);
        self.desk.selected_folder = folder;
        self.create_note(&format!("{} copy", note.note.title), &note.content, window, cx);
    }

    /// Copies a Markdown file the user chooses into the selected folder.
    pub(super) fn import_markdown(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else { return };
            let Some(path) = paths.first() else { return };
            let read = std::fs::read_to_string(path);
            let title = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            this.update(cx, |this, cx| {
                let content = match read {
                    Ok(content) => content,
                    Err(e) => return this.error(format!("Failed to import note. {e}"), cx),
                };
                let folder = this.selected_vault_path();
                let input = NewNote {
                    title: Some(&title),
                    parent_path: folder.as_deref(),
                    content: &content,
                    ..Default::default()
                };
                match this.vault.create_note(input) {
                    Ok(changed) => {
                        this.take_snapshot(changed.snapshot, cx);
                        this.preview_note(&changed.value.note.id, cx);
                        this.notice(ToastKind::Success, "Markdown note imported.", cx);
                    }
                    Err(e) => this.fail("Failed to import note.", &e, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    /// Asks for a new title for a note.
    pub fn ask_rename(&mut self, note_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.tree.note(note_id) else { return };
        let (id, title) = (note_id.to_owned(), note.title.clone());
        let dialog = cx.new(|cx| {
            Dialog::prompt("Rename Note", "The note's file takes the new name.", &title, "Rename", cx)
        });
        self.open_dialog(dialog, move |this, text, _, cx| this.rename_note(&id, &text, cx), window, cx);
    }

    /// Renames a note's file. A blank or unchanged title changes nothing.
    pub fn rename_note(&mut self, note_id: &str, title: &str, cx: &mut Context<Self>) {
        let title = title.trim();
        if title.is_empty() || self.tree.note(note_id).is_none_or(|n| n.title == title) {
            return;
        }
        match self.vault.rename_note(note_id, title, self.open_revision(note_id).as_ref()) {
            Ok(changed) => self.relocated(changed, cx),
            Err(e) => self.fail("Failed to rename note.", &e, cx),
        }
    }

    /// Moves a note into a folder, by id (`None`: the root), keeping its name if free.
    pub fn move_note(&mut self, note_id: &str, folder: Option<&str>, cx: &mut Context<Self>) {
        if self.tree.note(note_id).is_some_and(|n| n.folder.as_deref() == folder) {
            return;
        }
        let parent = folder.and_then(vault_folder_path);
        match self.vault.move_note(note_id, parent, self.open_revision(note_id).as_ref()) {
            Ok(changed) => {
                self.relocated(changed, cx);
                self.reveal_folder(folder);
                self.desk.selected_folder = folder.map(str::to_owned);
            }
            Err(e) => self.fail("Failed to move note.", &e, cx),
        }
    }

    /// Asks before moving a note to the trash.
    pub fn ask_delete(&mut self, note_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.tree.note(note_id) else { return };
        let id = note_id.to_owned();
        let message = format!("Move “{}” to Trash?", note.title);
        let detail = "Its Markdown file goes to the system trash.";
        let dialog = cx.new(|cx| Dialog::confirm(message, detail, "Move to Trash", cx));
        self.open_dialog(dialog, move |this, _, window, cx| this.delete_note(&id, window, cx), window, cx);
    }

    /// Moves a note's file to the trash and closes its tabs, with any unsaved text.
    pub fn delete_note(&mut self, note_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.vault.trash_note(note_id, |path| (self.trash)(path)) {
            Ok(snapshot) => {
                let note = self.identity(note_id);
                self.desk.tabs.close_note(&note);
                self.take_snapshot(snapshot, cx);
                self.focus_content(window, cx);
                self.notice(ToastKind::Success, "Note moved to Trash.", cx);
            }
            Err(e) => self.fail("Failed to delete note.", &e, cx),
        }
    }

    /// The revision an open note was last read or saved at.
    fn open_revision(&self, note_id: &str) -> Option<Revision> {
        let tab = self.desk.tabs.tab_of(&self.identity(note_id))?;
        match &self.desk.saved(tab)?.version {
            super::documents::Version::Local(revision) => Some(revision.clone()),
            super::documents::Version::Hackmd(_) => None,
        }
    }

    /// Takes a renamed or moved note's new title and place.
    fn relocated(&mut self, changed: Changed<VaultDocument>, cx: &mut Context<Self>) {
        let note = changed.value.note;
        let identity = self.identity(&note.id);
        self.set_version(&self.scope(), &identity, super::documents::Version::Local(note.revision));
        self.take_snapshot(changed.snapshot, cx);
        let mut summary = Note::new(identity, &note.title);
        summary.updated_at = note.updated_at_millis.map(|t| t as i64);
        self.desk.tabs.note_changed(&summary);
        self.settle(cx);
    }

    pub(super) fn reveal_note_file(&mut self, note_id: &str, cx: &mut Context<Self>) {
        if let Err(e) = self.vault.reveal_note(note_id, |path| cx.reveal_path(path)) {
            self.fail("Failed to show the note.", &e, cx);
        }
    }

    // Folders.

    /// Asks for the name of a new folder in `parent`, or else in the selected folder.
    pub(super) fn ask_new_folder(
        &mut self,
        parent: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parent = parent.map(str::to_owned).or_else(|| self.desk.selected_folder.clone());
        let place = parent.as_deref().and_then(|id| self.tree.folder(id)).map(|f| f.name.clone());
        let description = match place {
            Some(name) => format!("In “{name}”."),
            None => format!("In “{}”.", self.workspace_name()),
        };
        let dialog = cx.new(|cx| Dialog::prompt("New Folder", description, "", "Create Folder", cx));
        self.open_dialog(
            dialog,
            move |this, name, _, cx| {
                if name.trim().is_empty() {
                    return;
                }
                let path = parent.as_deref().and_then(vault_folder_path);
                match this.vault.create_folder(this.vault_id().as_deref(), path, name.trim()) {
                    Ok(changed) => {
                        this.take_snapshot(changed.snapshot, cx);
                        this.reveal_folder(parent.as_deref());
                        this.desk.selected_folder = Some(changed.value.id);
                    }
                    Err(e) => this.fail("Failed to create folder.", &e, cx),
                }
            },
            window,
            cx,
        );
    }

    fn vault_id(&self) -> Option<String> {
        self.snapshot.as_ref().map(|s| s.vault_id.clone())
    }

    pub(super) fn ask_rename_folder(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.tree.folder(id) else { return };
        let (id, name) = (id.to_owned(), folder.name.clone());
        let dialog = cx.new(|cx| {
            Dialog::prompt("Rename Folder", "Notes and folders inside stay in it.", &name, "Rename", cx)
        });
        self.open_dialog(dialog, move |this, text, _, cx| this.rename_folder(&id, &text, cx), window, cx);
    }

    fn rename_folder(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        let name = name.trim();
        let Some(path) = vault_folder_path(id) else { return };
        if name.is_empty() || self.tree.folder(id).is_none_or(|f| f.name == name) {
            return;
        }
        match self.vault.rename_folder(self.vault_id().as_deref(), path, name) {
            Ok(changed) => {
                self.folder_moved(path, &changed.value.relative_path);
                self.take_snapshot(changed.snapshot, cx);
            }
            Err(e) => self.fail("Failed to rename folder.", &e, cx),
        }
    }

    /// Moves a folder into another (`None`: the root).
    pub(super) fn move_folder(&mut self, id: &str, parent: Option<&str>, cx: &mut Context<Self>) {
        let inside_itself = self.tree.path(parent).iter().any(|f| f.id == id);
        let same = self.tree.folder(id).is_none_or(|f| f.parent.as_deref() == parent);
        let Some(path) = vault_folder_path(id).filter(|_| !inside_itself && !same) else { return };
        let parent = parent.and_then(vault_folder_path);
        match self.vault.move_folder(self.vault_id().as_deref(), path, parent) {
            Ok(snapshot) => {
                let name = path.rsplit('/').next().unwrap_or(path);
                let moved = parent.map_or_else(|| name.to_owned(), |p| format!("{p}/{name}"));
                self.folder_moved(path, &moved);
                self.reveal_folder(parent.map(vault_folder_id).as_deref());
                self.take_snapshot(snapshot, cx);
            }
            Err(e) => self.fail("Failed to move folder.", &e, cx),
        }
    }

    /// Keeps open folders open and the selected one selected under a folder's new path.
    fn folder_moved(&mut self, from: &str, to: &str) {
        let renamed = |id: &str| -> String {
            match vault_folder_path(id).and_then(|p| p.strip_prefix(from)) {
                Some(rest) if rest.is_empty() || rest.starts_with('/') => {
                    vault_folder_id(&format!("{to}{rest}"))
                }
                _ => id.to_owned(),
            }
        };
        self.desk.open_folders = self.desk.open_folders.iter().map(|id| renamed(id)).collect();
        self.desk.selected_folder = self.desk.selected_folder.as_deref().map(renamed);
    }

    pub(super) fn ask_delete_folder(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.tree.folder(id) else { return };
        let id = id.to_owned();
        let message = format!("Move “{}” to Trash?", folder.name);
        let detail = "The folder and everything in it go to the system trash.";
        let dialog = cx.new(|cx| Dialog::confirm(message, detail, "Move to Trash", cx));
        self.open_dialog(dialog, move |this, _, _, cx| this.delete_folder(&id, cx), window, cx);
    }

    fn delete_folder(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(path) = vault_folder_path(id) else { return };
        let inside =
            |note: &&crate::tree::Note| self.tree.path(note.folder.as_deref()).iter().any(|f| f.id == id);
        let gone: Vec<String> = self.tree.notes.iter().filter(inside).map(|n| n.id.clone()).collect();
        match self.vault.trash_folder(self.vault_id().as_deref(), path, |path| (self.trash)(path)) {
            Ok(snapshot) => {
                for note in gone {
                    self.desk.tabs.close_note(&self.identity(&note));
                }
                self.desk.selected_folder = None;
                self.take_snapshot(snapshot, cx);
                self.notice(ToastKind::Success, "Folder moved to Trash.", cx);
            }
            Err(e) => self.fail("Failed to delete folder.", &e, cx),
        }
    }

    pub(super) fn reveal_folder_file(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(path) = vault_folder_path(id) else { return };
        let vault = self.vault_id();
        if let Err(e) = self.vault.reveal_folder(vault.as_deref(), path, |path| cx.reveal_path(path)) {
            self.fail("Failed to show the folder.", &e, cx);
        }
    }

    // Renaming in the sidebar.

    /// Turns a row's name into a text box.
    pub(super) fn start_rename(
        &mut self,
        item: super::sidebar::Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use super::sidebar::Item;
        let name = match &item {
            Item::Note(id) => self.tree.note(id).map(|n| n.title.clone()),
            Item::Folder(id) => self.tree.folder(id).map(|f| f.name.clone()),
            Item::Root => None,
        };
        let Some(name) = name else { return };
        let field = cx.new(|cx| {
            let mut field = TextField::new(&name, "", cx);
            field.select_all(cx);
            field
        });
        window.focus(&field.focus_handle(cx), cx);
        self.sidebar.renaming = Some(Renaming { item, field });
        cx.notify();
    }

    /// Takes the name typed in the sidebar, or with `keep` false drops it.
    pub(super) fn finish_rename(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        use super::sidebar::Item;
        let Some(renaming) = self.sidebar.renaming.take() else { return };
        window.focus(&self.focus_handle, cx);
        let name = renaming.field.read(cx).text().to_owned();
        match renaming.item {
            Item::Note(id) if keep => self.rename_note(&id, &name, cx),
            Item::Folder(id) if keep => self.rename_folder(&id, &name, cx),
            _ => {}
        }
        cx.notify();
    }

    fn fail(&mut self, what: &str, error: &VaultError, cx: &mut Context<Self>) {
        self.error(format!("{what} {error}"), cx);
    }

    /// Draws a menu that is not beside a button.
    pub(super) fn render_floating_menu(&self) -> Option<gpui::AnyElement> {
        let open = self.menu.as_ref()?;
        match open.place {
            super::MenuPlace::At(position) => Some(Menu::at(&open.menu, position)),
            _ => None,
        }
    }
}
