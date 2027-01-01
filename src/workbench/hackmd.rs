//! HackMD workspaces: My Workspace and each team, next to the Local Vault folders.
//!
//! - With a token (see [`crate::hackmd`]), the workbench reads the signed-in user and their teams,
//!   for the workspace switcher and the account button.
//! - A HackMD workspace shows its folders in HackMD's order, and its notes. Opening a note reads
//!   its text in the background.
//! - A save first asks HackMD whether the note's text changed since it was read. If it did, the
//!   save is refused, so another person's edit is never overwritten.
//!
//! - The notes opened are kept on this computer, unless the settings say not to. Without a
//!   connection they still open, and the search finds their text.
//!
//! Changes to notes and folders other than their text are in `hackmd_notes`.

use super::documents::{Document, Saved, Sync, Version};
use super::{Problem, ToastKind, Workbench};
use crate::dialog::Dialog;
use crate::hackmd::{Account, CreateNote, Fetched, UpdateNote, Workspace};
use crate::tree::Tree;
use gpui::{AppContext, Context, Window};
use hackdesk_workspace::{Draft, Identity, Note};

const UNCHECKED: &str = "Could not check HackMD for newer changes, so your draft was not saved.";

impl Workbench {
    /// Uses a HackMD account, and reads its user and teams; `None` signs out. Tests pass an
    /// account with a fake transport.
    pub fn set_account(&mut self, account: Option<Account>, cx: &mut Context<Self>) {
        if let (Some(account), Some(index)) = (&account, &self.index) {
            account.service.set_durable(Some(index.hackmd_fallback()));
        }
        self.account = account;
        self.user = None;
        self.teams.clear();
        self.account_problem = None;
        let Some(service) = self.account.as_ref().map(|a| a.service.clone()) else {
            self.account_task = None;
            return cx.notify();
        };
        self.account_task = Some(cx.spawn(async move |this, cx| {
            let user = service.current_user().await;
            let teams = service.teams().await;
            this.update(cx, |this, cx| {
                this.account_problem = Problem::of(&user).or(Problem::of(&teams));
                this.user = user.into_data();
                this.teams = teams.into_data().unwrap_or_default();
                this.load_pictures(this.user.iter().filter_map(|u| u.photo.clone()).collect(), cx);
                let shown = this.teams.iter().filter(|t| Workspace::team(t) == this.workspace);
                this.load_pictures(shown.filter_map(|t| t.logo.clone()).collect(), cx);
                this.account_task = None;
                cx.notify();
            })
            .ok();
        }));
        self.load_notes(cx);
    }

    pub fn account(&self) -> Option<&Account> {
        self.account.as_ref()
    }

