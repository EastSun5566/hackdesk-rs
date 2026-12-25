//! What a HackMD folder has besides its name: a description, an emoji as its icon and a colour. The
//! dialogs that make and edit folders show it under the name.

use crate::assets::Icon;
use crate::settings_dialog::{field, text_area};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{ActiveTheme, Theme};
use crate::tree::{Folder, parse_color};
use crate::ui::{self, ButtonKind};
use gpui::{
    App, AppContext, Context, Div, Entity, FontWeight, IntoElement, Render, Subscription, Window, div,
    prelude::*, px, rgba,
};

/// Emoji to choose from, by name.
const ICONS: [(&str, &str); 8] = [
    ("Folder", "1F4C1"),
    ("Fire", "1F525"),
    ("Star", "2B50"),
    ("Book", "1F4D8"),
    ("Bulb", "1F4A1"),
    ("Target", "1F3AF"),
    ("Rocket", "1F680"),
    ("Inbox", "1F4E5"),
];
const COLORS: [&str; 8] =
    ["#2F80ED", "#56CCF2", "#27AE60", "#F2C94C", "#F2994A", "#EB5757", "#9B51E0", "#828282"];

pub struct FolderDetails {
    description: Entity<TextField>,
    icon: Entity<TextField>,
    color: Entity<TextField>,
    /// Whether the text boxes for another emoji or colour show.
    custom: bool,
    /// A new folder's form is a little looser than the one to edit it.
    new: bool,
    _changes: Vec<Subscription>,
}

impl FolderDetails {
    /// The details of `folder`, or of a new one.
    pub fn new(folder: Option<&Folder>, cx: &mut Context<Self>) -> Self {
        let text = |text: Option<&Option<String>>| text.cloned().flatten().unwrap_or_default();
        let hint = if folder.is_none() { "Active project notes…" } else { "" };
        let description = text(folder.map(|f| &f.description));
        let description = cx.new(|cx| TextField::new(description, hint, cx).form_field().multiline());
        let icon = text(folder.map(|f| &f.icon));
        let icon = cx.new(|cx| TextField::new(icon, "1F4C1…", cx).form_field());
        let color = text(folder.map(|f| &f.color));
        let color = cx.new(|cx| TextField::new(color, "#2F80ED…", cx).form_field());
        let _changes = [&icon, &color]
            .map(|field| cx.subscribe(field, |_, _, TextFieldEvent::Changed, cx| cx.notify()))
            .into();
        Self { description, icon, color, custom: false, new: folder.is_none(), _changes }
    }

    pub fn description(&self, cx: &App) -> Option<String> {
        text(&self.description, cx)
    }

    pub fn icon(&self, cx: &App) -> Option<String> {
        text(&self.icon, cx)
    }

    pub fn color(&self, cx: &App) -> Option<String> {
        text(&self.color, cx)
    }

    fn render_icons(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let chosen = self.icon(cx).map(|icon| icon.to_uppercase());
        let icons = ICONS.map(|(name, icon)| {
            let on = chosen.as_deref() == Some(icon);
            let emoji = Folder { icon: Some(icon.into()), ..Folder::default() }.emoji();
            let button = div()
                .id(icon)
                .flex()
                .items_center()
                .justify_center()
                .size(px(40.))
                .border_1()
                .border_color(if on { colors.primary_default } else { colors.border_default })
                .rounded(px(Theme::RADIUS))
                .bg(if on { colors.primary_soft } else { colors.background_default })
                .when(!on, |d| d.hover(|d| d.bg(colors.element_bg_hover)))
                .tab_index(0)
                .focus_visible(ui::ringed(cx))
                .tooltip(ui::tooltip(name, None))
                .text_size(cx.theme().lg())
                .line_height(px(28.))
                .children(emoji)
                .on_click(cx.listener(move |this, _, _, cx| set(&this.icon, icon, cx)));
            div().w(gpui::relative(0.25)).child(button)
        });
        let reset =
            ui::button_with_icon("default-icon", Icon::RotateCcw, "Use default icon", ButtonKind::Quiet, cx)
                .on_click(cx.listener(|this, _, _, cx| set(&this.icon, "", cx)));
        // The grid's columns have 8 pixels between them, the last of which hangs over the edge.
        let grid = div().flex().flex_wrap().gap_y(px(8.)).mr(px(-8.)).children(icons);
        group("Icon").child(grid).child(div().flex().child(reset))
    }

