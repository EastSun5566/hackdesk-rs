//! The workbench: one window's sidebar, tabs, panes and editors over a workspace.
//!
//! An outline of HackDesk's `ElectronHomeWorkspace`:
//! - [`sidebar`]: the note search and the tree of folders and notes.
//! - [`switcher`]: the workspace switcher over them.
//! - [`panes`]: tabs and split panes. Which tabs are open and where is `hackdesk-workspace`'s job;
//!   this only draws it.
//! - [`page`]: what a pane shows: a note's header and editor, a New Tab page, or why there is none.
//! - [`documents`]: opening, editing, saving and closing notes, and what is unsaved.
//! - [`commands`]: what each command does, and whether it can run now.
//! - [`notes`]: creating, renaming, moving and deleting notes and folders.
//! - [`hackmd`]: HackMD workspaces, and reading and saving their notes.
//! - [`menus`]: the menus of notes, folders, tabs and the account.
//! - [`navigation`]: the codes that show while ⌘ is held.
//! - [`chrome`]: the title row, the footer, the line of key hints and notifications.
//!
//! A window shows one workspace at a time: a Local Vault folder, My Workspace or a team. Each
//! keeps its own [`Desk`] of open tabs, so switching away and back changes nothing in it.

mod ai;
mod book;
mod cards;
mod chrome;
mod commands;
mod details;
mod documents;
mod dragging;
mod files;
mod hackmd;
mod hackmd_notes;
mod history;
mod images;
mod links;
mod listing;
mod menus;
mod moving;
mod navigation;
mod note_dialogs;
mod notes;
mod page;
mod panes;
mod selecting;
mod sidebar;
mod switcher;
mod templates;
mod trash;
mod views;

pub use details::Links;
pub use files::FileClipboard;
pub use note_dialogs::NoteDialog;

pub use commands::is_available;
pub use documents::{CHANGED_ON_DISK, CHANGED_ON_HACKMD, Desk, Status};
pub use navigation::HINT_DELAY;

use self::switcher::Switcher;
use crate::ai::Ai;
use crate::dialog::{Dialog, DialogEvent};
use crate::editor::{AiEvent, Editor, Embed};
use crate::finder::{self, FinderResult};
use crate::hackmd::{Account, Fetched, Team, User, Workspace};
use crate::keymap::{self, GoToWorkspace, Platform, Run};
use crate::menu::Menu;
use crate::palette::{Palette, PaletteEvent, Source, Target};
use crate::preferences::Preferences;
use crate::search::front_matter::has_slide_type;
use crate::search::{NoteIndex, NoteIndexOptions, ReadNotes, Scope};
use crate::settings::{AppSettings, EditorMode, Update};
use crate::settings_dialog::{HackmdAccount, Page, SettingsDialog, SettingsDialogEvent, reset_question};
use crate::shortcuts_dialog::{ShortcutsDialog, ShortcutsDialogEvent};
use crate::slides::Slides;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{self, ActiveTheme};
use crate::tree::{NoteKind, Row, TagGroups, Tree};
use crate::ui;
use crate::unsaved::Unsaved;
use crate::vault::watch::Watcher;
use crate::vault::{Configured, Snapshot, VaultService};
use futures::StreamExt;
use gpui::{
    App, Context, CursorStyle, DismissEvent, Entity, FocusHandle, Focusable, IntoElement, Pixels, Point,
    Render, Subscription, Task, Window, WindowHandle, div, prelude::*,
};
use hackdesk_ai::Service;
use hackdesk_workspace::{PaneId, TabId};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// The keys the workbench's own parts handle; [`crate::keymap`] binds the commands.
pub fn bind_keys(cx: &mut App) {
    sidebar::bind_keys(cx);
    panes::bind_keys(cx);
    chrome::bind_keys(cx);
    details::bind_keys(cx);
}

/// What is typed is on disk this long after it was typed, at the latest.
const KEEP_AFTER: Duration = Duration::from_millis(500);
const NOT_KEPT: &str = "Unsaved text could not be backed up: ";

type FolderSource = Box<dyn Fn() -> crate::vault::Result<Configured> + Send + Sync>;

