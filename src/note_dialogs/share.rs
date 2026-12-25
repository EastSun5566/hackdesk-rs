//! Who can read and change a note, its address, and links to copy.

use super::{NoteDialogEvent, footer, frame, row, shown_title};
use crate::assets::Icon;
use crate::dialog::Confirm;
use crate::hackmd::{Note, Permission, UpdateNote};
use crate::settings_dialog::{Section, caption, segments};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{ActiveTheme, Theme};
use crate::ui::{self, ButtonKind};
use gpui::{
    App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Subscription, Task, Window, div, prelude::*, px,
};
use std::time::Duration;

const READ: [(Permission, &str, Icon); 3] = [
    (Permission::Owner, "Private", Icon::Lock),
    (Permission::SignedIn, "Signed in", Icon::Users),
    (Permission::Guest, "Public", Icon::Globe),
];
const WRITE: [(Permission, &str, Icon); 3] = [
    (Permission::Owner, "Owner", Icon::Lock),
    (Permission::SignedIn, "Signed in", Icon::Users),
    (Permission::Guest, "Everyone", Icon::Globe),
];
/// How long a button says that it copied.
const COPIED_FOR: Duration = Duration::from_millis(1500);

pub struct ShareDialog {
    focus_handle: FocusHandle,
    note: Note,
    /// The team whose note it is.
    team: Option<String>,
    read: Permission,
    write: Permission,
    permalink: Entity<TextField>,
    saving: bool,
    /// The button pressed last, until it stops saying so.
    copied: Option<(&'static str, Task<()>)>,
    _changes: Subscription,
}

impl EventEmitter<NoteDialogEvent> for ShareDialog {}

impl ShareDialog {
    pub fn new(note: Note, team: Option<String>, cx: &mut Context<Self>) -> Self {
        let permalink = note.permalink.clone().unwrap_or_default();
        let permalink = cx.new(|cx| TextField::new(permalink, "custom-slug", cx).form_field());
        let _changes = cx.subscribe(&permalink, |_, _, TextFieldEvent::Changed, cx| cx.notify());
        Self {
            focus_handle: cx.focus_handle(),
            read: note.read_permission,
            write: note.write_permission,
            note,
            team,
            permalink,
            saving: false,
            copied: None,
            _changes,
        }
    }

    /// What differs from the note, if anything.
    pub fn changes(&self, cx: &App) -> Option<UpdateNote> {
        let permalink = self.permalink.read(cx).text().trim();
        let saved = self.note.permalink.as_deref().unwrap_or_default().trim();
        let changes = UpdateNote {
            read_permission: (self.read != self.note.read_permission).then_some(self.read),
            write_permission: (self.write != self.note.write_permission).then_some(self.write),
            permalink: (permalink != saved).then(|| permalink.to_owned()),
            ..Default::default()
        };
        (changes != UpdateNote::default()).then_some(changes)
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if let Some(changes) = self.changes(cx).filter(|_| !self.saving) {
            self.saving = true;
            cx.emit(NoteDialogEvent::Save(changes));
            cx.notify();
        }
    }

    /// The changes were saved as `note`, or could not be.
    pub fn saved(&mut self, note: Option<Note>, cx: &mut Context<Self>) {
        self.saving = false;
        self.note = note.unwrap_or_else(|| self.note.clone());
        cx.notify();
    }

