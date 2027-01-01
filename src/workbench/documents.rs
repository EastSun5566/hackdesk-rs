//! Open notes: reading, editing, saving and closing them.
//!
//! A [`Desk`] is what is open in one workspace. Its parts:
//! - `tabs`: the tabs and panes, and each note's unsaved text (`hackdesk-workspace`).
//! - `documents`: each open note as it was last read or saved, by the key of its unsaved text.
//! - `editors`: an editor per tab. Two tabs of one note show the same text.
//!
//! After any change to `tabs`, [`Workbench::settle`] reads notes that are new, makes the editors
//! the panes show, and drops what no tab needs.
//!
//! As in HackDesk, nothing is saved by itself: closing a tab with unsaved changes asks first. A
//! save names the revision it started from, so text changed elsewhere is never overwritten.

use super::book::OpenBook;
use super::links::TabHost;
use super::views::OpenView;
use super::{ToastKind, Workbench};
use crate::dialog::Dialog;
use crate::document::completions::NoHost;
use crate::editor::{Editor, EditorEvent, Embed};
use crate::hackmd::Workspace;
use crate::search::LinkKind;
use crate::tree::vault_folder_path;
use crate::vault::{NewNote, Revision};
use futures::FutureExt;
use futures::future::BoxFuture;
use gpui::{AppContext, Context, Entity, Focusable, Subscription, Task, Window};
use hackdesk_workspace::{Draft, Identity, Note, Tab, TabId, TabKind, Workspace as Tabs};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

/// What a note says when it changed on HackMD while it was edited here.
pub const CHANGED_ON_HACKMD: &str = "This note changed on HackMD. Your draft is still open.";
/// What a note says when its file changed while it was edited here.
pub const CHANGED_ON_DISK: &str = "File changed on disk. Your draft is still open.";

/// How long a note's header says that it was saved.
const SAVED_FOR: Duration = Duration::from_secs(2);

/// Notes on the New Tab page.
const MAX_RECENT: usize = 8;

/// What is open in one workspace.
#[derive(Default)]
pub struct Desk {
    pub tabs: Tabs,
    editors: HashMap<String, OpenEditor>,
    /// What tabs show in place of their editor.
    pub(super) views: HashMap<TabId, OpenView>,
    documents: HashMap<String, Document>,
    /// New notes being created on HackMD, by draft id.
    pub(super) creating: HashSet<String>,
    /// Open folders, by id. The rest are closed.
    pub(super) open_folders: HashSet<String>,
    /// What was moved in the sidebar, to undo it.
    pub(super) moves: super::moving::Moves,
    /// Where a new note goes, and the folder highlighted in the sidebar.
    pub(super) selected_folder: Option<String>,
    /// The user closed the last tab, so no note opens by itself.
    emptied: bool,
    /// Notes opened lately, newest first.
    pub(super) recent: Vec<String>,
    /// The note read as a book.
    pub(super) book: Option<OpenBook>,
    /// The note last shown, for opening a book when the user turns to it.
    pub(super) turned_to: Option<Identity>,
    /// The tab the sidebar last showed the place of.
    followed: Option<(TabId, Option<Identity>)>,
}

struct OpenEditor {
    editor: Entity<Editor>,
    _events: Subscription,
}

/// A note as it was last read or saved.
pub(super) enum Document {
    Reading(#[allow(dead_code, reason = "dropping it stops the read")] Task<()>),
    Unreadable(String),
    Open(Saved),
}

pub(super) struct Saved {
    pub text: String,
    pub version: Version,
    pub sync: Sync,
}

/// Which text a save replaces.
#[derive(Clone)]
pub(super) enum Version {
    /// A Local Vault file's.
    Local(Revision),
    /// A HackMD note's ETag; without one, a save cannot check for other edits.
    Hackmd(Option<String>),
}

#[derive(Default)]
pub(super) enum Sync {
    #[default]
    Idle,
    Saving(#[allow(dead_code, reason = "dropping it stops the save")] Task<()>),
    Failed(String),
    /// A HackMD note's copy kept on this computer, as HackMD did not answer. A save still asks HackMD
    /// first.
    Cached,
    /// The note changed where it is kept while it was edited. `refused`: a save found that out.
    Conflict {
        refused: bool,
    },
}

/// What a tab shows about its note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Loading,
    Cached,
    Unsaved,
    Saving,
    Saved,
    SaveFailed,
    Conflict,
}

impl Desk {
    pub(super) fn with_tabs(tabs: Tabs) -> Self {
        Self { tabs, ..Default::default() }
    }

