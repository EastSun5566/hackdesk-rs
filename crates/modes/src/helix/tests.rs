use super::*;
use crate::test_window::Window;

struct Note {
    doc: Document,
    helix: Helix,
    window: Window,
}

fn note(text: &str) -> Note {
    let (mut doc, mut helix) = (Document::new(text), Helix::default());
    helix.sync(&mut doc);
    Note { doc, helix, window: Window::default() }
}

impl Note {
    /// Presses keys, with spaces between them, as the editor does: what the mode leaves is typed.
    fn press(&mut self, keys: &str) -> &mut Self {
        for key in keys.split(' ') {
            let key = if key == "<Space>" { " " } else { key };
            if self.helix.key(&mut self.doc, &mut self.window, key) {
                continue;
            }
            assert!(self.helix.types(), "{key} is not for the note");
            match key {
                "<CR>" => self.edit(|doc| doc.insert("\n")),
                "<BS>" => self.edit(Document::backspace),
                _ => self.type_text(key),
            }
        }
        self
    }

    fn edit(&mut self, edit: impl FnOnce(&mut Document)) {
        edit(&mut self.doc);
        self.helix.sync(&mut self.doc);
    }

    fn type_text(&mut self, text: &str) {
        if !self.helix.typed(&mut self.doc, &mut self.window, text) {
            self.edit(|doc| doc.insert(text));
        }
    }

    /// The text with all selections: `[` and `]` around them, and `|` before the cursor.
    fn shown(&self) -> String {
        let (mut marks, text) = (Vec::new(), self.helix.rope.slice(..));
        for range in self.helix.selection.iter() {
            marks.push((range.from(), 1, "["));
            marks.push((range.cursor(text), 2, "|"));
            marks.push((range.to(), 0, "]"));
        }
        marks.sort_unstable();
        let mut shown = text.to_string();
        for (at, _, mark) in marks.into_iter().rev() {
            shown.insert_str(text.char_to_byte(at), mark);
        }
        assert_eq!(format!("{}\n", self.doc.text), text.to_string());
        shown
    }

    fn message(&self) -> String {
        self.helix.message.clone().map(|(text, _)| text).unwrap_or_default()
    }
}

#[test]
fn moving_selects() {
    let mut note = note("one two\nthree");
    assert_eq!(note.shown(), "[|o]ne two\nthree\n");
    assert!(note.doc.selection.is_empty());
    assert_eq!(note.press("w").shown(), "[one| ]two\nthree\n");
    assert_eq!(note.doc.selection, 0..4);
    assert_eq!(note.helix.cursor(&note.doc), (3, CursorShape::Block));
    assert_eq!(note.press("w").shown(), "one [tw|o]\nthree\n");
    assert_eq!(note.press("b").shown(), "one [|two]\nthree\n");
    assert!(note.doc.reversed);
    assert_eq!(note.press("g e").shown(), "one two\n[|t]hree\n");
    // No cursor goes beyond the note, though Helix has a line feed there.
    assert_eq!(note.press("g l l l l").shown(), "one two\nthree[|\n]");
    assert_eq!(note.press("j").shown(), "one two\nthre[|e]\n");
    assert_eq!(note.press("g g 3 l").shown(), "one[| ]two\nthree\n");
    assert_eq!(note.press("2 G").shown(), "one two\n[|t]hree\n");
}

#[test]
fn rows_keep_the_column() {
    let mut note = note("long line\nab\nlong line\n");
    assert_eq!(note.press("5 l j").shown(), "long line\na[|b]\nlong line\n\n");
    assert_eq!(note.press("j").shown(), "long line\nab\nlong [|l]ine\n\n");
    // What goes beyond the end is not to be gone back.
    assert_eq!(note.press("9 j 2 k").shown(), "long line\na[|b]\nlong line\n\n");
    assert_eq!(note.press("k").shown(), "long [|l]ine\nab\nlong line\n\n");
}

#[test]
fn select_mode_extends() {
    let mut note = note("one two three");
    assert_eq!(note.press("w v w").shown(), "[one two| ]three\n");
    assert_eq!(note.helix.status().state, "SEL");
    assert_eq!(note.press("f r").shown(), "[one two th|r]ee\n");
    assert_eq!(note.press("; <Esc>").shown(), "one two th[|r]ee\n");
    assert_eq!(note.helix.status().state, "NOR");
    assert_eq!(note.press("F t").shown(), "one two [|thr]ee\n");
    assert_eq!(note.press("<A-;>").shown(), "one two [th|r]ee\n");
    assert_eq!(note.press("g h t w").shown(), "[one |t]wo three\n");
    assert_eq!(note.press("<A-.>").shown(), "[one |t]wo three\n");
}

