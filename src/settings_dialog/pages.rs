//! The shorter pages: General, Editor, Vault, HackMD, Plugins and Advanced.

use super::parts::{Section, beside, caption, field, label, radio_list, stacked, switch};
use super::{Page, Reset, SettingsDialog, SettingsDialogEvent};
use crate::assets::Icon;
use crate::hints::Control;
use crate::preferences::{NewTabOpens, Preferences};
use crate::settings::{EditorMode, KeyboardNavigation, Offline, SafeSettings, Settings, Update, VaultChange};
use crate::theme::ActiveTheme;
use crate::ui::{self, ButtonKind};
use gpui::{AnyElement, App, Context, Focusable, FontWeight, SharedString, Window, div, prelude::*, px};
use std::path::Path;

const RELEASES: &str = "https://github.com/EastSun5566/hackdesk-rs/releases";

const FOCUS: &[(bool, &str, Option<&str>)] =
    &[(true, "Focus the editor", None), (false, "Keep current focus", None)];

const EDITOR_MODES: &[(EditorMode, &str, Option<&str>)] = &[
    (EditorMode::Standard, "Standard", None),
    (EditorMode::Emacs, "Emacs", None),
    (EditorMode::Vim, "Vim", None),
    (EditorMode::Helix, "Helix", None),
    (EditorMode::Kakoune, "Kakoune (Experimental)", None),
];

const NEW_TABS: &[(NewTabOpens, &str, Option<&str>)] = &[
    (NewTabOpens::Empty, "Empty page", Some("Opens a new-tab page you can fill from search or recents.")),
    (
        NewTabOpens::Duplicate,
        "Duplicate current note",
        Some("Opens another tab for the note you are viewing."),
    ),
];

/// The question before a reset: its title, what it does, and the button's name.
pub fn reset_question(reset: Reset) -> (&'static str, String, &'static str) {
    let (title, does, button) = match reset.0 {
        Some(Page::General) => {
            ("Reset General settings?", "Puts the window title back to its default.", "Reset General")
        }
        Some(Page::Editor) => (
            "Reset Editor settings?",
            "Puts the editor mode and new-tab behavior back to defaults.",
            "Reset Editor",
        ),
        Some(Page::Shortcuts) => (
            "Reset Shortcuts settings?",
            "Clears custom shortcuts and puts keyboard options back to defaults.",
            "Reset Shortcuts",
        ),
        Some(Page::Appearance) => (
            "Reset Appearance settings?",
            "Puts the theme, code colors, sidebar guides, and status line back to defaults.",
            "Reset Appearance",
        ),
        Some(Page::Ai) => (
            "Reset AI settings?",
            "Turns providers off, clears the default, restores editor options, and deletes custom commands.",
            "Reset AI",
        ),
        Some(Page::Vault) => (
            "Forget the local vault?",
            "Removes the vault path from Settings. Your files stay where they are.",
            "Forget Vault",
        ),
        _ => {
            ("Reset All Settings?", "Resets preferences. You stay signed in to HackMD.", "Reset All Settings")
        }
    };
    (title, format!("{does} Your notes and vault files stay unchanged."), button)
}

/// How many HackMD notes are kept on this computer, and their size.
fn describe_copies(copies: crate::search::Status) -> String {
    let (count, bytes) = (copies.hackmd_notes, copies.hackmd_bytes as f64);
    let notes = if count == 1 { "note" } else { "notes" };
    let size = match bytes / 1024. {
        _ if count == 0 => String::new(),
        kb if kb < 1024. => format!(" · {} KB", kb.round().max(1.)),
        kb => format!(" · {:.1} MB", kb / 1024.),
    };
    format!("{count} HackMD {notes}{size}")
}

