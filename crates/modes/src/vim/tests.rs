use super::*;

/// A window without rows of its own: a row is a line, a page 4 lines.
#[derive(Default)]
struct Window {
    clipboard: Option<String>,
    saved: usize,
    scrolled: Vec<f32>,
}

impl Screen for Window {
    fn move_rows(&mut self, doc: &Document, offset: usize, rows: isize) -> usize {
        at_column(&doc.text, line_step(&doc.text, offset, rows), column(&doc.text, offset))
    }
    fn move_page(&mut self, doc: &Document, offset: usize, pages: f32) -> usize {
        self.move_rows(doc, offset, (pages * 4.) as isize)
    }
    fn row_at(&self, _: f32) -> usize {
        0
    }
    fn scroll_to_cursor(&mut self, part: f32) {
        self.scrolled.push(part);
    }
    fn scroll_rows(&mut self, _: isize) {}
    fn clipboard(&mut self) -> Option<String> {
        self.clipboard.clone()
    }
    fn copy(&mut self, text: &str) {
        self.clipboard = Some(text.into());
    }
    fn save(&mut self) {
        self.saved += 1;
    }
}

struct Note {
    doc: Document,
    vim: Vim,
    window: Window,
}

/// A note with the cursor at `|`.
fn note(text: &str) -> Note {
    let at = text.find('|').unwrap();
    let mut doc = Document::new(text.replace('|', ""));
    doc.move_to(at, false);
    Note { doc, vim: Vim::default(), window: Window::default() }
}

impl Note {
    /// Presses keys as the editor does. `<` starts a named key, `<lt>` is the character.
    fn press(&mut self, keys: &str) -> &mut Self {
        let mut rest = keys;
        while let Some(c) = rest.chars().next() {
            let end = if c == '<' { rest.find('>').unwrap() + 1 } else { c.len_utf8() };
            let (key, left) = rest.split_at(end);
            rest = left;
            let key = if key == "<lt>" { "<" } else { key };
            if self.vim.prompt().is_some() {
                let typed = key.to_owned();
                match key {
                    "<CR>" => {
                        let text = std::mem::take(&mut self.vim.prompt.as_mut().unwrap().0.text);
                        self.vim.submit(&mut self.doc, &mut self.window, &text);
                    }
                    "<Esc>" => self.vim.cancel_prompt(),
                    _ => self.vim.prompt.as_mut().unwrap().0.text += &typed,
                }
            } else if !self.vim.key(&mut self.doc, &mut self.window, key) && self.vim.types() {
                let text = match key {
                    "<CR>" => "\n",
                    "<BS>" => {
                        self.doc.backspace();
                        continue;
                    }
                    key => key,
                };
                self.vim.before_typing(&mut self.doc, text);
                self.doc.insert(text);
            }
        }
        self
    }

    /// The text with `|` at the cursor.
    fn shows(&self) -> String {
        let mut text = self.doc.text.clone();
        text.insert(self.vim.cursor(&self.doc).0, '|');
        text
    }
}

#[track_caller]
fn check(before: &str, keys: &str, after: &str) {
    assert_eq!(note(before).press(keys).shows(), after, "{keys} in {before:?}");
}

#[test]
fn motions() {
    let text = "|one two, three\n  four\n\nfive";
    for (keys, after) in [
        ("w", "one |two, three\n  four\n\nfive"),
        ("3w", "one two, |three\n  four\n\nfive"),
        ("e", "on|e two, three\n  four\n\nfive"),
        ("$", "one two, thre|e\n  four\n\nfive"),
        ("$j", "one two, three\n  fou|r\n\nfive"),
        ("wjk", "one |two, three\n  four\n\nfive"),
        ("$jjk", "one two, three\n  fou|r\n\nfive"),
        ("j^", "one two, three\n  |four\n\nfive"),
        ("<CR>", "one two, three\n  |four\n\nfive"),
        ("G", "one two, three\n  four\n\n|five"),
        ("2G", "one two, three\n  |four\n\nfive"),
        ("Ggg", "|one two, three\n  four\n\nfive"),
        ("}", "one two, three\n  four\n|\nfive"),
        ("ft", "one |two, three\n  four\n\nfive"),
        ("2ft", "one two, |three\n  four\n\nfive"),
        ("tt;", "one two,| three\n  four\n\nfive"),
        ("ft;,", "one |two, three\n  four\n\nfive"),
        ("$Fe", "one two, thr|ee\n  four\n\nfive"),
        ("5|", "one |two, three\n  four\n\nfive"),
        ("<Right><Down>", "one two, three\n | four\n\nfive"),
        ("<C-d>", "one two, three\n  four\n|\nfive"),
        ("3wge", "one two|, three\n  four\n\nfive"),
        ("majj'a", "|one two, three\n  four\n\nfive"),
        ("wmaj`a", "one |two, three\n  four\n\nfive"),
        ("wGgg<C-o><C-o>", "one |two, three\n  four\n\nfive"),
        ("wG<C-o><C-i>", "one two, three\n  four\n\n|five"),
    ] {
        check(text, keys, after);
    }
    check("a |(b [c] d)", "%", "a (b [c] d|)");
    check("|hh", "h", "|hh");
}