#[test]
fn lines_are_selected() {
    let mut note = note("one\ntwo\nthree");
    assert_eq!(note.press("l x").shown(), "[one|\n]two\nthree\n");
    assert_eq!(note.press("x").shown(), "[one\ntwo|\n]three\n");
    assert_eq!(note.press("d").shown(), "[|t]hree\n");
    assert_eq!(note.press("p").shown(), "three\n[one\ntwo|\n]");
    assert_eq!(note.doc.text, "three\none\ntwo");
    assert_eq!(note.press("u").shown(), "[|t]hree\n");
    // The last line goes with the line feed before it.
    assert_eq!(note.press("x d").shown(), "[|\n]");
    assert_eq!(note.press("u u").shown(), "[one\ntwo|\n]three\n");
}

#[test]
fn many_selections_change_at_once() {
    let mut note = note("a foo\nb foo\nc bar");
    note.press("% s f o o <CR>");
    assert_eq!(note.shown(), "a [fo|o]\nb [fo|o]\nc bar\n");
    assert_eq!(note.helix.cursors(&note.doc).len(), 1);
    assert_eq!(note.helix.blocks(&note.doc), vec![8..11]);
    note.press("c");
    note.press("x y");
    assert_eq!(note.doc.text, "a xy\nb xy\nc bar");
    assert_eq!(note.press("<Esc>").shown(), "a xy[|\n]b xy[|\n]c bar\n");
    // Undone at one go, and all selections come back.
    assert_eq!(note.press("u").shown(), "a [fo|o]\nb [fo|o]\nc bar\n");
    assert_eq!(note.press("U").doc.text, "a xy\nb xy\nc bar");
    assert_eq!(note.press("u ,").shown(), "a [fo|o]\nb foo\nc bar\n");
}

#[test]
fn cursors_are_copied_to_lines() {
    let mut note = note("ab c\n\nab d\na");
    assert_eq!(note.press("2 l C").shown(), "ab[| ]c\n\nab[| ]d\na\n");
    assert_eq!(note.press("i").press("(").doc.text, "ab() c\n\nab() d\na");
    assert_eq!(note.press("<BS> <CR>").doc.text, "ab\n c\n\nab\n d\na");
    assert_eq!(note.press("<BS> <C-w>").doc.text, " c\n\n d\na");
}

#[test]
fn the_editor_types_for_one_cursor() {
    let mut note = note("one two");
    assert!(note.press("w a").helix.types());
    assert_eq!(note.shown(), "[one |t]wo\n");
    assert!(!note.helix.typed(&mut note.doc, &mut note.window, "x"));
    note.press("x y");
    assert_eq!(note.shown(), "[one xy|t]wo\n");
    assert_eq!(note.press("<Esc>").shown(), "[one x|y]two\n");
    assert_eq!(note.press("i").shown(), "[|one xy]two\n");
    assert_eq!(note.press("z").shown(), "z[|one xy]two\n");
    // Keys that nothing is known about are the application's.
    assert!(!note.helix.key(&mut note.doc, &mut note.window, "<A-e>"));
    assert!(!note.helix.key(&mut note.doc, &mut note.window, "<C-b>"));
}

#[test]
fn a_dot_does_it_again() {
    let mut note = note("one two\nthree");
    note.press("e c X Y <BS> <Esc>");
    assert_eq!(note.shown(), "X[| ]two\nthree\n");
    assert_eq!(note.press("w .").shown(), "X X[|\n]three\n");
    let mut note = super::tests::note("ab\ncd");
    note.press("A").press("- <Esc> j g h 2 .");
    assert_eq!(note.doc.text, "ab-\ncd--");
}

#[test]
fn lines_are_opened_and_joined() {
    let mut note = note("  one\ntwo");
    assert_eq!(note.press("o").shown(), "  one\n  [|\n]two\n");
    // Nothing was typed.
    assert_eq!(note.press("<Esc>").shown(), "  one\n[|\n]two\n");
    assert_eq!(note.press("u").shown(), "[| ] one\ntwo\n");
    assert_eq!(note.press("o x <Esc>").doc.text, "  one\n  x\ntwo");
    assert_eq!(note.press("% J").doc.text, "  one x two");
    assert_eq!(note.press("O z <Esc>").doc.text, "  z\n  one x two");
    assert_eq!(note.press("] <Space> [ <Space>").doc.text, "\n  z\n\n  one x two");
}

