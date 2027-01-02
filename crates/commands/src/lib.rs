//! HackDesk's commands: what each is called, its keys, and when it can run. Menus, the command
//! palette, the leader menu, the key hints and the Shortcuts settings all read this one table.
//!
//! - `commands.json` is HackDesk's own table (`src/lib/electron-actions.ts`, the built-in
//!   plugins' commands, and the palette's theme and settings commands).
//! - [`Command::disabled_reason`] and [`Command::label`] answer for a [`Context`], the state of
//!   the window.
//! - [`keys`]: which keys run a command, and how they are written on each platform.
//! - [`leader`], [`hints`] and [`palette`]: what those three show.
//! - [`navigation`]: the codes that lead to each thing in the window while ⌘ is held.
//!
//! `tests/answers.json` holds what HackDesk answers for random contexts.
//!
//! ```
//! use hackdesk_commands::{Context, get};
//! let context = Context { pane_count: 1, open_tab_count: 1, ..Context::default() };
//! assert_eq!(get("toggle-pane-zoom").disabled_reason(&context).as_deref(), Some("Split the editor first."));
//! ```

pub mod hints;
pub mod keys;
pub mod leader;
pub mod navigation;
pub mod palette;

use serde::Deserialize;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;

/// A command's id, such as `new-note`. Settings name commands by it.
pub type Id = &'static str;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Command {
    pub id: String,
    label: String,
    pub description: String,
    pub keywords: Vec<String>,
    /// `create`, `note`, `folder`, `view`, `navigation`, `app`, `account`, `settings`,
    /// `appearance` or `theme`.
    pub category: String,
    /// The part of the window it belongs to: `global`, `workspace`, `navigator`, `editor` or
    /// `inspector`.
    pub scope: String,
    /// The name of its Lucide icon.
    pub icon: String,
    /// The keys it has until the user picks others, such as `mod+alt+arrowright,ctrl+tab`.
    pub keys: Option<String>,
    /// `character` keys work outside text only; `region` and `scroll` keys act on the part of the
    /// window with focus.
    pub keyboard_context: Option<String>,
}

static COMMANDS: LazyLock<Vec<Command>> =
    LazyLock::new(|| serde_json::from_str(include_str!("commands.json")).expect("commands.json"));
static BY_ID: LazyLock<HashMap<&str, &Command>> =
    LazyLock::new(|| COMMANDS.iter().map(|c| (c.id.as_str(), c)).collect());

/// Every command, in the order the palette lists them.
pub fn all() -> &'static [Command] {
    &COMMANDS
}

/// The command named `id`, if there is one.
pub fn find(id: &str) -> Option<&'static Command> {
    BY_ID.get(id).copied()
}

/// The command named `id`. The app only names commands that exist, so an unknown one panics.
pub fn get(id: &str) -> &'static Command {
    find(id).unwrap_or_else(|| panic!("no command named {id}"))
}

/// Something a place that keeps notes can do besides opening and saving them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Feature {
    History,
    Trash,
    Versions,
    Comments,
    Sharing,
    NoteSettings,
    WebLinks,
    FolderOrder,
    FolderDetails,
    /// A note is a file on this computer.
    Files,
    Images,
    NewNotes,
    MoveNotes,
    DeleteNotes,
    NewFolders,
    RenameFolders,
    MoveFolders,
    DeleteFolders,
}

use Feature::*;

/// What HackMD can do.
pub const HACKMD_FEATURES: &[Feature] = &[
    NewNotes,
    MoveNotes,
    DeleteNotes,
    NewFolders,
    RenameFolders,
    MoveFolders,
    DeleteFolders,
    Images,
    History,
    Trash,
    Versions,
    Comments,
    Sharing,
    NoteSettings,
    WebLinks,
    FolderOrder,
    FolderDetails,
];

/// What a Local Vault folder can do.
pub const VAULT_FEATURES: &[Feature] =
    &[NewNotes, MoveNotes, DeleteNotes, NewFolders, RenameFolders, MoveFolders, DeleteFolders, Images, Files];

