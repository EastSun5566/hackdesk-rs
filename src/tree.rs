//! The sidebar's tree: folders and notes, sorted and nested into rows. No GUI.
//!
//! Folders keep the order their workspace gives them and come before the notes beside them; notes
//! follow the sort chosen in the view options. A Local Vault and a HackMD workspace both turn into
//! a [`Tree`], so the sidebar does not know which one it shows.

use crate::hackmd::{self, FolderOrder, FolderPath, Permission, folders::FolderNode};
use crate::vault::{Snapshot, compare_names};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub parent: Option<String>,
    /// The code points of an emoji shown as its icon, such as `1F4C1`, on HackMD.
    pub icon: Option<String>,
    /// The icon's colour, such as `#2F80ED`, on HackMD.
    pub color: Option<String>,
    pub description: Option<String>,
}

impl Folder {
    /// The emoji shown as the folder's icon.
    ///
    /// ```
    /// use hackdesk_rs::tree::Folder;
    /// let icon = |icon: &str| Folder { icon: Some(icon.into()), ..Folder::default() }.emoji();
    /// assert_eq!(icon("1F4C1").as_deref(), Some("📁"));
    /// assert_eq!(icon("folder"), None);
    /// ```
    pub fn emoji(&self) -> Option<String> {
        let point = |hex: &str| {
            let valid = (4..=6).contains(&hex.len()) && hex.chars().all(|c| c.is_ascii_hexdigit());
            u32::from_str_radix(hex, 16).ok().filter(|_| valid).and_then(char::from_u32)
        };
        self.icon.as_deref()?.split('-').map(point).collect()
    }

    /// The icon's colour, as red, green, blue and alpha.
    pub fn rgba(&self) -> Option<u32> {
        parse_color(self.color.as_deref()?)
    }
}

/// Reads a colour such as `#2F80ED` or `#fff`, as red, green, blue and alpha.
///
/// ```
/// use hackdesk_rs::tree::parse_color;
/// assert_eq!(parse_color("#2F80ED"), Some(0x2F80EDFF));
/// assert_eq!(parse_color("#fff"), Some(0xFFFFFFFF));
/// assert_eq!(parse_color("blue"), None);
/// ```
pub fn parse_color(color: &str) -> Option<u32> {
    let hex = color.strip_prefix('#').filter(|hex| hex.chars().all(|c| c.is_ascii_hexdigit()))?;
    let full: String = match hex.len() {
        3 | 4 => hex.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => hex.to_owned(),
        _ => return None,
    };
    let value = u32::from_str_radix(&full, 16).ok()?;
    Some(if full.len() == 6 { value << 8 | 0xFF } else { value })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    pub id: String,
    pub title: String,
    pub folder: Option<String>,
    /// Milliseconds since 1970.
    pub updated_at: Option<i64>,
    pub created_at: Option<i64>,
    pub kind: NoteKind,
    pub tags: Vec<String>,
    /// Who may read and write it, on HackMD.
    pub permissions: Option<Permissions>,
    /// What a search finds it by besides its title and folder.
    pub words: String,
    /// All that HackMD says of it, for a note there.
    pub hackmd: Option<Arc<hackmd::Note>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Permissions {
    pub read: Permission,
    pub write: Permission,
}

impl Note {
    /// The tag the note is grouped under; "" without one.
    pub fn first_tag(&self) -> &str {
        self.tags.iter().map(|tag| tag.trim()).find(|tag| !tag.is_empty()).unwrap_or_default()
    }
}

/// What a note opens as. Lists show it as the note's icon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoteKind {
    #[default]
    Note,
    Slides,
    Book,
}

/// How notes are sorted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Sort {
    #[default]
    UpdatedNewest,
    UpdatedOldest,
    TitleAToZ,
    TitleZToA,
    CreatedNewest,
}

impl Sort {
    pub const ALL: [Self; 5] =
        [Self::UpdatedNewest, Self::UpdatedOldest, Self::TitleAToZ, Self::TitleZToA, Self::CreatedNewest];

