//! Editing a table's cells where they are drawn, in a real window.

mod common;

use common::{click, drag, open, press, redraw};
use gpui::{ClipboardItem, EntityInputHandler, HeadlessAppContext, MouseButton, WindowHandle};
use hackdesk_rs::editor::{Editor, EditorEvent};
use std::cell::RefCell;
use std::rc::Rc;

const NOTE: &str = "Before\n\n| Name | Notes |\n| :--- | --- |\n| **Bold** one | two |\n| short |\n\nAfter";
type Window = WindowHandle<Editor>;

/// The note's text with `|>` at the cursor, or around the selection.
fn shown(cx: &mut HeadlessAppContext, window: Window) -> String {
    cx.update(|app| {
        let doc = &window.read(app).unwrap().doc;
        let mut text = doc.text.clone();
        text.insert(doc.selection.end, '⟩');
        text.insert(doc.selection.start, '⟨');
        text
    })
}

/// The line of [`shown`] with the cursor.
fn line(cx: &mut HeadlessAppContext, window: Window) -> String {
    shown(cx, window).lines().find(|l| l.contains('⟨')).unwrap().to_owned()
}

/// Clicks in the middle of the cell with `text`, or `count` times.
fn click_cell(cx: &mut HeadlessAppContext, window: Window, text: &str, count: usize) {
    redraw(cx, window);
    let at = cx.update(|app| {
        let editor = window.read(app).unwrap();
        let bounds = editor.table_cell_bounds(editor.doc.text.find(text).unwrap()).unwrap();
        (f32::from(bounds.right() - gpui::px(8.)), f32::from(bounds.center().y))
    });
    click(cx, window, at, MouseButton::Left, count);
}

/// Whether the table is drawn as a grid.
fn is_grid(cx: &mut HeadlessAppContext, window: Window) -> bool {
    cx.update(|app| {
        let editor = window.read(app).unwrap();
        editor.table_cell_bounds(editor.doc.text.find("Name").unwrap()).is_some()
    })
}

#[test]
fn typing_in_a_cell_keeps_the_grid_and_writes_the_table() {
    let (mut cx, window) = open(NOTE, 0);
    click_cell(&mut cx, window, "two", 1);
    assert_eq!(line(&mut cx, window), "| **Bold** one | two⟨⟩ |");
    press(&mut cx, window, "space | space x space");
    // The short row gets its missing cell, the pipe is escaped, and the alignment stays.
    let text = "| Name | Notes |\n| :--- | --- |\n| **Bold** one | two \\| x ⟨⟩ |\n| short |  |";
    assert_eq!(shown(&mut cx, window), format!("Before\n\n{text}\n\nAfter"));
    assert!(is_grid(&mut cx, window));
    // The space at the end goes when the cursor leaves.
    press(&mut cx, window, "tab");
    assert_eq!(line(&mut cx, window), "| short⟨⟩ |  |");
    assert!(shown(&mut cx, window).contains("| two \\| x |\n"));
    // An escaped pipe is one character.
    click_cell(&mut cx, window, "two", 1);
    press(&mut cx, window, "left left backspace");
    assert_eq!(line(&mut cx, window), "| **Bold** one | two ⟨⟩ x |");
}

#[test]
fn keys_go_from_cell_to_cell_and_add_a_row() {
    let (mut cx, window) = open(NOTE, 0);
    click_cell(&mut cx, window, "Notes", 1);
    press(&mut cx, window, "tab");
    assert_eq!(line(&mut cx, window), "| **Bold** one⟨⟩ | two |");
    press(&mut cx, window, "shift-tab shift-enter");
    assert_eq!(line(&mut cx, window), "| Name⟨⟩ | Notes |");
    // Before the first cell, back to where the cursor was.
    press(&mut cx, window, "shift-tab");
    assert_eq!(line(&mut cx, window), "⟨⟩Before");
    assert!(is_grid(&mut cx, window));

    click_cell(&mut cx, window, "short", 1);
    press(&mut cx, window, "enter y");
    assert_eq!(line(&mut cx, window), "| short | y⟨⟩ |");
    press(&mut cx, window, "enter z");
    assert_eq!(line(&mut cx, window), "| z⟨⟩ |  |");
    assert!(shown(&mut cx, window).ends_with("| short | y |\n| z⟨⟩ |  |\n\nAfter"));
    // Undoing goes back through the cells, and the table stays a grid.
    let undo = if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" };
    press(&mut cx, window, undo);
    assert_eq!(line(&mut cx, window), "| ⟨⟩ |  |");
    press(&mut cx, window, undo);
    assert_eq!(line(&mut cx, window), "| short | y⟨⟩ |");
    assert!(is_grid(&mut cx, window));
    press(&mut cx, window, "backspace x");
    assert_eq!(line(&mut cx, window), "| short | x⟨⟩ |");
}

#[test]
fn the_cursor_and_what_it_deletes_stay_in_the_cell() {
    let (mut cx, window) = open(NOTE, 0);
    click_cell(&mut cx, window, "**Bold**", 1);
    press(&mut cx, window, "right delete down");
    assert_eq!(line(&mut cx, window), "| **Bold** one⟨⟩ | two |");
    press(&mut cx, window, "home left backspace up");
    assert_eq!(line(&mut cx, window), "| ⟨⟩**Bold** one | two |");
    // Hidden markers are not stops of their own.
    press(&mut cx, window, "right");
    assert_eq!(line(&mut cx, window), "| **B⟨⟩old** one | two |");
    press(&mut cx, window, "shift-end");
    assert_eq!(line(&mut cx, window), "| **B⟨old** one⟩ | two |");
    let all = if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" };
    press(&mut cx, window, all);
    assert_eq!(line(&mut cx, window), "| ⟨**Bold** one⟩ | two |");
    press(&mut cx, window, "backspace");
    assert_eq!(line(&mut cx, window), "| ⟨⟩ | two |");
    // Commands for lines leave the table alone.
    press(&mut cx, window, "alt-up alt-shift-down pagedown");
    assert_eq!(line(&mut cx, window), "| ⟨⟩ | two |");
}

