//! What the sidebar shows in place of the tree on HackMD: the notes opened last (History), or the
//! deleted ones ([`super::trash`]). The rows over the account button open them.
//!
//! HackMD keeps the history, over every workspace. It cannot take a note out of it, so the notes
//! removed here are kept in the preferences and left out, until they are opened again.

use super::Workbench;
use super::trash::TrashList;
use crate::assets::Icon;
use crate::finder;
use crate::hackmd::{self, Workspace};
use crate::scrollbar;
use crate::theme::{ActiveTheme, Theme};
use crate::tree::{Note, Row, Tree};
use crate::ui;
use gpui::{AnyElement, Context, FontWeight, SharedString, Task, Window, div, prelude::*, px, relative};
use std::collections::HashMap;

/// How many notes the history has.
const LENGTH: u32 = 40;

pub(super) enum Panel {
    History(History),
    Trash(TrashList),
}

/// The notes opened last.
#[derive(Default)]
pub(super) struct History {
    /// Once read: the notes, or why there are none.
    notes: Option<Result<Tree, String>>,
    /// The team of each note, `None` in My Workspace.
    teams: HashMap<String, Option<String>>,
    _reading: Option<Task<()>>,
}

impl Workbench {
    fn history(&self) -> Option<&History> {
        match &self.sidebar.panel {
            Some(Panel::History(history)) => Some(history),
            _ => None,
        }
    }

    /// Whether the sidebar lists the notes opened last.
    pub fn shows_history(&self) -> bool {
        self.history().is_some()
    }

    /// The notes the sidebar lists: the workspace's, or the ones opened last.
    pub(super) fn listed(&self) -> &Tree {
        let history = self.history().and_then(|h| h.notes.as_ref()?.as_ref().ok());
        history.unwrap_or(&self.tree)
    }

    /// A note of the workspace, or of the history shown.
    pub(super) fn find_note(&self, id: &str) -> Option<&Note> {
        self.tree.note(id).or_else(|| self.listed().note(id))
    }

    /// The team of a HackMD note that can be from another workspace than the one shown.
    pub(super) fn team_of(&self, note_id: &str) -> Option<String> {
        let Workspace::Hackmd { team, .. } = &self.workspace else { return None };
        if self.tree.note(note_id).is_some() {
            return team.clone();
        }
        let open = self.desk.tabs.tabs().iter().filter_map(|t| t.note()).find(|n| n.id == note_id);
        let listed = || self.history().and_then(|h| h.teams.get(note_id));
        match open {
            Some(note) => note.workspace.clone(),
            None => listed().unwrap_or(team).clone(),
        }
    }

