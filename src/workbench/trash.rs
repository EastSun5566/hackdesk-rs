//! The deleted notes of a HackMD workspace, in the sidebar: choosing some and restoring them.
//!
//! A click selects one note; Shift selects up to it, and ⌘ or Ctrl adds it or takes it out. HackMD
//! says for each note whether it was restored; the ones that were not stay, with the reason.

use super::hackmd_notes::why_not_restored;
use super::history::Panel;
use super::sidebar::{cursor_ring, date, list_fades, tree_button};
use super::{ToastKind, Workbench};
use crate::assets::Icon;
use crate::hackmd::{RestoreFailure, Restored, TEAM_TRASH_FORBIDDEN, TrashedNote};
use crate::menu::Entry;
use crate::scrollbar;
use crate::theme::{ActiveTheme, Theme};
use crate::ui::{self, ButtonKind};
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, MouseButton, MouseDownEvent, SharedString, Task, Window,
    div, prelude::*, px,
};
use hackdesk_workspace::Note;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

/// The most notes one request restores.
const BATCH: usize = 100;

#[derive(Default)]
pub(super) struct TrashList {
    /// Once read: the notes, or why they could not be read.
    notes: Option<Result<Vec<TrashedNote>, String>>,
    selected: HashSet<String>,
    /// Why notes were not restored.
    failures: HashMap<String, RestoreFailure>,
    /// The note selected last without Shift.
    anchor: Option<usize>,
    _reading: Option<Task<()>>,
    restoring: Option<Task<()>>,
}

impl TrashList {
    fn notes(&self) -> &[TrashedNote] {
        self.notes.as_ref().and_then(|n| n.as_ref().ok()).map_or(&[], Vec::as_slice)
    }

    /// The selected notes that are still there, in the order shown.
    fn chosen(&self) -> Vec<String> {
        let ids = self.notes().iter().map(|n| &n.id);
        ids.filter(|id| self.selected.contains(*id)).cloned().collect()
    }

    /// Selects the note at `index`: up to it from the last one, or with the others.
    fn select(&mut self, index: usize, up_to: bool, with_others: bool) {
        let Some(id) = self.notes().get(index).map(|n| n.id.clone()) else { return };
        if let Some(anchor) = self.anchor.filter(|_| up_to) {
            let (from, to) = (anchor.min(index), anchor.max(index));
            let ids: Vec<_> = self.notes()[from..=to].iter().map(|n| n.id.clone()).collect();
            return self.selected.extend(ids);
        }
        self.anchor = Some(index);
        if !with_others {
            self.selected = HashSet::from([id]);
        } else if !self.selected.remove(&id) {
            self.selected.insert(id);
        }
    }

    /// Takes HackMD's answer for each note, and returns how many were restored.
    fn restored(&mut self, results: &BTreeMap<String, Restored>) -> usize {
        for (id, result) in results {
            self.failures.remove(id);
            match result {
                Restored::Success => drop(self.selected.remove(id)),
                Restored::Failure(reason) => drop(self.failures.insert(id.clone(), *reason)),
            }
        }
        let back = |id: &String| results.get(id) == Some(&Restored::Success);
        if let Some(Ok(notes)) = &mut self.notes {
            notes.retain(|n| !back(&n.id));
        }
        results.values().filter(|r| **r == Restored::Success).count()
    }
}

fn title(note: &TrashedNote) -> &str {
    super::documents::shown_title(&note.title)
}

impl Workbench {
    fn trash_list(&self) -> Option<&TrashList> {
        match &self.sidebar.panel {
            Some(Panel::Trash(trash)) => Some(trash),
            _ => None,
        }
    }

    fn trash_list_mut(&mut self) -> Option<&mut TrashList> {
        match &mut self.sidebar.panel {
            Some(Panel::Trash(trash)) => Some(trash),
            _ => None,
        }
    }

    /// The titles of the deleted notes shown, and which are selected.
    pub fn trashed(&self) -> Vec<(&str, bool)> {
        let Some(trash) = self.trash_list() else { return Vec::new() };
        trash.notes().iter().map(|n| (title(n), trash.selected.contains(&n.id))).collect()
    }