#[test]
fn operators() {
    for (before, keys, after) in [
        ("|one two three", "dw", "|two three"),
        ("|one two three", "2dw", "|three"),
        ("|one two three four", "d2w", "|three four"),
        ("one |two\nthree", "dw", "one| \nthree"),
        ("one |two", "daw", "on|e"),
        ("one t|wo three", "diw", "one | three"),
        ("a\n|b\nc", "dd", "a\n|c"),
        ("a\n|b", "dd", "|a"),
        ("|a", "dd", "|"),
        ("|a\nb\nc", "2dd", "|c"),
        ("|a\nb\nc", "dj", "|c"),
        ("a\nb\n|c", "dG", "a\n|b"),
        ("ab|cd", "D", "a|b"),
        ("ab|cd", "x", "ab|d"),
        ("ab|cd", "5x", "a|b"),
        ("ab|cd", "X", "a|cd"),
        ("say \"h|i\"", "di\"", "say \"|\""),
        ("f(a|, b)", "ca(x<Esc>", "f|x"),
        ("o|ne two", "cwx<Esc>", "o|x two"),
        ("  o|ne", "ccx<Esc>", "  |x"),
        ("a|bc", "sx<Esc>", "a|xc"),
        ("|one two", "g~w", "|ONE two"),
        ("o|ne two", "gUU", "|ONE TWO"),
        ("o|ne two", "gUgU", "|ONE TWO"),
        ("ab|c", "~", "ab|C"),
        ("|a\nb\nc", ">j", "  |a\n  b\nc"),
        ("  |a", "<lt><lt>", "|a"),
        ("|abc def", "dfc", "| def"),
        ("|abc def", "dtd", "|def"),
        ("|abc def", "d/de<CR>", "|def"),
        ("|a b", "dl", "| b"),
        ("|a", "d<Esc>x", "|"),
    ] {
        check(before, keys, after);
    }
}

#[test]
fn putting_text_back() {
    for (before, keys, after) in [
        ("|one two", "dwP", "one |two"),
        ("|one two", "dwp", "tone| wo"),
        ("|a\nb", "yyp", "a\n|a\nb"),
        ("a\n|b", "yyP", "a\n|b\nb"),
        ("|a\nb", "yy2p", "a\n|a\na\nb"),
        ("|a b", "\"ayw\"bdw\"ap\"bp", "ba a| "),
        ("|one two", "yiwwviwp", "one on|e"),
        ("|ab", "yl:<Esc>\"0p", "a|ab"),
        ("|ab", "ylxp", "b|a"),
        ("|ab", "ylx\"0p", "b|a"),
        ("|a\nb", "\"Ayy\"Ayy", "|a\nb"),
    ] {
        check(before, keys, after);
    }
    let mut kept = note("|one");
    kept.press("\"+yw");
    assert_eq!(kept.window.clipboard.as_deref(), Some("one"));
    kept.window.clipboard = Some("two".into());
    assert_eq!(kept.press("\"+P").shows(), "two|one");
}

