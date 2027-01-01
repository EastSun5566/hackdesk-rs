//! AI in the editor: the menu on the selection or the whole note, the answer in the text, and what can
//! be done with it. A stand-in answers for the tools.

mod common;

use common::ai::{FakeAi, TO_DOS, until, until_answered};
use common::workbench::{close_tabs, is_dirty, notices, open_note, read, text, update};
use common::{click, open_workbench, press};
use gpui::{App, Entity, HeadlessAppContext, MouseButton, WindowHandle};
use hackdesk_rs::note_dialogs::{CommandDialog, CommandForm};
use hackdesk_rs::settings::{self, AiCommand, AiDelivery, AiProvider};
use hackdesk_rs::settings_dialog::{AiQuestion, Page, SettingsDialog, SettingsDialogEvent};
use hackdesk_rs::workbench::{NoteDialog, Workbench};
use std::fs;

const ASK: &str = if cfg!(target_os = "macos") { "cmd-k" } else { "ctrl-k" };
const UNDO: &str = if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" };
const PALETTE: &str = if cfg!(target_os = "macos") { "cmd-shift-p" } else { "ctrl-shift-p" };
const DRAFT: &str = "# Draft\n\nHelo wrold\n";

type Window = WindowHandle<Workbench>;

/// A workbench with `Draft.md` open and the keyboard in it.
fn draft(settings: &str) -> (tempfile::TempDir, HeadlessAppContext, Window, FakeAi) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Draft.md"), DRAFT).unwrap();
    fs::write(dir.path().join("Other.md"), "Other text\n").unwrap();
    fs::create_dir(dir.path().join(".hackdesk")).unwrap();
    fs::write(dir.path().join(".hackdesk/settings.json"), format!("{{{settings}}}")).unwrap();
    let (mut cx, window) = open_workbench(dir.path());
    let ai = FakeAi::in_window(&mut cx, window);
    close_tabs(&mut cx, window);
    open_note(&mut cx, window, "Draft");
    (dir, cx, window, ai)
}

/// Selects the line with the mistakes, and opens the menu on it.
fn ask_about_line(cx: &mut HeadlessAppContext, window: Window) {
    update(cx, window, |w, _, cx| {
        let start = DRAFT.find("Helo").unwrap();
        w.active_editor().unwrap().clone().update(cx, |editor, _| editor.doc.selection = start..start + 10);
    });
    press(cx, window, ASK);
}

/// The labels in the menu. `None` if it is closed.
fn menu(cx: &mut HeadlessAppContext, window: Window) -> Option<Vec<String>> {
    read(cx, window, |w, app| {
        let menu = w.active_editor()?.read(app).ai_menu()?.read(app);
        Some(menu.items.iter().map(|item| item.label.clone()).collect())
    })
}

fn selected_text(cx: &mut HeadlessAppContext, window: Window) -> String {
    read(cx, window, |w, app| {
        let editor = w.active_editor().unwrap().read(app);
        editor.doc.text[editor.doc.selection.clone()].to_owned()
    })
}

fn has_answer(w: &Workbench, app: &App) -> bool {
    w.active_editor().unwrap().read(app).has_ai_status()
}

/// Whether the note has the keyboard.
fn in_note(cx: &mut HeadlessAppContext, window: Window) -> bool {
    update(cx, window, |w, window, cx| {
        gpui::Focusable::focus_handle(w.active_editor().unwrap().read(cx), cx).is_focused(window)
    })
}

/// Clicks a button under the answer: `x` is how far in it is.
fn click_button(cx: &mut HeadlessAppContext, window: Window, x: f32) {
    let (at, height) = read(cx, window, |w, app| {
        let start = DRAFT.find("Helo").unwrap();
        w.active_editor().unwrap().read(app).caret_position(start).unwrap()
    });
    let y = f32::from(at.y + height) + 26.;
    click(cx, window, (f32::from(at.x) + x, y), MouseButton::Left, 1);
}
const COMPARE: f32 = 190.;
const SAVE_AS_COMMAND: f32 = 570.;

