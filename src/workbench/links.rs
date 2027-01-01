//! The links of a note: opening them as hackmd.io would, and what the editor asks to complete and
//! describe them. A note HackDesk knows opens in a tab, and anything else in the browser.

use super::book::ChapterLink;
use super::{ToastKind, Workbench, Workspace};
use crate::document::completions::{Host, LocalTime, NoteCandidate};
use crate::editor::{Embed, NoteCard, local_time};
use crate::search::links::{HackmdNoteNames, hackmd_embed_ref, parse_hackmd_url, relative_vault_link};
use crate::search::{BacklinkTarget, LinkKind, LinkSource, LinkTarget};
use crate::tree;
use gpui::{Context, Window};
use hackdesk_workspace::{Identity, Note, TabId};
use url::Url;

/// `https:`, `mailto:`: a name and a colon, before anything else.
fn has_scheme(target: &str) -> bool {
    target.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    })
}

fn names(note: &crate::hackmd::Note) -> HackmdNoteNames<'_> {
    HackmdNoteNames {
        id: &note.id,
        short_id: &note.short_id,
        permalink: note.permalink.as_deref(),
        user_path: note.user_path.as_deref(),
        team_path: note.team_path.as_deref(),
    }
}

impl Workbench {
    /// Opens what a link, or the card of an embedded note, in the active tab's note leads to.
    pub(super) fn open_link(&mut self, embed: Embed, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_link(embed, self.active_note_id(), None, window, cx);
    }

    /// Opens what a link in the text of `from` leads to. A chapter's opens in the book's tab.
    pub(super) fn follow_link(
        &mut self,
        embed: Embed,
        from: Option<String>,
        chapter: Option<ChapterLink>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Embed { kind, target } = embed;
        let on_hackmd = kind == LinkKind::Embed || parse_hackmd_url(&target).is_some();
        let relative = !on_hackmd && !has_scheme(&target) && !target.starts_with('#');
        if !on_hackmd && !relative {
            if has_scheme(&target) {
                cx.open_url(&target);
            }
            return;
        }
        if relative && self.workspace.is_hackmd() {
            // It means what it means on hackmd.io.
            let base = from
                .as_deref()
                .and_then(|id| self.hackmd_note(id))
                .and_then(|note| Url::parse(&note.url()).ok());
            if let Some(url) = base.and_then(|base| base.join(&target).ok()) {
                cx.open_url(url.as_str());
            }
            return;
        }
        if let Some(found) = self.resolve(&target, kind, from)
            && self.can_open(&found)
        {
            return self.open_target(found, chapter.as_ref(), window, cx);
        }
        let service = self.account.as_ref().map(|a| a.service.clone()).filter(|_| on_hackmd);
        let Some(service) = service else { return self.not_found(&target, kind, cx) };
        // Nothing here knows it; HackMD may.
        cx.spawn_in(window, async move |this, cx| {
            let found = service.resolve_note(&target).await;
            this.update_in(cx, |this, window, cx| match found {
                Ok(note) => {
                    let found = LinkTarget::Hackmd {
                        note_id: note.note_id,
                        team_path: note.team_path,
                        title: note.title,
                        short_id: note.short_id,
                        snippet: None,
                    };
                    this.open_target(found, chapter.as_ref(), window, cx);
                }
                Err(_) => this.not_found(&target, kind, cx),
            })
            .ok();
        })
        .detach();
    }

    fn not_found(&mut self, target: &str, kind: LinkKind, cx: &mut Context<Self>) {
        let message = match kind {
            LinkKind::Url if has_scheme(target) => return cx.open_url(target),
            LinkKind::Url => format!("No note at “{target}”."),
            LinkKind::Embed => format!("Could not find the embedded note “{target}”."),
        };
        self.notice(ToastKind::Error, message, cx);
    }