#[test]
fn it_searches() {
    let mut note = note("one two\ntwo One");
    note.press("/ t w");
    // It is shown while the pattern is typed.
    assert_eq!(note.shown(), "one [t|w]o\ntwo One\n");
    let line = note.helix.panel().line.unwrap();
    assert_eq!((line.label.as_str(), line.text.as_str(), line.cursor), ("search:", "tw", 2));
    assert_eq!(note.helix.searched().unwrap().find_iter(&note.doc.text).count(), 2);
    assert_eq!(note.press("<Esc>").shown(), "[|o]ne two\ntwo One\n");
    assert_eq!(note.press("/ t w o <CR> n").shown(), "one two\n[tw|o] One\n");
    assert_eq!(note.press("n").shown(), "one [tw|o]\ntwo One\n");
    assert_eq!(note.message(), "Wrapped around document");
    assert_eq!(note.press("N").shown(), "one two\n[tw|o] One\n");
    // Small letters find capitals too.
    note.press("/ o n e <CR>");
    assert_eq!(note.shown(), "one two\ntwo [On|e]\n");
    assert_eq!(note.press("/").helix.panel().line.unwrap().hint, "one");
    note.press("<Esc> g g e *");
    assert_eq!(note.message(), "register '/' set to '\\bone\\b'");
    note.press("/ [ <CR>");
    assert!(note.helix.message.as_ref().is_some_and(|(_, error)| *error), "{:?}", note.helix.message);
}

#[test]
fn selections_are_filtered_and_split() {
    let mut note = note("a1 b2 c3");
    note.press("% S <Space> <CR>");
    assert_eq!(note.shown(), "[a|1] [b|2] [c3|\n]");
    assert_eq!(note.press("K b <CR>").shown(), "a1 [b|2] c3\n");
    note.press("% s \\ w \\ d <CR> <A-K> b <CR>");
    assert_eq!(note.shown(), "[a|1] b2 [c|3]\n");
    assert_eq!(note.press("<A-)>").shown(), "[c|3] b2 [a|1]\n");
    assert_eq!(note.press("d").helix.shared_values('"'), ["c3", "a1"]);
    assert_eq!(note.press("% s z <CR>").message(), "nothing selected");
    assert_eq!(note.press("; <A-,>").message(), "no selections remaining");
}

impl Helix {
    fn shared_values(&self, register: char) -> Vec<String> {
        shared(|shared| shared.get(register))
    }
}

#[test]
fn pairs_and_objects() {
    let mut note = note("say (one two) now");
    assert_eq!(note.press("6 l m i (").shown(), "say ([one tw|o]) now\n");
    assert_eq!(note.press("m a m").shown(), "say [(one two|)] now\n");
    assert_eq!(note.press("; m m").shown(), "say [|(]one two) now\n");
    note.press("l m r ( [");
    assert_eq!(note.doc.text, "say [one two] now");
    assert_eq!(note.press("m d m").doc.text, "say one two now");
    assert_eq!(note.press("m i w m s \"").shown(), "say [\"one|\"] two now\n");
    assert_eq!(note.press("m d x").message(), "Surround pair not found around all cursors");
    let (title, help) = note.press("m i").helix.panel().help.unwrap();
    assert_eq!((title.as_str(), help.lines().next()), ("Match inside", Some("w  Word")));
    assert_eq!(note.helix.status().pending, "mi");
    note.press("<Esc>");
    assert!(note.helix.panel().help.is_none());
}

#[test]
fn registers_and_the_clipboard() {
    let mut note = note("one two");
    note.press("e \" a");
    assert_eq!(note.helix.status().register, "reg=a");
    assert_eq!(note.press("y").message(), "yanked 1 selection to register a");
    assert_eq!(note.helix.status().register, "");
    note.press("w w \" a R");
    assert_eq!(note.doc.text, "one one");
    note.press("<Space> y");
    assert_eq!(note.window.clipboard.as_deref(), Some("one"));
    note.window.clipboard = Some("new".into());
    assert_eq!(note.press("<Space> P").doc.text, "one newone");
    note.press("i <C-r> a <Esc>");
    assert_eq!(note.doc.text, "one onenewone");
}