fn compares(cx: &mut HeadlessAppContext, window: Window) -> bool {
    read(cx, window, |w, _| matches!(w.note_dialog(), Some(NoteDialog::AiComparison(_))))
}

#[test]
fn a_selection_is_fixed_in_place_compared_accepted_and_undone() {
    let (_dir, mut cx, window, ai) = draft(&common::ai::settings(""));
    ask_about_line(&mut cx, window);
    assert_eq!(menu(&mut cx, window).unwrap()[0], "Fix spelling & grammar");
    press(&mut cx, window, "enter");
    until_answered(&mut cx, window);
    assert_eq!(text(&mut cx, window), DRAFT, "nothing changes until it is accepted");
    assert!(ai.state().asked[0].1.contains("Helo wrold"));
    assert!(ai.state().asked[0].1.contains("Draft"), "it is told the title");

    click_button(&mut cx, window, COMPARE);
    assert!(compares(&mut cx, window));
    press(&mut cx, window, "escape");
    assert!(!compares(&mut cx, window) && in_note(&mut cx, window));
    assert_eq!(selected_text(&mut cx, window), "Helo wrold");
    assert!(read(&mut cx, window, has_answer));

    click_button(&mut cx, window, COMPARE);
    press(&mut cx, window, "shift-tab shift-tab space"); // The close button, then Replace.
    assert!(!compares(&mut cx, window) && in_note(&mut cx, window));
    assert_eq!(text(&mut cx, window), "# Draft\n\nHello\n");
    assert!(!read(&mut cx, window, has_answer));
    press(&mut cx, window, UNDO);
    assert_eq!(text(&mut cx, window), DRAFT);

    // Without a selection it is still the command palette.
    press(&mut cx, window, "end");
    press(&mut cx, window, ASK);
    assert_eq!(menu(&mut cx, window), None);
    assert!(read(&mut cx, window, |w, _| w.palette().is_some()));
}

#[test]
fn a_saved_command_adds_its_answer_below() {
    let (_dir, mut cx, window, _ai) = draft(&common::ai::settings(TO_DOS));
    ask_about_line(&mut cx, window);
    assert_eq!(menu(&mut cx, window).unwrap()[0], "List the to-dos");
    press(&mut cx, window, "enter");
    until_answered(&mut cx, window);
    let result = read(&mut cx, window, |w, app| w.active_editor().unwrap().read(app).ai_result().unwrap());
    assert_eq!((result.before.as_str(), result.after.as_str()), (DRAFT, "# Draft\n\nHelo wrold\n\nHello\n"));
    press(&mut cx, window, "enter");
    assert_eq!(text(&mut cx, window), result.after);
    press(&mut cx, window, UNDO);
    assert_eq!(text(&mut cx, window), DRAFT);
    assert!(!is_dirty(&mut cx, window));
}

#[test]
fn a_typed_request_can_be_kept_as_a_command() {
    let (dir, mut cx, window, ai) = draft(&common::ai::settings(""));
    ask_about_line(&mut cx, window);
    press(&mut cx, window, "m a k e space i t space f o r m a l");
    assert!(menu(&mut cx, window).unwrap().contains(&"Ask AI: make it formal".to_owned()));
    press(&mut cx, window, "up enter");
    until_answered(&mut cx, window);
    assert!(ai.state().asked[0].1.contains("make it formal"));

    let asks = |cx: &mut HeadlessAppContext| {
        read(cx, window, |w, _| matches!(w.note_dialog(), Some(NoteDialog::AiCommand(_))))
    };
    click_button(&mut cx, window, SAVE_AS_COMMAND);
    assert!(asks(&mut cx));
    press(&mut cx, window, "escape");
    assert!(!asks(&mut cx) && in_note(&mut cx, window) && read(&mut cx, window, has_answer));
    click_button(&mut cx, window, SAVE_AS_COMMAND);
    press(&mut cx, window, "enter");
    assert!(!asks(&mut cx) && in_note(&mut cx, window));
    assert_eq!(notices(&mut cx, window), ["Saved \"make it formal\" to your AI commands."]);
    let saved = fs::read_to_string(dir.path().join(".hackdesk/settings.json")).unwrap();
    assert!(saved.contains("make it formal"), "{saved}");

    press(&mut cx, window, "escape");
    assert!(!read(&mut cx, window, has_answer));
    assert_eq!(text(&mut cx, window), DRAFT);
    ask_about_line(&mut cx, window);
    assert_eq!(menu(&mut cx, window).unwrap()[0], "make it formal");
}

