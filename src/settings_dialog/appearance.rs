//! Settings › Appearance: light or dark, the theme, fonts and sizes, and what the window shows.

use super::SettingsDialog;
use super::fonts::{FontPicker, FontPickerEvent, first_font};
use super::parts::{Section, caption, field, label, select_box, stacked, switch};
use crate::assets::Icon;
use crate::menu::Item;
use crate::settings::{
    Appearance, DEFAULT_EDITOR_FONT_STACK, DEFAULT_UI_FONT_STACK, ThemeMode, ThemePreset, Typography, Update,
};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{ActiveTheme, CodeTheme, Theme, preset_id};
use crate::ui;
use gpui::{
    AnyElement, App, Context, Entity, Focusable, FontWeight, Hsla, SharedString, Subscription, Window, div,
    prelude::*, px,
};
use hackdesk_theme::Color;
use std::ops::RangeInclusive;

const MODES: [(ThemeMode, &str, Icon); 3] = [
    (ThemeMode::Light, "Light", Icon::Sun),
    (ThemeMode::Dark, "Dark", Icon::Moon),
    (ThemeMode::System, "System", Icon::Laptop),
];

const PRESETS: [ThemePreset; 6] = [
    ThemePreset::HackmdNeo,
    ThemePreset::Solarized,
    ThemePreset::Catppuccin,
    ThemePreset::Dracula,
    ThemePreset::Gruvbox,
    ThemePreset::Noctis,
];

const COLORS: [&str; 5] = ["Neutral", "Primary", "Success", "Warning", "Danger"];

/// The two fonts the page sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontOf {
    Ui,
    Editor,
}

impl FontOf {
    fn label(self) -> &'static str {
        match self {
            FontOf::Ui => "UI font",
            FontOf::Editor => "Editor font",
        }
    }

    fn default_stack(self) -> &'static str {
        match self {
            FontOf::Ui => DEFAULT_UI_FONT_STACK,
            FontOf::Editor => DEFAULT_EDITOR_FONT_STACK,
        }
    }

    fn sizes(self) -> RangeInclusive<i64> {
        match self {
            FontOf::Ui => 12..=18,
            FontOf::Editor => 10..=32,
        }
    }

    fn stack(self, typography: &mut Typography) -> &mut String {
        match self {
            FontOf::Ui => &mut typography.ui_font_stack,
            FontOf::Editor => &mut typography.editor_font_stack,
        }
    }

    fn size(self, typography: &mut Typography) -> &mut i64 {
        match self {
            FontOf::Ui => &mut typography.ui_font_size,
            FontOf::Editor => &mut typography.editor_font_size,
        }
    }
}

/// The page's text boxes. What they hold is saved once it is valid.
pub(super) struct Fields {
    sizes: [Entity<TextField>; 2],
    colors: [Entity<TextField>; 5],
    /// "Customize colors" is unfolded.
    customizing: bool,
    /// The open list of fonts.
    picker: Option<(FontOf, Entity<FontPicker>, Subscription)>,
}

fn color_of(appearance: &mut Appearance, index: usize) -> &mut Option<String> {
    let seed = &mut appearance.custom_seed;
    [&mut seed.neutral, &mut seed.primary, &mut seed.success, &mut seed.warning, &mut seed.destructive]
        .into_iter()
        .nth(index)
        .expect("five colours")
}

impl Fields {
    pub fn new(
        appearance: &Appearance,
        events: &mut Vec<Subscription>,
        cx: &mut Context<SettingsDialog>,
    ) -> Self {
        let sizes = [FontOf::Ui, FontOf::Editor].map(|of| {
            let field = cx.new(|cx| TextField::new("", "", cx).form_field());
            events.push(cx.subscribe(&field, move |this, field, TextFieldEvent::Changed, cx| {
                if let Some(size) = parse_size(field.read(cx).text(), of) {
                    this.change_appearance(|a| *of.size(&mut a.typography) = size, cx);
                }
                cx.notify();
            }));
            field
        });
        let colors = std::array::from_fn(|i| {
            let field = cx.new(|cx| TextField::new("", "#5D54E8…", cx).form_field());
            events.push(cx.subscribe(&field, move |this, field, TextFieldEvent::Changed, cx| {
                let text = field.read(cx).text().trim().to_owned();
                if text.is_empty() || is_color(&text) {
                    this.change_appearance(|a| *color_of(a, i) = (!text.is_empty()).then_some(text), cx);
                }
                cx.notify();
            }));
            field
        });
        let fields = Self { sizes, colors, customizing: false, picker: None };
        fields.show(appearance, cx);
        fields
    }