    pub fn label(self) -> &'static str {
        match self {
            Self::UpdatedNewest => "Recently updated",
            Self::UpdatedOldest => "Oldest updated",
            Self::TitleAToZ => "Title A-Z",
            Self::TitleZToA => "Title Z-A",
            Self::CreatedNewest => "Created newest",
        }
    }

    /// Notes with the same time go by title, and those with the same title by time.
    pub fn compare(self, a: &Note, b: &Note) -> Ordering {
        let titles = || compare_names(&a.title, &b.title);
        let updated = |n: &Note| n.updated_at.unwrap_or(0);
        let created = |n: &Note| n.created_at.unwrap_or(0);
        let newest = || updated(b).cmp(&updated(a));
        match self {
            Self::UpdatedNewest => newest().then_with(titles),
            Self::UpdatedOldest => newest().reverse().then_with(titles),
            Self::TitleAToZ => titles().then_with(newest),
            Self::TitleZToA => titles().reverse().then_with(newest),
            Self::CreatedNewest => created(b).cmp(&created(a)).then_with(titles),
        }
    }
}

/// How groups of notes with the same tag are sorted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TagOrder {
    Name,
    /// By each group's newest note.
    #[default]
    UpdatedNewest,
    UpdatedOldest,
}

impl TagOrder {
    pub const ALL: [Self; 3] = [Self::Name, Self::UpdatedNewest, Self::UpdatedOldest];

    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Tag A-Z",
            Self::UpdatedNewest => "Recently updated",
            Self::UpdatedOldest => "Oldest updated",
        }
    }
}

/// How to group the notes outside any folder by their first tag.
#[derive(Clone, Copy, Debug)]
pub struct TagGroups<'a> {
    pub order: TagOrder,
    /// The tags whose groups are closed; "" is the group of notes without one.
    pub closed: &'a BTreeSet<String>,
}

/// A row of the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// 0 at the top level.
    pub depth: usize,
    pub label: String,
    pub kind: RowKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowKind {
    Folder {
        id: String,
        open: bool,
        /// Whether there is nothing to open.
        empty: bool,
    },
    /// The notes outside any folder whose first tag is `tag`; "" for those without one.
    Tag {
        tag: String,
        open: bool,
        count: usize,
    },
    Note {
        id: String,
        updated_at: Option<i64>,
    },
}

/// The folder at the top level whose notes are templates.
pub const TEMPLATES: &str = "Templates";

/// A note to start new notes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    pub id: String,
    pub title: String,
    /// Its folder inside [`TEMPLATES`]: "Work / Weekly", or "".
    pub place: String,
}

/// A workspace's folders and notes.
#[derive(Clone, Debug, Default)]
pub struct Tree {
    /// In the order to show them, among folders with the same parent.
    pub folders: Vec<Folder>,
    pub notes: Vec<Note>,
}

impl Tree {
    /// A Local Vault folder's: folders by name. Names that start with a dot are left out unless `hidden`.
    pub fn from_vault(snapshot: &Snapshot, hidden: bool) -> Self {
        let shown = |path: &str| hidden || !path.split('/').any(|part| part.starts_with('.'));
        let id = |path: &Option<String>| path.as_ref().map(|p| vault_folder_id(p));
        let mut folders: Vec<Folder> = snapshot
            .folders
            .iter()
            .filter(|f| shown(&f.relative_path))
            .map(|f| Folder {
                id: f.id.clone(),
                name: f.name.clone(),
                parent: id(&f.parent_path),
                ..Folder::default()
            })
            .collect();
        folders.sort_by(|a, b| compare_names(&a.name, &b.name));
        let notes = snapshot.notes.iter().filter(|n| shown(&n.relative_path)).map(|n| Note {
            id: n.id.clone(),
            title: n.title.clone(),
            folder: id(&n.parent_path),
            updated_at: n.updated_at_millis.map(|t| t as i64),
            created_at: n.created_at_millis.map(|t| t as i64),
            ..Note::default()
        });
        Self { folders, notes: notes.collect() }
    }

