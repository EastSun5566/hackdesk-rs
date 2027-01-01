//! What each command does here, and whether it can run now.
//!
//! The command table (`hackdesk-commands`) has every HackDesk command. [`AVAILABLE`] lists the ones
//! this port can run; menus, the palette and the leader menu leave out the rest.

use super::{ToastKind, Workbench};
use crate::hackmd::Workspace;
use crate::keymap;
use crate::palette::Mode;
use crate::preferences::NewTabOpens;
use crate::settings::{EditorMode, KeyboardNavigation, ThemeMode, ThemePreset, Update};
use crate::settings_dialog::Page;
use crate::tree::TreeItems;
use gpui::{App, Context, Window};
use hackdesk_commands::hints::Place;
use hackdesk_commands::keys::{Overrides, shown};
use hackdesk_commands::{HACKMD_FEATURES, VAULT_FEATURES};
use hackdesk_workspace::Direction;

/// The commands this port can run.
const AVAILABLE: &[&str] = &[
    "open-leader-menu",
    "focus-next-region",
    "focus-previous-region",
    "new-tab",
    "new-note",
    "new-note-from-template",
    "save-as-template",
    "attach-image",
    "ai-assist",
    "new-folder",
    "rename-folder",
    "delete-folder",
    "save-note",
    "import-markdown-note",
    "open-note-web-editor",
    "rename-note",
    "duplicate-note",
    "move-note-to-folder",
    "reveal-note-in-finder",
    "copy-note-link",
    "copy-markdown-link",
    "copy-note-content",
    "delete-note",
    "close-tab",
    "close-other-tabs",
    "close-tabs-to-right",
    "reopen-last-closed-tab",
    "move-tab-left",
    "move-tab-right",
    "split-pane-right",
    "split-pane-down",
    "toggle-pane-zoom",
    "equalize-panes",
    "move-tab-to-other-pane",
    "focus-next-tab",
    "focus-previous-tab",
    "focus-next-pane",
    "focus-previous-pane",
    "focus-pane-left",
    "focus-pane-down",
    "focus-pane-up",
    "focus-pane-right",
    "go-history",
    "show-trash",
    "show-note-versions",
    "share-note",
    "note-settings",
    "open-settings",
    "open-settings.general",
    "open-settings.editor",
    "open-settings.shortcuts",
    "open-settings.appearance",
    "open-settings.vault",
    "open-settings.hackmd",
    "open-settings.ai",
    "open-settings.dictation",
    "open-settings.plugins",
    "open-settings.advanced",
    "show-keyboard-shortcuts",
    "scroll-half-page-up",
    "scroll-half-page-down",
    "toggle-theme",
    "set-editor-mode-standard",
    "set-editor-mode-emacs",
    "set-editor-mode-vim",
    "set-editor-mode-helix",
    "set-editor-mode-kakoune",
    "open-quick-open",
    "toggle-navigator",
    "toggle-hack-mode",
    "toggle-inspector",
    "toggle-key-hints",
    "refresh",
    "search-notes",
    "show-view-options",
    "navigate-back",
    "navigate-forward",
    "change-local-vault",
    "reveal-vault-in-finder",
    "clear-offline-copies",
    "focus-workspace",
    "focus-navigator",
    "focus-editor",
    "find-in-note",
    "hackdesk.export.markdown",
    "hackdesk.palette.show",
    super::views::OUTLINE,
    super::views::SLIDES,
    "present-note",
    "open-as-book",
    "toggle-book-contents",
    "close-book",
    "previous-chapter",
    "next-chapter",
    "use-theme-mode.light",
    "use-theme-mode.dark",
    "use-theme-mode.system",
    "use-theme.hackmd-neo",
    "use-theme.solarized",
    "use-theme.catppuccin",
    "use-theme.dracula",
    "use-theme.gruvbox",
    "use-theme.noctis",
];

/// Whether this port can run the command at all.
pub fn is_available(id: &str) -> bool {
    AVAILABLE.contains(&id)
}