    /// Puts saved values into the text boxes.
    pub fn show(&self, appearance: &Appearance, cx: &mut Context<SettingsDialog>) {
        let mut appearance = appearance.clone();
        for (of, field) in [FontOf::Ui, FontOf::Editor].into_iter().zip(&self.sizes) {
            let size = of.size(&mut appearance.typography).to_string();
            field.update(cx, |field, cx| field.set_text(size, cx));
        }
        for (i, field) in self.colors.iter().enumerate() {
            let color = color_of(&mut appearance, i).clone().unwrap_or_default();
            field.update(cx, |field, cx| field.set_text(color, cx));
        }
    }
}

fn parse_size(text: &str, of: FontOf) -> Option<i64> {
    text.trim().parse().ok().filter(|size| of.sizes().contains(size))
}

fn is_color(text: &str) -> bool {
    text.strip_prefix('#').is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn preset_name(preset: ThemePreset) -> &'static str {
    let id = preset_id(preset);
    hackdesk_theme::presets().iter().find(|p| p.id == id).map_or(id, |p| p.name.as_str())
}

impl SettingsDialog {
    pub fn change_appearance(&mut self, change: impl FnOnce(&mut Appearance), cx: &mut Context<Self>) {
        let mut appearance = self.settings.appearance.clone();
        change(&mut appearance);
        self.save(Update { appearance: Some(appearance), ..Update::default() }, cx);
    }

    /// Makes a font a step larger or smaller, within its limits.
    pub fn step_font_size(&mut self, of: FontOf, step: i64, cx: &mut Context<Self>) {
        let field = self.appearance.sizes[of as usize].clone();
        let (least, most) = (*of.sizes().start(), *of.sizes().end());
        let typed = field.read(cx).text().trim().parse::<i64>();
        let size = typed.unwrap_or(if step > 0 { least } else { most } - step) + step;
        let size = size.clamp(least, most);
        field.update(cx, |field, cx| field.set_text(size.to_string(), cx));
        self.change_appearance(|a| *of.size(&mut a.typography) = size, cx);
    }

    pub fn set_font(&mut self, of: FontOf, stack: &str, cx: &mut Context<Self>) {
        self.change_appearance(|a| *of.stack(&mut a.typography) = stack.to_owned(), cx);
    }

    fn toggle_fonts(&mut self, of: FontOf, window: &mut Window, cx: &mut Context<Self>) {
        let before = window.focused(cx);
        let mut typography = self.settings.appearance.typography.clone();
        let stack = of.stack(&mut typography).clone();
        let picker = cx.new(|cx| FontPicker::new(stack, of.default_stack(), cx));
        let events = cx.subscribe_in(&picker, window, move |this, _, event, window, cx| {
            this.appearance.picker = None;
            if let FontPickerEvent::Chosen(stack) = event {
                this.set_font(of, stack, cx);
            }
            window.focus(before.as_ref().unwrap_or(&this.focus_handle), cx);
            cx.notify();
        });
        window.focus(&picker.focus_handle(cx), cx);
        self.appearance.picker = Some((of, picker, events));
        cx.notify();
    }

    pub(super) fn appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let colors = cx.colors().clone();
        let chosen = self.settings.appearance.clone();
        let chevron = || ui::icon(Icon::ChevronDown, 16, colors.text_subtle).into_any_element();

        let preset = select_box("preset", preset_name(chosen.preset_id), chevron(), cx).on_click(
            cx.listener(move |this, _, window, cx| {
                let current = this.settings.appearance.preset_id;
                let entries = PRESETS.map(|preset| {
                    let this = cx.weak_entity();
                    let choose = move |_: &mut Window, cx: &mut App| {
                        this.update(cx, |this, cx| this.change_appearance(|a| a.preset_id = preset, cx)).ok();
                    };
                    Item::new(preset_name(preset), choose).checked(preset == current).into()
                });
                this.open_list("preset", entries.into(), window, cx);
            }),
        );
        let preset = div().relative().child(preset).children(self.list_of("preset"));

