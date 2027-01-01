use super::*;
use crate::test_window::Window;

struct Note {
    doc: Document,
    emacs: Emacs,
    window: Window,
}

fn note(text: &str) -> Note {
    let (mut doc, mut emacs) = (Document::new(text), Emacs::default());
    emacs.sync(&mut doc);
    Note { doc, emacs, window: Window::default() }
}

impl Note {
    /// Presses keys, as the editor does: what the mode leaves, the editor does.
    fn press(&mut self, keys: &str) -> &mut Self {
        for key in keys.split(' ') {
            if !self.emacs.key(&mut self.doc, &mut self.window, key) {
                match key {
                    "<BS>" => self.doc.backspace(),
                    "<Left>" => self.doc.left(false),
                    "<Esc>" => {}
                    _ if key.chars().count() > 1 => panic!("{key} is not for the note"),
                    _ if self.emacs.typed(&mut self.doc, &mut self.window, key) => {}
                    _ => self.doc.insert(key),
                }
            }
            let extended = |command: &Command| matches!(command, Command::Rows { .. });
            for command in self.window.ran.extract_if(.., |c| extended(c)) {
                let Command::Rows { rows, extend } = command else { unreachable!() };
                let to = Window::default().move_rows(&self.doc, self.doc.cursor(), rows);
                self.doc.move_to(to, extend);
            }
            self.emacs.sync(&mut self.doc);
        }
        self
    }

    /// The text with `[` and `]` around the selection and `|` at the cursor.
    fn shown(&self) -> String {
        let (mut shown, range) = (self.doc.text.clone(), self.doc.selection.clone());
        if range.is_empty() {
            shown.insert(range.start, '|');
        } else {
            shown.insert_str(range.end, if self.doc.reversed { "]" } else { "|]" });
            shown.insert_str(range.start, if self.doc.reversed { "[|" } else { "[" });
        }
        shown
    }
}

#[test]
fn it_moves() {
    let mut note = note("one two\nthree four\nfive");
    assert_eq!(note.press("<A-f>").shown(), "one| two\nthree four\nfive");
    assert_eq!(note.press("<C-n> <C-e>").shown(), "one two\nthree four|\nfive");
    assert_eq!(note.press("<A-b> <C-b>").shown(), "one two\nthree| four\nfive");
    assert_eq!(note.press("<C-a> <C-f> <C-p>").shown(), "o|ne two\nthree four\nfive");
    assert_eq!(note.press("<A-S-.>").shown(), "one two\nthree four\nfive|");
    assert_eq!(note.press("<A-<>").shown(), "|one two\nthree four\nfive");
    assert_eq!(note.press("<C-u> <C-f>").shown(), "one |two\nthree four\nfive");
    assert_eq!(note.press("<C-u> 1 2 <C-f>").shown(), "one two\nthree fo|ur\nfive");
    // With Shift it selects, without the mark.
    assert_eq!(note.press("<C-S-b>").shown(), "one two\nthree f[|o]ur\nfive");
    assert_eq!(note.press("<C-f>").shown(), "one two\nthree fo|ur\nfive");
}

#[test]
fn the_mark_selects() {
    let mut note = note("one two\nthree");
    note.press("<C-f> <C-Space> <A-f>");
    assert_eq!(note.shown(), "o[ne|] two\nthree");
    assert_eq!(note.press("<C-x> <C-x>").shown(), "o[|ne] two\nthree");
    // The arrows select too, as long as the mark is active.
    assert_eq!(note.press("<Left>").shown(), "[|one] two\nthree");
    assert_eq!(note.press("<C-g>").shown(), "|one two\nthree");
    assert_eq!(note.press("<C-f>").shown(), "o|ne two\nthree");
    // Back to the marks.
    assert_eq!(note.press("<C-e> <C-u> <C-Space>").shown(), "one| two\nthree");
    assert_eq!(note.press("<C-u> <C-Space>").shown(), "o|ne two\nthree");
    // The mouse ends it.
    note.press("<C-Space>");
    note.doc.move_to(5, false);
    note.emacs.sync(&mut note.doc);
    assert_eq!(note.press("<C-f>").shown(), "one tw|o\nthree");
    assert_eq!(note.press("<C-x> h").shown(), "[one two\nthree|]");
    assert_eq!(note.press("<Esc>",).shown(), "[one two\nthree|]");
}

