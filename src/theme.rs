//! The colours, fonts and text sizes the app draws with.
//!
//! Colours are semantic tokens named after HackDesk's CSS variables (`--text-default` is
//! `text_default`, and so on), so a view asks for "the subtle text colour", not for a hex value.
//! The values come from `hackdesk-theme`, which has HackDesk's presets and custom colours. Views
//! read them with `cx.colors()`, and fonts and sizes with `cx.theme()` ([`ActiveTheme`]).
//!
//! [`apply`] builds the [`Theme`] from the settings' appearance: the preset, custom colours,
//! light or dark, fonts and sizes. Every window redraws with it.
//!
//! ```
//! use hackdesk_rs::settings::Appearance;
//! use hackdesk_rs::theme::Theme;
//! let theme = Theme::new(&Appearance::default(), false);
//! assert_ne!(theme.colors.text_default, theme.colors.background_default);
//! assert_eq!(f32::from(theme.sm()), 14.);
//! ```

use crate::markdown::Block;
use crate::settings::{Appearance, ThemeMode, ThemePreset};
use gpui::{App, Global, Hsla, Pixels, Rgba, SharedString, WindowAppearance, px};
use hackdesk_theme::{Color, CustomSeed};
use std::sync::LazyLock;

fn hsla(color: Color) -> Hsla {
    let c = |v: u8| f32::from(v) / 255.;
    Rgba { r: c(color.r), g: c(color.g), b: c(color.b), a: color.a as f32 }.into()
}

