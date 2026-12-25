//! The comments on a HackMD note, as the note's details list them: the open threads, the resolved ones
//! on request, and a button on each to resolve or reopen it. HackMD has no API to write a comment.
//!
//! The view reads and changes the comments itself; [`CommentsEvent`] is what it asks of the workbench.

use crate::assets::Icon;
use crate::hackmd::{
    ActorKind, COMMENTS_UNAVAILABLE, Comment, Error, HackmdService, Resolution, Thread, Threads,
};
use crate::theme::{ActiveTheme, Theme};
use crate::ui::{self, ButtonKind};
use gpui::{
    AnyElement, Context, Div, EventEmitter, FontWeight, IntoElement, Render, SharedString, Task, Window, div,
    prelude::*, px,
};
use std::sync::Arc;

pub enum CommentsEvent {
    /// Show the text that a comment is about.
    Reveal(Box<Comment>),
    Info(&'static str),
    Error(String),
}

pub struct Comments {
    service: Arc<HackmdService>,
    note_id: String,
    /// The threads read, once they were.
    threads: Option<Threads>,
    /// Why they could not be read last time.
    error: Option<Error>,
    /// How many pages of comments are shown, and whether HackMD has another.
    pages: u64,
    has_more: bool,
    reading: Option<Task<()>>,
    /// Whether what is read is one page more.
    reading_more: bool,
    changing: Option<Task<()>>,
    show_resolved: bool,
}

impl EventEmitter<CommentsEvent> for Comments {}

impl Comments {
    pub fn new(service: Arc<HackmdService>, note_id: String, cx: &mut Context<Self>) -> Self {
        let mut comments = Self {
            service,
            note_id,
            threads: None,
            error: None,
            pages: 1,
            has_more: false,
            reading: None,
            reading_more: false,
            changing: None,
            show_resolved: false,
        };
        comments.read(1, cx);
        comments
    }

    /// How many threads are open, once they were read.
    pub fn open_count(&self) -> Option<usize> {
        self.threads.as_ref().map(|threads| threads.open.len())
    }

