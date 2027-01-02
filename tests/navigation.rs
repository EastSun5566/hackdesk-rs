//! The codes that show while Command is held. Ports `KeyboardNavigation.test.tsx` and the hints of
//! `ui-regressions.spec.ts`.

mod common;

use common::workbench::{close_tabs, open_note, read, rows, tabs, text, update};
use common::{click, hold, open_workbench, open_workbench_on, press, redraw};
use gpui::{Focusable, HeadlessAppContext, Modifiers, MouseButton, WindowHandle};
use hackdesk_rs::keymap::Platform;
use hackdesk_rs::settings_dialog::Page;
use hackdesk_rs::workbench::{HINT_DELAY, Workbench};
use std::collections::{HashMap, HashSet};
use std::fs;

struct Test {
    _dir: tempfile::TempDir,
    cx: HeadlessAppContext,
    window: WindowHandle<Workbench>,
}

impl Test {
    /// Two notes in a folder, the first one open, and the keyboard in the tree.
    fn open() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("Projects")).unwrap();
        fs::write(dir.path().join("Projects/inside.md"), "inside").unwrap();
        fs::write(dir.path().join("alpha.md"), "alpha").unwrap();
        fs::write(dir.path().join("beta.md"), "beta").unwrap();
        let (mut cx, window) = open_workbench_on(Some(Platform::Mac), dir.path(), Some(dir.path()));
        // It opened with the newest note.
        close_tabs(&mut cx, window);
        open_note(&mut cx, window, "alpha");
        let mut test = Self { _dir: dir, cx, window };
        test.focus_tree();
        test
    }

    fn focus_tree(&mut self) {
        update(&mut self.cx, self.window, |w, window, cx| window.focus(&w.focus_handle(cx), cx));
    }

    fn press(&mut self, keys: &'static str) {
        press(&mut self.cx, self.window, keys);
    }

    fn hold(&mut self) {
        hold(&mut self.cx, self.window, Modifiers::command());
        self.cx.advance_clock(HINT_DELAY);
        redraw(&mut self.cx, self.window);
    }

    fn release(&mut self) {
        hold(&mut self.cx, self.window, Modifiers::default());
    }

    /// The codes that show, by what they lead to.
    fn codes(&mut self) -> HashMap<String, String> {
        let hints = read(&mut self.cx, self.window, |w, _| w.navigation_hints());
        hints.into_iter().map(|(id, code, _)| (id, code)).collect()
    }

    fn shown(&mut self) -> bool {
        !self.codes().is_empty()
    }

    /// Types the code of something, with Command held.
    fn go(&mut self, id: &str) {
        let code = self.codes().remove(id).unwrap_or_else(|| panic!("no code for {id}"));
        for letter in code.chars() {
            self.press(Box::leak(format!("cmd-{letter}").into_boxed_str()));
        }
    }

    fn open_tab(&mut self) -> String {
        read(&mut self.cx, self.window, |w, _| w.desk.tabs.active_tab().unwrap().title.clone())
    }
}

#[test]
fn they_show_after_a_moment_and_never_for_a_shortcut() {
    let mut test = Test::open();
    hold(&mut test.cx, test.window, Modifiers::command());
    assert!(!test.shown());
    test.cx.advance_clock(HINT_DELAY / 2);
    redraw(&mut test.cx, test.window);
    assert!(!test.shown());
    // A shortcut before the codes come still does what it does, and they stay away.
    test.press("cmd-b");
    assert!(read(&mut test.cx, test.window, |w, _| !w.shows_sidebar()));
    test.cx.advance_clock(HINT_DELAY * 2);
    redraw(&mut test.cx, test.window);
    assert!(!test.shown());
    test.release();
    test.press("cmd-b");
    test.focus_tree();
    // Let go too early.
    hold(&mut test.cx, test.window, Modifiers::command());
    test.release();
    test.cx.advance_clock(HINT_DELAY * 2);
    redraw(&mut test.cx, test.window);
    assert!(!test.shown());
    test.hold();
    assert!(test.shown());
    test.release();
    assert!(!test.shown());
}

#[test]
fn a_code_opens_a_note_a_tab_or_a_folder() {
    let mut test = Test::open();
    test.hold();
    let codes = test.codes();
    assert_eq!(codes.values().collect::<HashSet<_>>().len(), codes.len(), "{codes:?}");
    let note = |test: &mut Test, title| {
        let id = common::workbench::note_id(&mut test.cx, test.window, title);
        format!("note-row:{id}")
    };
    let beta = note(&mut test, "beta");
    test.go(&beta);
    assert!(!test.shown());
    test.release();
    assert_eq!(test.open_tab(), "beta");
    assert_eq!(tabs(&mut test.cx, test.window), ["alpha", "beta"]);

    test.focus_tree();
    test.hold();
    let tab = test.codes().into_keys().filter(|id| id.starts_with("tab:")).min().unwrap();
    test.go(&tab);
    test.release();
    assert_eq!(test.open_tab(), "alpha");

    test.focus_tree();
    assert!(!rows(&mut test.cx, test.window).contains(&"  inside".to_owned()));
    test.hold();
    let folder = test.codes().into_keys().find(|id| id.starts_with("folder:")).unwrap();
    test.go(&folder);
    test.release();
    assert!(rows(&mut test.cx, test.window).contains(&"  inside".to_owned()));
}

