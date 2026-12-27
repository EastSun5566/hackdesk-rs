// All notes share registers, and tests run at the same time: each uses its own.

use super::*;

/// A note that takes the changes, as the application does.
struct Note {
    text: String,
    session: Session,
    state: State,
}

impl Note {
    fn new(text: &str) -> Self {
        let session = Session::open(text).unwrap();
        let mut note = Self { text: format!("{text}\n"), session, state: State::default() };
        note.read();
        note
    }

    fn keys(&mut self, keys: &str) -> &State {
        self.session.keys(keys);
        self.read()
    }

    fn read(&mut self) -> &State {
        self.state = self.session.read().0;
        let mut lines: Vec<_> = self.text.split_inclusive('\n').map(str::to_owned).collect();
        for change in self.state.changes.iter().rev() {
            lines.splice(change.lines.clone(), [change.text.clone()]);
        }
        self.text = lines.concat();
        &self.state
    }

    /// Reads until something shows up that comes a moment after a key.
    fn wait(&mut self, until: impl Fn(&State) -> bool) -> &State {
        for _ in 0..100 {
            self.read();
            if until(&self.state) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        &self.state
    }
}

fn selection(anchor: (usize, usize), cursor: (usize, usize)) -> Selection {
    let place = |(line, column)| Place { line, column };
    Selection { anchor: place(anchor), cursor: place(cursor) }
}

#[test]
fn keys_select_and_change_text() {
    let mut note = Note::new("one two\nthree");
    assert_eq!(note.keys("w").selections, [selection((0, 0), (0, 3))]);
    note.keys("c一二 <esc>");
    assert_eq!(note.text, "一二 two\nthree\n");
    assert_eq!(note.state.mode, "normal");
    note.keys("u");
    assert_eq!(note.text, "one two\nthree\n");
    note.keys("gjxd");
    assert_eq!(note.text, "one two\n");
}

#[test]
fn chinese_letters_are_words() {
    let mut note = Note::new("中文 字");
    assert_eq!(note.keys("e").selections, [selection((0, 0), (0, 3))]);
}

#[test]
fn many_selections_type_at_once() {
    let mut note = Note::new("a-b\na-c");
    let state = note.keys("%sa<ret>");
    assert_eq!(state.selections.len(), 2);
    assert_eq!(state.mode_info, "2 sels (2)");
    note.keys("i<lt>");
    assert_eq!((note.text.as_str(), note.state.mode.as_str()), ("<a-b\n<a-c\n", "insert"));
}

#[test]
fn it_says_what_it_did() {
    let mut note = Note::new("one");
    assert_eq!(note.keys("\"zy").message.as_deref(), Some("yanked 1 selections to register z"));
    assert_eq!(note.keys("l").message, None);
    assert_eq!(note.keys(":zz<ret>").error.as_deref(), Some("1:1: 'zz': no such command"));
    let prompt = |text: &str, cursor| {
        Some(Prompt { label: ":".into(), text: text.into(), cursor, hint: String::new() })
    };
    assert_eq!(note.keys(":中文 a").prompt, prompt("中文 a", 8));
    assert_eq!(note.keys("<left>").prompt, prompt("中文 a", 7));
    note.keys("<esc>\"zs");
    assert_eq!(note.keys("x<ret>").prompt, None);
    let asked = note.keys("\"zs").prompt.clone().unwrap();
    assert_eq!((asked.text.as_str(), asked.hint.as_str()), ("", "x"));
    assert_eq!(note.keys("<esc>").prompt, None);
}

#[test]
fn help_and_completions_show_a_moment_later() {
    let mut note = Note::new("one");
    note.keys("g");
    let info = note.wait(|state| state.info.is_some()).info.clone().unwrap();
    assert_eq!(info.title, "goto");
    assert!(info.lines.iter().any(|line| line.contains("buffer top")), "{info:?}");
    note.keys("<esc>:ech");
    let menu = note.wait(|state| state.menu.is_some()).menu.clone().unwrap();
    assert_eq!((menu.items, menu.inline), (vec!["echo".to_owned()], false));
}

#[test]
fn the_application_changes_text_and_selects() {
    let mut note = Note::new("one\ntwo");
    note.session.replace(Place { line: 0, column: 3 }..Place { line: 1, column: 0 }, "é ");
    note.session.select(selection((0, 6), (0, 8)));
    assert_eq!(note.read().changes, [], "it knows its own changes");
    note.text = "oneé two\n".into();
    note.keys("d");
    assert_eq!(note.text, "oneé \n");
}

#[test]
fn notes_share_registers() {
    let (mut one, mut two) = (Note::new("one"), Note::new("two"));
    one.keys("%\"sy");
    drop(one);
    two.keys("gg\"sP");
    assert_eq!(two.text, "one\ntwo\n");
}

#[test]
fn what_belongs_to_the_application_is_off() {
    let mut note = Note::new("one");
    assert_eq!(note.keys(":q<ret>").error.as_deref(), Some("1:1: 'q': not available here"));
    assert!(note.keys(":w<ret>").save);
    assert!(!note.read().save);
    assert_eq!(note.keys(":w /tmp/x<ret>").error.as_deref(), Some("1:1: 'w': a note is saved where it is"));
    for keys in ["!true<ret>", "|cat<ret>", ":echo %sh{true}<ret>"] {
        let error = note.keys(keys).error.clone();
        assert!(error.as_ref().is_some_and(|e| e.contains("shell commands are not available")), "{error:?}");
    }
    note.keys(":buffer *debug*<ret>");
    note.keys("<c-c>");
    note.keys("%c1<esc>");
    assert_eq!(note.text, "1\n");
}

#[test]
fn scrolling_starts_from_the_view() {
    let mut note = Note::new(&["x"; 100].join("\n"));
    note.session.view(0, 20);
    let state = note.keys("<c-d>");
    assert_eq!((state.top_line, state.selections[0].cursor.line), (9, 9));
    note.session.view(8, 20);
    assert_eq!(note.keys("vt").top_line, 9);
}