    pub(super) fn trashed_note(&self, id: &str) -> Option<&TrashedNote> {
        self.trash_list()?.notes().iter().find(|n| n.id == id)
    }

    pub(super) fn read_trash(&mut self, cx: &mut Context<Self>) {
        let Some((service, team)) = self.hackmd_place() else { return };
        let reading = cx.spawn(async move |this, cx| {
            let read = service.trash(team.as_deref()).await;
            this.update(cx, |this, cx| {
                let Some(trash) = this.trash_list_mut() else { return };
                trash.notes = Some(read.map_err(|e| e.to_string()));
                cx.notify();
            })
            .ok();
        });
        if let Some(trash) = self.trash_list_mut() {
            trash._reading = Some(reading);
        }
    }

    fn restore(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let Some((service, team)) = self.hackmd_place() else { return };
        let Some(trash) = self.trash_list_mut().filter(|t| t.restoring.is_none() && !ids.is_empty()) else {
            return;
        };
        let titles = trash.notes().iter().filter(|n| ids.contains(&n.id));
        let first = titles.map(|n| title(n).to_owned()).next().unwrap_or_default();
        trash.restoring = Some(cx.spawn(async move |this, cx| {
            let mut results = Ok(BTreeMap::new());
            for (at, batch) in ids.chunks(BATCH).enumerate() {
                let Ok(all) = &mut results else { break };
                match service.restore_notes(batch).await {
                    Ok(some) => all.extend(some),
                    Err(error) if at == 0 => results = Err(error),
                    // The batches before went through, so only the rest failed.
                    Err(_) => {
                        let rest = ids[at * BATCH..].iter().cloned();
                        all.extend(rest.map(|id| (id, Restored::Failure(RestoreFailure::Unknown))));
                        break;
                    }
                }
            }
            this.update(cx, |this, cx| {
                let trash = this.trash_list_mut();
                let restored = match (&results, trash) {
                    (Ok(results), Some(trash)) => {
                        trash.restoring = None;
                        trash.restored(results)
                    }
                    (Ok(results), None) => results.values().filter(|r| **r == Restored::Success).count(),
                    (Err(error), trash) => {
                        if let Some(trash) = trash {
                            trash.restoring = None;
                        }
                        return this.error(error.to_string(), cx);
                    }
                };
                this.say_restored(restored, &ids, first, team, cx);
                if restored > 0 {
                    this.load_notes(cx);
                }
            })
            .ok();
        }));
        cx.notify();
    }

