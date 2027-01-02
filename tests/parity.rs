//! Draws the workbench over a small folder of notes, as a Mac shows it, in light and dark mode, and
//! writes PNGs to `.local/shots/parity/`. HackDesk's own window over the same folder, at the same
//! size, is what they should look like.
//!
//! Run with `cargo test --test parity`.

mod common;

use common::workbench::{open_note, read, update};
use common::{click, drag, drop_files, hold_files, hover, press, redraw, release, text_system};
use gpui::{
    AppContext, Focusable, HeadlessAppContext, MouseButton, PlatformInput, ScrollDelta, ScrollEvent,
    WindowHandle, point, px, size,
};
use hackdesk_rs::assets::Assets;
use hackdesk_rs::hackmd::{Account, Method, Request, Response, TokenOrigin, Transport, Workspace};
use hackdesk_rs::keymap::{Platform, set_platform};
use hackdesk_rs::settings_dialog::Page;
use hackdesk_rs::workbench::Workbench;
use serde_json::{Value, json};
use std::future::{Future, ready};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

const NOTES: &[(&str, &str)] = &[
    (
        "Ideas/Reading notes.md",
        "# Reading notes\n\nShort notes collected while planning the guide.\n\n- Keep examples small and \
         concrete.\n- Link related pages instead of repeating setup steps.\n",
    ),
    (
        "Projects/Project plan.md",
        "# Project plan\n\nA small documentation site for a fictional project.\n\n## This week\n\n- [x] Sketch \
         the outline\n- [ ] Review the examples\n- [ ] Share the first draft\n\n## Writing principles\n\nKeep \
         each page focused on one reader task. Use short steps and concrete examples.\n\n> Make the next \
         action easy to find.\n\n```ts\nconst next = [\"write\", \"review\", \"share\"];\n```\n",
    ),
    (
        "Projects/Release checklist.md",
        "# Release checklist\n\nA checklist for our fictional project.\n\n## Before sharing\n\n- [x] Check the \
         links\n- [x] Review the examples\n- [ ] Ask a friend to try the guide\n\n## Follow up\n\nCollect \
         questions and improve the steps.\n\n:::info\nStart small. Publish when the first task is easy to \
         finish.\n:::\n",
    ),
    (
        "Reference/Writing guide.md",
        "# Writing guide\n\nUse active sentences and keep each heading tied to one task.\n",
    ),
    (
        "Welcome.md",
        "# Welcome\n\nHello **world**, `code`, [link](https://hackmd.io) and ==mark==.\n\n| A | B |\n| --- | \
         --- |\n| 1 | 2 |\n\n1. One\n2. Two\n",
    ),
];

/// A book, with a section, chapters and a divider.
const HANDBOOK: (&str, &str) = (
    "Handbook.md",
    "---\ntitle: Handbook\n---\n\nWelcome to the team.\n\n## Getting started\n\n- [The \
     plan](./Projects/Project%20plan.md)\n  - [Checklist](./Projects/Release%20checklist.md)\n- Writing\n  \
     - [Guide](./Reference/Writing%20guide.md)\n\n---\n\n- [HackMD docs, with a title that is too \
     long](https://hackmd.io/c/tutorials) [target=_blank]\n- [Reading notes](./Ideas/Reading%20notes.md)\n",
);

/// A note with links to others, and slides.
const LINKS: (&str, &str) = (
    "Reference/Links.md",
    "# Links\n\n[Plan](../Projects/Project%20plan.md) and [[Project plan]] and \
     [Notes](../Ideas/Reading%20notes.md).\n",
);
const CARDS: (&str, &str) = (
    "Cards.md",
    "# Cards\n\nBefore\n\n{%hackmd @ada/plan %}\n\n{%preview https://example.com/a/page %}\nAfter\n",
);
const TABLE: (&str, &str) = (
    "Table.md",
    "Before\n\n| Name | Notes | N |\n| :--- | --- | ---: |\n| **Bold** one | see \
     [docs](https://example.com) now | 1 |\n| `code` |  | 2 |\n| short |\n\nAfter\n",
);
const TALK: (&str, &str) = (
    "Talk.md",
    "---\ntype: slide\ntitle: A talk\n---\n\n# A talk\n\nWith **bold**, `code` and [a \
     link](https://hackmd.io)\n\n---\n\n## Points\n\n- First\n- Second\n  - Under it\n\n1. One\n2. \
     Two\n\n----\n\n### Below\n\n> A quote\n\n---\n\n## Code\n\n```ts\nconst next = [\"write\", \
     \"review\"];\n```\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n$x^2$\n",
);

struct Shots {
    cx: HeadlessAppContext,
    window: WindowHandle<Workbench>,
    mode: &'static str,
}

/// Both colour modes, or the one in `PARITY_MODE`, for a quick look.
fn modes() -> Vec<&'static str> {
    let only = std::env::var("PARITY_MODE").unwrap_or_default();
    ["light", "dark"].into_iter().filter(|mode| only.is_empty() || *mode == only).collect()
}

impl Shots {
    fn open(home: &Path, mode: &'static str, height: f32) -> Self {
        Self::open_with(home, mode, height, &[])
    }

