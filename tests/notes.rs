//! Note actions from the keyboard and the command palette: new, rename, move, move to the trash.

mod common;

use common::workbench::{close_tabs, is_dirty, note_id, notices, open_note, read, rows, tabs, text, update};
use common::{click, open_workbench, press};
use gpui::{HeadlessAppContext, MouseButton, WindowHandle};
use hackdesk_rs::workbench::{NoteDialog, Workbench};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const PALETTE: &str = if cfg!(target_os = "macos") { "cmd-k" } else { "ctrl-k" };
const NEW_NOTE: &str = if cfg!(target_os = "macos") { "cmd-n" } else { "ctrl-n" };
const SAVE: &str = if cfg!(target_os = "macos") { "cmd-s" } else { "ctrl-s" };

/// A workbench over a folder with two notes, with no tab open.
fn empty() -> (tempfile::TempDir, HeadlessAppContext, WindowHandle<Workbench>) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("alpha.md"), "alpha").unwrap();
    fs::create_dir(dir.path().join("Projects")).unwrap();
    fs::write(dir.path().join("Projects/Ideas.md"), "ideas").unwrap();
    // The latest note opens by itself, and its folder gets the new notes: `alpha` lies in none.
    let ideas = fs::File::options().write(true).open(dir.path().join("Projects/Ideas.md")).unwrap();
    ideas.set_modified(std::time::SystemTime::UNIX_EPOCH).unwrap();
    let (mut cx, window) = open_workbench(dir.path());
    close_tabs(&mut cx, window);
    (dir, cx, window)
}

