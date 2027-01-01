//! Moving notes and folders in the sidebar's tree, one or several at once, and taking moves back.
//!
//! Each workspace remembers its moves while the window is open. Undo in the tree takes back all that
//! one action moved, and redo moves it again.
//!
//! A Local Vault moves at once. HackMD gets one request after another, and the tree shows the new
//! places meanwhile. Keys pressed in a row wait for each other there ([`Moves::last`]).

use super::Workbench;
use crate::hackmd::{Document, Error, Fetched, HackmdService, UpdateFolder, UpdateNote, folders};
use crate::tree::{TreeItems, vault_folder_id, vault_folder_path};
use crate::vault::VaultError;
use futures::FutureExt;
use futures::future::Shared;
use gpui::{Context, Task};
use std::sync::Arc;

/// One note or folder going from a folder to another; `None` is the top level.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Move {
    what: What,
    id: String,
    from: Option<String>,
    to: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum What {
    /// `title` is what the note is called there, when that is not what it is called now.
    Note { title: Option<String> },
    /// `siblings` is the order of the folders there, with this one among them. Only HackMD has one.
    Folder { siblings: Option<Vec<String>> },
}

/// A move that was made, and the one that takes it back.
struct Done {
    made: Move,
    back: Move,
}

/// The moves of a workspace, by action.
#[derive(Default)]
pub struct Moves {
    undo: Vec<Vec<Done>>,
    redo: Vec<Vec<Done>>,
    /// The last of the requests to HackMD.
    last: Option<Shared<Task<()>>>,
    waiting: usize,
}

enum Step {
    Make(Vec<Done>),
    Undo,
    Redo,
}

impl Done {
    fn swapped(self) -> Self {
        Self { made: self.back, back: self.made }
    }
}

impl Moves {
    /// The moves a step makes, and whether it is an undo. An undo takes the last one back first, so
    /// folders find the ones they were next to.
    fn take(&mut self, step: Step) -> (Vec<Done>, bool) {
        match step {
            Step::Make(moves) => {
                self.redo.clear();
                (moves, false)
            }
            Step::Undo => {
                let moves = self.undo.pop().unwrap_or_default();
                (moves.into_iter().rev().map(Done::swapped).collect(), true)
            }
            Step::Redo => (self.redo.pop().unwrap_or_default().into_iter().rev().collect(), false),
        }
    }

    /// Remembers what was moved.
    fn keep(&mut self, done: Vec<Done>, undone: bool) {
        if done.is_empty() {
            return;
        }
        if undone {
            self.redo.push(done.into_iter().map(Done::swapped).collect());
        } else {
            self.undo.push(done);
        }
    }
}

impl Workbench {
    /// Moves a note into a folder, by id (`None`: the root), keeping its name if free.
    pub fn move_note(&mut self, note_id: &str, folder: Option<&str>, cx: &mut Context<Self>) {
        self.move_items(&TreeItems::note(note_id), folder, cx);
    }

    /// Moves notes and folders into a folder (`None`: the root), as one action.
    pub fn move_items(&mut self, items: &TreeItems, folder: Option<&str>, cx: &mut Context<Self>) {
        if !self.tree.can_take(folder, items) {
            return self.error("Choose a folder outside the folder being moved.", cx);
        }
        let to = folder.map(str::to_owned);
        let folders = items.folders.iter().filter_map(|id| {
            let from = self.tree.folder(id)?.parent.clone();
            Some(Move { what: What::Folder { siblings: None }, id: id.clone(), from, to: to.clone() })
        });
        let notes = items.notes.iter().filter_map(|id| {
            let from = self.find_note(id)?.folder.clone();
            Some(Move { what: What::Note { title: None }, id: id.clone(), from, to: to.clone() })
        });
        let moves = folders.chain(notes).filter(|one| one.from != one.to);
        let moves: Vec<_> = moves.map(|one| self.with_way_back(one)).collect();
        if !moves.is_empty() {
            self.run_moves(Step::Make(moves), cx);
        }
    }