#[test]
fn the_mouse_selects_in_the_cell() {
    let (mut cx, window) = open(NOTE, 0);
    click_cell(&mut cx, window, "**Bold**", 2);
    assert_eq!(line(&mut cx, window), "| **Bold** ⟨one⟩ | two |");
    click_cell(&mut cx, window, "**Bold**", 3);
    assert_eq!(line(&mut cx, window), "| ⟨**Bold** one⟩ | two |");
    let (from, to) = cx.update(|app| {
        let editor = window.read(app).unwrap();
        let cell = editor.table_cell_bounds(editor.doc.text.find("two").unwrap()).unwrap();
        let y = f32::from(cell.center().y);
        ((f32::from(cell.left()) + 2., y), (f32::from(cell.right()) - 5., y + 100.))
    });
    drag(&mut cx, window, from, &[to]);
    assert_eq!(line(&mut cx, window), "| **Bold** one | ⟨two⟩ |");
    // A click outside goes there, and text it lands on is where it was.
    let after = cx.update(|app| {
        let editor = window.read(app).unwrap();
        editor.table_cell_bounds(editor.doc.text.find("short").unwrap()).unwrap().bottom()
    });
    press(&mut cx, window, "end space space");
    click(&mut cx, window, (400., f32::from(after) + 40.), MouseButton::Left, 1);
    assert_eq!(line(&mut cx, window), "After⟨⟩");
    assert!(shown(&mut cx, window).contains("| two |"));
}

#[test]
fn a_cell_takes_input_methods_and_pasted_text() {
    let (mut cx, window) = open(NOTE, 0);
    click_cell(&mut cx, window, "two", 1);
    let mut compose = |text: &str, commit: bool| {
        cx.update(|app| {
            window
                .update(app, |editor, window, cx| {
                    if commit {
                        editor.replace_text_in_range(None, text, window, cx);
                    } else {
                        editor.replace_and_mark_text_in_range(None, text, None, window, cx);
                    }
                })
                .unwrap();
        });
        redraw(&mut cx, window);
        line(&mut cx, window)
    };
    assert_eq!(compose("ㄊ", false), "| **Bold** one | twoㄊ⟨⟩ |");
    assert_eq!(compose("體", false), "| **Bold** one | two體⟨⟩ |");
    assert_eq!(compose("體", true), "| **Bold** one | two體⟨⟩ |");
    cx.update(|app| app.write_to_clipboard(ClipboardItem::new_string(" a|b\n\n  c ".into())));
    press(&mut cx, window, if cfg!(target_os = "macos") { "cmd-v" } else { "ctrl-v" });
    assert_eq!(line(&mut cx, window), "| **Bold** one | two體a\\|b c⟨⟩ |");
}

#[test]
fn deleting_towards_a_table_selects_it_first() {
    let table = &NOTE[NOTE.find("| Name").unwrap()..NOTE.find("\n\nAfter").unwrap()];
    for (cursor, key) in [(NOTE.find("\nAfter").unwrap(), "backspace"), ("Before\n".len(), "delete")] {
        let (mut cx, window) = open(NOTE, cursor);
        press(&mut cx, window, key);
        assert_eq!(shown(&mut cx, window), NOTE.replace(table, &format!("⟨{table}⟩")));
        press(&mut cx, window, key);
        assert_eq!(shown(&mut cx, window), "Before\n\n⟨⟩\n\nAfter");
    }
}

#[test]
fn a_link_in_a_cell_opens() {
    let note = "Hi\n\n| Name |\n| --- |\n| [docs](https://example.com) |\n\nEnd";
    let (mut cx, window) = open(note, 0);
    let opened: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = opened.clone();
    let cell = cx.update(|app| {
        let editor = window.entity(app).unwrap();
        app.subscribe(&editor, move |_, event, _| {
            if let EditorEvent::OpenLink(url) = event {
                seen.borrow_mut().push(url.clone());
            }
        })
        .detach();
        editor.read(app).table_cell_bounds(note.find("[docs]").unwrap()).unwrap()
    });
    // "docs" is about 34 px wide, and the arrow follows it.
    let x = f32::from(cell.left()) + 9.6 + 34. + 13.;
    click(&mut cx, window, (x, f32::from(cell.center().y)), MouseButton::Left, 1);
    assert_eq!(*opened.borrow(), ["https://example.com"]);
    assert_eq!(line(&mut cx, window), "⟨⟩Hi");
}

#[test]
fn a_cell_stays_open_while_another_view_changes_the_note() {
    let (mut cx, window) = open(NOTE, NOTE.len());
    click_cell(&mut cx, window, "two", 1);
    let new = NOTE.replace("Before", "Long before");
    cx.update(|app| window.update(app, |editor, _, cx| editor.set_text(&new, cx)).unwrap());
    redraw(&mut cx, window);
    press(&mut cx, window, "!");
    assert_eq!(line(&mut cx, window), "| **Bold** one | two!⟨⟩ |");
    press(&mut cx, window, "shift-tab shift-tab shift-tab shift-tab");
    assert_eq!(line(&mut cx, window), "After⟨⟩");
}