    /// The editor of a tab, once it was shown.
    pub fn editor(&self, tab: &Tab) -> Option<&Entity<Editor>> {
        self.editors.get(&tab.editor_key()).map(|e| &e.editor)
    }

    pub(super) fn document(&self, tab: &Tab) -> Option<&Document> {
        self.documents.get(&tab.draft_key()?)
    }

    pub(super) fn saved(&self, tab: &Tab) -> Option<&Saved> {
        match self.document(tab)? {
            Document::Open(saved) => Some(saved),
            _ => None,
        }
    }

    fn saved_mut(&mut self, key: &str) -> Option<&mut Saved> {
        match self.documents.get_mut(key)? {
            Document::Open(saved) => Some(saved),
            _ => None,
        }
    }

    /// A note as it was just read, with its unsaved text taken into account. If that text was written
    /// over another version of the note, a save must not replace this one: the note is in conflict.
    fn under_draft(&self, key: &str, document: Document) -> Document {
        let Document::Open(mut saved) = document else { return document };
        if let Some(draft) = self.tabs.drafts().get(key)
            && let Some(base) = &draft.base_revision
            && draft.base_content.as_ref() != Some(&saved.text)
            && draft.content != saved.text
        {
            match &mut saved.version {
                Version::Local(revision) => revision.content_hash.clone_from(base),
                Version::Hackmd(etag) => *etag = Some(base.clone()),
            }
            let was = match self.documents.get(key) {
                Some(Document::Open(saved)) => Some(&saved.sync),
                _ => None,
            };
            saved.sync = Sync::Conflict { refused: matches!(was, Some(Sync::Conflict { refused: true })) };
        }
        Document::Open(saved)
    }

    /// The notes shown from their kept copies, without edits.
    pub(super) fn copies(&self) -> Vec<Identity> {
        let copies = self.tabs.tabs().iter().filter(|tab| self.status(tab) == Status::Cached);
        let mut notes: Vec<_> = copies.filter_map(|tab| tab.note().cloned()).collect();
        notes.dedup();
        notes
    }

    /// Whether a tab has text that is not saved.
    pub fn is_dirty(&self, tab: &Tab) -> bool {
        self.tabs.draft(tab).is_some_and(|draft| match tab.is_draft() {
            true => draft.is_meaningful(),
            false => draft.is_edited(),
        })
    }

    pub fn is_saving(&self, tab: &Tab) -> bool {
        match &tab.kind {
            TabKind::Draft { draft } => self.creating.contains(draft),
            _ => self.saved(tab).is_some_and(|s| matches!(s.sync, Sync::Saving(_))),
        }
    }

    pub fn status(&self, tab: &Tab) -> Status {
        let document = self.document(tab);
        match (document, self.saved(tab).map(|saved| &saved.sync)) {
            (Some(Document::Reading(_)), _) => Status::Loading,
            _ if self.is_saving(tab) => Status::Saving,
            (Some(Document::Unreadable(_)), _)
            | (_, Some(Sync::Failed(_) | Sync::Conflict { refused: true })) => Status::SaveFailed,
            (_, Some(Sync::Conflict { .. })) => Status::Conflict,
            _ if self.is_dirty(tab) => Status::Unsaved,
            (_, Some(Sync::Cached)) => Status::Cached,
            _ => Status::Saved,
        }
    }

    /// The tabs' titles, in the order they were opened.
    pub fn titles(&self) -> Vec<String> {
        self.tabs.tabs().iter().map(|t| t.title.clone()).collect()
    }

    /// What a tab shows in its editor: its unsaved text, or else the note as it was saved.
    pub(super) fn text(&self, tab: &Tab) -> Option<String> {
        match (self.tabs.draft(tab), &tab.kind) {
            (Some(draft), TabKind::Draft { .. }) => Some(draft.content.clone()),
            (Some(draft), _) if self.saved(tab).is_some() => Some(draft.content.clone()),
            _ => self.saved(tab).map(|s| s.text.clone()),
        }
    }
}

impl Workbench {
    /// Every editor, of every workspace.
    pub(super) fn editors(&self) -> Vec<Entity<Editor>> {
        let desks = std::iter::once(&self.desk).chain(self.other_desks.values());
        desks.flat_map(|desk| desk.editors.values().map(|open| open.editor.clone())).collect()
    }

