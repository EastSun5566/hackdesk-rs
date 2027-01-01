//! Working with files in the sidebar's tree: several rows at once, undoing moves, and files from and
//! for other apps.

mod common;

use common::workbench::{close_tabs, notices, open_note, read, rows, tabs, update};
use common::{click, click_with, drag, drop_files, hold_files, open_workbench, press, redraw, release};
use gpui::{HeadlessAppContext, Modifiers, MouseButton, WindowHandle};
use hackdesk_rs::workbench::{FileClipboard, Workbench};
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

const MAC: bool = cfg!(target_os = "macos");
const UNDO: &str = if MAC { "cmd-z" } else { "ctrl-z" };
const REDO: &str = if MAC { "cmd-shift-z" } else { "ctrl-shift-z" };
const COPY: &str = if MAC { "cmd-c" } else { "ctrl-c" };
const PASTE: &str = if MAC { "cmd-v" } else { "ctrl-v" };
const ALL: &str = if MAC { "cmd-a" } else { "ctrl-a" };
const DELETE: &str = if MAC { "cmd-backspace" } else { "ctrl-backspace" };

/// What was copied, shared with the test.
#[derive(Clone, Default)]
struct Clipboard(Rc<RefCell<Vec<PathBuf>>>);

impl FileClipboard for Clipboard {
    fn copy(&self, paths: &[PathBuf]) -> Result<(), String> {
        *self.0.borrow_mut() = paths.to_vec();
        Ok(())
    }

    fn paste(&self) -> Vec<PathBuf> {
        self.0.borrow().clone()
    }
}

struct Tree {
    dir: tempfile::TempDir,
    cx: HeadlessAppContext,
    window: WindowHandle<Workbench>,
    clipboard: Clipboard,
}

impl Tree {
    /// A workbench over these files, with no tab open. The later a note, the further up it is listed.
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for (path, content) in files {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
            std::thread::sleep(Duration::from_millis(15));
        }
        let (mut cx, window) = open_workbench(dir.path());
        close_tabs(&mut cx, window);
        let clipboard = Clipboard::default();
        let own = clipboard.clone();
        update(&mut cx, window, |w, _, _| {
            w.set_file_clipboard(own);
            w.set_trash(|path| if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) });
        });
        Self { dir, cx, window, clipboard }
    }

    fn rows(&mut self) -> Vec<String> {
        rows(&mut self.cx, self.window)
    }

    /// The middle of a row, or of the Files row over them.
    fn at(&mut self, name: &str) -> (f32, f32) {
        if name == "Files" {
            return (150., 110.);
        }
        let rows = self.rows();
        let row =
            rows.iter().position(|row| row.trim() == name).unwrap_or_else(|| panic!("{name}: {rows:?}"));
        (150., 132. + 34. * row as f32 + 16.)
    }

    fn click(&mut self, name: &str, modifiers: Modifiers) {
        let at = self.at(name);
        click_with(&mut self.cx, self.window, at, MouseButton::Left, 1, modifiers);
    }

    /// Puts the keyboard on a row. A click on a note opens it, and the keyboard goes there.
    fn focus(&mut self, name: &str) {
        self.menu(name);
        self.press("escape");
    }

    /// A click with Cmd or Ctrl.
    fn add(&mut self, name: &str) {
        self.click(name, if MAC { Modifiers::command() } else { Modifiers::control() });
    }

    fn press(&mut self, keys: &'static str) {
        press(&mut self.cx, self.window, keys);
    }

    /// Drags a row, and holds it over another.
    fn hold(&mut self, name: &str, onto: &str) -> (f32, f32) {
        let (from, to) = (self.at(name), self.at(onto));
        drag(&mut self.cx, self.window, from, &[(from.0, from.1 + 6.), (to.0, to.1 - 1.), to]);
        to
    }

    fn drag(&mut self, name: &str, onto: &str) {
        let to = self.hold(name, onto);
        release(&mut self.cx, self.window, to);
    }

    /// The selected rows, in order.
    fn selected(&mut self) -> Vec<String> {
        read(&mut self.cx, self.window, |w, _| w.selected_rows())
    }

    fn menu(&mut self, name: &str) -> Vec<String> {
        let at = self.at(name);
        click(&mut self.cx, self.window, at, MouseButton::Right, 1);
        read(&mut self.cx, self.window, |w, cx| {
            w.menu().unwrap().read(cx).labels().iter().map(|label| label.to_string()).collect()
        })
    }

    /// The files in a folder.
    fn list(&self, folder: &str) -> String {
        list(&self.dir.path().join(folder))
    }

    fn notices(&mut self) -> Vec<String> {
        notices(&mut self.cx, self.window)
    }

    fn copied(&self) -> Vec<String> {
        let name = |path: &PathBuf| path.file_name().unwrap().to_string_lossy().into_owned();
        self.clipboard.0.borrow().iter().map(name).collect()
    }
}

