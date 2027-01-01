//! The editor's key modes, such as Vim: what each key does to a [`Document`]. No GUI here.
//!
//! A key is written as Vim writes it: `a`, `A`, `<Esc>`, `<CR>`, `<C-d>`, `<S-Tab>`. What a mode needs
//! of the window, such as the rows on the screen, it asks a [`Screen`] for.

pub mod emacs;
pub mod helix;
pub mod kakoune;
mod keys;
#[cfg(test)]
mod test_window;
pub mod text;
pub mod vim;

use hackdesk_document::Document;
use std::time::Duration;

/// What a mode needs of the window it is in.
pub trait Screen {
    /// The offset `rows` rows of the screen below (or above) `offset`, near the same x.
    fn move_rows(&mut self, doc: &Document, offset: usize, rows: isize) -> usize;
    /// Scrolls by a part of the view's height, and returns the offset that much below `offset`.
    fn move_page(&mut self, doc: &Document, offset: usize, pages: f32) -> usize;
    /// An offset in the row this far down the view: 0 is its top, 1 its bottom.
    fn row_at(&self, part: f32) -> usize;
    /// Scrolls so that the cursor is this far down the view.
    fn scroll_to_cursor(&mut self, part: f32);
    /// Scrolls by rows. The cursor stays.
    fn scroll_rows(&mut self, rows: isize);
    fn clipboard(&mut self) -> Option<String>;
    fn copy(&mut self, text: &str);
    /// Has the editor do something once the key is done.
    fn run(&mut self, command: Command);
}

/// What a mode leaves to the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Save,
    Find,
    FindNext,
    FindPrevious,
    /// A new line, which goes on with a list.
    Enter,
    /// Makes the lines a comment, or no longer.
    Comment,
    /// Shows what the word can become.
    Complete,
    /// Moves the cursor by rows of the screen.
    Rows {
        rows: isize,
        extend: bool,
    },
}

/// How the cursor is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    /// A line before a character.
    Bar,
    /// Over a character.
    Block,
    /// Over the lower half of a character: an operator waits for more keys.
    HalfBlock,
}

/// A line of text a mode asks for, such as Vim's `:`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    /// What stands before the text box.
    pub label: String,
    /// What the text box starts with.
    pub text: String,
}

/// What a mode's line at the bottom of the note says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// What it is in, such as `--INSERT--`.
    pub state: String,
    /// The register for the next command.
    pub register: String,
    /// What the last command did, and whether that is an error. It has a row of its own.
    pub message: Option<(String, bool)>,
    /// The keys of a command that is not finished.
    pub pending: String,
    /// The line and the column of the cursor.
    pub place: String,
    /// What went wrong, in place of the rest.
    pub error: Option<String>,
}

/// What a mode shows besides the note, and takes the keys for itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Panel {
    /// The line that is typed, such as Kakoune's `:`.
    pub line: Option<Line>,
    /// What the line, or the word in the note, can become.
    pub menu: Vec<String>,
    pub selected: Option<usize>,
    /// What the line would do.
    pub about: Option<String>,
    /// Help: a title, and its lines as they are to be aligned.
    pub help: Option<(String, String)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub label: String,
    pub text: String,
    /// The offset of the cursor in `text`.
    pub cursor: usize,
    /// What an empty text stands for.
    pub hint: String,
    /// What an input method is composing at the cursor.
    pub composed: String,
}

/// A key mode of the editor.
pub trait Mode {
    /// Does what `key` stands for. `false`: the key is not this mode's.
    fn key(&mut self, doc: &mut Document, screen: &mut dyn Screen, key: &str) -> bool;
    /// Whether typed text goes into the note.
    fn types(&self) -> bool;
    /// Takes typed text. `false`: it goes into the note as in any editor, after `before_typing`.
    fn typed(&mut self, _doc: &mut Document, _screen: &mut dyn Screen, _text: &str) -> bool {
        false
    }
    /// Takes text that an input method is still composing. `false`: it is shown in the note.
    fn composing(&mut self, _text: &str) -> bool {
        false
    }
    /// Takes pasted text. `false`: it replaces the selection.
    fn pasted(&mut self, _doc: &mut Document, _screen: &mut dyn Screen, _text: &str) -> bool {
        false
    }
    /// Call before text is typed into the note.
    fn before_typing(&mut self, _doc: &mut Document, _text: &str) {}
    /// Call after the selection changed by other means than this mode, such as the mouse.
    fn sync(&mut self, doc: &mut Document);
    /// The offset the cursor is drawn at, and how.
    fn cursor(&self, doc: &Document) -> (usize, CursorShape);
    /// The selected parts, if they are more than the document's one selection.
    fn blocks(&self, _doc: &Document) -> Vec<std::ops::Range<usize>> {
        Vec::new()
    }
    /// The offsets of more cursors than the one.
    fn cursors(&self, _doc: &Document) -> Vec<usize> {
        Vec::new()
    }
    /// Call [`Self::wake`] after this time.
    fn wait(&self) -> Option<Duration> {
        None
    }
    /// Does what takes a moment after a key, such as to show help.
    fn wake(&mut self, _doc: &mut Document, _screen: &mut dyn Screen) {}
    fn panel(&self) -> Panel {
        Panel::default()
    }
    fn status(&self) -> Status;
    /// What the user is asked for now, in a text box.
    fn prompt(&self) -> Option<&Prompt> {
        None
    }
    /// Call when the text in the prompt changed. Returns an offset to show.
    fn prompt_changed(&mut self, _doc: &Document, _text: &str) -> Option<usize> {
        None
    }
    /// An older (or newer) text for the prompt, one that starts like `typed`.
    fn prompt_history(&mut self, _typed: &str, _older: bool) -> Option<String> {
        None
    }
    fn submit(&mut self, _doc: &mut Document, _screen: &mut dyn Screen, _text: &str) {}
    fn cancel_prompt(&mut self) {}
    /// What was searched for, to be marked in the text.
    fn searched(&self) -> Option<&regex::Regex> {
        None
    }
    /// Call before the document leaves this mode.
    fn leave(&mut self, doc: &mut Document);
}