    /// Reads the first `pages` pages.
    fn read(&mut self, pages: u64, cx: &mut Context<Self>) {
        let (service, id) = (self.service.clone(), self.note_id.clone());
        self.reading_more = pages > self.pages;
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = async {
                let mut comments = Vec::new();
                for page in 1.. {
                    let read = service.note_comments(&id, Some(page)).await?;
                    comments.extend(read.comments);
                    if !read.has_next || page >= pages {
                        return Ok((comments, page, read.has_next));
                    }
                }
                unreachable!("there is always another number")
            };
            let read = read.await;
            this.update(cx, |this, cx| {
                this.reading = None;
                match read {
                    Ok((comments, pages, has_more)) => {
                        this.threads = Some(Threads::new(&comments));
                        this.error = None;
                        (this.pages, this.has_more) = (pages, has_more);
                    }
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Resolves or reopens a thread, then reads the comments again.
    fn resolve(&mut self, comment_id: String, resolved: bool, cx: &mut Context<Self>) {
        let (service, id) = (self.service.clone(), self.note_id.clone());
        self.changing = Some(cx.spawn(async move |this, cx| {
            let changed = service.set_comment_resolved(&id, &comment_id, resolved).await;
            this.update(cx, |this, cx| {
                this.changing = None;
                match changed {
                    Ok(Resolution::Updated) => {}
                    Ok(Resolution::Conflict) => {
                        cx.emit(CommentsEvent::Info("This thread was already updated on HackMD."));
                    }
                    Err(e) => cx.emit(CommentsEvent::Error(e.to_string())),
                }
                this.read(this.pages, cx);
            })
            .ok();
        }));
        cx.notify();
    }

    fn render_heading(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let resolved = self.threads.as_ref().map_or(0, |threads| threads.resolved.len());
        let toggle = (resolved > 0).then(|| {
            let says = if self.show_resolved { "Hide" } else { "Show" };
            div()
                .id("show-resolved")
                .px(px(6.))
                .py(px(2.))
                .rounded(px(Theme::RADIUS_SMALL))
                .text_color(colors.text_subtle)
                .hover(|d| d.bg(colors.element_bg_hover).text_color(colors.text_default))
                .tab_index(0)
                .focus_visible(ui::ringed(cx))
                .child(format!("{says} resolved ({resolved})"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_resolved = !this.show_resolved;
                    cx.notify();
                }))
        });
        let refresh = match self.reading.is_some() {
            true => div()
                .id("refreshing")
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .opacity(0.65)
                .child(ui::turning("refreshing-icon", Icon::RefreshCw, 12, colors.text_subtle)),
            false => ui::icon_button("refresh-comments", Icon::RefreshCw, 20., 12, true, cx)
                .tab_index(0)
                .focus_visible(ui::ringed(cx))
                .tooltip(ui::tooltip("Refresh comments", None))
                .on_click(cx.listener(|this, _, _, cx| this.read(this.pages, cx))),
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(ui::small_heading("OPEN THREADS", cx))
            .child(div().flex().flex_none().items_center().gap(px(4.)).children(toggle).child(refresh))
    }

    fn render_thread(&self, thread: &Thread, resolved: bool, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.colors().clone();
        let head = &thread.head;
        let id = |name: &str| SharedString::from(format!("{name}-{}", head.id));
        let (says, icon) = if resolved { ("Reopen", Icon::RotateCcw) } else { ("Resolve", Icon::Check) };
        let idle = self.changing.is_none();
        let comment = head.id.clone();
        let button = ui::small_button(id("resolve"), Some(icon), says, 24., ButtonKind::Ghost.when(idle), cx)
            .my(px(-4.))
            .mr(px(-6.))
            .when(idle, |b| {
                b.tab_index(0)
                    .on_click(cx.listener(move |this, _, _, cx| this.resolve(comment.clone(), !resolved, cx)))
            });
        let excerpt = head.excerpt.clone().filter(|text| !text.is_empty()).map(|text| {
            let about = Box::new(head.clone());
            div()
                .id(id("excerpt"))
                .w_full()
                .truncate()
                .border_l_2()
                .border_color(colors.primary_default)
                .pl(px(8.))
                .text_color(colors.primary_default)
                .hover(|d| d.underline())
                .tab_index(0)
                .focus_visible(ui::ringed(cx))
                .tooltip(ui::tooltip("Show in note", None))
                .child(text.replace('\n', " "))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(CommentsEvent::Reveal(about.clone()))))
        });
        let body = |text: &str| div().w_full().line_height(px(20.)).child(text.to_owned());
        let replies = (!thread.replies.is_empty()).then(|| {
            let replies = thread.replies.iter().map(|reply| {
                div().flex().flex_col().gap(px(2.)).child(byline(reply, cx)).child(body(&reply.body))
            });
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .border_l_1()
                .border_color(colors.border_subtle)
                .pl(px(10.))
                .pt(px(2.))
                .children(replies)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(12.))
            .border_1()
            .border_color(if resolved { colors.border_subtle } else { colors.border_default })
            .rounded(px(Theme::RADIUS_LARGE))
            .bg(colors.background_default.opacity(if resolved { 0.6 } else { 1. }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(byline(head, cx).flex_1().min_w_0())
                    .child(button),
            )
            .children(excerpt)
            .child(body(&head.body))
            .children(replies)
            .into_any_element()
    }

    fn render_list(&self, cx: &mut Context<Self>) -> Div {
        let list = div().flex().flex_col().gap(px(8.));
        if let Some(error) = &self.error {
            if error.message() == COMMENTS_UNAVAILABLE {
                return list.child(ui::subtle(COMMENTS_UNAVAILABLE, cx));
            }
            let retry = ui::small_button("retry-comments", None, "Retry", 28., ButtonKind::Default, cx)
                .tab_index(0)
                .on_click(cx.listener(|this, _, _, cx| this.read(this.pages, cx)));
            let says = ui::subtle(format!("Could not load comments. {error}"), cx);
            return list.child(says).child(div().flex().child(retry));
        }
        let Some(threads) = &self.threads else {
            let spinner = ui::spinner("loading-comments", 14, cx.colors().text_subtle);
            let says = ui::subtle("Loading comments…", cx);
            return list.child(div().flex().items_center().gap(px(8.)).child(spinner).child(says));
        };
        let none = match threads.resolved.is_empty() {
            true => "No comments on this note.",
            false => "No open comments.",
        };
        let open = threads.open.iter().map(|thread| self.render_thread(thread, false, cx));
        let open: Vec<_> = open.collect();
        let resolved = threads.resolved.iter().filter(|_| self.show_resolved);
        let resolved: Vec<_> = resolved.map(|thread| self.render_thread(thread, true, cx)).collect();
        let more = self.has_more.then(|| {
            let reading = self.reading.is_some();
            let says = if reading && self.reading_more { "Loading…" } else { "Load more" };
            let kind = ButtonKind::Default.when(!reading);
            let button = ui::small_button("more-comments", None, says, 28., kind, cx).when(!reading, |b| {
                b.tab_index(0).on_click(cx.listener(|this, _, _, cx| this.read(this.pages + 1, cx)))
            });
            div().flex().child(button)
        });
        list.when(open.is_empty(), |d| d.child(ui::subtle(none, cx)))
            .children(open)
            .children(resolved)
            .children(more)
    }
}

impl Render for Comments {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().flex().flex_col().gap(px(8.)).child(self.render_heading(cx)).child(self.render_list(cx))
    }
}

/// Who wrote a comment, and when.
fn byline(comment: &Comment, cx: &gpui::App) -> Div {
    let name = match (&comment.actor.kind, &comment.actor.display_name) {
        (ActorKind::DeletedUser, _) => "Deleted user".into(),
        (_, Some(name)) if !name.is_empty() => SharedString::from(name.clone()),
        _ => "Unknown user".into(),
    };
    let date = ui::date(comment.created_at_millis);
    div()
        .flex()
        .line_height(px(16.))
        .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(name))
        .child(div().flex_none().text_color(cx.colors().text_subtler).child(format!("\u{a0}· {date}")))
}