    fn open_with(home: &Path, mode: &'static str, height: f32, more: &[(&str, &str)]) -> Self {
        let folder = home.join("Studio notes");
        // November 20, 2026.
        let changed = UNIX_EPOCH + Duration::from_secs(1_795_132_800);
        for (path, text) in NOTES.iter().chain(more) {
            let path = folder.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            std::fs::File::options().write(true).open(&path).unwrap().set_modified(changed).unwrap();
        }
        let settings = format!(
            r#"{{"appearance":{{"theme":"{mode}","presetId":"hackmd-neo","customSeed":{{}}}},
            "localVault":{{"vaults":[{{"id":"studio","path":{:?}}}],"activeVaultId":"studio"}}}}"#,
            folder
        );
        std::fs::create_dir_all(home.join(".hackdesk")).unwrap();
        std::fs::write(home.join(".hackdesk/settings.json"), settings).unwrap();
        Self::over(home, mode, height)
    }

    /// The app over what is in `home`.
    fn over(home: &Path, mode: &'static str, height: f32) -> Self {
        let mut cx = HeadlessAppContext::with_platform(
            text_system(),
            Arc::new(Assets),
            gpui_platform::current_headless_renderer,
        );
        cx.update(|cx| set_platform(Platform::Mac, cx));
        cx.update(hackdesk_rs::init);
        let window = cx
            .open_window(size(px(1440.), px(height)), |window, cx| {
                let workbench = cx.new(|cx| Workbench::new(home, None, cx));
                window.focus(&workbench.focus_handle(cx), cx);
                workbench
            })
            .unwrap();
        redraw(&mut cx, window);
        Self { cx, window, mode }
    }

    fn click(&mut self, at: (f32, f32), count: usize) {
        click(&mut self.cx, self.window, at, MouseButton::Left, count);
    }

    fn right_click(&mut self, at: (f32, f32)) {
        click(&mut self.cx, self.window, at, MouseButton::Right, 1);
    }

    fn shift_click(&mut self, at: (f32, f32)) {
        let shift = gpui::Modifiers::shift();
        common::click_with(&mut self.cx, self.window, at, MouseButton::Left, 1, shift);
    }

    /// Leaves the pointer over something for as long as its card takes.
    fn hover(&mut self, at: (f32, f32)) {
        hover(&mut self.cx, self.window, at);
        self.cx.advance_clock(Duration::from_millis(300));
    }

    fn press(&mut self, keys: &'static str) {
        press(&mut self.cx, self.window, keys);
    }

    fn scroll(&mut self, (x, y): (f32, f32), by: f32) {
        let event = ScrollEvent {
            position: point(px(x), px(y)),
            delta: ScrollDelta::Pixels(point(px(0.), px(-by))),
            ..Default::default()
        };
        let event = PlatformInput::Scroll(event);
        self.cx.update_window(self.window.into(), |_, window, cx| window.dispatch_event(event, cx)).unwrap();
        redraw(&mut self.cx, self.window);
    }

    /// Draws the window with the pointer at `pointer`, and saves it.
    fn save(&mut self, name: &str, pointer: (f32, f32)) {
        hover(&mut self.cx, self.window, pointer);
        self.capture(name);
    }

    fn capture(&mut self, name: &str) {
        let image = self.cx.capture_screenshot(self.window.into()).expect("headless renderer available");
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".local/shots/parity").join(self.mode);
        std::fs::create_dir_all(&dir).unwrap();
        image.save(dir.join(format!("{name}.png"))).unwrap();
    }
}

/// Goes through the window's parts. Rows and buttons are clicked where HackDesk has them.
fn walk(mode: &'static str) {
    const AWAY: (f32, f32) = (700., 890.);
    let home = tempfile::tempdir().unwrap();
    let mut shots = Shots::open(home.path(), mode, 900.);
    let titles = |shots: &mut Shots| {
        let window = shots.window;
        shots.cx.update(|app| window.read(app).unwrap().desk.titles())
    };

    shots.click((150., 148.), 1); // Ideas. Projects opened with the note that opens by itself.
    shots.click((150., 182.), 2); // Ideas/Reading notes
    shots.click((150., 250.), 2); // Projects/Project plan
    assert_eq!(titles(&mut shots), ["Project plan", "Reading notes"]);
    shots.save("02-note", AWAY);
    shots.click((150., 352.), 2);
    shots.save("03-welcome", AWAY);
    shots.click((80., 66.), 1);
    shots.save("04-switcher", AWAY);
    shots.press("escape");
    shots.press("cmd-k");
    shots.save("05-palette", AWAY);
    shots.press("escape cmd-p");
    shots.save("06-quick-open", AWAY);
    shots.press("escape");
    shots.right_click((150., 250.));
    shots.save("07-note-menu", AWAY);
    shots.press("escape");
    shots.right_click((150., 216.));
    shots.save("08-folder-menu", AWAY);
    shots.press("escape");
    shots.click((302., 110.), 1);
    shots.save("10-view-options", AWAY);
    shots.press("escape");
    shots.click((376., 66.), 1);
    shots.press("r e v i e w");
    shots.save("11-search", AWAY);
    shots.press("escape escape");
    shots.click((150., 250.), 1);
    shots.click((1329., 66.), 1);
    shots.save("12-outline", AWAY);
    drag(&mut shots.cx, shots.window, (900., 179.), &[(910., 170.), (930., 133.)]);
    shots.capture("12-outline-drag");
    release(&mut shots.cx, shots.window, (900., 179.));
    shots.click((1329., 66.), 1);
    shots.press("cmd-t");
    shots.save("14-new-tab", AWAY);
    shots.press("cmd-w");
    shots.click((150., 284.), 2);
    shots.press("cmd-\\");
    shots.save("15-split", AWAY);
    shots.press("cmd-j");
    shots.save("16-leader", AWAY);
    shots.press("escape cmd-.");
    shots.save("39-hack-mode", AWAY);
}

/// Several rows at once, dragged rows, and files from another app.
fn tree_drags(mode: &'static str) {
    const AWAY: (f32, f32) = (700., 890.);
    let home = tempfile::tempdir().unwrap();
    let mut shots = Shots::open(home.path(), mode, 900.);
    shots.click((150., 148.), 1); // Ideas
    shots.click((150., 250.), 1); // Projects/Project plan
    shots.shift_click((150., 318.));
    shots.save("38-selected", AWAY);
    shots.right_click((150., 284.));
    shots.save("38-selected-menu", AWAY);
    shots.press("escape");
    drag(&mut shots.cx, shots.window, (150., 284.), &[(150., 278.), (150., 150.), (150., 148.)]);
    shots.capture("38-dragged");
    release(&mut shots.cx, shots.window, (700., 600.));

    let folder = home.path().join("Trip");
    std::fs::create_dir(&folder).unwrap();
    hold_files(&mut shots.cx, shots.window, std::slice::from_ref(&folder), (150., 148.));
    shots.capture("38-files");
    hold_files(&mut shots.cx, shots.window, &[folder], (150., 700.));
    shots.capture("38-files-root");
    drop_files(&mut shots.cx, shots.window, (150., 700.));
    shots.save("38-copy-or-open", AWAY);
}

#[test]
fn draws_tree_drags() {
    modes().into_iter().for_each(tree_drags);
}