#[test]
fn insert_mode() {
    for (before, keys, after) in [
        ("o|ne", "ix<Esc>", "o|xne"),
        ("o|ne", "ax<Esc>", "on|xe"),
        ("  o|ne", "Ix<Esc>", "  |xone"),
        ("o|ne", "Ax<Esc>", "one|x"),
        ("|one", "3ix<Esc>", "xx|xone"),
        ("  |a", "ob<Esc>", "  a\n  |b"),
        ("  |a", "Ob<Esc>", "  |b\n  a"),
        ("|a", "2ob<Esc>", "a\nb\n|b"),
        ("|abcd", "Rxy<Esc>", "x|ycd"),
        ("|ab", "Rxyz<Esc>", "xy|z"),
        ("one two|", "a x<C-w>y<Esc>", "one two |y"),
        ("|one two", "A<C-o>0x<Esc>", "|xone two"),
        ("|one two", "ywA <C-r>0<Esc>", "one two one| "),
    ] {
        check(before, keys, after);
    }
    let mut typed = note("|a");
    typed.press("ione two<Esc>u");
    assert_eq!(typed.shows(), "|a", "typing is one step");
}

#[test]
fn repeating() {
    for (before, keys, after) in [
        ("|a b c d", "dw.", "|c d"),
        ("|a b c d e", "dw2.", "|d e"),
        ("|a\nb", "Ax<Esc>j.", "ax\nb|x"),
        ("|one two", "ciwx<Esc>w.", "x |x"),
        ("|a b", "xu.", "| b"),
        ("|abcdef", "vld.", "|ef"),
        ("|a\nb\nc\nd", "Vjd.", "|"),
        ("|- a", "A<CR>- b<BS>c<Esc>.", "- a\n- c\n- |c"),
        ("|a a\na a\na a", "qqdwj0q2@q", "a\na\n|a"),
        ("|1\n1", "qqA2<Esc>jq@q", "12\n1|2"),
        ("|b b b", "/b<CR>xn.", "b | "),
    ] {
        check(before, keys, after);
    }
    let mut dot = note("|a\nb");
    dot.press("Ax y<Esc>j.u");
    assert_eq!(dot.shows(), "ax y\n|b");
}

#[test]
fn visual_mode() {
    for (before, keys, after) in [
        ("|one two", "ved", "| two"),
        ("o|ne two", "vwod", "o|wo"),
        ("one t|wo", "vbd", "one |o"),
        ("|a\nb\nc", "Vjd", "|c"),
        ("a\n|b\nc", "Vcx<Esc>", "a\n|x\nc"),
        ("|abc", "vlUgvd", "|c"),
        ("a|bc", "viwrx", "|xxx"),
        ("|abc\ndef\nghi", "l<C-v>jd", "a|c\ndf\nghi"),
        ("|abc\ndef\nghi", "l<C-v>jIx<Esc>", "a|xbc\ndxef\nghi"),
        ("|abc\nd\nghi", "<C-v>jj$Ax<Esc>", "abc|x\ndx\nghix"),
        ("|abc\ndef", "<C-v>jcxy<Esc>", "x|ybc\nxyef"),
        ("|ab\ncd", "<C-v>jy$p", "ab|a\ncdc"),
        ("|a\nb\nc", "VjJ", "a| b\nc"),
        ("f(a, |b)", "vi(d", "f(|)"),
        ("|a\nb\nc", "Vj>", "  |a\n  b\nc"),
    ] {
        check(before, keys, after);
    }
    let mut lines = note("|a\nb\nc");
    lines.press("Vj");
    assert_eq!((lines.doc.selection.clone(), lines.vim.cursor(&lines.doc)), (0..3, (2, CursorShape::Block)));
    // Selecting with the mouse starts it too.
    let mut dragged = note("|one two");
    dragged.doc.selection = 0..3;
    dragged.vim.sync(&mut dragged.doc);
    assert_eq!(dragged.vim.status().state, "--VISUAL--");
    assert_eq!(dragged.press("d").shows(), "| two");
}

#[test]
fn other_commands() {
    for (before, keys, after) in [
        ("|a\n  b\nc", "J", "a| b\nc"),
        ("|a\nb\nc", "3J", "a b| c"),
        ("|a\n b", "gJ", "a| b"),
        ("|abc", "2rx", "x|xc"),
        ("a|bc", "r<CR>", "a\n|c"),
        ("a 9|", "h<C-a>", "a 1|0"),
        ("x |-1", "3<C-a>", "x |2"),
        ("|a 0x0f", "<C-a>", "a 0x1|0"),
        ("|abc", "xxuu<C-r>", "|bc"),
        ("|Hello", "g??", "|Uryyb"),
    ] {
        check(before, keys, after);
    }
    let long = format!("|{}", "word ".repeat(20).trim_end());
    let mut wrapped = note(&long);
    assert_eq!(wrapped.press("gqq").doc.text.lines().map(str::len).collect::<Vec<_>>(), [79, 19]);
}