#[test]
fn counts_macros_and_numbers() {
    let mut note = note("- 1\n- 2\n- 3");
    // The macro selects a number and adds to it.
    note.press("Q g l <C-a> j Q");
    assert_eq!(note.message(), "Recorded to register [@]");
    assert_eq!(note.helix.shared_values('@'), ["gl<C-a>j"]);
    assert_eq!(note.press("2 q").doc.text, "- 2\n- 3\n- 4");
    assert_eq!(note.press("g g g l 1 0 <C-x>").doc.text, "- -8\n- 3\n- 4");
    note.press("2");
    assert_eq!((note.helix.status().pending, note.helix.status().place), ("2".into(), "1:4".into()));
    assert_eq!(note.press("g").helix.status().pending, "2g");
    assert_eq!(note.press("g").shown(), "- -8\n[|-] 3\n- 4\n");
}

#[test]
fn lines_are_indented_and_commented() {
    let mut note = note("one\n\n   two");
    assert_eq!(note.press("% >").doc.text, "  one\n\n    two");
    assert_eq!(note.press("2 <").doc.text, "one\n\ntwo");
    assert_eq!(note.press("<C-c>").doc.text, "<!-- one -->\n\n<!-- two -->");
    assert_eq!(note.press("<C-c> ~").doc.text, "ONE\n\nTWO");
    let mut note = super::tests::note("a = 1\nbcd = 2");
    assert_eq!(note.press("% s = <CR> &").doc.text, "a   = 1\nbcd = 2");
}

#[test]
fn it_jumps_back() {
    let mut note = note("one\ntwo\nthree");
    note.press("j g e");
    assert_eq!(note.press("<C-o>").shown(), "one\n[|t]wo\nthree\n");
    assert_eq!(note.press("<Tab>").shown(), "one\ntwo\n[|t]hree\n");
    // Jumps move with the text.
    note.press("g g O x <Esc> <C-s> <C-o> <C-o>");
    assert_eq!(note.shown(), "x\none\n[|t]wo\nthree\n");
}

#[test]
fn it_takes_commands() {
    let mut note = note("one\ntwo\nthree");
    let panel = note.press(":").helix.panel();
    assert_eq!(panel.menu.first().map(String::as_str), Some("clear-register"));
    let panel = note.press("w r <Tab>").helix.panel();
    assert_eq!((panel.line.unwrap().text.as_str(), panel.selected), ("write", Some(0)));
    assert!(panel.about.unwrap().starts_with("Save the note."));
    note.press("<CR>");
    assert_eq!(note.window.saved, 1);
    assert_eq!(note.press(": 2 <CR>").shown(), "one\n[|t]wo\nthree\n");
    assert_eq!(note.press(": z z <CR>").message(), "no such command: 'zz'");
    assert_eq!(note.press(": g <CR>").message(), "'g': Line number required");
    assert_eq!(note.press("j").message(), "");
    note.press(": é <Left> a <C-e> <BS>");
    assert_eq!(note.helix.panel().line.unwrap().text, "a");
    note.type_text("字");
    assert!(note.helix.composing("x"));
    assert_eq!(note.helix.panel().line.unwrap().text, "a字");
    assert_eq!(note.press("<BS> <BS> <BS>").helix.panel(), Panel::default());
}

#[test]
fn it_follows_the_document() {
    let mut note = note("one\ntwo");
    note.edit(|doc| doc.selection = 4..6);
    assert_eq!(note.shown(), "one\n[t|w]o\n");
    note.edit(|doc| doc.apply(&[(0..0, "zero\n".into())], 9..11));
    assert_eq!(note.press("d").shown(), "zero\none\n[|o]\n");
    // Text that is composed comes later.
    note.press("i");
    note.doc.marked = Some(9..9);
    note.helix.sync(&mut note.doc);
    assert_eq!(note.helix.cursor(&note.doc), (9, CursorShape::Bar));
}

#[test]
fn pasting_goes_to_every_cursor() {
    let mut note = note("a\nb");
    note.press("C i");
    assert!(note.helix.pasted(&mut note.doc, &mut note.window, "1\n"));
    assert_eq!(note.doc.text, "1\na\n1\nb");
    note.press("<Esc> ,");
    assert!(note.helix.pasted(&mut note.doc, &mut note.window, "2"));
    assert_eq!(note.shown(), "1\na\n1\n[|2]b\n");
    note.press("i");
    assert!(!note.helix.pasted(&mut note.doc, &mut note.window, "3"));
}