impl SettingsDialog {
    /// Puts settings back to their defaults. Folders and tokens stay, except that a reset of the Vault
    /// page forgets the open folder.
    pub fn reset(&mut self, reset: Reset, cx: &mut Context<Self>) {
        let is = |page| reset.0.is_none_or(|p| p == page);
        let defaults = Settings::default();
        let mut update = Update::default();
        let mut preferences = self.preferences.clone();
        let usual = Preferences::default();
        if is(Page::General) {
            self.title.update(cx, |field, cx| field.set_text(defaults.title.clone(), cx));
            update.title = Some(defaults.title);
            update.offline = Some(defaults.offline);
        }
        if is(Page::Editor) {
            update.editor = Some(defaults.editor);
            preferences.new_tab_opens = usual.new_tab_opens;
            preferences.focus_editor_on_open = usual.focus_editor_on_open;
        }
        if is(Page::Shortcuts) {
            update.shortcuts = Some(defaults.shortcuts);
            update.keyboard_navigation = Some(KeyboardNavigation::default());
            preferences.leader_space = usual.leader_space;
            preferences.hold_hints = usual.hold_hints;
        }
        if is(Page::Appearance) {
            self.appearance.show(&defaults.appearance, cx);
            update.appearance = Some(defaults.appearance);
            preferences.code_theme = usual.code_theme;
            preferences.tree_guides = usual.tree_guides;
            preferences.status_line = usual.status_line;
        }
        // As in HackDesk, a reset of all settings leaves AI alone.
        if reset.0 == Some(Page::Ai) {
            update.ai = Some(defaults.ai);
        }
        if reset.0 == Some(Page::Vault) {
            update.vault = Some(VaultChange::ForgetActive);
        }
        self.save(update, cx);
        if preferences != self.preferences {
            self.prefer(|p| *p = preferences, cx);
        }
    }

    /// Puts the saved title back into its box when that was left empty.
    pub(super) fn keep_title(&mut self, window: &Window, cx: &mut Context<Self>) {
        let left = !self.title.focus_handle(cx).is_focused(window);
        if left && self.title.read(cx).text().trim().is_empty() {
            let saved = self.settings.title.clone();
            self.title.update(cx, |field, cx| field.set_text(saved, cx));
        }
    }

    pub(super) fn general(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let empty = self.title.read(cx).text().trim().is_empty();
        let control = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(empty, |d| d.child(caption("Enter a window title.", cx)))
            .child(field(&self.title, None, window, cx));
        vec![
            Section::new("Window")
                .revert(
                    "Reset window title to HackDesk",
                    cx.listener(|this, _, _, cx| {
                        let title = Settings::default().title;
                        this.title.update(cx, |field, cx| field.set_text(title.clone(), cx));
                        this.save(Update { title: Some(title), ..Update::default() }, cx);
                    }),
                )
                .row(stacked("Window title", control, cx))
                .render(cx),
            self.offline(cx),
        ]
    }