    /// Opens the history or the trash in the sidebar.
    pub(super) fn open_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.sidebar.collapsed = false;
        self.sidebar.panel = Some(panel);
        self.sidebar.card = None;
        self.refresh_panel(cx);
        cx.notify();
    }

    pub(super) fn close_panel(&mut self, cx: &mut Context<Self>) {
        self.sidebar.panel = None;
        self.sidebar.card = None;
        cx.notify();
    }

    /// Reads what the open panel lists again. What it had stays until then.
    pub(super) fn refresh_panel(&mut self, cx: &mut Context<Self>) {
        match &self.sidebar.panel {
            Some(Panel::History(_)) => self.read_history(cx),
            Some(Panel::Trash(_)) => self.read_trash(cx),
            None => {}
        }
    }

    fn read_history(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self.account.as_ref().map(|a| a.service.clone()) else { return };
        let reading = cx.spawn(async move |this, cx| {
            let read = service.history(LENGTH).await;
            this.update(cx, |this, cx| {
                let Some(Panel::History(history)) = &mut this.sidebar.panel else { return };
                let error = read.error().map(ToString::to_string).unwrap_or_default();
                let notes: Option<Vec<hackmd::Note>> = read.into_data();
                for note in notes.iter().flatten() {
                    history.teams.insert(note.id.clone(), note.team_path.clone());
                }
                let tree = notes.map(|notes| Tree::from_hackmd(&notes, &[], &Default::default()));
                history.notes = Some(tree.ok_or(error));
                cx.notify();
            })
            .ok();
        });
        if let Some(Panel::History(history)) = &mut self.sidebar.panel {
            history._reading = Some(reading);
        }
    }

    /// The rows of the history shown, the way its view options have them.
    pub(super) fn history_rows(&self) -> Option<Vec<Row>> {
        let removed = self.removed_from_history();
        self.history()?;
        let notes = finder::viewed(self.listed(), &self.sidebar.history_view);
        let shown = notes.into_iter().filter(|n| !removed.is_some_and(|r| r.contains(&n.id)));
        Some(shown.map(|note| Row::of_note(0, note)).collect())
    }

    /// The notes this account took out of its history.
    fn removed_from_history(&self) -> Option<&std::collections::BTreeSet<String>> {
        self.preferences.removed_from_history.get(&self.user.as_ref()?.id)
    }

    pub(super) fn remove_from_history(&mut self, note_id: &str, cx: &mut Context<Self>) {
        let Some(account) = self.user.as_ref().map(|u| u.id.clone()) else { return };
        let id = note_id.to_owned();
        self.keep_preference(
            |p| {
                p.removed_from_history.entry(account).or_default().insert(id);
            },
            cx,
        );
    }

    /// Opening a note puts it back in the history.
    pub(super) fn back_in_history(&mut self, note_id: &str, cx: &mut Context<Self>) {
        if !self.removed_from_history().is_some_and(|removed| removed.contains(note_id)) {
            return;
        }
        let account = self.user.as_ref().map(|u| u.id.clone()).unwrap_or_default();
        self.keep_preference(
            |p| {
                if let Some(removed) = p.removed_from_history.get_mut(&account) {
                    removed.remove(note_id);
                }
            },
            cx,
        );
    }

    /// What stands in for the history's rows, if there are none.
    pub(super) fn render_no_history(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let message = |title: &'static str, about: Option<String>, cx: &gpui::App| {
            let colors = cx.colors().clone();
            let title = div()
                .text_size(cx.theme().base())
                .line_height(relative(1.5))
                .font_weight(FontWeight::BOLD)
                .text_color(colors.text_emphasize)
                .child(title);
            let about = about.map(|about| {
                div().line_height(px(20.)).text_color(colors.text_subtle).child(SharedString::from(about))
            });
            let text = div().flex().flex_col().gap(px(10.)).max_w(px(288.)).text_center();
            div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .pl(px(32.))
                .pr(px(32.) + scrollbar::gutter(cx))
                .child(text.child(title).children(about))
                .into_any_element()
        };
        match &self.history()?.notes {
            None => Some(self.render_loading(cx)),
            Some(Err(error)) => Some(message("Could not load history", Some(error.clone()), cx)),
            Some(Ok(_)) if self.rows().is_empty() => Some(message("No matching recent notes", None, cx)),
            Some(Ok(_)) => None,
        }
    }

    /// The row over a panel's list: back to the notes, its title and `trailing`.
    pub(super) fn render_panel_header(
        &self,
        title: &'static str,
        trailing: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let back = ui::icon_button("leave-panel", Icon::ChevronLeft, 24., 14, true, cx)
            .tooltip(ui::tooltip("Back to notes", None))
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_panel(cx);
                window.focus(&this.focus_handle, cx);
            }));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .pt(px(4.))
            .mb(px(8.))
            .px(px(8.))
            .text_color(cx.colors().text_subtle)
            .child(back)
            .child(div().flex_1().min_w_0().truncate().child(title))
            .child(trailing)
            .into_any_element()
    }

    /// The rows that open the history and the trash of a HackMD workspace.
    pub(super) fn render_panel_rows(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Workspace::Hackmd { team, .. } = &self.workspace else { return None };
        if self.account.is_none() || (self.sidebar.panel.is_none() && self.lists_results(cx)) {
            return None;
        }
        let colors = cx.colors().clone();
        let trash = if team.is_some() { "Team Trash" } else { "My Trash" };
        let open = match &self.sidebar.panel {
            Some(Panel::History(_)) => Some("go-history"),
            Some(Panel::Trash(_)) => Some("show-trash"),
            None => None,
        };
        let row = |command: &'static str, icon, label: &'static str, cx: &mut Context<Self>| {
            let (colors, selected) = (colors.clone(), open == Some(command));
            let (text, focus) = (colors.text_default, colors.text_emphasize);
            let ring = ui::inner_focus_ring(cx);
            div()
                .id(command)
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(32.))
                .px(px(8.))
                .rounded(px(Theme::RADIUS_SMALL))
                .text_color(if selected { text } else { colors.text_subtle })
                .when(selected, |d| d.bg(colors.background_selected_solid))
                .when(!selected, |d| d.hover(|d| d.bg(colors.background_hover).text_color(text)))
                .tab_index(0)
                .focus(|d| d.bg(colors.background_primary_subtler).text_color(focus))
                .focus_visible(|d| d.shadow(ring))
                .child(ui::icon(icon, 14, colors.icon_subtle))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| this.open_panel_for(command, window, cx)))
        };
        let rows = div()
            .flex()
            .flex_none()
            .flex_col()
            .mx(px(8.))
            .pt(px(4.))
            .child(row("go-history", Icon::History, "History", cx))
            .child(row("show-trash", Icon::Trash2, trash, cx));
        Some(rows.into_any_element())
    }

    pub(super) fn open_panel_for(&mut self, command: &str, _: &mut Window, cx: &mut Context<Self>) {
        let panel = match command {
            "go-history" => Panel::History(History::default()),
            _ => Panel::Trash(TrashList::default()),
        };
        self.open_panel(panel, cx);
    }
}
