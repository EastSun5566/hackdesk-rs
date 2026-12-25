//! The menus of notes, folders, panes, the account and the view options, in HackDesk's order.
//! What this port cannot do yet is left out.

use super::{MenuPlace, Workbench};
use crate::assets::Icon;
use crate::dialog::Dialog;
use crate::menu::{Entry, Item};
use crate::palette::Mode;
use crate::settings_dialog::Page;
use crate::tree::Sort;
use gpui::{App, AppContext, Context, Pixels, Point, SharedString, Window};
use hackdesk_workspace::{PaneId, TabId};

impl Workbench {
    fn item(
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
        let on_note = |f: fn(&mut Self, &str, &mut Window, &mut Context<Self>)| {
            let id = id.to_owned();
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| f(this, &id, window, cx)
        };
        let copy = Self::item(
            cx,
            Icon::ClipboardCopy,
            "Copy Content",
            on_note(|this, id, _, cx| {
                this.preview_note(id, cx);
                if let Some(tab) = this.active_tab_id() {
                    this.copy_content(tab, cx);
                }
            }),
        );
        let export = Self::item(
            cx,
            Icon::Download,
            "Export Markdown",
            on_note(|this, id, _, cx| {
                this.preview_note(id, cx);
                if let Some(tab) = this.active_tab_id() {
                    this.export_markdown(tab, cx);
                }
            }),
        );
        let mut entries: Vec<Entry> = vec![copy.into(), Entry::Separator];
        if self.workspace.is_hackmd() {
            entries.push(export.into());
        } else {
            let reveal = Self::item(
                cx,
                Icon::FolderOpen,
                reveal_label(cx),
                on_note(|this, id, _, cx| this.reveal_note_file(id, cx)),
            );
            let duplicate = Self::item(
                cx,
                Icon::CopyPlus,
                "Duplicate Note",
                on_note(|this, id, window, cx| this.duplicate_note(id, window, cx)),
            );
            let rename = Self::item(
                cx,
                Icon::FolderPen,
                "Rename",
                on_note(|this, id, window, cx| {
                    this.start_rename(super::sidebar::Item::Note(id.to_owned()), window, cx)
                }),
            );
            let move_to = Self::item(
                cx,
                Icon::FolderOpen,
                "Move to…",
                on_note(|this, id, window, cx| this.open_palette(Mode::MoveNote(id.to_owned()), window, cx)),
            );
            let delete = Self::item(
                cx,
                Icon::Trash2,
                "Move to Trash",
                on_note(|this, id, window, cx| this.ask_delete(id, window, cx)),
            );
            entries.extend([reveal, duplicate, export, rename, move_to].map(Entry::Item));
            entries.extend([Entry::Separator, delete.destructive().into()]);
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
        if self.workspace.is_hackmd() {
            return;
        }
        let on_folder = |f: fn(&mut Self, &str, &mut Window, &mut Context<Self>)| {
            let id = id.to_owned();
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| f(this, &id, window, cx)
        };
        let entries = vec![
            Self::item(
                cx,
                Icon::FileText,
                "New Note Inside",
                on_folder(|this, id, window, cx| this.new_note_in(id, window, cx)),
            )
            .into(),
            Self::item(
                cx,
                Icon::FolderPlus,
                "New Folder Inside",
                on_folder(|this, id, window, cx| this.ask_new_folder(Some(id), window, cx)),
            )
            .into(),
            Entry::Separator,
            Self::item(
                cx,
                Icon::FolderPen,
                "Rename",
                on_folder(|this, id, window, cx| {
                    this.start_rename(super::sidebar::Item::Folder(id.to_owned()), window, cx)
                }),
            )
            .into(),
            Self::item(
                cx,
                Icon::FolderOpen,
                "Move to…",
                on_folder(|this, id, window, cx| {
                    this.open_palette(Mode::MoveFolder(id.to_owned()), window, cx)
                }),
            )
            .into(),
            Self::item(
                cx,
                Icon::FolderOpen,
                reveal_label(cx),
                on_folder(|this, id, _, cx| this.reveal_folder_file(id, cx)),
            )
            .into(),
            Self::item(
                cx,
                Icon::Trash2,
                "Move to Trash",
                on_folder(|this, id, window, cx| this.ask_delete_folder(id, window, cx)),
            )
            .destructive()
            .into(),
        ];
        self.open_menu(MenuPlace::At(at), entries, window, cx);
    }

    /// The menu of the row over the tree.
    pub(super) fn open_root_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.desk.selected_folder = None;
        let mut entries = vec![self.command_item("new-note", None, cx)];
        if !self.workspace.is_hackmd() {
            entries.push(self.command_item("import-markdown-note", None, cx));
            entries.push(Entry::Separator);
            entries.push(self.command_item("new-folder", None, cx));
        }
        self.open_menu(MenuPlace::At(at), entries, window, cx);
    }

