//! A small modal dialog: a title, what it is about, an optional text box, and Cancel beside one
//! action button. The workbench uses it to name things and to ask before it removes something.
//!
//! Escape cancels and Tab goes through the controls. A dialog that asks for text starts in its text
//! box, where Enter runs the action. One that only asks starts on Cancel, so Enter alone removes
//! nothing. The dialog only reports the choice ([`DialogEvent`]); the workbench does the work.

use crate::assets::Icon;
use crate::folder_details::FolderDetails;
use crate::settings_dialog::field;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{ActiveTheme, Theme};
use crate::ui::{self, ButtonKind};
use gpui::{
    App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, KeyBinding,
    Render, SharedString, Stateful, Subscription, Window, actions, div, prelude::*, px,
};

actions!(dialog, [Confirm, CloseDialog, NextControl, PreviousControl]);

/// The key bindings of every dialog, which has the key context `Dialog`.
pub fn bind_keys(cx: &mut App) {
    let context = Some("Dialog");
    cx.bind_keys([
        KeyBinding::new("enter", Confirm, Some("Dialog > (TextField && !multiline)")),
        KeyBinding::new("escape", CloseDialog, context),
        KeyBinding::new("tab", NextControl, context),
        KeyBinding::new("shift-tab", PreviousControl, context),
    ]);
}

/// Tab goes around the controls of `panel`, whose focus handle is `focus`, and not to those behind it.
pub fn tab_inside(panel: Stateful<Div>, focus: &FocusHandle) -> Stateful<Div> {
    let step = |focus: FocusHandle, step: fn(&mut Window, &mut App)| {
        move |window: &mut Window, cx: &mut App| {
            let mut first = None;
            loop {
                step(window, cx);
                let now = window.focused(cx);
                let inside = focus.contains_focused(window, cx) && !focus.is_focused(window);
                // Once around the window, there is nothing to go to.
                if inside || now.is_none() || now == first {
                    break;
                }
                first = first.or(now);
            }
        }
    };
    let next = step(focus.clone(), |window, cx| window.focus_next(cx));
    let previous = step(focus.clone(), |window, cx| window.focus_prev(cx));
    panel
        .on_action(move |_: &NextControl, window, cx| next(window, cx))
        .on_action(move |_: &PreviousControl, window, cx| previous(window, cx))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogEvent {
    /// The action was chosen, with the text box's text (empty without one).
    Confirmed(String),
    /// The other action was chosen.
    Alternative,
    Cancelled,
}

/// A text box with its label.
struct Prompt {
    label: SharedString,
    field: Entity<TextField>,
    _changes: Subscription,
}

pub struct Dialog {
    focus_handle: FocusHandle,
    cancel_focus: FocusHandle,
    title: SharedString,
    description: Option<SharedString>,
    /// The note the dialog is about: its name, and where it is.
    about: Option<(SharedString, SharedString)>,
    /// Where something new goes.
    location: Option<SharedString>,
    prompt: Option<Prompt>,
    /// More about a folder, under its name.
    details: Option<Entity<FolderDetails>>,
    action: SharedString,
    /// Another action, before the main one.
    alternative: Option<SharedString>,
    /// The action loses nothing, so its button is not red.
    harmless: bool,
    icon: Option<Icon>,
    cancel: SharedString,
    width: f32,
    /// The space between its boxes.
    gap: f32,
}

impl EventEmitter<DialogEvent> for Dialog {}

impl Dialog {
    /// A dialog that asks for text, starting from `text`.
    pub fn prompt(
        title: impl Into<SharedString>,
        label: impl Into<SharedString>,
        text: &str,
        action: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| TextField::new(text, "", cx).form_field());
        let _changes = cx.subscribe(&field, |_, _, TextFieldEvent::Changed, cx| cx.notify());
        let prompt = Prompt { label: label.into(), field, _changes };
        Self { prompt: Some(prompt), ..Self::new(title, action, cx) }
    }

    /// A dialog that asks before an action that loses something.
    pub fn confirm(
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
        action: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new(title, action, cx).description(description)
    }

    fn new(title: impl Into<SharedString>, action: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            cancel_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            title: title.into(),
            description: None,
            about: None,
            location: None,
            prompt: None,
            details: None,
            action: action.into(),
            alternative: None,
            harmless: false,
            icon: None,
            cancel: "Cancel".into(),
            width: 400.,
            gap: 20.,
        }
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Selects the text it starts from, to type another over it.
    pub fn selected(self, cx: &mut Context<Self>) -> Self {
        if let Some(prompt) = &self.prompt {
            prompt.field.update(cx, |field, cx| field.select_all(cx));
        }
        self
    }

    /// Shows the note the dialog is about, and where it is.
    pub fn about(mut self, name: impl Into<SharedString>, place: impl Into<SharedString>) -> Self {
        self.about = Some((name.into(), place.into()));
        self
    }

    /// Shows where something new goes.
    pub fn location(mut self, location: impl Into<SharedString>) -> Self {
        self.location = Some(location.into());
        self
    }

    pub fn placeholder(self, placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        if let Some(prompt) = &self.prompt {
            prompt.field.update(cx, |field, _| field.set_placeholder(placeholder));
        }
        self
    }

    /// Shows a folder's description, icon and colour to fill in.
    pub fn details(mut self, details: Entity<FolderDetails>) -> Self {
        self.details = Some(details);
        self
    }

    /// The action button's icon.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Names the button that changes nothing, such as "Keep Editing".
    pub fn cancel_label(mut self, label: impl Into<SharedString>) -> Self {
        self.cancel = label.into();
        self
    }

    /// The action loses nothing.
    pub fn harmless(mut self) -> Self {
        self.harmless = true;
        self
    }

    /// Offers another action too.
    pub fn alternative(mut self, label: impl Into<SharedString>) -> Self {
        self.alternative = Some(label.into());
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Puts its boxes a little closer together.
    pub fn compact(mut self) -> Self {
        self.gap = 16.;
        self
    }

    /// The text box's text; empty without one.
    pub fn text(&self, cx: &App) -> String {
        self.prompt.as_ref().map(|p| p.field.read(cx).text().to_owned()).unwrap_or_default()
    }

    /// A text box needs text.
    fn is_ready(&self, cx: &App) -> bool {
        self.prompt.is_none() || !self.text(cx).trim().is_empty()
    }

    pub fn confirm_now(&mut self, cx: &mut Context<Self>) {
        if self.is_ready(cx) {
            cx.emit(DialogEvent::Confirmed(self.text(cx)));
        }
    }

    fn render_prompt(&self, prompt: &Prompt, window: &Window, cx: &App) -> impl IntoElement + use<> {
        let label = div().font_weight(FontWeight::SEMIBOLD).child(prompt.label.clone());
        div().flex().flex_col().gap(px(6.)).child(label).child(field(&prompt.field, None, window, cx))
    }
}

impl Focusable for Dialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.prompt {
            Some(prompt) => prompt.field.focus_handle(cx),
            None => self.cancel_focus.clone(),
        }
    }
}