fn note_paths(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Vec<String> {
    read(cx, window, |w, _| {
        let mut paths: Vec<_> = w.snapshot().unwrap().notes.iter().map(|n| n.relative_path.clone()).collect();
        paths.sort();
        paths
    })
}

#[test]
fn a_new_note_is_a_draft_until_it_is_saved_under_its_title() {
    let (dir, mut cx, window) = empty();
    press(&mut cx, window, NEW_NOTE);
    assert_eq!(tabs(&mut cx, window), ["Untitled"]);
    assert_eq!(note_paths(&mut cx, window), ["Projects/Ideas.md", "alpha.md"], "no file yet");
    press(&mut cx, window, "# space H i enter t e x t");
    assert_eq!(text(&mut cx, window), "# Hi\ntext");
    press(&mut cx, window, SAVE);
    assert_eq!(tabs(&mut cx, window), ["Hi"]);
    assert_eq!(fs::read_to_string(dir.path().join("Hi.md")).unwrap(), "# Hi\ntext");
    assert!(!is_dirty(&mut cx, window));

    // It is a note like any other now.
    press(&mut cx, window, "!");
    press(&mut cx, window, SAVE);
    assert_eq!(fs::read_to_string(dir.path().join("Hi.md")).unwrap(), "# Hi\ntext!");
}

#[test]
fn a_new_note_goes_in_the_selected_folder() {
    let (_dir, mut cx, window) = empty();
    open_note(&mut cx, window, "Ideas");
    press(&mut cx, window, NEW_NOTE);
    press(&mut cx, window, "h i");
    press(&mut cx, window, SAVE);
    let paths = note_paths(&mut cx, window);
    assert_eq!(paths.len(), 3, "{paths:?}");
    assert!(paths.iter().all(|p| p == "alpha.md" || p.starts_with("Projects/")), "{paths:?}");
    assert_eq!(rows(&mut cx, window)[0], "Projects");
}

#[test]
fn rename_renames_the_file_and_keeps_unsaved_text() {
    let (dir, mut cx, window) = empty();
    open_note(&mut cx, window, "alpha");
    press(&mut cx, window, "x");
    press(&mut cx, window, PALETTE);
    press(&mut cx, window, "r e n a m e enter");
    let name =
        read(&mut cx, window, |w, app| w.dialog().expect("the rename dialog is open").read(app).text(app));
    assert_eq!(name, "alpha");
    press(&mut cx, window, "backspace backspace backspace backspace backspace b e t a enter");

    assert!(read(&mut cx, window, |w, _| w.dialog().is_none()));
    assert_eq!(tabs(&mut cx, window), ["beta"]);
    assert!(!dir.path().join("alpha.md").exists());
    assert_eq!(fs::read_to_string(dir.path().join("beta.md")).unwrap(), "alpha");
    // The note keeps the keyboard and its text, which saves to the new file.
    press(&mut cx, window, "y");
    assert_eq!(text(&mut cx, window), "xyalpha");
    press(&mut cx, window, SAVE);
    assert_eq!(fs::read_to_string(dir.path().join("beta.md")).unwrap(), "xyalpha");
}

#[test]
fn escape_cancels_a_rename_and_a_taken_name_gets_a_number() {
    let (dir, mut cx, window) = empty();
    fs::write(dir.path().join("beta.md"), "beta").unwrap();
    open_note(&mut cx, window, "alpha");
    press(&mut cx, window, PALETTE);
    press(&mut cx, window, "r e n a m e enter z escape");
    assert_eq!(tabs(&mut cx, window), ["alpha"]);

    let id = note_id(&mut cx, window, "alpha");
    update(&mut cx, window, |w, _, cx| w.rename_note(&id, "beta", cx));
    assert_eq!(fs::read_to_string(dir.path().join("beta.md")).unwrap(), "beta");
    assert_eq!(fs::read_to_string(dir.path().join("beta 2.md")).unwrap(), "alpha");
    assert_eq!(tabs(&mut cx, window), ["beta 2"]);
    assert!(notices(&mut cx, window).is_empty());
}

#[test]
fn move_note_to_folder_picks_a_folder_or_the_root() {
    let (_dir, mut cx, window) = empty();
    open_note(&mut cx, window, "alpha");
    press(&mut cx, window, PALETTE);
    press(&mut cx, window, "m o v e space n o t e enter p r o j enter");
    assert_eq!(note_paths(&mut cx, window), ["Projects/Ideas.md", "Projects/alpha.md"]);
    assert_eq!(tabs(&mut cx, window), ["alpha"], "the tab follows the note");
    assert_eq!(text(&mut cx, window), "alpha");

    // With nothing typed, the root comes first.
    press(&mut cx, window, PALETTE);
    press(&mut cx, window, "m o v e space n o t e enter enter");
    assert_eq!(note_paths(&mut cx, window), ["Projects/Ideas.md", "alpha.md"]);
}

#[test]
fn delete_asks_then_moves_the_file_to_the_trash_and_closes_its_tab() {
    let (dir, mut cx, window) = empty();
    let trashed: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let seen = trashed.clone();
    update(&mut cx, window, |w, _, _| {
        w.set_trash(move |path| {
            seen.lock().unwrap().push(path.to_path_buf());
            fs::remove_file(path)
        })
    });
    open_note(&mut cx, window, "alpha");
    let id = note_id(&mut cx, window, "alpha");
    update(&mut cx, window, |w, window, cx| w.ask_delete(&id, window, cx));
    press(&mut cx, window, "escape");
    assert!(dir.path().join("alpha.md").exists(), "Escape keeps the note");

    update(&mut cx, window, |w, window, cx| w.ask_delete(&id, window, cx));
    press(&mut cx, window, "enter");
    assert!(dir.path().join("alpha.md").exists(), "Cancel has the keyboard first");

    update(&mut cx, window, |w, window, cx| w.ask_delete(&id, window, cx));
    press(&mut cx, window, "tab enter");
    assert_eq!(trashed.lock().unwrap().len(), 1);
    assert!(trashed.lock().unwrap()[0].ends_with("alpha.md"));
    assert_eq!(tabs(&mut cx, window), ["Ideas"], "the next note opens in its place");
    assert_eq!(note_paths(&mut cx, window), ["Projects/Ideas.md"]);
}

/// The buttons over a note that changed on disk while it was edited.
const COMPARE: (f32, f32) = (752., 115.);
const RELOAD: (f32, f32) = (889., 115.);
const SAVE_AS_COPY: (f32, f32) = (1020., 115.);

#[test]
fn edits_to_a_note_that_changed_on_disk_are_compared_and_kept_as_a_copy() {
    let (dir, mut cx, window) = empty();
    let ideas = dir.path().join("Projects/Ideas.md");
    let id = note_id(&mut cx, window, "Ideas");
    update(&mut cx, window, |w, window, cx| w.open_note(&id, window, cx));
    press(&mut cx, window, "end !");
    fs::write(&ideas, "theirs").unwrap();
    press(&mut cx, window, SAVE);

    click(&mut cx, window, COMPARE, MouseButton::Left, 1);
    let compared = read(&mut cx, window, |w, cx| match w.note_dialog() {
        Some(NoteDialog::Compare(dialog)) => dialog.read(cx).comparison().is_some(),
        _ => false,
    });
    assert!(compared);
    press(&mut cx, window, "escape");
    assert!(read(&mut cx, window, |w, _| w.note_dialog().is_none()));

    // The copy lies beside the note, which keeps its edits until it is read again.
    click(&mut cx, window, SAVE_AS_COPY, MouseButton::Left, 1);
    assert_eq!(notices(&mut cx, window), ["Saved as a local copy."]);
    assert_eq!(fs::read_to_string(dir.path().join("Projects/Ideas copy.md")).unwrap(), "ideas!");
    assert_eq!(fs::read_to_string(&ideas).unwrap(), "theirs");
    assert_eq!(tabs(&mut cx, window), ["Ideas", "Ideas copy"]);
    assert!(!is_dirty(&mut cx, window));
    update(&mut cx, window, |w, window, cx| w.open_note(&id, window, cx));
    assert_eq!(text(&mut cx, window), "ideas!");
    click(&mut cx, window, RELOAD, MouseButton::Left, 1);
    assert_eq!(text(&mut cx, window), "theirs");
    assert!(!is_dirty(&mut cx, window));
}

#[test]
fn a_note_that_cannot_be_read_again_keeps_its_edits() {
    let (dir, mut cx, window) = empty();
    open_note(&mut cx, window, "alpha");
    press(&mut cx, window, "end !");
    fs::write(dir.path().join("alpha.md"), "theirs").unwrap();
    press(&mut cx, window, SAVE);
    fs::remove_file(dir.path().join("alpha.md")).unwrap();
    click(&mut cx, window, RELOAD, MouseButton::Left, 1);
    assert_eq!(text(&mut cx, window), "alpha!");
    assert!(is_dirty(&mut cx, window));
}

fn picker(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Option<Vec<String>> {
    read(cx, window, |w, app| match w.note_dialog()? {
        NoteDialog::Templates(picker) => {
            Some(picker.read(app).titles().into_iter().map(str::to_owned).collect())
        }
        _ => None,
    })
}

#[test]
fn a_note_saved_as_a_template_starts_new_notes() {
    let (dir, mut cx, window) = empty();
    press(&mut cx, window, PALETTE);
    press(&mut cx, window, "f r o m space t e m p l enter");
    assert_eq!(picker(&mut cx, window), Some(vec![]), "no templates yet");
    press(&mut cx, window, "escape");
    assert_eq!(picker(&mut cx, window), None);

    // The folder is created, and the template has the text not saved yet.
    open_note(&mut cx, window, "alpha");
    press(&mut cx, window, "x");
    update(&mut cx, window, |w, window, cx| w.run("save-as-template", window, cx));
    assert_eq!(notices(&mut cx, window), ["Saved “alpha” to Templates."]);
    assert_eq!(fs::read_to_string(dir.path().join("Templates/alpha.md")).unwrap(), "xalpha");
    assert_eq!(fs::read_to_string(dir.path().join("alpha.md")).unwrap(), "alpha");
    assert_eq!(tabs(&mut cx, window), ["alpha"], "the template is not opened");
    open_note(&mut cx, window, "Ideas");
    update(&mut cx, window, |w, window, cx| w.run("save-as-template", window, cx));

    update(&mut cx, window, |w, window, cx| w.run("new-note-from-template", window, cx));
    assert_eq!(picker(&mut cx, window).unwrap(), ["alpha", "Ideas"]);
    press(&mut cx, window, "i d");
    assert_eq!(picker(&mut cx, window).unwrap(), ["Ideas"]);
    press(&mut cx, window, "backspace backspace down up up down enter");
    assert_eq!(picker(&mut cx, window), None);
    assert_eq!(text(&mut cx, window), "xalpha");
    assert!(is_dirty(&mut cx, window), "it is a draft");
    press(&mut cx, window, "y");
    assert_eq!(text(&mut cx, window), "yxalpha", "the editor has the keyboard");
}

#[test]
fn a_template_that_cannot_be_read_keeps_the_picker_open() {
    let (dir, mut cx, window) = empty();
    open_note(&mut cx, window, "alpha");
    update(&mut cx, window, |w, window, cx| w.run("save-as-template", window, cx));
    update(&mut cx, window, |w, window, cx| w.run("new-note-from-template", window, cx));
    fs::remove_file(dir.path().join("Templates/alpha.md")).unwrap();
    press(&mut cx, window, "enter");
    assert_eq!(picker(&mut cx, window).unwrap(), ["alpha"]);
    assert_eq!(notices(&mut cx, window).len(), 2);
    assert_eq!(tabs(&mut cx, window), ["alpha"]);
}

/// A PNG of one pixel.
fn png() -> Vec<u8> {
    let mut bytes = Vec::new();
    let image = image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255]));
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
    bytes
}

