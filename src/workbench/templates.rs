//! Templates are the notes in the Templates folder of the workspace (see [`Tree::templates`]). A new
//! note from one opens as a draft with its text. Save as Template copies the open note there.
//!
//! [`Tree::templates`]: crate::tree::Tree::templates

use super::{NoteDialog, ToastKind, Workbench};
use crate::hackmd::{CreateFolder, CreateNote};
use crate::note_dialogs::TemplatePicker;
use crate::tree::{TEMPLATES, vault_folder_path};
use crate::vault::NewNote;
use gpui::{Context, Window, prelude::*};
use hackdesk_workspace::TabId;

impl Workbench {
    pub(super) fn pick_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picker = cx.new(|cx| TemplatePicker::new(self.tree.templates(), cx));
        self.open_note_dialog(String::new(), NoteDialog::Templates(picker.clone()), &picker, window, cx);
    }

    /// Opens a new note with a template's text. The picker is open until then.
    pub(super) fn use_template(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(NoteDialog::Templates(picker)) = self.note_dialog().cloned() else { return };
        let Some(template) = self.tree.note(id) else { return self.close_note_dialog(window, cx) };
        let (id, title) = (id.to_owned(), template.title.clone());
        let hackmd = self.hackmd_place();
        let vault = self.vault.clone();
        cx.spawn_in(window, async move |this, cx| {
            let read = match hackmd {
                None => vault.read_note(&id).map(|read| read.content).map_err(|e| e.to_string()),
                Some((service, team)) => {
                    let fetched = service.note(team.as_deref(), &id).await;
                    // The copy from the cache will do without a connection.
                    match (fetched.data(), &fetched) {
                        (Some(read), _) => Ok(read.content.clone()),
                        (None, crate::hackmd::Fetched::Failed { error, .. }) => Err(error.to_string()),
                        (None, _) => Err("Could not read the template.".into()),
                    }
                }
            };
            this.update_in(cx, |this, window, cx| {
                let picking = matches!(this.note_dialog(), Some(NoteDialog::Templates(p)) if *p == picker);
                match read {
                    // It was closed while the template was read.
                    _ if !picking => {}
                    Ok(content) => {
                        this.note_dialog = None;
                        this.open_draft(&title, &content, window, cx);
                    }
                    Err(e) => {
                        picker.update(cx, |picker, cx| picker.failed(cx));
                        this.error(e, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Copies a note as it is in its editor to the Templates folder, which is created if needed.
    pub(super) fn save_as_template(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let Some(tab) = self.desk.tabs.tab(tab).filter(|tab| tab.note().is_some()) else { return };
        let Some(content) = self.desk.text(tab) else { return };
        let title = Some(tab.title.trim()).filter(|t| !t.is_empty()).unwrap_or("Untitled").to_owned();
        let folder = self.tree.templates_folder().map(|f| f.id.clone());
        let done = format!("Saved “{title}” to Templates.");
        let failed = "Failed to save the template.";
        if let Some((service, team)) = self.hackmd_place() {
            let save = async move {
                let folder = match folder {
                    Some(id) => id,
                    None => {
                        let new = CreateFolder { name: TEMPLATES.into(), ..Default::default() };
                        service.create_folder(team.as_deref(), &new).await?.id
                    }
                };
                let note = CreateNote {
                    title: Some(title),
                    content: Some(content),
                    parent_folder_id: Some(folder),
                    ..Default::default()
                };
                service.create_note(team.as_deref(), &note).await
            };
            let say = move |this: &mut Self, _, cx: &mut Context<Self>| {
                this.notice(ToastKind::Success, done, cx);
            };
            return self.change_hackmd(failed, save, say, cx);
        }
        let vault_id = self.vault_id();
        let folder = match folder {
            Some(id) => Ok(id),
            None => self.vault.create_folder(vault_id.as_deref(), None, TEMPLATES).map(|made| made.value.id),
        };
        let saved = folder.and_then(|folder| {
            self.vault.create_note(NewNote {
                title: Some(&title),
                parent_path: vault_folder_path(&folder),
                content: &content,
                ..Default::default()
            })
        });
        match saved {
            Ok(changed) => {
                self.take_snapshot(changed.snapshot, cx);
                self.notice(ToastKind::Success, done, cx);
            }
            Err(e) => self.fail(failed, &e, cx),
        }
    }
}