    /// The note that `target`, in the text of `note_id`, leads to, from what this computer has.
    pub(super) fn resolve(
        &self,
        target: &str,
        kind: LinkKind,
        note_id: Option<String>,
    ) -> Option<LinkTarget> {
        let note_id = note_id?;
        let from = match &self.workspace {
            Workspace::Local => {
                LinkSource::Local { vault_id: self.snapshot.as_ref()?.vault_id.clone(), note_id }
            }
            Workspace::Hackmd { .. } => LinkSource::Hackmd { team_path: self.team_of(&note_id), note_id },
        };
        self.index.as_ref()?.resolve_link(target, kind, &from)
    }

    /// Whether a note the index found can be opened from here: any on HackMD, and those of the open
    /// folder.
    pub(super) fn can_open(&self, found: &LinkTarget) -> bool {
        match found {
            LinkTarget::Local { vault_id, note_id, .. } => self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.vault_id == *vault_id && s.notes.iter().any(|n| n.id == *note_id)),
            LinkTarget::Hackmd { .. } => self.account.is_some(),
        }
    }

    /// Opens a note the index found in a tab. One on the other side, Local Vault or HackMD, changes
    /// the workspace. A chapter of the open book is shown in the book's tab.
    pub(super) fn open_target(
        &mut self,
        found: LinkTarget,
        chapter: Option<&ChapterLink>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_hackmd = self.workspace.is_hackmd();
        let (identity, title) = match found {
            LinkTarget::Local { vault_id, note_id, title, .. } => {
                self.switch_workspace(Workspace::Local, cx);
                (Identity::new("vault", Some(&vault_id), &note_id), title)
            }
            LinkTarget::Hackmd { team_path, note_id, title, .. } => {
                if !self.workspace.is_hackmd() {
                    let workspace = self.workspace_of(team_path.as_deref());
                    self.switch_workspace(workspace.unwrap_or_else(Workspace::personal), cx);
                }
                (Identity::new("hackmd", team_path.as_deref(), &note_id), title)
            }
        };
        let note = self.note(&identity.id).unwrap_or_else(|| Note::new(identity, &title));
        // Another workspace has tabs of its own.
        let chapter = chapter.filter(|_| self.workspace.is_hackmd() == was_hackmd);
        if !chapter.is_some_and(|chapter| self.turn_to(chapter, &note)) {
            self.desk.tabs.open_note(&note, None);
        }
        self.settle(cx);
        self.focus_opened(window, cx);
    }

    /// The HackMD workspace of a team, `None` for My Workspace.
    fn workspace_of(&self, team: Option<&str>) -> Option<Workspace> {
        let is_it =
            |w: &Workspace| matches!(w, Workspace::Hackmd { team: path, .. } if path.as_deref() == team);
        self.hackmd_workspaces().into_iter().find(is_it)
    }

    /// The name of the workspace a note is in.
    pub(super) fn place_of(&self, found: &LinkTarget) -> String {
        match found {
            LinkTarget::Local { .. } => "Local Vault".into(),
            LinkTarget::Hackmd { team_path, .. } => match self.workspace_of(team_path.as_deref()) {
                Some(workspace) => workspace.name().to_owned(),
                None => team_path.clone().unwrap_or_else(|| "My Workspace".into()),
            },
        }
    }

    /// The names a note is linked by, for finding the notes that link to it.
    pub(super) fn linked_as(&self, note_id: &str) -> Option<BacklinkTarget> {
        if !self.workspace.is_hackmd() {
            let vault_id = self.snapshot.as_ref()?.vault_id.clone();
            return Some(BacklinkTarget::Local { vault_id, note_id: note_id.into() });
        }
        let note = self.hackmd_note(note_id);
        let known = |of: fn(&crate::hackmd::Note) -> Option<String>| note.and_then(of);
        Some(BacklinkTarget::Hackmd {
            id: note_id.into(),
            short_id: note.map_or(note_id, |n| &n.short_id).into(),
            permalink: known(|n| n.permalink.clone()),
            user_path: known(|n| n.user_path.clone()),
            team_path: self.team_of(note_id),
        })
    }

    /// What HackMD says of a note, if it is in a list this window has.
    pub(super) fn hackmd_note(&self, note_id: &str) -> Option<&crate::hackmd::Note> {
        self.find_note(note_id)?.hackmd.as_deref()
    }

    pub(super) fn active_hackmd_note(&self) -> Option<&crate::hackmd::Note> {
        self.hackmd_note(&self.active_note_id()?)
    }

    /// What the card of a `{%hackmd %}` or `{%preview %}` line in a tab's note shows.
    pub(super) fn embedded_card(&self, tab: TabId, embed: &Embed) -> Option<Option<NoteCard>> {
        self.index.as_ref()?;
        let note_id = self.desk.tabs.tab(tab)?.note().map(|n| n.id.clone());
        Some(self.resolve(&embed.target, embed.kind, note_id).map(|found| match found {
            LinkTarget::Local { title, snippet, .. } | LinkTarget::Hackmd { title, snippet, .. } => {
                NoteCard { title, snippet }
            }
        }))
    }
}

