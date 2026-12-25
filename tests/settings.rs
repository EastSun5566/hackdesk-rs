//! The settings dialog, and the Local Vault folders it opens in the workbench.

mod common;

use common::workbench::{close_tabs, is_dirty, notices, open_note, tabs, text};
use common::{open_workbench_with, press, redraw};
use gpui::{Focusable, HeadlessAppContext, WindowHandle};
use hackdesk_rs::preferences::{NewTabOpens, Preferences};
use hackdesk_rs::settings::{AppSettings, EditorMode, ThemeMode};
use hackdesk_rs::settings_dialog::{FontOf, Page, SettingsDialog};
use hackdesk_rs::theme::ActiveTheme;
use hackdesk_rs::workbench::Workbench;
use std::fs;
use std::path::Path;

const SETTINGS: &str = if cfg!(target_os = "macos") { "cmd-," } else { "ctrl-," };

fn folder(notes: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for note in notes {
        fs::write(dir.path().join(format!("{note}.md")), format!("# {note}\n")).unwrap();
    }
    dir
}

/// The settings as saved in `home`.
fn saved(home: &Path) -> hackdesk_rs::settings::SafeSettings {
    AppSettings::open(home).unwrap().saved().clone()
}

fn with_dialog(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Workbench>,
    f: impl FnOnce(&mut SettingsDialog, &mut gpui::Context<SettingsDialog>),
) {
    cx.update(|app| {
        let dialog = window.read(app).unwrap().settings_dialog().expect("the dialog is open").clone();
        dialog.update(app, f);
    });
    redraw(cx, window);
}