/// Find in Note and the completion menu.
fn write_and_find(mode: &'static str) {
    const AWAY: (f32, f32) = (700., 890.);
    let home = tempfile::tempdir().unwrap();
    let mut shots = Shots::open(home.path(), mode, 900.);
    shots.click((150., 216.), 2); // Projects/Project plan
    shots.press("cmd-f t h e");
    shots.save("find-0", AWAY);
    shots.press("enter");
    shots.save("find-1", AWAY);
    shots.press("escape");
    shots.save("find-2", AWAY);
    shots.press(if cfg!(target_os = "macos") { "cmd-down" } else { "ctrl-end" });
    shots.press("enter enter : : :");
    shots.save("complete-0", AWAY);
    shots.press("s");
    shots.save("complete-1", AWAY);
    shots.press("escape enter : s m");
    shots.save("complete-2", AWAY);
}

#[test]
fn draws_finding_and_completing() {
    write_and_find("light");
}

/// The marks on the bracket at the cursor and the one that belongs to it.
#[test]
fn draws_brackets() {
    const AWAY: (f32, f32) = (700., 890.);
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open(home.path(), mode, 900.);
        shots.click((150., 216.), 2); // Projects/Project plan
        shots.press(if cfg!(target_os = "macos") { "cmd-down" } else { "ctrl-end" });
        shots.press("enter enter c a l l ( o n e ) space left");
        shots.save("26-brackets", AWAY);
        shots.press("right t w o ]");
        shots.save("26-bracket-alone", AWAY);
    }
}

/// The cards of an embedded note and a previewed address, with nothing known of either.
/// A note that changed on disk while it was edited.
#[test]
fn a_note_changed_on_disk() {
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open_with(home.path(), mode, 900., &[CARDS]);
        shots.click((90., 216.), 1);
        shots.click((120., 250.), 2);
        shots.press(if cfg!(target_os = "macos") { "cmd-down" } else { "ctrl-end" });
        shots.press("shift-m i n e .");
        let path = home.path().join("Studio notes/Reference/Writing guide.md");
        let text = std::fs::read_to_string(&path).unwrap().replace("active", "short, active");
        std::fs::write(&path, text + "\nAdded elsewhere.\n").unwrap();
        shots.press("cmd-s");
        let away = (700., 890.);
        shots.save("32-conflict", away);
        shots.click((1092., 115.), 1);
        shots.save("32-compare", away);
        shots.click((1264., 361.), 1);
        shots.save("32-compare-plain", away);
    }
}

#[test]
fn edits_table_cells() {
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open_with(home.path(), mode, 900., &[TABLE]);
        common::workbench::open_note(&mut shots.cx, shots.window, "Table");
        let away = (700., 890.);
        shots.save("33-table", away);
        shots.click((911., 230.), 1);
        shots.save("33-table-cell", away);
        shots.press("end space a n d space space | space m o r e");
        shots.save("33-table-typed", away);
    }
}

#[test]
fn draws_templates_and_what_a_search_matches() {
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open_with(home.path(), mode, 900., &[CARDS, TABLE]);
        let away = (700., 890.);
        let run = |shots: &mut Shots, id: &'static str| {
            common::workbench::update(&mut shots.cx, shots.window, |w, window, cx| w.run(id, window, cx))
        };
        for note in ["Welcome", "Table"] {
            common::workbench::open_note(&mut shots.cx, shots.window, note);
            run(&mut shots, "save-as-template");
            if note == "Welcome" {
                shots.save("34-saved", away);
            }
        }
        shots.cx.advance_clock(Duration::from_secs(10));
        run(&mut shots, "new-note-from-template");
        shots.save("34-templates", away);
        shots.press("z z");
        shots.save("34-templates-search", away);
        shots.press("escape cmd-k s p l");
        shots.save("35-palette-query", away);
        shots.press("escape cmd-p p r o j");
        shots.save("35-open-query", away);
    }
}

#[test]
fn draws_books() {
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open_with(home.path(), mode, 900., &[CARDS, TABLE, HANDBOOK]);
        let away = (1000., 890.);
        common::workbench::open_note(&mut shots.cx, shots.window, "Handbook");
        update(&mut shots.cx, shots.window, |w, window, cx| w.run("open-as-book", window, cx));
        shots.save("36-book", away);
        shots.click((450., 193.), 1);
        shots.save("36-chapter", away);
        shots.save("36-chapter-hover", (450., 221.));
        shots.click((592., 67.), 1);
        shots.save("36-hidden", away);
    }
}

#[test]
fn draws_vim() {
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open_with(home.path(), mode, 900., &[]);
        update(&mut shots.cx, shots.window, |w, window, cx| w.run("set-editor-mode-vim", window, cx));
        common::workbench::open_note(&mut shots.cx, shots.window, "Welcome");
        shots.click((560., 124.), 1);
        shots.cx.advance_clock(Duration::from_millis(200));
        for (name, keys) in [
            ("vim", "escape g g j"),
            ("vim-visual", "w v e e"),
            ("vim-line", "escape shift-v j"),
            ("vim-insert", "escape i"),
            ("vim-prompt", "escape : s"),
            ("vim-search", "escape / w o"),
            ("vim-error", "escape : z z enter"),
            ("vim-pending", "escape 2 d"),
        ] {
            press(&mut shots.cx, shots.window, keys);
            shots.save(&format!("37-{name}"), (1000., 890.));
        }
    }
}

#[test]
fn draws_kakoune() {
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open_with(home.path(), mode, 900., &[]);
        update(&mut shots.cx, shots.window, |w, window, cx| w.run("set-editor-mode-kakoune", window, cx));
        common::workbench::open_note(&mut shots.cx, shots.window, "Welcome");
        shots.click((560., 124.), 1);
        shots.cx.advance_clock(Duration::from_millis(200));
        for (name, keys) in [
            ("kakoune", "g g j"),
            ("kakoune-word", "j g h w"),
            ("kakoune-insert", "i"),
            ("kakoune-many", "escape % s o enter"),
            ("kakoune-error", ": z z enter"),
            ("kakoune-prompt", ": e"),
            ("kakoune-help", "escape g"),
        ] {
            press(&mut shots.cx, shots.window, keys);
            // Kakoune's own clock decides when help and completions come.
            std::thread::sleep(Duration::from_millis(80));
            shots.cx.advance_clock(Duration::from_millis(200));
            shots.save(&format!("37-{name}"), (1000., 890.));
        }
    }
}

