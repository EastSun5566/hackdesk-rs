//! The dialogs of AI: the note before and after an answer, and the form of a saved command.

use super::{NoteDialogEvent, close_button, surface, title_line};
use crate::comparison::{Comparison, Copied, Input};
use crate::dialog::Confirm;
use crate::editor::{AiResult, Editor};
use crate::settings::{AiCommand, AiDelivery, MAX_AI_COMMAND_NAME, MAX_AI_COMMAND_PROMPT};
use crate::settings_dialog::{field, text_area};
use crate::text_field::{TextField, keep_within};
use crate::theme::{ActiveTheme, Theme};
use crate::ui::{self, ButtonKind};
use gpui::{
    App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, Render,
    SharedString, Subscription, Window, div, prelude::*, px,
};

/// The line under the title of an AI dialog.
fn about(text: impl Into<SharedString>, cx: &App) -> Div {
    ui::subtle(text, cx).mt(px(6.)).mb(px(16.)).flex_none()
}

pub struct AiComparison {
    focus_handle: FocusHandle,
    editor: Entity<Editor>,
    result: AiResult,
    comparison: Entity<Comparison>,
    _events: [Subscription; 2],
}

impl EventEmitter<NoteDialogEvent> for AiComparison {}

impl AiComparison {
    /// Compares the note in `editor` with what it would be with `result`.
    pub fn new(editor: Entity<Editor>, result: AiResult, cx: &mut Context<Self>) -> Self {
        let texts = Input::Texts { before: result.before.clone(), after: result.after.clone() };
        let comparison = cx.new(|_| Comparison::new(texts, "Before", "After AI"));
        let events = [
            cx.subscribe(&comparison, |_, _, _: &Copied, cx| {
                cx.emit(NoteDialogEvent::Done("Copied original text.".into()))
            }),
            // Once the note changes, this is not what it would be any more.
            cx.observe(&editor, |this, editor, cx| {
                if editor.read(cx).ai_result().as_ref() != Some(&this.result) {
                    cx.emit(NoteDialogEvent::Close);
                }
            }),
        ];
        Self { focus_handle: cx.focus_handle(), editor, result, comparison, _events: events }
    }

    pub fn result(&self) -> &AiResult {
        &self.result
    }
}

impl Focusable for AiComparison {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AiComparison {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen = window.viewport_size();
        let width = 1200_f32.min(f32::from(screen.width) - 48.);
        self.comparison.update(cx, |comparison, _| comparison.set_width(width - 50.));
        let accept = match self.result.delivery {
            AiDelivery::Replace => "Replace",
            AiDelivery::InsertBelow => "Insert",
        };
        let back = ui::dialog_button("back", None, "Back", ButtonKind::Default, cx)
            .tab_index(0)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(NoteDialogEvent::Close)));
        let accept =
            ui::dialog_button("accept", None, accept, ButtonKind::Default, cx).tab_index(0).on_click(
                cx.listener(|this, _, window, cx| this.editor.update(cx, |e, cx| e.accept_ai(window, cx))),
            );
        let comparison = div().p(px(4.)).child(self.comparison.clone());
        surface(&self.focus_handle, cx)
            .w(px(width))
            .max_h(screen.height - px(64.))
            .p(px(20.))
            .child(title_line(cx).pr(px(32.)).child("Compare AI changes"))
            .child(about("Your draft is unchanged.", cx))
            .child(div().id("comparison").min_h_0().overflow_y_scroll().child(comparison))
            .child(div().flex().flex_none().justify_end().gap(px(8.)).mt(px(16.)).child(back).child(accept))
            .child(close_button(cx))
    }
}

/// What a command's form is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandForm {
    /// Keeps a request that was typed in the menu.
    Save,
    New,
    Edit,
}

impl CommandForm {
    fn words(self) -> (&'static str, &'static str, &'static str) {
        let scope = "Uses the selection, or the whole note if nothing is selected.";
        match self {
            Self::Save => ("Save as AI command", "Saved commands appear at the top of the ⌘K menu.", "Save"),
            Self::New => ("New AI command", scope, "Create"),
            Self::Edit => ("Edit AI command", scope, "Save"),
        }
    }
}

/// The name, prompt and place of a saved command.
pub struct CommandDialog {
    /// Of the whole dialog.
    surface: FocusHandle,
    form: CommandForm,
    id: String,
    name: Entity<TextField>,
    prompt: Entity<TextField>,
    delivery: AiDelivery,
    /// Why it was not saved.
    error: Option<SharedString>,
    _changes: [Subscription; 2],
}

impl EventEmitter<NoteDialogEvent> for CommandDialog {}