#[test]
fn the_comparison_closes_when_the_file_changes() {
    let (dir, mut cx, window, _ai) = draft(&common::ai::settings(""));
    ask_about_line(&mut cx, window);
    press(&mut cx, window, "enter");
    until_answered(&mut cx, window);
    click_button(&mut cx, window, COMPARE);
    assert!(compares(&mut cx, window));
    fs::write(dir.path().join("Draft.md"), "# Draft\n\nChanged elsewhere\n").unwrap();
    update(&mut cx, window, |w, _, cx| w.rescan(cx));
    assert!(!compares(&mut cx, window));
    assert_eq!(text(&mut cx, window), "# Draft\n\nChanged elsewhere\n");
    assert!(!read(&mut cx, window, has_answer));
}

#[test]
fn escape_stops_a_request_and_an_error_says_why() {
    let (_dir, mut cx, window, ai) = draft(&common::ai::settings(""));
    ai.state().answer = None;
    ask_about_line(&mut cx, window);
    press(&mut cx, window, "enter");
    until(&mut cx, window, "the answer starts", |w, app| {
        w.active_editor().unwrap().read(app).ai_answer_text() == Some("Hel")
    });
    press(&mut cx, window, "escape");
    assert!(!read(&mut cx, window, has_answer));
    until(&mut cx, window, "the tool stops", |_, _| ai.state().cancelled == 1);

    ai.state().answer = Some(Err("You are signed out.".into()));
    ask_about_line(&mut cx, window);
    press(&mut cx, window, "enter");
    until(&mut cx, window, "it says why", |w, app| {
        w.active_editor().unwrap().read(app).ai_error() == Some("You are signed out.")
    });
    assert_eq!(text(&mut cx, window), DRAFT);
}

#[test]
fn the_menu_opens_on_the_whole_note_from_the_keyboard_the_palette_and_a_view() {
    let (_dir, mut cx, window, ai) = draft(&common::ai::settings(""));
    let checks = |cx: &mut HeadlessAppContext| {
        let all = menu(cx, window).expect("the menu is open");
        assert!(all.len() > 3, "{all:?}");
        press(cx, window, "s h o r t e r");
        assert_eq!(menu(cx, window).unwrap(), ["Make shorter", "Ask AI: shorter"]);
        press(cx, window, "escape");
        assert_eq!(menu(cx, window), None);
        assert!(in_note(cx, window));
    };
    press(&mut cx, window, PALETTE);
    press(&mut cx, window, "a s k space a i enter");
    checks(&mut cx);
    let run = |cx: &mut HeadlessAppContext, id| update(cx, window, |w, window, cx| w.run(id, window, cx));
    run(&mut cx, "hackdesk.outline.view");
    run(&mut cx, "ai-assist");
    checks(&mut cx);

    run(&mut cx, "ai-assist");
    press(&mut cx, window, "enter");
    until_answered(&mut cx, window);
    assert!(ai.state().asked[0].1.contains(DRAFT.trim_end()), "{:?}", ai.state().asked);
    press(&mut cx, window, "enter");
    assert_eq!(text(&mut cx, window).trim_end(), "Hello");
}

#[test]
fn without_a_provider_the_menu_stays_closed() {
    let (_dir, mut cx, window, _ai) = draft("");
    ask_about_line(&mut cx, window);
    assert_eq!(menu(&mut cx, window), None);
    press(&mut cx, window, "escape");
    update(&mut cx, window, |w, window, cx| w.run("ai-assist", window, cx));
    let says = "Turn on an AI provider in Settings › AI to use AI in the editor.";
    assert_eq!(notices(&mut cx, window), [says]);
}

