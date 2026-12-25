//! Note details: a card over the right side of a note, with its comments on HackMD, the notes that link
//! to it, its length and when it changed. Each pane opens its own, and starts with it closed.

use super::{ToastKind, Workbench};
use crate::assets::Icon;
use crate::comments::{Comments, CommentsEvent};
use crate::hackmd::{Comment, Permission};
use crate::markdown::sections::count_words;
use crate::scrollbar::{self, scrollbar};
use crate::search::LinkTarget;
use crate::theme::{ActiveTheme, Theme};
use crate::ui::{self, ButtonKind};
use gpui::{
    Animation, AnimationExt, AnyElement, Context, Entity, FocusHandle, FontWeight, IntoElement, KeyBinding,
    ScrollHandle, SharedString, Subscription, Task, Window, actions, div, point, prelude::*, px,
};
use hackdesk_workspace::{PaneId, Tab};
use std::time::Duration;

actions!(note_details, [Close]);

const WIDTH: f32 = 340.;
/// What it takes of the note's width, with the space around it.
pub(super) const SPACE: f32 = WIDTH + 2. * INSET;
/// Between the card and the edges of the pane.
const INSET: f32 = 6.;
const SLIDE: Duration = Duration::from_millis(200);

pub(super) fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys([KeyBinding::new("escape", Close, Some("NoteDetails"))]);
}

/// The open details of a pane.
pub(super) struct Details {
    pub focus: FocusHandle,
    pub(super) scroll: ScrollHandle,
    /// The links found last, and the note they are for.
    links: Option<(String, Links)>,
    /// The comments of the note shown last, and its id.
    comments: Option<(String, Entity<Comments>, Subscription)>,
    /// The section chosen in the header, from the top.
    section: usize,
    /// Set while the card slides out.
    closing: Option<Task<()>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Links {
    Finding,
    Found(Vec<LinkTarget>),
    Failed,
}

impl Workbench {
    /// The active pane shows its note's details.
    pub fn details_open(&self) -> bool {
        self.shows_details(self.desk.tabs.active_pane().id)
    }

    pub(super) fn shows_details(&self, pane: PaneId) -> bool {
        self.details.get(&pane).is_some_and(|d| d.closing.is_none())
    }

