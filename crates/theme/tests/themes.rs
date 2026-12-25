//! Ported from HackDesk's `src/lib/themes.test.ts`. `resolved.json` holds the tokens HackDesk
//! itself resolves for every preset, mode and a few custom seeds.

use hackdesk_theme::{Color, CustomSeed, contrast, presets, resolve};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Case {
    preset: String,
    mode: String,
    custom_seed: CustomSeed,
    tokens: HashMap<String, Color>,
}

#[test]
fn resolves_the_same_tokens_as_hackdesk() {
    let cases: Vec<Case> = serde_json::from_str(include_str!("resolved.json")).unwrap();
    assert_eq!(cases.len(), presets().len() * 2 * 4);
    for case in cases {
        let theme = resolve(&case.preset, case.mode == "dark", &case.custom_seed);
        for (name, expected) in &case.tokens {
            let actual = theme.get(name.trim_start_matches('-'));
            assert_eq!(actual, *expected, "{name} of {} {} {:?}", case.preset, case.mode, case.custom_seed);
        }
    }
}

/// Every preset in both modes.
fn all() -> impl Iterator<Item = hackdesk_theme::Theme> {
    presets().iter().flat_map(|p| [false, true].map(|dark| resolve(&p.id, dark, &CustomSeed::default())))
}

#[test]
fn keeps_palette_text_readable_on_normal_and_selected_rows() {
    for theme in all() {
        let selected = theme.get("element-bg-hover-solid");
        for name in ["command-item-title", "command-item-meta", "command-item-match"] {
            assert!(contrast(theme.get(name), theme.get("background-default")) >= 4.5);
        }
        for name in ["command-selected-title", "command-selected-meta", "command-selected-match"] {
            assert!(contrast(theme.get(name), selected) >= 4.5);
        }
    }
}

#[test]
fn draws_quiet_dividers_with_more_of_the_border_in_light_mode() {
    // `color-mix(in srgb, #D4D4D8 80%, #FDFDFD)` and `color-mix(in srgb, #52525B 55%, #27272A)`.
    let subtle = |dark| resolve("hackmd-neo", dark, &CustomSeed::default()).get("border-subtle").to_string();
    assert_eq!(subtle(false), "#DCDCDF");
    assert_eq!(subtle(true), "#3F3F45");
}

#[test]
fn an_unknown_preset_is_the_default_one() {
    let seed = CustomSeed::default();
    assert_eq!(resolve("no-such-preset", true, &seed), resolve("hackmd-neo", true, &seed));
}

#[test]
fn mixes_editor_surfaces_as_a_browser_does() {
    // Pixels of HackDesk's window, light then dark. Rounding between two mixes may be one off.
    let near =
        |a: Color, b: Color| [(a.r, b.r), (a.g, b.g), (a.b, b.b)].iter().all(|(x, y)| x.abs_diff(*y) <= 1);
    let expected =
        [("editor-code-panel", [0xEEF0F6, 0x33333B]), ("editor-container-info", [0xE0DFFF, 0x3C3D4D])];
    for (name, colors) in expected {
        for (dark, hex) in [false, true].into_iter().zip(colors) {
            let actual = resolve("hackmd-neo", dark, &CustomSeed::default()).get(name);
            assert!(near(actual, Color::hex(hex)), "{name}: {actual}");
        }
    }
}