/// What the editor of a tab asks the workbench while typing.
pub(super) struct TabHost<'a> {
    pub workbench: &'a Workbench,
    pub tab: TabId,
}

impl TabHost<'_> {
    fn note_id(&self) -> Option<&str> {
        Some(&self.workbench.desk.tabs.tab(self.tab)?.note()?.id)
    }
}

impl Host for TabHost<'_> {
    fn note_title(&self) -> Option<String> {
        Some(self.workbench.desk.tabs.tab(self.tab)?.title.clone())
    }

    /// The other notes of the workspace, as links from this one.
    fn candidates(&self) -> Vec<NoteCandidate> {
        let Some(id) = self.note_id() else { return Vec::new() };
        if self.workbench.workspace.is_hackmd() {
            let notes = self.workbench.tree.notes.iter().filter(|n| n.id != id);
            let candidate = |note: &tree::Note| {
                let note = note.hackmd.as_deref()?;
                let embed = hackmd_embed_ref(names(note));
                Some(NoteCandidate {
                    title: note.title.clone(),
                    detail: embed.clone(),
                    link: note.url(),
                    embed_ref: Some(embed),
                })
            };
            return notes.filter_map(candidate).collect();
        }
        let notes = self.workbench.snapshot.iter().flat_map(|s| &s.notes);
        let Some(from) = notes.clone().find(|n| n.id == id) else { return Vec::new() };
        let others = notes.filter(|n| n.id != id).map(|note| NoteCandidate {
            title: note.title.clone(),
            detail: note.relative_path.clone(),
            link: relative_vault_link(&from.relative_path, &note.relative_path),
            embed_ref: None,
        });
        others.collect()
    }

    fn tags(&self) -> Vec<String> {
        let mut tags: Vec<_> = self.workbench.tree.notes.iter().flat_map(|n| n.tags.clone()).collect();
        tags.sort_by(|a, b| crate::vault::compare_names(a, b));
        tags.dedup();
        tags
    }

    fn user_name(&self) -> Option<String> {
        let user = self.workbench.user.as_ref().filter(|_| self.workbench.workspace.is_hackmd())?;
        Some(user.name.clone()).filter(|name| !name.is_empty())
    }

    fn title_for_url(&self, url: &str) -> Option<String> {
        let found = self.workbench.resolve(url, LinkKind::Url, self.note_id().map(str::to_owned))?;
        match found {
            LinkTarget::Local { title, .. } | LinkTarget::Hackmd { title, .. } => Some(title),
        }
    }

    fn now(&self) -> LocalTime {
        local_time()
    }
}

#[cfg(test)]
mod tests {
    use super::has_scheme;

    #[test]
    fn a_scheme_comes_before_a_colon() {
        assert!(has_scheme("https://a.b") && has_scheme("mailto:a@b.c"));
        assert!(!has_scheme("a/b:c.md") && !has_scheme("Plan.md") && !has_scheme("#a:b"));
    }
}
