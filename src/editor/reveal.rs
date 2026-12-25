//! Showing a place in the note from elsewhere: a section picked in the outline.
//!
//! The text scrolls near the top and is marked for a moment.

use super::Editor;
use super::find::paint;
use super::layout::Layout;
use crate::document::excerpt::find_excerpt;
use crate::theme::Colors;
use gpui::{Context, Pixels, Task, Window, px};
use std::ops::Range;
use std::time::Duration;

/// How far from the top of the view the text goes.
pub(super) const BELOW_TOP: Pixels = px(72.);
const MARKED_FOR: Duration = Duration::from_millis(3200);

pub(super) struct Shown {
    range: Range<usize>,
    /// The next frame scrolls to it.
    scroll: bool,
    _clear: Task<()>,
}

impl Editor {
    /// Puts the cursor at the start of the line of `offset`, scrolls to that line and marks it.
    pub fn show(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        let range = self.doc.line_bounds(offset.min(self.doc.text.len()));
        self.goal_x = None;
        self.doc.move_to(range.start, false);
        self.moved(window, cx);
        self.follow_cursor = false;
        self.mark(range, cx);
    }

    /// Scrolls to the text that a comment is about and marks it, leaving the cursor where it is.
    /// Returns whether it was found; see [`find_excerpt`].
    pub fn show_excerpt(&mut self, text: &str, at: Option<(usize, usize)>, cx: &mut Context<Self>) -> bool {
        let Some(range) = find_excerpt(&self.doc.text, text, at) else { return false };
        self.mark(range, cx);
        true
    }

    fn mark(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let clear = cx.spawn(async move |editor, cx| {
            cx.background_executor().timer(MARKED_FOR).await;
            editor
                .update(cx, |editor, cx| {
                    editor.shown = None;
                    cx.notify();
                })
                .ok();
        });
        self.shown = Some(Shown { range, scroll: true, _clear: clear });
        cx.notify();
    }

    /// The marked text, while there is one.
    pub fn shown(&self) -> Option<&str> {
        self.shown.as_ref().map(|shown| &self.doc.text[shown.range.clone()])
    }

    /// Where to scroll to in this frame.
    pub(super) fn take_shown(&mut self) -> Option<usize> {
        let shown = self.shown.as_mut()?;
        std::mem::take(&mut shown.scroll).then_some(shown.range.start)
    }

    pub(super) fn paint_shown(&self, layout: &Layout, colors: &Colors, window: &mut Window) {
        if let Some(shown) = &self.shown {
            let line = colors.focus_ring.opacity(0.38);
            paint(layout, &shown.range, colors.primary_default.opacity(0.34), Some(line), window);
        }
    }
}
