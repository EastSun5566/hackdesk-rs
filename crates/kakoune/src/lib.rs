//! Kakoune itself, as a library. It is C++ and thinks in one global state, so all sessions share its
//! registers, and one call runs at a time.
//!
//! A [`Session`] holds a copy of a note. Send it keys, let it work with [`Session::read`], and make the
//! changes it returns. Its text always ends with one line feed more than the note.
//!
//! Its shell commands, and its commands about files, buffers and clients, are off.

use std::ffi::{c_char, c_int, c_void};
use std::ops::Range;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// A place in the text: a line, from 0, and a byte in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub line: usize,
    pub column: usize,
}

/// A selection. The characters at both ends are in it, and either end can come first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Place,
    pub cursor: Place,
}

/// Lines that were replaced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// The lines as they were before any change of the same [`State`].
    pub lines: Range<usize>,
    /// Each line ends with a line feed.
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prompt {
    /// Such as `:` or `search:`.
    pub label: String,
    pub text: String,
    /// The offset of the cursor in `text`.
    pub cursor: usize,
    /// What an empty text stands for, such as the last search.
    pub hint: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Menu {
    pub items: Vec<String>,
    pub selected: Option<usize>,
    /// It completes text in the note, not in the prompt.
    pub inline: bool,
}

/// Help, such as the keys that can follow `g`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    pub title: String,
    pub lines: Vec<String>,
}

/// What a session looks like now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// What changed since the last read, in the order of the lines.
    pub changes: Vec<Change>,
    pub selections: Vec<Selection>,
    /// Which of the selections is the main one.
    pub main: usize,
    /// `normal`, `insert`, `prompt`, or while a key is waited for, such as `next-key[goto]`.
    pub mode: String,
    /// What Kakoune says about the mode, such as `2 sels (1)`.
    pub mode_info: String,
    pub message: Option<String>,
    pub error: Option<String>,
    pub prompt: Option<Prompt>,
    pub menu: Option<Menu>,
    pub info: Option<Info>,
    /// `:write` was run.
    pub save: bool,
    /// The first line in view, as far as Kakoune knows.
    pub top_line: usize,
}

#[repr(C)]
struct Sink {
    to: *mut c_void,
    change: extern "C" fn(*mut c_void, c_int, c_int, *const c_char, c_int),
    selection: extern "C" fn(*mut c_void, c_int, c_int, c_int, c_int, c_int),
    text: extern "C" fn(*mut c_void, c_int, *const c_char, c_int),
    number: extern "C" fn(*mut c_void, c_int, c_int),
}

// In embed.cc.
unsafe extern "C" {
    fn kak_start();
    fn kak_open(text: *const c_char, length: c_int) -> c_int;
    fn kak_close(id: c_int);
    fn kak_keys(id: c_int, keys: *const c_char, length: c_int);
    fn kak_paste(id: c_int, text: *const c_char, length: c_int);
    fn kak_view(id: c_int, top: c_int, rows: c_int);
    fn kak_replace(
        id: c_int,
        line: c_int,
        column: c_int,
        end_line: c_int,
        end_column: c_int,
        text: *const c_char,
        length: c_int,
    );
    fn kak_select(id: c_int, anchor_line: c_int, anchor_column: c_int, line: c_int, column: c_int);
    fn kak_tick() -> c_int;
    fn kak_read(id: c_int, sink: *const Sink);
}

/// Whether Kakoune was started. Who holds the lock may call it.
static KAKOUNE: Mutex<bool> = Mutex::new(false);

fn kakoune() -> MutexGuard<'static, bool> {
    let mut started = KAKOUNE.lock().unwrap_or_else(PoisonError::into_inner);
    if !*started {
        // SAFETY: called once, with the lock held.
        unsafe { kak_start() };
        *started = true;
    }
    started
}

/// Pointer and length, as embed.cc takes text.
fn raw(text: &str) -> (*const c_char, c_int) {
    (text.as_ptr().cast(), int(text.len()))
}

fn int(number: usize) -> c_int {
    c_int::try_from(number).unwrap_or(c_int::MAX)
}

fn size(number: c_int) -> usize {
    usize::try_from(number).unwrap_or(0)
}

/// Text from Kakoune. It is only broken where a key broke it.
///
/// # Safety
/// `text` points to `length` bytes.
unsafe fn string(text: *const c_char, length: c_int) -> String {
    if length <= 0 {
        return String::new();
    }
    // SAFETY: as the caller says.
    let bytes = unsafe { std::slice::from_raw_parts(text.cast::<u8>(), size(length)) };
    String::from_utf8_lossy(bytes).into_owned()
}

// The callbacks of `kak_read`. SAFETY, for all: `to` is the state that `Session::read` lent to this
// call, and the text lives until the callback returns.