    /// The active tab's editor.
    pub fn active_editor(&self) -> Option<&Entity<Editor>> {
        self.desk.editor(self.desk.tabs.active_tab()?)
    }

    pub(super) fn active_tab_id(&self) -> Option<TabId> {
        self.desk.tabs.active_tab().map(|t| t.id)
    }

    /// The id of the note in the active tab.
    pub fn active_note_id(&self) -> Option<String> {
        self.desk.tabs.active_tab()?.note().map(|n| n.id.clone())
    }

    /// A note's name across workspaces.
    pub(super) fn identity(&self, note_id: &str) -> Identity {
        match &self.workspace {
            Workspace::Local => {
                Identity::new("vault", self.snapshot.as_ref().map(|s| s.vault_id.as_str()), note_id)
            }
            Workspace::Hackmd { .. } => Identity::new("hackmd", self.team_of(note_id).as_deref(), note_id),
        }
    }

    pub(super) fn note(&self, note_id: &str) -> Option<Note> {
        let note = self.find_note(note_id)?;
        let mut found = Note::new(self.identity(note_id), &note.title);
        found.updated_at = note.updated_at;
        Some(found)
    }

    /// Opens a note in a tab of its own, or shows the tab that has it, and gives it the keyboard
    /// unless the user wants that to stay where it is.
    pub fn open_note(&mut self, note_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.note(note_id) else { return };
        self.desk.tabs.open_note(&note, None);
        self.settle(cx);
        self.select_folder_of(note_id);
        self.focus_opened(window, cx);
    }

    /// Opens a note in the pane's preview tab, which the next note takes over. The keyboard stays
    /// where it is. Choosing the open note again keeps its tab.
    pub fn preview_note(&mut self, note_id: &str, cx: &mut Context<Self>) {
        let Some(note) = self.note(note_id) else { return };
        match self.desk.tabs.active_tab() {
            Some(tab) if tab.note() == Some(&note.identity) => {
                let tab = tab.id;
                self.desk.tabs.keep(tab);
            }
            _ => self.desk.tabs.open_preview(&note, None),
        }
        self.settle(cx);
        self.select_folder_of(note_id);
    }

    /// Opens the first note of a workspace with no tabs, unless they were closed.
    pub(super) fn open_first_note(&mut self, cx: &mut Context<Self>) {
        if self.desk.tabs.tabs().is_empty() && !self.desk.emptied {
            let mut notes: Vec<_> = self.tree.notes.iter().collect();
            let sort = self.view().sort;
            notes.sort_by(|a, b| sort.compare(a, b));
            if let Some(note) = notes.first().and_then(|n| self.note(&n.id)) {
                self.desk.tabs.open_note(&note, None);
                let recent = std::mem::take(&mut self.desk.recent);
                self.settle(cx);
                // The user did not open it.
                self.desk.recent = recent;
                return;
            }
        }
        self.settle(cx);
    }

    /// Brings documents and editors in line with the tabs. Call it after every change to them.
    pub(super) fn settle(&mut self, cx: &mut Context<Self>) {
        let notes: Vec<Identity> = self.desk.tabs.tabs().iter().filter_map(|t| t.note().cloned()).collect();
        for note in &notes {
            if !self.desk.documents.contains_key(&note.draft_key()) {
                self.read(note, cx);
            }
        }
        let shown: Vec<Tab> =
            self.desk.tabs.panes().iter().filter_map(|p| self.desk.tabs.tab(p.active?).cloned()).collect();
        for tab in &shown {
            self.make_editor(tab, cx);
        }
        self.settle_views(&shown, cx);
        let desk = &mut self.desk;
        let editors: HashSet<String> = desk.tabs.tabs().iter().map(Tab::editor_key).collect();
        desk.editors.retain(|key, _| editors.contains(key));
        let kept: HashSet<String> = notes.iter().map(Identity::draft_key).collect();
        desk.documents.retain(|key, document| {
            kept.contains(key) || matches!(document, Document::Open(Saved { sync: Sync::Saving(_), .. }))
        });
        let panes = &self.desk.tabs;
        self.details.retain(|pane, _| panes.pane(*pane).is_some());
        self.follow_active_tab(cx);
        self.keep_soon(cx);
        cx.notify();
    }

