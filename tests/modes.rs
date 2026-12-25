//! Key modes in a real window: keys reach the mode first, and what it does shows.

mod common;

use common::{click, open, press, redraw};
use gpui::{Focusable, HeadlessAppContext, MouseButton, WindowHandle};
use hackdesk_rs::editor::Editor;
use hackdesk_rs::settings::EditorMode;

fn in_mode(mode: EditorMode, text: &str) -> (HeadlessAppContext, WindowHandle<Editor>) {
    let (mut cx, window) = open(text, 0);
    cx.update(|cx| window.update(cx, |editor, _, cx| editor.set_mode(mode, cx)).unwrap());
    redraw(&mut cx, window);
    (cx, window)
}

fn read<T>(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>, read: impl FnOnce(&Editor) -> T) -> T {
    cx.update(|cx| read(window.read(cx).unwrap()))
}

#[test]
fn vim_keys_are_commands_until_insert_mode() {
    let (mut cx, window) = in_mode(EditorMode::Vim, "one two three");
    press(&mut cx, window, "w d w");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "one three");
    press(&mut cx, window, "i a b space backspace escape");
    assert_eq!(read(&mut cx, window, |e| (e.doc.text.clone(), e.doc.cursor())), ("one abthree".into(), 5));
    press(&mut cx, window, "u u");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "one two three");
    press(&mut cx, window, "shift-a ! escape");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "one two three!");
    press(&mut cx, window, "shift-r");
    press(&mut cx, window, "x y escape");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "one two threexy");
}

#[test]
fn vim_asks_for_searches_and_commands_under_the_note() {
    let (mut cx, window) = in_mode(EditorMode::Vim, "one two\ntwo one");
    let focused = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| window.update(cx, |editor, w, cx| editor.focus_handle(cx).is_focused(w)).unwrap())
    };
    press(&mut cx, window, "/ t w o");
    assert!(!focused(&mut cx));
    assert_eq!(read(&mut cx, window, |e| e.doc.cursor()), 0, "it only shows the match");
    press(&mut cx, window, "enter n");
    assert!(focused(&mut cx));
    assert_eq!(read(&mut cx, window, |e| e.doc.cursor()), 8);
    press(&mut cx, window, ": % s / o n e / 1 enter");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "1 two\ntwo 1");
    press(&mut cx, window, ": z z enter");
    assert_eq!(read(&mut cx, window, |e| e.mode_line()), Some("Not an editor command \":zz\"".into()));
    press(&mut cx, window, ": up");
    assert_eq!(read(&mut cx, window, |e| e.mode_line()), Some(":".into()));
    press(&mut cx, window, "escape");
    assert!(focused(&mut cx));
    assert_eq!(read(&mut cx, window, |e| e.mode_line()), Some("--NORMAL--".into()));
}

#[test]
fn the_mouse_starts_visual_mode() {
    let (mut cx, window) = in_mode(EditorMode::Vim, "one two three");
    let (at, height) = read(&mut cx, window, |e| e.caret_position(5).unwrap());
    click(&mut cx, window, (at.x.into(), f32::from(at.y + height / 2.)), MouseButton::Left, 2);
    assert_eq!(read(&mut cx, window, |e| e.mode_line()), Some("--VISUAL--".into()));
    press(&mut cx, window, "d");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "one  three");
}

#[test]
fn the_cursor_steps_over_tables() {
    let text = "a\n\n| x | y |\n| - | - |\n| 1 | 2 |\n\nb";
    let (mut cx, window) = in_mode(EditorMode::Vim, text);
    press(&mut cx, window, "j j");
    assert_eq!(read(&mut cx, window, |e| e.doc.cursor()), text.len() - 2);
    press(&mut cx, window, "k");
    assert_eq!(read(&mut cx, window, |e| e.doc.cursor()), 2);
}

#[test]
fn leaving_a_mode_gives_the_keys_back() {
    let (mut cx, window) = in_mode(EditorMode::Vim, "one");
    press(&mut cx, window, "v l");
    cx.update(|cx| window.update(cx, |editor, _, cx| editor.set_mode(EditorMode::Standard, cx)).unwrap());
    redraw(&mut cx, window);
    assert_eq!(read(&mut cx, window, |e| e.mode_line()), None);
    press(&mut cx, window, "x");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.len()), 4);
}
