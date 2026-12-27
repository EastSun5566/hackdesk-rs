use super::*;
use crate::test_window::Window;

struct Note {
    doc: Document,
    kakoune: Kakoune,
    window: Window,
}

fn note(text: &str) -> Note {
    let (mut doc, mut kakoune) = (Document::new(text), Kakoune::default());
    kakoune.sync(&mut doc);
    Note { doc, kakoune, window: Window::default() }
}

impl Note {
    /// Presses keys, with spaces between them, as the editor does: what the mode leaves is typed.
    fn press(&mut self, keys: &str) -> &mut Self {
        for key in keys.split(' ') {
            let key = if key == "<Space>" { " " } else { key };
            if !self.kakoune.key(&mut self.doc, &mut self.window, key) {
                assert!(self.kakoune.types() && key.chars().count() == 1, "{key} is not for the note");
                self.type_text(key);
            }
        }
        self
    }

    fn type_text(&mut self, text: &str) {
        assert!(self.kakoune.typed(&mut self.doc, &mut self.window, text));
    }

    /// The text with the selection in brackets.
    fn shown(&self) -> String {
        let Range { start, end } = self.doc.selection;
        let text = &self.doc.text;
        format!("{}[{}]{}", &text[..start], &text[start..end], &text[end..])
    }
}

#[test]
fn it_selects_first() {
    let mut note = note("one two\nthree");
    assert_eq!(note.press("w").shown(), "[one ]two\nthree");
    assert_eq!(note.kakoune.cursor(&note.doc), (3, CursorShape::Block));
    assert_eq!(note.press("d").shown(), "[]two\nthree");
    assert_eq!(note.press("<A-l>").shown(), "[two]\nthree");
    assert_eq!(note.press("<A-S-;> <A-;>").shown(), "[two]\nthree");
    assert!(note.doc.reversed);
    assert_eq!(note.press("x d").shown(), "[]three");
    assert_eq!(note.press("u").doc.text, "two\nthree");
}

#[test]
fn typing_is_one_step_for_the_document_too() {
    let mut note = note("one two");
    note.press("w c a b <Space> <BS> <CR> < <Esc>");
    assert_eq!(note.doc.text, "ab\n<two");
    note.doc.undo();
    assert_eq!(note.doc.text, "one two");
    note.kakoune.sync(&mut note.doc);
    assert_eq!(note.press("d").doc.text, "two");
}

#[test]
fn all_cursors_type() {
    let mut note = note("a1\na2\na3");
    note.press("% s a <CR>");
    assert_eq!((note.kakoune.cursors(&note.doc), note.doc.cursor()), (vec![0, 3], 6));
    assert_eq!(note.kakoune.status().pending, "3 sels (3)");
    note.press("i");
    note.type_text("中文");
    assert_eq!(note.doc.text, "中文a1\n中文a2\n中文a3");
    assert_eq!(note.kakoune.status().state, "INS");
}

#[test]
fn composed_text_goes_to_all_cursors_when_it_is_done() {
    let mut note = note("a1\na2");
    note.press("% s a <CR> i");
    let at = note.doc.cursor();
    note.doc.insert("zhong");
    note.doc.marked = Some(at..at + 5);
    note.kakoune.sync(&mut note.doc);
    assert_eq!(note.doc.text, "a1\nzhonga2");
    note.type_text("中");
    assert_eq!(note.doc.text, "中a1\n中a2");
}

#[test]
fn the_end_of_the_note_is_a_place() {
    let mut note = note("one\ntwo");
    assert_eq!(note.press("g e o x <Esc>").doc.text, "one\ntwo\nx");
    assert_eq!(note.press("x d x d x d").doc.text, "");
    note.press("i");
    assert_eq!(note.kakoune.cursor(&note.doc), (0, CursorShape::Bar));
    assert_eq!(note.press("a <Esc>").doc.text, "a");
}

#[test]
fn changes_from_elsewhere_are_known() {
    let mut note = note("one two");
    note.doc.edit(&[(0..3, "é".into())]);
    note.doc.selection = 3..6;
    note.kakoune.sync(&mut note.doc);
    assert_eq!(note.press("c 1 <Esc>").doc.text, "é 1");
    // As when Enter goes on with a list.
    note.press("o");
    note.doc.insert("- x");
    note.kakoune.sync(&mut note.doc);
    assert_eq!(note.press("y").doc.text, "é 1\n- xy");
}

#[test]
fn the_panel_shows_what_is_asked_for() {
    let mut note = note("一 二 一");
    note.press("%");
    note.press("s");
    assert!(note.kakoune.composing("yi"));
    let line = note.kakoune.panel().line.unwrap();
    assert_eq!((line.label.as_str(), line.text.as_str(), line.composed.as_str()), ("select:", "", "yi"));
    note.type_text("一");
    let line = note.kakoune.panel().line.unwrap();
    assert_eq!((line.text.as_str(), line.cursor, line.composed.as_str()), ("一", 3, ""));
    note.press("<CR>");
    assert_eq!(note.kakoune.panel().line, None);
    assert_eq!(note.kakoune.cursors(&note.doc).len(), 1);
    note.press("g");
    while note.kakoune.panel().help.is_none() {
        std::thread::sleep(note.kakoune.wait().expect("help comes later"));
        note.kakoune.wake(&mut note.doc, &mut note.window);
    }
    assert_eq!(note.kakoune.panel().help.unwrap().0, "goto");
}

#[test]
fn it_tells_and_saves() {
    let mut note = note("one");
    note.press("w y");
    assert_eq!(note.kakoune.status().message, Some(("yanked 1 selections to register \"".into(), false)));
    note.press(": w <CR>");
    assert_eq!((note.window.saved, note.kakoune.status().message), (1, None));
    note.press(": z z <CR>");
    let (message, error) = note.kakoune.status().message.unwrap();
    assert!(error && message.contains("no such command"));
    assert_eq!(note.press("v t").window.scrolled, [0.]);
}

#[test]
fn some_keys_are_the_applications() {
    let mut note = note("- one\ntwo");
    let mut takes = |keys: &str, key: &str| {
        if !keys.is_empty() {
            note.press(keys);
        }
        note.kakoune.key(&mut note.doc, &mut note.window, key)
    };
    assert!(!takes("", "<C-p>"));
    assert!(!takes("", "<C-S-f>"));
    assert!(!takes("i", "<CR>"), "the editor goes on with the list");
    assert!(takes("<Esc> j i", "<CR>"));
    assert!(!takes("", "a"));
}

#[test]
fn keys_have_kakounes_names() {
    let names = [
        ("a", "a"),
        ("<", "<lt>"),
        (" ", "<space>"),
        ("<CR>", "<ret>"),
        ("<C-d>", "<c-d>"),
        ("<A-S-s>", "<a-S>"),
        ("<A-S-.>", "<a-gt>"),
        ("<A-->", "<a-minus>"),
        ("<S-Tab>", "<s-tab>"),
        ("<C-A-PageUp>", "<c-a-pageup>"),
    ];
    for (key, name) in names {
        assert_eq!(key_name(key), name);
    }
}