    /// Where to search, and how the notes are sorted.
    pub(super) fn open_view_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.collapsed = false;
        let mut entries = vec![Entry::Label("Search In".into())];
        for (label, here) in [("Workspace", false), ("Current Folder", true)] {
            let choose = Self::handler(cx, move |this, _, cx| {
                this.search_folder_only = here;
                this.refresh_finder(cx);
            });
            entries.push(Item::new(label, choose).checked(here == self.search_folder_only).into());
        }
        entries.extend([Entry::Separator, Entry::Label("Sort".into())]);
        for sort in Sort::ALL {
            let choose = Self::handler(cx, move |this, _, cx| {
                this.sort = sort;
                this.refresh_finder(cx);
            });
            entries.push(Item::new(sort.label(), choose).checked(sort == self.sort).into());
        }
        self.open_menu(MenuPlace::ViewOptions, entries, window, cx);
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
        if hackmd {
            entries.push(self.command_item("open-note-web-editor", None, cx));
        } else {
            entries.push(self.command_item("rename-note", Some("Rename…"), cx));
            entries.push(self.command_item("move-note-to-folder", Some("Move to…"), cx));
            entries.push(self.command_item("reveal-note-in-finder", Some(reveal_label(cx)), cx));
        }
        entries.push(self.command_item("hackdesk.export.markdown", None, cx));
        entries.push(self.command_item("copy-note-content", Some("Copy Content"), cx));
        entries.push(Entry::Separator);
        if hackmd {
            entries.push(self.command_item("copy-note-link", Some("Copy HackMD Link"), cx));
            entries.push(self.command_item("copy-markdown-link", Some("Copy Markdown Link"), cx));
        } else {
            let delete = self.command_item("delete-note", Some("Move to Trash"), cx);
            entries.push(match delete {
                Entry::Item(item) => item.destructive().into(),
                other => other,
            });
        }
        self.open_menu(MenuPlace::Note(pane), entries, window, cx);
    }

    /// The account and settings.
    pub(super) fn open_account_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut entries: Vec<Entry> = Vec::new();
        match self.user.as_ref().map(|u| (u.name.clone(), u.username.clone())) {
            Some((name, username)) => {
                entries.push(Entry::Label(name.into()));
                let url = format!("https://hackmd.io/@{username}");
                let open =
                    Self::item(cx, Icon::UserRound, "HackMD Account", move |_, _, cx| cx.open_url(&url));
                entries.push(open.into());
            }
            None => entries.push(
                Self::item(cx, Icon::LogIn, "Connect HackMD…", |this, window, cx| {
                    this.open_settings(Page::Hackmd, window, cx)
                })
                .into(),
            ),
        }
        entries.push(Entry::Separator);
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
                        this.set_account(None, cx);
                    },
                    window,
                    cx,
                );
            });
            entries.push(sign_out.into());
        }
        self.open_menu(MenuPlace::Account, entries, window, cx);
    }

    /// The app's menu, where the system has no menu bar.
    pub(super) fn open_app_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut entries = Vec::new();
        for group in [
            &["new-note", "new-tab", "save-note", "close-tab"][..],
            &["open-quick-open", "hackdesk.palette.show"],
            &["toggle-navigator", "toggle-key-hints", "toggle-theme"],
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