fn note_titles(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Vec<String> {
    cx.update(|app| window.read(app).unwrap().rows().into_iter().map(|r| r.label).collect())
}

fn dialog_is_open(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> bool {
    cx.update(|app| window.read(app).unwrap().settings_dialog().is_some())
}

#[test]
fn the_window_title_saves_as_it_is_typed_but_never_empty() {
    let home = tempfile::tempdir().unwrap();
    let (mut cx, window) = open_workbench_with(home.path(), None);
    press(&mut cx, window, SETTINGS);
    assert!(dialog_is_open(&mut cx, window));
    cx.update(|app| {
        window
            .update(app, |w, window, cx| {
                let field = w.settings_dialog().unwrap().read(cx).title_field().clone();
                window.focus(&field.focus_handle(cx), cx);
            })
            .unwrap()
    });
    press(&mut cx, window, "backspace backspace backspace backspace backspace backspace backspace backspace");
    assert_eq!(saved(home.path()).title, "H", "an empty title is not saved");
    assert!(notices(&mut cx, window).is_empty());
    press(&mut cx, window, "M y space N o t e s");
    assert_eq!(saved(home.path()).title, "My Notes");

    press(&mut cx, window, "escape");
    assert!(!dialog_is_open(&mut cx, window));
    let title = cx.update(|app| window.read(app).unwrap().title());
    assert_eq!(title, "My Notes");
}

#[test]
fn editor_and_theme_modes_save() {
    let home = tempfile::tempdir().unwrap();
    let (mut cx, window) = open_workbench_with(home.path(), None);
    press(&mut cx, window, SETTINGS);
    with_dialog(&mut cx, window, |d, cx| {
        d.show(Page::Editor, cx);
        d.set_editor_mode(EditorMode::Vim, cx);
    });
    with_dialog(&mut cx, window, |d, cx| {
        d.show(Page::Appearance, cx);
        d.set_theme_mode(ThemeMode::Dark, cx);
    });
    let settings = saved(home.path());
    assert_eq!(settings.editor.mode, EditorMode::Vim);
    assert_eq!(settings.appearance.theme, ThemeMode::Dark);
}

fn is_dark(cx: &mut HeadlessAppContext) -> bool {
    cx.update(|app| app.colors().dark)
}

#[test]
fn the_theme_mode_switches_the_colours() {
    let home = tempfile::tempdir().unwrap();
    let (mut cx, window) = open_workbench_with(home.path(), None);
    assert!(!is_dark(&mut cx), "System follows the OS, light here");
    press(&mut cx, window, SETTINGS);
    with_dialog(&mut cx, window, |d, cx| d.set_theme_mode(ThemeMode::Dark, cx));
    assert!(is_dark(&mut cx));
    with_dialog(&mut cx, window, |d, cx| d.set_theme_mode(ThemeMode::Light, cx));
    assert!(!is_dark(&mut cx));
    with_dialog(&mut cx, window, |d, cx| d.set_theme_mode(ThemeMode::Dark, cx));

    // The next start opens in the saved mode.
    let (mut cx, _) = open_workbench_with(home.path(), None);
    assert!(is_dark(&mut cx));
}

#[test]
fn folders_chosen_in_the_settings_open_in_the_workbench() {
    let home = tempfile::tempdir().unwrap();
    let (a, b) = (folder(&["Alpha"]), folder(&["Beta"]));
    let (mut cx, window) = open_workbench_with(home.path(), None);
    assert!(cx.update(|app| window.read(app).unwrap().root().is_none()));

    press(&mut cx, window, SETTINGS);
    let a_path = a.path().to_str().unwrap().to_owned();
    let b_path = b.path().to_str().unwrap().to_owned();
    with_dialog(&mut cx, window, |d, cx| d.choose_folder(&a_path, cx));
    assert_eq!(note_titles(&mut cx, window), ["Alpha"]);
    with_dialog(&mut cx, window, |d, cx| d.choose_folder(&b_path, cx));
    assert_eq!(note_titles(&mut cx, window), ["Beta"]);

    let vaults = saved(home.path()).local_vault;
    assert_eq!(vaults.vaults.len(), 2);
    let a_id = vaults.vaults[0].id.clone();
    with_dialog(&mut cx, window, |d, cx| d.open_vault(&a_id, cx));
    assert_eq!(note_titles(&mut cx, window), ["Alpha"]);
    // Forgetting the open folder opens the one left.
    with_dialog(&mut cx, window, |d, cx| d.forget_vault(&a_id, cx));
    assert_eq!(note_titles(&mut cx, window), ["Beta"]);
    assert_eq!(saved(home.path()).local_vault.vaults.len(), 1);
}

#[test]
fn each_folder_keeps_its_tabs_and_unsaved_text() {
    let home = tempfile::tempdir().unwrap();
    let (a, b) = (folder(&["Alpha"]), folder(&["Beta"]));
    let (mut cx, window) = open_workbench_with(home.path(), None);
    press(&mut cx, window, SETTINGS);
    let a_path = a.path().to_str().unwrap().to_owned();
    let b_path = b.path().to_str().unwrap().to_owned();
    with_dialog(&mut cx, window, |d, cx| d.choose_folder(&a_path, cx));
    press(&mut cx, window, "escape");
    close_tabs(&mut cx, window);
    open_note(&mut cx, window, "Alpha");
    press(&mut cx, window, "x");

    press(&mut cx, window, SETTINGS);
    with_dialog(&mut cx, window, |d, cx| d.choose_folder(&b_path, cx));
    assert_eq!(note_titles(&mut cx, window), ["Beta"]);
    assert_eq!(tabs(&mut cx, window), ["Beta"], "a folder opens with its first note");
    assert_eq!(
        fs::read_to_string(a.path().join("Alpha.md")).unwrap(),
        "# Alpha\n",
        "nothing saved by itself"
    );

    let a_id = saved(home.path()).local_vault.vaults[0].id.clone();
    with_dialog(&mut cx, window, |d, cx| d.open_vault(&a_id, cx));
    assert_eq!(tabs(&mut cx, window), ["Alpha"]);
    assert_eq!(text(&mut cx, window), "x# Alpha\n");
    assert!(is_dirty(&mut cx, window));
}

#[test]
fn a_folder_given_at_start_is_not_added_to_the_settings() {
    let home = tempfile::tempdir().unwrap();
    let a = folder(&["Alpha"]);
    let (mut cx, window) = open_workbench_with(home.path(), Some(a.path()));
    assert_eq!(note_titles(&mut cx, window), ["Alpha"]);
    assert_eq!(tabs(&mut cx, window), ["Alpha"]);
    press(&mut cx, window, SETTINGS);
    with_dialog(&mut cx, window, |d, cx| d.show(Page::Vault, cx));
    assert!(saved(home.path()).local_vault.vaults.is_empty());

    // A folder chosen in the settings replaces it.
    let b = folder(&["Beta"]);
    let b_path = b.path().to_str().unwrap().to_owned();
    with_dialog(&mut cx, window, |d, cx| d.choose_folder(&b_path, cx));
    assert_eq!(note_titles(&mut cx, window), ["Beta"]);
}

/// Reads something from the open dialog.
fn read<T>(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Workbench>,
    f: impl FnOnce(&SettingsDialog) -> T,
) -> T {
    cx.update(|app| f(window.read(app).unwrap().settings_dialog().expect("the dialog is open").read(app)))
}

fn asked(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> bool {
    cx.update(|app| window.read(app).unwrap().dialog().is_some())
}

#[test]
fn search_finds_a_setting_and_enter_goes_to_its_page() {
    let home = tempfile::tempdir().unwrap();
    let (mut cx, window) = open_workbench_with(home.path(), None);
    press(&mut cx, window, SETTINGS);
    // The search box has the keyboard from the start.
    press(&mut cx, window, "i n d e n t");
    let found = read(&mut cx, window, |d| d.found().to_vec());
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].page, found[0].label.as_str()), (Page::Appearance, "Indent guides"));
    press(&mut cx, window, "enter");
    assert_eq!(read(&mut cx, window, |d| d.page), Page::Appearance);
    assert!(read(&mut cx, window, |d| d.found().is_empty()), "the search is over");

    press(&mut cx, window, "z z z");
    assert!(read(&mut cx, window, |d| d.found().is_empty()));
    press(&mut cx, window, "escape");
    assert!(dialog_is_open(&mut cx, window), "Escape clears the search first");
    press(&mut cx, window, "escape");
    assert!(!dialog_is_open(&mut cx, window));
}

