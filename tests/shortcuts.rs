//! The Keyboard Shortcuts dialog and half-page scrolling.
//! Ports `KeyboardShortcutsDialog.test.tsx`, except its test of a plugin's commands.

mod common;

use common::workbench::{open_note, read, text};
use common::{open_workbench_with, press, redraw};
use gpui::{HeadlessAppContext, WindowHandle};
use hackdesk_rs::settings::{AppSettings, Update};
use hackdesk_rs::settings_dialog::Page;
use hackdesk_rs::shortcuts_dialog::ShortcutsDialog;
use hackdesk_rs::workbench::Workbench;
use std::fs;

fn open(notes: usize) -> (tempfile::TempDir, HeadlessAppContext, WindowHandle<Workbench>) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("notes");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("alpha.md"), "alpha").unwrap();
    for i in 0..notes {
        fs::write(folder.join(format!("note {i}.md")), "text").unwrap();
    }
    let (cx, window) = open_workbench_with(dir.path(), Some(&folder));
    (dir, cx, window)
}

fn run(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>, id: &'static str) {
    cx.update(|app| window.update(app, |w, window, cx| w.run(id, window, cx)).unwrap());
    redraw(cx, window);
}

/// The dialog's rows, each as `label: keys`.
fn rows(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Vec<String> {
    read(cx, window, |w, app| {
        let rows = w.shortcuts_dialog().expect("the dialog is open").read(app).rows(app);
        rows.into_iter().map(|row| format!("{}: {}", row.label, row.keys)).collect()
    })
}

fn has(rows: &[String], label: &str) -> bool {
    rows.iter().any(|row| row.starts_with(label))
}

fn show_all(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) {
    cx.update(|app| {
        let dialog = window.read(app).unwrap().shortcuts_dialog().unwrap().clone();
        dialog.update(app, |dialog: &mut ShortcutsDialog, cx| dialog.show_all(true, cx));
    });
    redraw(cx, window);
}

#[test]
fn it_opens_on_search_and_lists_the_region_or_every_command() {
    let (_dir, mut cx, window) = open(0);
    open_note(&mut cx, window, "alpha");
    run(&mut cx, window, "show-keyboard-shortcuts");
    let editor = rows(&mut cx, window);
    assert!(has(&editor, "New Tab"), "{editor:?}");
    assert!(!has(&editor, "New Folder"), "{editor:?}");
    show_all(&mut cx, window);
    let every = rows(&mut cx, window);
    assert!(has(&every, "New Folder") && has(&every, "Move tab focus"), "{every:?}");

    press(&mut cx, window, "h a l f space p a g e");
    assert_eq!(rows(&mut cx, window).len(), 2);
    press(&mut cx, window, "space x");
    assert!(rows(&mut cx, window).is_empty());

    // The note has the keyboard again.
    press(&mut cx, window, "escape y");
    assert!(read(&mut cx, window, |w, _| w.shortcuts_dialog().is_none()));
    assert_eq!(text(&mut cx, window), "yalpha");
}

#[test]
fn a_question_mark_opens_it_for_the_sidebar() {
    let (_dir, mut cx, window) = open(0);
    press(&mut cx, window, "?");
    let sidebar = rows(&mut cx, window);
    assert!(has(&sidebar, "New Folder") && has(&sidebar, "Find by name"), "{sidebar:?}");
    assert!(!has(&sidebar, "Move tab focus"), "{sidebar:?}");
}

#[test]
fn it_shows_custom_and_disabled_keys_and_opens_the_settings() {
    let home = tempfile::tempdir().unwrap();
    let keys = [("show-keyboard-shortcuts", "mod+e"), ("focus-next-tab", "none")];
    let shortcuts = keys.map(|(id, keys)| (id.to_owned(), keys.to_owned())).into();
    let change = Update { shortcuts: Some(shortcuts), ..Update::default() };
    AppSettings::open(home.path()).unwrap().update(change).unwrap();
    let (mut cx, window) = open_workbench_with(home.path(), None);
    run(&mut cx, window, "show-keyboard-shortcuts");
    show_all(&mut cx, window);
    let rows = rows(&mut cx, window);
    let mac = cfg!(target_os = "macos");
    let custom = if mac { "Keyboard Shortcuts: ⌘E" } else { "Keyboard Shortcuts: Ctrl+E" };
    assert!(rows.iter().any(|row| row == custom), "{rows:?}");
    assert!(rows.iter().any(|row| row == "Next Tab: Disabled"), "{rows:?}");

    // Search, the two choices, then the button.
    press(&mut cx, window, "tab tab tab enter");
    assert!(read(&mut cx, window, |w, _| w.shortcuts_dialog().is_none()));
    let page = read(&mut cx, window, |w, app| w.settings_dialog().unwrap().read(app).page());
    assert_eq!(page, Page::Shortcuts);
}

#[test]
fn half_a_page_scrolls_the_sidebar_but_not_the_text() {
    let (_dir, mut cx, window) = open(100);
    let scrolled = |cx: &mut HeadlessAppContext| read(cx, window, |w, _| f32::from(w.sidebar_scroll()));
    press(&mut cx, window, "ctrl-d");
    let half = scrolled(&mut cx);
    assert!(half > 100., "{half}");
    press(&mut cx, window, "ctrl-d");
    assert_eq!(scrolled(&mut cx), half * 2.);
    press(&mut cx, window, "ctrl-u ctrl-u ctrl-u");
    assert_eq!(scrolled(&mut cx), 0.);

    open_note(&mut cx, window, "alpha");
    press(&mut cx, window, "ctrl-d");
    assert_eq!(scrolled(&mut cx), 0.);
}
