//! HackDesk's colour themes: from a preset, light or dark mode, and the colours the user picked,
//! to every colour token the app draws with.
//!
//! A port of `resolveHackDeskTheme` in HackDesk's `src/lib/themes.ts`. Tokens keep their CSS
//! names, so `--text-default` there is `text-default` here. The presets are HackDesk's own data
//! (`presets.json`), and `tests/resolved.json` holds what HackDesk resolves for them.
//!
//! ```
//! let theme = hackdesk_theme::resolve("hackmd-neo", false, &Default::default());
//! assert_eq!(theme.get("primary-default").to_string(), "#564DFF");
//! ```

mod color;

pub use color::Color;

use color::{contrast_ratio, contrast_text, ensure_contrast, mix, readable_text};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::LazyLock;

const BLACK: Color = Color::rgb(0, 0, 0);
const WHITE: Color = Color::rgb(255, 255, 255);

/// The five colours a theme is built from.
#[derive(Clone, Copy, Debug, Deserialize)]
struct Seed {
    neutral: Color,
    primary: Color,
    success: Color,
    warning: Color,
    destructive: Color,
}

/// The colours the user picked over a preset's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CustomSeed {
    pub neutral: Option<Color>,
    pub primary: Option<Color>,
    pub success: Option<Color>,
    pub warning: Option<Color>,
    pub destructive: Option<Color>,
}

#[derive(Debug, Deserialize)]
struct ByMode<T> {
    light: T,
    dark: T,
}

impl<T> ByMode<T> {
    fn get(&self, dark: bool) -> &T {
        if dark { &self.dark } else { &self.light }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub description: String,
    #[serde(flatten)]
    seed: ByMode<Seed>,
    /// Hand-tuned tokens over the ones worked out from the seed.
    tokens: ByMode<HashMap<String, Color>>,
    chart_series: ByMode<Vec<Color>>,
}

static PRESETS: LazyLock<Vec<Preset>> =
    LazyLock::new(|| serde_json::from_str(include_str!("presets.json")).expect("presets.json"));

/// The presets, in the order HackDesk lists them. The first is the default.
pub fn presets() -> &'static [Preset] {
    &PRESETS
}

/// Every colour token of a theme, by its CSS name without the `--`.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme(HashMap<String, Color>);

impl Theme {
    /// A token's colour. Every theme has the same tokens, so an unknown name is a mistake in the
    /// code, and panics.
    pub fn get(&self, name: &str) -> Color {
        *self.0.get(name).unwrap_or_else(|| panic!("no theme token named {name}"))
    }

    fn set(&mut self, name: &str, color: Color) {
        self.0.insert(name.to_owned(), color);
    }

    fn extend(&mut self, tokens: &[(&str, Color)]) {
        for (name, color) in tokens {
            self.set(name, *color);
        }
    }
}

/// Code colours a preset may leave out.
const DEFAULT_SYNTAX: [(&str, Color); 12] = [
    ("code-keyword", Color::hex(0xC792EA)),
    ("code-string", Color::hex(0xC3E88D)),
    ("code-number", Color::hex(0xF78C6C)),
    ("code-comment", Color::hex(0x6A7A82)),
    ("code-type", Color::hex(0xFFCB6B)),
    ("code-function", Color::hex(0x82AAFF)),
    ("code-property", Color::hex(0x82AAFF)),
    ("code-regexp", Color::hex(0xF07178)),
    ("code-escape", Color::hex(0x89DDFF)),
    ("code-operator", Color::hex(0x89DDFF)),
    ("code-variable", Color::hex(0xEEFFFF)),
    ("code-invalid", Color::hex(0xFF5370)),
];

