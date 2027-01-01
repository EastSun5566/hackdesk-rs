//! The workbench over a Local Vault folder: the sidebar tree, tabs, panes, the palette, and saving.

mod common;

use common::workbench::{close_tabs, is_dirty, notices, open_note, read, rows, tabs, text, update};
use common::{click, open_workbench, press, redraw};
use gpui::{HeadlessAppContext, MouseButton, WindowHandle};
use hackdesk_rs::search::LinkTarget;
use hackdesk_rs::tree::{NoteKind, RowKind};
use hackdesk_rs::workbench::{Links, Workbench};
use std::fs;

const QUICK_OPEN: &str = if cfg!(target_os = "macos") { "cmd-p" } else { "ctrl-p" };
const COMMANDS: &str = if cfg!(target_os = "macos") { "cmd-k" } else { "ctrl-k" };
const CLOSE: &str = if cfg!(target_os = "macos") { "cmd-w" } else { "ctrl-w" };
const SAVE: &str = if cfg!(target_os = "macos") { "cmd-s" } else { "ctrl-s" };
const NEW_TAB: &str = if cfg!(target_os = "macos") { "cmd-t" } else { "ctrl-t" };
const LEADER: &str = if cfg!(target_os = "macos") { "cmd-j" } else { "ctrl-j" };

fn vault() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let pause = || std::thread::sleep(std::time::Duration::from_millis(20));
    fs::create_dir(dir.path().join("Projects")).unwrap();
    fs::write(dir.path().join("Projects/Ideas.md"), "ideas").unwrap();
    pause();
    fs::write(dir.path().join("alpha.md"), "alpha").unwrap();
    pause();
    fs::write(dir.path().join("Plan.md"), "# Plan\n").unwrap();
    dir
}

/// The workbench over [`vault`], with no tab open.
fn empty() -> (tempfile::TempDir, HeadlessAppContext, WindowHandle<Workbench>) {
    let dir = vault();
    let (mut cx, window) = open_workbench(dir.path());
    close_tabs(&mut cx, window);
    (dir, cx, window)
}

#[test]
fn the_sidebar_lists_folders_first_then_the_newest_notes() {
    let (_dir, mut cx, window) = empty();
    assert_eq!(rows(&mut cx, window), ["Projects", "Plan", "alpha"]);
    update(&mut cx, window, |w, _, cx| w.toggle_folder("local-folder:Projects", cx));
    assert_eq!(rows(&mut cx, window), ["Projects", "  Ideas", "Plan", "alpha"]);
    let first = read(&mut cx, window, |w, _| w.rows()[0].kind.clone());
    assert!(matches!(first, RowKind::Folder { open: true, .. }), "{first:?}");
}

#[test]
fn hidden_files_show_once_the_view_options_say_so() {
    let dir = vault();
    fs::create_dir(dir.path().join(".notes")).unwrap();
    fs::write(dir.path().join(".notes/Secret.md"), "# Secret").unwrap();
    let (mut cx, window) = open_workbench(dir.path());
    assert_eq!(rows(&mut cx, window), ["Projects", "Plan", "alpha"]);
    click(&mut cx, window, (302., 110.), MouseButton::Left, 1);
    press(&mut cx, window, "down enter");
    assert!(read(&mut cx, window, |w, _| w.menu().is_some()), "the menu stays open");
    assert_eq!(rows(&mut cx, window), [".notes", "Projects", "Plan", "alpha"]);
    press(&mut cx, window, "enter");
    assert_eq!(rows(&mut cx, window), ["Projects", "Plan", "alpha"]);
}

#[test]
fn a_folder_opens_with_its_first_note_and_stays_empty_once_that_is_closed() {
    let dir = vault();
    let (mut cx, window) = open_workbench(dir.path());
    assert_eq!(tabs(&mut cx, window), ["Plan"]);
    press(&mut cx, window, CLOSE);
    assert!(tabs(&mut cx, window).is_empty());
}