    /// Shows the active tab's note in the sidebar, once each time it changes.
    fn follow_active_tab(&mut self, cx: &mut Context<Self>) {
        let active = self.desk.tabs.active_tab().map(|t| (t.id, t.note().cloned()));
        if active.is_some() {
            self.desk.emptied = false;
        }
        if active == self.desk.followed {
            return;
        }
        self.desk.followed = active.clone();
        self.show_active_tab();
        let Some((_, Some(note))) = active else { return };
        self.select_folder_of(&note.id);
        self.sidebar.cursor = sidebar_note(&note.id);
        self.back_in_history(&note.id, cx);
        self.desk.recent.retain(|id| *id != note.id);
        self.desk.recent.insert(0, note.id);
        self.desk.recent.truncate(MAX_RECENT);
    }

    /// Selects the folder a note is in, so the sidebar highlights the note in there.
    fn select_folder_of(&mut self, note_id: &str) {
        let folder = self.tree.note(note_id).and_then(|note| note.folder.clone());
        self.reveal_folder(folder.as_deref());
        self.desk.selected_folder = folder;
    }

    /// Reads a note for its tab.
    fn read(&mut self, note: &Identity, cx: &mut Context<Self>) {
        let key = note.draft_key();
        let document = if note.provider == "vault" {
            match self.vault.read_note(&note.id) {
                Ok(read) => Document::Open(Saved {
                    text: read.content,
                    version: Version::Local(read.note.revision),
                    sync: Sync::Idle,
                }),
                Err(e) => Document::Unreadable(e.to_string()),
            }
        } else {
            self.read_hackmd(note, cx)
        };
        let document = self.desk.under_draft(&key, document);
        self.desk.documents.insert(key, document);
    }

    /// Reads the open Local Vault notes again after their files changed. Text not saved yet stays, and
    /// its note is then in conflict.
    pub(super) fn refresh_documents(&mut self, cx: &mut Context<Self>) {
        for tab in self.desk.tabs.tabs().to_vec() {
            let (Some(note), Some(key)) = (tab.note(), tab.draft_key()) else { continue };
            let Ok(read) = self.vault.read_note(&note.id) else { continue };
            let Some(saved) = self.desk.saved_mut(&key) else { continue };
            if saved.text == read.content {
                continue;
            }
            let document = Document::Open(Saved {
                text: read.content.clone(),
                version: Version::Local(read.note.revision),
                sync: Sync::Idle,
            });
            let document = self.desk.under_draft(&key, document);
            self.desk.documents.insert(key, document);
            if self.desk.tabs.draft(&tab).is_none()
                && let Some(editor) = self.desk.editor(&tab).cloned()
            {
                editor.update(cx, |editor, cx| editor.set_text(&read.content, cx));
            }
        }
        self.settle(cx);
    }

    /// Tries again to read a note that could not be read.
    pub(super) fn read_again(&mut self, tab: TabId, cx: &mut Context<Self>) {
        if let Some(note) = self.desk.tabs.tab(tab).and_then(|t| t.note().cloned()) {
            self.read(&note, cx);
            self.settle(cx);
        }
    }

    /// Takes a note read in the background.
    pub(super) fn finish_read(&mut self, scope: &str, key: &str, document: Document, cx: &mut Context<Self>) {
        if let Some(desk) = self.desk_mut(scope)
            && desk.documents.contains_key(key)
        {
            let document = desk.under_draft(key, document);
            desk.documents.insert(key.to_owned(), document);
        }
        self.settle(cx);
    }