extern "C" fn on_change(to: *mut c_void, line: c_int, removed: c_int, text: *const c_char, length: c_int) {
    let (state, text) = unsafe { (&mut *to.cast::<State>(), string(text, length)) };
    state.changes.push(Change { lines: size(line)..size(line) + size(removed), text });
}

extern "C" fn on_selection(to: *mut c_void, al: c_int, ac: c_int, cl: c_int, cc: c_int, main: c_int) {
    let state = unsafe { &mut *to.cast::<State>() };
    if main != 0 {
        state.main = state.selections.len();
    }
    let place = |line, column| Place { line: size(line), column: size(column) };
    state.selections.push(Selection { anchor: place(al, ac), cursor: place(cl, cc) });
}

extern "C" fn on_text(to: *mut c_void, what: c_int, text: *const c_char, length: c_int) {
    let (state, text) = unsafe { (&mut *to.cast::<State>(), string(text, length)) };
    // The numbers are `KakText` in embed.cc.
    match what {
        0 => state.mode = text,
        1 => state.mode_info = text,
        2 => state.message = Some(text),
        3 => state.error = Some(text),
        4 => state.prompt.get_or_insert_default().label = text,
        5 => state.prompt.get_or_insert_default().text = text,
        6 => state.prompt.get_or_insert_default().hint = text,
        7 | 8 => {
            let menu = state.menu.get_or_insert_default();
            menu.inline = what == 8;
            menu.items.push(text);
        }
        9 => state.info.get_or_insert_default().title = text,
        10 => state.info.get_or_insert_default().lines.push(text),
        _ => {}
    }
}

extern "C" fn on_number(to: *mut c_void, what: c_int, number: c_int) {
    let state = unsafe { &mut *to.cast::<State>() };
    // The numbers are `KakNumber` in embed.cc.
    match what {
        0 => state.prompt.get_or_insert_default().cursor = size(number),
        1 => state.menu.get_or_insert_default().selected = usize::try_from(number).ok(),
        2 => state.save = true,
        3 => state.top_line = size(number),
        _ => {}
    }
}

/// A note that is open in Kakoune.
#[derive(Debug)]
pub struct Session {
    id: c_int,
}

impl Session {
    /// `None` if Kakoune cannot take the text.
    pub fn open(text: &str) -> Option<Self> {
        let (_kakoune, text) = (kakoune(), format!("{text}\n"));
        let (text, length) = raw(&text);
        // SAFETY: here and below, the lock is held, and text is only read during the call.
        let id = unsafe { kak_open(text, length) };
        (id != 0).then_some(Self { id })
    }

    /// Presses keys, written as Kakoune writes them: `x`, `<a-s>`, `<lt>`, `<ret>`.
    pub fn keys(&mut self, keys: &str) {
        let (_kakoune, (keys, length)) = (kakoune(), raw(keys));
        unsafe { kak_keys(self.id, keys, length) }
    }

    /// Puts text at each selection.
    pub fn paste(&mut self, text: &str) {
        let (_kakoune, (text, length)) = (kakoune(), raw(text));
        unsafe { kak_paste(self.id, text, length) }
    }

    /// Tells which lines are in view, for the keys that scroll.
    pub fn view(&mut self, top: usize, rows: usize) {
        let _kakoune = kakoune();
        unsafe { kak_view(self.id, int(top), int(rows)) }
    }

    /// Makes a change that the application made to the note.
    pub fn replace(&mut self, range: Range<Place>, text: &str) {
        let (_kakoune, (text, length)) = (kakoune(), raw(text));
        let Range { start, end } = range;
        let (line, column) = (int(start.line), int(start.column));
        unsafe { kak_replace(self.id, line, column, int(end.line), int(end.column), text, length) }
    }

    /// Selects this, and nothing else.
    pub fn select(&mut self, selection: Selection) {
        let _kakoune = kakoune();
        let Selection { anchor, cursor } = selection;
        let (line, column) = (int(anchor.line), int(anchor.column));
        unsafe { kak_select(self.id, line, column, int(cursor.line), int(cursor.column)) }
    }

    /// Does what waits to be done, and returns how things are then. Read again after the time that comes
    /// with it: help and completions show up a moment after a key.
    pub fn read(&mut self) -> (State, Option<Duration>) {
        let _kakoune = kakoune();
        let mut state = State::default();
        let sink = Sink {
            to: (&raw mut state).cast(),
            change: on_change,
            selection: on_selection,
            text: on_text,
            number: on_number,
        };
        // SAFETY: the callbacks only run during the call, while `state` is lent to them.
        let wait = unsafe {
            let wait = kak_tick();
            kak_read(self.id, &sink);
            wait
        };
        (state, u64::try_from(wait).ok().map(Duration::from_millis))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _kakoune = kakoune();
        unsafe { kak_close(self.id) }
    }
}

#[cfg(test)]
mod tests;