#[test]
fn a_code_gives_a_button_the_keyboard_and_enter_presses_it() {
    let mut test = Test::open();
    let sidebar = |test: &mut Test| read(&mut test.cx, test.window, |w, _| w.shows_sidebar());
    test.hold();
    test.go("app:toggle-navigator");
    test.release();
    assert!(sidebar(&mut test));
    test.press("enter");
    assert!(!sidebar(&mut test));
    test.press("cmd-b");
    assert!(sidebar(&mut test));
    assert_eq!(text(&mut test.cx, test.window), "alpha");
    test.focus_tree();
    // In the tabs, where Enter would open the tab under the cursor.
    test.hold();
    let id = test.codes().into_keys().find(|id| id.ends_with(":actions")).unwrap();
    test.go(&id);
    test.release();
    test.press("enter");
    assert!(read(&mut test.cx, test.window, |w, _| w.menu().is_some()));
}

#[test]
fn letters_narrow_the_codes_and_other_keys_end_them() {
    let mut test = Test::open();
    test.hold();
    let all = test.codes();
    let first = all["finder"].chars().next().unwrap();
    test.press(Box::leak(format!("cmd-{first}").into_boxed_str()));
    let some = test.codes();
    assert!(some.len() < all.len() && some.values().all(|code| code.starts_with(first)), "{some:?}");
    test.press("cmd-backspace");
    assert_eq!(test.codes(), all);
    test.press("cmd-escape");
    assert!(!test.shown());
    // They stay away until the key was let go, and are the same after that.
    test.cx.advance_clock(HINT_DELAY * 2);
    redraw(&mut test.cx, test.window);
    assert!(!test.shown());
    test.release();
    test.hold();
    assert_eq!(test.codes(), all);
    // A shortcut ends them and runs.
    test.press("cmd-b");
    assert!(!test.shown());
    assert!(read(&mut test.cx, test.window, |w, _| !w.shows_sidebar()));
    test.release();
    test.press("cmd-b");
    // So do another held key, a click, and something new to reach.
    test.focus_tree();
    test.hold();
    hold(&mut test.cx, test.window, Modifiers::command() | Modifiers::shift());
    assert!(!test.shown());
    test.release();
    test.hold();
    assert!(test.shown());
    click(&mut test.cx, test.window, (700., 500.), MouseButton::Left, 1);
    assert!(!test.shown());
    test.release();
    test.focus_tree();
    test.hold();
    fs::write(test._dir.path().join("gamma.md"), "gamma").unwrap();
    update(&mut test.cx, test.window, |w, _, cx| w.rescan(cx));
    redraw(&mut test.cx, test.window);
    assert!(!test.shown());
}

#[test]
fn in_the_editor_only_shortcuts_show() {
    let mut test = Test::open();
    open_note(&mut test.cx, test.window, "alpha");
    test.hold();
    let hints = read(&mut test.cx, test.window, |w, _| w.navigation_hints());
    assert!(hints.iter().all(|(_, code, keys)| code.is_empty() && keys.is_some()), "{hints:?}");
    assert!(hints.iter().any(|(id, ..)| id == "app:toggle-navigator"));
    test.press("cmd-d");
    test.release();
    assert_eq!(text(&mut test.cx, test.window), "alpha");
    // From elsewhere a code leads back to the text.
    test.focus_tree();
    test.hold();
    let id = test.codes().into_keys().find(|id| id.starts_with("editor:")).unwrap();
    test.go(&id);
    test.release();
    test.press("x");
    assert!(text(&mut test.cx, test.window).contains('x'));
}

#[test]
fn menus_and_dialogs_have_none_and_they_can_be_turned_off() {
    let mut test = Test::open();
    test.press("cmd-k");
    test.hold();
    assert!(!test.shown());
    test.release();
    test.press("escape");
    test.focus_tree();
    test.hold();
    assert!(test.shown());
    test.release();
    let file = test._dir.path().join(".hackdesk/native/preferences.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, r#"{"holdHints": false}"#).unwrap();
    let (cx, window) = open_workbench(test._dir.path());
    (test.cx, test.window) = (cx, window);
    hold(&mut test.cx, test.window, Modifiers::control());
    test.cx.advance_clock(HINT_DELAY);
    redraw(&mut test.cx, test.window);
    assert!(!test.shown());
}

/// Every code on every page of the settings leads to the control it is on: as many stops for Tab as there
/// are controls, in the same order.
#[test]
fn in_the_settings_each_control_has_a_code() {
    let mut test = Test::open();
    for page in Page::ALL {
        update(&mut test.cx, test.window, |w, window, cx| w.open_settings(page, window, cx));
        let focused = |test: &mut Test| {
            test.cx.update_window(test.window.into(), |_, window, cx| window.focused(cx)).unwrap().unwrap()
        };
        // Tab goes around the dialog, from its search box.
        let start = focused(&mut test);
        let mut stops = vec![start.clone()];
        loop {
            test.press("tab");
            let now = focused(&mut test);
            if now == start {
                break;
            }
            assert!(stops.len() < 300, "Tab never comes back on {page:?}");
            stops.push(now);
        }
        test.hold();
        let codes = test.codes();
        assert!(codes.keys().any(|id| id.starts_with("page:")), "{page:?}: {codes:?}");
        // One thing for each page and one for each stop, in the order they are drawn. The list of pages is
        // a stop without a code.
        let mut controls: Vec<usize> =
            codes.keys().filter_map(|id| id.strip_prefix("control:")?.parse().ok()).collect();
        controls.sort();
        let last = *controls.last().unwrap();
        for thing in [controls[0], controls[controls.len() / 2], last] {
            if !test.shown() {
                test.hold();
            }
            test.go(&format!("control:{thing}"));
            test.release();
            let stop = if thing == 0 { 0 } else { thing - Page::ALL.len() };
            assert_eq!(focused(&mut test), stops[stop], "{page:?}, control {thing} of {controls:?}");
        }
        test.press("escape");
    }
}
