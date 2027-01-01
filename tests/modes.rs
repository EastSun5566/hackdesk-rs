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

#[test]
fn kakoune_types_at_all_its_cursors() {
    let (mut cx, window) = in_mode(EditorMode::Kakoune, "a1\na2");
    assert_eq!(read(&mut cx, window, |e| e.mode_line()), Some("SEL".into()));
    press(&mut cx, window, "% s a enter");
    press(&mut cx, window, "i x space backspace");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "xa1\nxa2");
    assert_eq!(read(&mut cx, window, |e| e.mode_line()), Some("INS".into()));
    press(&mut cx, window, "escape u");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "a1\na2");
}

#[test]
fn kakoune_asks_in_a_line_of_its_own() {
    let (mut cx, window) = in_mode(EditorMode::Kakoune, "one 二 two");
    press(&mut cx, window, "/ t w");
    assert_eq!(read(&mut cx, window, |e| e.mode_line()), Some("search:tw".into()));
    press(&mut cx, window, "enter d");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "one 二 o");
    press(&mut cx, window, ": z z enter");
    let line = read(&mut cx, window, |e| e.mode_line()).unwrap();
    assert!(line.contains("no such command"), "{line}");
    press(&mut cx, window, "h");
    assert_eq!(read(&mut cx, window, |e| e.mode_line()), Some("SEL".into()));
}

#[test]
fn kakoune_takes_what_an_input_method_composes() {
    use gpui::EntityInputHandler;
    let (mut cx, window) = in_mode(EditorMode::Kakoune, "a1\na2");
    let input = |cx: &mut HeadlessAppContext, text: &str, done: bool| {
        let text = text.to_owned();
        cx.update(|cx| {
            let change = |e: &mut Editor, w: &mut gpui::Window, cx: &mut gpui::Context<Editor>| {
                if done {
                    e.replace_text_in_range(None, &text, w, cx)
                } else {
                    e.replace_and_mark_text_in_range(None, &text, None, w, cx)
                }
            };
            window.update(cx, change).unwrap()
        });
        redraw(cx, window);
    };
    press(&mut cx, window, "% s a enter i");
    input(&mut cx, "zh", false);
    input(&mut cx, "zhong", false);
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "a1\nzhonga2");
    input(&mut cx, "中", true);
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "中a1\n中a2");
    press(&mut cx, window, "escape /");
    input(&mut cx, "zhong", false);
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "中a1\n中a2");
    input(&mut cx, "中", true);
    assert_eq!(read(&mut cx, window, |e| e.mode_line()), Some("search:中".into()));
}

#[test]
fn kakoune_shows_help_after_a_moment() {
    let (mut cx, window) = in_mode(EditorMode::Kakoune, "one\ntwo");
    press(&mut cx, window, "g");
    let help = |cx: &mut HeadlessAppContext| read(cx, window, |e| e.mode_panel().unwrap().help);
    for _ in 0..20 {
        // Kakoune's clock is the real one.
        std::thread::sleep(std::time::Duration::from_millis(20));
        cx.advance_clock(std::time::Duration::from_millis(60));
        redraw(&mut cx, window);
        if help(&mut cx).is_some() {
            break;
        }
    }
    assert_eq!(help(&mut cx).unwrap().0, "goto");
    press(&mut cx, window, "j");
    assert_eq!(help(&mut cx), None);
    assert_eq!(read(&mut cx, window, |e| e.doc.cursor()), 4);
}

#[test]
fn kakoune_leaves_lists_to_the_editor() {
    let (mut cx, window) = in_mode(EditorMode::Kakoune, "- one");
    press(&mut cx, window, "shift-a enter t w o escape");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "- one\n- two");
    press(&mut cx, window, "x d");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "- one");
}

#[test]
fn the_mouse_selects_in_kakoune() {
    let (mut cx, window) = in_mode(EditorMode::Kakoune, "one two three");
    let (at, height) = read(&mut cx, window, |e| e.caret_position(5).unwrap());
    click(&mut cx, window, (at.x.into(), f32::from(at.y + height / 2.)), MouseButton::Left, 2);
    press(&mut cx, window, "d");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "one  three");
}

#[test]
fn helix_types_at_all_its_cursors() {
    let (mut cx, window) = in_mode(EditorMode::Helix, "a1\na2");
    press(&mut cx, window, "% s a enter c b escape");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "b1\nb2");
    press(&mut cx, window, "u ,");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "a1\na2");
    assert_eq!(read(&mut cx, window, |e| e.mode_line()), Some("NOR".into()));
}

