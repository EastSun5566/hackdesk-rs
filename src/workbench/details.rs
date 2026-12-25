//! Note details: a card over the right side of a note, with the notes that link to it, its length and
//! when it changed. Each pane opens its own, and starts with it closed.

use super::Workbench;
use crate::assets::Icon;
use crate::hackmd::Workspace;
use crate::markdown::sections::count_words;
use crate::scrollbar::{self, scrollbar};
use crate::search::{BacklinkTarget, LinkTarget};
use crate::theme::{ActiveTheme, Theme};
use crate::ui;
use gpui::{
    Animation, AnimationExt, AnyElement, BoxShadow, Context, FocusHandle, FontWeight, IntoElement,
    KeyBinding, ScrollHandle, SharedString, Task, Window, actions, div, point, prelude::*, px,
};
use hackdesk_workspace::{PaneId, Tab};
use std::time::Duration;

actions!(note_details, [Close]);

const WIDTH: f32 = 340.;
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
    /// Set while the card slides out.
    closing: Option<Task<()>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Links {
    Finding,
    /// The id, title and workspace of each note.
    Found(Vec<(String, String, String)>),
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
            let details =
                Details { focus: cx.focus_handle(), scroll: ScrollHandle::new(), links: None, closing: None };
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

    /// The notes that link to a note, by id, title and workspace: those that can be opened from here.
    pub fn links_to(&self, note_id: &str) -> Links {
        let Some(index) = &self.index else { return Links::Failed };
        let target = match (&self.workspace, &self.snapshot) {
            (Workspace::Local, Some(snapshot)) => {
                BacklinkTarget::Local { vault_id: snapshot.vault_id.clone(), note_id: note_id.into() }
            }
            (Workspace::Hackmd { team, .. }, _) => BacklinkTarget::Hackmd {
                id: note_id.into(),
                short_id: note_id.into(),
                permalink: None,
                user_path: None,
                team_path: team.clone(),
            },
            _ => return Links::Failed,
        };
        let title = |target: &LinkTarget| match target {
            LinkTarget::Local { title, .. } | LinkTarget::Hackmd { title, .. } => title.clone(),
        };
        let place = match &self.workspace {
            Workspace::Local => "Local Vault".into(),
            workspace => workspace.name().to_owned(),
        };
        let notes = index.backlinks(&target).notes.into_iter().filter_map(|link| {
            let title = title(&link);
            let title = if title.is_empty() { "Untitled".into() } else { title };
            let id = self.note_here(link).filter(|id| self.tree().note(id).is_some())?;
            Some((id, title, place.clone()))
        });
        match notes.collect::<Vec<_>>() {
            notes if notes.is_empty() && self.is_indexing() => Links::Finding,
            notes => Links::Found(notes),
        }
    }

    pub(super) fn render_details(
        &mut self,
        pane: PaneId,
        tab: &Tab,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let note_id = tab.note()?.id.clone();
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
        let top = scroll.clone();
        let section = div()
            .id("details-backlinks")
            .flex_none()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(Theme::RADIUS))
            .bg(colors.background_selected)
            .font_weight(FontWeight::MEDIUM)
            .child(counted("Backlinks", count.map(|n| format!(" ({n})"))))
            .on_click(move |_, window, _| {
                top.set_offset(point(px(0.), px(0.)));
                window.refresh();
            });
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .px(px(12.))
            .py(px(10.))
            .border_b_1()
            .border_color(colors.border_subtle)
            .child(section);

        let heading = div()
            .font_weight(FontWeight::MEDIUM)
            .text_color(colors.text_subtle)
            .child(counted("LINKED FROM", count.map(|n| format!(" · {n}"))));
        let list = match links {
            Links::Finding => ui::subtle("Finding links…", cx).into_any_element(),
            Links::Failed => ui::subtle("Could not look for links.", cx).into_any_element(),
            Links::Found(notes) if notes.is_empty() => {
                ui::subtle("No other notes link here.", cx).into_any_element()
            }
            Links::Found(notes) => {
                let last = notes.len() - 1;
                let rows = notes.into_iter().enumerate().map(|(i, (id, title, workspace))| {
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
                        .on_click(cx.listener(move |this, _, window, cx| this.open_note(&id, window, cx)))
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
            .pl(px(14.))
            .pr(px(14.) + scrollbar::gutter(cx))
            .py(px(12.))
            .child(div().flex().flex_col().gap(px(8.)).child(heading).child(list));

        let words = self.desk.editor(tab).map_or(0, |e| count_words(&e.read(cx).doc.text));
        let minutes = ((words as f64 / 200.).round() as usize).max(1);
        let length = format!("{words} {} · {minutes} min read", if words == 1 { "word" } else { "words" });
        let changed = date(self.tree().note(&note_id).and_then(|n| n.updated_at));
        let changed = match self.workspace {
            Workspace::Local => format!("Local file · {changed}"),
            _ => changed,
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
            .shadow(shadow())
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

/// Tailwind's `shadow-lg`. CSS blurs half as much for the same number.
fn shadow() -> Vec<BoxShadow> {
    let layer = |y: f32, blur: f32, spread: f32| BoxShadow {
        color: gpui::black().opacity(0.1),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur / 2.),
        spread_radius: px(spread),
        inset: false,
    };
    vec![layer(10., 15., -3.), layer(4., 6., -4.)]
}

/// Such as `Nov 20, 12:00 PM`.
fn date(millis: Option<i64>) -> String {
    let time = millis.and_then(|m| jiff::Timestamp::from_millisecond(m).ok());
    let shown = |t: jiff::Timestamp| t.to_zoned(jiff::tz::TimeZone::system()).strftime("%b %-d, %-I:%M %p");
    time.map_or("No date".into(), |t| shown(t).to_string())
}