#[test]
fn search_finds_the_keys_of_a_command() {
    let home = tempfile::tempdir().unwrap();
    let (mut cx, window) = open_workbench_with(home.path(), None);
    press(&mut cx, window, SETTINGS);
    press(&mut cx, window, "s e t space s h o r t c u t space s a v e");
    let found = read(&mut cx, window, |d| d.found().to_vec());
    assert_eq!(found[0].label, "Set shortcut for Save Note");
    assert_eq!(found[0].page, Page::Shortcuts);
}

#[test]
fn a_recorded_shortcut_saves_and_works() {
    let home = tempfile::tempdir().unwrap();
    let (mut cx, window) = open_workbench_with(home.path(), None);
    let record = |cx: &mut HeadlessAppContext, id, keys| {
        with_dialog(cx, window, |d, cx| d.record_shortcut(id, cx));
        press(cx, window, keys);
        saved(home.path()).shortcuts.get(id).cloned()
    };
    press(&mut cx, window, SETTINGS);
    with_dialog(&mut cx, window, |d, cx| d.show(Page::Shortcuts, cx));

    let (keys, written) = if cfg!(target_os = "macos") {
        ("cmd-shift-y", "mod+shift+y")
    } else {
        ("ctrl-shift-y", "mod+shift+y")
    };
    assert_eq!(record(&mut cx, "new-tab", keys).as_deref(), Some(written));
    assert_eq!(record(&mut cx, "save-note", keys), None, "taken by another command");
    let problem = read(&mut cx, window, |d| d.shortcut_problem().unwrap().to_owned());
    assert!(problem.contains("is already assigned to New Tab"), "{problem}");
    assert_eq!(record(&mut cx, "save-note", "x"), None);
    let problem = read(&mut cx, window, |d| d.shortcut_problem().unwrap().to_owned());
    assert_eq!(problem, "Use a shortcut with a modifier key.");
    // Escape stops recording and leaves the dialog open.
    press(&mut cx, window, "escape");
    assert!(dialog_is_open(&mut cx, window));
    assert_eq!(record(&mut cx, "save-note", "backspace").as_deref(), Some("none"));

    press(&mut cx, window, "escape");
    assert!(!dialog_is_open(&mut cx, window));
    let before = tabs(&mut cx, window).len();
    press(&mut cx, window, keys);
    assert_eq!(tabs(&mut cx, window).len(), before + 1, "the new keys open a tab");
}