impl Render for Dialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors().clone();
        let small = cx.theme().xs();
        let ready = self.is_ready(cx);
        let kind = match self.prompt {
            Some(_) if ready => ButtonKind::Primary,
            Some(_) => ButtonKind::PrimaryDisabled,
            None if self.harmless => ButtonKind::Primary,
            None => ButtonKind::Danger,
        };
        let action =
            ui::dialog_button("dialog-action", self.icon, self.action.clone(), kind, cx).when(ready, |b| {
                b.tab_index(0).on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.confirm_now(cx);
                }))
            });
        let alternative = self.alternative.clone().map(|label| {
            ui::dialog_button("dialog-alternative", None, label, ButtonKind::Default, cx)
                .tab_index(0)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Alternative)))
        });
        let cancel = ui::dialog_button("dialog-cancel", None, self.cancel.clone(), ButtonKind::Default, cx)
            .track_focus(&self.cancel_focus)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Cancelled)));
        let title = div()
            .text_size(cx.theme().lg())
            .line_height(px(24.))
            .font_weight(FontWeight::BOLD)
            .text_color(colors.text_emphasize)
            .child(self.title.clone());
        let description = self.description.clone().map(|text| ui::subtle(text, cx));
        let boxed = || {
            div()
                .px(px(10.))
                .py(px(8.))
                .border_1()
                .border_color(colors.border_default)
                .rounded(px(Theme::RADIUS_SMALL))
                .bg(colors.background_muted)
        };
        let about = self.about.clone().map(|(name, place)| {
            let place = ui::subtle(place, cx).mt(px(4.)).text_size(small).line_height(px(16.));
            boxed().child(div().truncate().font_weight(FontWeight::MEDIUM).child(name)).child(place)
        });
        let location = self.location.clone().map(|location| {
            let label = div().flex_none().font_weight(FontWeight::MEDIUM).child("Location");
            let row = boxed().flex().gap(px(8.)).text_size(small).line_height(px(16.));
            row.child(label).child(ui::subtle(location, cx).min_w_0().truncate())
        });
        let prompt = self.prompt.as_ref().map(|prompt| self.render_prompt(prompt, window, cx));
        // A dialog that must be answered has no close button.
        let close = self.prompt.is_some().then(|| {
            ui::icon_button("dialog-close", Icon::X, 24., 16, true, cx)
                .absolute()
                .top(px(16.))
                .right(px(16.))
                .tab_index(0)
                .focus_visible(ui::ringed(cx))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Cancelled)))
        });
        // Over the 16 px between all parts.
        let more = px(self.gap - 16.);
        let spaced = self.about.is_some() || self.prompt.is_some();
        ui::panel("dialog", cx)
            .key_context("Dialog")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.confirm_now(cx)))
            .on_action(cx.listener(|_, _: &CloseDialog, _, cx| cx.emit(DialogEvent::Cancelled)))
            .map(|panel| tab_inside(panel, &self.focus_handle))
            .relative()
            .w(px(self.width))
            .flex()
            .flex_col()
            .gap(px(16.))
            .p(px(20.))
            .text_size(cx.theme().sm())
            .line_height(px(20.))
            .child(div().flex().flex_col().gap(px(6.)).child(title).children(description))
            .children(about)
            .children(location)
            .children(prompt)
            .children(self.details.clone().map(|details| div().mt(more).child(details)))
            .child(
                div()
                    .when(spaced, |d| d.mt(more))
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(cancel)
                    .children(alternative)
                    .child(action),
            )
            .children(close)
    }
}