    fn say_restored(
        &mut self,
        restored: usize,
        ids: &[String],
        title: String,
        team: Option<String>,
        cx: &mut Context<Self>,
    ) {
        match (ids, restored) {
            ([id], 1) => {
                let note =
                    Note::new(hackdesk_workspace::Identity::new("hackmd", team.as_deref(), id), &title);
                let open = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    this.close_panel(cx);
                    this.desk.tabs.open_note(&note, None);
                    this.settle(cx);
                    this.focus_content(window, cx);
                };
                let time = Duration::from_millis(3500);
                self.notice_with(format!("Restored “{title}”."), "Open", open, time, cx);
            }
            ([_], _) => self.error(format!("Could not restore “{title}”."), cx),
            (_, 0) => self.error("Could not restore the selected notes.", cx),
            (ids, n) if n == ids.len() => {
                self.notice(ToastKind::Success, format!("Restored {n} notes."), cx);
            }
            (ids, n) => {
                self.notice(ToastKind::Info, format!("Restored {n} of {} notes.", ids.len()), cx);
            }
        }
    }

    fn open_trash_menu(
        &mut self,
        id: &str,
        at: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = id.to_owned();
        let restore =
            Self::item(cx, Icon::RotateCcw, "Restore", move |this, _, cx| this.restore(vec![id.clone()], cx));
        self.open_menu(super::MenuPlace::At(at), vec![Entry::from(restore)], window, cx);
    }

    pub(super) fn render_trash(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let trash = self.trash_list()?;
        let count = trash.notes.as_ref().and_then(|n| n.as_ref().ok()).map(Vec::len);
        let count = count.map(|count| {
            div()
                .flex_none()
                .font_features(ui::even_digits())
                .text_size(cx.theme().xs())
                .child(count.to_string())
        });
        let header = self.render_panel_header("Trash", div().children(count).into_any_element(), cx);
        let list = match &trash.notes {
            None => {
                let spinner = ui::spinner("loading-trash", 16, cx.colors().text_subtle);
                self.trash_message(cx).child(spinner).child("Loading trash…").into_any_element()
            }
            Some(Err(error)) if error == TEAM_TRASH_FORBIDDEN => {
                self.trash_message(cx).child(TEAM_TRASH_FORBIDDEN).into_any_element()
            }
            Some(Err(error)) => {
                let retry = ui::button("retry-trash", "Retry", ButtonKind::Default, cx).on_click(
                    cx.listener(|this, _, _, cx| this.open_panel(Panel::Trash(TrashList::default()), cx)),
                );
                let text = SharedString::from(format!("Could not load the trash. {error}"));
                self.trash_message(cx).child(text).child(retry).into_any_element()
            }
            Some(Ok(notes)) if notes.is_empty() => {
                self.trash_message(cx).child("Trash is empty").into_any_element()
            }
            Some(Ok(notes)) => {
                let rows: Vec<_> = notes
                    .iter()
                    .enumerate()
                    .map(|(i, note)| self.trash_row(i, note, trash, window, cx))
                    .collect();
                self.render_trash_list(rows, trash, cx)
            }
        };
        let trash = div().id("trash").track_focus(&self.focus_handle);
        Some(trash.flex().flex_col().flex_1().min_h_0().child(header).child(list).into_any_element())
    }

    fn trash_message(&self, cx: &gpui::App) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.))
            .pl(px(24.))
            .pr(px(24.) + scrollbar::gutter(cx))
            .py(px(48.))
            .text_center()
            .text_color(cx.colors().text_subtle)
    }

    fn render_trash_list(
        &self,
        rows: Vec<AnyElement>,
        trash: &TrashList,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.colors().clone();
        let handle = &self.sidebar.results_scroll;
        let list = div()
            .id("trash-rows")
            .track_scroll(handle)
            .flex()
            .flex_col()
            .gap(px(2.))
            .max_h_full()
            .overflow_y_scroll()
            .pl(px(8.))
            .pr(px(8.) + scrollbar::gutter(cx))
            .children(rows);
        let chosen = trash.chosen();
        let busy = trash.restoring.is_some();
        let bar = (chosen.len() >= 2).then(|| {
            let action = |id: &'static str, label: &'static str| {
                let emphasized = colors.text_emphasize;
                div()
                    .id(id)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.text_default)
                    .hover(move |d| d.text_color(emphasized))
                    .tab_index(0)
                    .focus_visible(ui::ringed(cx))
                    .child(label)
            };
            let count = SharedString::from(format!("{} selected", chosen.len()));
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .ml(px(8.))
                .mr(px(8.) + scrollbar::gutter(cx))
                .px(px(12.))
                .py(px(6.))
                .border_t_1()
                .border_color(colors.border_subtle)
                .text_size(cx.theme().xs())
                .line_height(px(16.))
                .text_color(colors.text_subtle)
                .child(div().font_features(ui::even_digits()).child(count))
                .child("·")
                .child(action("restore-chosen", "Restore").when(!busy, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| this.restore(chosen.clone(), cx)))
                }))
                .child("·")
                .child(action("clear-chosen", "Clear").on_click(cx.listener(|this, _, _, cx| {
                    if let Some(trash) = this.trash_list_mut() {
                        trash.selected.clear();
                    }
                    cx.notify();
                })))
        });
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(div().relative().min_h_0().child(list).child(list_fades(handle, cx)))
            .children(bar)
            .child(crate::scrollbar::scrollbar("trash-scrollbar", handle))
            .into_any_element()
    }

    fn trash_row(
        &self,
        index: usize,
        note: &TrashedNote,
        trash: &TrashList,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.colors().clone();
        let selected = trash.selected.contains(&note.id);
        let busy = trash.restoring.is_some();
        let group: SharedString = format!("trash-row-{index}").into();
        let (id, menu, hovered) = (note.id.clone(), note.id.clone(), note.id.clone());
        let restore = tree_button(("restore", index), Icon::RotateCcw, 24., cx)
            .invisible()
            .group_hover(group.clone(), |d| d.visible())
            .hover(|d| d.bg(colors.element_bg_hover))
            .tooltip(ui::tooltip("Restore", None))
            .when(!busy, |d| {
                d.on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.restore(vec![id.clone()], cx);
                }))
            });
        let failure = trash.failures.get(&note.id).map(|failure| {
            div()
                .text_size(cx.theme().xs())
                .line_height(px(16.))
                .text_color(colors.destructive_default)
                .child(why_not_restored(*failure))
        });
        let title = SharedString::from(title(note).to_owned());
        let label = div().flex_1().min_w_0().child(div().truncate().child(title)).children(failure);
        let (text, emphasized) = (colors.text_default, colors.text_emphasize);
        // By note, so the row that moves up after a restore does not get the keyboard.
        let key = SharedString::from(format!("trash-row-{}", note.id));
        let focus = window.use_keyed_state(key, cx, |_, cx| cx.focus_handle().tab_stop(true));
        let focus = focus.read(cx).clone();
        let ring = focus.is_focused(window) && window.last_input_was_keyboard();
        div()
            .id(("trash-row", index))
            .group(group)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .min_h(px(32.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(Theme::RADIUS_SMALL))
            .text_color(if selected { text } else { colors.text_subtle })
            .when(selected, |d| d.bg(colors.background_selected_solid))
            .when(!selected, |d| d.hover(|d| d.bg(colors.background_hover).text_color(text)))
            .track_focus(&focus)
            .focus(|d| d.bg(colors.background_primary_subtler).text_color(emphasized))
            .child(ui::icon(Icon::FileText, 14, colors.icon_subtle))
            .child(label)
            .child(date(note.deleted_at_millis, cx))
            .child(restore)
            .children(ring.then(|| cursor_ring(cx)))
            .children(self.row_card(&note.id, cx))
            .on_hover(cx.listener(move |this, over, _, cx| this.row_hovered(&hovered, *over, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_trash_menu(&menu, event.position, window, cx)
                }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                let keys = event.modifiers();
                this.sidebar.card = None;
                if let Some(trash) = this.trash_list_mut() {
                    trash.select(index, keys.shift, keys.platform || keys.control);
                }
                cx.notify();
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(ids: &[&str]) -> TrashList {
        let note = |id: &&str| TrashedNote { id: id.to_string(), ..Default::default() };
        TrashList { notes: Some(Ok(ids.iter().map(note).collect())), ..Default::default() }
    }

    #[test]
    fn shift_selects_up_to_a_note_and_the_other_key_adds_one() {
        let mut trash = list(&["a", "b", "c", "d"]);
        trash.select(1, false, false);
        trash.select(3, true, false);
        assert_eq!(trash.chosen(), ["b", "c", "d"]);
        trash.select(2, false, true);
        assert_eq!(trash.chosen(), ["b", "d"]);
        trash.select(0, true, false);
        assert_eq!(trash.chosen(), ["a", "b", "c", "d"], "from the last one, c");
        trash.select(0, false, false);
        assert_eq!(trash.chosen(), ["a"]);
    }

    #[test]
    fn notes_that_were_not_restored_stay_with_the_reason() {
        let mut trash = list(&["a", "b"]);
        trash.select(0, false, false);
        trash.select(1, true, false);
        let failed = Restored::Failure(RestoreFailure::NotFound);
        let results = BTreeMap::from([("a".to_owned(), Restored::Success), ("b".to_owned(), failed)]);
        assert_eq!(trash.restored(&results), 1);
        assert_eq!(trash.chosen(), ["b"]);
        assert_eq!(trash.failures["b"], RestoreFailure::NotFound);
    }
}
