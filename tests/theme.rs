//! The theme: views read it from the `Theme` global, or the default light theme without one.

mod common;

use gpui::{AssetSource, HeadlessAppContext, WindowAppearance};
use hackdesk_rs::assets::{Assets, Icon};
use hackdesk_rs::settings::{Appearance, ThemeMode, ThemePreset, ThemeSeed, Typography};
use hackdesk_rs::theme::{self, ActiveTheme, Colors, Theme};

fn app() -> HeadlessAppContext {
    HeadlessAppContext::with_platform(
        common::text_system(),
        std::sync::Arc::new(Assets),
        gpui_platform::current_headless_renderer,
    )
}

#[test]
fn the_app_draws_in_the_default_light_theme_until_one_is_applied() {
    let mut cx = app();
    cx.update(|cx| {
        assert_eq!(cx.colors(), &Colors::standard(false));
        theme::apply(&Appearance { theme: ThemeMode::Dark, ..Appearance::default() }, Default::default(), cx);
        assert_eq!(cx.colors(), &Colors::standard(true));
    });
}

#[test]
fn the_mode_picks_light_or_dark() {
    use WindowAppearance::*;
    assert!(theme::is_dark(ThemeMode::Dark, Light));
    assert!(!theme::is_dark(ThemeMode::Light, Dark));
    assert!(theme::is_dark(ThemeMode::System, Dark));
    assert!(theme::is_dark(ThemeMode::System, VibrantDark));
    assert!(!theme::is_dark(ThemeMode::System, VibrantLight));
}

#[test]
fn presets_and_custom_colours_change_the_colours() {
    let dracula = Appearance { preset_id: ThemePreset::Dracula, ..Appearance::default() };
    assert_ne!(Theme::new(&dracula, true).colors, Colors::standard(true));
    let seed = ThemeSeed { primary: Some("#FF0000".into()), ..ThemeSeed::default() };
    let custom = Theme::new(&Appearance { custom_seed: seed, ..Appearance::default() }, false).colors;
    assert_ne!(custom.primary_solid, Colors::standard(false).primary_solid);
}

#[test]
fn text_sizes_follow_the_settings() {
    let typography = Typography {
        ui_font_stack: "\"SF Pro Text\", sans-serif".into(),
        ui_font_size: 16,
        editor_font_size: 20,
        ..Typography::default()
    };
    let theme = Theme::new(&Appearance { typography, ..Appearance::default() }, false);
    assert_eq!(theme.ui_font, "SF Pro Text");
    assert_eq!(theme.editor_font, "Inter");
    assert_eq!((f32::from(theme.sm()), theme.editor_size), (16., 20.));
    assert!(f32::from(theme.xs()) > 13.);
}

#[test]
fn every_icon_loads_with_lines_of_the_same_thickness() {
    let line = |size: u32| {
        let svg = Assets.load(&Icon::Save.path(size)).unwrap().unwrap();
        String::from_utf8(svg.into_owned()).unwrap()
    };
    // On Lucide's grid of 24, 2.5 is 1.25 px at 12 px, and 1.875 is 1.25 px at 16 px.
    assert!(line(12).contains("stroke-width=\"2.5\""));
    assert!(line(16).contains("stroke-width=\"1.875\""));
    for icon in Icon::ALL {
        assert!(Assets.load(&icon.path(16)).unwrap().is_some(), "{icon:?}");
    }
    for command in hackdesk_commands::all() {
        assert!(Icon::named(&command.icon).is_some(), "{} of {}", command.icon, command.id);
    }
}