/// Opens Settings › AI, once the providers were checked.
fn open_ai_settings(cx: &mut HeadlessAppContext, window: Window, ai: &FakeAi) -> Entity<SettingsDialog> {
    ai.state().checked.clear();
    update(cx, window, |w, window, cx| w.open_settings(Page::Ai, window, cx));
    until(cx, window, "the providers are checked", |_, _| ai.state().checked.len() == AiProvider::ALL.len());
    read(cx, window, |w, _| w.settings_dialog().unwrap().clone())
}

fn saved_ai(cx: &mut HeadlessAppContext, window: Window) -> settings::Ai {
    read(cx, window, |w, app| w.ai().read(app).settings().clone())
}

/// Confirms or cancels the question that is open.
fn answer(cx: &mut HeadlessAppContext, window: Window, yes: bool) {
    assert!(read(cx, window, |w, _| w.dialog().is_some()), "a question is open");
    press(cx, window, if yes { "tab space" } else { "space" });
}

#[test]
fn a_provider_is_turned_on_only_once_the_user_agrees() {
    let (_dir, mut cx, window, ai) = draft("");
    let settings = open_ai_settings(&mut cx, window, &ai);
    let switch = |cx: &mut HeadlessAppContext, provider, on| {
        cx.update(|app| settings.update(app, |s, cx| s.switch_ai_provider(provider, on, cx)));
        common::redraw(cx, window);
    };
    switch(&mut cx, AiProvider::Claude, true);
    answer(&mut cx, window, false);
    assert!(saved_ai(&mut cx, window).enabled().is_empty());

    ai.state().checked.clear();
    switch(&mut cx, AiProvider::Claude, true);
    answer(&mut cx, window, true);
    assert_eq!(saved_ai(&mut cx, window).enabled(), [AiProvider::Claude]);
    assert_eq!(saved_ai(&mut cx, window).default_provider, Some(AiProvider::Claude));
    until(&mut cx, window, "it is checked again", |_, _| ai.state().checked == [AiProvider::Claude]);

    // It is asked at once, and turned off without a question.
    switch(&mut cx, AiProvider::Codex, true);
    answer(&mut cx, window, true);
    switch(&mut cx, AiProvider::Claude, false);
    let saved = saved_ai(&mut cx, window);
    assert_eq!((saved.enabled(), saved.default_provider), (vec![AiProvider::Codex], Some(AiProvider::Codex)));
    press(&mut cx, window, "escape");
    ask_about_line(&mut cx, window);
    assert!(menu(&mut cx, window).is_some());
}

#[test]
fn commands_are_made_and_deleted_in_the_settings() {
    let (_dir, mut cx, window, ai) = draft(&common::ai::settings(TO_DOS));
    let settings = open_ai_settings(&mut cx, window, &ai);
    let emit = |cx: &mut HeadlessAppContext, event| {
        cx.update(|app| settings.update(app, |_, cx| cx.emit(event)));
        common::redraw(cx, window);
    };
    let names = |cx: &mut HeadlessAppContext| -> Vec<String> {
        saved_ai(cx, window).custom_commands.into_iter().map(|command| command.name).collect()
    };
    let new = SettingsDialogEvent::EditCommand(CommandForm::New, CommandDialog::blank(AiDelivery::Replace));
    emit(&mut cx, new);
    press(&mut cx, window, "N o t e s enter");
    assert_eq!(names(&mut cx), ["List the to-dos"], "it needs a prompt too");
    press(&mut cx, window, "tab T i d y space i t");
    press(&mut cx, window, "tab tab tab tab space"); // Both places, Cancel, Create.
    assert_eq!(names(&mut cx), ["List the to-dos", "Notes"]);
    assert!(notices(&mut cx, window).is_empty());

    let first = saved_ai(&mut cx, window).custom_commands.remove(0);
    let edited = AiCommand { name: "To-dos".into(), ..first.clone() };
    emit(&mut cx, SettingsDialogEvent::EditCommand(CommandForm::Edit, edited));
    press(&mut cx, window, "enter");
    assert_eq!(names(&mut cx), ["To-dos", "Notes"]);

    emit(&mut cx, SettingsDialogEvent::Ask(AiQuestion::Delete(first.id, "To-dos".into())));
    answer(&mut cx, window, true);
    assert_eq!(names(&mut cx), ["Notes"]);
}