/// The tokens a custom Neutral replaces: text, surfaces and borders.
fn neutral_tokens(neutral: Color, dark: bool) -> Vec<(&'static str, Color)> {
    let n = |to, weight| mix(neutral, to, weight);
    if dark {
        vec![
            ("text-default", n(WHITE, 30.)),
            ("text-subtle", n(WHITE, 72.)),
            ("background-default", n(BLACK, 34.)),
            ("background-muted", n(BLACK, 25.)),
            ("background-overlay", BLACK.alpha(0.5)),
            ("border-default", neutral.alpha(0.46)),
            ("border-bold", n(WHITE, 54.)),
            ("icon-default", n(WHITE, 30.)),
            ("icon-subtle", n(WHITE, 72.)),
            ("element-bg-hover", neutral.alpha(0.22)),
            ("element-border-hover", neutral.alpha(0.58)),
        ]
    } else {
        vec![
            ("text-default", n(BLACK, 56.)),
            ("text-subtle", neutral),
            ("background-default", n(WHITE, 7.)),
            ("background-muted", n(WHITE, 14.)),
            ("background-overlay", BLACK.alpha(0.3)),
            ("border-default", n(WHITE, 44.)),
            ("border-bold", n(BLACK, 72.)),
            ("icon-default", neutral),
            ("icon-subtle", n(WHITE, 62.)),
            ("element-bg-hover", n(WHITE, 10.)),
            ("element-border-hover", n(WHITE, 38.)),
        ]
    }
}

/// The tokens any custom colour replaces: accents and states.
fn accent_tokens(seed: &Seed, dark: bool) -> Vec<(&'static str, Color)> {
    let Seed { primary, success, warning, destructive, .. } = *seed;
    let hover = if dark { mix(primary, WHITE, 74.) } else { mix(primary, BLACK, 76.) };
    let soft = |color: Color, opacity, weight| {
        if dark { color.alpha(opacity) } else { mix(color, WHITE, weight) }
    };
    vec![
        ("background-selected", soft(primary, 0.28, 13.)),
        ("primary-default", primary),
        ("primary-hover", hover),
        ("primary-soft", soft(primary, 0.18, 14.)),
        ("primary-foreground", contrast_text(primary)),
        ("primary-solid", primary),
        ("primary-solid-hover", hover),
        ("primary-solid-foreground", contrast_text(primary)),
        ("success-default", success),
        ("success-soft", soft(success, 0.18, 16.)),
        ("warning-default", warning),
        ("warning-soft", soft(warning, 0.18, 16.)),
        ("destructive-default", destructive),
        ("destructive-soft", soft(destructive, 0.22, 14.)),
        ("destructive-foreground", contrast_text(destructive)),
        ("link-text-default", primary),
        ("link-text-hover", if dark { mix(primary, WHITE, 78.) } else { hover }),
    ]
}

/// The theme for a preset and mode, with the user's own colours over it. An unknown preset is the
/// default one.
pub fn resolve(preset_id: &str, dark: bool, custom: &CustomSeed) -> Theme {
    let preset = PRESETS.iter().find(|p| p.id == preset_id).unwrap_or(&PRESETS[0]);
    let base = preset.seed.get(dark);
    let seed = Seed {
        neutral: custom.neutral.unwrap_or(base.neutral),
        primary: custom.primary.unwrap_or(base.primary),
        success: custom.success.unwrap_or(base.success),
        warning: custom.warning.unwrap_or(base.warning),
        destructive: custom.destructive.unwrap_or(base.destructive),
    };
    let mut theme = Theme(HashMap::new());
    let (neutrals, accents) = (neutral_tokens(seed.neutral, dark), accent_tokens(&seed, dark));
    theme.extend(&DEFAULT_SYNTAX);
    theme.extend(&neutrals);
    theme.extend(&accents);
    for (name, color) in preset.tokens.get(dark) {
        theme.set(name.trim_start_matches('-'), *color);
    }
    if custom.neutral.is_some() {
        theme.extend(&neutrals);
    }
    if *custom != CustomSeed::default() {
        theme.extend(&accents);
    }
    resolve_contrast(&mut theme);
    resolve_derived(&mut theme, preset.chart_series.get(dark), dark);
    theme
}

/// Text at 4.5:1 or more on the background, and accents at 3:1.
fn resolve_contrast(theme: &mut Theme) {
    let background = theme.get("background-default");
    for (name, ratio) in [
        ("text-default", 4.5),
        ("text-subtle", 4.5),
        ("primary-default", 3.),
        ("primary-hover", 3.),
        ("primary-solid", 3.),
        ("primary-solid-hover", 3.),
        ("border-bold", 3.),
    ] {
        theme.set(name, ensure_contrast(theme.get(name), background, ratio));
    }
    for (fill, label) in
        [("primary-default", "primary-foreground"), ("primary-solid", "primary-solid-foreground")]
    {
        theme.set(label, readable_text(theme.get(fill), theme.get(label)));
    }
    theme.set("focus-ring", theme.get("primary-default"));
}

