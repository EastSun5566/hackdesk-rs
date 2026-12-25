//! A note's other views in its tab, in place of the editor. The Outline is the only one so far.
//!
//! A tab says which view it shows (`Tab::view`) and keeps what that view wants to find again
//! (`Tab::view_states`). [`Workbench::settle`] makes the views of the tabs shown.

use super::Workbench;
use super::documents::Desk;
use crate::assets::Icon;
use crate::editor::Editor;
use crate::outline::{Outline, OutlineEvent};
use crate::theme::{ActiveTheme, Theme};
use crate::ui;
use gpui::{Context, Entity, FocusHandle, Focusable, IntoElement, Subscription, Window, div, prelude::*, px};
use hackdesk_workspace::{Tab, TabId};

/// The Outline's id: of the view, of the command that shows it, and of its state in a tab.
pub const OUTLINE: &str = "hackdesk.outline.view";

pub(super) struct OpenView {
    outline: Entity<Outline>,
    editor: Entity<Editor>,
    _events: Subscription,
}

impl Desk {
    /// The view a tab shows in place of its editor.
    pub fn outline(&self, tab: &Tab) -> Option<&Entity<Outline>> {
        self.views.get(&tab.id).map(|v| &v.outline)
    }
}

impl Workbench {
    /// Makes the view of a tab that shows one, once its editor is there, and drops views no longer shown.
    pub(super) fn settle_views(&mut self, shown: &[Tab], cx: &mut Context<Self>) {
        let tabs = &self.desk.tabs;
        self.desk.views.retain(|id, _| tabs.tab(*id).is_some_and(|t| t.view.as_deref() == Some(OUTLINE)));
        for tab in shown.iter().filter(|t| t.view.as_deref() == Some(OUTLINE)) {
            let Some(editor) = self.desk.editor(tab).cloned() else { continue };
            // Reading a note again gives it another editor.
            if self.desk.views.get(&tab.id).is_some_and(|v| v.editor == editor) {
                continue;
            }
            let id = tab.id;
            let outline = cx.new(|cx| Outline::new(editor.clone(), tab.view_states.get(OUTLINE), cx));
            let events = cx.subscribe(&outline, move |this, outline, event, cx| match event {
                OutlineEvent::ShowText(offset) => {
                    this.wanted_text = Some((id, *offset));
                    cx.notify();
                }
                OutlineEvent::Kept => {
                    let state = outline.read(cx).state();
                    this.desk.tabs.set_view_state(id, OUTLINE, state);
                    this.keep_soon(cx);
                }
            });
            self.desk.views.insert(id, OpenView { outline, editor, _events: events });
        }
    }

    /// Shows the active tab's note in a view, or in the editor again if it shows that view.
    pub(super) fn toggle_view(&mut self, view: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.desk.tabs.active_tab() else { return };
        let shows = tab.view.as_deref() == Some(view);
        let id = tab.id;
        self.show_view(id, (!shows).then_some(view), window, cx);
    }

    fn show_view(&mut self, tab: TabId, view: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.desk.tabs.show_view(tab, view);
        self.settle(cx);
        self.focus_content(window, cx);
    }

    /// Goes back to the editor for what only the editor can do.
    pub(super) fn leave_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.desk.tabs.active_tab().filter(|t| t.view.is_some()) {
            self.show_view(tab.id, None, window, cx);
        }
    }

    /// Shows a place that a view asked for: in the note's editor in another pane, or else in the view's
    /// own tab, which then has the keyboard.
    pub(super) fn show_wanted_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, offset)) = self.wanted_text.take() else { return };
        let Some(tab) = self.desk.tabs.tab(id).cloned() else { return };
        let panes = self.desk.tabs.panes();
        let beside = panes
            .iter()
            .filter_map(|pane| self.desk.tabs.tab(pane.active?))
            .find(|t| t.id != id && t.view.is_none() && t.draft_key() == tab.draft_key())
            .and_then(|t| self.desk.editor(t).cloned());
        if let Some(editor) = beside {
            editor.update(cx, |editor, cx| editor.show(offset, window, cx));
        } else if let Some(editor) = self.desk.editor(&tab).cloned() {
            self.show_view(id, None, window, cx);
            editor.update(cx, |editor, cx| editor.show(offset, window, cx));
        }
    }

    /// What has the keyboard in the active note: its view or its editor.
    pub(super) fn content_focus(&self, cx: &gpui::App) -> Option<FocusHandle> {
        let tab = self.desk.tabs.active_tab()?;
        match self.desk.outline(tab) {
            Some(outline) => Some(outline.focus_handle(cx)),
            None => self.desk.editor(tab).map(|e| e.focus_handle(cx)),
        }
    }

    /// The button in a note's header that shows its outline.
    pub(super) fn render_outline_button(
        &self,
        tab: &Tab,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let id = tab.id;
        let pressed = tab.view.as_deref() == Some(OUTLINE);
        let ink = if pressed { colors.text_default } else { colors.text_subtle };
        let tip = if pressed { "Show Editor" } else { "Show Outline" };
        div()
            .id(("show-outline", id.0 as usize))
            .flex()
            .size(px(32.))
            .items_center()
            .justify_center()
            .rounded(px(Theme::RADIUS_SMALL))
            .when(pressed, |d| d.bg(colors.background_selected))
            .when(!pressed, |d| d.hover(|d| d.bg(colors.element_bg_hover)))
            .child(ui::icon(Icon::ListTree, 16, ink))
            .tooltip(ui::tooltip(tip, self.keys(OUTLINE, cx).map(Into::into)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.show_view(id, (!pressed).then_some(OUTLINE), window, cx);
            }))
    }
}
