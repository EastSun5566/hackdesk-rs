//! hackdesk-rs: an experimental native port of HackDesk on GPUI.
//!
//! The logic lives in workspace crates, re-exported here under their prototype names:
//! - `document` (`hackdesk-document`): the source text, selection and undo. No GUI.
//! - `markdown` (`hackdesk-markdown`): which lines are headings, quotes, code; which ranges are
//!   styled or syntax.
//! - `display` (`hackdesk_markdown::display`): one source line to the text drawn, with syntax
//!   hidden, and offsets both ways.
//! - `search` (`hackdesk-search`): fuzzy ranking and the full-text index.
//! - `vault` (`hackdesk-vault`): Local Vault folders on disk.
//!
//! This crate adds the GPUI parts:
//! - `ai`: the AI providers that are on, and asking them, through `hackdesk-ai`.
//! - `ai_menu`: the menu of what AI can do with a passage.
//! - `assets`: the icons and fonts built into the app.
//! - `completion`: the completion menu's state.
//! - `dialog`: a small modal dialog that asks for text or a confirmation.
//! - `editor`: the GPUI view and element that draw it all and take input.
//! - `finder`: the Note Finder's results.
//! - `hackmd`: the HackMD account and its token, through `hackdesk-hackmd`.
//! - `keymap`: the keys that run commands, from the command table and the settings.
//! - `menu`: a menu beside a button or at the pointer.
//! - `outline`: a note's headings as a tree, to go to them and move their sections.
//! - `palette`: Quick Open and the command palette.
//! - `rich`: Mermaid diagrams and math drawn as pictures.
//! - `settings`: HackDesk's settings file, through `hackdesk-settings`.
//! - `preferences`: choices kept on this computer, beside the settings.
//! - `settings_dialog`: the settings dialog.
//! - `slides`: a note as slides, in its tab or in a window to present them.
//! - `text_field`: a one-line text box.
//! - `theme`: the colours, fonts and sizes every view draws with, from the settings.
//! - `ui`: buttons, inputs, list rows, panels and overlays, styled from the theme.
//! - `tree`: the sidebar's rows, sorted and nested. No GUI.
//! - `unsaved`: open tabs and unsaved text on disk. No GUI.
//! - `web_page`: a web page inside a window, which only slides use.
//! - `workbench`: a window's sidebar, tabs and editors over a Local Vault folder or a HackMD
//!   workspace.

pub use hackdesk_document as document;
pub use hackdesk_markdown as markdown;
pub use hackdesk_markdown::display;
pub use hackdesk_search as search;
pub use hackdesk_vault as vault;

pub mod ai;
pub mod ai_menu;
pub mod assets;
pub mod comments;
pub mod comparison;
pub mod completion;
pub mod dialog;
pub mod editor;
pub mod finder;
pub mod folder_details;
pub mod hackmd;
pub mod hints;
pub mod keymap;
pub mod menu;
pub mod note_dialogs;
pub mod outline;
pub mod palette;
pub mod preferences;
pub mod rich;
pub mod scrollbar;
pub mod settings;
pub mod settings_dialog;
pub mod shortcuts_dialog;
pub mod slides;
pub mod text_field;
pub mod theme;
pub mod tree;
pub mod ui;
pub mod unsaved;
mod web_page;
pub mod workbench;

gpui::actions!(app, [Quit]);

/// Loads the built-in fonts and binds every key. Call it once, before opening a window; icons
/// also need [`assets::Assets`] as the app's asset source.
pub fn init(cx: &mut gpui::App) {
    assets::load_fonts(cx);
    keymap::bind(&Default::default(), &Default::default(), true, cx);
}

/// The keys each view handles itself.
fn bind_view_keys(cx: &mut gpui::App) {
    let quit = if keymap::platform(cx) == keymap::Platform::Mac { "cmd-q" } else { "ctrl-q" };
    cx.bind_keys([gpui::KeyBinding::new(quit, Quit, None)]);
    editor::bind_keys(cx);
    text_field::bind_keys(cx);
    workbench::bind_keys(cx);
    menu::bind_keys(cx);
    ai_menu::bind_keys(cx);
    palette::bind_keys(cx);
    outline::bind_keys(cx);
    dialog::bind_keys(cx);
}