#[test]
fn draws_emacs() {
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open_with(home.path(), mode, 900., &[]);
        update(&mut shots.cx, shots.window, |w, window, cx| w.run("set-editor-mode-emacs", window, cx));
        common::workbench::open_note(&mut shots.cx, shots.window, "Welcome");
        shots.click((560., 124.), 1);
        shots.cx.advance_clock(Duration::from_millis(200));
        press(&mut shots.cx, shots.window, "alt-< ctrl-n");
        shots.save("37-emacs", (1000., 890.));
    }
}

#[test]
fn draws_helix() {
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open_with(home.path(), mode, 900., &[]);
        update(&mut shots.cx, shots.window, |w, window, cx| w.run("set-editor-mode-helix", window, cx));
        common::workbench::open_note(&mut shots.cx, shots.window, "Welcome");
        shots.click((560., 124.), 1);
        shots.cx.advance_clock(Duration::from_millis(200));
        for (name, keys) in [
            ("helix", "g g j"),
            ("helix-word", "j g h e"),
            ("helix-insert", "i"),
            ("helix-pending", "escape g"),
            ("helix-prompt", "escape : w"),
            ("helix-search", "escape / w o"),
            ("helix-message", "escape y"),
            ("helix-error", ": z z enter"),
            ("helix-commands", ":"),
            ("helix-tab", "tab"),
            ("helix-register", "escape \" a 3"),
            ("helix-many", "escape escape % s o enter"),
            ("helix-many-insert", "i"),
        ] {
            press(&mut shots.cx, shots.window, keys);
            shots.save(&format!("37-{name}"), (1000., 890.));
        }
    }
}

#[test]
fn draws_note_cards() {
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open_with(home.path(), mode, 900., &[CARDS]);
        common::workbench::open_note(&mut shots.cx, shots.window, "Cards");
        shots.save("27-cards", (700., 890.));
        shots.save("27-cards-hover", (1216., 283.));
        shots.click((1216., 283.), 1);
        let notices = common::workbench::notices(&mut shots.cx, shots.window);
        assert_eq!(notices, ["Could not find the embedded note “@ada/plan”."]);
    }
}

/// Note details, which list the notes that link to a note.
fn details(mode: &'static str) {
    let home = tempfile::tempdir().unwrap();
    let mut shots = Shots::open_with(home.path(), mode, 900., &[LINKS, TALK]);
    let settle = |shots: &mut Shots| {
        // The index reads the notes, and the card slides in.
        std::thread::sleep(Duration::from_millis(100));
        redraw(&mut shots.cx, shots.window);
        shots.cx.advance_clock(Duration::from_millis(300));
        redraw(&mut shots.cx, shots.window);
    };
    let toggle = |w: &mut Workbench, window: &mut gpui::Window, cx: &mut gpui::Context<Workbench>| {
        w.run("toggle-inspector", window, cx)
    };
    settle(&mut shots);
    common::workbench::open_note(&mut shots.cx, shots.window, "Links");
    common::workbench::open_note(&mut shots.cx, shots.window, "Project plan");
    common::workbench::update(&mut shots.cx, shots.window, toggle);
    settle(&mut shots);
    shots.save("details-0", (1365., 66.));
    common::workbench::open_note(&mut shots.cx, shots.window, "Release checklist");
    shots.save("details-1", (700., 890.));
}

#[test]
fn note_details() {
    details("light");
    details("dark");
}

/// Every page of the settings.
fn settings(mode: &'static str) {
    let home = tempfile::tempdir().unwrap();
    let mut shots = Shots::open(home.path(), mode, 900.);
    shots.press("cmd-,");
    shots.save("17-settings", (700., 890.));
    for page in Page::ALL.into_iter().skip(1) {
        shots.cx.update(|app| {
            let dialog = shots.window.read(app).unwrap().settings_dialog().unwrap().clone();
            dialog.update(app, |dialog, cx| dialog.show(page, cx));
        });
        redraw(&mut shots.cx, shots.window);
        let name = page.label().split(' ').next().unwrap().to_lowercase();
        shots.save(&format!("18-settings-{name}"), (700., 890.));
    }
}

#[test]
fn settings_pages() {
    settings("light");
    settings("dark");
}

/// The keyboard shortcuts, and the dialogs that ask or take a name.
fn dialogs(mode: &'static str) {
    const AWAY: (f32, f32) = (700., 890.);
    let home = tempfile::tempdir().unwrap();
    let mut shots = Shots::open(home.path(), mode, 900.);
    let run = |shots: &mut Shots, id: &'static str| {
        let window = shots.window;
        shots.cx.update(|app| window.update(app, |w, window, cx| w.run(id, window, cx)).unwrap());
        redraw(&mut shots.cx, window);
    };
    shots.click((150., 148.), 1);
    shots.click((150., 250.), 2);
    run(&mut shots, "show-keyboard-shortcuts");
    shots.save("19-shortcuts", AWAY);
    shots.press("tab tab enter");
    shots.click((500., 180.), 1);
    shots.save("19-shortcuts-all", AWAY);
    shots.scroll((720., 450.), 100_000.);
    shots.save("19-shortcuts-scrolled", AWAY);
    shots.press("escape");
    shots.click((150., 250.), 1);
    for (command, name) in [
        ("delete-note", "20-delete-note"),
        ("new-folder", "20-new-folder"),
        ("delete-folder", "20-delete-folder"),
        ("rename-folder", "20-edit-folder"),
        ("rename-note", "20-rename-note"),
    ] {
        run(&mut shots, command);
        shots.save(name, AWAY);
        shots.press("escape");
    }
}

/// The comments on the weekly plan: two open threads and a resolved one.
fn plan_comments(day: impl Fn(i64) -> i64) -> Value {
    let comment = |id: &str, thread: &str, name: &str, body: &str, ago, reason: Option<&str>| {
        let status = if reason.is_some() { "hidden" } else { "open" };
        json!({"id": id, "threadId": thread, "actor": {"kind": "user", "displayName": name}, "body": body,
            "commentState": {"status": "open"}, "isThreadHead": id == thread,
            "threadState": {"status": status, "reason": reason}, "createdAt": day(ago)})
    };
    let about = "Is this only for this week, or for the whole sprint? It would help to say so.";
    let mut first = comment("c1", "c1", "Grace Hopper", about, 2, None);
    first["excerpt"] = json!("What to do this week.");
    first["anchor"] = json!({"offset": 15, "length": 21});
    json!([
        first,
        comment("c2", "c1", "Ada Lovelace", "Only this week.", 1, None),
        comment("c3", "c3", "Alan Turing", "Looks good.", 1, None),
        comment("c4", "c4", "Alan Turing", "Add a review step.", 3, Some("resolved")),
    ])
}