    /// A HackMD workspace's: folders in the order saved on HackMD.
    pub fn from_hackmd(notes: &[hackmd::Note], folders: &[hackmd::Folder], order: &FolderOrder) -> Self {
        let paths: Vec<FolderPath> = folders
            .iter()
            .map(|f| FolderPath {
                id: f.id.clone(),
                name: f.name.clone(),
                icon: f.icon.clone(),
                color: f.color.clone(),
                parent_id: f.parent_id.clone(),
                client_id: f.client_id.clone(),
            })
            .collect();
        let tree = hackmd::folders::build_folder_tree(notes, &paths, Some(order));
        let mut all = Self::default();
        for root in &tree.roots {
            all.add_hackmd(root, None);
        }
        for shown in &mut all.folders {
            let folder = folders.iter().find(|f| f.id == shown.id);
            shown.description = folder.and_then(|f| f.description.clone());
        }
        all.notes.extend(tree.unfiled.notes.iter().map(|n| hackmd_note(n.note, None)));
        all
    }

    fn add_hackmd(&mut self, node: &FolderNode, parent: Option<&str>) {
        self.folders.push(Folder {
            id: node.id.clone(),
            name: node.name.clone(),
            parent: parent.map(str::to_owned),
            icon: node.icon.clone(),
            color: node.color.clone(),
            description: None,
        });
        self.notes.extend(node.notes.iter().map(|n| hackmd_note(n.note, Some(&node.id))));
        for child in &node.children {
            self.add_hackmd(child, Some(&node.id));
        }
    }

    pub fn folder(&self, id: &str) -> Option<&Folder> {
        self.folders.iter().find(|f| f.id == id)
    }

    /// The ids of the folders in `parent` (`None`: the top level), in order.
    pub fn folders_in(&self, parent: Option<&str>) -> Vec<String> {
        self.folders.iter().filter(|f| f.parent.as_deref() == parent).map(|f| f.id.clone()).collect()
    }

    /// Moves a folder into another (`None`: the top level), in the order of `siblings` if given.
    pub fn place_folder(&mut self, id: &str, parent: Option<&str>, siblings: Option<&[String]>) {
        if let Some(folder) = self.folders.iter_mut().find(|f| f.id == id) {
            folder.parent = parent.map(str::to_owned);
        }
        if let Some(siblings) = siblings {
            // Only the order among folders with the same parent shows.
            self.folders.sort_by_key(|f| siblings.iter().position(|id| *id == f.id));
        }
    }

    /// The folder for templates, whatever the case of its name.
    pub fn templates_folder(&self) -> Option<&Folder> {
        let is_it = |f: &&Folder| f.name.trim().eq_ignore_ascii_case(TEMPLATES);
        self.folders.iter().filter(|f| f.parent.is_none()).find(is_it)
    }

    /// The notes in the folder for templates and the folders inside it, by title.
    pub fn templates(&self) -> Vec<Template> {
        let Some(folder) = self.templates_folder() else { return Vec::new() };
        let of = |note: &Note| {
            let path = self.path(note.folder.as_deref());
            let (first, inside) = path.split_first()?;
            (first.id == folder.id).then(|| Template {
                id: note.id.clone(),
                title: note.title.clone(),
                place: inside.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(" / "),
            })
        };
        let mut templates: Vec<_> = self.notes.iter().filter_map(of).collect();
        templates.sort_by(|a, b| compare_names(&a.title, &b.title));
        templates
    }

    /// What the icon of a note says it is.
    pub fn kind(&self, id: &str) -> NoteKind {
        self.note(id).map_or(NoteKind::Note, |n| n.kind)
    }

    pub fn note(&self, id: &str) -> Option<&Note> {
        self.notes.iter().find(|n| n.id == id)
    }