/// A notification at the bottom right.
struct Toast {
    id: u64,
    kind: ToastKind,
    text: String,
    /// A second line, in small text.
    detail: Option<gpui::SharedString>,
    /// A button in it, and what that does.
    action: Option<(&'static str, ToastAction)>,
}

type ToastAction = Rc<dyn Fn(&mut Workbench, &mut Window, &mut Context<Workbench>)>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToastKind {
    Success,
    Error,
    Info,
}

/// What an open menu belongs to, which is where it is drawn.
#[derive(Clone, Debug, PartialEq)]
enum MenuPlace {
    /// At the pointer.
    At(Point<Pixels>),
    /// At the pointer, for the row over the tree.
    Root(Point<Pixels>),
    ViewOptions,
    Pane(PaneId),
    Note(PaneId),
    Account,
    App,
}

pub struct Workbench {
    /// Shows the active note alone. It is not saved: a window always opens as usual.
    hack_mode: bool,
    /// The sidebar's tree, which has the keyboard when nothing else does.
    focus_handle: FocusHandle,
    /// The tab bars.
    tabs_focus: FocusHandle,
    /// The tab that gets the keyboard once its note has been read.
    awaited: Option<TabId>,
    /// A link clicked in the active note, to open in the next frame.
    clicked_link: Option<Embed>,
    /// A place in a note that a view asked to show, for the next frame.
    wanted_text: Option<(TabId, usize)>,
    /// What an answer of AI asked for in this editor, for the next frame.
    wanted_from_ai: Option<(Entity<Editor>, AiEvent)>,
    /// The window that presents slides, if one was opened.
    presentation: Option<WindowHandle<Slides>>,
    vault: Arc<VaultService<FolderSource>>,
    /// The folders `vault` may open: the settings' folders, and the one the app started with.
    folders: Arc<RwLock<Configured>>,
    /// The folder the app was started with, until another one is opened.
    started_with: Option<PathBuf>,
    /// The Local Vault folder shown, or last shown, if any.
    root: Option<PathBuf>,
    settings: Option<AppSettings>,
    /// The AI providers, for all editors.
    ai: Entity<Ai>,
    /// The home folder, where the app keeps its files.
    home: PathBuf,
    preferences: Preferences,
    snapshot: Option<Snapshot>,
    workspace: Workspace,
    /// The folders and notes of the workspace shown.
    tree: Tree,
    /// Whether the text of a note opened before marks it as slides, by note id.
    slides_by_text: HashMap<String, bool>,
    /// Whether the notes of the HackMD workspace shown could not be read.
    not_loaded: bool,
    /// Why the notes shown could not be read.
    problem: Option<Problem>,
    /// Why HackMD did not say who is signed in, or in which teams.
    account_problem: Option<Problem>,
    pub desk: Desk,
    /// The desks of the workspaces not shown, by [`Self::scope`].
    other_desks: HashMap<String, Desk>,
    sidebar: sidebar::Sidebar,
    toasts: Vec<Toast>,
    /// The note that was just saved, by its draft key, until its header stops saying so.
    just_saved: Option<(String, Task<()>)>,
    toast_count: u64,
    /// Quick Open or the command palette, while it is open.
    palette: Option<(Entity<Palette>, Subscription)>,
    settings_dialog: Option<(Entity<SettingsDialog>, Subscription)>,
    shortcuts_dialog: Option<(Entity<ShortcutsDialog>, Subscription)>,
    dialog: Option<(Entity<Dialog>, Subscription)>,
    /// The open dialog of a HackMD note.
    note_dialog: Option<(NoteDialog, Subscription)>,
    uploads: Vec<images::Upload>,
    menu: Option<OpenMenu>,
    /// The workspace switcher is open.
    switcher: Option<Switcher>,
    /// Pictures of the user and teams, by address; none while one is read or if it cannot be.
    pictures: HashMap<String, Option<Arc<gpui::RenderImage>>>,
    leader: Option<chrome::Leader>,
    navigation: navigation::Navigation,
    /// Set while a note is typed in, which hides the key hints.
    typing: Option<Task<()>>,
    tab_bars: panes::TabBars,
    /// The note details of the panes that show them.
    details: HashMap<PaneId, details::Details>,
    /// The title row was pressed, so moving the pointer moves the window.
    moving_window: bool,
    /// Where a dragged tab or note would go.
    drop_target: Option<hackdesk_workspace::Drop>,
    /// The full-text index of the vault's notes.
    index: Option<NoteIndex>,
    /// The index update in progress.
    indexing: Option<Task<()>>,
    finder: Entity<TextField>,
    _finder_events: Subscription,
    /// Notes whose text matched the finder's query: note id → snippet.
    text_matches: HashMap<String, String>,
    /// How many notes the last search of text covered.
    texts_searched: usize,
    pub finder_results: Vec<FinderResult>,
    pub finder_selected: usize,
    trash: notes::Trash,
    file_clipboard: Rc<dyn files::FileClipboard>,
    account: Option<Account>,
    user: Option<User>,
    teams: Vec<Team>,
    /// Reading the account's user and teams.
    account_task: Option<Task<()>>,
    /// Reading a HackMD workspace's notes and folders.
    loading: Option<Task<()>>,
    /// Watches the OS's light or dark appearance, for the System theme mode.
    _appearance: Option<Subscription>,
    unsaved: Unsaved,
    /// Set while changes to tabs and unsaved text wait to be written.
    keeping: Option<Task<()>>,
    /// Whether to follow changes to the open folder.
    watches: bool,
    watcher: Option<(Watcher, Task<()>)>,
    _quit: Subscription,
}

/// Something that could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub says: String,
    /// Whether a copy kept on this computer shows instead.
    pub cached: bool,
}

impl Problem {
    /// The problem of something read from HackMD, if it has one.
    fn of<T>(read: &Fetched<T>) -> Option<Self> {
        let says = read.error()?.to_string();
        Some(Self { says, cached: read.data().is_some() })
    }
}

struct OpenMenu {
    menu: Entity<Menu>,
    place: MenuPlace,
    /// What had the keyboard before.
    before: Option<FocusHandle>,
    _events: Subscription,
}