#[test]
fn pasted_images_are_copied_beside_the_note() {
    const PASTE: &str = if cfg!(target_os = "macos") { "cmd-v" } else { "ctrl-v" };
    let (dir, mut cx, window) = empty();
    let copied = gpui::Image::from_bytes(gpui::ImageFormat::Png, png());
    open_note(&mut cx, window, "Ideas");
    cx.update(|cx| cx.write_to_clipboard(gpui::ClipboardItem::new_image(&copied)));
    press(&mut cx, window, PASTE);
    assert_eq!(text(&mut cx, window), "![image.png](attachments/image.png)ideas");
    assert_eq!(fs::read(dir.path().join("Projects/attachments/image.png")).unwrap(), png());

    // Files that were copied, but only those that are images.
    let files = tempfile::tempdir().unwrap();
    let paths = ["My photo.png", "notes.txt"].map(|name| files.path().join(name));
    paths.iter().for_each(|path| fs::write(path, png()).unwrap());
    let paths = gpui::ExternalPaths(paths.into_iter().collect());
    let item = gpui::ClipboardItem { entries: vec![gpui::ClipboardEntry::ExternalPaths(paths)] };
    cx.update(|cx| cx.write_to_clipboard(item));
    press(&mut cx, window, PASTE);
    let both = "![image.png](attachments/image.png)![My photo.png](attachments/My%20photo.png)ideas";
    assert_eq!(text(&mut cx, window), both);

    // A new note has no place for them yet.
    press(&mut cx, window, NEW_NOTE);
    press(&mut cx, window, PASTE);
    assert_eq!(text(&mut cx, window), "");
    assert_eq!(notices(&mut cx, window), ["Save the draft before attaching images."]);
}