fn list(folder: &Path) -> String {
    let names = fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<_> = names.filter(|n| !n.starts_with('.') && !n.ends_with(".json")).collect();
    names.sort();
    names.join(" ")
}

fn several() -> Tree {
    Tree::new(&[
        ("Archive/Old.md", "# Old\n"),
        ("Trip/Plan.md", "# Plan\n"),
        ("Gamma.md", "# Gamma\n"),
        ("Beta.md", "# Beta\n"),
        ("Alpha.md", "# Alpha\n"),
    ])
}

// multi-select.spec.ts: "several notes and folders of a Local Vault are copied, moved and deleted together"
#[test]
fn several_rows_are_copied_moved_and_deleted_together() {
    let mut tree = several();
    assert_eq!(tree.rows(), ["Archive", "Trip", "Alpha", "Beta", "Gamma"]);
    tree.click("Alpha", Modifiers::default());
    assert_eq!(tree.selected(), ["Alpha"]);

    // Shift takes the rows between, and Cmd or Ctrl one more. None of them opens.
    tree.click("Gamma", Modifiers::shift());
    assert_eq!(tree.selected(), ["Alpha", "Beta", "Gamma"]);
    tree.add("Trip");
    tree.add("Gamma");
    assert_eq!(tree.selected(), ["Trip", "Alpha", "Beta"]);
    assert_eq!(tabs(&mut tree.cx, tree.window), ["Alpha"]);

    // The keys are for what is selected, wherever the keyboard is.
    tree.press(COPY);
    assert_eq!(tree.copied(), ["Trip", "Alpha.md", "Beta.md"]);

    // Any of them drags all of them, but not into one of themselves.
    tree.drag("Beta", "Trip");
    assert_eq!(tree.list("."), "Alpha.md Archive Beta.md Gamma.md Trip");
    tree.drag("Trip", "Archive");
    assert_eq!(tree.list("Archive"), "Alpha.md Beta.md Old.md Trip");
    assert_eq!(tree.list("."), "Archive Gamma.md");

    // They went into a closed folder, which opens for the open note. The menu moves them back.
    assert_eq!(tree.selected(), ["Alpha"]);
    tree.add("Trip");
    tree.add("Beta");
    assert_eq!(tree.menu("Alpha"), ["Copy 3 Items", "Move 3 Items to…", "Move 3 Items to Trash"]);
    tree.press("down down enter");
    tree.press("enter");
    assert_eq!(tree.list("."), "Alpha.md Archive Beta.md Gamma.md Trip");

    // One question deletes them.
    tree.add("Trip");
    tree.add("Beta");
    tree.press(DELETE);
    tree.press("tab enter");
    assert_eq!(tree.list("."), "Archive Gamma.md");
    assert!(tree.notices().contains(&"2 notes and 1 folder deleted.".to_owned()), "{:?}", tree.notices());
    assert!(!tabs(&mut tree.cx, tree.window).contains(&"Alpha".to_owned()));
}

// multi-select.spec.ts: "a note selected with its folder is dragged as part of it"
#[test]
fn a_note_selected_with_its_folder_is_part_of_it() {
    let mut tree = several();
    open_note(&mut tree.cx, tree.window, "Plan");
    assert_eq!(tree.selected(), ["Plan"]);
    tree.add("Trip");
    assert_eq!(tree.menu("Plan")[1], "Move 1 Item to…");
    tree.press("escape");
    tree.drag("Plan", "Archive");
    assert_eq!(tree.list("Archive/Trip"), "Plan.md");
}