    /// A folder and the folders around it, outermost first. Empty for no folder.
    pub fn path(&self, folder: Option<&str>) -> Vec<&Folder> {
        let mut path = Vec::new();
        let mut next = folder.and_then(|id| self.folder(id));
        while let Some(folder) = next {
            path.push(folder);
            next = folder.parent.as_deref().and_then(|id| self.folder(id));
        }
        path.reverse();
        path
    }

    /// The rows, top to bottom. Folders are closed unless `open` has them.
    pub fn rows(&self, open: &HashSet<String>, sort: Sort, groups: Option<TagGroups>) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut notes: Vec<&Note> = self.notes.iter().collect();
        notes.sort_by(|a, b| sort.compare(a, b));
        self.add_folders(None, 0, open, &notes, &mut rows);
        let loose = notes.into_iter().filter(|n| n.folder.is_none());
        match groups {
            Some(groups) => add_tag_groups(loose.collect(), groups, &mut rows),
            None => rows.extend(loose.map(|note| Row::of_note(0, note))),
        }
        rows
    }

    fn add_folders(
        &self,
        parent: Option<&str>,
        depth: usize,
        open: &HashSet<String>,
        notes: &[&Note],
        rows: &mut Vec<Row>,
    ) {
        for folder in self.folders.iter().filter(|f| f.parent.as_deref() == parent) {
            let is_open = open.contains(&folder.id);
            let inside = Some(&folder.id);
            let empty = !self.folders.iter().any(|f| f.parent.as_ref() == inside)
                && !notes.iter().any(|n| n.folder.as_ref() == inside);
            let kind = RowKind::Folder { id: folder.id.clone(), open: is_open, empty };
            rows.push(Row { depth, label: folder.name.clone(), kind });
            if is_open {
                self.add_folders(Some(&folder.id), depth + 1, open, notes, rows);
                let inside = notes.iter().filter(|n| n.folder.as_ref() == inside);
                rows.extend(inside.map(|note| Row::of_note(depth + 1, note)));
            }
        }
    }
}

impl Row {
    pub fn of_note(depth: usize, note: &Note) -> Self {
        let label = if note.title.trim().is_empty() { "Untitled".into() } else { note.title.clone() };
        Self { depth, label, kind: RowKind::Note { id: note.id.clone(), updated_at: note.updated_at } }
    }
}

fn add_tag_groups(notes: Vec<&Note>, groups: TagGroups, rows: &mut Vec<Row>) {
    let mut by_tag: BTreeMap<&str, Vec<&Note>> = BTreeMap::new();
    for note in notes {
        by_tag.entry(note.first_tag()).or_default().push(note);
    }
    let label = |tag: &str| if tag.is_empty() { "Untagged".to_owned() } else { tag.to_owned() };
    let newest = |notes: &[&Note]| notes.iter().filter_map(|n| n.updated_at).max();
    let mut sorted: Vec<_> = by_tag.into_iter().collect();
    match groups.order {
        TagOrder::Name => sorted.sort_by(|a, b| compare_names(&label(a.0), &label(b.0))),
        TagOrder::UpdatedNewest => sorted.sort_by_key(|(_, notes)| std::cmp::Reverse(newest(notes))),
        TagOrder::UpdatedOldest => sorted.sort_by_key(|(_, notes)| newest(notes).unwrap_or(i64::MAX)),
    }
    for (tag, notes) in sorted {
        let open = !groups.closed.contains(tag);
        let kind = RowKind::Tag { tag: tag.to_owned(), open, count: notes.len() };
        rows.push(Row { depth: 0, label: label(tag), kind });
        if open {
            rows.extend(notes.into_iter().map(|note| Row::of_note(1, note)));
        }
    }
}

fn hackmd_note(note: &hackmd::Note, folder: Option<&str>) -> Note {
    Note {
        id: note.id.clone(),
        title: note.title.clone(),
        folder: folder.map(str::to_owned),
        updated_at: note.updated_at_millis,
        created_at: note.created_at_millis,
        kind: match note.publish_type {
            hackmd::PublishType::Slide => NoteKind::Slides,
            hackmd::PublishType::Book => NoteKind::Book,
            _ => NoteKind::Note,
        },
        tags: note.tags.clone(),
        permissions: Some(Permissions { read: note.read_permission, write: note.write_permission }),
        words: [&note.description, &note.short_id].map(String::as_str).join(" "),
        hackmd: Some(Arc::new(note.clone())),
    }
}