/// Answers as HackMD with a few notes and teams.
#[derive(Clone, Default)]
struct FakeHackmd {
    /// Whether it has more folders than one, a history and a trash.
    full: bool,
    deleted: Arc<Mutex<Vec<String>>>,
    /// Whether it does not know the token.
    refuses: bool,
}

impl Transport for FakeHackmd {
    fn send(&self, request: Request) -> Pin<Box<dyn Future<Output = Result<Response, String>> + Send>> {
        if self.refuses {
            let body = json!({"error": "Invalid token"}).to_string().into_bytes();
            return Box::pin(ready(Ok(Response { status: 401, body, ..Default::default() })));
        }
        let path = request.url.strip_prefix("https://api.hackmd.io/v1").unwrap();
        let path = path.split('?').next().unwrap();
        let in_team = path.strip_prefix("/teams/").and_then(|path| path.split_once('/'));
        let (team, rest) = match in_team {
            Some((team, _)) => (Some(team), &path["/teams/".len() + team.len()..]),
            None => (None, path),
        };
        // Noon on November 20, 2026.
        let day = |ago: i64| (1_795_176_000 - ago * 86_400) * 1000;
        let note = |id, title: &str, tags: &[&str], ago| {
            json!({"id": id, "title": title, "tags": tags, "lastChangedAt": day(ago),
                "content": format!("# {title}\n"), "readPermission": "owner", "writePermission": "owner"})
        };
        let mut plan = note("plan", "Weekly plan", &["work", "planning"], 0);
        plan["content"] = json!("# Weekly plan\n\nWhat to do this week.\n\n- [x] Sketch\n- [ ] Review\n");
        plan["readPermission"] = json!("guest");
        plan["writePermission"] = json!("signed_in");
        plan["userPath"] = json!("ada");
        plan["createdAt"] = json!(1_700_000_000_000_i64);
        let mut reading = note("reading", "Reading list", &["books"], 9);
        reading["readPermission"] = json!("signed_in");
        let mut api = note("api", "API draft", &["work"], 5);
        api["folderPaths"] = json!([{"id": "f1", "name": "Projects", "parentId": null}]);
        let notes = match team {
            Some(_) => vec![note("talk", "Lab talk", &[], 2)],
            None => vec![
                plan,
                note("retro", "Retro notes", &["work"], 3),
                note("diary", "Diary", &[], 1),
                reading,
                api,
            ],
        };
        let mut deleted = self.deleted.lock().unwrap();
        if let (Method::Delete, Some(id)) = (request.method, rest.strip_prefix("/notes/")) {
            deleted.push(id.to_owned());
        }
        if rest == "/trash/batch-restore" {
            deleted.push("t2".into());
        }
        let notes: Vec<_> =
            notes.into_iter().filter(|n| !deleted.iter().any(|id| n["id"] == id.as_str())).collect();
        let folder = |id, name, icon: Value, color: Value| json!({"id": id, "name": name, "parentId": null, "icon": icon, "color": color, "description": if name == "Ideas" { "Things to try." } else { "" }});
        let trashed = |id: &str, title: &str, ago| json!({"id": id, "title": title, "deletedAt": day(ago)});
        let teams = [("lab", "Lab"), ("atlas", "Atlas"), ("design-guild", "Design guild")];
        let body = match rest {
            "/me" => json!({"id": "u1", "name": "Ada Lovelace", "userPath": "ada"}),
            "/teams" => teams
                .map(|(path, name)| json!({"id": format!("team-{path}"), "path": path, "name": name}))
                .into(),
            "/folders" if team.is_none() && self.full => json!([
                folder("f1", "Projects", Value::Null, Value::Null),
                folder("f2", "Ideas", json!("1F4A1"), json!("#2F80ED")),
                folder("f3", "Archive", Value::Null, json!("#EB5757")),
            ]),
            "/history" => json!(notes[..4]),
            "/trash" => [("t1", "Old agenda", 1), ("t2", "Shopping", 2), ("t3", "Scratch", 4)]
                .into_iter()
                .filter(|(id, ..)| !deleted.iter().any(|gone| gone == id))
                .map(|(id, title, ago)| trashed(id, title, ago))
                .collect(),
            "/trash/batch-restore" => json!({"t2": {"status": "success"}}),
            "/folders" if team.is_none() => json!([{"id": "f1", "name": "Projects", "parentId": null}]),
            "/folders" => json!([]),
            "/folders/folder-order" => json!({}),
            "/notes" => notes.into(),
            "/notes/plan/comments" => {
                json!({"comments": plan_comments(day), "pagination": {"page": 1, "hasNext": false}})
            }
            "/notes/plan/versions" => {
                let version = |id: &str, name: &str, source: &str, ago| {
                    json!({"id": id, "name": name, "name_source": source, "created_at": day(ago),
                        "content_available": true})
                };
                let mut named = version("v2", "After review", "user", 0);
                named["description"] = json!("Added the review step.");
                named["created_by"] = json!({"user_id": "u", "display_name": "Grace Hopper"});
                json!({"data": [named, version("v1", "Nov 18", "system", 2)],
                    "meta": {"page": 1, "total_pages": 1, "total": 2}})
            }
            "/notes/plan/versions/v2" => {
                json!({"id": "v2", "name": "After review", "name_source": "user", "content_available": true,
                    "content": "# Weekly plan\n\nWhat to do.\n"})
            }
            "/notes/plan/versions/compare" => json!({"unified_diff":
                "@@ -3,1 +3,4 @@\n-What to do.\n+What to do this week.\n+\n+- [x] Sketch\n+- [ ] Review\n"}),
            rest => {
                let id = rest.strip_prefix("/notes/").expect("a note");
                notes.into_iter().find(|n| n["id"] == id).unwrap_or_default()
            }
        };
        let body = serde_json::to_vec(&body).unwrap();
        Box::pin(ready(Ok(Response { status: 200, status_text: "OK".into(), headers: Vec::new(), body })))
    }
}

