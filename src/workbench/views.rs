//! A note's other views in its tab, in place of the editor: the Outline and the slides.
//!
//! A tab says which view it shows (`Tab::view`) and keeps what that view wants to find again
//! (`Tab::view_states`). [`Workbench::settle`] makes the views of the tabs shown.

use super::Workbench;
use super::documents::Desk;
use crate::assets::Icon;
use crate::editor::Editor;
use crate::outline::{Outline, OutlineEvent};
use crate::search::front_matter::has_slide_type;
use crate::slides::{Place, Slides, SlidesEvent};
use crate::theme::{ActiveTheme, Theme};
use crate::tree::NoteKind;
use crate::ui;
use gpui::{
    AnyElement, Context, Entity, FocusHandle, Focusable, Subscription, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, prelude::*, px,
};
use hackdesk_workspace::{PaneId, Tab, TabId};

/// The Outline's id: of the view, of the command that shows it, and of its state in a tab.
pub const OUTLINE: &str = "hackdesk.outline.view";

/// The same for the slides.
pub const SLIDES: &str = "hackdesk.slides.view";

#[derive(Clone)]
pub enum View {
    Outline(Entity<Outline>),
    Slides(Entity<Slides>),
}

impl View {
    fn id(&self) -> &'static str {
        match self {
            View::Outline(_) => OUTLINE,
            View::Slides(_) => SLIDES,
        }
    }
}

pub(super) struct OpenView {
    view: View,
    editor: Entity<Editor>,
    _events: Vec<Subscription>,
}

impl Desk {
    /// The view a tab shows in place of its editor.
    pub fn view(&self, tab: &Tab) -> Option<&View> {
        self.views.get(&tab.id).map(|v| &v.view)
    }

    pub fn outline(&self, tab: &Tab) -> Option<&Entity<Outline>> {
        match self.view(tab)? {
            View::Outline(outline) => Some(outline),
            View::Slides(_) => None,
        }
    }

    pub fn slides(&self, tab: &Tab) -> Option<&Entity<Slides>> {
        match self.view(tab)? {
            View::Slides(slides) => Some(slides),
            View::Outline(_) => None,
        }
    }
}

impl Workbench {
    /// Makes the view of a tab that shows one, once its editor is there, and drops views no longer shown.
    pub(super) fn settle_views(&mut self, shown: &[Tab], cx: &mut Context<Self>) {
        let tabs = &self.desk.tabs;
        self.desk.views.retain(|id, open| {
            let kept = tabs.tab(*id).is_some_and(|t| t.view.as_deref() == Some(open.view.id()));
            // A web page would stay above whatever the pane shows instead.
            kept && (!matches!(open.view, View::Slides(_)) || shown.iter().any(|t| t.id == *id))
        });
        for tab in shown {
            let Some(view) = tab.view.as_deref() else { continue };
            let Some(editor) = self.desk.editor(tab).cloned() else { continue };
            // Reading a note again gives it another editor.
            if self.desk.views.get(&tab.id).is_some_and(|v| v.editor == editor) {
                continue;
            }
            let (id, state) = (tab.id, tab.view_states.get(view));
            let (view, events) = match view {
                OUTLINE => {
                    let outline = cx.new(|cx| Outline::new(editor.clone(), state, cx));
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
                    (View::Outline(outline), vec![events])
                }
                SLIDES => {
                    let place = state.and_then(|s| serde_json::from_value(s.clone()).ok());
                    let text = editor.read(cx).doc.text.clone();
                    let slides = cx.new(|cx| Slides::new(text, place.unwrap_or_default(), false, cx));
                    let moved = cx.subscribe(&slides, move |this, slides, SlidesEvent::Moved, cx| {
                        let Ok(state) = serde_json::to_value(slides.read(cx).place()) else { return };
                        this.desk.tabs.set_view_state(id, SLIDES, state);
                        this.keep_soon(cx);
                    });
                    let shown = slides.clone();
                    let typed = cx.observe(&editor, move |_, editor, cx| {
                        shown.update(cx, |slides, cx| slides.set_text(&editor.read(cx).doc.text));
                    });
                    (View::Slides(slides), vec![moved, typed])
                }
                _ => continue,
            };
            self.desk.views.insert(id, OpenView { view, editor, _events: events });
        }
    }