/// Makes [`Colors`]: the tokens every preset sets, then the ones that are the same in all of
/// them, with their light and dark values.
macro_rules! colors {
    (
        tokens { $($(#[$doc:meta])* $token:ident,)* }
        fixed { $($(#[$fixed_doc:meta])* $fixed:ident: $light:literal / $dark:literal,)* }
    ) => {
        /// Every colour the app uses, by what it is for.
        #[derive(Clone, Debug, PartialEq)]
        pub struct Colors {
            /// Whether these are dark colours, for pictures drawn outside GPUI (diagrams, math).
            pub dark: bool,
            $($(#[$doc])* pub $token: Hsla,)*
            $($(#[$fixed_doc])* pub $fixed: Hsla,)*
        }

        impl Colors {
            fn new(tokens: &hackdesk_theme::Theme, dark: bool) -> Self {
                Self {
                    dark,
                    $($token: hsla(tokens.get(&stringify!($token).replace('_', "-"))),)*
                    $($fixed: hsla(Color::hex(if dark { $dark } else { $light })),)*
                }
            }
        }
    };
}

colors! {
    tokens {
        /// Body text.
        text_default,
        /// Secondary text: placeholders, hints, folder names.
        text_subtle,
        /// The editor's card and dialogs.
        background_default,
        /// The chrome around the editor: sidebar, tab bar.
        background_muted,
        /// Menus and popovers.
        background_raised,
        /// A row under the pointer.
        background_hover,
        background_selected,
        /// The chosen row: the open note, the current page.
        background_selected_solid,
        /// The dimmed backdrop behind a dialog.
        background_overlay,
        border_default,
        border_bold,
        /// Quiet lines: card outlines, dividers, tree guides.
        border_subtle,
        /// Links, list markers, the caret.
        primary_default,
        primary_soft,
        /// The fill of a primary button, a checkbox or a switch.
        primary_solid,
        primary_solid_hover,
        /// Text on a primary button.
        primary_solid_foreground,
        focus_ring,
        success_default,
        success_soft,
        warning_default,
        warning_soft,
        /// Errors, and the fill of a destructive button.
        destructive_default,
        destructive_soft,
        destructive_hover,
        /// Text on a destructive button.
        destructive_foreground,
        icon_default,
        icon_subtle,
        /// A button or a menu item under the pointer.
        element_bg_hover,
        element_border_hover,
        link_text_default,
        link_text_hover,
        command_item_title,
        command_item_meta,
        command_item_match,
        command_placeholder,
        command_selected_title,
        command_selected_meta,
        command_selected_match,
        /// Tables and other blocks in a note.
        editor_block_surface,
        /// Code blocks and inline code.
        editor_code_panel,
        editor_container_info,
        editor_container_success,
        editor_container_warning,
        editor_container_danger,
        code_keyword,
        code_string,
        code_number,
        code_comment,
        code_type,
        code_function,
        code_property,
        code_regexp,
        code_escape,
        code_operator,
        code_variable,
        code_invalid,
    }
    fixed {
        /// Text that stands out: the hovered or chosen item.
        text_emphasize: 0x27272a / 0xf4f4f5,
        /// Text that steps back: shortcuts in menus.
        text_subtler: 0xa1a1aa / 0x71717a,
        icon_subtlest: 0xe4e4e7 / 0x52525b,
        element_bg_disabled: 0xe4e4e7 / 0x303036,
        element_text_disabled: 0xa1a1aa / 0x71717a,
        element_border_disabled: 0xa1a1aa / 0x71717a,
    }
}

impl Colors {
    /// HackDesk's default theme, in light or dark.
    pub fn standard(dark: bool) -> Self {
        Theme::new(&Appearance::default(), dark).colors
    }

    /// Selected text in the editor.
    pub fn selection(&self) -> Hsla {
        self.primary_default.opacity(0.24)
    }

    /// `==mark==`, a highlighter.
    pub fn mark(&self) -> Hsla {
        self.warning_default.opacity(0.24)
    }

    /// A container's fill, by its variant name.
    pub fn container(&self, variant: &str) -> Hsla {
        match variant {
            "success" => self.editor_container_success,
            "warning" => self.editor_container_warning,
            "danger" => self.editor_container_danger,
            "spoiler" => self.editor_block_surface,
            _ => self.editor_container_info,
        }
    }

    /// An alert's edge, by its variant name.
    pub fn alert(&self, variant: &str) -> Hsla {
        match variant {
            "tip" => self.success_default,
            "warning" => self.warning_default,
            "caution" => self.destructive_default,
            _ => self.primary_default,
        }
    }
}

/// The theme in use, kept as a GPUI global. Without one, the app draws in the default light theme.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub colors: Colors,
    pub ui_font: SharedString,
    pub editor_font: SharedString,
    pub code_font: SharedString,
    /// The UI's text size; the others scale from it.
    ui_size: f32,
    /// A note's body text size; headings and code scale from it.
    pub editor_size: f32,
}

impl Global for Theme {}

impl Theme {
    /// How far each level of a quote is indented.
    pub const QUOTE_INDENT: f32 = 16.;
    /// Corner radii: menus, controls, and the cards that hold content.
    pub const RADIUS_SMALL: f32 = 4.;
    pub const RADIUS: f32 = 6.;
    pub const RADIUS_LARGE: f32 = 8.;

    pub fn new(appearance: &Appearance, dark: bool) -> Self {
        let color = |hex: &Option<String>| hex.as_deref().and_then(Color::parse);
        let seed = &appearance.custom_seed;
        let seed = CustomSeed {
            neutral: color(&seed.neutral),
            primary: color(&seed.primary),
            success: color(&seed.success),
            warning: color(&seed.warning),
            destructive: color(&seed.destructive),
        };
        let typography = &appearance.typography;
        Self {
            colors: Colors::new(&hackdesk_theme::resolve(preset_id(appearance.preset_id), dark, &seed), dark),
            ui_font: first_family(&typography.ui_font_stack),
            editor_font: first_family(&typography.editor_font_stack),
            code_font: "Source Code Pro".into(),
            ui_size: typography.ui_font_size as f32,
            editor_size: typography.editor_font_size as f32,
        }
    }

    /// Key caps and other tiny labels: 10 px at the default size.
    pub fn xxs(&self) -> Pixels {
        px(self.ui_size * 10. / 14.)
    }

    /// Hints and metadata: 12 px.
    pub fn xs(&self) -> Pixels {
        px(self.ui_size * 12. / 14.)
    }

    /// Menus and the palette: 13 px, as macOS menus are.
    pub fn menu(&self) -> Pixels {
        px(self.ui_size * 13. / 14.)
    }

    /// The UI's text: 14 px.
    pub fn sm(&self) -> Pixels {
        px(self.ui_size)
    }

    /// Dialog titles: 16 px.
    pub fn base(&self) -> Pixels {
        px(self.ui_size * 16. / 14.)
    }

    /// Page titles: 18 px.
    pub fn lg(&self) -> Pixels {
        px(self.ui_size * 18. / 14.)
    }

    /// The font size of a line's block. Headings are bigger, code smaller.
    pub fn font_size(&self, block: Block) -> f32 {
        let scale = match block {
            Block::Heading(1) => 1.464,
            Block::Heading(2) => 1.232,
            Block::Heading(3) => 1.05,
            Block::Code | Block::Fence => 0.88,
            _ => 1.,
        };
        self.editor_size * scale
    }
}

/// A preset's id, as settings write it.
pub fn preset_id(preset: ThemePreset) -> &'static str {
    match preset {
        ThemePreset::HackmdNeo => "hackmd-neo",
        ThemePreset::Solarized => "solarized",
        ThemePreset::Catppuccin => "catppuccin",
        ThemePreset::Dracula => "dracula",
        ThemePreset::Gruvbox => "gruvbox",
        ThemePreset::Noctis => "noctis",
    }
}

/// The first font family of a CSS-style list: `"SF Pro Text", sans-serif` is SF Pro Text. The
/// system falls back by itself for characters the font lacks.
fn first_family(stack: &str) -> SharedString {
    let first = stack.split(',').next().unwrap_or_default().trim().trim_matches(['"', '\'']);
    match first {
        "" | "sans-serif" | "Inter Variable" => "Inter".into(),
        "system-ui" | "-apple-system" => ".SystemUIFont".into(),
        "Source Code Pro Variable" | "monospace" | "ui-monospace" => "Source Code Pro".into(),
        family => family.to_owned().into(),
    }
}

/// Whether a theme mode is dark. System follows `system`, the OS's appearance.
pub fn is_dark(mode: ThemeMode, system: WindowAppearance) -> bool {
    match mode {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        ThemeMode::System => matches!(system, WindowAppearance::Dark | WindowAppearance::VibrantDark),
    }
}

/// Uses the theme `appearance` describes and redraws every window, if anything changed. Call it
/// when the setting or the OS's appearance changes.
pub fn apply(appearance: &Appearance, cx: &mut App) {
    let theme = Theme::new(appearance, is_dark(appearance.theme, cx.window_appearance()));
    if cx.try_global::<Theme>() != Some(&theme) {
        cx.set_global(theme);
        cx.refresh_windows();
    }
}

static DEFAULT: LazyLock<Theme> = LazyLock::new(|| Theme::new(&Appearance::default(), false));

/// Reads the theme from any context: `cx.colors().text_subtle`, `cx.theme().xs()`.
pub trait ActiveTheme {
    fn theme(&self) -> &Theme;

    fn colors(&self) -> &Colors {
        &self.theme().colors
    }
}

impl ActiveTheme for App {
    fn theme(&self) -> &Theme {
        self.try_global::<Theme>().unwrap_or(&DEFAULT)
    }
}
