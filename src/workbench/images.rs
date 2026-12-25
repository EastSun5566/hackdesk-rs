//! Attaches images to notes: chosen in a file dialog, pasted or dropped.
//!
//! In a Local Vault an image is copied into `attachments/` beside the note, and its link is put at
//! the cursor. On HackMD it is uploaded. A placeholder marks its place until then, so the note can
//! be edited, saved or put away meanwhile, and the link still gets there.

use super::{ToastKind, Workbench};
use crate::editor::{Editor, ImageSource};
use crate::hackmd::ImageUpload;
use gpui::{Context, Entity, PathPromptOptions, Task};
use hackdesk_workspace::TabId;
use std::path::Path;

const MAX_IMAGE_BYTES: usize = 25 * 1024 * 1024;

/// An image on its way to HackMD. Dropping it stops the upload.
pub(super) struct Upload {
    scope: String,
    tab: TabId,
    placeholder: String,
    _task: Task<()>,
}

/// The type of an image file, by its name, or `None` for another file.
fn image_type(path: &Path) -> Option<&'static str> {
    Some(match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "ico" => "image/x-icon",
        _ => return None,
    })
}

fn read(source: &ImageSource) -> Result<ImageUpload, String> {
    let image = match source {
        ImageSource::File(path) => {
            let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
            if size > MAX_IMAGE_BYTES as u64 {
                return Err("Images cannot exceed 25 MiB.".into());
            }
            ImageUpload {
                file_name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                mime_type: image_type(path).unwrap_or("application/octet-stream").into(),
                bytes: std::fs::read(path).map_err(|e| e.to_string())?,
            }
        }
        ImageSource::Copied(image) => ImageUpload {
            file_name: format!("image.{}", image.format.extension()),
            mime_type: image.format.mime_type().into(),
            bytes: image.bytes.clone(),
        },
    };
    match image.bytes.len() > MAX_IMAGE_BYTES {
        true => Err("Images cannot exceed 25 MiB.".into()),
        false => Ok(image),
    }
}

/// An image in Markdown: `![name](link)`.
fn markdown_image(name: &str, link: &str) -> String {
    let name = if name.is_empty() { "image" } else { name };
    format!("![{}]({link})", name.replace('\\', "\\\\").replace(']', "\\]"))
}

impl Workbench {
    /// Whether an image of a tab's note is on its way to HackMD.
    pub fn is_uploading(&self, tab: TabId) -> bool {
        let scope = self.scope();
        self.uploads.iter().any(|upload| upload.tab == tab && upload.scope == scope)
    }

