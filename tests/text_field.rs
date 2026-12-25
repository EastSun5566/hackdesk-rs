//! The text box: typing, the input method, the cursor and the selection.

mod common;

use common::{press, redraw};
use gpui::{AppContext, EntityInputHandler, Focusable, HeadlessAppContext, WindowHandle, px, size};
use hackdesk_rs::assets::Assets;
use hackdesk_rs::text_field::TextField;

fn open(text: &'static str) -> (HeadlessAppContext, WindowHandle<TextField>) {
    open_field(text, |field| field)
}

fn open_field(
    text: &'static str,
    setup: fn(TextField) -> TextField,
) -> (HeadlessAppContext, WindowHandle<TextField>) {
    let mut cx = HeadlessAppContext::with_platform(
        common::text_system(),
        std::sync::Arc::new(Assets),
        gpui_platform::current_headless_renderer,
    );
    cx.update(hackdesk_rs::init);
    let window = cx
        .open_window(size(px(200.), px(40.)), |window, cx| {
            let field = cx.new(|cx| setup(TextField::new(text, "Search", cx)));
            window.focus(&field.focus_handle(cx), cx);
            field
        })
        .unwrap();
    redraw(&mut cx, window);
    (cx, window)
}

fn text(cx: &mut HeadlessAppContext, window: WindowHandle<TextField>) -> String {
    cx.update(|app| window.read(app).unwrap().text().to_owned())
}

/// The key that moves by words: Option on macOS, Control elsewhere.
macro_rules! word {
    ($key:literal) => {
        if cfg!(target_os = "macos") { concat!("alt-", $key) } else { concat!("ctrl-", $key) }
    };
}

#[test]
fn typing_goes_where_the_cursor_is() {
    let (mut cx, window) = open("one two");
    press(&mut cx, window, "home x right y end z");
    assert_eq!(text(&mut cx, window), "xoyne twoz");
    press(&mut cx, window, word!("backspace"));
    assert_eq!(text(&mut cx, window), "xoyne ");
}

#[test]
fn typing_replaces_the_selection() {
    let (mut cx, window) = open("one two");
    press(&mut cx, window, word!("shift-left"));
    press(&mut cx, window, "x");
    assert_eq!(text(&mut cx, window), "one x");
    press(&mut cx, window, if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" });
    press(&mut cx, window, "backspace");
    assert_eq!(text(&mut cx, window), "");
}

#[test]
fn the_input_method_composes_then_commits() {
    let (mut cx, window) = open("筆");
    cx.update(|app| {
        window
            .update(app, |field, window, cx| {
                field.replace_and_mark_text_in_range(None, "ㄐ", None, window, cx);
                assert_eq!(field.text(), "筆ㄐ");
                assert_eq!(field.marked_text_range(window, cx), Some(1..2));
                field.replace_and_mark_text_in_range(None, "記", None, window, cx);
                field.replace_text_in_range(None, "記", window, cx);
                assert_eq!(field.text(), "筆記");
                assert_eq!(field.marked_text_range(window, cx), None);
            })
            .unwrap();
    });
}

#[test]
fn pasted_lines_become_one_line() {
    let (mut cx, window) = open("");
    cx.update(|app| app.write_to_clipboard(gpui::ClipboardItem::new_string("one\ntwo\r\n".into())));
    press(&mut cx, window, if cfg!(target_os = "macos") { "cmd-v" } else { "ctrl-v" });
    assert_eq!(text(&mut cx, window), "one two");
}

#[test]
fn a_long_text_scrolls_to_the_cursor() {
    let (mut cx, window) = open("a very long text that is much wider than the little window it is in");
    let caret = |cx: &mut HeadlessAppContext| {
        redraw(cx, window);
        cx.update(|app| {
            window
                .update(app, |field, window, cx| {
                    let at = field.selected_text_range(false, window, cx).unwrap().range.start;
                    let bounds = gpui::Bounds::new(Default::default(), size(px(200.), px(20.)));
                    field.bounds_for_range(at..at, bounds, window, cx).unwrap().left()
                })
                .unwrap()
        })
    };
    let end = caret(&mut cx);
    assert!(end > px(150.) && end <= px(200.), "{end:?}");
    press(&mut cx, window, "home");
    assert_eq!(caret(&mut cx), px(0.));
}

#[test]
fn a_box_for_more_lines_takes_enter_and_moves_between_lines() {
    let (mut cx, window) = open_field("one", TextField::multiline);
    press(&mut cx, window, "end enter t w o up x down y");
    assert_eq!(text(&mut cx, window), "onex\ntwoy");
    press(&mut cx, window, "enter backspace");
    assert_eq!(text(&mut cx, window), "onex\ntwoy");
}