    pub(super) fn toggle_details(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shows_details(pane) {
            let details = Details {
                focus: cx.focus_handle(),
                scroll: ScrollHandle::new(),
                links: None,
                comments: None,
                section: 0,
                closing: None,
            };
            self.details.insert(pane, details);
        } else if let Some(details) = self.details.get_mut(&pane) {
            details.closing = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SLIDE).await;
                this.update(cx, |this, cx| {
                    this.details.remove(&pane);
                    cx.notify();
                })
                .ok();
            }));
            if details.focus.contains_focused(window, cx) {
                self.focus_content(window, cx);
            }
        }
        cx.notify();
    }

    /// Looks for links again, once the index has changed.
    pub(super) fn forget_links(&mut self) {
        self.details.values_mut().for_each(|d| d.links = None);
    }

    /// The notes that link to a note: those that can be opened from here.
    pub fn links_to(&self, note_id: &str) -> Links {
        let Some(index) = &self.index else { return Links::Failed };
        let Some(target) = self.linked_as(note_id) else { return Links::Failed };
        let notes = index.backlinks(&target).notes.into_iter().filter(|link| self.can_open(link));
        match notes.collect::<Vec<_>>() {
            notes if notes.is_empty() && self.is_indexing() => Links::Finding,
            notes => Links::Found(notes),
        }
    }

    /// The comments of the note that a pane shows, if it is on HackMD.
    pub fn comments(&self, pane: PaneId) -> Option<&Entity<Comments>> {
        self.details.get(&pane)?.comments.as_ref().map(|(_, comments, _)| comments)
    }

    /// Starts reading the comments of the note a pane shows now, unless they are there.
    fn keep_comments(&mut self, pane: PaneId, note_id: &str, cx: &mut Context<Self>) {
        let service = self.hackmd_place().map(|(service, _)| service);
        let Some(details) = self.details.get_mut(&pane) else { return };
        if details.comments.as_ref().is_some_and(|(id, ..)| id == note_id) {
            return;
        }
        details.section = 0;
        details.comments = service.map(|service| {
            let comments = cx.new(|cx| Comments::new(service, note_id.to_owned(), cx));
            let events = cx.subscribe(&comments, move |this, _, event, cx| match event {
                CommentsEvent::Reveal(comment) => this.show_commented(pane, comment, cx),
                CommentsEvent::Info(says) => this.notice(ToastKind::Info, *says, cx),
                CommentsEvent::Error(says) => this.error(says.clone(), cx),
            });
            // Their number is in the header.
            cx.observe(&comments, |_, _, cx| cx.notify()).detach();
            (note_id.to_owned(), comments, events)
        });
    }

    /// Shows the text that a comment is about in the note's editor.
    fn show_commented(&mut self, pane: PaneId, comment: &Comment, cx: &mut Context<Self>) {
        let panes = self.desk.tabs.panes();
        let tab = panes.iter().find(|p| p.id == pane).and_then(|p| p.active);
        let Some(tab) = tab.and_then(|id| self.desk.tabs.tab(id)).cloned() else { return };
        let Some(editor) = self.desk.editor(&tab).cloned() else { return };
        if tab.view.is_some() {
            self.desk.tabs.show_view(tab.id, None);
            self.settle(cx);
        }
        let at = comment.current_anchor.or(comment.anchor).map(|a| (a.offset as usize, a.length as usize));
        let text = comment.excerpt.as_deref().unwrap_or_default();
        if !editor.update(cx, |editor, cx| editor.show_excerpt(text, at, cx)) {
            self.notice(ToastKind::Info, "Couldn't find the commented text in this note.", cx);
        }
    }

    pub(super) fn render_details(
        &mut self,
        pane: PaneId,
        tab: &Tab,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let note_id = tab.note()?.id.clone();
        self.keep_comments(pane, &note_id, cx);
        let on_hackmd = self.hackmd_note(&note_id).cloned();
        let comments = self.comments(pane).cloned();
        let details = self.details.get(&pane)?;
        let links = match &details.links {
            Some((id, links)) if *id == note_id && *links != Links::Finding => links.clone(),
            _ => self.links_to(&note_id),
        };
        let details = self.details.get_mut(&pane)?;
        details.links = Some((note_id.clone(), links.clone()));
        let (focus, scroll) = (details.focus.clone(), details.scroll.clone());
        let closing = details.closing.is_some();

        let colors = cx.colors().clone();
        let (xs, menu) = (cx.theme().xs(), cx.theme().menu());
        let count = match &links {
            Links::Found(notes) => Some(notes.len()),
            _ => None,
        };
        let counted = |label: &str, count: Option<String>| -> SharedString {
            format!("{label}{}", count.unwrap_or_default()).into()
        };
        let comment_count = comments.as_ref().map(|comments| comments.read(cx).open_count());
        let mut sections = vec![counted("Backlinks", count.map(|n| format!(" ({n})")))];
        if let Some(count) = comment_count {
            sections.insert(0, counted("Comments", count.map(|n| format!(" ({n})"))));
        }
        let chosen = self.details.get(&pane)?.section;
        let sections = sections.into_iter().enumerate().map(|(i, says)| {
            let scroll = scroll.clone();
            div()
                .id(("details-section", i))
                .flex_none()
                .px(px(8.))
                .py(px(4.))
                .rounded(px(Theme::RADIUS))
                .map(|d| match i == chosen {
                    true => d.bg(colors.background_selected).font_weight(FontWeight::MEDIUM),
                    false => d
                        .text_color(colors.text_subtle)
                        .hover(|d| d.bg(colors.element_bg_hover).text_color(colors.text_default)),
                })
                .tab_index(0)
                .focus_visible(ui::ringed(cx))
                .child(says)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(details) = this.details.get_mut(&pane) {
                        details.section = i;
                    }
                    match i {
                        0 => scroll.set_offset(point(px(0.), px(0.))),
                        _ => scroll.scroll_to_top_of_item(i),
                    }
                    cx.notify();
                }))
        });
        let actions = on_hackmd.is_some().then(|| {
            let button = |id: &'static str, says: &'static str, command: &'static str| {
                ui::small_button(id, None, says, 24., ButtonKind::Default, cx)
                    .px(px(8.))
                    .bg(colors.background_default)
                    .font_weight(FontWeight::MEDIUM)
                    .tab_index(0)
                    .on_click(cx.listener(move |this, _, window, cx| this.run(command, window, cx)))
            };
            div()
                .flex()
                .flex_none()
                .gap(px(4.))
                .child(button("details-settings", "Settings", "note-settings"))
                .child(button("details-share", "Share", "share-note"))
                .child(
                    ui::icon_button("details-versions", Icon::History, 24., 14, true, cx)
                        .tab_index(0)
                        .focus_visible(ui::ringed(cx))
                        .tooltip(ui::tooltip("Version history", None))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.run("show-note-versions", window, cx)),
                        ),
                )
        });
        let header = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_x(px(8.))
            .gap_y(px(6.))
            .px(px(12.))
            .py(px(10.))
            .border_b_1()
            .border_color(colors.border_subtle)
            .child(div().flex().min_w_0().items_center().gap(px(4.)).children(sections))
            .children(actions);

        let heading = ui::small_heading(counted("LINKED FROM", count.map(|n| format!(" · {n}"))), cx);
        let list = match links {
            Links::Finding => ui::subtle("Finding links…", cx).into_any_element(),
            Links::Failed => ui::subtle("Could not look for links.", cx).into_any_element(),
            Links::Found(notes) if notes.is_empty() => {
                ui::subtle("No other notes link here.", cx).into_any_element()
            }
            Links::Found(notes) => {
                let last = notes.len() - 1;
                let rows =
                    notes.into_iter().enumerate().map(|(i, link)| {
                        let (LinkTarget::Local { title, .. } | LinkTarget::Hackmd { title, .. }) = &link;
                        let title = if title.is_empty() { "Untitled".into() } else { title.clone() };
                        let workspace = self.place_of(&link);
                        let group: SharedString = format!("backlink-{i}").into();
                        let emphasized = colors.text_default;
                        let arrow = ui::icon(Icon::ArrowUpRight, 14, colors.text_subtler)
                            .group_hover(group.clone(), move |icon| icon.text_color(emphasized));
                        div()
                            .id(("backlink", i))
                            .group(group)
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(12.))
                            .py(px(10.))
                            .when(i < last, |d| d.border_b_1().border_color(colors.border_subtle))
                            .hover(|d| d.bg(colors.background_hover))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(menu)
                                            .line_height(px(20.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(SharedString::from(title)),
                                    )
                                    .child(ui::subtle(workspace, cx).truncate()),
                            )
                            .child(arrow)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_target(link.clone(), window, cx)
                            }))
                    });
                div()
                    .overflow_hidden()
                    .rounded(px(Theme::RADIUS_LARGE))
                    .border_1()
                    .border_color(colors.border_default)
                    .bg(colors.background_default)
                    .children(rows)
                    .into_any_element()
            }
        };
        let body = div()
            .id("details-body")
            .track_scroll(&scroll)
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(20.))
            .pl(px(14.))
            .pr(px(14.) + scrollbar::gutter(cx))
            .py(px(12.))
            .children(comments.map(|comments| div().flex_none().child(comments)))
            .child(div().flex().flex_col().flex_none().gap(px(8.)).child(heading).child(list));

        let length = length_of(self.desk.editor(tab).map_or("", |e| &e.read(cx).doc.text));
        let changed = ui::date(self.tree().note(&note_id).and_then(|n| n.updated_at));
        let changed = match on_hackmd.map(|note| note.read_permission) {
            Some(Permission::Owner) => format!("Private · {changed}"),
            Some(Permission::SignedIn) => format!("Signed-in read · {changed}"),
            Some(Permission::Guest) => format!("Public · {changed}"),
            None if self.workspace.is_hackmd() => changed,
            None => format!("Local file · {changed}"),
        };
        let footer = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .px(px(14.))
            .py(px(10.))
            .border_t_1()
            .border_color(colors.border_subtle)
            .text_color(colors.text_subtle)
            .child(div().flex_none().child(length))
            .child(div().min_w_0().truncate().child(changed));

        let card = div()
            .key_context("NoteDetails")
            .track_focus(&focus)
            .occlude()
            .absolute()
            .top(px(INSET))
            .bottom(px(INSET))
            .w(px(WIDTH))
            .max_w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(Theme::RADIUS_LARGE))
            .border_1()
            .border_color(colors.border_default)
            .bg(colors.background_muted)
            .shadow(ui::large_shadow())
            .text_size(xs)
            .line_height(px(16.))
            .text_color(colors.text_default)
            .on_action(cx.listener(move |this, _: &Close, window, cx| this.toggle_details(pane, window, cx)))
            .child(header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(body)
                    .child(scrollbar("details-scrollbar", &scroll)),
            )
            .child(footer);
        let name = if closing { "details-out" } else { "details-in" };
        let slide = Animation::new(SLIDE).with_easing(move |t| if closing { t * t } else { t * (2. - t) });
        Some(
            card.with_animation((name, pane.0 as usize), slide, move |card, t| {
                let out = if closing { t } else { 1. - t };
                card.right(px(INSET - out * WIDTH)).opacity(1. - out)
            })
            .into_any_element(),
        )
    }
}

/// Such as `120 words · 1 min read`.
pub(super) fn length_of(text: &str) -> String {
    let words = count_words(text);
    let minutes = ((words as f64 / 200.).round() as usize).max(1);
    format!("{words} {} · {minutes} min read", if words == 1 { "word" } else { "words" })
}