    /// Asks for an image file, and puts it at the cursor.
    pub(super) fn choose_image(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let scope = self.scope();
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Attach".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else { return };
            // The dialog of the system shows other files too.
            let Some(path) = paths.into_iter().find(|path| image_type(path).is_some()) else { return };
            this.update(cx, |this, cx| this.attach_images(&scope, tab, &[ImageSource::File(path)], cx)).ok();
        })
        .detach();
    }

    /// Puts images at the cursor of a tab's editor.
    pub(super) fn attach_images(
        &mut self,
        scope: &str,
        tab: TabId,
        images: &[ImageSource],
        cx: &mut Context<Self>,
    ) {
        // The workspace was left while an image was chosen.
        if scope != self.scope() {
            return;
        }
        let Some(open) = self.desk.tabs.tab(tab).cloned() else { return };
        let Some(editor) = self.desk.editor(&open).cloned() else { return };
        let Some(note) = open.note().cloned() else {
            return self.error("Save the draft before attaching images.", cx);
        };
        for source in images {
            let image = match read(source) {
                Ok(image) => image,
                Err(e) => {
                    self.error(e, cx);
                    continue;
                }
            };
            if self.workspace.is_hackmd() {
                self.upload_image(tab, &note.id, image, &editor, cx);
                continue;
            }
            match self.vault.import_attachment(&note.id, &image.file_name, &image.bytes) {
                Ok(changed) => {
                    let link = markdown_image(&image.file_name, &changed.value.link);
                    editor.update(cx, |editor, cx| editor.insert(&link, cx));
                    self.take_snapshot(changed.snapshot, cx);
                }
                Err(e) => self.error(e.to_string(), cx),
            }
        }
    }

    fn upload_image(
        &mut self,
        tab: TabId,
        note: &str,
        image: ImageUpload,
        editor: &Entity<Editor>,
        cx: &mut Context<Self>,
    ) {
        let Some((service, _)) = self.hackmd_place() else { return };
        let id = uuid::Uuid::new_v4().simple().to_string();
        let placeholder = format!("![Uploading image {}...]()", &id[..8]);
        editor.update(cx, |editor, cx| editor.insert(&placeholder, cx));
        let (note, wanted) = (note.to_owned(), placeholder.clone());
        let task = cx.spawn(async move |this, cx| {
            let sent = service.upload_note_image(&note, &image).await;
            this.update(cx, |this, cx| {
                let Some(index) = this.uploads.iter().position(|u| u.placeholder == wanted) else { return };
                let upload = this.uploads.remove(index);
                let link = sent.map(|link| markdown_image(&image.file_name, &link));
                let found = this.replace_placeholder(&upload, link.as_deref().unwrap_or(""), cx);
                match (link, found) {
                    (Err(e), _) => this.error(e.to_string(), cx),
                    (Ok(_), Some(true)) => {}
                    (Ok(link), Some(false)) => {
                        let says = "The image was uploaded, but its placeholder was changed, so it was not \
                                    inserted.";
                        this.notice(ToastKind::Info, says, cx);
                        if let Some(toast) = this.toasts.last_mut() {
                            toast.detail = Some(link.into());
                        }
                    }
                    (Ok(_), None) => {
                        let says = "An image finished uploading after its tab was closed, so it was not \
                                    inserted.";
                        this.notice(ToastKind::Info, says, cx)
                    }
                }
                cx.notify();
            })
            .ok();
        });
        self.uploads.push(Upload { scope: self.scope(), tab, placeholder, _task: task });
        cx.notify();
    }

    /// Stops the uploads for a tab and takes their placeholders out.
    pub(super) fn cancel_uploads(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let scope = self.scope();
        let of_tab = |upload: &mut Upload| upload.tab == tab && upload.scope == scope;
        for upload in self.uploads.extract_if(.., of_tab).collect::<Vec<_>>() {
            self.replace_placeholder(&upload, "", cx);
            self.notice(ToastKind::Info, "Image upload cancelled. It may have reached HackMD.", cx);
        }
        cx.notify();
    }

    /// Puts `text` where the placeholder of an upload is, in the workspace and note it was put in.
    /// Returns whether it was still there, or `None` if its tab is gone.
    fn replace_placeholder(&mut self, upload: &Upload, text: &str, cx: &mut Context<Self>) -> Option<bool> {
        let desk = self.desk_mut(&upload.scope)?;
        let editor = desk.editor(desk.tabs.tab(upload.tab)?).cloned()?;
        let now = editor.read(cx).doc.text.clone();
        if !now.contains(&upload.placeholder) {
            return Some(false);
        }
        let now = now.replacen(&upload.placeholder, text, 1);
        editor.update(cx, |editor, cx| editor.set_text(&now, cx));
        self.edited(&upload.scope, upload.tab, &editor, cx);
        Some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_is_named_after_its_file() {
        assert_eq!(markdown_image("a [1].png", "attachments/a.png"), "![a [1\\].png](attachments/a.png)");
        assert_eq!(markdown_image("", "x"), "![image](x)");
        assert_eq!(image_type(Path::new("A.JPG")), Some("image/jpeg"));
        assert_eq!(image_type(Path::new("notes.md")), None);
    }
}