    fn copy(&mut self, id: &'static str, text: String, says: &'static str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let reset = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            })
            .ok();
        });
        self.copied = Some((id, reset));
        cx.emit(NoteDialogEvent::Done(says.into()));
        cx.notify();
    }

    /// A link in a box that cannot be typed in, with a button to copy it.
    fn render_link(
        &self,
        id: &'static str,
        link: String,
        says: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let copied = self.copied.as_ref().is_some_and(|(copied, _)| *copied == id);
        let shown = div()
            .flex_1()
            .min_w_0()
            .h(px(32.))
            .px(px(12.))
            .flex()
            .items_center()
            .border_1()
            .border_color(colors.border_default)
            .rounded(px(Theme::RADIUS_SMALL))
            .bg(colors.background_muted)
            .child(caption(link.clone(), cx).min_w_0().truncate());
        let button = match copied {
            true => ui::button(id, "", ButtonKind::Default, cx)
                .child(ui::icon(Icon::Check, 14, colors.success_default))
                .child("Copied"),
            false => ui::button_with_icon(id, Icon::Copy, "Copy", ButtonKind::Default, cx),
        };
        let button = button
            .tab_index(0)
            .on_click(cx.listener(move |this, _, _, cx| this.copy(id, link.clone(), says, cx)));
        div().flex().gap(px(8.)).child(shown).child(button)
    }

    fn render_permalink(&self, window: &Window, cx: &App) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let owner = self.team.as_ref().or(self.note.user_path.as_ref()).filter(|owner| !owner.is_empty());
        let prefix = owner.map_or("hackmd.io/".into(), |owner| format!("hackmd.io/@{owner}/"));
        let focused = self.permalink.focus_handle(cx).is_focused(window);
        div()
            .flex()
            .items_center()
            .h(px(32.))
            .pl(px(10.))
            .pr(px(8.))
            .border_1()
            .border_color(if focused { colors.focus_ring } else { colors.border_default })
            .rounded(px(Theme::RADIUS_SMALL))
            .bg(colors.background_default)
            .child(caption(prefix, cx).flex_none())
            .child(div().flex_1().min_w_0().child(self.permalink.clone()))
    }
}

impl Focusable for ShareDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ShareDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let who = match self.read {
            Permission::Owner => "Private (owner only)",
            Permission::SignedIn => "Signed-in users can read",
            Permission::Guest => "Anyone with the link can read",
        };
        let (read, write) = (cx.weak_entity(), cx.weak_entity());
        let set_read = move |permission, _: &mut Window, cx: &mut App| {
            read.update(cx, |this, cx| {
                this.read = permission;
                cx.notify();
            })
            .ok();
        };
        let set_write = move |permission, _: &mut Window, cx: &mut App| {
            write
                .update(cx, |this, cx| {
                    this.write = permission;
                    cx.notify();
                })
                .ok();
        };
        let read = segments("read-access", &READ, self.read, None, 14, set_read, window, cx);
        let write = segments("write-access", &WRITE, self.write, None, 14, set_write, window, cx);
        let access = Section::new("Access").row(row("Read access", None, read, cx)).row(row(
            "Write access",
            None,
            write,
            cx,
        ));

        let editor = self.note.edit_url();
        let open = ui::small_button(
            "open-in-hackmd",
            Some(Icon::ExternalLink),
            "Open in HackMD",
            28.,
            ButtonKind::Default,
            cx,
        )
        .tab_index(0)
        .on_click(move |_, _, cx| cx.open_url(&editor));
        let link = self.render_link("copy-link", self.note.url(), "Link copied.", cx);
        let markdown =
            self.render_link("copy-markdown", self.note.markdown_link(), "Markdown link copied.", cx);
        let links = Section::new("Links")
            .action(open)
            .row(row("Permalink", Some("Custom URL slug"), self.render_permalink(window, cx), cx))
            .row(row("HackMD link", None, link, cx))
            .row(row("Markdown link", None, markdown, cx));

        let changed = self.changes(cx).is_some();
        let status = match (self.saving, changed) {
            (true, _) => "Saving sharing settings…",
            (_, true) => "Unsaved sharing changes",
            _ => "All sharing settings saved",
        };
        let can_save = changed && !self.saving;
        let submit = |this: &mut Self, cx: &mut Context<Self>| this.submit(cx);
        let footer = footer(status, "Close", "Save Changes", can_save, self.saving, submit, cx);
        let about = format!("{} · {who}", shown_title(&self.note.title));
        frame(Icon::Share2, "Share Note", about, 560., &self.focus_handle, cx)
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.submit(cx)))
            .child(access.render(cx))
            .child(div().mt(px(20.)).child(links.render(cx)))
            .child(footer.mt(px(24.)))
    }
}