/// Notes and folders of the tree, by id, to do one thing with. A folder stands for all it holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeItems {
    pub notes: Vec<String>,
    pub folders: Vec<String>,
}

impl TreeItems {
    pub fn note(id: &str) -> Self {
        Self { notes: vec![id.to_owned()], folders: Vec::new() }
    }

    pub fn folder(id: &str) -> Self {
        Self { notes: Vec::new(), folders: vec![id.to_owned()] }
    }

    pub fn count(&self) -> usize {
        self.notes.len() + self.folders.len()
    }

    /// Such as “3 notes and 1 folder”.
    pub fn describe(&self) -> String {
        let count = |items: &[String], name| match items.len() {
            0 => None,
            1 => Some(format!("1 {name}")),
            count => Some(format!("{count} {name}s")),
        };
        let all = [count(&self.notes, "note"), count(&self.folders, "folder")];
        all.into_iter().flatten().collect::<Vec<_>>().join(" and ")
    }
}

impl Tree {
    /// These items without those in a folder that is one of them.
    pub fn outermost(&self, mut items: TreeItems) -> TreeItems {
        let folders = items.folders.clone();
        let inside = |folder: Option<&str>| self.path(folder).iter().any(|f| folders.contains(&f.id));
        items.notes.retain(|id| !inside(self.note(id).and_then(|note| note.folder.as_deref())));
        items.folders.retain(|id| !inside(self.folder(id).and_then(|folder| folder.parent.as_deref())));
        items
    }

    /// Whether they can go in this folder, or the top level for `None`. A folder cannot go in itself or
    /// in a folder of its own.
    pub fn can_take(&self, folder: Option<&str>, items: &TreeItems) -> bool {
        !self.path(folder).iter().any(|around| items.folders.contains(&around.id))
    }
}

/// The id of a Local Vault folder, by its path in the vault.
pub fn vault_folder_id(relative_path: &str) -> String {
    format!("local-folder:{relative_path}")
}