impl Workbench {
    /// A workbench with the settings in `home`, over the folder they open, or over `folder` if
    /// given. A folder given is opened for this run only; it is not added to the settings.
    pub fn new(home: &Path, folder: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let (settings, error) = match AppSettings::open(home) {
            Ok(settings) => (Some(settings), None),
            Err(e) => (None, Some(format!("Cannot read the settings: {e}"))),
        };
        let folders = Arc::new(RwLock::new(Configured::default()));
        let shared = folders.clone();
        let source: FolderSource = Box::new(move || Ok(shared.read().expect("folder list lock").clone()));
        let keep = settings.as_ref().is_some_and(|settings| settings.saved().offline.keep_hackmd_notes);
        let index = Self::open_index(home, folders.clone(), keep);
        let finder = cx.new(|cx| TextField::new("", "Search notes", cx));
        let finder_events =
            cx.subscribe(&finder, |this, _, TextFieldEvent::Changed, cx| this.refresh_finder(cx));
        let ai = settings.as_ref().map(|settings| settings.saved().ai.clone()).unwrap_or_default();
        let tools = Service::new(env!("CARGO_PKG_VERSION"), home.join(".hackdesk").join("native").join("ai"));
        let ai = cx.new(|_| Ai::new(ai, Arc::new(tools)));
        let mut workbench = Self {
            focus_handle: cx.focus_handle(),
            tabs_focus: cx.focus_handle(),
            awaited: None,
            clicked_link: None,
            wanted_text: None,
            wanted_from_ai: None,
            presentation: None,
            vault: Arc::new(VaultService::new(source)),
            folders,
            started_with: folder,
            root: None,
            settings,
            ai,
            home: home.to_owned(),
            preferences: Preferences::load(home),
            snapshot: None,
            workspace: Workspace::Local,
            tree: Tree::default(),
            slides_by_text: HashMap::new(),
            not_loaded: false,
            problem: None,
            account_problem: None,
            desk: Desk::default(),
            other_desks: HashMap::new(),
            sidebar: Default::default(),
            toasts: Vec::new(),
            just_saved: None,
            toast_count: 0,
            palette: None,
            settings_dialog: None,
            shortcuts_dialog: None,
            dialog: None,
            note_dialog: None,
            uploads: Vec::new(),
            menu: None,
            switcher: None,
            pictures: HashMap::new(),
            leader: None,
            navigation: Default::default(),
            typing: None,
            tab_bars: Default::default(),
            details: HashMap::new(),
            moving_window: false,
            drop_target: None,
            index,
            indexing: None,
            finder,
            _finder_events: finder_events,
            text_matches: HashMap::new(),
            texts_searched: 0,
            finder_results: Vec::new(),
            finder_selected: 0,
            trash: notes::system_trash(),
            hack_mode: false,
            file_clipboard: Rc::new(files::SystemClipboard::default()),
            account: None,
            user: None,
            teams: Vec::new(),
            account_task: None,
            loading: None,
            _appearance: None,
            unsaved: Unsaved::new(home),
            keeping: None,
            watches: false,
            watcher: None,
            _quit: cx.on_app_quit(|this, cx| {
                this.keep(cx);
                async {}
            }),
        };
        cx.on_release(|this, _| this.keep_all().unwrap_or_else(|e| eprintln!("{NOT_KEPT}{e}"))).detach();
        if let Some(error) = error {
            workbench.error(error, cx);
        }
        workbench.apply_settings(cx);
        workbench.root = workbench.update_folders();
        // The workspace open in the last run, unless this one was started with a folder.
        let last = workbench.preferences.workspace.clone().filter(|_| workbench.started_with.is_none());
        let first = if workbench.root.is_some() { Workspace::Local } else { Workspace::personal() };
        workbench.workspace = last.unwrap_or(first);
        workbench.desk = workbench.load_desk();
        workbench.rescan(cx);
        workbench
    }

    /// The note index, in its own file next to HackDesk's (`~/.hackdesk/cache`), so the two apps
    /// never share one while this port is a prototype.
    fn open_index(
        home: &Path,
        folders: Arc<RwLock<Configured>>,
        keep_hackmd_notes: bool,
    ) -> Option<NoteIndex> {
        let reader: FolderSource = Box::new(move || Ok(folders.read().expect("folder list lock").clone()));
        let reader = VaultService::new(reader);
        let read_notes: Arc<ReadNotes> = Arc::new(move |snapshot, notes| {
            reader.read_notes_for_index(snapshot, notes).map_err(|e| e.to_string())
        });
        Some(NoteIndex::new(NoteIndexOptions {
            path: home.join(".hackdesk").join("cache").join("notes-rs.sqlite"),
            read_notes,
            keep_hackmd_notes,
            log: Arc::new(|message: &str| eprintln!("{message}")),
        }))
    }

    /// Brings the index up to date with the snapshot, then searches again.
    fn reindex(&mut self, cx: &mut Context<Self>) {
        let (Some(index), Some(snapshot)) = (&self.index, &self.snapshot) else { return };
        let done = index.index_vault(snapshot.clone());
        self.indexing = Some(cx.spawn(async move |this, cx| {
            done.await;
            this.update(cx, |this, cx| {
                this.indexing = None;
                this.forget_links();
                this.refresh_finder(cx);
            })
            .ok();
        }));
    }

    /// Whether the index is being updated.
    pub fn is_indexing(&self) -> bool {
        self.indexing.is_some()
    }

    /// The sidebar's search box.
    pub fn finder(&self) -> &Entity<TextField> {
        &self.finder
    }

    /// Finds the notes that match the search box.
    fn refresh_finder(&mut self, cx: &mut Context<Self>) {
        let query = self.finder.read(cx).text().trim().to_owned();
        self.text_matches.clear();
        let scope = match (&self.workspace, &self.snapshot) {
            (Workspace::Hackmd { team, .. }, _) => Some(Scope::Hackmd { team_path: team.clone() }),
            (_, snapshot) => {
                snapshot.as_ref().map(|snapshot| Scope::Local { vault_id: snapshot.vault_id.clone() })
            }
        };
        if let (Some(index), Some(scope)) = (&self.index, scope)
            && !query.is_empty()
        {
            let found = index.search(&query, &scope, None);
            self.texts_searched = found.indexed_count;
            self.text_matches = found.matches.into_iter().map(|m| (m.note_id, m.snippet)).collect();
        }
        let folder = self.current_folder();
        let folder = folder.as_ref().map(Option::as_deref);
        let found = finder::results(&self.tree, &query, &self.text_matches, &self.view(), folder);
        let same = found.iter().map(|r| &r.note_id).eq(self.finder_results.iter().map(|r| &r.note_id));
        self.finder_results = found;
        if !same {
            self.finder_selected = 0;
        }
        cx.notify();
    }