    /// Moves a folder to a place among the folders in `parent`, which only HackMD keeps.
    pub(super) fn place_folder(
        &mut self,
        id: &str,
        parent: Option<&str>,
        siblings: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace.is_hackmd() {
            return self.move_items(&TreeItems::folder(id), parent, cx);
        }
        let Some(folder) = self.tree.folder(id) else { return };
        let one = Move {
            what: What::Folder { siblings: Some(siblings) },
            id: id.to_owned(),
            from: folder.parent.clone(),
            to: parent.map(str::to_owned),
        };
        self.run_moves(Step::Make(vec![self.with_way_back(one)]), cx);
    }

    /// A move with the one that takes it back, where nothing gets another name.
    fn with_way_back(&self, made: Move) -> Done {
        let what = match made.what {
            What::Note { .. } => What::Note { title: None },
            What::Folder { .. } => What::Folder {
                siblings: self.workspace.is_hackmd().then(|| self.tree.folders_in(made.from.as_deref())),
            },
        };
        let back = Move { what, id: made.id.clone(), from: made.to.clone(), to: made.from.clone() };
        Done { made, back }
    }

    /// Takes back the last move in the tree, or makes it again.
    pub fn undo_move(&mut self, cx: &mut Context<Self>) {
        self.run_moves(Step::Undo, cx);
    }

    pub fn redo_move(&mut self, cx: &mut Context<Self>) {
        self.run_moves(Step::Redo, cx);
    }

    fn run_moves(&mut self, step: Step, cx: &mut Context<Self>) {
        if self.workspace.is_hackmd() {
            return self.send_moves(step, cx);
        }
        let (moves, undone) = self.desk.moves.take(step);
        let (mut done, mut failed) = (Vec::new(), None);
        for one in moves {
            match self.move_in_vault(&one.made, cx) {
                Ok(_) if undone => done.push(one),
                // Each can get another name than before.
                Ok(back) => done.push(Done { made: one.made, back }),
                Err(e) => failed = failed.or(Some((one.made.failed(), e))),
            }
        }
        self.desk.moves.keep(done, undone);
        if let Some((what, e)) = failed {
            self.fail(what, &e, cx);
        }
    }

    /// Moves a file or folder, and returns the move that takes it back.
    fn move_in_vault(&mut self, one: &Move, cx: &mut Context<Self>) -> Result<Move, VaultError> {
        let parent = one.to.as_deref().and_then(vault_folder_path);
        let (from, to) = (one.to.clone(), one.from.clone());
        match &one.what {
            What::Note { title } => {
                let before = self.find_note(&one.id).map(|n| n.title.clone()).unwrap_or_default();
                let revision = self.open_revision(&one.id);
                let changed = self.vault.move_note(&one.id, parent, title.as_deref(), revision.as_ref())?;
                // A file of the same name gave it another one there.
                let title = (changed.value.note.title != before).then_some(before);
                self.relocated(changed, cx);
                self.note_moved(&one.id, from.as_deref());
                Ok(Move { what: What::Note { title }, id: one.id.clone(), from, to })
            }
            What::Folder { .. } => {
                let path = vault_folder_path(&one.id).unwrap_or_default().to_owned();
                let changed = self.vault.move_folder(self.vault_id().as_deref(), &path, parent)?;
                let moved = changed.value.relative_path;
                self.folder_moved(&path, &moved);
                self.take_snapshot(changed.snapshot, cx);
                Ok(Move { what: What::Folder { siblings: None }, id: vault_folder_id(&moved), from, to })
            }
        }
    }

    /// The selected folder goes with the open note, so the tree goes on to highlight that note.
    fn note_moved(&mut self, id: &str, folder: Option<&str>) {
        if self.active_note_id().as_deref() == Some(id) {
            self.reveal_folder(folder);
            self.desk.selected_folder = folder.map(str::to_owned);
        }
    }

