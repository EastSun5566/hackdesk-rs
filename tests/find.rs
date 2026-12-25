//! Find in Note: the panel, its keys, and where the selection goes.

mod common;

use common::{open, press, redraw};
use gpui::{Focusable, HeadlessAppContext, WindowHandle};
use hackdesk_rs::editor::Editor;

const FIND: &str = if cfg!(target_os = "macos") { "cmd-f" } else { "ctrl-f" };

fn selected(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>) -> (usize, usize) {
    cx.update(|app| {
        let selection = &window.read(app).unwrap().doc.selection;
        (selection.start, selection.end)
    })
}

fn count(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>) -> String {
    cx.update(|app| window.read(app).unwrap().find_count())
}

#[test]
fn finds_every_match_and_goes_around() {
    let (mut cx, window) = open("One two\none\nTONE", 0);
    press(&mut cx, window, FIND);
    press(&mut cx, window, "o n e");
    assert_eq!(count(&mut cx, window), "3");
    // Typing marks the matches; Enter goes to them.
    assert_eq!(selected(&mut cx, window), (0, 0));
    press(&mut cx, window, "enter");
    assert_eq!(selected(&mut cx, window), (0, 3));
    press(&mut cx, window, "enter enter");
    assert_eq!(selected(&mut cx, window), (13, 16));
    press(&mut cx, window, "enter");
    assert_eq!(selected(&mut cx, window), (0, 3));
    press(&mut cx, window, "shift-enter");
    assert_eq!(selected(&mut cx, window), (13, 16));
}

#[test]
fn escape_closes_it_and_the_keys_go_back_to_the_note() {
    let (mut cx, window) = open("a b a", 0);
    press(&mut cx, window, FIND);
    press(&mut cx, window, "a enter escape");
    cx.update_window(window.into(), |root, w, app| {
        let editor = root.downcast::<Editor>().unwrap();
        let editor = editor.read(app);
        assert!(editor.find_field().is_none());
        assert!(editor.focus_handle(app).is_focused(w));
    })
    .unwrap();
    // F3 looks for the same text again, without the panel.
    press(&mut cx, window, "f3");
    assert_eq!(selected(&mut cx, window), (4, 5));
}

#[test]
fn opens_with_the_selected_text() {
    let (mut cx, window) = open("red blue red", 4);
    cx.update(|app| window.update(app, |editor, _, _| editor.doc.move_to(8, true)).unwrap());
    press(&mut cx, window, FIND);
    let typed = cx.update(|app| window.read(app).unwrap().find_field().unwrap().read(app).text().to_owned());
    assert_eq!(typed, "blue");
    assert_eq!(count(&mut cx, window), "1");
    // The text is selected, so typing replaces it.
    press(&mut cx, window, "x");
    assert_eq!(count(&mut cx, window), "No results");
}

#[test]
fn counts_again_when_the_note_changes() {
    let (mut cx, window) = open("x x", 0);
    press(&mut cx, window, FIND);
    press(&mut cx, window, "x");
    cx.update(|app| window.update(app, |editor, _, cx| editor.set_text("x x x", cx)).unwrap());
    redraw(&mut cx, window);
    assert_eq!(count(&mut cx, window), "3");
}
