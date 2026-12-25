//! An unsaved note beside the same note as it is now where it is kept.

use super::{NoteDialogEvent, close_button, surface, title_line};
use crate::comparison::{Comparison, Copied, Input};
use crate::theme::ActiveTheme;
use crate::ui::{self, ButtonKind};
use futures::future::BoxFuture;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, Render,
    SharedString, Subscription, Task, Window, div, prelude::*, px,
};

/// Reads the note's title and text again, or says why it cannot.
pub type ReadSource = Box<dyn Fn(&mut App) -> BoxFuture<'static, Result<(String, String), String>>>;

/// The two texts, once the kept one was read.
struct Read {
    title: SharedString,
    /// The time it was read.
    at: SharedString,
    comparison: Entity<Comparison>,
    _events: Subscription,
}

enum State {
    Reading(#[allow(dead_code, reason = "dropping it stops the read")] Task<()>),
    Failed(SharedString),
    Read(Read),
}

pub struct CompareDialog {
    focus_handle: FocusHandle,
    /// Where the note is kept: "disk" or "HackMD".
    source: &'static str,
    draft_title: SharedString,
    draft: String,
    read: ReadSource,
    state: State,
}

impl EventEmitter<NoteDialogEvent> for CompareDialog {}

impl CompareDialog {
    pub fn new(
        source: &'static str,
        draft_title: impl Into<SharedString>,
        draft: String,
        read: ReadSource,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut dialog = Self {
            focus_handle: cx.focus_handle(),
            source,
            draft_title: draft_title.into(),
            draft,
            read,
            state: State::Reading(Task::ready(())),
        };
        dialog.read(cx);
        dialog
    }

    /// The comparison, once there is one.
    pub fn comparison(&self) -> Option<&Entity<Comparison>> {
        match &self.state {
            State::Read(read) => Some(&read.comparison),
            _ => None,
        }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let reading = (self.read)(cx);
        self.state = State::Reading(cx.spawn(async move |this, cx| {
            let result = reading.await;
            this.update(cx, |this, cx| {
                this.state = match result {
                    Ok((title, content)) => this.compare(title, content, cx),
                    Err(error) => State::Failed(error.into()),
                };
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn compare(&self, title: String, content: String, cx: &mut Context<Self>) -> State {
        let texts = Input::Texts { before: content, after: self.draft.clone() };
        let comparison = cx.new(|_| Comparison::new(texts, format!("On {}", self.source), "Your draft"));
        let events = cx.subscribe(&comparison, |_, _, _: &Copied, cx| {
            cx.emit(NoteDialogEvent::Done("Copied original text.".into()))
        });
        let at = jiff::Zoned::now().strftime("%-I:%M:%S %p").to_string();
        State::Read(Read { title: title.into(), at: at.into(), comparison, _events: events })
    }

    fn render_titles(&self, title: &SharedString) -> impl IntoElement + use<> {
        let named = |name: SharedString, title: &SharedString| {
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::MEDIUM).child(name))
                .child(title.clone())
        };
        div()
            .flex()
            .gap(px(8.))
            .mb(px(12.))
            .child(named(format!("On {} title", self.source).into(), title))
            .child(named("Your draft title".into(), &self.draft_title))
    }

    fn render_body(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        match &self.state {
            State::Reading(_) => ui::subtle("Reading latest content…", cx).into_any_element(),
            State::Failed(error) => {
                let retry = ui::small_button("retry", None, "Retry", 28., ButtonKind::Default, cx)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, _, cx| this.read(cx)));
                let retry = div().flex().child(retry);
                div().flex().flex_col().gap(px(8.)).child(error.clone()).child(retry).into_any_element()
            }
            State::Read(read) => {
                read.comparison.update(cx, |comparison, _| comparison.set_width(width));
                let says = format!("Read from {} at {}.", self.source, read.at);
                let says = ui::subtle(says, cx).mb(px(12.)).text_size(cx.theme().xs()).line_height(px(16.));
                let titles = (read.title != self.draft_title).then(|| self.render_titles(&read.title));
                div().child(says).children(titles).child(read.comparison.clone()).into_any_element()
            }
        }
    }
}

impl Focusable for CompareDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for CompareDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen = window.viewport_size();
        let width = 1200_f32.min(f32::from(screen.width) - 48.);
        // What the borders and the space around leave.
        let body = self.render_body(width - 42., cx);
        surface(&self.focus_handle, cx)
            .w(px(width))
            .max_h(screen.height - px(64.))
            .p(px(20.))
            .child(title_line(cx).mb(px(16.)).pr(px(32.)).child(format!("Compare with {}", self.source)))
            .child(div().id("comparison").min_h_0().overflow_y_scroll().child(body))
            .child(close_button(cx))
    }
}