impl Workbench {
    /// The state that decides which commands can run.
    pub(super) fn command_context(&self, _: &App) -> hackdesk_commands::Context {
        let tabs = &self.desk.tabs;
        let active = tabs.active_tab();
        let pane = tabs.active_pane();
        let at = pane.tabs.iter().position(|t| Some(*t) == pane.active).unwrap_or(0);
        let hackmd = self.workspace.is_hackmd();
        let features = if hackmd { HACKMD_FEATURES } else { VAULT_FEATURES };
        let has_workspace = hackmd || self.root.is_some();
        hackdesk_commands::Context {
            editor_mode: match self.editor_mode() {
                EditorMode::Standard => "standard",
                EditorMode::Emacs => "emacs",
                EditorMode::Vim => "vim",
                EditorMode::Helix => "helix",
                EditorMode::Kakoune => "kakoune",
            }
            .into(),
            workspace_problem: (!has_workspace).then(|| "Choose a local folder first.".into()),
            workspace_features: features.to_vec(),
            note_features: features.to_vec(),
            can_start_draft: has_workspace,
            can_modify_selected_folder: self.desk.selected_folder.is_some(),
            selected_note_id: self.active_note_id(),
            active_tab_is_draft: active.is_some_and(|t| t.is_draft()),
            note_dirty: active.is_some_and(|t| self.desk.is_dirty(t)),
            is_saving_note: active.is_some_and(|t| self.desk.is_saving(t)),
            open_tab_count: tabs.tabs().len(),
            active_pane_tab_count: pane.tabs.len(),
            active_pane_tabs_to_left_count: at,
            active_pane_tabs_to_right_count: pane.tabs.len().saturating_sub(at + 1),
            navigation_back_count: tabs.can_go_back().into(),
            navigation_forward_count: tabs.can_go_forward().into(),
            recently_closed_tab_count: tabs.recently_closed().len(),
            pane_count: tabs.panes().len(),
            pane_zoomed: tabs.zoomed().is_some(),
            hack_mode: self.hack_mode,
            inspector_collapsed: !self.details_open(),
            book_open: self.book().is_some(),
            book_contents_hidden: self.book().is_some_and(|book| book.hidden),
            has_local_vault: self.root.is_some(),
            key_hints_visible: self.keyboard_navigation().key_hints_visible,
        }
    }

    pub(super) fn shortcut_overrides(&self) -> Overrides {
        self.settings.as_ref().map(|s| s.saved().shortcuts.clone()).unwrap_or_default()
    }

    pub(super) fn keyboard_navigation(&self) -> KeyboardNavigation {
        self.settings.as_ref().map(|s| s.saved().keyboard_navigation.clone()).unwrap_or_default()
    }

    /// A command's first keys, as menus and tooltips show them.
    pub(super) fn keys(&self, id: &str, cx: &App) -> Option<String> {
        let characters = self.keyboard_navigation().character_shortcuts_enabled;
        let command = hackdesk_commands::get(id);
        let keys = shown(command, &self.shortcut_overrides(), characters, keymap::platform(cx))?;
        keys.split(", ").next().map(str::to_owned)
    }

    /// Why a command cannot run now, or `None` when it can.
    pub(super) fn disabled(&self, id: &str, cx: &App) -> Option<String> {
        hackdesk_commands::get(id).disabled_reason(&self.command_context(cx)).map(|r| r.into_owned())
    }