/// Tokens worked out from the others.
fn resolve_derived(theme: &mut Theme, chart: &[Color], dark: bool) {
    let background = theme.get("background-default");
    let muted = theme.get("background-muted");
    let text = theme.get("text-default");
    let subtle = theme.get("text-subtle");
    let primary = theme.get("primary-default");
    let destructive = theme.get("destructive-default");
    let hover = theme.get("element-bg-hover").over(background);
    for (i, color) in chart.iter().enumerate() {
        theme.set(&format!("chart-series-{}", i + 1), ensure_contrast(*color, background, 4.5));
    }
    theme.extend(&[
        ("warning-foreground", contrast_text(theme.get("warning-default"))),
        ("destructive-hover", mix(destructive, if dark { WHITE } else { BLACK }, 85.)),
        ("background-selected-solid", theme.get("background-selected").over(background)),
        ("element-bg-hover-solid", hover),
        ("scrollbar-thumb", ensure_contrast(theme.get("border-bold"), muted, 3.)),
        ("scrollbar-track", muted),
        ("selection-background", theme.get("focus-ring")),
        ("selection-foreground", contrast_text(theme.get("focus-ring"))),
        ("command-item-title", ensure_contrast(text, background, 4.5)),
        ("command-item-meta", ensure_contrast(subtle, background, 4.5)),
        ("command-placeholder", ensure_contrast(subtle, background, 4.5)),
        ("command-selected-title", ensure_contrast(text, hover, 4.5)),
        ("command-selected-meta", ensure_contrast(subtle, hover, 4.5)),
        ("command-item-match", ensure_contrast(primary, background, 4.5)),
        ("command-selected-match", ensure_contrast(primary, hover, 4.5)),
        // Quiet lines: card outlines, dividers, tree guides. Light surfaces need more of the
        // border for the line to read as clearly as in dark.
        ("border-subtle", theme.get("border-default").mix_srgb(background, if dark { 0.55 } else { 0.8 })),
        // Dialogs sit one step above the editor; dark needs a lighter surface to read as raised.
        ("background-raised", if dark { background.mix_srgb(WHITE, 0.94) } else { background }),
        // Row hover: a tint of the text colour, so it shows on any surface.
        ("background-hover", text.alpha(0.07)),
    ]);
    resolve_editor_surfaces(theme, dark);
}

/// The tinted blocks of the editor: code panels and `:::` containers. HackDesk works these out in
/// `plugins/hackdesk.editor/hackmd-preview-theme-sections.ts`.
fn resolve_editor_surfaces(theme: &mut Theme, dark: bool) {
    let muted = theme.get("background-muted");
    let primary = theme.get("primary-default");
    // Dark muted sits below the page, so a tint of it reads as a hole; blocks start a step up.
    let surface = if dark { muted.mix_oklch(theme.get("text-default"), 0.92) } else { muted };
    let tint = |soft: &str, accent: &str, light: f64, in_dark: f64| {
        let accent = theme.get(accent);
        if dark { surface.mix_oklch(accent, in_dark) } else { theme.get(soft).mix_oklch(accent, light) }
    };
    let tints = [
        ("editor-block-surface", surface),
        ("editor-code-panel", surface.mix_oklch(primary, if dark { 0.93 } else { 0.97 })),
        ("editor-container-info", tint("primary-soft", "primary-default", 0.92, 0.83)),
        ("editor-container-success", tint("success-soft", "success-default", 0.92, 0.86)),
        ("editor-container-warning", tint("warning-soft", "warning-default", 0.92, 0.88)),
        ("editor-container-danger", tint("destructive-soft", "destructive-default", 0.93, 0.85)),
    ];
    theme.extend(&tints);
}

/// The contrast between two colours, from 1 to 21, as WCAG defines it.
pub fn contrast(a: Color, b: Color) -> f64 {
    contrast_ratio(a, b)
}