#[test]
fn hackmd_workspace() {
    const AWAY: (f32, f32) = (700., 890.);
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open(home.path(), mode, 900.);
        let account = Account::new(Arc::new(FakeHackmd::default()), "secret".into(), TokenOrigin::Env);
        update(&mut shots.cx, shots.window, |w, _, cx| w.set_account(Some(account), cx));
        shots.click((80., 66.), 1);
        shots.save("23-switcher", AWAY);
        shots.press("escape");
        update(&mut shots.cx, shots.window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
        shots.save("23-my-workspace", AWAY);
        shots.click((302., 110.), 1);
        shots.save("23-view-options", AWAY);
        shots.press("end");
        shots.save("23-view-options-end", AWAY);
        shots.press("escape");
        for (filter, button) in [("work", 302.), ("Owner", 376.)] {
            shots.click((button, 110.), 1);
            let labels = read(&mut shots.cx, shots.window, |w, cx| w.menu().unwrap().read(cx).labels());
            for _ in 0..=labels.iter().position(|l| l == filter).unwrap() {
                shots.press("down");
            }
            shots.press("enter escape");
            if filter == "work" {
                update(&mut shots.cx, shots.window, |w, _, _| assert_eq!(w.finder_results().len(), 3));
            }
        }
        shots.save("23-filtered", AWAY);
    }
}

/// The search of a HackMD workspace, and what is kept of it on this computer.
#[test]
fn hackmd_offline() {
    const AWAY: (f32, f32) = (700., 890.);
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open(home.path(), mode, 900.);
        let fake = FakeHackmd { full: true, ..Default::default() };
        let account = Account::new(Arc::new(fake), "secret".into(), TokenOrigin::Env);
        update(&mut shots.cx, shots.window, |w, _, cx| w.set_account(Some(account), cx));
        update(&mut shots.cx, shots.window, |w, window, cx| {
            w.switch_workspace(Workspace::personal(), cx);
            w.open_note("plan", window, cx);
        });
        shots.click((376., 66.), 1);
        shots.press("s k e t c h");
        shots.save("42-search", AWAY);
        shots.press("escape escape cmd-,");
        shots.scroll((720., 600.), -3000.);
        shots.save("42-settings", AWAY);
    }
}

/// What could not be read: files that are too big, and HackMD.
#[test]
fn unreadable_notes() {
    const AWAY: (f32, f32) = (700., 890.);
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open(home.path(), mode, 900.);
        let folder = home.path().join("Studio notes");
        for name in ["Ideas/Big one.md", "Big two.md"] {
            std::fs::write(folder.join(name), vec![b'x'; 10 * 1024 * 1024 + 1]).unwrap();
        }
        let fake = FakeHackmd { refuses: true, ..Default::default() };
        let account = Account::new(Arc::new(fake), "secret".into(), TokenOrigin::Env);
        update(&mut shots.cx, shots.window, |w, _, cx| w.set_account(Some(account), cx));
        update(&mut shots.cx, shots.window, |w, _, cx| w.rescan(cx));
        shots.save("43-skipped", AWAY);
        update(&mut shots.cx, shots.window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
        shots.save("43-no-access", AWAY);
    }
}

/// The codes that show while Command is held.
#[test]
fn navigation_hints() {
    const AWAY: (f32, f32) = (700., 890.);
    let hold = |shots: &mut Shots, keys: gpui::Modifiers| {
        // The pointer goes first: it is not a key.
        common::hover(&mut shots.cx, shots.window, AWAY);
        common::hold(&mut shots.cx, shots.window, keys);
        shots.cx.advance_clock(hackdesk_rs::workbench::HINT_DELAY);
        redraw(&mut shots.cx, shots.window);
    };
    let (command, none) = (gpui::Modifiers::command(), gpui::Modifiers::default());
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open(home.path(), mode, 900.);
        let account = Account::new(Arc::new(FakeHackmd::default()), "secret".into(), TokenOrigin::Env);
        update(&mut shots.cx, shots.window, |w, _, cx| w.set_account(Some(account), cx));
        open_note(&mut shots.cx, shots.window, "Project plan");
        hold(&mut shots, command);
        shots.save("44-hints-editor", AWAY);
        hold(&mut shots, none);
        update(&mut shots.cx, shots.window, |w, window, cx| window.focus(&w.focus_handle(cx), cx));
        hold(&mut shots, command);
        shots.save("44-hints", AWAY);
        shots.press("cmd-d");
        shots.save("44-hints-prefix", AWAY);
        shots.press("cmd-backspace cmd-l cmd-i");
        hold(&mut shots, none);
        shots.save("44-hints-focus", AWAY);
        shots.press("cmd-,");
        hold(&mut shots, command);
        shots.save("44-hints-settings", AWAY);
    }
}

/// HackMD's folders and notes: their menus, the dialogs that change them.
#[test]
fn hackmd_folders() {
    const AWAY: (f32, f32) = (700., 890.);
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open(home.path(), mode, 900.);
        let fake = FakeHackmd { full: true, ..Default::default() };
        let account = Account::new(Arc::new(fake), "secret".into(), TokenOrigin::Env);
        update(&mut shots.cx, shots.window, |w, _, cx| w.set_account(Some(account), cx));
        update(&mut shots.cx, shots.window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
        shots.save("25-folders", AWAY);
        shots.save("25-folder-hover", (150., 216.));
        shots.right_click((208., 178.));
        shots.save("25-folder-menu", (208., 178.));
        shots.press("escape");
        shots.right_click((194., 110.));
        shots.save("25-root-menu", (194., 110.));
        shots.press("escape");
        shots.click((330., 110.), 1);
        shots.save("25-new-folder", AWAY);
        shots.press("T r a v e l");
        shots.click((744., 504.), 1);
        shots.click((648., 624.), 1);
        shots.click((720., 713.), 1);
        shots.save("25-new-folder-custom", AWAY);
        shots.press("escape");
        shots.right_click((208., 178.));
        shots.press("down down down down enter");
        shots.save("25-edit-folder", AWAY);
        shots.press("escape");
        shots.right_click((208., 178.));
        shots.press("up enter");
        shots.save("25-delete-folder", AWAY);
        shots.press("escape");
        shots.right_click((208., 216.));
        shots.press("down down down enter");
        shots.save("25-rename-folder", AWAY);
        shots.press("escape");
        shots.right_click((208., 386.));
        shots.press("up up up enter");
        shots.save("25-rename-note", AWAY);
        shots.press("escape");
        shots.right_click((208., 386.));
        shots.press("up enter");
        shots.save("25-delete-note", AWAY);
        shots.press("tab enter");
        shots.save("25-deleted", AWAY);
    }
}

