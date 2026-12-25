//! The card beside a note's row in the sidebar: its whole title, where it is, its tags and dates.
//!
//! It shows once the pointer or the keyboard has been on a row for a moment. Going on to the next
//! row then shows that one's card at once. A press puts it away.

use super::Workbench;
use crate::assets::Icon;
use crate::theme::{ActiveTheme, Theme};
use crate::ui;
use gpui::{
    Anchor, AnyElement, App, Context, FontWeight, SharedString, Task, anchored, deferred, div, point,
    prelude::*, px,
};
use std::time::Duration;

const WAIT: Duration = Duration::from_millis(300);

/// The row that has a card, or will have it soon.
pub(super) struct Card {
    note: String,
    shown: bool,
    _wait: Task<()>,
}

impl Workbench {
    /// The pointer or the keyboard came to a note's row, or left it.
    pub(super) fn row_hovered(&mut self, note: &str, on: bool, cx: &mut Context<Self>) {
        if on {
            let shown = self.sidebar.card.as_ref().is_some_and(|card| card.shown);
            let wait = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(WAIT).await;
                this.update(cx, |this, cx| {
                    if let Some(card) = &mut this.sidebar.card {
                        card.shown = true;
                        cx.notify();
                    }
                })
                .ok();
            });
            self.sidebar.card = Some(Card { note: note.to_owned(), shown, _wait: wait });
            return cx.notify();
        }
        // The next row may be told first that the pointer came, or after this.
        let (note, this) = (note.to_owned(), cx.entity());
        cx.defer(move |cx| {
            this.update(cx, |this, cx| {
                if this.sidebar.card.as_ref().is_some_and(|card| card.note == note) {
                    this.sidebar.card = None;
                    cx.notify();
                }
            })
        });
    }

    /// The card beside the row of a note, if it shows now.
    pub(super) fn row_card(&self, note: &str, cx: &App) -> Option<AnyElement> {
        let shown = self.sidebar.card.as_ref().is_some_and(|card| card.shown && card.note == note);
        if !shown || self.menu.is_some() || cx.has_active_drag() {
            return None;
        }
        let card = anchored()
            .anchor(Anchor::LeftCenter)
            .offset(point(px(10.), px(0.)))
            .snap_to_window_with_margin(px(8.))
            .child(self.note_card(note, cx)?);
        let edge = div().absolute().right_0().top_1_2().child(deferred(card).with_priority(1));
        Some(edge.into_any_element())
    }

    fn note_card(&self, id: &str, cx: &App) -> Option<AnyElement> {
        let theme = cx.theme();
        let colors = &theme.colors;
        let mut folder = None;
        let (title, tags, dates) = if let Some(note) = self.trashed_note(id) {
            let dates =
                [("Deleted", note.deleted_at_millis), ("Kept until", note.permanent_delete_at_millis)];
            (&note.title, &note.tags, dates)
        } else {
            let note = self.find_note(id)?;
            let tree = if self.tree.note(id).is_some() { &self.tree } else { self.listed() };
            let names = tree.path(note.folder.as_deref()).into_iter().map(|f| f.name.as_str());
            folder = Some(names.collect::<Vec<_>>().join(" / ")).filter(|label| !label.is_empty());
            (&note.title, &note.tags, [("Edited", note.updated_at), ("", None)])
        };
        let small = || div().text_size(theme.xs()).line_height(px(16.)).text_color(colors.text_subtle);
        let folder = folder.map(|folder| {
            small()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(ui::icon(Icon::Folder, 14, colors.text_subtle))
                .child(div().min_w_0().truncate().child(SharedString::from(folder)))
        });
        let tags = (!tags.is_empty()).then(|| {
            div().flex().flex_wrap().gap(px(4.)).children(tags.iter().map(|tag| {
                div()
                    .px(px(6.))
                    .rounded(px(Theme::RADIUS_SMALL))
                    .bg(colors.background_hover)
                    .text_size(theme.xs())
                    .line_height(px(20.))
                    .child(SharedString::from(tag.clone()))
            }))
        });
        let dates = dates
            .into_iter()
            .filter(|(_, at)| at.is_some())
            .map(|(what, at)| small().child(SharedString::from(format!("{what} {}", ui::date(at)))));
        let card = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .w(px(256.))
            .px(px(12.))
            .py(px(10.))
            .bg(colors.background_raised)
            .border_1()
            .border_color(colors.border_default)
            .rounded(px(Theme::RADIUS))
            .shadow(ui::large_shadow())
            .text_size(theme.sm())
            .line_height(px(20.))
            .text_color(colors.text_default)
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.text_emphasize)
                    .child(SharedString::from(super::documents::shown_title(title).to_owned())),
            )
            .children(folder)
            .children(tags)
            .children(dates);
        Some(card.into_any_element())
    }
}
