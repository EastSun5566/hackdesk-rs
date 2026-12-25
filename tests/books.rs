//! Reading a note as a book: its contents, turning chapters in one tab, and closing it.

mod common;

use common::workbench::{close_tabs, notices, open_note, read, tabs, text, update};
use common::{open_workbench, press, redraw};
use gpui::{HeadlessAppContext, WindowHandle};
use hackdesk_rs::workbench::Workbench;
use std::fs;
use std::time::Duration;

const GUIDE: &str =
    "# Guide\n\n- [Start](./Projects/Start.md)\n- [More](More.md)\n- [Start again](Projects/Start.md)\n";
const SAVE: &str = if cfg!(target_os = "macos") { "cmd-s" } else { "ctrl-s" };

type Window = WindowHandle<Workbench>;

/// A folder with a book of three chapters, two of them the same note. The book is open.
fn reading() -> (tempfile::TempDir, HeadlessAppContext, Window) {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("Projects")).unwrap();
    for (path, text) in [("Guide.md", GUIDE), ("Projects/Start.md", "start"), ("More.md", "more")] {
        fs::write(dir.path().join(path), text).unwrap();
    }
    let (mut cx, window) = open_workbench(dir.path());
    // Links are found through the index.
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(10));
        redraw(&mut cx, window);
    }
    close_tabs(&mut cx, window);
    open_note(&mut cx, window, "Guide");
    run(&mut cx, window, "open-as-book");
    (dir, cx, window)
}

fn run(cx: &mut HeadlessAppContext, window: Window, id: &str) {
    update(cx, window, |w, window, cx| w.run(id, window, cx));
    redraw(cx, window);
}

/// Which row of the contents is the current one, if the active tab shows the book.
fn place(cx: &mut HeadlessAppContext, window: Window) -> Option<usize> {
    read(cx, window, |w, _| w.open_chapters().map(|(_, at)| at))
}

#[test]
fn chapters_turn_in_the_tab_of_the_book() {
    let (_dir, mut cx, window) = reading();
    let (titles, at) = read(&mut cx, window, |w, _| w.open_chapters()).unwrap();
    assert_eq!((titles.join(", ").as_str(), at), ("Start, More, Start again", 0));

    for (step, title, at) in [
        ("next-chapter", "Start", 1),
        ("next-chapter", "More", 2),
        // The note of the first chapter, but the reader is at the last one.
        ("next-chapter", "Start", 3),
        ("next-chapter", "Start", 3),
        ("previous-chapter", "More", 2),
        // Back shows the note, which the book lists first as chapter 1.
        ("navigate-back", "Start", 1),
    ] {
        run(&mut cx, window, step);
        assert_eq!(tabs(&mut cx, window), [title], "after {step}");
        assert_eq!(place(&mut cx, window), Some(at), "after {step}");
    }

    // The contents lead back to the book.
    run(&mut cx, window, "close-book");
    assert_eq!(place(&mut cx, window), None);
    assert_eq!(text(&mut cx, window), "start");
    run(&mut cx, window, "next-chapter");
    assert_eq!(notices(&mut cx, window), ["Open a book and one of its chapters first."]);
}

#[test]
fn the_same_note_in_another_tab_is_no_chapter() {
    let (_dir, mut cx, window) = reading();
    run(&mut cx, window, "next-chapter");
    open_note(&mut cx, window, "More");
    assert_eq!(tabs(&mut cx, window), ["Start", "More"]);
    assert_eq!(place(&mut cx, window), None);

    // Turning to that chapter takes the note over from its tab.
    run(&mut cx, window, "focus-previous-tab");
    run(&mut cx, window, "next-chapter");
    assert_eq!(tabs(&mut cx, window), ["More"]);
    assert_eq!(place(&mut cx, window), Some(2));

    // Closing the tab closes the book.
    close_tabs(&mut cx, window);
    open_note(&mut cx, window, "Guide");
    assert_eq!(place(&mut cx, window), None);
}

#[test]
fn the_contents_follow_what_is_saved() {
    let (_dir, mut cx, window) = reading();
    run(&mut cx, window, "toggle-book-contents");
    press(&mut cx, window, "- space [ N e w ] ( n . m d ) enter");
    let count = |cx: &mut HeadlessAppContext| read(cx, window, |w, _| w.open_chapters().unwrap().0.len());
    assert_eq!(count(&mut cx), 3);
    press(&mut cx, window, SAVE);
    redraw(&mut cx, window);
    assert_eq!(count(&mut cx), 4);
    // A link to no note says so and stays on the book.
    run(&mut cx, window, "next-chapter");
    assert_eq!(notices(&mut cx, window), ["No note at “n.md”."]);
    assert_eq!(place(&mut cx, window), Some(0));
}

#[test]
fn unsaved_text_stays_with_its_note_when_the_chapter_turns() {
    let (_dir, mut cx, window) = reading();
    run(&mut cx, window, "next-chapter");
    press(&mut cx, window, "x");
    run(&mut cx, window, "next-chapter");
    assert_eq!(tabs(&mut cx, window), ["More", "Start"]);
    run(&mut cx, window, "focus-next-tab");
    assert_eq!(text(&mut cx, window), "xstart");
}