    fn make_editor(&mut self, tab: &Tab, cx: &mut Context<Self>) {
        let key = tab.editor_key();
        if self.desk.editors.contains_key(&key) {
            return;
        }
        let Some(text) = self.desk.text(tab) else { return };
        if let Some(note) = tab.note() {
            self.learn_kind(&note.id, &text);
        }
        let (id, scope) = (tab.id, self.scope());
        let quiet = !self.preferences.focus_editor_on_open;
        let mode = self.editor_mode();
        let workbench = cx.weak_entity();
        let ai = self.ai.clone();
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(text, None, cx);
            editor.quiet = quiet;
            editor.set_mode(mode, cx);
            editor.use_ai(ai, cx);
            let asked = workbench.clone();
            editor.ask(Rc::new(move |cx| match asked.upgrade() {
                Some(workbench) => Box::new(TabHost { workbench: workbench.read(cx), tab: id }),
                None => Box::new(NoHost),
            }));
            let asked = workbench.clone();
            editor.read_cards_with(Rc::new(move |embed, cx| {
                asked.upgrade()?.read(cx).embedded_card(id, embed)
            }));
            editor.load_images_with(Rc::new(move |src, cx| workbench.upgrade()?.read(cx).image(id, src)));
            editor
        });
        let events = cx.subscribe(&editor, move |this, editor, event, cx| match event {
            EditorEvent::Save => this.save(id, cx),
            EditorEvent::Changed => this.edited(&scope, id, &editor, cx),
            EditorEvent::Attach(images) => this.attach_images(&scope, id, images, cx),
            EditorEvent::Ai(event) => {
                this.wanted_from_ai = Some((editor, event.clone()));
                cx.notify();
            }
            EditorEvent::OpenLink(target) => {
                this.clicked_link = Some(Embed { kind: LinkKind::Url, target: target.clone() });
                cx.notify();
            }
            EditorEvent::OpenCard(embed) => {
                this.clicked_link = Some(embed.clone());
                cx.notify();
            }
        });
        self.desk.editors.insert(key, OpenEditor { editor, _events: events });
    }

    /// Reads an image that the note of a tab shows: from the web, or, by its path from the note, from
    /// the note's folder.
    fn image(&self, tab: TabId, src: &str) -> Option<BoxFuture<'static, Option<Vec<u8>>>> {
        let lower = src.to_ascii_lowercase();
        if lower.starts_with("https://") || lower.starts_with("http://") {
            return Some(crate::hackmd::fetch_image(src.to_owned()).boxed());
        }
        let snapshot = self.snapshot.as_ref().filter(|_| self.workspace == Workspace::Local)?;
        let open = self.desk.tabs.tab(tab)?.note()?;
        let note = snapshot.notes.iter().find(|n| n.id == open.id)?;
        let (vault, vault_id) = (self.vault.clone(), snapshot.vault_id.clone());
        let (id, path, src) = (note.id.clone(), note.relative_path.clone(), src.to_owned());
        let read = async move { vault.read_image(&vault_id, &id, &path, &src).ok().map(|image| image.bytes) };
        Some(read.boxed())
    }

    /// Keeps what was typed in a tab, and shows it in the note's other tabs.
    pub(super) fn edited(
        &mut self,
        scope: &str,
        tab: TabId,
        editor: &Entity<Editor>,
        cx: &mut Context<Self>,
    ) {
        self.typed(cx);
        let content = editor.read(cx).doc.text.clone();
        if let Some(note) = self.desk.tabs.tab(tab).and_then(|t| t.note().cloned()) {
            self.learn_kind(&note.id, &content);
        }
        let Some(desk) = self.desk_mut(scope) else { return };
        let Some(open) = desk.tabs.tab(tab).cloned() else { return };
        let mut draft = desk.tabs.draft(&open).cloned().unwrap_or_else(|| Draft {
            title: open.title.clone(),
            base_title: Some(open.title.clone()),
            ..Default::default()
        });
        if draft.base_content.is_none()
            && let Some(saved) = desk.saved(&open)
        {
            draft.base_content = Some(saved.text.clone());
            draft.base_revision = match &saved.version {
                Version::Local(revision) => Some(revision.content_hash.clone()),
                Version::Hackmd(etag) => etag.clone(),
            };
        }
        draft.content = content.clone();
        let changed = open.is_draft() || draft.is_edited();
        desk.tabs.set_draft(tab, draft);
        if !changed {
            desk.tabs.clear_draft(tab);
        }
        let key = open.draft_key();
        let others: Vec<Entity<Editor>> = desk
            .tabs
            .tabs()
            .iter()
            .filter(|t| t.id != tab && t.draft_key() == key)
            .filter_map(|t| desk.editor(t).cloned())
            .collect();
        for other in others {
            other.update(cx, |editor, cx| editor.set_text(&content, cx));
        }
        self.keep_soon(cx);
        cx.notify();
    }

    /// Hides the key hints until typing pauses.
    fn typed(&mut self, cx: &mut Context<Self>) {
        self.typing = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            this.update(cx, |this, cx| {
                this.typing = None;
                cx.notify();
            })
            .ok();
        }));
    }

    /// Opens a new note that is saved only when asked to.
    pub fn new_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.desk.tabs.open_draft(None, "", None);
        self.settle(cx);
        self.focus_content(window, cx);
    }

    /// Opens a new note with a title and text.
    pub(super) fn open_draft(
        &mut self,
        title: &str,
        content: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.desk.tabs.open_draft(Some(title), content, None);
        self.settle(cx);
        self.focus_content(window, cx);
    }

    /// Saves a tab's unsaved text. A new note goes in the selected folder, named by its first line.
    pub fn save(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let Some(tab) = self.desk.tabs.tab(tab).cloned() else { return };
        let Some(draft) = self.desk.tabs.draft(&tab).cloned() else { return };
        if self.desk.is_saving(&tab) || !self.desk.is_dirty(&tab) {
            return;
        }
        match (&tab.kind, &self.workspace) {
            (TabKind::Draft { draft: id }, Workspace::Local) => self.create_from_draft(id, draft, cx),
            (TabKind::Draft { draft: id }, _) => self.create_hackmd_from_draft(id, draft, cx),
            (TabKind::Note { note, .. }, Workspace::Local) => self.save_local(note, draft, cx),
            (TabKind::Note { note, .. }, _) => self.save_hackmd(note, draft, cx),
            _ => {}
        }
        cx.notify();
    }

    fn create_from_draft(&mut self, draft_id: &str, draft: Draft, cx: &mut Context<Self>) {
        let title = note_title(&draft.title, &draft.content);
        let folder = self.selected_vault_path();
        let input = NewNote {
            title: Some(&title),
            parent_path: folder.as_deref(),
            content: &draft.content,
            ..Default::default()
        };
        match self.vault.create_note(input) {
            Ok(changed) => {
                let note = changed.value.note;
                let saved = Saved {
                    text: changed.value.content,
                    version: Version::Local(note.revision),
                    sync: Sync::Idle,
                };
                self.take_snapshot(changed.snapshot, cx);
                let mut summary = Note::new(self.identity(&note.id), &note.title);
                summary.updated_at = note.updated_at_millis.map(|t| t as i64);
                self.created_from_draft(&self.scope(), draft_id, &draft, summary, saved, cx);
            }
            Err(e) => self.error(e.to_string(), cx),
        }
    }

    /// Turns a draft's tabs into tabs of the note it was saved as.
    pub(super) fn created_from_draft(
        &mut self,
        scope: &str,
        draft_id: &str,
        submitted: &Draft,
        note: Note,
        saved: Saved,
        cx: &mut Context<Self>,
    ) {
        let Some(desk) = self.desk_mut(scope) else { return };
        desk.creating.remove(draft_id);
        desk.documents.insert(note.identity.draft_key(), Document::Open(saved));
        desk.tabs.draft_saved(draft_id, &note, submitted);
        self.settle(cx);
    }

    fn save_local(&mut self, note: &Identity, draft: Draft, cx: &mut Context<Self>) {
        let key = note.draft_key();
        let Some(saved) = self.desk.saved_mut(&key) else { return };
        let Version::Local(revision) = &saved.version else { return };
        match self.vault.write_note(&note.id, &draft.content, None, revision) {
            Ok(changed) => {
                saved.version = Version::Local(changed.value.note.revision);
                saved.sync = Sync::Idle;
                let title = changed.value.note.title;
                self.take_snapshot(changed.snapshot, cx);
                self.saved_note(&self.scope(), note, &draft, &title, cx);
            }
            Err(e) if e.to_string().contains("changed on disk") => {
                saved.sync = Sync::Conflict { refused: true }
            }
            Err(e) => {
                saved.sync = Sync::Failed(e.to_string());
                self.error(e.to_string(), cx);
            }
        }
        self.settle(cx);
    }

    /// Takes a finished save into the note's tabs. Text typed since stays unsaved.
    pub(super) fn saved_note(
        &mut self,
        scope: &str,
        note: &Identity,
        submitted: &Draft,
        title: &str,
        cx: &mut Context<Self>,
    ) {
        let updated_at = self.tree.note(&note.id).and_then(|n| n.updated_at);
        let Some(desk) = self.desk_mut(scope) else { return };
        if let Some(saved) = desk.saved_mut(&note.draft_key()) {
            saved.text = submitted.content.clone();
        }
        let summary = Note { updated_at, ..Note::new(note.clone(), title) };
        desk.tabs.note_saved(note, submitted, &summary);
        self.say_saved(note.draft_key(), cx);
    }

    /// Says for a moment that a note was saved, in its header.
    fn say_saved(&mut self, key: String, cx: &mut Context<Self>) {
        let hide = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVED_FOR).await;
            this.update(cx, |this, cx| {
                this.just_saved = None;
                cx.notify();
            })
            .ok();
        });
        self.just_saved = Some((key, hide));
    }

    pub(super) fn set_sync(&mut self, scope: &str, note: &Identity, sync: Sync) {
        if let Some(saved) = self.desk_mut(scope).and_then(|d| d.saved_mut(&note.draft_key())) {
            saved.sync = sync;
        }
    }

    pub(super) fn set_version(&mut self, scope: &str, note: &Identity, version: Version) {
        if let Some(saved) = self.desk_mut(scope).and_then(|d| d.saved_mut(&note.draft_key())) {
            saved.version = version;
        }
    }

    /// Shows a note as it is now in place of its unsaved text, which stays if the note cannot be read.
    pub fn reload(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let Some(note) = self.desk.tabs.tab(tab).and_then(|tab| tab.note().cloned()) else { return };
        if self.workspace.is_hackmd() {
            return self.reload_hackmd(note, cx);
        }
        match self.vault.read_note(&note.id) {
            Ok(read) => {
                let version = Version::Local(read.note.revision);
                self.replace_draft(&self.scope(), &note, read.content, version, cx);
            }
            Err(e) => self.error(e.to_string(), cx),
        }
    }

    /// Drops a note's unsaved text for the note as it was just read.
    pub(super) fn replace_draft(
        &mut self,
        scope: &str,
        note: &Identity,
        text: String,
        version: Version,
        cx: &mut Context<Self>,
    ) {
        let Some(desk) = self.desk_mut(scope) else { return };
        let key = note.draft_key();
        let tabs = desk.tabs.tabs().iter().filter(|tab| tab.draft_key().as_ref() == Some(&key));
        let tabs: Vec<(TabId, String)> = tabs.map(|tab| (tab.id, tab.editor_key())).collect();
        for (tab, editor) in tabs {
            desk.tabs.clear_draft(tab);
            desk.editors.remove(&editor);
        }
        desk.documents.insert(key, Document::Open(Saved { text, version, sync: Sync::Idle }));
        self.settle(cx);
    }

    /// Keeps the unsaved text of a note that changed elsewhere: a Local Vault's as a new file beside it,
    /// HackMD's as a new note that is not saved yet. The note keeps its unsaved text too.
    pub(super) fn keep_edits(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.desk.tabs.tab(tab).cloned() else { return };
        let (Some(note), Some(draft)) = (open.note(), self.desk.tabs.draft(&open).cloned()) else { return };
        if self.workspace.is_hackmd() {
            self.desk.tabs.open_draft(Some(&draft.title), &draft.content, None);
            self.settle(cx);
            return self.focus_content(window, cx);
        }
        let title = match draft.title.trim() {
            "" => "Untitled copy".to_owned(),
            title => format!("{title} copy"),
        };
        let folder = self.tree.note(&note.id).and_then(|note| note.folder.clone());
        let input = NewNote {
            title: Some(&title),
            parent_path: folder.as_deref().and_then(vault_folder_path),
            content: &draft.content,
            ..Default::default()
        };
        match self.vault.create_note(input) {
            Ok(changed) => {
                let id = changed.value.note.id;
                self.take_snapshot(changed.snapshot, cx);
                self.open_note(&id, window, cx);
                self.notice(ToastKind::Success, "Saved as a local copy.", cx);
            }
            Err(e) => self.error(e.to_string(), cx),
        }
    }

    // Closing.

    /// Closes a tab, asking first if it has unsaved changes.
    pub fn close_tab(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.close_tabs(vec![tab], "Close Tab", move |this| this.desk.tabs.close(tab), window, cx);
    }

    pub(super) fn close_other_tabs(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.desk.tabs.pane_of(tab) else { return };
        let others = pane.tabs.iter().copied().filter(|t| *t != tab).collect();
        let close = move |this: &mut Self| this.desk.tabs.close_others(tab);
        self.close_tabs(others, "Close Other Tabs", close, window, cx);
    }

    pub(super) fn close_tabs_to_right(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.desk.tabs.pane_of(tab) else { return };
        let right = pane.tabs.iter().copied().skip_while(|t| *t != tab).skip(1).collect();
        let close = move |this: &mut Self| this.desk.tabs.close_to_right(tab);
        self.close_tabs(right, "Close Tabs to Right", close, window, cx);
    }

    fn close_tabs(
        &mut self,
        tabs: Vec<TabId>,
        title: &'static str,
        close: impl Fn(&mut Self) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unsaved: Vec<&Tab> = tabs
            .iter()
            .filter_map(|id| self.desk.tabs.tab(*id))
            .filter(|tab| self.desk.is_dirty(tab))
            // Another tab of the note still has its unsaved text.
            .filter(|tab| {
                let key = tab.draft_key();
                !self.desk.tabs.tabs().iter().any(|t| t.draft_key() == key && !tabs.contains(&t.id))
            })
            .collect();
        let close = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            close(this);
            this.desk.emptied = this.desk.tabs.tabs().is_empty();
            this.settle(cx);
            this.focus_content(window, cx);
        };
        if unsaved.is_empty() {
            return close(self, window, cx);
        }
        let count = unsaved.len();
        let message = match count {
            1 => format!("Close “{}”?", unsaved[0].title),
            _ => format!("Close {count} unsaved notes?"),
        };
        let detail = format!(
            "{} unsaved changes. Closing will discard drafts that have not been saved.",
            if count == 1 { "1 note has".into() } else { format!("{count} notes have") }
        );
        let dialog = cx.new(|cx| Dialog::confirm(message, detail, title, cx).cancel_label("Keep Editing"));
        self.open_dialog(dialog, move |this, _, window, cx| close(this, window, cx), window, cx);
    }

    /// Copies a tab's text.
    pub(super) fn copy_content(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let Some(text) = self.desk.tabs.tab(tab).and_then(|tab| self.desk.text(tab)) else { return };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.notice(ToastKind::Success, "Note content copied.", cx);
    }

    /// Saves a copy of a tab's text to a file the user names.
    pub(super) fn export_markdown(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let Some(tab) = self.desk.tabs.tab(tab) else { return };
        let Some(text) = self.desk.text(tab) else { return };
        let name = format!("{}.md", tab.title.replace(['/', '\\', ':'], "-"));
        let folder = std::env::home_dir().unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else { return };
            let written = std::fs::write(&path, text);
            this.update(cx, |this, cx| match written {
                Ok(()) => this.notice(ToastKind::Success, "Note exported.", cx),
                Err(e) => this.error(format!("Failed to export note. {e}"), cx),
            })
            .ok();
        })
        .detach();
    }

    /// Whether the active tab's editor, or its Find panel, has the keyboard.
    pub(super) fn editor_is_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.active_editor().is_some_and(|e| {
            let find = e.read(cx).find_field();
            e.focus_handle(cx).is_focused(window)
                || find.is_some_and(|f| f.focus_handle(cx).is_focused(window))
        })
    }
}