#[test]
fn every_cursor_shows_the_source_of_its_line() {
    let (mut cx, window) = in_mode(EditorMode::Helix, "**a** x\n\n**a** x\n\n**a** y");
    press(&mut cx, window, "g e % s x enter");
    // The hidden stars take no room, so there the line ends earlier.
    let ends = read(&mut cx, window, |e| [7, 16, 25].map(|at| e.caret_position(at).unwrap().0.x));
    assert_eq!(ends[0], ends[1]);
    assert!(ends[2] < ends[1]);
}

#[test]
fn helix_leaves_typing_to_the_editor() {
    let (mut cx, window) = in_mode(EditorMode::Helix, "- one\n\nx");
    press(&mut cx, window, "shift-a enter t w o ( escape");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "- one\n- two()\n\nx");
    // What the editor did is done again, the new item too.
    press(&mut cx, window, ".");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "- one\n- two()\n- two()\n\nx");
    press(&mut cx, window, "u u");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "- one\n\nx");
}

#[test]
fn helix_asks_in_a_line_of_its_own() {
    let (mut cx, window) = in_mode(EditorMode::Helix, "one 二 two");
    press(&mut cx, window, "/ t w");
    assert_eq!(read(&mut cx, window, |e| e.mode_line()), Some("search:tw".into()));
    assert_eq!(read(&mut cx, window, |e| e.doc.selection.clone()), 8..10);
    press(&mut cx, window, "escape : w r tab");
    let panel = read(&mut cx, window, |e| e.mode_panel()).unwrap();
    assert_eq!((panel.line.unwrap().text.as_str(), panel.menu.len()), ("write", 1));
    press(&mut cx, window, "escape g");
    let (title, help) = read(&mut cx, window, |e| e.mode_panel()).unwrap().help.unwrap();
    assert!(title == "Goto" && help.contains("Goto last line"));
}

#[test]
fn helix_takes_what_an_input_method_composes() {
    use gpui::EntityInputHandler;
    let (mut cx, window) = in_mode(EditorMode::Helix, "a1\na2");
    press(&mut cx, window, "shift-c i");
    cx.update(|cx| {
        window
            .update(cx, |editor, window, cx| {
                editor.replace_and_mark_text_in_range(None, "ㄅ", None, window, cx);
                editor.replace_text_in_range(None, "不", window, cx);
            })
            .unwrap();
    });
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "不a1\n不a2");
}

#[test]
fn the_mouse_selects_in_helix() {
    let (mut cx, window) = in_mode(EditorMode::Helix, "one two three");
    let (at, height) = read(&mut cx, window, |e| e.caret_position(5).unwrap());
    click(&mut cx, window, (at.x.into(), f32::from(at.y + height / 2.)), MouseButton::Left, 2);
    press(&mut cx, window, "d");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "one  three");
}

#[test]
fn rows_and_tables_in_helix() {
    let text = "a\n\n| x | y |\n| - | - |\n| 1 | 2 |\n\nb";
    let (mut cx, window) = in_mode(EditorMode::Helix, text);
    press(&mut cx, window, "j j");
    assert_eq!(read(&mut cx, window, |e| e.doc.cursor()), text.len() - 2);
    press(&mut cx, window, "k");
    assert_eq!(read(&mut cx, window, |e| e.doc.cursor()), 2);
}

#[test]
fn emacs_takes_the_keys_with_ctrl() {
    let (mut cx, window) = in_mode(EditorMode::Emacs, "- one two\nx");
    // Elsewhere these select all, find, and so on.
    press(&mut cx, window, "ctrl-e ctrl-a ctrl-f ctrl-f alt-d ctrl-e ctrl-y");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "-  twoone\nx");
    press(&mut cx, window, "ctrl-x u ctrl-/ enter a ctrl-m b");
    assert_eq!(read(&mut cx, window, |e| e.doc.text.clone()), "-\n- a\n- bone two\nx");
    assert!(read(&mut cx, window, |e| e.find_field().is_none()));
    press(&mut cx, window, "ctrl-s");
    assert!(read(&mut cx, window, |e| e.find_field().is_some()));
}

#[test]
fn emacs_selects_by_rows_and_keeps_the_column() {
    let (mut cx, window) = in_mode(EditorMode::Emacs, "aaaaaa\n\naaaaaa\n\naaaaaa");
    press(&mut cx, window, "ctrl-e ctrl-n ctrl-n");
    assert_eq!(read(&mut cx, window, |e| e.doc.cursor()), 14);
    press(&mut cx, window, "ctrl-space ctrl-u 2 ctrl-p");
    assert_eq!(read(&mut cx, window, |e| e.doc.selection.clone()), 6..14);
    press(&mut cx, window, "down");
    assert_eq!(read(&mut cx, window, |e| e.doc.selection.clone()), 7..14);
}
