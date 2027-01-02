//! Choices about how the app behaves on this computer, in `~/.hackdesk/native/preferences.json`.
//!
//! HackDesk keeps these in its web view's storage, apart from its settings file, so this app cannot
//! share them. Everything the two apps do share is in [`crate::settings`].

use crate::finder::View;
use crate::hackmd::Workspace;
use crate::theme::CodeTheme;
use crate::tree::TagOrder;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::{fs, io};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Preferences {
    /// Opening a note gives its editor the keyboard; otherwise that stays where it was.
    pub focus_editor_on_open: bool,
    pub new_tab_opens: NewTabOpens,
    /// Space opens the leader menu outside text.
    pub leader_space: bool,
    /// Holding ⌘ (Ctrl elsewhere) shows codes that lead to things.
    pub hold_hints: bool,
    /// The lines that show how deep a row of the sidebar's tree is.
    pub tree_guides: bool,
    /// The bar at the bottom of the window.
    pub status_line: bool,
    pub code_theme: CodeTheme,
    /// Files and folders whose names start with a dot.
    pub hidden_files: bool,
    /// Notes outside any folder are grouped by their first tag, where notes have tags.
    pub tag_groups: bool,
    pub tag_order: TagOrder,
    pub closed_tags: BTreeSet<String>,
    /// The workspace last shown.
    pub workspace: Option<Workspace>,
    /// How each workspace's notes are listed.
    pub views: BTreeMap<String, View>,
    /// The notes each HackMD account took out of its history, by note id.
    pub removed_from_history: BTreeMap<String, BTreeSet<String>>,
}

/// What New Tab opens while a note is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NewTabOpens {
    #[default]
    Empty,
    Duplicate,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            focus_editor_on_open: true,
            new_tab_opens: NewTabOpens::Empty,
            leader_space: true,
            hold_hints: true,
            tree_guides: true,
            status_line: true,
            code_theme: CodeTheme::Theme,
            hidden_files: false,
            tag_groups: true,
            tag_order: TagOrder::default(),
            closed_tags: BTreeSet::new(),
            workspace: None,
            views: BTreeMap::new(),
            removed_from_history: BTreeMap::new(),
        }
    }
}

fn file(home: &Path) -> PathBuf {
    home.join(".hackdesk").join("native").join("preferences.json")
}

impl Preferences {
    /// The preferences saved in `home`, or the defaults if there are none that can be read.
    pub fn load(home: &Path) -> Self {
        let json = fs::read_to_string(file(home)).unwrap_or_default();
        serde_json::from_str(&json).unwrap_or_default()
    }

    pub fn save(&self, home: &Path) -> io::Result<()> {
        let (path, json) = (file(home), serde_json::to_string_pretty(self)?);
        fs::create_dir_all(path.parent().expect("a folder in home"))?;
        // Written aside first, so a crash never leaves half a file.
        let temporary = path.with_extension("tmp");
        fs::write(&temporary, json)?;
        fs::rename(&temporary, &path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_come_back_as_they_were_saved() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(Preferences::load(home.path()), Preferences::default());
        let changed =
            Preferences { tree_guides: false, code_theme: CodeTheme::Github, ..Preferences::default() };
        changed.save(home.path()).unwrap();
        assert_eq!(Preferences::load(home.path()), changed);
    }

    #[test]
    fn a_file_that_lacks_or_breaks_a_choice_reads_as_the_default() {
        let home = tempfile::tempdir().unwrap();
        Preferences::default().save(home.path()).unwrap();
        fs::write(file(home.path()), r#"{"statusLine": false}"#).unwrap();
        let read = Preferences::load(home.path());
        assert!(!read.status_line && read.tree_guides);
        fs::write(file(home.path()), "{").unwrap();
        assert_eq!(Preferences::load(home.path()), Preferences::default());
    }
}