#[test]
fn searching() {
    let text = "|one two\nTwo one\ntwo";
    for (keys, after) in [
        ("/two<CR>", "one |two\nTwo one\ntwo"),
        ("/two<CR>n", "one two\n|Two one\ntwo"),
        ("/Two<CR>", "one two\n|Two one\ntwo"),
        ("/two<CR>N", "one two\nTwo one\n|two"),
        ("?two<CR>", "one two\nTwo one\n|two"),
        ("*", "one two\nTwo |one\ntwo"),
        ("/t.o$<CR>", "one |two\nTwo one\ntwo"),
        ("/two<Esc>", "|one two\nTwo one\ntwo"),
    ] {
        check(text, keys, after);
    }
    let mut missing = note("|one");
    missing.press("/x<CR>");
    assert_eq!(missing.vim.status().error.as_deref(), Some("No match found x"));
    let mut kept = note("|one two\ntwo");
    kept.press("/two<CR>/one<Esc>n");
    assert_eq!(kept.shows(), "one two\n|two", "a search that is given up leaves the last one");
    let mut marked = note("|one");
    marked.press("/one<CR>");
    assert!(marked.vim.searched().is_some());
    marked.press(":noh<CR>");
    assert!(marked.vim.searched().is_none());
}

#[test]
fn ex_commands() {
    let text = "|one\ntwo one one\nthree";
    for (keys, after) in [
        (":3<CR>", "one\ntwo one one\n|three"),
        (":$<CR>", "one\ntwo one one\n|three"),
        (":%s/one/1/<CR>", "1\n|two 1 one\nthree"),
        (":%s/one/1/g<CR>", "1\n|two 1 1\nthree"),
        (":2s/(t)(w)/$2\\1&/<CR>", "one\n|wttwo one one\nthree"),
        (":2d<CR>", "one\n|three"),
        (":1,2d<CR>", "|three"),
        ("Vj:d<CR>", "|three"),
        (":2,3j<CR>", "one\ntwo one one| three"),
        (":g/one/d<CR>", "|three"),
        (":v/one/s/e/E/g<CR>", "one\ntwo one one\n|thrEE"),
        (":2,3sort<CR>", "one\n|three\ntwo one one"),
        (":%sort<CR>", "|one\nthree\ntwo one one"),
        (":2norm dw<CR>", "one\n|one one\nthree"),
    ] {
        check(text, keys, after);
    }
    let mut saved = note("|a");
    saved.press(":w<CR>");
    assert_eq!(saved.window.saved, 1);
    saved.press(":zz<CR>");
    assert_eq!(saved.vim.status().error.as_deref(), Some("Not an editor command \":zz\""));
    saved.press(":");
    assert_eq!(saved.vim.prompt_history("", true).as_deref(), Some("zz"));
    assert_eq!(saved.vim.prompt_history("zz", true).as_deref(), Some("w"));
}

#[test]
fn what_it_shows() {
    let mut shown = note("|one\ntwo");
    let state = |note: &Note| note.vim.status().state;
    assert_eq!(state(&shown), "--NORMAL--");
    shown.press("2d");
    assert_eq!(
        (shown.vim.status().pending, shown.vim.cursor(&shown.doc)),
        ("2d".into(), (0, CursorShape::HalfBlock))
    );
    shown.press("<Esc>i");
    assert_eq!((state(&shown), shown.vim.cursor(&shown.doc).1), ("--INSERT--".into(), CursorShape::Bar));
    shown.press("<Esc>V");
    assert_eq!(state(&shown), "--VISUAL LINE--");
    shown.press("<Esc>zt");
    assert_eq!(shown.window.scrolled, [0.]);
    // Keys that are the app's.
    assert!(!shown.vim.key(&mut shown.doc, &mut shown.window, "<C-s>"));
    assert!(!shown.vim.key(&mut shown.doc, &mut shown.window, "<Tab>"));
}
