//! The settings dialog's search: finds controls by name, on every page.

use super::{Page, SettingsDialog};
use crate::theme::{ActiveTheme, Theme};
use gpui::{AnyElement, Context, Window, div, prelude::*, px};

/// A setting the search found, or a whole page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub page: Page,
    /// The section of the page it is in.
    section: usize,
    pub label: String,
}

/// The settings on the pages, by section. Shortcuts are listed apart: they come from the commands.
const SETTINGS: &[(Page, &[&[&str]])] = &[
    (Page::General, &[&["Window title"], &["Keep opened HackMD notes offline", "Clear Cached Notes"]]),
    (
        Page::Editor,
        &[
            &["Focus the editor", "Keep current focus"],
            &["Standard", "Emacs", "Vim", "Helix", "Kakoune (Experimental)"],
            &["Empty page", "Duplicate current note"],
        ],
    ),
    (
        Page::Shortcuts,
        &[
            &[
                "Enable ?, / and Space outside text editing",
                "Show key hints",
                "Space opens the leader menu",
                "Hold ⌘ or Ctrl to show navigation hints",
            ],
            &["Search shortcuts"],
        ],
    ),
    (
        Page::Appearance,
        &[
            &[
                "Light",
                "Dark",
                "System",
                "Theme preset",
                "UI font",
                "UI font size",
                "Editor font",
                "Editor font size",
                "Customize colors",
            ],
            &["Syntax colors"],
            &["Indent guides"],
            &["Status line"],
        ],
    ),
    (Page::Vault, &[&["Add Folder"]]),
    (Page::Hackmd, &[&[]]),
    (Page::Ai, &[&["Codex", "Claude"], &["New command"]]),
    (Page::Dictation, &[&[]]),
    (Page::Plugins, &[&[]]),
    (Page::Advanced, &[&["View Releases"], &["Reset All Settings"]]),
];

/// The settings whose page and name have every word of `query`. A page itself comes first.
pub fn find(query: &str) -> Vec<Found> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let matches = |page: Page, label: &str| {
        let text = format!("{} {label}", page.label()).to_lowercase();
        words.iter().all(|word| text.contains(word))
    };
    let mut found = Vec::new();
    for (page, sections) in SETTINGS {
        let mut add = |section, label: &str| {
            if matches(*page, label) {
                found.push(Found { page: *page, section, label: label.to_owned() });
            }
        };
        add(0, page.label());
        for (i, labels) in sections.iter().enumerate() {
            labels.iter().for_each(|label| add(i, label));
        }
        if *page == Page::Shortcuts {
            for (i, command) in super::shortcuts::listed("") {
                add(sections.len() + i, &format!("Set shortcut for {}", command.name()));
            }
        }
    }
    found
}

impl SettingsDialog {
    /// The names the search shows, with their pages.
    pub fn found(&self) -> &[Found] {
        &self.found
    }

    pub(super) fn look_for(&mut self, cx: &mut Context<Self>) {
        self.found = find(self.search.read(cx).text());
        self.found_selected = 0;
        cx.notify();
    }

    pub(super) fn leave_search(&mut self, cx: &mut Context<Self>) {
        self.search.update(cx, |field, cx| field.set_text("", cx));
        self.look_for(cx);
    }

    /// Shows a setting that was found.
    pub(super) fn go_to(&mut self, index: usize, _: &mut Window, cx: &mut Context<Self>) {
        let Some(found) = self.found.get(index).cloned() else { return };
        self.leave_search(cx);
        if found.page == Page::Shortcuts {
            self.clear_shortcut_filter(cx);
        }
        self.show(found.page, cx);
        if found.section > 0 {
            self.scroll.scroll_to_top_of_item(found.section);
        }
    }

    pub(super) fn render_found(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.colors().clone();
        if self.found.is_empty() {
            return super::parts::caption("No settings found.", cx).into_any_element();
        }
        let rows = self.found.iter().enumerate().map(|(i, found)| {
            let selected = i == self.found_selected;
            div()
                .id(("found", i))
                .flex()
                .flex_col()
                .flex_none()
                .px(px(8.))
                .py(px(6.))
                .rounded(px(Theme::RADIUS_SMALL))
                .when(selected, |d| d.bg(colors.element_bg_hover).text_color(colors.text_emphasize))
                .child(div().truncate().child(found.label.clone()))
                .child(super::parts::caption(found.page.label(), cx).line_height(px(16.)))
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.found_selected != i {
                        this.found_selected = i;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| this.go_to(i, window, cx)))
        });
        div()
            .id("found")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(rows)
            .into_any_element()
    }
}
