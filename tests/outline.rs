//! The Outline view: its rows, its keys, dragging a section, and going to one in the note.
//!
//! Follows HackDesk's `OutlineView.test.tsx`.

mod common;

use common::workbench::{read, text, update};
use common::{click, drag, open_workbench, press, redraw, release, text_system};
use gpui::{AppContext, Focusable, HeadlessAppContext, MouseButton, WindowHandle, px, size};
use hackdesk_rs::assets::Assets;
use hackdesk_rs::editor::Editor;
use hackdesk_rs::outline::{Outline, OutlineEvent};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const NOTE: &str = "# Trip\nintro\n\n## Getting there\nfly\n\n### Tickets\nearly\n\n## Stay\ncentral\n\n## \
                    Days\none a day\n";

struct Opened {
    cx: HeadlessAppContext,
    window: WindowHandle<Outline>,
    editor: gpui::Entity<Editor>,
    /// Where the outline asked to go, in order.
    shown: Rc<RefCell<Vec<usize>>>,
}

fn open(note: &str) -> Opened {
    open_with(note, None)
}

fn open_with(note: &str, state: Option<Value>) -> Opened {
    let mut cx = HeadlessAppContext::with_platform(
        text_system(),
        Arc::new(Assets),
        gpui_platform::current_headless_renderer,
    );
    cx.update(hackdesk_rs::init);
    let shown = Rc::<RefCell<Vec<usize>>>::default();
    let editor = cx.update(|cx| cx.new(|cx| Editor::new(note.into(), None, cx)));
    let (of, asked) = (editor.clone(), shown.clone());
    let window = cx
        .open_window(size(px(600.), px(500.)), move |window, cx| {
            let outline = cx.new(|cx| Outline::new(of, state.as_ref(), cx));
            window.focus(&outline.focus_handle(cx), cx);
            cx.subscribe(&outline, move |_, event: &OutlineEvent, _| {
                if let OutlineEvent::ShowText(offset) = event {
                    asked.borrow_mut().push(*offset);
                }
            })
            .detach();
            outline
        })
        .unwrap();
    redraw(&mut cx, window);
    Opened { cx, window, editor, shown }
}

/// The point to press on a row, right of its title.
fn row(index: usize) -> (f32, f32) {
    (300., 8. + 32. * index as f32 + 16.)
}

impl Opened {
    fn read<R>(&mut self, f: impl FnOnce(&Outline) -> R) -> R {
        let window = self.window;
        self.cx.update(|app| f(window.read(app).unwrap()))
    }

    fn rows(&mut self) -> Vec<String> {
        self.read(|o| o.rows_as_text())
    }

    fn selected(&mut self) -> String {
        self.read(|o| o.selected_title().unwrap_or_default().to_owned())
    }

    fn text(&mut self) -> String {
        let editor = self.editor.clone();
        self.cx.update(|app| editor.read(app).doc.text.clone())
    }

    fn press(&mut self, keys: &'static str) {
        press(&mut self.cx, self.window, keys);
    }

    fn click(&mut self, at: (f32, f32)) {
        click(&mut self.cx, self.window, at, MouseButton::Left, 1);
    }

    /// Drags a row above row `to`, and `dx` to the side. Returns where the line was.
    fn drag(&mut self, from: usize, to: usize, dx: f32) -> Option<(usize, String)> {
        let (x, y) = row(from);
        let end = (x + dx, 8. + 32. * to as f32);
        drag(&mut self.cx, self.window, (x, y), &[(x + 8., y), end]);
        let place = self.read(|o| o.drop_place());
        release(&mut self.cx, self.window, end);
        place
    }

    /// The note as another pane changes it.
    fn change(&mut self, text: &str) {
        let editor = self.editor.clone();
        self.cx.update(|app| editor.update(app, |editor, cx| editor.set_text(text, cx)));
        redraw(&mut self.cx, self.window);
    }
}

fn at(level: usize, label: &str) -> Option<(usize, String)> {
    Some((level, label.into()))
}