impl CommandDialog {
    pub fn new(form: CommandForm, command: AiCommand, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| TextField::new(command.name, "Meeting notes…", cx).form_field());
        let hint = "Turn this into meeting notes with decisions and action items…";
        let prompt = cx.new(|cx| TextField::new(command.prompt, hint, cx).form_field().multiline());
        let changes =
            [keep_within(&name, MAX_AI_COMMAND_NAME, cx), keep_within(&prompt, MAX_AI_COMMAND_PROMPT, cx)];
        let (id, delivery) = (command.id, command.delivery);
        let surface = cx.focus_handle();
        Self { surface, form, id, name, prompt, delivery, error: None, _changes: changes }
    }

    /// For a request that was typed: its words are its name until the user gives it one.
    pub fn save(prompt: &str, delivery: AiDelivery, cx: &mut Context<Self>) -> Self {
        let name = prompt.chars().take(MAX_AI_COMMAND_NAME).collect();
        Self::new(CommandForm::Save, AiCommand { name, prompt: prompt.into(), ..Self::blank(delivery) }, cx)
    }

    /// A command without words yet.
    pub fn blank(delivery: AiDelivery) -> AiCommand {
        let id = uuid::Uuid::new_v4().to_string();
        AiCommand { id, name: String::new(), prompt: String::new(), delivery }
    }

    pub fn failed(&mut self, error: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.error = Some(error.into());
        cx.notify();
    }

    /// What was filled in, once there is a name and a prompt.
    fn command(&self, cx: &App) -> Option<AiCommand> {
        let text = |field: &Entity<TextField>| field.read(cx).text().trim().to_owned();
        let (name, prompt) = (text(&self.name), text(&self.prompt));
        let filled = !name.is_empty() && !prompt.is_empty();
        filled.then(|| AiCommand { id: self.id.clone(), name, prompt, delivery: self.delivery })
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if let Some(command) = self.command(cx) {
            self.error = None;
            cx.emit(NoteDialogEvent::SaveCommand(command));
        }
    }

    fn render_delivery(
        &self,
        delivery: AiDelivery,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = cx.colors();
        let checked = self.delivery == delivery;
        let (border, ground) = match checked {
            true => (colors.primary_default, colors.primary_soft.opacity(0.4)),
            false => (colors.border_default, colors.background_default),
        };
        div()
            .id(label)
            .tab_index(0)
            .focus_visible(ui::ringed(cx))
            .flex()
            .flex_1()
            .items_center()
            .gap(px(12.))
            .h(px(42.))
            .px(px(12.))
            .rounded(px(Theme::RADIUS))
            .border_1()
            .border_color(border)
            .bg(ground)
            .child(ui::radio_dot(checked, cx))
            .child(div().font_weight(FontWeight::MEDIUM).child(label))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.delivery = delivery;
                cx.notify();
            }))
    }
}

impl Focusable for CommandDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl Render for CommandDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, says, save) = self.form.words();
        let labelled = |label: &'static str, control: Div| {
            let label = div().font_weight(FontWeight::SEMIBOLD).child(label);
            div().flex().flex_col().gap(px(6.)).mb(px(20.)).child(label).child(control)
        };
        let name = labelled("Name", field(&self.name, None, window, cx));
        let prompt = labelled("Prompt", text_area(&self.prompt, 118., window, cx));
        let replace = self.render_delivery(AiDelivery::Replace, "Replace the selection", cx);
        let below = self.render_delivery(AiDelivery::InsertBelow, "Add below", cx);
        let result = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .mb(px(20.))
            .child(div().font_weight(FontWeight::MEDIUM).child("Result"))
            .child(div().flex().gap(px(8.)).child(replace).child(below));
        let error = self
            .error
            .clone()
            .map(|error| div().mb(px(20.)).text_color(cx.colors().destructive_default).child(error));
        let can_save = self.command(cx).is_some();
        let cancel = ui::dialog_button("cancel", None, "Cancel", ButtonKind::Default, cx)
            .tab_index(0)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(NoteDialogEvent::Close)));
        let save = ui::dialog_button("save", None, save, ButtonKind::Primary.when(can_save), cx)
            .when(can_save, |b| b.tab_index(0).on_click(cx.listener(|this, _, _, cx| this.submit(cx))));
        surface(&self.surface, cx)
            .w(px(512.))
            .p(px(20.))
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.submit(cx)))
            .child(title_line(cx).pr(px(32.)).child(title))
            .child(about(says, cx))
            .child(name)
            .child(prompt)
            .child(result)
            .children(error)
            .child(div().flex().justify_end().gap(px(8.)).child(cancel).child(save))
            .child(close_button(cx))
    }
}