#[test]
fn choices_kept_on_this_computer_save_and_apply() {
    let home = tempfile::tempdir().unwrap();
    let notes = folder(&["Alpha"]);
    let (mut cx, window) = open_workbench_with(home.path(), Some(notes.path()));
    press(&mut cx, window, SETTINGS);
    with_dialog(&mut cx, window, |d, cx| {
        d.prefer(|p| p.new_tab_opens = NewTabOpens::Duplicate, cx);
        d.prefer(|p| p.leader_space = false, cx);
    });
    let kept = Preferences::load(home.path());
    assert_eq!(kept.new_tab_opens, NewTabOpens::Duplicate);
    assert!(!kept.leader_space);
    press(&mut cx, window, "escape");
    press(&mut cx, window, if cfg!(target_os = "macos") { "cmd-t" } else { "ctrl-t" });
    assert_eq!(tabs(&mut cx, window), ["Alpha", "Alpha"]);
}

#[test]
fn a_reset_asks_first_and_keeps_the_other_pages() {
    let home = tempfile::tempdir().unwrap();
    let notes = folder(&["Alpha"]);
    let (mut cx, window) = open_workbench_with(home.path(), None);
    press(&mut cx, window, SETTINGS);
    let path = notes.path().to_str().unwrap().to_owned();
    with_dialog(&mut cx, window, |d, cx| {
        d.choose_folder(&path, cx);
        d.set_editor_mode(EditorMode::Vim, cx);
    });
    with_dialog(&mut cx, window, |d, cx| {
        d.set_theme_mode(ThemeMode::Dark, cx);
        d.prefer(|p| p.new_tab_opens = NewTabOpens::Duplicate, cx);
        d.ask_reset(Some(Page::Editor), cx);
    });
    assert!(asked(&mut cx, window));
    press(&mut cx, window, "escape");
    assert_eq!(saved(home.path()).editor.mode, EditorMode::Vim, "not without a yes");
    assert!(dialog_is_open(&mut cx, window), "back in the settings");

    with_dialog(&mut cx, window, |d, cx| d.ask_reset(Some(Page::Editor), cx));
    press(&mut cx, window, "tab enter");
    assert_eq!(saved(home.path()).editor.mode, EditorMode::Standard);
    assert_eq!(Preferences::load(home.path()).new_tab_opens, NewTabOpens::Empty);
    assert_eq!(saved(home.path()).appearance.theme, ThemeMode::Dark);

    with_dialog(&mut cx, window, |d, cx| d.ask_reset(None, cx));
    press(&mut cx, window, "tab enter");
    let settings = saved(home.path());
    assert_eq!(settings.appearance.theme, ThemeMode::System);
    assert_eq!(settings.local_vault.vaults.len(), 1, "folders stay");
}

#[test]
fn font_sizes_stay_within_their_limits() {
    let home = tempfile::tempdir().unwrap();
    let (mut cx, window) = open_workbench_with(home.path(), None);
    press(&mut cx, window, SETTINGS);
    with_dialog(&mut cx, window, |d, cx| d.show(Page::Appearance, cx));
    for _ in 0..6 {
        with_dialog(&mut cx, window, |d, cx| d.step_font_size(FontOf::Ui, 1, cx));
    }
    assert_eq!(saved(home.path()).appearance.typography.ui_font_size, 18);
    with_dialog(&mut cx, window, |d, cx| d.step_font_size(FontOf::Editor, -1, cx));
    assert_eq!(saved(home.path()).appearance.typography.editor_font_size, 14);
}

#[test]
fn tab_walks_through_the_dialog_and_stays_in_it() {
    let home = tempfile::tempdir().unwrap();
    let (mut cx, window) = open_workbench_with(home.path(), None);
    press(&mut cx, window, SETTINGS);
    // From the search box to the pages, where Down shows the next one.
    press(&mut cx, window, "tab down");
    assert_eq!(read(&mut cx, window, |d| d.page), Page::Editor);
    press(&mut cx, window, "shift-tab a");
    assert!(!read(&mut cx, window, |d| d.found().is_empty()), "back in the search box");
    // Around once more: no other part of the window takes the keyboard.
    for _ in 0..40 {
        press(&mut cx, window, "tab");
    }
    press(&mut cx, window, "escape escape");
    assert!(!dialog_is_open(&mut cx, window));
}