#[test]
fn starts_at_the_outermost_level_there_is() {
    let mut outline = open(NOTE);
    assert_eq!(outline.rows(), ["1 Trip", "2 Getting there", "3 Tickets", "2 Stay", "2 Days"]);
    let mut outline = open("### A\n#### B\n");
    assert_eq!(outline.rows(), ["1 A", "2 B"]);
    outline.change("Only text");
    assert!(outline.rows().is_empty());
    outline.press("down enter alt-up left");
    outline.change("# New");
    assert_eq!(outline.rows(), ["1 New"]);
}

#[test]
fn goes_to_a_section_on_a_click_or_enter() {
    let mut outline = open(NOTE);
    outline.click(row(3));
    outline.press("down");
    assert_eq!(outline.selected(), "Days");
    outline.press("enter");
    let at = |heading| NOTE.find(heading).unwrap();
    assert_eq!(*outline.shown.borrow(), [at("## Stay"), at("## Days")]);
}

#[test]
fn folds_and_unfolds_and_keeps_that_with_the_tab() {
    let mut outline = open(NOTE);
    outline.press("down left");
    assert_eq!(outline.rows(), ["1 Trip", "2 Getting there", "2 Stay", "2 Days"]);
    let state = outline.read(|o| o.state());
    assert_eq!(state, json!({ "folded": ["1 Getting there"], "selected": "1 Getting there" }));
    outline.press("right right");
    assert_eq!(outline.selected(), "Tickets");

    // The selected row is never one that is out of sight.
    outline.click((12. + 14. + 12., row(0).1));
    assert_eq!(outline.rows(), ["1 Trip"]);
    assert_eq!(outline.selected(), "Trip");
    assert!(outline.shown.borrow().is_empty());
}

#[test]
fn opens_as_the_tab_left_it_and_ignores_what_it_cannot_read() {
    let mut outline =
        open_with(NOTE, Some(json!({ "folded": ["1 Getting there", 4], "selected": "1 Stay" })));
    assert_eq!(outline.rows(), ["1 Trip", "2 Getting there", "2 Stay", "2 Days"]);
    assert_eq!(outline.selected(), "Stay");
    assert_eq!(open_with(NOTE, Some(json!("nonsense"))).rows().len(), 5);
}

#[test]
fn moves_a_section_with_alt_and_the_arrow_keys() {
    let mut outline = open(NOTE);
    outline.press("end alt-up");
    assert_eq!(outline.rows(), ["1 Trip", "2 Getting there", "3 Tickets", "2 Days", "2 Stay"]);
    assert_eq!(outline.selected(), "Days");
    // Before Tickets it could not keep its level, so it goes on to the next place.
    outline.press("alt-up");
    assert_eq!(outline.rows(), ["1 Trip", "2 Days", "2 Getting there", "3 Tickets", "2 Stay"]);
    outline.press("alt-down alt-down alt-down");
    assert_eq!(outline.text(), NOTE);

    let lower = NOTE.replace("## Days", "### Days");
    outline.press("alt-right");
    assert_eq!(outline.text(), lower);
    outline.press("alt-right");
    assert_eq!(outline.text(), lower);
    outline.press("alt-left");
    assert_eq!(outline.text(), NOTE);
    assert_eq!(outline.selected(), "Days");
}

#[test]
fn undoes_a_move() {
    let mut outline = open(NOTE);
    outline.press("end alt-up");
    let moved = outline.text();
    let (undo, redo) = match cfg!(target_os = "macos") {
        true => ("cmd-z", "cmd-shift-z"),
        false => ("ctrl-z", "ctrl-shift-z"),
    };
    outline.press(undo);
    assert_eq!(outline.text(), NOTE);
    outline.press(redo);
    assert_eq!(outline.text(), moved);
}

#[test]
fn opens_a_folded_section_that_something_moves_into() {
    let mut outline = open_with("# A\n## B\n### C\n## D\n", Some(json!({ "folded": ["1 B"] })));
    outline.press("end alt-right");
    assert_eq!(outline.rows(), ["1 A", "2 B", "3 C", "3 D"]);
}