fn sidebar_note(id: &str) -> super::sidebar::Item {
    super::sidebar::Item::Note(id.to_owned())
}

/// A title to show, for a note that may not have one.
pub(super) fn shown_title(title: &str) -> &str {
    if title.trim().is_empty() { "Untitled" } else { title }
}

/// What a new note is called: its title, or else its first line without heading marks.
///
/// Follows HackDesk's `deriveNoteTitle`.
pub(super) fn note_title(title: &str, text: &str) -> String {
    let own = title.trim();
    if !own.is_empty() && own != "Untitled" {
        return own.to_owned();
    }
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    let marks = line.bytes().take_while(|b| *b == b'#').count();
    let heading = (1..=6).contains(&marks) && line[marks..].starts_with(char::is_whitespace);
    let line = if heading { line[marks..].trim() } else { line };
    if line.is_empty() { "Untitled".into() } else { line.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::note_title;

    #[test]
    fn a_new_note_is_named_by_its_title_or_first_line() {
        assert_eq!(note_title("Mine", "# Other"), "Mine");
        assert_eq!(note_title("Untitled", "\n  ## Plan B  \ntext"), "Plan B");
        assert_eq!(note_title("", "#tag line"), "#tag line");
        assert_eq!(note_title("", " \n"), "Untitled");
    }
}