    /// Whether the HackMD notes that were opened stay on this computer.
    fn offline(&self, cx: &mut Context<Self>) -> AnyElement {
        const KEEP: &str = "Keep opened HackMD notes offline";
        let this = cx.weak_entity();
        let set = move |keep_hackmd_notes, _: &mut Window, cx: &mut App| {
            let update = Update { offline: Some(Offline { keep_hackmd_notes }), ..Update::default() };
            this.update(cx, |this, cx| this.save(update, cx)).ok();
        };
        let copies = self.copies.unwrap_or_default();
        let any = copies.hackmd_notes > 0;
        let clear = ui::button("clear-copies", "Clear Cached Notes", ButtonKind::Default, cx)
            .when(!any, |b| b.opacity(0.5))
            .when(any, |b| {
                b.control(cx).on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsDialogEvent::ClearCopies)))
            });
        let cached = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .child(label("Cached notes", Some(describe_copies(copies).into()), cx))
            .child(div().flex_none().child(clear));
        Section::new("Offline and search")
            .revert(
                KEEP,
                cx.listener(|this, _, _, cx| {
                    this.save(Update { offline: Some(Offline::default()), ..Update::default() }, cx)
                }),
            )
            .row(switch(KEEP, None, self.settings.offline.keep_hackmd_notes, set, cx))
            .row(cached)
            .render(cx)
    }

    pub(super) fn editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let this = cx.weak_entity();
        let focus = radio_list(
            "note-open-focus",
            FOCUS,
            self.preferences.focus_editor_on_open,
            move |value, _, cx| {
                this.update(cx, |this, cx| this.prefer(|p| p.focus_editor_on_open = value, cx)).ok();
            },
            window,
            cx,
        );
        let this = cx.weak_entity();
        let modes = radio_list(
            "editor-mode",
            EDITOR_MODES,
            self.settings.editor.mode,
            move |mode, _, cx| {
                this.update(cx, |this, cx| this.set_editor_mode(mode, cx)).ok();
            },
            window,
            cx,
        );
        let this = cx.weak_entity();
        let tabs = radio_list(
            "new-tab-opens",
            NEW_TABS,
            self.preferences.new_tab_opens,
            move |value, _, cx| {
                this.update(cx, |this, cx| this.prefer(|p| p.new_tab_opens = value, cx)).ok();
            },
            window,
            cx,
        );
        vec![
            Section::new("When opening a note")
                .revert(
                    "Reset note focus behavior",
                    cx.listener(|this, _, _, cx| this.prefer(|p| p.focus_editor_on_open = true, cx)),
                )
                .flush(focus)
                .render(cx),
            Section::new("Mode")
                .revert(
                    "Reset editor mode to standard",
                    cx.listener(|this, _, _, cx| this.set_editor_mode(EditorMode::Standard, cx)),
                )
                .flush(modes)
                .render(cx),
            Section::new("New tab opens")
                .revert(
                    "Reset new tab behavior to open an empty page",
                    cx.listener(|this, _, _, cx| this.prefer(|p| p.new_tab_opens = NewTabOpens::Empty, cx)),
                )
                .flush(tabs)
                .render(cx),
        ]
    }

    pub(super) fn vault(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let colors = cx.colors().clone();
        let SafeSettings { local_vault, .. } = &self.settings;
        let add = |kind, cx: &mut Context<Self>| {
            ui::button_with_icon("add-folder", Icon::FolderPlus, "Add Folder", kind, cx)
                .control(cx)
                .on_click(cx.listener(|this, _, _, cx| this.pick_folder(cx)))
        };
        if local_vault.vaults.is_empty() {
            let empty = div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.))
                .px(px(24.))
                .py(px(32.))
                .child(ui::icon(Icon::HardDrive, 24, colors.icon_subtle))
                .child(label("No folders added yet.", None, cx))
                .child(add(ButtonKind::Primary, cx));
            return vec![Section::new("Folders").flush(empty).render(cx)];
        }
        let active = local_vault.active_vault_id.as_deref();
        let vaults = local_vault.vaults.clone();
        let rows = vaults.iter().enumerate().map(|(i, vault)| {
            let open = active == Some(vault.id.as_str());
            let name = Path::new(&vault.path)
                .file_name()
                .map_or(vault.path.clone(), |name| name.to_string_lossy().into_owned());
            let (open_id, forget_id, path) = (vault.id.clone(), vault.id.clone(), vault.path.clone());
            let action = |name: &'static str, icon, says: &'static str| {
                ui::icon_button((name, i), icon, 24., 14, true, cx)
                    .control(cx)
                    .focus_visible(ui::ringed(cx))
                    .tooltip(ui::tooltip(says, None))
            };
            let reveal = action("reveal-vault", Icon::FolderOpen, "Open in Finder")
                .on_click(move |_, _, cx| cx.reveal_path(Path::new(&path)));
            let refresh = action("refresh-vault", Icon::RefreshCw, "Refresh Vault")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsDialogEvent::Refresh)));
            let forget = action("forget-vault", Icon::Trash2, "Forget this folder (files stay on disk)")
                .on_click(cx.listener(move |this, _, _, cx| this.forget_vault(&forget_id, cx)));
            let switch = ui::button_with_icon(
                ("open-vault", i),
                Icon::ArrowLeftRight,
                "Switch",
                ButtonKind::Default,
                cx,
            )
            .mr(px(4.))
            .control(cx)
            .on_click(cx.listener(move |this, _, _, cx| this.open_vault(&open_id, cx)));
            let actions = div().flex().flex_none().items_center().gap(px(2.));
            let actions = if open { actions.child(reveal).child(refresh) } else { actions.child(switch) };
            let count = self.note_count.filter(|_| open).map(|count| {
                div().flex_none().child(format!("· {count} {}", if count == 1 { "note" } else { "notes" }))
            });
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .py(px(10.))
                .pl(px(16.))
                .pr(px(10.))
                .child(ui::icon(
                    Icon::HardDrive,
                    16,
                    if open { colors.primary_default } else { colors.icon_subtle },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(div().truncate().font_weight(FontWeight::MEDIUM).child(name))
                                .when(open, |d| d.child(open_badge(cx))),
                        )
                        .child(
                            div()
                                .text_size(cx.theme().xs())
                                .text_color(colors.text_subtle)
                                .flex()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis_start()
                                        .child(SharedString::from(vault.path.clone())),
                                )
                                .children(count),
                        ),
                )
                .child(actions.child(forget))
        });
        let rows: Vec<_> = rows.collect();
        let add = add(ButtonKind::Default, cx);
        vec![Section::new("Folders").action(add).flush_all(rows).render(cx)]
    }

    /// Where the token came from and who it signs in, or how to give one. Tokens are read, never
    /// saved, while HackDesk's own token needs the system keyring.
    pub(super) fn hackmd_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let account = Section::new("Account");
        let account = match &self.hackmd {
            Some(account_info) => {
                let user = match &account_info.user {
                    Some((name, username)) => format!("{name} (@{username})"),
                    None => "Not signed in yet".into(),
                };
                account.row(beside("Signed in as", None, SharedString::from(user), cx)).row(beside(
                    "Token from",
                    None,
                    SharedString::from(account_info.origin.label()),
                    cx,
                ))
            }
            None => account.row(label(
                "No HackMD API token found.",
                Some("Set HACKMD_API_TOKEN, or sign in with hackmd-cli, then restart.".into()),
                cx,
            )),
        };
        vec![account.row(caption("This version reads a token but does not save one.", cx)).render(cx)]
    }

    pub(super) fn plugins(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let row = |text: &'static str| caption(text, cx);
        vec![
            Section::new("Your plugins")
                .row(row("Plugins of your own do not run in this version yet."))
                .render(cx),
            Section::new("Comes with HackDesk")
                .row(row("Backlinks, Command Palette, Editor, Local Vault, Markdown, Outline"))
                .render(cx),
        ]
    }

    pub(super) fn advanced(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let releases = ui::button_with_icon(
            "view-releases",
            Icon::ExternalLink,
            "View Releases",
            ButtonKind::Default,
            cx,
        )
        .control(cx)
        .on_click(|_, _, cx| cx.open_url(RELEASES));
        let reset = ui::button_with_icon(
            "reset-all",
            Icon::CircleAlert,
            "Reset All Settings",
            ButtonKind::DangerOutline,
            cx,
        )
        .control(cx)
        .on_click(cx.listener(|this, _, _, cx| this.ask_reset(None, cx)));
        let version = format!("HackDesk v{}", env!("CARGO_PKG_VERSION"));
        vec![
            Section::new("Version")
                .row(beside(version, Some("Unsigned beta · Manual updates"), releases, cx))
                .render(cx),
            Section::new("Reset")
                .row(beside(
                    "Reset all settings",
                    Some("Restores defaults. You stay signed in to HackMD."),
                    reset,
                    cx,
                ))
                .render(cx),
        ]
    }

    /// A page of something this app cannot do yet.
    pub(super) fn not_ported(
        &mut self,
        title: &'static str,
        text: &'static str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let text = div().text_color(cx.colors().text_subtle).child(text);
        vec![Section::new(title).row(text).render(cx)]
    }
}

/// Marks the folder that is open.
fn open_badge(cx: &Context<SettingsDialog>) -> impl IntoElement + use<> {
    let colors = cx.colors();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .px(px(8.))
        .py(px(2.))
        .rounded_full()
        .bg(colors.background_primary_subtler)
        .text_size(cx.theme().xs())
        .line_height(px(16.))
        .child(ui::icon(Icon::Check, 12, colors.text_default))
        .child("Open")
}
