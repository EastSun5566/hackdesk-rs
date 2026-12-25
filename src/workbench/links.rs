//! Opening the links of a note, as hackmd.io would: a note HackDesk knows opens in a tab, and
//! anything else in the browser.

use super::{ToastKind, Workbench, Workspace};
use crate::search::links::parse_hackmd_url;
use crate::search::{LinkKind, LinkSource, LinkTarget};

use gpui::{Context, Window};

impl Workbench {
    /// Opens `target`, a link in the note of the active tab.
    pub(super) fn open_link(&mut self, target: &str, window: &mut Window, cx: &mut Context<Self>) {
        let on_hackmd = parse_hackmd_url(target).is_some();
        // `https:`, `mailto:`: anything before the first slash that ends in a colon.
        let external = target.split('/').next().is_some_and(|start| start.contains(':'));
        if external && !on_hackmd {
            return cx.open_url(target);
        }
        if let Some(note_id) = self.linked_note(target)
            && self.note(&note_id).is_some()
        {
            return self.open_note(&note_id, window, cx);
        }
        if external {
            cx.open_url(target);
        } else {
            self.notice(ToastKind::Error, format!("No note at “{target}”."), cx);
        }
    }

    /// The note of the shown workspace that `target` leads to.
    fn linked_note(&self, target: &str) -> Option<String> {
        let note_id = self.active_note_id()?;
        let vault_id = self.snapshot.as_ref().map(|s| s.vault_id.clone());
        let from = match &self.workspace {
            Workspace::Local => LinkSource::Local { vault_id: vault_id?, note_id },
            Workspace::Hackmd { team, .. } => LinkSource::Hackmd { team_path: team.clone(), note_id },
        };
        self.note_here(self.index.as_ref()?.resolve_link(target, LinkKind::Url, &from)?)
    }

    /// The id of a note the index found, if it is in the shown workspace.
    pub(super) fn note_here(&self, found: LinkTarget) -> Option<String> {
        match (found, &self.workspace) {
            (LinkTarget::Local { vault_id, note_id, .. }, Workspace::Local) => {
                (Some(vault_id) == self.snapshot.as_ref().map(|s| s.vault_id.clone())).then_some(note_id)
            }
            (LinkTarget::Hackmd { team_path, note_id, .. }, Workspace::Hackmd { team, .. }) => {
                (team_path == *team).then_some(note_id)
            }
            _ => None,
        }
    }
}