    /// The signed-in user, once read.
    pub fn user(&self) -> Option<&crate::hackmd::User> {
        self.user.as_ref()
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    /// My Workspace and the teams, with an account.
    pub fn hackmd_workspaces(&self) -> Vec<Workspace> {
        if self.account.is_none() {
            return Vec::new();
        }
        std::iter::once(Workspace::personal()).chain(self.teams.iter().map(Workspace::team)).collect()
    }

    /// Whether the account or a workspace's notes are being read.
    pub fn is_loading(&self) -> bool {
        self.account_task.is_some() || self.loading.is_some()
    }

    /// Why the notes shown could not be read, if so.
    pub fn problem(&self) -> Option<&Problem> {
        self.problem.as_ref()
    }

    /// Shows another workspace. The one shown before keeps its tabs for when it is shown again.
    pub fn switch_workspace(&mut self, workspace: Workspace, cx: &mut Context<Self>) {
        if workspace == self.workspace {
            return;
        }
        self.change_scope(|this| this.workspace = workspace, cx);
        self.loading = None;
        self.problem = None;
        match self.workspace {
            Workspace::Local => self.rescan(cx),
            _ => self.load_notes(cx),
        }
    }

    /// Reads the notes and folders of the HackMD workspace shown.
    pub fn load_notes(&mut self, cx: &mut Context<Self>) {
        let (Some(account), Workspace::Hackmd { team, .. }) = (&self.account, &self.workspace) else {
            return;
        };
        let (service, team, scope) = (account.service.clone(), team.clone(), self.scope());
        self.not_loaded = false;
        self.refresh_panel(cx);
        self.loading = Some(cx.spawn(async move |this, cx| {
            let team = team.as_deref();
            let notes = service.notes(team).await;
            let folders = service.folders(team).await;
            let order = service.folder_order(team).await.into_data().unwrap_or_default();
            this.update(cx, |this, cx| {
                if this.scope() == scope {
                    this.loading = None;
                    this.problem = Problem::of(&notes).or(Problem::of(&folders));
                    let folders = folders.into_data().unwrap_or_default();
                    let online = notes.error().is_none();
                    let notes = notes.into_data();
                    this.not_loaded = notes.is_none();
                    let notes = notes.unwrap_or_default();
                    this.show_tree(Tree::from_hackmd(&notes, &folders, &order), cx);
                    if online {
                        this.reread_copies(cx);
                    }
                }
            })
            .ok();
        }));
    }

    /// Starts reading a HackMD note.
    pub(super) fn read_hackmd(&mut self, note: &Identity, cx: &mut Context<Self>) -> Document {
        let Some(service) = self.account.as_ref().map(|a| a.service.clone()) else {
            return Document::Unreadable("Connect HackMD to open this note.".into());
        };
        let (note, scope) = (note.clone(), self.scope());
        Document::Reading(cx.spawn(async move |this, cx| {
            let document = match service.note(note.workspace.as_deref(), &note.id).await {
                Fetched::Remote(read) => Document::Open(Saved {
                    text: read.content,
                    version: Version::Hackmd(read.etag),
                    sync: Sync::Idle,
                }),
                Fetched::Failed { cached: Some(read), .. } => Document::Open(Saved {
                    text: read.content,
                    version: Version::Hackmd(read.etag),
                    sync: Sync::Cached,
                }),
                Fetched::Failed { error, .. } => Document::Unreadable(error.to_string()),
            };
            this.update(cx, |this, cx| this.finish_read(&scope, &note.draft_key(), document, cx)).ok();
        }))
    }

    /// Reads the notes again that were opened from their kept copies, now that HackMD answers.
    fn reread_copies(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self.account.as_ref().map(|a| a.service.clone()) else { return };
        let scope = self.scope();
        for note in self.desk.copies() {
            let (service, scope) = (service.clone(), scope.clone());
            cx.spawn(async move |this, cx| {
                let Fetched::Remote(read) = service.note(note.workspace.as_deref(), &note.id).await else {
                    return;
                };
                this.update(cx, |this, cx| {
                    // It may have been edited since.
                    if this.desk_mut(&scope).is_some_and(|desk| desk.copies().contains(&note)) {
                        this.replace_draft(&scope, &note, read.content, Version::Hackmd(read.etag), cx);
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    /// Asks before the kept copies of HackMD notes are removed.
    pub(super) fn ask_to_clear_copies(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let detail = "They are no longer readable offline or searchable by text until you open them again. Local \
                      Vault notes and unsaved edits are not affected.";
        let title = "Clear the HackMD notes kept on this computer?";
        let dialog = cx.new(|cx| Dialog::confirm(title, detail, "Clear", cx));
        let clear = |this: &mut Self, _, _: &mut Window, cx: &mut Context<Self>| {
            this.clear_copies(cx);
            this.notice(ToastKind::Success, "Offline copies cleared.", cx);
        };
        self.open_dialog(dialog, clear, window, cx);
    }

    /// Removes what is kept of HackMD, in memory too.
    pub(super) fn clear_copies(&mut self, cx: &mut Context<Self>) {
        match (&self.account, &self.index) {
            (Some(account), _) => account.service.clear_cache(),
            (None, Some(index)) => index.hackmd_fallback().clear(),
            _ => {}
        }
        self.forget_links();
        self.refresh_finder(cx);
    }

    /// Reads a HackMD note again and drops its unsaved text, but only once HackMD answered.
    pub(super) fn reload_hackmd(&mut self, note: Identity, cx: &mut Context<Self>) {
        let Some(service) = self.account.as_ref().map(|a| a.service.clone()) else { return };
        let scope = self.scope();
        cx.spawn(async move |this, cx| {
            let read = service.note(note.workspace.as_deref(), &note.id).await;
            this.update(cx, |this, cx| match read {
                Fetched::Remote(read) => {
                    this.replace_draft(&scope, &note, read.content, Version::Hackmd(read.etag), cx)
                }
                Fetched::Failed { error, cached } => {
                    let reason = if cached.is_some() { String::new() } else { format!(" {error}") };
                    let says = "Could not load the latest note, so your draft was kept.";
                    this.error(format!("{says}{reason}"), cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Saves a HackMD note in the background. Edits made while it saves stay unsaved.
    pub(super) fn save_hackmd(&mut self, note: &Identity, draft: Draft, cx: &mut Context<Self>) {
        let Some(service) = self.account.as_ref().map(|a| a.service.clone()) else { return };
        let Some(tab) = self.desk.tabs.tab_of(note) else { return };
        let Some(Saved { version: Version::Hackmd(etag), text, .. }) = self.desk.saved(tab) else { return };
        let (note, etag, base, scope) = (note.clone(), etag.clone(), text.clone(), self.scope());
        let saving = cx.spawn({
            let (note, scope) = (note.clone(), scope.clone());
            async move |this, cx| {
                let team = note.workspace.as_deref();
                // HackMD answers with nothing if the note is as it was read. Renaming the note
                // changes its ETag too, which is no conflict.
                let now = match &etag {
                    Some(etag) => service.note_if_changed(team, &note.id, etag).await,
                    None => match service.note(team, &note.id).await {
                        Fetched::Remote(now) => Ok(Some(now)),
                        Fetched::Failed { error, .. } => Err(error),
                    },
                };
                let changed =
                    now.map(|now| now.is_some_and(|now| now.content != base && now.content != draft.content));
                let result = match changed {
                    Err(_) => Err(Sync::Failed(UNCHECKED.into())),
                    Ok(true) => Err(Sync::Conflict { refused: true }),
                    Ok(false) => {
                        let change =
                            UpdateNote { content: Some(draft.content.clone()), ..Default::default() };
                        service
                            .update_note(team, &note.id, &change)
                            .await
                            .map_err(|e| Sync::Failed(e.to_string()))
                    }
                };
                this.update(cx, |this, cx| {
                    match result {
                        Ok(read) => {
                            // A note HackMD sends back with the change can have no ETag; the next
                            // save then reads the note first.
                            this.set_version(&scope, &note, Version::Hackmd(read.etag));
                            this.saved_note(&scope, &note, &draft, &read.note.title, cx);
                            this.set_sync(&scope, &note, Sync::Idle);
                            if this.scope() == scope {
                                this.load_notes(cx);
                            }
                        }
                        Err(sync) => {
                            if let Sync::Failed(error) = &sync {
                                this.error(error.clone(), cx);
                            }
                            this.set_sync(&scope, &note, sync);
                        }
                    }
                    this.settle(cx);
                })
                .ok();
            }
        });
        self.set_sync(&scope, &note, Sync::Saving(saving));
    }

    /// Creates a HackMD note from a new note's text, in the selected folder.
    pub(super) fn create_hackmd_from_draft(&mut self, draft_id: &str, draft: Draft, cx: &mut Context<Self>) {
        let (Some(account), Workspace::Hackmd { team, .. }) = (&self.account, &self.workspace) else {
            return;
        };
        let (service, team) = (account.service.clone(), team.clone());
        let (scope, draft_id) = (self.scope(), draft_id.to_owned());
        let input = CreateNote {
            title: Some(super::documents::note_title(&draft.title, &draft.content)),
            content: Some(draft.content.clone()),
            parent_folder_id: self.desk.selected_folder.clone(),
            ..Default::default()
        };
        self.desk.creating.insert(draft_id.clone());
        cx.spawn(async move |this, cx| {
            let created = service.create_note(team.as_deref(), &input).await;
            this.update(cx, |this, cx| match created {
                Ok(created) => {
                    let identity = Identity::new("hackmd", team.as_deref(), &created.note.id);
                    let mut note = Note::new(identity, &created.note.title);
                    note.updated_at = created.note.updated_at_millis;
                    let saved = Saved {
                        text: draft.content.clone(),
                        version: Version::Hackmd(created.etag),
                        sync: Sync::Idle,
                    };
                    this.created_from_draft(&scope, &draft_id, &draft, note, saved, cx);
                    if this.scope() == scope {
                        this.load_notes(cx);
                    }
                }
                Err(e) => {
                    if let Some(desk) = this.desk_mut(&scope) {
                        desk.creating.remove(&draft_id);
                    }
                    this.error(e.to_string(), cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn open_on_hackmd(&mut self, cx: &mut Context<Self>) {
        if let Some(note) = self.active_hackmd_note() {
            cx.open_url(&note.edit_url());
        }
    }

    /// Copies the note's address, or a Markdown link to it.
    pub(super) fn copy_link(&mut self, markdown: bool, cx: &mut Context<Self>) {
        let Some(note) = self.active_hackmd_note() else { return };
        let (text, copied) = match markdown {
            true => (note.markdown_link(), "Markdown link copied."),
            false => (note.url(), "Link copied."),
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.notice(ToastKind::Success, copied, cx);
    }
}