    /// Runs a command, or says why it cannot run now.
    pub fn run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // Keys do not reach past an open dialog.
        let dialogs =
            [self.dialog.is_some(), self.settings_dialog.is_some(), self.shortcuts_dialog.is_some()];
        if dialogs.contains(&true) || self.note_dialog.is_some() {
            return;
        }
        if !is_available(id) {
            return self.notice(ToastKind::Info, "This command is not in this version yet.", cx);
        }
        if let Some(reason) = self.disabled(id, cx) {
            // Keys pressed with nothing to act on are not worth a word.
            if id != "save-note" && id != "close-tab" {
                self.notice(ToastKind::Info, reason, cx);
            }
            return;
        }
        let active = self.active_tab_id();
        match id {
            "show-keyboard-shortcuts" => self.open_shortcuts(window, cx),
            "scroll-half-page-up" => self.scroll_half_page(-1., window, cx),
            "scroll-half-page-down" => self.scroll_half_page(1., window, cx),
            "open-leader-menu" => self.open_leader(window, cx),
            "focus-next-region" => self.focus_region(1, window, cx),
            "focus-previous-region" => self.focus_region(-1, window, cx),
            "new-tab" => {
                if self.preferences.new_tab_opens == NewTabOpens::Duplicate {
                    self.desk.tabs.duplicate_tab(None);
                    return self.after_tab_change(window, cx);
                }
                self.desk.tabs.open_blank(None);
                self.settle(cx);
                window.focus(&self.tabs_focus, cx);
            }
            "new-note" => self.new_draft(window, cx),
            "new-note-from-template" => self.pick_template(window, cx),
            "show-note-versions" => self.open_versions(window, cx),
            "share-note" => self.open_share(window, cx),
            "note-settings" => self.open_note_settings(window, cx),
            "ai-assist" => self.ask_ai(window, cx),
            "new-folder" => self.ask_new_folder(None, window, cx),
            "rename-folder" => {
                if let Some(folder) = self.desk.selected_folder.clone() {
                    self.ask_rename_folder(&folder, window, cx);
                }
            }
            "delete-folder" => {
                if let Some(folder) = self.desk.selected_folder.clone() {
                    self.ask_delete_folder(&folder, window, cx);
                }
            }
            "import-markdown-note" => self.import_markdown(cx),
            "rename-note" => {
                if let Some(id) = self.active_note_id() {
                    self.ask_rename(&id, window, cx);
                }
            }
            "duplicate-note" => {
                if let Some(id) = self.active_note_id() {
                    self.duplicate_note(&id, window, cx);
                }
            }
            "move-note-to-folder" => {
                if let Some(id) = self.active_note_id() {
                    self.open_palette(Mode::Move(TreeItems::note(&id)), window, cx);
                }
            }
            "reveal-note-in-finder" => {
                if let Some(id) = self.active_note_id() {
                    self.reveal_note_file(&id, cx);
                }
            }
            "open-note-web-editor" => self.open_on_hackmd(cx),
            "copy-note-link" => self.copy_link(false, cx),
            "copy-markdown-link" => self.copy_link(true, cx),
            "delete-note" => {
                if let Some(id) = self.active_note_id() {
                    self.ask_delete(&id, window, cx);
                }
            }
            "open-settings" => self.open_settings(Page::General, window, cx),
            "toggle-theme" => {
                let mode = if cx.global::<crate::theme::Theme>().colors.dark {
                    ThemeMode::Light
                } else {
                    ThemeMode::Dark
                };
                self.use_theme_mode(mode, cx);
            }
            "set-editor-mode-standard" => self.use_editor_mode(EditorMode::Standard, cx),
            "set-editor-mode-emacs" => self.use_editor_mode(EditorMode::Emacs, cx),
            "set-editor-mode-vim" => self.use_editor_mode(EditorMode::Vim, cx),
            "set-editor-mode-helix" => self.use_editor_mode(EditorMode::Helix, cx),
            "set-editor-mode-kakoune" => self.use_editor_mode(EditorMode::Kakoune, cx),
            "open-quick-open" => self.open_palette(Mode::QuickOpen, window, cx),
            "hackdesk.palette.show" => self.open_palette(Mode::Commands, window, cx),
            "toggle-navigator" if self.hack_mode => self.show_sidebar(),
            "toggle-navigator" => {
                self.sidebar.collapsed = !self.sidebar.collapsed;
                if self.sidebar.collapsed && !self.editor_is_focused(window, cx) {
                    self.focus_content(window, cx);
                }
            }
            "toggle-hack-mode" => {
                self.hack_mode = !self.hack_mode;
                if self.hack_mode {
                    self.say_how_to_undo(id, "Hack Mode", "leave", cx);
                    if !self.editor_is_focused(window, cx) {
                        self.focus_content(window, cx);
                    }
                }
            }
            "toggle-inspector" => {
                let pane = self.desk.tabs.active_pane().id;
                self.toggle_details(pane, window, cx);
            }
            "toggle-key-hints" => {
                let navigation = self.keyboard_navigation();
                let visible = !navigation.key_hints_visible;
                let navigation = KeyboardNavigation { key_hints_visible: visible, ..navigation };
                self.save_settings(
                    Update { keyboard_navigation: Some(navigation), ..Default::default() },
                    cx,
                );
            }
            "refresh" => match self.workspace {
                Workspace::Local => self.rescan(cx),
                _ => self.load_notes(cx),
            },
            "search-notes" => self.search_notes(window, cx),
            "show-view-options" => self.open_view_options(window, cx),
            "navigate-back" | "navigate-forward" => {
                match id {
                    "navigate-back" => self.desk.tabs.go_back(),
                    _ => self.desk.tabs.go_forward(),
                }
                self.after_tab_change(window, cx);
            }
            "change-local-vault" => self.choose_vault(cx),
            "reveal-vault-in-finder" => {
                if let Some(root) = &self.root {
                    cx.reveal_path(root);
                }
            }
            "clear-offline-copies" => self.ask_to_clear_copies(window, cx),
            "focus-workspace" => self.open_switcher(window, cx),
            "focus-navigator" => {
                self.show_sidebar();
                self.sidebar.leave_search();
                self.sidebar.take_keyboard(true);
                window.focus(&self.focus_handle, cx);
            }
            "go-history" => {
                self.open_panel_for(id, window, cx);
                window.focus(&self.focus_handle, cx);
            }
            "show-trash" => self.open_panel_for(id, window, cx),
            "focus-editor" => self.focus_content(window, cx),
            super::views::OUTLINE | super::views::SLIDES => self.toggle_view(id, window, cx),
            "present-note" => self.present_note(window, cx),
            "open-as-book" => self.open_as_book(cx),
            "toggle-book-contents" => self.toggle_book_contents(cx),
            "close-book" => self.close_book(cx),
            "previous-chapter" => self.open_adjacent_chapter(-1, window, cx),
            "next-chapter" => self.open_adjacent_chapter(1, window, cx),
            "find-in-note" => {
                self.leave_view(window, cx);
                if let Some(editor) = self.active_editor().cloned() {
                    editor.update(cx, |editor, cx| editor.find(window, cx));
                }
            }
            "focus-next-tab" | "focus-previous-tab" => {
                self.desk.tabs.step_tab(if id == "focus-next-tab" { 1 } else { -1 });
                self.after_tab_change(window, cx);
            }
            "reopen-last-closed-tab" => {
                self.desk.tabs.reopen_closed();
                self.after_tab_change(window, cx);
            }
            "split-pane-right" | "split-pane-down" => {
                let direction = if id == "split-pane-right" { Direction::Right } else { Direction::Down };
                self.desk.tabs.split(direction, None);
                self.after_tab_change(window, cx);
            }
            "toggle-pane-zoom" => {
                self.desk.tabs.toggle_zoom(None);
                if self.desk.tabs.zoomed().is_some() {
                    self.say_how_to_undo(id, "Pane zoomed", "restore", cx);
                }
                self.settle(cx);
            }
            "equalize-panes" => {
                self.desk.tabs.equalize(None);
                self.settle(cx);
            }
            "move-tab-to-other-pane" => {
                self.desk.tabs.move_to_next_pane(None);
                self.after_tab_change(window, cx);
            }
            "focus-next-pane" | "focus-previous-pane" => {
                self.desk.tabs.focus_next_pane(if id == "focus-next-pane" { 1 } else { -1 });
                self.after_tab_change(window, cx);
            }
            "focus-pane-left" | "focus-pane-right" | "focus-pane-up" | "focus-pane-down" => {
                self.desk.tabs.focus_towards(match id {
                    "focus-pane-left" => Direction::Left,
                    "focus-pane-right" => Direction::Right,
                    "focus-pane-up" => Direction::Up,
                    _ => Direction::Down,
                });
                self.after_tab_change(window, cx);
            }
            "use-theme-mode.light" => self.use_theme_mode(ThemeMode::Light, cx),
            "use-theme-mode.dark" => self.use_theme_mode(ThemeMode::Dark, cx),
            "use-theme-mode.system" => self.use_theme_mode(ThemeMode::System, cx),
            "use-theme.hackmd-neo" => self.use_theme(ThemePreset::HackmdNeo, cx),
            "use-theme.solarized" => self.use_theme(ThemePreset::Solarized, cx),
            "use-theme.catppuccin" => self.use_theme(ThemePreset::Catppuccin, cx),
            "use-theme.dracula" => self.use_theme(ThemePreset::Dracula, cx),
            "use-theme.gruvbox" => self.use_theme(ThemePreset::Gruvbox, cx),
            "use-theme.noctis" => self.use_theme(ThemePreset::Noctis, cx),
            _ => {
                if let Some(page) = id.strip_prefix("open-settings.").and_then(Page::from_id) {
                    return self.open_settings(page, window, cx);
                }
                let Some(tab) = active else { return };
                match id {
                    "save-note" => self.save(tab, cx),
                    "attach-image" => self.choose_image(tab, cx),
                    "save-as-template" => self.save_as_template(tab, cx),
                    "copy-note-content" => self.copy_content(tab, cx),
                    "hackdesk.export.markdown" => self.export_markdown(tab, cx),
                    "close-tab" => self.close_tab(tab, window, cx),
                    "close-other-tabs" => self.close_other_tabs(tab, window, cx),
                    "close-tabs-to-right" => self.close_tabs_to_right(tab, window, cx),
                    "move-tab-left" => self.shift_tab(tab, -1, cx),
                    "move-tab-right" => self.shift_tab(tab, 1, cx),
                    _ => {}
                }
            }
        }
        cx.notify();
    }

    /// Call after a command changed the active tab: shows it, and gives it the keyboard unless the
    /// tab bar has it.
    pub(super) fn after_tab_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settle(cx);
        if !self.tabs_focus.is_focused(window) || self.active_editor().is_some() {
            self.focus_content(window, cx);
        }
    }

    fn use_theme_mode(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        let Some(settings) = &self.settings else { return };
        let appearance = crate::settings::Appearance { theme: mode, ..settings.saved().appearance.clone() };
        self.save_settings(Update { appearance: Some(appearance), ..Default::default() }, cx);
    }

    fn use_editor_mode(&mut self, mode: EditorMode, cx: &mut Context<Self>) {
        let editor = Some(crate::settings::Editor { mode });
        self.save_settings(Update { editor, ..Default::default() }, cx);
    }

    fn use_theme(&mut self, preset_id: ThemePreset, cx: &mut Context<Self>) {
        let Some(settings) = &self.settings else { return };
        let appearance = crate::settings::Appearance { preset_id, ..settings.saved().appearance.clone() };
        self.save_settings(Update { appearance: Some(appearance), ..Default::default() }, cx);
    }

    /// Moves the keyboard between the sidebar, the tab bar and the note.
    /// Scrolls the part of the window that has the keyboard by half its height.
    fn scroll_half_page(&mut self, direction: f32, window: &Window, cx: &mut Context<Self>) {
        let pane = self.desk.tabs.active_pane().id;
        let handle = match self.place(window, cx) {
            Place::Navigator => self.sidebar.scroll_handle(),
            Place::Inspector => match self.details.get(&pane) {
                Some(details) => details.scroll.clone(),
                None => return,
            },
            _ => match self.desk.tabs.active_tab().and_then(|tab| self.desk.outline(tab)) {
                Some(outline) => outline.read(cx).scroll_handle().clone(),
                None => return,
            },
        };
        let offset = handle.offset();
        let by = handle.bounds().size.height / 2. * direction;
        handle.set_offset(gpui::point(offset.x, (offset.y - by).clamp(-handle.max_offset().y, gpui::px(0.))));
        cx.notify();
    }

    /// Says what the window shows now, and which keys bring the rest back.
    fn say_how_to_undo(&mut self, id: &str, what: &str, undo: &str, cx: &mut Context<Self>) {
        let text = match self.keys(id, cx) {
            Some(keys) => format!("{what} · Press {keys} to {undo}"),
            None => what.to_owned(),
        };
        self.notice(ToastKind::Info, text, cx);
    }

    fn focus_region(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let mut regions = Vec::new();
        if !self.hack_mode {
            if !self.sidebar.collapsed {
                regions.push(self.focus_handle.clone());
            }
            regions.push(self.tabs_focus.clone());
        }
        regions.extend(self.content_focus(cx));
        let pane = self.desk.tabs.active_pane().id;
        regions.extend(self.details.get(&pane).map(|d| d.focus.clone()));
        if regions.is_empty() {
            return;
        }
        let at = regions.iter().position(|r| r.is_focused(window)).unwrap_or(0);
        let next = (at as isize + step).rem_euclid(regions.len() as isize) as usize;
        self.sidebar.take_keyboard(regions[next] == self.focus_handle);
        window.focus(&regions[next], cx);
    }
}
