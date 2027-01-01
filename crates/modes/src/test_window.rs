//! A window for the tests of the modes.

use crate::text::{at_column, column, line_step};
use crate::{Command, Screen};
use hackdesk_document::Document;

/// A window without rows of its own: a row is a line, a page 4 lines.
#[derive(Default)]
pub struct Window {
    pub clipboard: Option<String>,
    pub saved: usize,
    pub ran: Vec<Command>,
    pub scrolled: Vec<f32>,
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
    fn run(&mut self, command: Command) {
        match command {
            Command::Save => self.saved += 1,
            command => self.ran.push(command),
        }
    }
}