/// HackMD's history and trash, and the card beside a note's row.
#[test]
fn hackmd_history_and_trash() {
    const AWAY: (f32, f32) = (700., 890.);
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open(home.path(), mode, 900.);
        let fake = FakeHackmd { full: true, ..Default::default() };
        let account = Account::new(Arc::new(fake), "secret".into(), TokenOrigin::Env);
        update(&mut shots.cx, shots.window, |w, _, cx| w.set_account(Some(account), cx));
        update(&mut shots.cx, shots.window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
        shots.save("25-folders", AWAY);
        shots.hover((208., 284.));
        shots.save("25-note-card", (208., 284.));
        shots.click((150., 775.), 1);
        shots.save("25-history", AWAY);
        shots.right_click((78., 216.));
        shots.save("25-history-menu", (78., 216.));
        shots.press("escape");
        shots.click((378., 110.), 1);
        shots.save("25-history-options", AWAY);
        shots.press("escape");
        shots.click((150., 807.), 1);
        shots.save("25-trash", AWAY);
        shots.hover((208., 178.));
        shots.save("25-trash-hover", (208., 178.));
        shots.click((150., 144.), 1);
        shots.shift_click((150., 212.));
        shots.save("25-trash-selected", (150., 212.));
        shots.click((177., 243.), 1);
        shots.click((360., 178.), 1);
        shots.save("25-restored", AWAY);
    }
}

/// A HackMD note's details: its comments, and the dialogs its buttons open.
#[test]
fn hackmd_note_details() {
    const AWAY: (f32, f32) = (700., 890.);
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open(home.path(), mode, 900.);
        let account = Account::new(Arc::new(FakeHackmd::default()), "secret".into(), TokenOrigin::Env);
        update(&mut shots.cx, shots.window, |w, _, cx| w.set_account(Some(account), cx));
        update(&mut shots.cx, shots.window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
        common::workbench::open_note(&mut shots.cx, shots.window, "Weekly plan");
        update(&mut shots.cx, shots.window, |w, window, cx| w.run("toggle-inspector", window, cx));
        redraw(&mut shots.cx, shots.window);
        shots.cx.advance_clock(Duration::from_millis(300));
        shots.save("31-comments", AWAY);
        shots.click((1322., 195.), 1);
        shots.save("31-resolved", AWAY);
        shots.click((1180., 256.), 1);
        shots.save("31-reveal", AWAY);
        shots.click((1194., 150.), 1);
        shots.save("31-share", AWAY);
        shots.click((690., 316.), 1);
        shots.save("31-share-dirty", AWAY);
        shots.press("escape");
        shots.click((1130., 150.), 1);
        shots.save("31-settings", AWAY);
        shots.click((600., 588.), 1);
        shots.click((800., 430.), 1);
        shots.press("A space p l a n space f o r space t h e space w e e k .");
        shots.save("31-settings-advanced", AWAY);
        shots.click((800., 345.), 1);
        shots.save("31-settings-folder", AWAY);
        shots.press("escape");
        shots.press("escape");
        shots.click((1236., 150.), 1);
        shots.save("31-versions", AWAY);
        shots.click((429., 336.), 1);
        shots.save("31-versions-split", AWAY);
        shots.click((1268., 296.), 1);
        shots.save("31-versions-plain", AWAY);
        shots.click((511., 258.), 1);
        shots.save("31-versions-full", AWAY);
        shots.click((255., 235.), 1);
        shots.save("31-versions-current", AWAY);
        shots.click((1193., 103.), 1);
        shots.save("31-versions-save", AWAY);
    }
}

/// The places HackDesk's switcher has its rows at, with one folder and no pinned teams.
#[test]
fn workspace_switcher() {
    const AWAY: (f32, f32) = (700., 890.);
    let switcher = (80., 66.);
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open(home.path(), mode, 900.);
        let account = || Account::new(Arc::new(FakeHackmd::default()), "secret".into(), TokenOrigin::Env);
        update(&mut shots.cx, shots.window, |w, _, cx| w.set_account(Some(account()), cx));
        shots.click((150., 845.), 1);
        shots.save("24-profile", AWAY);
        shots.press("escape");
        shots.click(switcher, 1);
        shots.click((60., 221.), 1);
        shots.save("24-more", AWAY);
        shots.save("24-team-hover", (90., 291.));
        shots.click((271., 257.), 1); // Pins Lab. The teams under More are then 24 px lower.
        shots.click((271., 315.), 1);
        shots.save("24-pinned", AWAY);
        shots.save("24-pinned-hover", (90., 277.));
        shots.click((90., 243.), 1);
        shots.save("24-team", AWAY);
        let shown = |shots: &mut Shots| read(&mut shots.cx, shots.window, |w, _| w.workspace().clone());
        assert_eq!(shown(&mut shots).name(), "Lab");
        shots.click(switcher, 1);
        shots.press("down");
        shots.save("24-keyboard", AWAY);
        shots.press("escape cmd-3");
        assert_eq!(shown(&mut shots).name(), "Atlas");

        // Another run opens the same workspace.
        let mut shots = Shots::over(home.path(), mode, 900.);
        assert_eq!(shown(&mut shots).name(), "Atlas");
        shots.save("24-signed-out", AWAY);
    }
}

#[test]
fn empty_lists() {
    const AWAY: (f32, f32) = (700., 890.);
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        let mut shots = Shots::open(home.path(), mode, 900.);
        shots.click((376., 66.), 1);
        shots.press("z z z");
        shots.save("22-no-matches", AWAY);
        std::fs::remove_dir_all(home.path().join("Studio notes")).unwrap();
        std::fs::create_dir(home.path().join("Studio notes")).unwrap();
        let mut shots = Shots::over(home.path(), mode, 900.);
        shots.save("22-empty-vault", AWAY);
        std::fs::remove_file(home.path().join(".hackdesk/settings.json")).unwrap();
        let mut shots = Shots::over(home.path(), mode, 900.);
        shots.save("22-no-vault", AWAY);
    }
}