/// The path in the vault of a folder id from [`vault_folder_id`].
pub fn vault_folder_path(id: &str) -> Option<&str> {
    id.strip_prefix("local-folder:")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: &str, title: &str, folder: Option<&str>, updated: i64, created: i64) -> Note {
        Note {
            id: id.into(),
            title: title.into(),
            folder: folder.map(Into::into),
            updated_at: Some(updated),
            created_at: Some(created),
            ..Note::default()
        }
    }

    fn tree() -> Tree {
        let folder = |id: &str, parent: Option<&str>| Folder {
            id: id.into(),
            name: id.into(),
            parent: parent.map(Into::into),
            ..Folder::default()
        };
        Tree {
            folders: vec![folder("b", None), folder("a", None), folder("b1", Some("b"))],
            notes: vec![
                note("1", "beta", None, 1, 9),
                note("2", "Alpha", None, 1, 8),
                note("3", "", Some("b1"), 5, 1),
                note("4", "zed", None, 7, 1),
            ],
        }
    }

    fn labels(open: &[&str], sort: Sort) -> Vec<String> {
        let open = open.iter().map(|s| s.to_string()).collect();
        tree().rows(&open, sort, None).iter().map(|r| format!("{}{}", ">".repeat(r.depth), r.label)).collect()
    }

    #[test]
    fn templates_are_the_notes_in_the_templates_folder_of_the_top_level() {
        let mut tree = tree();
        assert_eq!(tree.templates(), []);
        tree.folders[1].name = "Templates".into();
        assert_eq!(tree.templates(), []);
        tree.folders[1].name = "a".into();
        tree.folders[2].name = "Templates".into();
        assert_eq!(tree.templates(), [], "a folder inside another one is no folder for templates");
        tree.folders[2].name = "Weekly".into();
        tree.folders[0].name = " templates ".into();
        tree.notes[0].folder = Some("b".into());
        tree.notes[1].folder = Some("b".into());
        let found = tree.templates();
        let found: Vec<_> = found.iter().map(|t| (t.title.as_str(), t.place.as_str())).collect();
        assert_eq!(found, [("", "Weekly"), ("Alpha", ""), ("beta", "")]);
    }

    #[test]
    fn folders_keep_their_order_and_come_before_sorted_notes() {
        assert_eq!(labels(&[], Sort::UpdatedNewest), ["b", "a", "zed", "Alpha", "beta"]);
        assert_eq!(labels(&["b", "b1"], Sort::UpdatedNewest)[..3], ["b", ">b1", ">>Untitled"]);
        assert_eq!(labels(&[], Sort::UpdatedOldest)[2..], ["Alpha", "beta", "zed"]);
        assert_eq!(labels(&[], Sort::TitleAToZ)[2..], ["Alpha", "beta", "zed"]);
        assert_eq!(labels(&[], Sort::TitleZToA)[2..], ["zed", "beta", "Alpha"]);
        assert_eq!(labels(&[], Sort::CreatedNewest)[2..], ["beta", "Alpha", "zed"]);
    }

    #[test]
    fn notes_outside_folders_group_by_their_first_tag() {
        let mut tree = tree();
        for (id, tags) in [("1", ["work", "plan"]), ("2", [" ", "plan"]), ("4", ["work", ""])] {
            let note = tree.notes.iter_mut().find(|n| n.id == id).unwrap();
            note.tags = tags.map(str::to_owned).into();
        }
        let rows = |tree: &Tree, order, closed: &[&str]| {
            let closed = closed.iter().map(|s| s.to_string()).collect();
            let groups = TagGroups { order, closed: &closed };
            let rows = tree.rows(&HashSet::new(), Sort::default(), Some(groups));
            rows.iter().map(|r| format!("{}{}", ">".repeat(r.depth), r.label)).collect::<Vec<_>>()
        };
        assert_eq!(rows(&tree, TagOrder::Name, &[]), ["b", "a", "plan", ">Alpha", "work", ">zed", ">beta"]);
        assert_eq!(rows(&tree, TagOrder::UpdatedNewest, &["work"]), ["b", "a", "work", "plan", ">Alpha"]);
        assert_eq!(rows(&tree, TagOrder::UpdatedOldest, &["work"])[2..], ["plan", ">Alpha", "work"]);
        tree.notes[0].tags.clear();
        assert_eq!(
            rows(&tree, TagOrder::Name, &["plan", "work"])[2..],
            ["plan", "Untagged", ">beta", "work"]
        );
    }

    #[test]
    fn a_path_runs_from_the_outermost_folder() {
        let tree = tree();
        let names: Vec<_> = tree.path(Some("b1")).iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["b", "b1"]);
        assert!(tree.path(None).is_empty());
    }

    #[test]
    fn items_in_a_folder_go_with_it() {
        let folder = |id: &str, parent: Option<&str>| Folder {
            id: id.into(),
            parent: parent.map(Into::into),
            ..Folder::default()
        };
        let note = |id: &str, folder: Option<&str>| Note {
            id: id.into(),
            folder: folder.map(Into::into),
            ..Note::default()
        };
        let tree = Tree {
            folders: vec![folder("a", None), folder("b", Some("a")), folder("c", None)],
            notes: vec![note("1", Some("b")), note("2", None)],
        };
        let ids = |ids: &str| ids.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        let items = tree.outermost(TreeItems { notes: ids("1 2"), folders: ids("a b") });
        assert_eq!(items, TreeItems { notes: ids("2"), folders: ids("a") });
        assert_eq!(items.describe(), "1 note and 1 folder");
        assert!(tree.can_take(Some("c"), &items) && tree.can_take(None, &items));
        assert!(!tree.can_take(Some("a"), &items) && !tree.can_take(Some("b"), &items));
    }
}
