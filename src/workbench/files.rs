//! Files in and out of the sidebar's tree, as in Finder.
//!
//! - Files from another app, dropped or pasted, are copied in: Markdown files become notes, and a Local
//!   Vault also takes folders with all they hold.
//! - The notes and folders of a Local Vault are files, so they can be copied, and dragged out of the
//!   window, for another app.

use super::dragging::{Dragged, DropPlace};
use super::sidebar::Item;
use super::{ToastKind, Workbench};
use crate::assets::Icon;
use crate::dialog::Dialog;
use crate::hackmd::CreateNote;
use crate::menu;
use crate::settings::VaultChange;
use crate::tree::{TreeItems, vault_folder_id, vault_folder_path};
use crate::vault::NewNote;
use gpui::{App, AppContext, Context, ExternalDragPayload, FileDragPaths, PathPromptOptions, Window};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

/// How long files are held over a closed folder before it opens.
const OPEN_AFTER: Duration = Duration::from_millis(700);
const MAX_MARKDOWN_BYTES: u64 = 10 * 1024 * 1024;

/// The files on the system's clipboard. GPUI reads and writes only text and pictures there.
pub trait FileClipboard {
    fn copy(&self, paths: &[PathBuf]) -> Result<(), String>;
    fn paste(&self) -> Vec<PathBuf>;
}

/// Kept open, because on Linux the app that copied answers each paste.
#[derive(Default)]
pub(super) struct SystemClipboard(RefCell<Option<arboard::Clipboard>>);

impl SystemClipboard {
    fn with<T>(
        &self,
        run: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>,
    ) -> Result<T, String> {
        let mut clipboard = self.0.borrow_mut();
        let clipboard = match &mut *clipboard {
            Some(clipboard) => clipboard,
            none => none.insert(arboard::Clipboard::new().map_err(|e| e.to_string())?),
        };
        run(clipboard).map_err(|e| e.to_string())
    }
}

impl FileClipboard for SystemClipboard {
    fn copy(&self, paths: &[PathBuf]) -> Result<(), String> {
        self.with(|clipboard| clipboard.set().file_list(paths))
    }

    fn paste(&self) -> Vec<PathBuf> {
        self.with(|clipboard| clipboard.get().file_list()).unwrap_or_default()
    }
}

/// Files that were dropped or pasted on the tree.
#[derive(Debug, Default, PartialEq, Eq)]
struct FilesToAdd {
    notes: Vec<PathBuf>,
    folders: Vec<PathBuf>,
    /// How many are neither.
    others: usize,
}

fn is_note_file(path: &Path) -> bool {
    let extension = path.extension().map(|e| e.to_string_lossy().to_lowercase());
    extension.is_some_and(|e| ["md", "markdown", "txt"].contains(&e.as_str()))
}

fn sort_files(paths: &[PathBuf]) -> FilesToAdd {
    let mut files = FilesToAdd::default();
    for path in paths {
        if path.is_dir() {
            files.folders.push(path.clone());
        } else if is_note_file(path) {
            files.notes.push(path.clone());
        } else {
            files.others += 1;
        }
    }
    files
}

/// The first `# heading`, or else the file's name.
fn title_of(content: &str, path: &Path) -> String {
    let heading = content.lines().find_map(|line| {
        let rest = line.strip_prefix('#')?;
        let heading = rest.trim_start();
        let heading = (heading.len() < rest.len()).then(|| heading.trim_end())?;
        // Closing marks are not part of it.
        let open = heading.trim_end_matches('#');
        let heading = if open.ends_with(char::is_whitespace) { open.trim_end() } else { heading };
        (!heading.is_empty()).then_some(heading)
    });
    heading.map_or_else(|| file_title(path), str::to_owned)
}

fn file_title(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().trim().to_owned();
    if stem.is_empty() { "Untitled".into() } else { stem }
}