/// AI on a passage: the button after selecting, the menu, and answers in place and below.
#[test]
fn ai() {
    const AWAY: (f32, f32) = (700., 890.);
    const TRIP: (&str, &str) = (
        "Trip notes.md",
        "# Trip notes\n\nWe is planning a trip to Kyoto in the spring, and the trains are book already.\n\n\
         - Pack light\n- Bring a camera\n\nThe second paragraph stays as it is, after the list.\n",
    );
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        Shots::open_with(home.path(), mode, 900., &[TRIP]);
        let file = home.path().join(".hackdesk/settings.json");
        let settings = std::fs::read_to_string(&file).unwrap();
        let ai = common::ai::settings(common::ai::TO_DOS);
        std::fs::write(&file, settings.replacen('{', &format!("{{{ai},"), 1)).unwrap();
        let mut shots = Shots::over(home.path(), mode, 900.);
        let (cx, window) = (&mut shots.cx, shots.window);
        let fake = common::ai::FakeAi::in_window(cx, window);
        common::workbench::open_note(cx, window, "Trip notes");
        drag(cx, window, (626., 187.), &[(766., 187.)]);
        release(cx, window, (766., 187.));
        // The line with the cursor shows its source a moment after the mouse.
        cx.advance_clock(Duration::from_millis(200));
        shots.save("40-chip", AWAY);

        let pick = |shots: &mut Shots, keys| {
            shots.click((700., 187.), 1);
            shots.cx.advance_clock(Duration::from_millis(200));
            shots.press(if cfg!(target_os = "macos") {
                "home shift-end cmd-k"
            } else {
                "home shift-end ctrl-k"
            });
            shots.press(keys);
        };
        pick(&mut shots, "");
        shots.save("40-menu", AWAY);
        shots.press("m a k e space i t space f o r m a l");
        shots.save("40-menu-typed", AWAY);
        shots.press("up enter");
        common::ai::until_answered(&mut shots.cx, window);
        shots.save("40-replace", AWAY);
        shots.click((1130., 219.), 1);
        shots.save("40-save-command", AWAY);
        shots.press("escape");
        shots.click((760., 219.), 1);
        shots.save("40-compare", AWAY);
        shots.press("escape");
        shots.press("escape");
        pick(&mut shots, "enter");
        common::ai::until_answered(&mut shots.cx, window);
        shots.save("40-below", AWAY);
        shots.press("escape");

        // What HackDesk shows in these only for a moment.
        fake.state().answer = None;
        pick(&mut shots, "enter");
        let answers =
            |w: &Workbench, app: &gpui::App| w.active_editor().unwrap().read(app).ai_answer_text().is_some();
        common::ai::until(&mut shots.cx, window, "the answer starts", answers);
        shots.save("40-running", AWAY);
        shots.press("escape");
        fake.state().answer =
            Some(Err("Claude Code is not signed in. Run claude in a terminal and sign in.".into()));
        pick(&mut shots, "enter");
        let failed =
            |w: &Workbench, app: &gpui::App| w.active_editor().unwrap().read(app).ai_error().is_some();
        common::ai::until(&mut shots.cx, window, "it says why", failed);
        shots.save("40-error", AWAY);
    }
}

/// Settings › AI, with two providers on and a command.
#[test]
fn ai_settings() {
    const AWAY: (f32, f32) = (700., 890.);
    for mode in modes() {
        let home = tempfile::tempdir().unwrap();
        Shots::open(home.path(), mode, 900.);
        let file = home.path().join(".hackdesk/settings.json");
        let settings = std::fs::read_to_string(&file).unwrap();
        let ai = common::ai::settings(common::ai::TO_DOS);
        let ai = ai
            .replacen(
                r#""commandPath":null"#,
                r#""commandPath":"/tmp/hackdesk-fake-claude-TEdreO/claude""#,
                1,
            )
            .replacen(r#""commandPath":null"#, r#""commandPath":"/tmp/hackdesk-fake-codex-JRbzHa/codex""#, 1);
        std::fs::write(&file, settings.replacen('{', &format!("{{{ai},"), 1)).unwrap();
        let mut shots = Shots::over(home.path(), mode, 900.);
        let (cx, window) = (&mut shots.cx, shots.window);
        let fake = common::ai::FakeAi::in_window(cx, window);
        fake.state().statuses = common::ai::plans();
        update(cx, window, |w, window, cx| w.open_settings(Page::Ai, window, cx));
        let checked = |_: &Workbench, _: &gpui::App| fake.state().checked.len() == 6;
        common::ai::until(cx, window, "the providers are checked", checked);
        std::thread::sleep(Duration::from_millis(50));
        redraw(cx, window);
        shots.save("41-settings", AWAY);
        shots.scroll((720., 600.), 3000.);
        shots.save("41-settings-2", AWAY);
        // The button for a new command.
        shots.click((560., 720.), 1);
        shots.save("41-new-command", AWAY);
        shots.press("escape");
        shots.scroll((720., 600.), -3000.);
        shots.click((1120., 270.), 1);
        std::thread::sleep(Duration::from_millis(50));
        shots.click((1120., 270.), 1);
        shots.save("41-turn-on", AWAY);
    }
}

#[test]
fn asking_and_naming() {
    dialogs("light");
    dialogs("dark");
}

/// The note HackDesk checks its editor with, in a tall window, one screen after the other.
fn render_preview(mode: &'static str) {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join("Studio notes");
    std::fs::create_dir_all(&folder).unwrap();
    for file in ["Render Preview.md", "photo.svg"] {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/render-preview").join(file);
        std::fs::copy(fixture, folder.join(file)).unwrap();
    }
    let mut shots = Shots::open(home.path(), mode, 2300.);
    shots.click((110., 250.), 2);
    for screen in ["preview-0", "preview-1", "preview-2", "preview-3"] {
        shots.save(screen, (700., 2290.));
        shots.scroll((900., 1000.), 2100.);
    }
}

#[test]
fn render_preview_light() {
    render_preview("light");
}

#[test]
fn render_preview_dark() {
    render_preview("dark");
}

#[test]
fn light() {
    walk("light");
}

#[test]
fn dark() {
    walk("dark");
}
