//! Open tabs and unsaved text on disk, so both are there after the app closes or crashes. No GUI.
//!
//! Each workspace has a folder of its own under `~/.hackdesk/native`: `tabs.json` for its panes and
//! tabs, and one file for each note with unsaved text. HackDesk keeps its own elsewhere, so the two
//! apps never share these.

use hackdesk_vault::hash;
use hackdesk_workspace::{Draft, Workspace as Tabs};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

/// A file with one note's unsaved text.
#[derive(Serialize, Deserialize)]
struct Kept {
    version: u32,
    /// Which note: [`hackdesk_workspace::Tab::draft_key`].
    key: String,
    #[serde(flatten)]
    draft: Draft,
}

const VERSION: u32 = 1;
const TABS: &str = "tabs.json";
const TEMPORARY: &str = "tmp";

pub struct Unsaved {
    folder: PathBuf,
    /// What each file holds, so that only changes are written.
    files: HashMap<PathBuf, String>,
}

impl Unsaved {
    pub fn new(home: &Path) -> Self {
        Self { folder: home.join(".hackdesk").join("native"), files: HashMap::new() }
    }

    /// A workspace's tabs and unsaved text, as they were last kept. A file that cannot be read is put
    /// aside under another name: someone may still repair it.
    pub fn load(&mut self, scope: &str) -> Tabs {
        let folder = self.folder_of(scope);
        let tabs = fs::read_to_string(folder.join(TABS)).unwrap_or_default();
        self.files.insert(folder.join(TABS), tabs.clone());
        let mut unsaved = BTreeMap::new();
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            let is_note = path.extension().is_some_and(|e| e == "json") && !path.ends_with(TABS);
            if !is_note {
                continue;
            }
            let Ok(json) = fs::read_to_string(&path) else { continue };
            match serde_json::from_str::<Kept>(&json) {
                Ok(kept) if kept.version == VERSION => {
                    self.files.insert(path, json);
                    unsaved.insert(kept.key, kept.draft);
                }
                _ => {
                    let _ = fs::rename(&path, path.with_extension("damaged"));
                }
            }
        }
        Tabs::from_json(&tabs, unsaved)
    }

    /// Writes what changed in a workspace since the last time, and removes the text that was saved or
    /// dropped. Text that could not be written stays due for the next time.
    pub fn save(&mut self, scope: &str, tabs: &Tabs) -> io::Result<()> {
        let folder = self.folder_of(scope);
        let mut wanted = HashMap::new();
        for (key, draft) in tabs.drafts() {
            let worth_keeping =
                if key.starts_with("draft:") { draft.is_meaningful() } else { draft.is_edited() };
            if worth_keeping {
                let kept = Kept { version: VERSION, key: key.clone(), draft: draft.clone() };
                let json = serde_json::to_string(&kept).expect("a draft is JSON");
                wanted.insert(folder.join(format!("{}.json", &hash(key)[..32])), json);
            }
        }
        wanted.insert(folder.join(TABS), tabs.to_json());

        for (path, json) in &wanted {
            if self.files.get(path) != Some(json) {
                fs::create_dir_all(&folder)?;
                let temporary = path.with_extension(TEMPORARY);
                write_private(&temporary, json)?;
                fs::rename(&temporary, path)?;
                self.files.insert(path.clone(), json.clone());
            }
        }
        // Text can go from one note to another, so files go only when every other one is written.
        let gone: Vec<PathBuf> = self
            .files
            .keys()
            .filter(|path| path.parent() == Some(&*folder) && !wanted.contains_key(*path))
            .cloned()
            .collect();
        for path in gone {
            match fs::remove_file(&path) {
                Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
                _ => self.files.remove(&path),
            };
        }
        Ok(())
    }

    fn folder_of(&self, scope: &str) -> PathBuf {
        self.folder.join(&hash(scope)[..32])
    }
}

/// Writes a file only this user can read.
fn write_private(path: &Path, text: &str) -> io::Result<()> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(home: &Path) -> Vec<PathBuf> {
        let root = home.join(".hackdesk/native");
        let scopes = fs::read_dir(root).unwrap().map(|e| e.unwrap().path());
        let mut files: Vec<_> =
            scopes.flat_map(|s| fs::read_dir(s).unwrap().map(|e| e.unwrap().path())).collect();
        files.sort();
        files
    }

    #[test]
    fn unsaved_text_comes_back_and_goes_once_it_is_saved() {
        let home = tempfile::tempdir().unwrap();
        let mut unsaved = Unsaved::new(home.path());
        let mut tabs = unsaved.load("vault:/notes");
        tabs.open_draft(Some("Idea"), "some text", None);
        unsaved.save("vault:/notes", &tabs).unwrap();
        unsaved.save("vault:/other", &Tabs::default()).unwrap();
        assert_eq!(files(home.path()).len(), 3);

        let mut again = Unsaved::new(home.path());
        let mut tabs = again.load("vault:/notes");
        let tab = tabs.tabs()[0].clone();
        assert_eq!(tabs.draft(&tab).unwrap().content, "some text");
        assert!(again.load("vault:/other").tabs().is_empty());

        tabs.close(tab.id);
        again.save("vault:/notes", &tabs).unwrap();
        assert_eq!(files(home.path()).len(), 2);
    }

    #[test]
    fn a_damaged_file_is_put_aside() {
        let home = tempfile::tempdir().unwrap();
        let mut unsaved = Unsaved::new(home.path());
        let mut tabs = Tabs::default();
        tabs.open_draft(Some("Idea"), "some text", None);
        unsaved.save("s", &tabs).unwrap();
        let note = files(home.path()).into_iter().find(|p| !p.ends_with(TABS)).unwrap();
        fs::write(&note, "{ not json").unwrap();
        assert!(Unsaved::new(home.path()).load("s").tabs().is_empty());
        assert!(note.with_extension("damaged").exists() && !note.exists());
    }
}