#[test]
fn the_keyboard_selects_rows_too() {
    let mut tree = several();
    // A note that is open already takes the highlight back from a folder.
    for name in ["Alpha", "Trip", "Alpha"] {
        tree.click(name, Modifiers::default());
        assert_eq!(tree.selected(), [name]);
    }
    update(&mut tree.cx, tree.window, |w, _, cx| w.toggle_folder("local-folder:Trip", cx));
    tree.click("Alpha", Modifiers::default());
    tree.focus("Alpha");
    tree.press("shift-down");
    assert_eq!(tree.selected(), ["Alpha", "Beta"]);
    tree.press("shift-home");
    assert_eq!(tree.selected(), ["Archive", "Trip", "Alpha"]);
    tree.press("shift-end");
    assert_eq!(tree.selected(), ["Alpha", "Beta", "Gamma"]);
    tree.press("escape");
    assert_eq!(tree.selected(), ["Alpha"]);
    tree.press(ALL);
    assert_eq!(tree.selected().len(), 5);
    // Moving on goes back to one row, and so does a folder that hides one of them.
    tree.press("up");
    assert_eq!(tree.selected(), ["Alpha"]);
    update(&mut tree.cx, tree.window, |w, _, cx| w.toggle_folder("local-folder:Trip", cx));
    tree.press(ALL);
    assert_eq!(tree.selected().len(), 6);
    update(&mut tree.cx, tree.window, |w, _, cx| w.toggle_folder("local-folder:Trip", cx));
    assert_eq!(tree.selected(), ["Alpha"]);
}

// move-undo.spec.ts: "undo in the note tree takes moves back, and makes them again"
#[test]
fn undo_in_the_tree_takes_moves_back_and_redo_makes_them_again() {
    let mut tree = Tree::new(&[
        ("Archive/Plan.md", "# Old plan\n"),
        ("Trip/Map.md", "# Map\n"),
        ("Plan.md", "# New plan\n"),
        ("Beta.md", "# Beta\n"),
    ]);
    let top = "Archive Beta.md Plan.md Trip";
    tree.click("Beta", Modifiers::default());
    tree.drag("Beta", "Archive");
    assert_eq!(tree.list("Archive"), "Beta.md Plan.md");
    tree.press(UNDO);
    assert_eq!(tree.list("."), top);

    // Several, with a folder and a note whose name is taken there.
    tree.press("escape");
    update(&mut tree.cx, tree.window, |w, _, cx| {
        for id in ["local-folder:Archive", "local-folder:Trip"] {
            if w.rows().iter().any(|row| matches!(&row.kind, hackdesk_rs::tree::RowKind::Folder { id: f, open: true, .. } if f == id)) {
                w.toggle_folder(id, cx);
            }
        }
    });
    tree.click("Plan", Modifiers::default());
    tree.add("Trip");
    tree.drag("Trip", "Archive");
    assert_eq!(tree.list("Archive"), "Plan 2.md Plan.md Trip");
    for _ in 0..2 {
        tree.press(UNDO);
        assert_eq!(tree.list("."), top);
        assert_eq!((tree.list("Archive"), tree.list("Trip")), ("Plan.md".into(), "Map.md".into()));
        tree.press(REDO);
        assert_eq!(tree.list("Archive"), "Plan 2.md Plan.md Trip");
    }
    // Nothing more to make again, and both actions can still be taken back.
    tree.press(REDO);
    tree.press(UNDO);
    tree.press(UNDO);
    assert_eq!(tree.list("."), top);

    // In the editor the keys are for the text.
    tree.drag("Beta", "Trip");
    open_note(&mut tree.cx, tree.window, "Beta");
    tree.press("x");
    tree.press(UNDO);
    assert_eq!(tree.list("Trip"), "Beta.md Map.md");
}

