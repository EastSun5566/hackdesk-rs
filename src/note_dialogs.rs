//! The dialogs of a HackMD note: who can read it and its links ([`ShareDialog`]), its tags, folder and
//! description ([`NoteSettings`]), and its saved versions ([`VersionsDialog`]). [`CompareDialog`] is for
//! any note that changed where it is kept, and [`TemplatePicker`] starts a new one. [`AiComparison`] shows
//! what an answer of AI changes, and [`CommandDialog`] is the form of a saved AI command.
//!
//! The first two only collect changes. [`NoteDialogEvent`] asks the workbench to save them, which then
//! calls `saved`; the dialog stays open and says so. The versions are read and named by their dialog.

mod ai;
mod compare;
mod save_version;
mod settings;
mod share;
mod templates;
mod versions;

pub use ai::{AiComparison, CommandDialog, CommandForm};
pub use compare::{CompareDialog, ReadSource};
pub use settings::NoteSettings;
pub use share::ShareDialog;
pub use templates::TemplatePicker;
pub use versions::VersionsDialog;

use crate::assets::Icon;
use crate::dialog::{CloseDialog, tab_inside};
use crate::hackmd::UpdateNote;
use crate::settings::AiCommand;
use crate::settings_dialog::{caption, label};
use crate::theme::ActiveTheme;
use crate::ui::{self, ButtonKind};
use gpui::{
    AnyElement, App, Context, Div, EventEmitter, FocusHandle, FontWeight, Hsla, IntoElement, SharedString,
    Stateful, div, prelude::*, px,
};

#[derive(Clone, Debug, PartialEq)]
pub enum NoteDialogEvent {
    Close,
    /// Change the note on HackMD.
    Save(UpdateNote),
    /// Say that something was done.
    Done(SharedString),
    Info(&'static str),
    /// Close, and open the version history.
    OpenVersions,
    /// Put the text of the version `title` in the note's editor.
    Restore {
        title: String,
        content: String,
    },
    /// Open a new note with the text of a version.
    OpenDraft {
        title: String,
        content: String,
    },
    /// Start a new note from the template with this id.
    UseTemplate(String),
    /// Save a command of AI, new or changed.
    SaveCommand(AiCommand),
}

/// A note's title, as a dialog names it.
fn shown_title(title: &str) -> &str {
    match title.trim() {
        "" => "Untitled",
        title => title,
    }
}

/// The surface of a dialog with its title, a line `about` the note, and a close button.
fn frame<T: EventEmitter<NoteDialogEvent> + 'static>(
    icon: Icon,
    title: &'static str,
    about: String,
    width: f32,
    focus: &FocusHandle,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let colors = cx.colors().clone();
    let heading = heading(icon, title, colors.text_subtle, cx);
    let about = ui::subtle(about, cx).truncate().text_size(cx.theme().xs()).line_height(px(16.));
    let heading = div().pr(px(32.)).mb(px(16.)).flex().flex_col().gap(px(6.)).child(heading).child(about);
    surface(focus, cx).w(px(width)).p(px(20.)).child(heading).child(close_button(cx))
}

/// A dialog's title, after an icon in `color`.
fn heading(icon: Icon, title: &'static str, color: Hsla, cx: &App) -> Div {
    let icon = ui::icon(icon, 16, color);
    title_line(cx).flex().items_center().gap(px(8.)).child(icon).child(title)
}

/// The line that holds a dialog's title.
fn title_line(cx: &App) -> Div {
    div()
        .text_size(cx.theme().lg())
        .line_height(px(24.))
        .font_weight(FontWeight::BOLD)
        .text_color(cx.colors().text_emphasize)
}

/// The surface of a dialog, with its keys.
fn surface<T: EventEmitter<NoteDialogEvent> + 'static>(
    focus: &FocusHandle,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    ui::panel("note-dialog", cx)
        .key_context("Dialog")
        .track_focus(focus)
        .on_action(cx.listener(|_, _: &CloseDialog, _, cx| cx.emit(NoteDialogEvent::Close)))
        .map(|panel| tab_inside(panel, focus))
        .relative()
        .flex()
        .flex_col()
        .line_height(px(20.))
}

/// The button in the dialog's corner.
fn close_button<T: EventEmitter<NoteDialogEvent> + 'static>(cx: &mut Context<T>) -> Stateful<Div> {
    ui::icon_button("close-note-dialog", Icon::X, 24., 16, true, cx)
        .absolute()
        .top(px(16.))
        .right(px(16.))
        .tab_index(0)
        .focus_visible(ui::ringed(cx))
        .on_click(cx.listener(|_, _, _, cx| cx.emit(NoteDialogEvent::Close)))
}

/// The buttons at the bottom, beside what the dialog has to say about its changes.
fn footer<T: EventEmitter<NoteDialogEvent> + 'static>(
    status: &'static str,
    cancel: &'static str,
    save: &'static str,
    can_save: bool,
    saving: bool,
    submit: impl Fn(&mut T, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Div {
    let cancel = ui::dialog_button("cancel", None, cancel, ButtonKind::Default, cx)
        .tab_index(0)
        .on_click(cx.listener(|_, _, _, cx| cx.emit(NoteDialogEvent::Close)));
    let kind = ButtonKind::Primary.when(can_save);
    let save = match saving {
        true => ui::dialog_button("save", None, "", kind, cx)
            .child(ui::spinner("saving", 16, cx.colors().primary_solid_foreground))
            .child("Saving…"),
        false => ui::dialog_button("save", Some(Icon::Save), save, kind, cx),
    };
    let save =
        save.when(can_save, |b| b.tab_index(0).on_click(cx.listener(move |this, _, _, cx| submit(this, cx))));
    let status = ui::subtle(status, cx).text_size(cx.theme().xs()).line_height(px(16.));
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .child(status)
        .child(div().flex().flex_none().gap(px(8.)).child(cancel).child(save))
}

/// A row of a form: its name, with a line about it below, beside its control.
fn row(name: &'static str, about: Option<&'static str>, control: impl IntoElement, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(16.))
        .child(label(name, about.map(SharedString::from), cx).w(px(144.)).flex_none())
        .child(div().flex_1().min_w_0().child(control))
}

/// A [`row`] with a high control: its name starts `down` pixels from the top.
fn top_row(down: f32, name: &'static str, about: &'static str, control: impl IntoElement, cx: &App) -> Div {
    let label = label(name, Some(about.into()), cx).w(px(144.)).flex_none().pt(px(down));
    div().flex().items_start().gap(px(16.)).child(label).child(div().flex_1().min_w_0().child(control))
}

/// Something about the note that cannot be changed here.
fn fact(name: &'static str, value: impl IntoElement, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .child(ui::subtle(name, cx).flex_none())
        .child(value)
}

fn small(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let color = cx.colors().text_default;
    caption(text, cx).line_height(px(16.)).min_w_0().truncate().text_color(color).into_any_element()
}