    /// Tells `vault` which folders it may open, and returns the one to show.
    fn update_folders(&mut self) -> Option<PathBuf> {
        let mut configured =
            self.settings.as_ref().map(|s| Configured::from(&s.saved().local_vault)).unwrap_or_default();
        if let Some(folder) = &self.started_with {
            configured.active = Some(folder.clone());
            configured.all.push(folder.clone());
        }
        let active = configured.active.clone();
        *self.folders.write().expect("folder list lock") = configured;
        active
    }

    /// Reads the Local Vault folder again.
    pub fn rescan(&mut self, cx: &mut Context<Self>) {
        self.snapshot = None;
        let mut problem = None;
        if let Some(root) = &self.root {
            match self.vault.scan(root) {
                Ok(snapshot) => self.snapshot = Some(snapshot),
                Err(e) => problem = Some(Problem { says: e.to_string(), cached: false }),
            }
        }
        if !self.workspace.is_hackmd() {
            self.problem = problem;
        }
        self.show_snapshot(cx);
        if !self.workspace.is_hackmd() {
            self.refresh_documents(cx);
        }
    }

    /// Takes the folder's new state after a change.
    fn take_snapshot(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        self.snapshot = Some(snapshot);
        self.show_snapshot(cx);
    }

    /// Follows changes other apps make to the open folder, from now on.
    pub fn watch_folder(&mut self, cx: &mut Context<Self>) {
        self.watches = true;
        self.watcher = None;
        let Some(root) = self.root.clone() else { return };
        let (sender, mut scans) = futures::channel::mpsc::unbounded();
        let (vault, folder) = (self.vault.clone(), root.clone());
        let on_scan = move |scan| drop(sender.unbounded_send(scan));
        let watcher = Watcher::watch(&root, move || vault.scan(&folder), on_scan);
        let task = cx.spawn(async move |this, cx| {
            while let Some(scan) = scans.next().await {
                let taken = this.update(cx, |this, cx| {
                    if let Ok(snapshot) = scan {
                        this.take_outside_changes(snapshot, cx);
                    }
                });
                if taken.is_err() {
                    break;
                }
            }
        });
        self.watcher = Some((watcher, task));
    }

    /// Takes the folder's new state after another app changed it.
    pub fn take_outside_changes(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        if self.snapshot.as_ref() == Some(&snapshot) || self.workspace.is_hackmd() {
            return;
        }
        self.take_snapshot(snapshot, cx);
        self.refresh_documents(cx);
    }

    fn show_snapshot(&mut self, cx: &mut Context<Self>) {
        self.show_vault(cx);
        self.reindex(cx);
    }

    /// Lists the open folder's notes, with the hidden ones if those are to be shown.
    fn show_vault(&mut self, cx: &mut Context<Self>) {
        if !self.workspace.is_hackmd() {
            let hidden = self.preferences.hidden_files;
            let tree = self.snapshot.as_ref().map(|s| Tree::from_vault(s, hidden)).unwrap_or_default();
            self.show_tree(tree, cx);
        }
    }

    /// Shows the workspace's folders and notes, and opens one if nothing was ever closed or opened.
    fn show_tree(&mut self, tree: Tree, cx: &mut Context<Self>) {
        self.tree = tree;
        for note in self.tree.notes.iter_mut().filter(|n| n.kind == NoteKind::Note) {
            if self.slides_by_text.get(&note.id) == Some(&true) {
                note.kind = NoteKind::Slides;
            }
        }
        self.refresh_finder(cx);
        self.open_first_note(cx);
        cx.notify();
    }

    /// Looks at the text of an open note for whether it is slides. A list of notes comes without their text,
    /// so this is how it learns.
    fn learn_kind(&mut self, note_id: &str, text: &str) {
        let slides = has_slide_type(text);
        let before = self.slides_by_text.insert(note_id.to_owned(), slides).unwrap_or(false);
        if before != slides
            && let Some(note) = self.tree.notes.iter_mut().find(|n| n.id == note_id)
            && note.kind != NoteKind::Book
        {
            note.kind = if slides { NoteKind::Slides } else { NoteKind::Note };
        }
    }

    /// Names the workspace shown, among the desks.
    fn scope(&self) -> String {
        match &self.workspace {
            Workspace::Local => {
                format!(
                    "vault:{}",
                    self.root.as_deref().map(Path::display).map_or(String::new(), |r| r.to_string())
                )
            }
            Workspace::Hackmd { team, .. } => format!("hackmd:{}", team.as_deref().unwrap_or_default()),
        }
    }

    /// Runs `change`, which shows another workspace, and brings out that workspace's desk.
    fn change_scope(&mut self, change: impl FnOnce(&mut Self), cx: &mut Context<Self>) {
        let before = self.scope();
        change(self);
        let after = self.scope();
        if after == before {
            return;
        }
        let shown = self.workspace.clone();
        self.keep_preference(|p| p.workspace = Some(shown), cx);
        let desk = self.other_desks.remove(&after).unwrap_or_else(|| self.load_desk());
        self.other_desks.insert(before, std::mem::replace(&mut self.desk, desk));
        self.tree = Tree::default();
        self.sidebar.leave_search();
        self.sidebar.panel = None;
        self.sidebar.card = None;
        self.finder.update(cx, |field, cx| field.set_text("", cx));
        self.refresh_finder(cx);
        cx.notify();
    }

    /// The shown workspace's tabs and unsaved text, as the last run left them.
    fn load_desk(&mut self) -> Desk {
        let scope = self.scope();
        Desk::with_tabs(self.unsaved.load(&scope))
    }