    fn render_colors(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let chosen = self.color(cx).map(|color| color.to_uppercase());
        let swatches = COLORS.map(|color| {
            let on = chosen.as_deref() == Some(color);
            let ring = div()
                .absolute()
                .inset(px(-5.))
                .border_2()
                .border_color(colors.primary_default)
                .rounded(px(Theme::RADIUS + 4.));
            let button = div()
                .id(color)
                .relative()
                .size(px(32.))
                .border_1()
                .border_color(if on { colors.primary_default } else { colors.border_default })
                .rounded(px(Theme::RADIUS))
                .bg(rgba(parse_color(color).unwrap_or_default()))
                .when(on, |d| d.child(ring))
                .tab_index(0)
                .focus_visible(ui::ringed(cx))
                .on_click(cx.listener(move |this, _, _, cx| set(&this.color, color, cx)));
            div().w(gpui::relative(0.125)).child(button)
        });
        let reset =
            ui::button_with_icon("default-color", Icon::Palette, "Use default color", ButtonKind::Quiet, cx)
                .on_click(cx.listener(|this, _, _, cx| set(&this.color, "", cx)));
        let grid = div().flex().mr(px(-8.)).children(swatches);
        group("Color").child(grid).child(div().flex().child(reset))
    }

    /// The text boxes for an emoji or a colour that is not offered.
    fn render_custom(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let arrow = if self.custom { Icon::ChevronDown } else { Icon::ChevronRight };
        let heading = div()
            .id("custom-values")
            .flex()
            .items_center()
            .justify_between()
            .rounded(px(Theme::RADIUS_SMALL))
            .text_size(cx.theme().xs())
            .line_height(px(16.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(colors.text_subtle)
            .tab_index(0)
            .focus_visible(ui::ringed(cx))
            .child("CUSTOM VALUES")
            .child(ui::icon(arrow, 14, colors.text_subtle))
            .on_click(cx.listener(|this, _, _, cx| {
                this.custom = !this.custom;
                cx.notify();
            }));
        let color = self.color(cx).as_deref().and_then(parse_color).unwrap_or_default();
        let swatch = div()
            .flex_none()
            .w(px(16.7))
            .h(px(20.))
            .border_1()
            .border_color(colors.border_default)
            .rounded(px(Theme::RADIUS_SMALL))
            .bg(rgba(color));
        let color = field(&self.color, None, window, cx);
        let color = div().flex().items_center().gap(px(8.)).child(swatch).child(color.flex_1());
        let fields = div()
            .flex()
            .gap(px(12.))
            .pt(px(12.))
            .child(labelled("Icon codepoint", field(&self.icon, None, window, cx)).flex_1())
            .child(labelled("Color hex", color).flex_1());
        div()
            .px(px(12.))
            .py(px(8.))
            .border_1()
            .border_color(colors.border_default)
            .rounded(px(Theme::RADIUS))
            .bg(colors.background_muted)
            .child(heading)
            .when(self.custom, |d| d.child(fields))
    }
}

impl Render for FolderDetails {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let description = text_area(&self.description, 80., window, cx);
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(labelled("Description", description).when(self.new, |d| d.mb(px(4.))))
            .child(self.render_icons(cx))
            .child(self.render_colors(cx))
            .child(self.render_custom(window, cx))
    }
}

/// The text of a box, or `None` when it is blank.
fn text(field: &Entity<TextField>, cx: &App) -> Option<String> {
    Some(field.read(cx).text().trim().to_owned()).filter(|text| !text.is_empty())
}

fn set(field: &Entity<TextField>, text: &str, cx: &mut Context<FolderDetails>) {
    field.update(cx, |field, cx| field.set_text(text, cx));
    cx.notify();
}

/// A text box under its label.
fn labelled(label: &'static str, field: Div) -> Div {
    let label = div().font_weight(FontWeight::SEMIBOLD).child(label);
    div().flex().flex_col().gap(px(6.)).child(label).child(field)
}

/// Choices under their heading.
fn group(heading: &'static str) -> Div {
    let heading = div().font_weight(FontWeight::MEDIUM).child(heading);
    div().flex().flex_col().gap(px(8.)).child(heading)
}
