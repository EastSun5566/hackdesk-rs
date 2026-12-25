//! Notes shown as slides. Tests have no web view, so what the page itself does is not tested here
//! (`web/slides/src/main.ts`); how a tab and the presenting window hold the slides is.

mod common;

use common::workbench::{open_note, read, update};
use gpui::{AnyWindowHandle, HeadlessAppContext};
use hackdesk_rs::slides::{Place, Slides};
use hackdesk_rs::workbench::Workbench;

const DECK: &str = "---\ntype: slide\n---\n\n# Welcome\n\n---\n\n## Agenda\n";

fn vault() -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("Deck.md"), DECK).unwrap();
    std::fs::write(folder.path().join("Plain.md"), "# Plain\n").unwrap();
    folder
}

fn slides_text(w: &Workbench, cx: &gpui::App) -> Option<String> {
    let tab = w.desk.tabs.active_tab()?;
    Some(w.desk.slides(tab)?.read(cx).text().to_owned())
}

/// The windows that present slides.
fn presenting(cx: &mut HeadlessAppContext) -> Vec<AnyWindowHandle> {
    cx.run_until_parked();
    cx.update(|app| app.windows().into_iter().filter(|w| w.downcast::<Slides>().is_some()).collect())
}

#[test]
fn a_tab_shows_its_note_as_slides_and_they_follow_the_typing() {
    let folder = vault();
    let (mut cx, window) = common::open_workbench(folder.path());
    open_note(&mut cx, window, "Deck");
    update(&mut cx, window, |w, window, cx| w.run("hackdesk.slides.view", window, cx));
    assert_eq!(read(&mut cx, window, slides_text).as_deref(), Some(DECK));

    // The other pane has the same note's editor.
    update(&mut cx, window, |w, window, cx| {
        w.run("split-pane-right", window, cx);
        w.run("hackdesk.slides.view", window, cx);
    });
    assert_eq!(read(&mut cx, window, slides_text), None);
    common::press(&mut cx, window, "end N e w");
    update(&mut cx, window, |w, window, cx| w.run("focus-previous-pane", window, cx));
    assert!(read(&mut cx, window, slides_text).unwrap().contains("New"));
}

#[test]
fn a_note_is_presented_in_one_window_of_its_own() {
    let folder = vault();
    let (mut cx, window) = common::open_workbench(folder.path());
    open_note(&mut cx, window, "Deck");
    update(&mut cx, window, |w, window, cx| w.run("present-note", window, cx));
    let first = presenting(&mut cx);
    assert_eq!(first.len(), 1);

    // Presenting again shows the new slides, from the first one, in the same window.
    open_note(&mut cx, window, "Plain");
    update(&mut cx, window, |w, window, cx| w.run("present-note", window, cx));
    assert_eq!(presenting(&mut cx), first);
    let slides = first[0].downcast::<Slides>().unwrap();
    cx.update(|app| {
        let slides = slides.read(app).unwrap();
        assert_eq!((slides.text(), slides.place()), ("# Plain\n", Place::default()));
    });

    // The window closes while the key goes down, so there is no window for it to go up in.
    let escape = gpui::Keystroke::parse("escape").unwrap();
    cx.update_window(first[0], |_, window, cx| window.dispatch_keystroke(escape, cx)).unwrap();
    assert_eq!(presenting(&mut cx), []);
}