        let overline = div()
            .text_size(cx.theme().xs())
            .line_height(px(16.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(colors.text_subtle)
            .child("TYPOGRAPHY");
        let fonts = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(overline)
            .child(self.font_field(FontOf::Ui, window, cx))
            .child(self.font_field(FontOf::Editor, window, cx));

        let theme = Section::new("Theme")
            .revert(
                "Reset theme to system mode and the default preset",
                cx.listener(|this, _, _, cx| {
                    this.appearance.show(&Appearance::default(), cx);
                    this.change_appearance(|a| *a = Appearance::default(), cx);
                }),
            )
            .row(stacked("Mode", self.mode_control(chosen.theme, window, cx), cx))
            .row(stacked("Preset", preset, cx))
            .row(fonts)
            .row(self.custom_colors(window, cx));

        let code = self.preferences.code_theme;
        let name = CodeTheme::ALL.iter().find(|(id, _)| *id == code).map_or("", |(_, name)| name);
        let syntax =
            select_box("syntax", name, chevron(), cx).on_click(cx.listener(move |this, _, window, cx| {
                let entries = CodeTheme::ALL.map(|(theme, name)| {
                    let this = cx.weak_entity();
                    let choose = move |_: &mut Window, cx: &mut App| {
                        this.update(cx, |this, cx| this.prefer(|p| p.code_theme = theme, cx)).ok();
                    };
                    Item::new(name, choose).checked(theme == code).into()
                });
                this.open_list("syntax", entries.into(), window, cx);
            }));
        let syntax = div().relative().child(syntax).children(self.list_of("syntax"));

        let (guides, line) = (cx.weak_entity(), cx.weak_entity());
        let guides = move |on, _: &mut Window, cx: &mut App| {
            guides.update(cx, |this, cx| this.prefer(|p| p.tree_guides = on, cx)).ok();
        };
        let line = move |on, _: &mut Window, cx: &mut App| {
            line.update(cx, |this, cx| this.prefer(|p| p.status_line = on, cx)).ok();
        };
        vec![
            theme.render(cx),
            Section::new("Code blocks")
                .revert(
                    "Match code colors to the app theme",
                    cx.listener(|this, _, _, cx| this.prefer(|p| p.code_theme = CodeTheme::Theme, cx)),
                )
                .row(stacked("Syntax colors", syntax, cx))
                .render(cx),
            Section::new("Sidebar")
                .revert(
                    "Show indent guides",
                    cx.listener(|this, _, _, cx| this.prefer(|p| p.tree_guides = true, cx)),
                )
                .row(switch("Indent guides", None, self.preferences.tree_guides, guides, cx))
                .render(cx),
            Section::new("Window")
                .revert(
                    "Show the status line",
                    cx.listener(|this, _, _, cx| this.prefer(|p| p.status_line = true, cx)),
                )
                .row(switch("Status line", None, self.preferences.status_line, line, cx))
                .render(cx),
        ]
    }

    /// Light, Dark or System, as a row of segments. One stop for Tab; Left and Right choose.
    fn mode_control(
        &self,
        chosen: ThemeMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let focus = window.use_keyed_state("mode", cx, |_, cx| cx.focus_handle().tab_index(0).tab_stop(true));
        let focus = focus.read(cx).clone();
        let ringed = focus.is_focused(window) && window.last_input_was_keyboard();
        let segments = MODES.map(|(mode, name, icon)| {
            let checked = mode == chosen;
            let ink = if checked { colors.text_default } else { colors.text_subtle };
            div()
                .id(name)
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .w(px(84.1))
                .h(px(28.))
                .rounded(px(Theme::RADIUS_SMALL))
                .text_size(cx.theme().xs())
                .text_color(ink)
                .when(checked, |d| d.bg(colors.background_selected).font_weight(FontWeight::MEDIUM))
                .when(checked && ringed, |d| d.shadow(ui::inner_focus_ring(cx)))
                .when(!checked, |d| d.hover(|d| d.text_color(colors.text_default)))
                .child(ui::icon(icon, 20, ink))
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| this.set_theme_mode(mode, cx)))
        });
        let at = MODES.iter().position(|(mode, ..)| *mode == chosen).unwrap_or(0);
        let track = div()
            .id("mode")
            .track_focus(&focus)
            .flex()
            .flex_none()
            .gap(px(2.))
            .p(px(2.))
            .border_1()
            .border_color(colors.border_default)
            .rounded(px(Theme::RADIUS))
            .bg(colors.background_muted)
            .children(segments)
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                let next = match event.keystroke.key.as_str() {
                    "right" | "down" => (at + 1) % MODES.len(),
                    "left" | "up" => (at + MODES.len() - 1) % MODES.len(),
                    _ => return,
                };
                cx.stop_propagation();
                this.set_theme_mode(MODES[next].0, cx);
            }));
        div().flex().child(track)
    }

    /// A font and its size on one row.
    fn font_field(
        &self,
        of: FontOf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let mut typography = self.settings.appearance.typography.clone();
        let stack = of.stack(&mut typography).clone();
        let font = first_font(&stack);
        let shown = div()
            .flex()
            .items_center()
            .child(div().flex_1().min_w_0().truncate().font_family(font.clone()).child(font))
            .when(stack == of.default_stack(), |d| d.child(caption("Default", cx).flex_none()));
        let icon = ui::icon(Icon::ChevronsUpDown, 14, colors.icon_default).into_any_element();
        let list = self.appearance.picker.as_ref().filter(|(open, ..)| *open == of);
        let picker = div()
            .relative()
            .flex_1()
            .min_w_0()
            .child(
                select_box(of.label(), shown, icon, cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.toggle_fonts(of, window, cx))),
            )
            .children(list.map(|(_, picker, _)| FontPicker::below(picker)));

        let size = &self.appearance.sizes[of as usize];
        let current = parse_size(size.read(cx).text(), of);
        let button = |id: &'static str, icon, step: i64, limit: i64| {
            let enabled = current != Some(limit);
            ui::icon_button((id, of as usize), icon, 28., 14, enabled, cx).when(enabled, |b| {
                b.tab_index(0)
                    .focus_visible(ui::ringed(cx))
                    .on_click(cx.listener(move |this, _, _, cx| this.step_font_size(of, step, cx)))
            })
        };
        let focused = size.focus_handle(cx).is_focused(window);
        let stepper = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(34.))
            .border_1()
            .border_color(if current.is_some() { colors.border_default } else { colors.destructive_default })
            .rounded(px(Theme::RADIUS_SMALL))
            .child(button("smaller", Icon::Minus, -1, *of.sizes().start()))
            .child(
                div()
                    .w(px(36.))
                    .h_full()
                    .pl(px(10.))
                    .flex()
                    .items_center()
                    .when(focused, |d| d.bg(colors.background_hover))
                    .child(div().flex_1().min_w_0().child(size.clone())),
            )
            .child(button("larger", Icon::Plus, 1, *of.sizes().end()));
        let problem = current.is_none().then(|| {
            let text = format!("Enter a whole number from {} to {}.", of.sizes().start(), of.sizes().end());
            caption(text, cx).text_color(colors.destructive_default)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(of.label()))
            .child(div().flex().items_center().gap(px(8.)).child(picker).child(stepper))
            .children(problem)
    }

    fn custom_colors(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let open = self.appearance.customizing;
        let toggle = div()
            .id("customize")
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(32.))
            .px(px(8.))
            .mx(px(-8.))
            .rounded(px(Theme::RADIUS_SMALL))
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|d| d.bg(colors.background_hover))
            .tab_index(0)
            .focus_visible(ui::ringed(cx))
            .child(ui::icon(
                if open { Icon::ChevronDown } else { Icon::ChevronRight },
                16,
                colors.icon_default,
            ))
            .child("Customize colors")
            .on_click(cx.listener(|this, _, _, cx| {
                this.appearance.customizing = !this.appearance.customizing;
                cx.notify();
            }));
        let fields = open.then(|| {
            let rows = COLORS.iter().zip(&self.appearance.colors).map(|(name, color)| {
                let text = color.read(cx).text().trim().to_owned();
                let valid = is_color(&text);
                let swatch = Color::parse(&text).filter(|_| valid).map_or(gpui::transparent_black(), hsla);
                let problem = (!valid && !text.is_empty()).then(|| {
                    caption("Use a 6-digit hex color, for example #5D54E8.", cx)
                        .text_color(colors.destructive_default)
                });
                let square = div()
                    .size(px(20.))
                    .flex_none()
                    .rounded(px(Theme::RADIUS_SMALL))
                    .border_1()
                    .border_color(colors.border_default)
                    .bg(swatch);
                let input = div().flex_1().min_w_0().child(field(color, None, window, cx));
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(label(SharedString::from(*name), None, cx))
                    .child(div().flex().items_center().gap(px(8.)).child(square).child(input))
                    .children(problem)
            });
            div().flex().flex_col().gap(px(12.)).pt(px(8.)).children(rows.collect::<Vec<_>>())
        });
        div().child(toggle).children(fields)
    }
}

fn hsla(color: Color) -> Hsla {
    let part = |v: u8| f32::from(v) / 255.;
    gpui::Rgba { r: part(color.r), g: part(color.g), b: part(color.b), a: 1. }.into()
}