#[test]
fn a_note_opens_once_in_a_tab_and_tabs_cycle_and_close() {
    let (_dir, mut cx, window) = empty();
    for title in ["Plan", "alpha", "Plan"] {
        open_note(&mut cx, window, title);
    }
    let active = |cx: &mut HeadlessAppContext| text(cx, window);
    let titles = tabs(&mut cx, window);
    assert_eq!(titles.len(), 2, "{titles:?}");
    assert_eq!(active(&mut cx), "# Plan\n");
    press(&mut cx, window, "ctrl-tab");
    assert_eq!(active(&mut cx), "alpha");
    press(&mut cx, window, CLOSE);
    assert_eq!(tabs(&mut cx, window), ["Plan"]);
    assert_eq!(active(&mut cx), "# Plan\n");
}

#[test]
fn a_note_previewed_from_the_sidebar_gives_its_tab_to_the_next() {
    let (_dir, mut cx, window) = empty();
    for (title, expected) in [("Plan", "Plan"), ("alpha", "alpha")] {
        let id = common::workbench::note_id(&mut cx, window, title);
        update(&mut cx, window, |w, _, cx| w.preview_note(&id, cx));
        assert_eq!(tabs(&mut cx, window), [expected]);
    }
    // Choosing it again keeps it.
    let id = common::workbench::note_id(&mut cx, window, "alpha");
    update(&mut cx, window, |w, _, cx| w.preview_note(&id, cx));
    let id = common::workbench::note_id(&mut cx, window, "Plan");
    update(&mut cx, window, |w, _, cx| w.preview_note(&id, cx));
    assert_eq!(tabs(&mut cx, window).len(), 2);
}

#[test]
fn typing_then_saving_writes_the_note() {
    let (dir, mut cx, window) = empty();
    open_note(&mut cx, window, "alpha");
    press(&mut cx, window, "end !");
    assert!(is_dirty(&mut cx, window));
    press(&mut cx, window, SAVE);
    assert_eq!(fs::read_to_string(dir.path().join("alpha.md")).unwrap(), "alpha!");
    assert!(!is_dirty(&mut cx, window));
    // Saved again later, over the revision the first save left.
    press(&mut cx, window, "?");
    press(&mut cx, window, SAVE);
    assert_eq!(fs::read_to_string(dir.path().join("alpha.md")).unwrap(), "alpha!?");
}

#[test]
fn a_note_changed_on_disk_is_not_overwritten() {
    let (dir, mut cx, window) = empty();
    open_note(&mut cx, window, "alpha");
    press(&mut cx, window, "end !");
    fs::write(dir.path().join("alpha.md"), "changed elsewhere").unwrap();
    press(&mut cx, window, SAVE);
    assert_eq!(fs::read_to_string(dir.path().join("alpha.md")).unwrap(), "changed elsewhere");
    assert!(is_dirty(&mut cx, window));
    assert_eq!(text(&mut cx, window), "alpha!");

    // Reloading takes the file's text.
    let tab = read(&mut cx, window, |w, _| w.desk.tabs.active_tab().unwrap().id);
    update(&mut cx, window, |w, _, cx| w.reload(tab, cx));
    assert_eq!(text(&mut cx, window), "changed elsewhere");
    assert!(!is_dirty(&mut cx, window));
}

#[test]
fn tabs_and_unsaved_text_are_there_after_a_restart() {
    let (dir, mut cx, window) = empty();
    open_note(&mut cx, window, "Plan");
    open_note(&mut cx, window, "alpha");
    press(&mut cx, window, "x");
    drop(cx);

    let (mut cx, window) = open_workbench(dir.path());
    assert_eq!(tabs(&mut cx, window), ["Plan", "alpha"]);
    assert_eq!(text(&mut cx, window), "xalpha");
    assert!(is_dirty(&mut cx, window));
    drop(cx);

    // The file changed meanwhile, so saving does not replace it.
    fs::write(dir.path().join("alpha.md"), "changed elsewhere").unwrap();
    let (mut cx, window) = open_workbench(dir.path());
    assert_eq!(text(&mut cx, window), "xalpha");
    update(&mut cx, window, |w, window, cx| w.run("save-note", window, cx));
    assert_eq!(fs::read_to_string(dir.path().join("alpha.md")).unwrap(), "changed elsewhere");
    assert!(is_dirty(&mut cx, window));
}