/// The state of a window that decides which commands can run, and what some are called.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Context {
    /// `standard`, `vim`, `emacs`, `helix` or `kakoune`.
    pub editor_mode: String,
    /// Why the open workspace cannot be used now, such as before HackMD is connected.
    pub workspace_problem: Option<String>,
    pub workspace_features: Vec<Feature>,
    /// Of the place that keeps the selected note.
    pub note_features: Vec<Feature>,
    pub can_start_draft: bool,
    pub can_modify_selected_folder: bool,
    pub selected_note_id: Option<String>,
    pub active_tab_is_draft: bool,
    pub note_dirty: bool,
    pub is_saving_note: bool,
    pub open_tab_count: usize,
    pub active_pane_tab_count: usize,
    pub active_pane_tabs_to_left_count: usize,
    pub active_pane_tabs_to_right_count: usize,
    pub navigation_back_count: usize,
    pub navigation_forward_count: usize,
    pub recently_closed_tab_count: usize,
    pub pane_count: usize,
    /// The active pane fills the editor area while the others wait hidden.
    pub pane_zoomed: bool,
    pub inspector_collapsed: bool,
    pub book_open: bool,
    pub book_contents_hidden: bool,
    pub has_local_vault: bool,
    pub key_hints_visible: bool,
    /// Hack Mode leaves only the note, centred in the window.
    pub hack_mode: bool,
}

/// Each visible pane holds an editor, so the editor area splits into at most this many.
pub const MAX_PANES: usize = 6;

const NOT_AVAILABLE: &str = "Not available in this workspace.";

/// `None` when a command can run, or why it cannot.
type Reason = Option<Cow<'static, str>>;

/// The reason, unless `met`.
fn unless(met: bool, reason: &'static str) -> Reason {
    (!met).then_some(Cow::Borrowed(reason))
}

impl Context {
    fn workspace(&self, feature: Feature) -> Reason {
        if !self.workspace_features.contains(&feature) {
            return Some(NOT_AVAILABLE.into());
        }
        self.workspace_ready()
    }

    fn workspace_ready(&self) -> Reason {
        self.workspace_problem.clone().map(Cow::Owned)
    }

    fn note(&self) -> Reason {
        unless(self.selected_note_id.is_some(), "Select a note first.")
    }

    fn note_with(&self, feature: Feature) -> Reason {
        self.note().or_else(|| unless(self.note_features.contains(&feature), NOT_AVAILABLE))
    }

    /// For what is read from, or changed in, the place that keeps the note.
    fn note_online(&self, feature: Feature) -> Reason {
        self.note_with(feature).or_else(|| self.workspace_ready())
    }

    fn folder(&self, feature: Feature) -> Reason {
        unless(self.can_modify_selected_folder, "Select a folder first.")
            .or_else(|| unless(self.workspace_features.contains(&feature), NOT_AVAILABLE))
    }

    fn open_tab(&self) -> Reason {
        unless(self.open_tab_count > 0, "Open a note tab first.")
    }

    fn book(&self) -> Reason {
        unless(self.book_open, "Open a book first.")
    }

    fn several_panes(&self, reason: &'static str) -> Reason {
        unless(self.pane_count > 1, reason)
    }
}

impl Command {
    /// What the command is called whatever the state of the window.
    pub fn name(&self) -> &str {
        &self.label
    }

    /// What the command is called now, such as "Hide Key Hints".
    pub fn label(&self, context: &Context) -> &str {
        match self.id.as_str() {
            "toggle-book-contents" if context.book_contents_hidden => "Show Book Contents",
            "toggle-book-contents" => "Hide Book Contents",
            "toggle-pane-zoom" if context.pane_zoomed => "Restore Panes",
            "toggle-pane-zoom" => "Zoom Pane",
            "toggle-hack-mode" if context.hack_mode => "Leave Hack Mode",
            "toggle-hack-mode" => "Enter Hack Mode",
            "toggle-key-hints" if context.key_hints_visible => "Hide Key Hints",
            "toggle-key-hints" => "Show Key Hints",
            "change-local-vault" if context.has_local_vault => "Change Local Vault…",
            "change-local-vault" => "Open Local Folder…",
            _ => &self.label,
        }
    }

