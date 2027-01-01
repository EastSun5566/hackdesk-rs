//! AI in the workbench: the command that opens its menu, and the dialogs about an answer.

use super::{NoteDialog, ToastKind, Workbench};
use crate::ai::{Ai, Assistant};
use crate::dialog::Dialog;
use crate::editor::AiEvent;
use crate::note_dialogs::{AiComparison, CommandDialog, CommandForm};
use crate::settings::{AiCommand, MAX_AI_COMMANDS, Update};
use crate::settings_dialog::{AiQuestion, SettingsDialog};
use gpui::{Context, Entity, Window, prelude::*};
use std::sync::Arc;

impl Workbench {
    pub fn ai(&self) -> &Entity<Ai> {
        &self.ai
    }

    /// Asks `assistant` instead of the tools on this computer, for tests.
    pub fn set_assistant(&mut self, assistant: Arc<dyn Assistant>, cx: &mut Context<Self>) {
        self.ai.update(cx, |ai, _| ai.use_service(assistant));
    }

    /// Opens the AI menu for the selection of the open note, or for all of it.
    pub(super) fn ask_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_view(window, cx);
        let Some(editor) = self.active_editor().cloned() else { return };
        if !editor.update(cx, |editor, cx| editor.open_ai(window, cx)) {
            self.error("Turn on an AI provider in Settings › AI to use AI in the editor.", cx);
        }
    }

    /// Does what an answer asked for since the last frame.
    pub(super) fn show_wanted_from_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((editor, event)) = self.wanted_from_ai.take() else { return };
        match event {
            AiEvent::Copied => self.notice(ToastKind::Success, "Copied AI result.", cx),
            AiEvent::Compare => {
                let Some(result) = editor.read(cx).ai_result() else { return };
                let dialog = cx.new(|cx| AiComparison::new(editor, result, cx));
                let shown = NoteDialog::AiComparison(dialog.clone());
                self.open_note_dialog(String::new(), shown, &dialog, window, cx);
            }
            AiEvent::SaveCommand { prompt, delivery } => {
                let command = CommandDialog::typed(&prompt, delivery);
                self.open_command_form(CommandForm::Save, command, window, cx);
            }
        }
    }

    /// Asks a question of Settings › AI.
    pub(super) fn ask_about_ai(
        &mut self,
        question: &AiQuestion,
        settings: Entity<SettingsDialog>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, detail, action) = question.words();
        let dialog = cx.new(|cx| {
            let dialog = Dialog::confirm(title, detail, action, cx);
            if matches!(question, AiQuestion::TurnOn(_)) { dialog.harmless() } else { dialog }
        });
        let question = question.clone();
        let agreed = move |_: &mut Self, _, _: &mut Window, cx: &mut Context<Self>| {
            settings.update(cx, |settings, cx| settings.agree(&question, cx));
        };
        self.open_dialog(dialog, agreed, window, cx);
    }

    /// Shows the form of a command.
    pub(super) fn open_command_form(
        &mut self,
        form: CommandForm,
        command: AiCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = cx.new(|cx| CommandDialog::new(form, command, cx));
        self.open_note_dialog(String::new(), NoteDialog::AiCommand(dialog.clone()), &dialog, window, cx);
    }

    /// Keeps what was filled in in the form of a command.
    pub(super) fn save_ai_command(
        &mut self,
        command: &AiCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(NoteDialog::AiCommand(dialog)) = self.note_dialog().cloned() else { return };
        let mut settings = self.ai.read(cx).settings().clone();
        let commands = &mut settings.custom_commands;
        match commands.iter().position(|known| known.id == command.id) {
            Some(known) => commands[known] = command.clone(),
            None if commands.len() < MAX_AI_COMMANDS => commands.push(command.clone()),
            None => {
                let says = format!(
                    "You can save up to {MAX_AI_COMMANDS} AI commands. Delete one in Settings › AI first."
                );
                return dialog.update(cx, |dialog, cx| dialog.failed(says, cx));
            }
        }
        if self.save_settings(Update { ai: Some(settings), ..Default::default() }, cx).is_some() {
            self.close_note_dialog(window, cx);
            // The settings show it.
            if self.settings_dialog().is_none() {
                let says = format!("Saved \"{}\" to your AI commands.", command.name);
                self.notice(ToastKind::Success, says, cx);
            }
        }
    }
}