    /// Writes tabs and unsaved text to disk soon, once for everything typed meanwhile.
    fn keep_soon(&mut self, cx: &mut Context<Self>) {
        if self.keeping.is_none() {
            self.keeping = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(KEEP_AFTER).await;
                this.update(cx, |this, cx| this.keep(cx)).ok();
            }));
        }
    }

    fn keep(&mut self, cx: &mut Context<Self>) {
        self.keeping = None;
        if let Err(error) = self.keep_all() {
            let message = format!("{NOT_KEPT}{error}");
            if !self.notices().contains(&&*message) {
                self.error(message, cx);
            }
        }
    }

    fn keep_all(&mut self) -> std::io::Result<()> {
        let scope = self.scope();
        self.unsaved.save(&scope, &self.desk.tabs)?;
        self.other_desks.iter().try_for_each(|(scope, desk)| self.unsaved.save(scope, &desk.tabs))
    }

    /// The desk of a workspace, shown or not.
    fn desk_mut(&mut self, scope: &str) -> Option<&mut Desk> {
        if scope == self.scope() { Some(&mut self.desk) } else { self.other_desks.get_mut(scope) }
    }

    /// The Local Vault folder shown, if any.
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }

    /// The folders and notes of the workspace shown.
    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    /// How far the tree is scrolled down.
    pub fn sidebar_scroll(&self) -> gpui::Pixels {
        -self.sidebar.scroll_handle().offset().y
    }

    /// The tree's rows, top to bottom.
    pub fn rows(&self) -> Vec<Row> {
        if let Some(rows) = self.history_rows() {
            return rows;
        }
        let p = &self.preferences;
        let groups = TagGroups { order: p.tag_order, closed: &p.closed_tags };
        let groups = (p.tag_groups && self.workspace.is_hackmd()).then_some(groups);
        self.tree.rows(&self.desk.open_folders, self.view().sort, groups)
    }

    /// What the window and the sidebar call the workspace shown.
    fn workspace_name(&self) -> String {
        match &self.workspace {
            Workspace::Local => self.root.as_deref().map_or("No workspace".into(), folder_name),
            workspace => workspace.name().to_owned(),
        }
    }

    // Notifications.

    fn error(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.notice(ToastKind::Error, text, cx);
    }

    /// Shows a notification for a few seconds, longer for an error.
    fn notice(&mut self, kind: ToastKind, text: impl Into<String>, cx: &mut Context<Self>) {
        let shown_for = Duration::from_millis(match kind {
            ToastKind::Success => 3500,
            ToastKind::Info => 4500,
            ToastKind::Error => 7000,
        });
        self.show_toast(kind, text.into(), None, shown_for, cx);
    }

    /// Says that something was done, with a button beside it for `time`.
    fn notice_with(
        &mut self,
        text: impl Into<String>,
        label: &'static str,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        time: Duration,
        cx: &mut Context<Self>,
    ) {
        self.show_toast(ToastKind::Success, text.into(), Some((label, Rc::new(action))), time, cx);
    }

    fn show_toast(
        &mut self,
        kind: ToastKind,
        text: String,
        action: Option<(&'static str, ToastAction)>,
        shown_for: Duration,
        cx: &mut Context<Self>,
    ) {
        self.toast_count += 1;
        let id = self.toast_count;
        self.toasts.push(Toast { id, kind, text, detail: None, action });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(shown_for).await;
            this.update(cx, |this, cx| this.dismiss_toast(id, cx)).ok();
        })
        .detach();
        cx.notify();
    }

    fn dismiss_toast(&mut self, id: u64, cx: &mut Context<Self>) {
        self.toasts.retain(|t| t.id != id);
        cx.notify();
    }

    pub fn in_hack_mode(&self) -> bool {
        self.hack_mode
    }

    pub fn shows_sidebar(&self) -> bool {
        !self.sidebar.collapsed && !self.hack_mode
    }

    /// The notifications shown, oldest first.
    pub fn notices(&self) -> Vec<&str> {
        self.toasts.iter().map(|t| t.text.as_str()).collect()
    }

    /// Presses the button of the newest notification.
    pub fn press_notice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(toast) = self.toasts.last() else { return };
        self.press_toast(toast.id, window, cx);
    }

    fn press_toast(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let action = self.toasts.iter().find(|t| t.id == id).and_then(|t| t.action.clone());
        self.dismiss_toast(id, cx);
        if let Some((_, action)) = action {
            action(self, window, cx);
        }
    }

    // The palette, dialogs and menus.

    /// The open palette, if any.
    pub fn palette(&self) -> Option<&Entity<Palette>> {
        self.palette.as_ref().map(|(p, _)| p)
    }

    /// Opens Quick Open or the command palette, and focuses its search box.
    pub fn open_palette(&mut self, mode: crate::palette::Mode, window: &mut Window, cx: &mut Context<Self>) {
        let source = Source {
            tree: self.tree.clone(),
            recent: self.desk.recent.clone(),
            workspace: self.workspace_name(),
            open_note: self.active_note_id(),
            context: self.command_context(cx),
            overrides: self.shortcut_overrides(),
            character_keys: self.keyboard_navigation().character_shortcuts_enabled,
            mac: Self::is_mac(cx),
        };
        let palette = cx.new(|cx| Palette::new(mode, source, cx));
        let events = cx.subscribe_in(&palette, window, |this, _, event, window, cx| {
            this.close_palette(window, cx);
            if let PaletteEvent::Chose(target) = event {
                this.run_target(target, window, cx);
            }
        });
        self.close_popups();
        window.focus(&palette.focus_handle(cx), cx);
        self.palette = Some((palette, events));
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.focus_content(window, cx);
        cx.notify();
    }

    /// Opens or runs what was chosen in the palette.
    fn run_target(&mut self, target: &Target, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            Target::Note(id) => self.open_note(id, window, cx),
            Target::Folder(id) => self.show_folder(id.as_deref(), window, cx),
            Target::Command(id) => self.run(id, window, cx),
            Target::Move(items, folder) => self.move_items(items, folder.as_deref(), cx),
            Target::Finder(query) => {
                self.search_notes(window, cx);
                self.finder.update(cx, |field, cx| field.set_text(query, cx));
            }
        }
    }

    /// The open question or name dialog, if any.
    pub fn dialog(&self) -> Option<&Entity<Dialog>> {
        self.dialog.as_ref().map(|(d, _)| d)
    }

    /// Shows a dialog; `confirmed` runs with its text once its action is chosen.
    fn open_dialog(
        &mut self,
        dialog: Entity<Dialog>,
        confirmed: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_dialog_with(dialog, confirmed, |_, _| {}, window, cx);
    }

    /// [`Self::open_dialog`] for a dialog with another action, which `alternative` does.
    fn open_dialog_with(
        &mut self,
        dialog: Entity<Dialog>,
        confirmed: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
        alternative: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let events = cx.subscribe_in(&dialog, window, move |this, _, event, window, cx| {
            this.close_dialog(window, cx);
            match event {
                DialogEvent::Confirmed(text) => confirmed(this, text.clone(), window, cx),
                DialogEvent::Alternative => alternative(this, cx),
                DialogEvent::Cancelled => {}
            }
        });
        self.close_popups();
        window.focus(&dialog.focus_handle(cx), cx);
        self.dialog = Some((dialog, events));
        cx.notify();
    }

    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        match (self.settings_dialog(), self.note_dialog()) {
            (Some(settings), _) => window.focus(&settings.focus_handle(cx), cx),
            (_, Some(dialog)) => window.focus(&dialog.focus_handle(cx), cx),
            _ => self.focus_content(window, cx),
        }
        cx.notify();
    }

    /// The open menu, if any.
    pub fn menu(&self) -> Option<&Entity<Menu>> {
        self.menu.as_ref().map(|m| &m.menu)
    }

    /// Opens a menu; a click on the button of an open one closes it.
    fn open_menu(
        &mut self,
        place: MenuPlace,
        entries: Vec<crate::menu::Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_open = self.menu.as_ref().is_some_and(|m| m.place == place);
        let before = self.menu.take().map_or_else(|| window.focused(cx), |m| m.before);
        self.close_popups();
        if was_open {
            return self.give_back_focus(before, window, cx);
        }
        // The press that opens it must not give the keyboard to what was pressed.
        window.prevent_default();
        let menu = Menu::open(entries, window, cx);
        let events = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, window, cx| {
            if let Some(menu) = this.menu.take() {
                this.give_back_focus(menu.before, window, cx);
            }
        });
        self.menu = Some(OpenMenu { menu, place, before, _events: events });
        cx.notify();
    }

    fn give_back_focus(&mut self, to: Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>) {
        match to {
            Some(handle) => window.focus(&handle, cx),
            None => self.focus_content(window, cx),
        }
        cx.notify();
    }

    fn close_popups(&mut self) {
        self.menu = None;
        self.switcher = None;
        self.leader = None;
        self.palette = None;
    }

    // Settings.

    /// The open settings dialog, if any.
    pub fn settings_dialog(&self) -> Option<&Entity<SettingsDialog>> {
        self.settings_dialog.as_ref().map(|(d, _)| d)
    }

    /// Opens the settings dialog on a page.
    pub fn open_settings(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = &self.settings else { return };
        let saved = settings.saved().clone();
        let preferences = self.preferences.clone();
        let dialog = cx.new(|cx| SettingsDialog::new(saved, preferences, self.ai.clone(), cx));
        dialog.update(cx, |dialog, cx| dialog.show(page, cx));
        self.count_notes(&dialog, cx);
        let hackmd = self.hackmd_account();
        dialog.update(cx, |dialog, cx| dialog.set_hackmd(hackmd, cx));
        let events = cx.subscribe_in(&dialog, window, |this, dialog, event, window, cx| match event {
            SettingsDialogEvent::Update(update) => {
                if this.save_settings((**update).clone(), cx).is_some() {
                    this.count_notes(dialog, cx);
                }
            }
            SettingsDialogEvent::Ask(question) => this.ask_about_ai(question, dialog.clone(), window, cx),
            SettingsDialogEvent::EditCommand(form, command) => {
                this.open_command_form(*form, command.clone(), window, cx)
            }
            SettingsDialogEvent::Prefer(preferences) => this.prefer((**preferences).clone(), cx),
            SettingsDialogEvent::AskReset(reset) => {
                let (reset, dialog) = (*reset, dialog.clone());
                let (title, detail, action) = reset_question(reset);
                let question = cx.new(|cx| Dialog::confirm(title, detail, action, cx));
                let confirmed = move |_: &mut Self, _: String, _: &mut Window, cx: &mut Context<Self>| {
                    dialog.update(cx, |dialog, cx| dialog.reset(reset, cx));
                };
                this.open_dialog(question, confirmed, window, cx);
            }
            SettingsDialogEvent::Refresh => {
                this.rescan(cx);
                this.count_notes(dialog, cx);
            }
            SettingsDialogEvent::ClearCopies => {
                this.clear_copies(cx);
                this.count_notes(dialog, cx);
            }
            SettingsDialogEvent::Close => {
                this.settings_dialog = None;
                this.focus_content(window, cx);
                cx.notify();
            }
        });
        self.close_popups();
        window.focus(&dialog.focus_handle(cx), cx);
        self.settings_dialog = Some((dialog, events));
        cx.notify();
    }

    // Keyboard shortcuts.

    /// The open Keyboard Shortcuts dialog, if any.
    pub fn shortcuts_dialog(&self) -> Option<&Entity<ShortcutsDialog>> {
        self.shortcuts_dialog.as_ref().map(|(d, _)| d)
    }

    /// Opens the Keyboard Shortcuts dialog, on the part of the window that has the keyboard.
    fn open_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.place(window, cx);
        let (overrides, navigation) = (self.shortcut_overrides(), self.keyboard_navigation());
        let characters = navigation.character_shortcuts_enabled;
        let before = window.focused(cx);
        let dialog = cx.new(|cx| ShortcutsDialog::new(place, overrides, characters, cx));
        let events = cx.subscribe_in(&dialog, window, move |this, _, event, window, cx| {
            this.shortcuts_dialog = None;
            cx.notify();
            match (event, &before) {
                (ShortcutsDialogEvent::Customize, _) => this.open_settings(Page::Shortcuts, window, cx),
                (ShortcutsDialogEvent::Close, Some(before)) => window.focus(before, cx),
                (ShortcutsDialogEvent::Close, None) => this.focus_content(window, cx),
            }
        });
        self.close_popups();
        window.focus(&dialog.focus_handle(cx), cx);
        self.shortcuts_dialog = Some((dialog, events));
        cx.notify();
    }

    /// Tells the settings dialog how many notes the open folder has, and how many of HackMD are kept.
    fn count_notes(&self, dialog: &Entity<SettingsDialog>, cx: &mut Context<Self>) {
        let count = self.snapshot.as_ref().map(|snapshot| snapshot.notes.len());
        let copies = self.index.as_ref().map(NoteIndex::status);
        dialog.update(cx, |dialog, cx| dialog.set_note_counts(count, copies, cx));
    }

    /// Takes and saves choices kept on this computer.
    fn prefer(&mut self, preferences: Preferences, cx: &mut Context<Self>) {
        if let Err(error) = preferences.save(&self.home) {
            self.error(format!("Settings not saved: {error}"), cx);
        }
        self.preferences = preferences;
        self.apply_settings(cx);
        for editor in self.editors() {
            editor.update(cx, |editor, _| editor.quiet = !self.preferences.focus_editor_on_open);
        }
        cx.notify();
    }

    /// What the editor's keys do.
    fn editor_mode(&self) -> EditorMode {
        self.settings.as_ref().map(|settings| settings.saved().editor.mode).unwrap_or_default()
    }

    /// Follows the settings: theme, fonts, sizes and shortcuts.
    fn apply_settings(&self, cx: &mut App) {
        let appearance = self.settings.as_ref().map(|s| s.saved().appearance.clone());
        theme::apply(&appearance.unwrap_or_default(), self.preferences.code_theme, cx);
        let leader = self.preferences.leader_space;
        keymap::bind(&self.shortcut_overrides(), &self.keyboard_navigation(), leader, cx);
    }

    /// Follows the OS's appearance in `window` while the theme mode is System.
    pub fn follow_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._appearance = Some(cx.observe_window_appearance(window, |this, _, cx| {
            let settings = this.settings.as_ref().map(|s| s.saved().appearance.clone());
            theme::apply(&settings.unwrap_or_default(), this.preferences.code_theme, cx);
        }));
    }

    /// Saves a change to the settings, and opens another folder if it chose one. Returns the
    /// settings saved.
    fn save_settings(
        &mut self,
        update: Update,
        cx: &mut Context<Self>,
    ) -> Option<crate::settings::SafeSettings> {
        let changes_folder = update.vault.is_some();
        let keeps_copies = update.offline.clone();
        let saved = match self.settings.as_mut()?.update(update) {
            Ok(saved) => saved.clone(),
            Err(e) => {
                self.error(format!("Settings not saved: {e}"), cx);
                return None;
            }
        };
        self.apply_settings(cx);
        self.ai.update(cx, |ai, cx| ai.apply(&saved.ai, cx));
        if let (Some(index), Some(offline)) = (&self.index, keeps_copies) {
            index.set_keep_hackmd_notes(offline.keep_hackmd_notes);
        }
        let mode = self.editor_mode();
        for editor in self.editors() {
            editor.update(cx, |editor, cx| editor.set_mode(mode, cx));
        }
        if changes_folder {
            // A folder chosen in the settings replaces the one the app started with.
            self.started_with = None;
            let root = self.update_folders();
            if root != self.root {
                self.open_vault(root, cx);
            }
        }
        if let Some(dialog) = self.settings_dialog().cloned() {
            dialog.update(cx, |dialog, cx| dialog.set_settings(saved.clone(), cx));
        }
        cx.notify();
        Some(saved)
    }

    /// Shows a Local Vault folder.
    fn open_vault(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.change_scope(
            |this| {
                this.workspace = Workspace::Local;
                this.root = root;
            },
            cx,
        );
        self.loading = None;
        self.rescan(cx);
        if self.watches {
            self.watch_folder(cx);
        }
    }

    // Focus.

    /// Gives the keyboard to the open note, or to the sidebar without one.
    fn focus_content(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.awaited = None;
        match (self.content_focus(cx), self.desk.tabs.active_tab()) {
            (Some(content), _) => window.focus(&content, cx),
            // The tabs hold the keyboard until the note has been read.
            (None, Some(tab)) if tab.note().is_some() => {
                self.awaited = Some(tab.id);
                window.focus(&self.tabs_focus, cx);
            }
            _ if self.shows_sidebar() => window.focus(&self.focus_handle, cx),
            // What is not drawn gets no keys.
            _ => window.focus(&self.tabs_focus, cx),
        }
    }

    /// After a note was opened: gives it the keyboard, unless the user wants that to stay where it is.
    fn focus_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preferences.focus_editor_on_open {
            self.focus_content(window, cx);
        }
    }

    /// Gives the keyboard to the note it was meant for, once that has been read. Not if the user
    /// has gone elsewhere since.
    fn focus_awaited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.awaited else { return };
        let still_wanted = self.desk.tabs.active_tab().is_some_and(|t| t.id == tab);
        if !still_wanted || !self.tabs_focus.is_focused(window) {
            self.awaited = None;
        } else if self.active_editor().is_some() {
            self.focus_content(window, cx);
        }
    }

    /// The window title: the open note, marked if it has changes, or else the title the settings
    /// give the app.
    pub fn title(&self) -> String {
        match self.desk.tabs.active_tab() {
            Some(tab) => format!("{}{}", if self.desk.is_dirty(tab) { "• " } else { "" }, tab.title),
            None => self.settings.as_ref().map_or("HackDesk".into(), |s| s.saved().title.clone()),
        }
    }

    fn is_mac(cx: &App) -> bool {
        keymap::platform(cx) == Platform::Mac
    }

    /// A handler for a menu item: `f` with the workbench.
    fn handler(
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl Fn(&mut Window, &mut App) + 'static {
        let this = cx.weak_entity();
        move |window, cx| {
            this.update(cx, |this, cx| f(this, window, cx)).ok();
        }
    }
}