#[test]
fn keeps_the_selection_on_a_section_whose_title_is_there_twice() {
    let mut outline = open("# Day\none\n\n# Night\n\n# Day\ntwo\n");
    outline.press("end alt-up alt-up");
    assert_eq!(outline.rows(), ["1 Day", "1 Day", "1 Night"]);
    outline.press("down");
    assert_eq!(outline.selected(), "Day");
    outline.press("down");
    assert_eq!(outline.selected(), "Night");
}

#[test]
fn says_why_a_section_cannot_move_until_something_else_happens() {
    let note = "# A\n\n# B\n```\nno end";
    let mut outline = open(note);
    outline.press("down alt-up");
    let problem = outline.read(|o| o.problem().unwrap_or_default().to_owned());
    assert!(problem.starts_with("“B” can't go there"), "{problem}");
    assert_eq!(outline.text(), note);
    outline.press("up");
    assert_eq!(outline.read(|o| o.problem().map(str::to_owned)), None);
}

#[test]
fn a_drag_moves_the_section_with_what_is_under_it_to_the_level_it_is_held_at() {
    let mut outline = open(NOTE);
    assert_eq!(outline.drag(3, 1, 0.), at(1, ""));
    assert_eq!(outline.rows(), ["1 Trip", "2 Stay", "2 Getting there", "3 Tickets", "2 Days"]);
    assert_eq!(outline.drag(4, 5, 26.), at(4, "H2 → H3"));
    assert!(outline.text().contains("### Days"));
    assert_eq!(outline.drag(2, 0, -40.), at(0, "H2 → H1"));
    assert_eq!(outline.rows(), ["1 Getting there", "2 Tickets", "2 Days", "1 Trip", "2 Stay"]);
    assert!(outline.shown.borrow().is_empty());
}

#[test]
fn a_drag_does_nothing_in_its_own_place_or_after_escape() {
    let mut outline = open(NOTE);
    assert_eq!(outline.drag(1, 2, 0.), None);
    let end = (300., 40.);
    drag(&mut outline.cx, outline.window, row(4), &[(310., row(4).1), end]);
    assert_eq!(outline.read(|o| o.drop_place()), at(1, ""));
    outline.press("escape");
    assert_eq!(outline.read(|o| o.drop_place()), None);
    release(&mut outline.cx, outline.window, end);
    assert_eq!(outline.text(), NOTE);
}

/// The outline in a tab: the command shows it and the editor in turn, the tab keeps its folds, and Enter
/// goes to the section in the editor.
#[test]
fn a_tab_shows_its_note_as_an_outline() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Trip.md"), NOTE).unwrap();
    let (mut cx, window) = open_workbench(dir.path());
    let toggle = |cx: &mut HeadlessAppContext| {
        update(cx, window, |w, window, cx| w.run("hackdesk.outline.view", window, cx));
    };
    let rows = |cx: &mut HeadlessAppContext| {
        read(cx, window, |w, app| {
            let outline = w.desk.outline(w.desk.tabs.active_tab().unwrap())?;
            Some(outline.read(app).rows_as_text().len())
        })
    };
    toggle(&mut cx);
    press(&mut cx, window, "down left");
    assert_eq!(rows(&mut cx), Some(4));
    toggle(&mut cx);
    assert_eq!(rows(&mut cx), None);
    toggle(&mut cx);
    assert_eq!(rows(&mut cx), Some(4));

    press(&mut cx, window, "end alt-up enter");
    assert_eq!(rows(&mut cx), None);
    let shown = read(&mut cx, window, |w, app| {
        let editor = w.active_editor().unwrap().read(app);
        assert_eq!(editor.shown(), Some("## Days"));
        assert_eq!(&editor.doc.text[editor.doc.cursor()..][..7], "## Days");
        w.desk.is_dirty(w.desk.tabs.active_tab().unwrap())
    });
    assert!(shown, "moving a section changes the note");
    press(&mut cx, window, "x");
    assert!(text(&mut cx, window).contains("x## Days"));
}