    /// Why the command cannot run now, or `None` when it can.
    pub fn disabled_reason(&self, c: &Context) -> Reason {
        match self.id.as_str() {
            "new-note" => (!c.can_start_draft).then(|| c.workspace(NewNotes)).flatten(),
            "new-folder" => c.workspace(NewFolders),
            "rename-folder" => c.folder(RenameFolders),
            "delete-folder" => c.folder(DeleteFolders),
            "save-note" => c.note().filter(|_| !c.active_tab_is_draft).or_else(|| {
                unless(!c.is_saving_note, "The note is already saving.")
                    .or_else(|| unless(c.note_dirty, "No unsaved note changes."))
            }),
            "ai-assist" | "close-tab" => c.open_tab(),
            "attach-image" => c.note_with(Images),
            "import-markdown-note" | "new-note-from-template" => c.workspace(NewNotes),
            "open-note-web-editor" | "copy-note-link" | "copy-markdown-link" => c.note_with(WebLinks),
            "show-note-versions" => c.note_online(Versions),
            "save-as-template" => {
                c.note().or_else(|| c.workspace(NewNotes)).or_else(|| c.workspace(NewFolders))
            }
            "rename-note" => c.open_tab().or_else(|| {
                unless(
                    c.selected_note_id.is_some(),
                    "Save the draft first; its first line becomes the title.",
                )
            }),
            "duplicate-note" => c.note().or_else(|| c.workspace(NewNotes)),
            "move-note-to-folder" => c.note_online(MoveNotes),
            "reveal-note-in-finder" => c.note_with(Files),
            "note-settings" => c.note_online(NoteSettings),
            "share-note" => c.note_online(Sharing),
            "delete-note" => c.note_with(DeleteNotes),
            "toggle-book-contents" | "close-book" => c.book(),
            "close-other-tabs" => c
                .open_tab()
                .or_else(|| unless(c.active_pane_tab_count > 1, "Open another tab in this pane first.")),
            "close-tabs-to-right" | "move-tab-right" => c.open_tab().or_else(|| {
                unless(c.active_pane_tabs_to_right_count > 0, "No tabs to the right in this pane.")
            }),
            "move-tab-left" => c.open_tab().or_else(|| {
                unless(c.active_pane_tabs_to_left_count > 0, "No tabs to the left in this pane.")
            }),
            "reopen-last-closed-tab" => {
                unless(c.recently_closed_tab_count > 0, "No recently closed note tabs.")
            }
            "split-pane-right" | "split-pane-down" => c.open_tab().or_else(|| {
                unless(c.pane_count < MAX_PANES, "The editor holds up to 6 panes. Close one first.")
            }),
            "toggle-pane-zoom" | "equalize-panes" => c.several_panes("Split the editor first."),
            "move-tab-to-other-pane" => {
                c.open_tab().or_else(|| c.several_panes("Split the editor before moving tabs between panes."))
            }
            "focus-next-tab" | "focus-previous-tab" => {
                unless(c.open_tab_count > 1, "Open another tab first.")
            }
            "focus-next-pane"
            | "focus-previous-pane"
            | "focus-pane-left"
            | "focus-pane-down"
            | "focus-pane-up"
            | "focus-pane-right" => c.several_panes("Split the editor before switching panes."),
            "set-editor-mode-standard" => self.other_mode(c, "standard", "Standard"),
            "set-editor-mode-emacs" => self.other_mode(c, "emacs", "Emacs"),
            "set-editor-mode-vim" => self.other_mode(c, "vim", "Vim"),
            "set-editor-mode-helix" => self.other_mode(c, "helix", "Helix"),
            "set-editor-mode-kakoune" => self.other_mode(c, "kakoune", "Kakoune"),
            "refresh" => c.workspace_ready(),
            "navigate-back" => unless(c.navigation_back_count > 0, "No previous note location."),
            "navigate-forward" => unless(c.navigation_forward_count > 0, "No next note location."),
            "go-history" => c.workspace(History),
            "show-trash" => c.workspace(Trash),
            "reveal-vault-in-finder" => unless(c.has_local_vault, "Open a local folder first."),
            "focus-inspector" => {
                c.note().or_else(|| unless(!c.inspector_collapsed, "Open Note Details first."))
            }
            "find-in-note"
            | "dictate"
            | "open-as-book"
            | "present-note"
            | "copy-note-content"
            | "previous-chapter"
            | "next-chapter"
            | "toggle-inspector"
            | "focus-editor"
            | "hackdesk.export.markdown"
            | "hackdesk.outline.view"
            | "hackdesk.slides.view" => c.note(),
            _ => None,
        }
    }

    fn other_mode(&self, c: &Context, mode: &str, name: &str) -> Reason {
        (c.editor_mode == mode).then(|| format!("{name} editor mode is already active.").into())
    }
}