fn read_note_file(path: &Path) -> Result<String, String> {
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > MAX_MARKDOWN_BYTES {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        return Err(format!("“{name}” is larger than 10 MiB."));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// What was added, by id, and what went wrong.
#[derive(Default)]
struct Added {
    items: TreeItems,
    errors: Vec<String>,
}

impl Workbench {
    /// Replaces the clipboard for files. Tests use one of their own.
    pub fn set_file_clipboard(&mut self, clipboard: impl FileClipboard + 'static) {
        self.file_clipboard = Rc::new(clipboard);
    }

    /// A menu item for copying, with its keys.
    pub(super) fn copy_item(
        &self,
        label: impl Into<gpui::SharedString>,
        copy: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> menu::Item {
        let keys = if Self::is_mac(cx) { "⌘C" } else { "Ctrl+C" };
        Self::item(cx, Icon::Copy, label, copy).keys(Some(keys.into()))
    }

    // Out.

    /// Where these notes and folders are on disk, folders first. HackMD's are no files.
    pub(super) fn paths_of(&self, items: &TreeItems) -> Option<Vec<PathBuf>> {
        let folders: Vec<&str> = items.folders.iter().filter_map(|id| vault_folder_path(id)).collect();
        let notes: Vec<&str> = items.notes.iter().map(String::as_str).collect();
        if self.workspace.is_hackmd() {
            return None;
        }
        self.vault.file_paths(self.vault_id().as_deref(), &folders, &notes).ok()
    }

    pub(super) fn copy_as_files(&mut self, items: &TreeItems, cx: &mut Context<Self>) {
        let Some(paths) = self.paths_of(items) else {
            return self.error("Failed to copy the files.", cx);
        };
        if let Err(e) = self.file_clipboard.copy(&paths) {
            self.error(format!("Failed to copy the files. {e}"), cx);
        }
    }

    /// Cmd or Ctrl+C in the tree. HackMD's notes are no files: what was copied before stays.
    pub(super) fn copy_at_cursor(&mut self, cx: &mut Context<Self>) {
        if !self.workspace.is_hackmd()
            && let Some(items) = self.items_at_cursor()
        {
            self.copy_as_files(&items, cx);
        }
    }

    /// The files to hand to the system once a drag leaves the window.
    pub(super) fn drag_out(&self, item: &Item) -> Option<ExternalDragPayload> {
        let items = match (&self.sidebar.dragged, item) {
            (Some(Dragged::Items(items)), _) => items.clone(),
            (_, Item::Note(id)) => TreeItems::note(id),
            (_, Item::Folder(id)) => TreeItems::folder(id),
            _ => return None,
        };
        let folders = items.folders.len();
        let paths = self.paths_of(&items)?.into_iter().enumerate();
        Some(ExternalDragPayload::Files(FileDragPaths::new(paths.map(|(i, path)| (path, i < folders)))))
    }

    // In.

    /// Whether the list shown takes files: the tree, or nothing yet.
    pub(super) fn takes_files(&self, cx: &App) -> bool {
        self.sidebar.panel.is_none() && !self.lists_results(cx) && !self.is_loading()
    }

    /// Follows files held over the tree. A closed folder opens after a while.
    pub(super) fn files_over_tree(&mut self, paths: &[PathBuf], y: Option<f32>, cx: &mut Context<Self>) {
        self.sidebar.dragged = Some(Dragged::Files);
        let can_hold = |path: &PathBuf| is_note_file(path) || path.is_dir();
        let takes = self.takes_files(cx) && paths.iter().any(can_hold);
        let before = self.sidebar.drop.clone();
        self.drag_over_tree(None, y.filter(|_| takes), cx);
        if self.sidebar.drop == before {
            return;
        }
        let over = self.sidebar.drop.as_ref().and_then(|place| place.folder.clone());
        let closed = over.filter(|folder| !self.desk.open_folders.contains(folder));
        self.sidebar.held = closed.map(|folder| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(OPEN_AFTER).await;
                this.update(cx, |this, cx| {
                    if cx.has_active_drag()
                        && this.sidebar.drop == Some(DropPlace::inside(Some(folder.clone())))
                    {
                        this.desk.open_folders.insert(folder);
                        cx.notify();
                    }
                })
                .ok();
            })
        });
    }

    pub(super) fn drop_files(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.held = None;
        if let Some(place) = self.sidebar.drop.take() {
            self.add_files(paths, place.folder, true, window, cx);
        }
        cx.notify();
    }

    /// Cmd or Ctrl+V in the tree: files go into the folder with the keyboard, or beside the note.
    pub(super) fn paste_at_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.file_clipboard.paste();
        if paths.is_empty() || !self.takes_files(cx) {
            return;
        }
        let folder = match &self.sidebar.cursor {
            Item::Folder(id) => Some(id.clone()),
            Item::Note(id) => self.find_note(id).and_then(|note| note.folder.clone()),
            Item::Root | Item::Tag(_) => None,
        };
        self.add_files(&paths, folder, false, window, cx);
    }

    /// Adds files dropped or pasted on the tree to a folder (`None`: the top level).
    fn add_files(
        &mut self,
        paths: &[PathBuf],
        folder: Option<String>,
        dropped: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut files = sort_files(paths);
        if self.workspace.is_hackmd() && !files.folders.is_empty() {
            self.error("Folders can’t be added to HackMD. Add Markdown files instead.", cx);
            files.folders.clear();
        } else if files.others > 0 {
            self.error("Only folders and Markdown files can be added.", cx);
        }
        // A folder dropped at the top level may be meant as one more folder to work in.
        if let ([from], true, None, true) = (&files.folders[..], files.notes.is_empty(), &folder, dropped) {
            return self.ask_about_folder(from.clone(), window, cx);
        }
        if !files.notes.is_empty() || !files.folders.is_empty() {
            self.add_sorted(files, folder, cx);
        }
    }

    fn ask_about_folder(&mut self, from: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = from.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let dialog = cx.new(|cx| {
            let title = format!("Copy “{name}” into this vault?");
            let detail = "HackDesk can also open the folder where it is, as a vault folder of its own.";
            Dialog::confirm(title, detail, "Copy Folder", cx).harmless().alternative("Open Folder")
        });
        let open = from.clone();
        self.open_dialog_with(
            dialog,
            move |this, _, _, cx| {
                this.add_sorted(FilesToAdd { folders: vec![from.clone()], ..Default::default() }, None, cx)
            },
            move |this, cx| {
                this.change_vault(VaultChange::Choose(open.to_string_lossy().into_owned()), cx);
            },
            window,
            cx,
        );
    }

    fn add_sorted(&mut self, files: FilesToAdd, folder: Option<String>, cx: &mut Context<Self>) {
        if self.workspace.is_hackmd() {
            return self.add_to_hackmd(files.notes, folder, cx);
        }
        let parent = folder.as_deref().and_then(vault_folder_path);
        let vault = self.vault_id();
        let mut added = Added::default();
        // One by one, so one that cannot be added does not stop the others.
        for from in &files.folders {
            match self.vault.import_folder(vault.as_deref(), from, parent) {
                Ok(changed) => {
                    added.items.folders.push(vault_folder_id(&changed.value.relative_path));
                    self.take_snapshot(changed.snapshot, cx);
                }
                Err(e) => added.errors.push(e.to_string()),
            }
        }
        for from in &files.notes {
            let created = read_note_file(from).and_then(|content| {
                // A copy among other files keeps its name.
                let title = file_title(from);
                let note = NewNote {
                    vault_id: vault.as_deref(),
                    title: Some(&title),
                    parent_path: parent,
                    content: &content,
                };
                self.vault.create_note(note).map_err(|e| e.to_string())
            });
            match created {
                Ok(changed) => {
                    added.items.notes.push(changed.value.note.id);
                    self.take_snapshot(changed.snapshot, cx);
                }
                Err(e) => added.errors.push(e),
            }
        }
        self.show_added(added, cx);
    }

    fn add_to_hackmd(&mut self, files: Vec<PathBuf>, folder: Option<String>, cx: &mut Context<Self>) {
        let Some((service, team)) = self.hackmd_place() else { return };
        self.change_hackmd(
            "Failed to add the files.",
            async move {
                let (mut added, mut notes) = (Added::default(), Vec::new());
                for from in files {
                    let note = read_note_file(&from).map(|content| CreateNote {
                        title: Some(title_of(&content, &from)),
                        content: Some(content),
                        parent_folder_id: folder.clone(),
                        ..Default::default()
                    });
                    let created = match note {
                        Ok(note) => {
                            service.create_note(team.as_deref(), &note).await.map_err(|e| e.to_string())
                        }
                        Err(e) => Err(e),
                    };
                    match created {
                        Ok(created) => notes.push(created.note),
                        Err(e) => added.errors.push(e),
                    }
                }
                Ok::<_, String>((added, notes, folder))
            },
            |this, (mut added, notes, folder), cx| {
                for note in notes {
                    added.items.notes.push(note.id.clone());
                    let (id, title) = (note.id, note.title);
                    let folder = folder.clone();
                    this.tree.notes.push(crate::tree::Note { id, title, folder, ..Default::default() });
                }
                this.show_added(added, cx);
            },
            cx,
        );
    }

    /// Opens the one note added, or says how many were.
    fn show_added(&mut self, Added { items, errors }: Added, cx: &mut Context<Self>) {
        match (items.count(), items.notes.first(), items.folders.first()) {
            (1, Some(note), _) => self.preview_note(note, cx),
            (1, _, Some(folder)) => self.desk.selected_folder = Some(folder.clone()),
            (0, ..) => {}
            (count, ..) => self.notice(ToastKind::Success, format!("Added {count} items."), cx),
        }
        match &errors[..] {
            [] => {}
            [error] => self.error(error.clone(), cx),
            [error, ..] => self.error(format!("{} items could not be added. {error}", errors.len()), cx),
        }
        cx.notify();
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
            let read = read_note_file(path);
            this.update(cx, |this, cx| {
                let content = match read {
                    Ok(content) => content,
                    Err(e) => return this.error(format!("Failed to import note. {e}"), cx),
                };
                let title = title_of(&content, path);
                if this.hackmd_place().is_some() {
                    let note = CreateNote {
                        title: Some(title),
                        content: Some(content),
                        parent_folder_id: this.desk.selected_folder.clone(),
                        ..Default::default()
                    };
                    let done = Some("Markdown note imported.");
                    let note = async move { Ok(note) };
                    return this.create_hackmd_note("Failed to import note.", note, done, cx);
                }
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_called_by_its_first_heading() {
        let title = |content: &str| title_of(content, Path::new("/tmp/My agenda.md"));
        assert_eq!(title("text\n## Not this\n#  Plan ##\n# Later"), "Plan");
        assert_eq!(title("# C#"), "C#");
        assert_eq!(title("#tag\n# \ntext"), "My agenda");
    }

    #[test]
    fn files_are_sorted_into_notes_folders_and_others() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_path_buf();
        let paths = [folder.clone(), "/a/Plan.MD".into(), "/a/notes.txt".into(), "/a/photo.pdf".into()];
        let files = sort_files(&paths);
        assert_eq!(files.folders, [folder]);
        assert_eq!((files.notes, files.others), (paths[1..3].to_vec(), 1));
    }
}