    /// Sends moves to HackMD once the ones before them are done.
    fn send_moves(&mut self, step: Step, cx: &mut Context<Self>) {
        let Some((service, _)) = self.hackmd_place() else { return };
        let (before, scope) = (self.desk.moves.last.take(), self.scope());
        // What is known now is shown now. An undo waits to know what it takes back.
        if let Step::Make(moves) = &step {
            self.show_moved(moves, cx);
        }
        self.desk.moves.waiting += 1;
        let task = cx.spawn(async move |this, cx| {
            if let Some(before) = before {
                before.await;
            }
            let taken = this.update(cx, |this, cx| {
                let (moves, undone) = this.desk_mut(&scope)?.moves.take(step);
                if this.scope() == scope {
                    this.show_moved(&moves, cx);
                }
                let teams: Vec<_> = moves.iter().map(|one| this.team_of(&one.made.id)).collect();
                Some((moves, teams, undone))
            });
            let Ok(Some((moves, teams, undone))) = taken else { return };
            let (mut done, mut notes, mut failed) = (Vec::new(), Vec::new(), None);
            for (one, team) in moves.into_iter().zip(teams) {
                match send(&service, team.as_deref(), &one.made).await {
                    Ok(note) => {
                        notes.extend(note);
                        done.push(one);
                    }
                    Err(e) => failed = failed.or_else(|| Some(format!("{} {e}", one.made.failed()))),
                }
            }
            this.update(cx, |this, cx| {
                let shown = this.scope() == scope;
                if shown {
                    notes.iter().for_each(|note| this.hackmd_note_changed(note, cx));
                    for one in &done {
                        this.note_moved(&one.made.id, one.made.to.as_deref());
                    }
                }
                let Some(desk) = this.desk_mut(&scope) else { return };
                desk.moves.keep(done, undone);
                desk.moves.waiting -= 1;
                let last = desk.moves.waiting == 0;
                if let Some(failed) = failed {
                    this.error(failed, cx);
                }
                // While others wait, HackMD's lists would put them back where they were.
                if shown && last {
                    this.load_notes(cx);
                }
            })
            .ok();
        });
        self.desk.moves.last = Some(task.shared());
        cx.notify();
    }

    /// Puts notes and folders in the tree where they go.
    fn show_moved(&mut self, moves: &[Done], cx: &mut Context<Self>) {
        for Done { made: one, .. } in moves {
            match &one.what {
                What::Note { .. } => {
                    if let Some(note) = self.tree.notes.iter_mut().find(|note| note.id == one.id) {
                        note.folder = one.to.clone();
                    }
                }
                What::Folder { siblings } => {
                    self.tree.place_folder(&one.id, one.to.as_deref(), siblings.as_deref())
                }
            }
        }
        cx.notify();
    }
}

impl Move {
    fn failed(&self) -> &'static str {
        match self.what {
            What::Note { .. } => "Failed to move note.",
            What::Folder { .. } => "Failed to move folder.",
        }
    }
}

/// Makes one move on HackMD. Returns a note as HackMD has it then.
async fn send(
    service: &Arc<HackmdService>,
    team: Option<&str>,
    one: &Move,
) -> Result<Option<Document>, Error> {
    let (id, to) = (one.id.as_str(), &one.to);
    let What::Folder { siblings } = &one.what else {
        let change = UpdateNote { parent_folder_id: Some(to.clone()), ..Default::default() };
        return service.update_note(team, id, &change).await.map(Some);
    };
    if one.from != *to {
        let change = UpdateFolder { parent_folder_id: Some(to.clone()), ..Default::default() };
        service.update_folder(team, id, &change).await?;
    }
    if let Some(siblings) = siblings {
        // HackMD takes the order of every folder at once, so it is read just before.
        let order = match service.folder_order(team).await {
            Fetched::Remote(order) => order,
            Fetched::Failed { error, .. } => return Err(error),
        };
        let order = folders::place_folder(order, id, to.as_deref(), siblings);
        service.update_folder_order(team, &order).await?;
    }
    Ok(None)
}