#[test]
fn kills_are_yanked() {
    let mut note = note("one two\nthree\nfour");
    assert_eq!(note.press("<A-d> <A-d>").shown(), "|\nthree\nfour");
    // Kills in a row are one.
    assert_eq!(note.window.clipboard.as_deref(), Some("one two"));
    assert_eq!(note.press("<C-k> <C-k>").shown(), "|\nfour");
    assert_eq!(note.press("<C-f> <C-y>").shown(), "\none two\nthree|four");
    note.press("<C-f> <C-k> <C-y>");
    assert_eq!(note.shown(), "\none two\nthreefour|");
    assert_eq!(note.press("<A-y>").shown(), "\none two\nthreefone two\nthree|");
    // One step to undo.
    assert_eq!(note.press("<C-/>").shown(), "\none two\nthreef|");
    // What was copied elsewhere is the newest.
    note.window.clipboard = Some("new".into());
    assert_eq!(note.press("<C-y>").shown(), "\none two\nthreefnew|");
    assert_eq!(note.press("<A-BS> <C-y> <C-y>").doc.text, "\none two\nthreefnewthreefnew");
}

#[test]
fn regions_are_killed_and_copied() {
    let mut note = note("one two");
    note.press("<C-Space> <A-f> <A-w>");
    assert_eq!((note.shown().as_str(), note.window.clipboard.as_deref()), ("one| two", Some("one")));
    assert_eq!(note.press("<C-Space> <C-e> <C-w> <C-y> <C-y>").shown(), "one two two|");
    assert_eq!(note.press("<C-a> <C-u> 2 <C-k>").shown(), "|");
}

#[test]
fn small_edits() {
    let mut note = note("one two three");
    assert_eq!(note.press("<A-u> <A-c> <C-f> <C-f> <A-l>").shown(), "ONE Two three|");
    assert_eq!(note.press("<C-t>").shown(), "ONE Two three|");
    assert_eq!(note.press("<C-a> <C-f> <C-t>").shown(), "NO|E Two three");
    assert_eq!(note.press("<C-o>").shown(), "NO|\nE Two three");
    assert_eq!(note.press("<C-d> <C-u> 3 - <C-u> 2 <BS>").shown(), "NO-|E Two three");
    assert_eq!(note.press("<C-x> u").doc.text, "NO--E Two three");
    assert_eq!(note.press("<C-x> h <C-x> <C-l>").doc.text, "no--e two three");
    assert_eq!(note.press("<C-_> <C-?>").doc.text, "no--e two three");
}

#[test]
fn words_and_paragraphs_are_marked() {
    let mut note = note("\na b\nc\n\nd");
    assert_eq!(note.press("<A-h>").shown(), "\n[a b\nc|]\n\nd");
    assert_eq!(note.press("<C-g> <C-n> <A-h>").shown(), "\na b\nc\n\n[d|]");
    assert_eq!(note.press("<A-<> <C-n> <C-g> <A-@>").shown(), "\n[|a] b\nc\n\nd");
    assert_eq!(note.press("<A-@>").shown(), "\n[|a b]\nc\n\nd");
}

#[test]
fn typing_ends_the_region() {
    let mut note = note("one two");
    note.press("<C-Space> <A-f> x");
    assert_eq!(note.shown(), "x| two");
    assert_eq!(note.press("<C-f>").shown(), "x |two");
    assert_eq!(note.emacs.cursor(&note.doc), (2, CursorShape::Block));
    note.press("<C-x>");
    assert_eq!(note.emacs.cursor(&note.doc).1, CursorShape::HalfBlock);
    // No such key: nothing happens, and nothing is typed.
    assert_eq!(note.press("q").shown(), "x |two");
}

#[test]
fn the_editor_does_the_rest() {
    let mut note = note("one");
    note.press("<C-x> <C-s> <C-s> <C-m> <A-;> <C-l> <C-l> <C-l> <C-l>");
    assert_eq!(note.window.saved, 1);
    assert_eq!(note.window.ran, [Command::Find, Command::Enter, Command::Comment]);
    assert_eq!(note.window.scrolled, [0.5, 0., 1., 0.5]);
    assert!(!note.emacs.key(&mut note.doc, &mut note.window, "<C-q>"));
    assert!(!note.emacs.key(&mut note.doc, &mut note.window, "<Esc>"));
}