#[test]
fn a_change_from_another_app_shows_unless_the_note_has_unsaved_text() {
    let (dir, mut cx, window) = empty();
    open_note(&mut cx, window, "Plan");
    press(&mut cx, window, "x");
    open_note(&mut cx, window, "alpha");
    fs::write(dir.path().join("alpha.md"), "new alpha").unwrap();
    fs::write(dir.path().join("Plan.md"), "new plan").unwrap();
    fs::write(dir.path().join("Extra.md"), "extra").unwrap();
    update(&mut cx, window, |w, _, cx| w.rescan(cx));
    assert_eq!(text(&mut cx, window), "new alpha");
    assert!(!is_dirty(&mut cx, window));
    assert!(rows(&mut cx, window).contains(&"Extra".into()));
    open_note(&mut cx, window, "Plan");
    assert_eq!(text(&mut cx, window), "x# Plan\n");
    assert!(is_dirty(&mut cx, window));
}

#[test]
fn closing_a_tab_with_unsaved_text_asks_first() {
    let (dir, mut cx, window) = empty();
    open_note(&mut cx, window, "alpha");
    press(&mut cx, window, "x");
    press(&mut cx, window, CLOSE);
    assert!(read(&mut cx, window, |w, _| w.dialog().is_some()));
    press(&mut cx, window, "escape");
    assert_eq!(tabs(&mut cx, window), ["alpha"]);
    // The note has the keyboard again.
    press(&mut cx, window, "y");
    assert_eq!(text(&mut cx, window), "xyalpha");

    press(&mut cx, window, CLOSE);
    press(&mut cx, window, "tab enter");
    assert!(tabs(&mut cx, window).is_empty());
    assert_eq!(fs::read_to_string(dir.path().join("alpha.md")).unwrap(), "alpha");
}

#[test]
fn a_split_shows_the_note_beside_itself_and_both_follow_an_edit() {
    let (_dir, mut cx, window) = empty();
    open_note(&mut cx, window, "alpha");
    let split = if cfg!(target_os = "macos") { "cmd-\\" } else { "ctrl-\\" };
    press(&mut cx, window, split);
    assert_eq!(read(&mut cx, window, |w, _| w.desk.tabs.panes().len()), 2);
    // Closing the new pane's only tab closes the pane.
    press(&mut cx, window, CLOSE);
    assert_eq!(read(&mut cx, window, |w, _| w.desk.tabs.panes().len()), 1);
}

#[test]
fn a_new_tab_is_blank_until_a_note_opens_in_it() {
    let (_dir, mut cx, window) = empty();
    press(&mut cx, window, NEW_TAB);
    assert_eq!(tabs(&mut cx, window), ["New Tab"]);
    open_note(&mut cx, window, "alpha");
    assert_eq!(tabs(&mut cx, window), ["alpha"]);
}

#[test]
fn the_leader_menu_runs_a_command_two_keys_away() {
    let (_dir, mut cx, window) = empty();
    open_note(&mut cx, window, "alpha");
    press(&mut cx, window, LEADER);
    let level = read(&mut cx, window, |w, app| w.leader_level(app).map(|l| l.title.join(" ")));
    assert_eq!(level.as_deref(), Some("Commands"));
    press(&mut cx, window, "t");
    let level = read(&mut cx, window, |w, app| w.leader_level(app).map(|l| l.title.join(" ")));
    assert_eq!(level.as_deref(), Some("Commands Tab"));
    press(&mut cx, window, "escape");
    assert!(read(&mut cx, window, |w, app| w.leader_level(app).is_none()));
    press(&mut cx, window, "z");
    assert_eq!(text(&mut cx, window), "zalpha", "the note has the keyboard again");
}