/// A folder's own name.
fn folder_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// A tab's id, for element ids.
fn tab_key(tab: TabId) -> usize {
    tab.0 as usize
}

impl Focusable for Workbench {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_window_title(&self.title());
        if let Some(target) = self.clicked_link.take() {
            self.open_link(target, window, cx);
        }
        self.show_wanted_text(window, cx);
        self.show_wanted_from_ai(window, cx);
        self.focus_awaited(window, cx);
        self.follow_book(cx);
        self.uncover_slides(cx);
        self.follow_hints(window, cx);
        let colors = cx.colors().clone();
        let hack_mode = self.hack_mode;
        let sidebar = (!self.sidebar.collapsed && !hack_mode).then(|| self.render_sidebar(window, cx));
        div()
            .id("workbench")
            .key_context("Workbench")
            // After a key press GPUI takes nothing to be under the pointer until the mouse moves, and files
            // from another app do not count as that: they would fall through.
            .on_drag_move(|event: &gpui::DragMoveEvent<gpui::ExternalPaths>, window, cx| {
                if window.last_input_was_keyboard() {
                    let moved = gpui::PlatformInput::MouseMove(event.event.clone());
                    window.defer(cx, move |window, cx| {
                        window.dispatch_event(moved, cx);
                    });
                }
            })
            .on_action(cx.listener(|this, Run(id): &Run, window, cx| this.run(id, window, cx)))
            .on_action(cx.listener(|this, GoToWorkspace(number): &GoToWorkspace, window, cx| {
                this.go_to_workspace(*number, window, cx)
            }))
            .on_modifiers_changed(cx.listener(|this, event: &gpui::ModifiersChangedEvent, window, cx| {
                this.modifiers_changed(event.modifiers, window, cx)
            }))
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| this.end_hints(cx)))
            .on_mouse_move(cx.listener(|this, _, _, cx| {
                if this.typing.take().is_some() {
                    cx.notify();
                }
            }))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(colors.background_muted)
            .font_family(cx.theme().ui_font.clone())
            .text_size(cx.theme().sm())
            .line_height(gpui::px(20.))
            .text_color(colors.text_default)
            .cursor(CursorStyle::Arrow)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .children(sidebar)
                    .child(self.render_panes(window, cx)),
            )
            .children((self.preferences.status_line && !hack_mode).then(|| self.render_key_hints(window, cx)))
            .children(self.render_floating_menu())
            .children(self.render_leader(cx))
            .when_some(self.palette().cloned(), |d, palette| {
                d.child(ui::overlay(
                    palette,
                    true,
                    cx.listener(|this, _, window, cx| this.close_palette(window, cx)),
                    cx,
                ))
            })
            .when_some(self.settings_dialog().cloned(), |d, dialog| {
                d.child(ui::overlay(
                    dialog,
                    false,
                    cx.listener(|this, _, window, cx| {
                        this.settings_dialog = None;
                        this.focus_content(window, cx);
                        cx.notify();
                    }),
                    cx,
                ))
            })
            .when_some(self.shortcuts_dialog().cloned(), |d, dialog| {
                let close = dialog.clone();
                d.child(ui::overlay(
                    dialog,
                    false,
                    move |_, _, cx| close.update(cx, |_, cx| cx.emit(ShortcutsDialogEvent::Close)),
                    cx,
                ))
            })
            .when_some(self.note_dialog().map(NoteDialog::element), |d, dialog| {
                let close = cx.listener(|this, _, window, cx| this.close_note_dialog(window, cx));
                d.child(match self.settings_dialog() {
                    Some(_) => ui::second_overlay(dialog, close),
                    None => ui::overlay(dialog, false, close, cx),
                })
            })
            .when_some(self.dialog().cloned(), |d, dialog| {
                d.child(ui::overlay(
                    dialog,
                    false,
                    cx.listener(|this, _, window, cx| this.close_dialog(window, cx)),
                    cx,
                ))
            })
            .child(self.render_toasts(cx))
            .children(self.render_hints(cx))
            .children(self.render_resize_edges(window))
    }
}

impl Workbench {
    /// What Settings › HackMD shows.
    fn hackmd_account(&self) -> Option<HackmdAccount> {
        let account = self.account.as_ref()?;
        let user = self.user.as_ref().map(|u| (u.name.clone(), u.username.clone()));
        Some(HackmdAccount { origin: account.origin, user })
    }
}