    /// Hides the slides while something of the app's is drawn over them, for a web page lies above
    /// everything else, and leaves room for the note's details.
    pub(super) fn uncover_slides(&mut self, cx: &mut Context<Self>) {
        let covered = self.menu.is_some()
            || self.switcher.is_some()
            || self.leader.is_some()
            || self.palette.is_some()
            || self.settings_dialog.is_some()
            || self.shortcuts_dialog.is_some()
            || self.dialog.is_some()
            || self.note_dialog.is_some()
            || cx.has_active_drag();
        let active = Some(self.desk.tabs.active_pane().id);
        for pane in self.desk.tabs.panes() {
            let Some(tab) = pane.active.and_then(|id| self.desk.tabs.tab(id)) else { continue };
            let Some(slides) = self.desk.slides(tab).cloned() else { continue };
            let alone = self.desk.tabs.zoomed().or(active.filter(|_| self.hack_mode));
            let zoomed_away = alone.is_some_and(|alone| alone != pane.id);
            let inset = if self.details.contains_key(&pane.id) { super::details::SPACE } else { 0. };
            slides.update(cx, |slides, cx| slides.set_covered(covered || zoomed_away, px(inset), cx));
        }
    }

    /// Presents the active note as slides in a window of its own, over this one. Presenting again
    /// shows the new slides there.
    pub(super) fn present_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.desk.tabs.active_tab() else { return };
        let Some(text) = self.desk.editor(tab).map(|e| e.read(cx).doc.text.clone()) else { return };
        let title = tab.title.clone();
        if let Some(open) = self.presentation {
            let again = open.update(cx, |slides, window, cx| {
                window.set_window_title(&title);
                slides.restart(text.clone(), cx);
                window.activate_window();
            });
            if again.is_ok() {
                return;
            }
        }
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(window.window_bounds().get_bounds())),
            titlebar: Some(TitlebarOptions { title: Some(title.into()), ..Default::default() }),
            ..Default::default()
        };
        let opened = cx.open_window(options, |window, cx| {
            let slides = cx.new(|cx| Slides::new(text, Place::default(), true, cx));
            window.focus(&slides.focus_handle(cx), cx);
            slides
        });
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            this.update(cx, |this, cx| match opened {
                Ok(window) => this.presentation = Some(window),
                Err(error) => this.error(format!("Could not present this note: {error}"), cx),
            })
        })
        .detach_and_log_err(cx);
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
        match self.desk.view(tab) {
            Some(View::Outline(outline)) => Some(outline.focus_handle(cx)),
            Some(View::Slides(slides)) => Some(slides.focus_handle(cx)),
            None => self.desk.editor(tab).map(|e| e.focus_handle(cx)),
        }
    }

    /// The buttons in a note's header that show it in its views, and the one that presents slides.
    /// Slides are only for notes that say they are, though the command shows any note as slides;
    /// then the button leads back.
    pub(super) fn render_view_buttons(
        &self,
        pane: PaneId,
        tab: &Tab,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let is_slides = tab.note().is_some_and(|n| self.tree.kind(&n.id) == NoteKind::Slides)
            || self.desk.editor(tab).is_some_and(|e| has_slide_type(&e.read(cx).doc.text));
        let mut buttons = vec![self.render_view_button(OUTLINE, "Outline", Icon::ListTree, pane, tab, cx)];
        if is_slides || tab.view.as_deref() == Some(SLIDES) {
            buttons.push(self.render_view_button(
                SLIDES,
                "Slides",
                Icon::GalleryHorizontalEnd,
                pane,
                tab,
                cx,
            ));
        }
        if is_slides {
            let id = tab.id;
            let present = ui::icon_button(("present", id.0 as usize), Icon::Presentation, 32., 16, true, cx)
                .tooltip(ui::tooltip("Present", self.keys("present-note", cx).map(Into::into)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(pane) = this.desk.tabs.pane_of(id).map(|p| p.id) {
                        this.desk.tabs.focus_pane(pane);
                    }
                    this.settle(cx);
                    this.present_note(window, cx);
                }));
            let present =
                self.reachable(present, format!("note:{}:present", pane.0), Some("present-note"), cx);
            buttons.push(present.into_any_element());
        }
        buttons
    }

    fn render_view_button(
        &self,
        view: &'static str,
        title: &str,
        icon: Icon,
        pane: PaneId,
        tab: &Tab,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.colors().clone();
        let id = tab.id;
        let pressed = tab.view.as_deref() == Some(view);
        let ink = if pressed { colors.text_default } else { colors.text_subtle };
        let tip = if pressed { "Show Editor".to_owned() } else { format!("Show {title}") };
        let button = div()
            .id((gpui::ElementId::from(view), id.0.to_string()))
            .flex()
            .size(px(32.))
            .items_center()
            .justify_center()
            .rounded(px(Theme::RADIUS_SMALL))
            .when(pressed, |d| d.bg(colors.background_selected))
            .when(!pressed, |d| d.hover(|d| d.bg(colors.element_bg_hover)))
            .child(ui::icon(icon, 16, ink))
            .tooltip(ui::tooltip(tip, self.keys(view, cx).map(Into::into)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.show_view(id, (!pressed).then_some(view), window, cx);
            }));
        self.reachable(button, format!("note:{}:{view}", pane.0), Some(view), cx).into_any_element()
    }
}