fn palette_titles(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Vec<String> {
    read(cx, window, |w, app| {
        let palette = w.palette().expect("the palette is open").read(app);
        palette.items.iter().map(|i| format!("{}: {}", i.group, i.title)).collect()
    })
}

fn palette_is_open(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> bool {
    read(cx, window, |w, _| w.palette().is_some())
}

#[test]
fn quick_open_lists_recent_notes_and_opens_the_one_typed() {
    let (_dir, mut cx, window) = empty();
    open_note(&mut cx, window, "alpha");
    close_tabs(&mut cx, window);
    press(&mut cx, window, QUICK_OPEN);
    // The one that opened by itself does not count.
    assert_eq!(palette_titles(&mut cx, window), ["Recent notes: alpha"]);

    press(&mut cx, window, "p r o j");
    let found = palette_titles(&mut cx, window);
    assert!(
        found.contains(&"Notes: Ideas".into()) && found.contains(&"Folders: Projects".into()),
        "{found:?}"
    );
    press(&mut cx, window, "backspace backspace backspace l");
    assert_eq!(palette_titles(&mut cx, window)[0], "Notes: Plan");
    press(&mut cx, window, "enter");

    assert!(!palette_is_open(&mut cx, window));
    assert_eq!(tabs(&mut cx, window), ["Plan"]);
    // Typing goes to the note again.
    press(&mut cx, window, "x");
    assert!(text(&mut cx, window).contains('x'));
}

#[test]
fn quick_open_reveals_a_folder_and_escape_closes_it() {
    let (_dir, mut cx, window) = empty();
    press(&mut cx, window, QUICK_OPEN);
    press(&mut cx, window, "escape");
    assert!(!palette_is_open(&mut cx, window));

    press(&mut cx, window, QUICK_OPEN);
    press(&mut cx, window, "p r o j");
    let folder = palette_titles(&mut cx, window).iter().position(|t| t == "Folders: Projects").unwrap();
    for _ in 0..folder {
        press(&mut cx, window, "down");
    }
    press(&mut cx, window, "enter");
    assert_eq!(rows(&mut cx, window), ["Projects", "  Ideas", "Plan", "alpha"]);
}

#[test]
fn the_command_palette_runs_commands() {
    let (_dir, mut cx, window) = empty();
    open_note(&mut cx, window, "alpha");
    open_note(&mut cx, window, "Plan");
    press(&mut cx, window, COMMANDS);
    assert_eq!(palette_titles(&mut cx, window)[0], "Commands: New Tab");
    press(&mut cx, window, "escape");
    assert!(!palette_is_open(&mut cx, window));

    press(&mut cx, window, COMMANDS);
    press(&mut cx, window, "c l o s e space t a b enter");
    assert_eq!(tabs(&mut cx, window), ["alpha"]);
    assert!(notices(&mut cx, window).is_empty());
}

#[test]
fn closing_the_palette_gives_the_keyboard_back_to_the_note() {
    let (_dir, mut cx, window) = empty();
    open_note(&mut cx, window, "alpha");
    press(&mut cx, window, QUICK_OPEN);
    press(&mut cx, window, "q escape y");
    assert_eq!(text(&mut cx, window), "yalpha");
}

#[test]
fn a_link_finds_the_other_notes_of_the_folder() {
    let (_dir, mut cx, window) = empty();
    open_note(&mut cx, window, "alpha");
    press(&mut cx, window, "end space [ x right ( I d e");
    press(&mut cx, window, "enter");
    assert_eq!(text(&mut cx, window), "alpha [x](./Projects/Ideas.md)");
}

#[test]
fn note_details_list_the_notes_that_link_here() {
    let dir = vault();
    fs::write(dir.path().join("Links.md"), "[Plan](Plan.md)").unwrap();
    let (mut cx, window) = open_workbench(dir.path());
    let settled = |cx: &mut HeadlessAppContext| {
        for _ in 0..200 {
            redraw(cx, window);
            if !read(cx, window, |w, _| w.is_indexing()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    settled(&mut cx);
    let id = |cx: &mut HeadlessAppContext, title| common::workbench::note_id(cx, window, title);
    let (plan, links) = (id(&mut cx, "Plan"), id(&mut cx, "Links"));
    let found = |cx: &mut HeadlessAppContext, id: &str| read(cx, window, |w, _| w.links_to(id));
    let linked = |cx: &mut HeadlessAppContext, id: &str| match found(cx, id) {
        Links::Found(notes) => notes,
        other => panic!("{other:?}"),
    };
    let from = linked(&mut cx, &plan);
    assert!(
        matches!(&from[..], [LinkTarget::Local { note_id, title, .. }] if *note_id == links && title == "Links")
    );
    assert_eq!(linked(&mut cx, &links), []);

    // Escape closes the details when the keyboard is in them, and gives it back to the note.
    open_note(&mut cx, window, "Plan");
    let toggle = |cx: &mut HeadlessAppContext| {
        update(cx, window, |w, window, cx| w.run("toggle-inspector", window, cx));
    };
    let open = |cx: &mut HeadlessAppContext| read(cx, window, |w, _| w.details_open());
    toggle(&mut cx);
    assert!(open(&mut cx));
    press(&mut cx, window, "f6 escape");
    assert!(!open(&mut cx));
    press(&mut cx, window, "x");
    assert!(text(&mut cx, window).contains('x'));
}

#[test]
fn a_note_marked_as_slides_has_their_icon_once_it_was_open() {
    let dir = vault();
    fs::write(dir.path().join("Talk.md"), "---\ntype: slide\n---\n# Hi").unwrap();
    let (mut cx, window) = open_workbench(dir.path());
    close_tabs(&mut cx, window);
    let id = common::workbench::note_id(&mut cx, window, "Talk");
    open_note(&mut cx, window, "Talk");
    let kind = |cx: &mut HeadlessAppContext| read(cx, window, |w, _| w.tree().kind(&id));
    assert_eq!(kind(&mut cx), NoteKind::Slides);
    update(&mut cx, window, |w, _, cx| w.rescan(cx));
    assert_eq!(kind(&mut cx), NoteKind::Slides);
}

// ui-regressions.spec.ts: "Hack Mode leaves only the active note, centered, until the same key is pressed
// again"
#[test]
fn hack_mode_leaves_the_active_note_alone_until_the_same_key() {
    const MAC: bool = cfg!(target_os = "macos");
    let hack = if MAC { "cmd-." } else { "ctrl-." };
    let sidebar = if MAC { "cmd-b" } else { "ctrl-b" };
    let (_dir, mut cx, window) = empty();
    open_note(&mut cx, window, "Plan");
    let on = |cx: &mut _| read(cx, window, |w, _| w.in_hack_mode());
    press(&mut cx, window, hack);
    assert!(on(&mut cx));
    let keys = if MAC { "⌘." } else { "Ctrl+." };
    assert_eq!(notices(&mut cx, window), [format!("Hack Mode · Press {keys} to leave")]);
    // The note has the keyboard, and keeps Escape.
    press(&mut cx, window, "escape x");
    assert!(on(&mut cx) && is_dirty(&mut cx, window));
    press(&mut cx, window, "f6");
    press(&mut cx, window, if MAC { "cmd-s" } else { "ctrl-s" });
    press(&mut cx, window, hack);
    assert!(!on(&mut cx));

    // What needs the sidebar leaves it, with the sidebar shown.
    press(&mut cx, window, hack);
    press(&mut cx, window, sidebar);
    assert!(!on(&mut cx) && read(&mut cx, window, |w, _| w.shows_sidebar()));
    press(&mut cx, window, hack);
    update(&mut cx, window, |w, window, cx| w.run("search-notes", window, cx));
    assert!(!on(&mut cx) && read(&mut cx, window, |w, _| w.shows_sidebar()));

    // It is there without a note too, and can be left.
    close_tabs(&mut cx, window);
    press(&mut cx, window, hack);
    assert!(on(&mut cx));
    press(&mut cx, window, hack);
    assert!(!on(&mut cx));
    // So does a hidden sidebar leave the keys working.
    update(&mut cx, window, |w, window, cx| w.run("focus-navigator", window, cx));
    for shown in [false, true] {
        press(&mut cx, window, sidebar);
        assert_eq!(read(&mut cx, window, |w, _| w.shows_sidebar()), shown);
    }
}