// file-drop.spec.ts: "files and folders from another app are copied into the folder they are dropped on"
#[test]
fn files_from_another_app_are_copied_into_the_folder_they_are_dropped_on() {
    let mut tree = Tree::new(&[("Projects/One.md", "# One\n"), ("Top.md", "# Top\n")]);
    let other = tempfile::tempdir().unwrap();
    let outside = |name: &str| other.path().join(name);
    fs::create_dir(outside("Trip")).unwrap();
    fs::write(outside("Agenda.md"), "# Another heading\n").unwrap();
    fs::write(outside("photo.pdf"), "pdf").unwrap();
    fs::write(outside("Trip/Plan.md"), "![map](map.png)\n").unwrap();
    fs::write(outside("Trip/map.png"), "png").unwrap();

    // Held over a closed folder, the folder opens.
    let at = tree.at("Projects");
    hold_files(&mut tree.cx, tree.window, &[outside("Agenda.md")], at);
    assert_eq!(tree.rows(), ["Projects", "Top"]);
    tree.cx.advance_clock(Duration::from_millis(750));
    redraw(&mut tree.cx, tree.window);
    assert_eq!(tree.rows(), ["Projects", "  One", "Top"]);
    drop_files(&mut tree.cx, tree.window, at);
    // The copy keeps the file's name, and opens. The original stays.
    assert_eq!(tree.list("Projects"), "Agenda.md One.md");
    assert_eq!(tabs(&mut tree.cx, tree.window), ["Agenda"]);
    assert!(outside("Agenda.md").exists());

    // A note's row stands for its folder. A folder comes with its images.
    let at = tree.at("One");
    hold_files(&mut tree.cx, tree.window, &[outside("Trip"), outside("photo.pdf")], at);
    drop_files(&mut tree.cx, tree.window, at);
    assert_eq!(tree.list("Projects/Trip"), "Plan.md map.png");
    assert_eq!(tree.notices().last().unwrap(), "Only folders and Markdown files can be added.");

    // Other files alone go nowhere.
    hold_files(&mut tree.cx, tree.window, &[outside("photo.pdf")], at);
    drop_files(&mut tree.cx, tree.window, at);
    assert_eq!(tree.list("Projects"), "Agenda.md One.md Trip");

    // At the top level a folder can also be opened where it is.
    let at = tree.at("Files");
    hold_files(&mut tree.cx, tree.window, &[outside("Trip")], at);
    drop_files(&mut tree.cx, tree.window, at);
    tree.press("tab tab enter");
    assert_eq!(tree.list("."), "Projects Top.md Trip");
    hold_files(&mut tree.cx, tree.window, &[outside("Trip")], at);
    drop_files(&mut tree.cx, tree.window, at);
    tree.press("tab enter");
    assert_eq!(tree.list("."), "Projects Top.md Trip");
    assert_eq!(tree.rows(), ["Plan"], "the folder itself is open: {:?}", tree.notices());
}

// file-clipboard.spec.ts: "notes and folders of a Local Vault are copied and pasted as files"
#[test]
fn notes_and_folders_are_copied_and_pasted_as_files() {
    let mut tree =
        Tree::new(&[("Projects/One.md", "# One\n"), ("Trip/Plan.md", "# Plan\n"), ("Top.md", "# Top\n")]);
    tree.focus("Top");
    tree.press(COPY);
    assert_eq!(tree.copied(), ["Top.md"]);
    tree.focus("Projects");
    tree.press(PASTE);
    assert_eq!(tree.list("Projects"), "One.md Top.md");

    // Pasting a folder right after copying it makes a copy beside it.
    assert!(tree.menu("Trip").contains(&"Copy Folder".to_owned()));
    tree.press("escape");
    tree.press(COPY);
    assert_eq!(tree.copied(), ["Trip"]);
    tree.press(PASTE);
    assert_eq!(tree.list("."), "Projects Top.md Trip Trip 2");
    assert_eq!(tree.list("Trip 2"), "Plan.md");

    // Files from another app go to the top level from the Files row.
    let other = tempfile::tempdir().unwrap();
    fs::create_dir(other.path().join("Album")).unwrap();
    fs::write(other.path().join("Agenda.md"), "# Agenda\n").unwrap();
    *tree.clipboard.0.borrow_mut() = vec![other.path().join("Agenda.md"), other.path().join("Album")];
    tree.press("home");
    tree.press(PASTE);
    assert_eq!(tree.list("."), "Agenda.md Album Projects Top.md Trip Trip 2");
    assert_eq!(tree.notices(), ["Added 2 items."]);
}
