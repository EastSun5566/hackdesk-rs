//! The menus of notes, folders, panes and the account, in HackDesk's order.
//! What this port cannot do yet is left out.

use super::sidebar::Item as Row;
use super::{MenuPlace, Workbench};
use crate::assets::Icon;
use crate::dialog::Dialog;
use crate::menu::{Entry, Item};
use crate::palette::Mode;
use crate::settings_dialog::Page;
use crate::tree::TreeItems;
use gpui::{App, AppContext, Context, Pixels, Point, SharedString, Window};
use hackdesk_workspace::{PaneId, TabId};

impl Workbench {
    pub(super) fn item(
        cx: &mut Context<Self>,
        icon: Icon,
        label: impl Into<SharedString>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Item {
        Item::new(label, Self::handler(cx, f)).icon(icon)
    }

    /// A menu item for a command, with its icon, keys and whether it can run now.
    fn command_item(&self, id: &'static str, label: Option<&'static str>, cx: &mut Context<Self>) -> Entry {
        let command = hackdesk_commands::get(id);
        let context = self.command_context(cx);
        let label = label.map_or_else(|| command.label(&context).to_owned(), str::to_owned);
        let icon = Icon::named(&command.icon).unwrap_or(Icon::Command);
        Self::item(cx, icon, label, move |this, window, cx| this.run(id, window, cx))
            .keys(self.keys(id, cx))
            .enabled(command.disabled_reason(&context).is_none())
            .into()
    }

    /// A note's menu in the sidebar.
    pub(super) fn open_note_menu(
        &mut self,
        id: &str,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open_selection_menu(&Row::Note(id.to_owned()), at, window, cx) {
            return;
        }
        type Act = fn(&mut Workbench, &str, &mut Window, &mut Context<Workbench>);
        let item = |icon, label: &'static str, act: Act, cx: &mut Context<Self>| {
            let id = id.to_owned();
            Self::item(cx, icon, label, move |this, window, cx| act(this, &id, window, cx))
        };
        // These commands are about the open note.
        fn on_open(
            command: &'static str,
        ) -> impl Fn(&mut Workbench, &str, &mut Window, &mut Context<Workbench>) {
            move |this, id, window, cx| {
                this.preview_note(id, cx);
                this.run(command, window, cx);
            }
        }
        let mut entries: Vec<Entry> = Vec::new();
        let hackmd = self.workspace.is_hackmd();
        if hackmd {
            let open: Act = |this, id, window, cx| on_open("open-note-web-editor")(this, id, window, cx);
            let link: Act = |this, id, window, cx| on_open("copy-note-link")(this, id, window, cx);
            let markdown: Act = |this, id, window, cx| on_open("copy-markdown-link")(this, id, window, cx);
            entries.push(item(Icon::FileText, "Open in HackMD", open, cx).into());
            entries.push(item(Icon::Copy, "Copy HackMD Link", link, cx).into());
            entries.push(item(Icon::Copy, "Copy Markdown Link", markdown, cx).into());
        }
        let copy: Act = |this, id, window, cx| on_open("copy-note-content")(this, id, window, cx);
        entries.push(item(Icon::ClipboardCopy, "Copy Content", copy, cx).into());
        if !hackmd {
            let id = id.to_owned();
            let copy = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                this.copy_as_files(&TreeItems::note(&id), cx)
            };
            entries.push(self.copy_item("Copy File", copy, cx).into());
        }
        entries.push(Entry::Separator);
        if !hackmd {
            let reveal: Act = |this, id, _, cx| this.reveal_note_file(id, cx);
            entries.push(item(Icon::FolderOpen, reveal_label(cx), reveal, cx).into());
        }
        let duplicate: Act = |this, id, window, cx| this.duplicate_note(id, window, cx);
        entries.push(item(Icon::CopyPlus, "Duplicate Note", duplicate, cx).into());
        let export: Act = |this, id, window, cx| on_open("hackdesk.export.markdown")(this, id, window, cx);
        entries.push(item(Icon::Download, "Export Markdown", export, cx).into());
        let history = self.shows_history();
        let results = self.lists_results(cx) && !history;
        if (results || history) && self.find_note(id).is_some_and(|n| n.folder.is_some()) {
            let show: Act = |this, id, window, cx| {
                let folder = this.find_note(id).and_then(|n| n.folder.clone());
                this.sidebar.panel = None;
                this.clear_search(cx);
                this.preview_note(id, cx);
                this.show_folder(folder.as_deref(), window, cx);
            };
            entries.push(item(Icon::FolderOpen, "Show in Folder", show, cx).into());
        }
        let rename: Act = match results {
            true => |this, id, window, cx| this.ask_rename(id, window, cx),
            false => |this, id, window, cx| this.start_rename(Row::Note(id.to_owned()), window, cx),
        };
        entries.push(item(Icon::FolderPen, "Rename", rename, cx).into());
        let move_to: Act =
            |this, id, window, cx| this.open_palette(Mode::Move(TreeItems::note(id)), window, cx);
        entries.push(item(Icon::FolderOpen, "Move to…", move_to, cx).into());
        entries.push(Entry::Separator);
        if history {
            let remove: Act = |this, id, _, cx| this.remove_from_history(id, cx);
            entries.push(item(Icon::ListX, "Remove from History", remove, cx).into());
        } else {
            let delete: Act = |this, id, window, cx| this.ask_delete(id, window, cx);
            entries.push(item(Icon::Trash2, self.delete_label(), delete, cx).destructive().into());
        }
        self.open_menu(MenuPlace::At(at), entries, window, cx);
    }

    /// A folder's menu in the sidebar.
    pub(super) fn open_folder_menu(
        &mut self,
        id: &str,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open_selection_menu(&Row::Folder(id.to_owned()), at, window, cx) {
            return;
        }
        type Act = fn(&mut Workbench, &str, &mut Window, &mut Context<Workbench>);
        let item = |icon, label: &'static str, act: Act, cx: &mut Context<Self>| {
            let id = id.to_owned();
            Self::item(cx, icon, label, move |this, window, cx| act(this, &id, window, cx))
        };
        let note: Act = |this, id, window, cx| this.new_note_in(id, window, cx);
        let folder: Act = |this, id, window, cx| this.ask_new_folder(Some(id), window, cx);
        let rename: Act = |this, id, window, cx| this.start_rename(Row::Folder(id.to_owned()), window, cx);
        let edit: Act = |this, id, window, cx| this.ask_rename_folder(id, window, cx);
        let move_to: Act =
            |this, id, window, cx| this.open_palette(Mode::Move(TreeItems::folder(id)), window, cx);
        let reveal: Act = |this, id, _, cx| this.reveal_folder_file(id, cx);
        let delete: Act = |this, id, window, cx| this.ask_delete_folder(id, window, cx);
        let hackmd = self.workspace.is_hackmd();
        let mut entries: Vec<Entry> = vec![
            item(Icon::FileText, "New Note Inside", note, cx).into(),
            item(Icon::FolderPlus, "New Folder Inside", folder, cx).into(),
            Entry::Separator,
            item(Icon::FolderPen, "Rename", rename, cx).into(),
        ];
        if hackmd {
            entries.push(item(Icon::FolderPen, "Edit Folder", edit, cx).into());
        }
        entries.push(item(Icon::FolderOpen, "Move to…", move_to, cx).into());
        if !hackmd {
            let id = id.to_owned();
            let copy = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                this.copy_as_files(&TreeItems::folder(&id), cx)
            };
            entries.push(self.copy_item("Copy Folder", copy, cx).into());
            entries.push(item(Icon::FolderOpen, reveal_label(cx), reveal, cx).into());
        }
        entries.push(item(Icon::Trash2, self.delete_label(), delete, cx).destructive().into());
        self.open_menu(MenuPlace::At(at), entries, window, cx);
    }

    fn delete_label(&self) -> &'static str {
        if self.workspace.is_hackmd() { "Delete" } else { "Move to Trash" }
    }

    /// The menu of the row over the tree.
    pub(super) fn open_root_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.desk.selected_folder = None;
        let import = Self::item(cx, Icon::Upload, "Import Markdown Note…", |this, window, cx| {
            this.run("import-markdown-note", window, cx)
        });
        let folder = Self::item(cx, Icon::FolderPlus, "New Folder", |this, window, cx| {
            this.ask_new_folder(None, window, cx)
        });
        let note = self.command_item("new-note", None, cx);
        let template = self.command_item("new-note-from-template", None, cx);
        self.open_menu(
            MenuPlace::Root(at),
            vec![note, template, import.into(), Entry::Separator, folder.into()],
            window,
            cx,
        );
    }

    /// The menu of the empty space under the tree.
    pub(super) fn open_blank_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.desk.selected_folder = None;
        let note =
            Self::item(cx, Icon::FileText, "New Note", |this, window, cx| this.run("new-note", window, cx));
        let folder = Self::item(cx, Icon::FolderPlus, "New Folder", |this, window, cx| {
            this.ask_new_folder(None, window, cx)
        });
        self.open_menu(MenuPlace::At(at), vec![note.into(), folder.into()], window, cx);
    }

    /// What to do with a pane and its tabs. Commands act on the pane once it is the active one.
    pub(super) fn open_pane_menu(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        self.desk.tabs.focus_pane(pane);
        self.settle(cx);
        let mut entries = vec![
            self.command_item("split-pane-right", Some("Split Right"), cx),
            self.command_item("split-pane-down", Some("Split Down"), cx),
        ];
        if self.desk.tabs.panes().len() > 1 {
            entries.push(self.command_item("toggle-pane-zoom", None, cx));
            entries.push(self.command_item("equalize-panes", None, cx));
        }
        entries.push(Entry::Separator);
        if self.desk.tabs.panes().len() > 1 {
            entries.push(self.command_item("move-tab-to-other-pane", None, cx));
        }
        entries.extend(["move-tab-left", "move-tab-right"].map(|id| self.command_item(id, None, cx)));
        entries.push(Entry::Separator);
        entries.extend(
            ["close-other-tabs", "close-tabs-to-right", "reopen-last-closed-tab"]
                .map(|id| self.command_item(id, None, cx)),
        );
        self.open_menu(MenuPlace::Pane(pane), entries, window, cx);
    }

    /// A tab's own menu.
    pub(super) fn open_tab_menu(
        &mut self,
        tab: TabId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pane) = self.desk.tabs.pane_of(tab).map(|p| p.id) else { return };
        self.desk.tabs.select(pane, tab);
        self.settle(cx);
        let entries = vec![
            self.command_item("close-tab", None, cx),
            self.command_item("close-other-tabs", None, cx),
            self.command_item("close-tabs-to-right", None, cx),
            Entry::Separator,
            self.command_item("split-pane-right", Some("Split Right"), cx),
            self.command_item("split-pane-down", Some("Split Down"), cx),
            Entry::Separator,
            self.command_item("move-tab-left", None, cx),
            self.command_item("move-tab-right", None, cx),
        ];
        self.open_menu(MenuPlace::At(at), entries, window, cx);
    }

    /// The ⋯ menu of the note a pane shows.
    pub(super) fn open_note_actions(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        self.desk.tabs.focus_pane(pane);
        self.settle(cx);
        let hackmd = self.workspace.is_hackmd();
        let mut entries = Vec::new();
        entries.push(self.command_item("rename-note", Some("Rename…"), cx));
        if hackmd {
            entries.push(self.command_item("open-note-web-editor", None, cx));
            entries.push(self.command_item("note-settings", None, cx));
            entries.push(self.command_item("share-note", Some("Share…"), cx));
            entries.push(self.command_item("show-note-versions", Some("Version History…"), cx));
        }
        entries.push(self.command_item("save-as-template", None, cx));
        entries.push(self.command_item("present-note", None, cx));
        entries.push(self.command_item("open-as-book", None, cx));
        if !hackmd {
            entries.push(self.command_item("reveal-note-in-finder", Some(reveal_label(cx)), cx));
        }
        let uploading = self.desk.tabs.active_tab().map(|tab| tab.id).filter(|tab| self.is_uploading(*tab));
        entries.push(match uploading {
            Some(tab) => Self::item(cx, Icon::LoaderCircle, "Cancel Image Upload", move |this, _, cx| {
                this.cancel_uploads(tab, cx)
            })
            .busy()
            .into(),
            None => self.command_item("attach-image", Some("Attach Image…"), cx),
        });
        if self.ai.read(cx).provider().is_some() {
            entries.push(self.command_item("ai-assist", Some("Ask AI…"), cx));
        }
        entries.push(self.command_item("hackdesk.export.markdown", None, cx));
        entries.push(self.command_item("copy-note-content", Some("Copy Content"), cx));
        entries.push(Entry::Separator);
        if hackmd {
            entries.push(self.command_item("copy-note-link", Some("Copy HackMD Link"), cx));
            entries.push(self.command_item("copy-markdown-link", Some("Copy Markdown Link"), cx));
            entries.push(Entry::Separator);
        }
        let delete = self.command_item("delete-note", Some(self.delete_label()), cx);
        entries.push(match delete {
            Entry::Item(item) => item.destructive().into(),
            other => other,
        });
        self.open_menu(MenuPlace::Note(pane), entries, window, cx);
    }

    /// The account and settings.
    pub(super) fn open_account_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut entries: Vec<Entry> = Vec::new();
        match &self.user {
            Some(user) => {
                let url = format!("https://hackmd.io/@{}", user.username);
                let profile = Item::new(user.name.clone(), move |_, cx| cx.open_url(&url));
                let profile = profile.account(self.user_avatar(user), format!("@{}", user.username));
                entries.extend([profile.external().into(), Entry::Separator]);
                let settings = |_: &mut Window, cx: &mut gpui::App| cx.open_url("https://hackmd.io/settings");
                entries.push(Item::new("HackMD Account", settings).icon(Icon::UserCog).external().into());
            }
            None => entries.extend([
                Self::item(cx, Icon::LogIn, "Connect HackMD…", |this, window, cx| {
                    this.open_settings(Page::Hackmd, window, cx)
                })
                .into(),
                Entry::Separator,
            ]),
        }
        entries.push(self.command_item("open-settings", Some("Settings…"), cx));
        if self.account.is_some() {
            let sign_out = Self::item(cx, Icon::LogOut, "Sign Out", |this, window, cx| {
                let detail = "Removes the saved token from this computer. Your notes on HackMD and in your vault stay as they are.";
                let dialog = cx.new(|cx| Dialog::confirm("Sign out of HackMD?", detail, "Sign Out", cx));
                this.open_dialog(
                    dialog,
                    |this, _, _, cx| {
                        this.switch_workspace(crate::hackmd::Workspace::Local, cx);
                        this.other_desks.retain(|scope, _| !scope.starts_with("hackmd:"));
                        // The notes kept for offline reading were this account's.
                        this.clear_copies(cx);
                        this.set_account(None, cx);
                    },
                    window,
                    cx,
                );
            });
            entries.extend([Entry::Separator, sign_out.into()]);
        }
        self.open_menu(MenuPlace::Account, entries, window, cx);
        if let Some(menu) = &self.menu {
            menu.menu.update(cx, |menu, _| menu.set_width(256.));
        }
    }

    /// The app's menu, where the system has no menu bar.
    pub(super) fn open_app_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut entries = Vec::new();
        for group in [
            &["new-note", "new-tab", "save-note", "close-tab"][..],
            &["open-quick-open", "hackdesk.palette.show"],
            &["toggle-navigator", "toggle-hack-mode", "toggle-key-hints", "toggle-theme"],
            &["change-local-vault", "open-settings"],
        ] {
            entries.extend(group.iter().map(|id| self.command_item(id, None, cx)));
            entries.push(Entry::Separator);
        }
        entries.push(Item::new("Quit HackDesk", |_, cx| cx.quit()).icon(Icon::LogOut).into());
        self.open_menu(MenuPlace::App, entries, window, cx);
    }
}

/// What the system calls its file manager.
fn reveal_label(cx: &App) -> &'static str {
    if Workbench::is_mac(cx) { "Reveal in Finder" } else { "Reveal in File Manager" }
}
