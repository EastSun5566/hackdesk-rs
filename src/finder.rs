//! The Note Finder's results: which notes match a query, in what order, with which snippet.
//!
//! Ported from HackDesk's `applyNoteFinder` (`electron-note-finder.ts`). A note matches when its
//! title or folder contains the query, ignoring case, or when the note index found the query in
//! its text. The view options ([`View`]) narrow the matches down and sort them.

use crate::hackmd::Permission;
use crate::search::{MATCH_END, MATCH_START};
use crate::tree::{Note, Permissions, Sort, Tree};
use crate::vault::compare_names;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;

/// One note in the results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FinderResult {
    pub note_id: String,
    pub title: String,
    /// The folder the note is in and its tags, such as "Projects · work".
    pub about: String,
    /// Milliseconds since 1970.
    pub updated_at: Option<i64>,
    /// Text around the match in the note, when its text matched.
    pub snippet: Option<String>,
}

/// How the sidebar lists a workspace's notes, chosen in the view options.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct View {
    /// Search only in the selected folder.
    pub folder_only: bool,
    pub sort: Sort,
    /// Only notes with one of these tags. Empty filters take every note.
    pub tags: Vec<String>,
    pub read: Vec<Permission>,
    pub write: Vec<Permission>,
}

impl View {
    fn filters(&self) -> usize {
        self.tags.len() + self.read.len() + self.write.len()
    }

    pub fn is_filtered(&self) -> bool {
        self.filters() > 0
    }

    /// How many options are not the default.
    pub fn changes(&self) -> usize {
        self.filters() + usize::from(self.folder_only) + usize::from(self.sort != Sort::default())
    }

    pub fn clear_filters(&mut self) {
        *self = Self { folder_only: self.folder_only, sort: self.sort, ..Self::default() };
    }

    fn takes(&self, note: &Note) -> bool {
        let tagged = |tag: &String| note.tags.iter().any(|t| t.to_lowercase() == tag.to_lowercase());
        let may = |roles: &[Permission], role: Option<Permission>| {
            roles.is_empty() || role.is_some_and(|role| roles.contains(&role))
        };
        (self.tags.is_empty() || self.tags.iter().any(tagged))
            && may(&self.read, note.permissions.map(|p| p.read))
            && may(&self.write, note.permissions.map(|p| p.write))
    }
}

/// Adds a filter, or takes it away if it is there.
pub fn toggle<T: PartialEq>(filters: &mut Vec<T>, filter: T) {
    match filters.iter().position(|f| *f == filter) {
        Some(at) => drop(filters.remove(at)),
        None => filters.push(filter),
    }
}

/// What the filters can be: every tag with its number of notes, the most used first, and who may read
/// and write any of the notes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choices {
    pub tags: Vec<(String, usize)>,
    pub read: Vec<Permission>,
    pub write: Vec<Permission>,
}

pub fn choices(tree: &Tree) -> Choices {
    let mut tags: BTreeMap<&str, usize> = BTreeMap::new();
    for note in &tree.notes {
        let once: BTreeSet<&str> = note.tags.iter().map(|t| t.trim()).filter(|t| !t.is_empty()).collect();
        for tag in once {
            *tags.entry(tag).or_default() += 1;
        }
    }
    let mut tags: Vec<_> = tags.into_iter().map(|(tag, count)| (tag.to_owned(), count)).collect();
    tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| compare_names(&a.0, &b.0)));
    let used = |role: fn(&Permissions) -> Permission| {
        let used = |r: &Permission| tree.notes.iter().any(|n| n.permissions.is_some_and(|p| role(&p) == *r));
        [Permission::Owner, Permission::SignedIn, Permission::Guest].into_iter().filter(used).collect()
    };
    Choices { tags, read: used(|p| p.read), write: used(|p| p.write) }
}

/// The notes of `tree` that the filters of `view` take, in its order.
pub fn viewed<'a>(tree: &'a Tree, view: &View) -> Vec<&'a Note> {
    let mut notes: Vec<_> = tree.notes.iter().filter(|note| view.takes(note)).collect();
    notes.sort_by(|a, b| view.sort.compare(a, b));
    notes
}

/// The notes of `tree` that match `query` and the filters of `view`. `text_matches` maps note ids to
/// snippets for the notes whose text matched, and `folder` is the current one, `Some(None)` being the
/// top level. Without a query or filters there are no results: the sidebar then shows the tree.
pub fn results(
    tree: &Tree,
    query: &str,
    text_matches: &HashMap<String, String>,
    view: &View,
    current: Option<Option<&str>>,
) -> Vec<FinderResult> {
    let query = query.trim().to_lowercase();
    if query.is_empty() && !view.is_filtered() {
        return Vec::new();
    }
    let folder =
        |id: Option<&str>| tree.path(id).iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join("/");
    let only = current.filter(|_| view.folder_only);
    let mut found: Vec<_> = tree
        .notes
        .iter()
        .filter(|note| only.is_none_or(|only| note.folder.as_deref() == only) && view.takes(note))
        .map(|note| (note, folder(note.folder.as_deref())))
        .filter(|(note, folder)| {
            let words = format!("{} {} {folder} {}", note.title, note.words, note.tags.join(" "));
            words.to_lowercase().contains(&query) || text_matches.contains_key(&note.id)
        })
        .collect();
    found.sort_by(|(a, _), (b, _)| view.sort.compare(a, b));
    found
        .into_iter()
        .map(|(note, folder)| FinderResult {
            note_id: note.id.clone(),
            title: note.title.clone(),
            about: std::iter::once(&folder)
                .chain(&note.tags)
                .filter(|s| !s.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join(" · "),
            updated_at: note.updated_at,
            snippet: text_matches.get(&note.id).cloned(),
        })
        .collect()
}

/// A snippet as text to draw, and the ranges of it that matched.
///
/// ```
/// use hackdesk_rs::finder::split_snippet;
/// let (text, matches) = split_snippet("a \u{1}plan\u{2} for");
/// assert_eq!(text, "a plan for");
/// assert_eq!(matches, [2..6]);
/// ```
pub fn split_snippet(snippet: &str) -> (String, Vec<Range<usize>>) {
    let mut text = String::with_capacity(snippet.len());
    let mut matches = Vec::new();
    let mut start = None;
    for c in snippet.chars() {
        match c {
            MATCH_START => start = Some(text.len()),
            MATCH_END => {
                if let Some(start) = start.take() {
                    matches.push(start..text.len());
                }
            }
            c => text.push(c),
        }
    }
    (text, matches)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Folder;

    fn note(id: &str, title: &str, folder: Option<&str>, updated: i64) -> Note {
        Note {
            id: id.into(),
            title: title.into(),
            folder: folder.map(Into::into),
            updated_at: Some(updated),
            created_at: None,
            ..Note::default()
        }
    }

    fn tree(notes: Vec<Note>) -> Tree {
        let folder = Folder { id: "f".into(), name: "Planning".into(), ..Folder::default() };
        Tree { folders: vec![folder], notes }
    }

    #[test]
    fn titles_folders_and_text_match_newest_first() {
        let tree = tree(vec![
            note("a", "Plan", None, 1),
            note("b", "Ideas", Some("f"), 3),
            note("c", "Retro", None, 2),
            note("d", "Budget", None, 4),
        ]);
        let text = HashMap::from([("c".to_owned(), "the \u{1}plan\u{2}".to_owned())]);
        let found = results(&tree, " PLAN ", &text, &View::default(), None);
        let ids: Vec<_> = found.iter().map(|r| r.note_id.as_str()).collect();
        assert_eq!(ids, ["b", "c", "a"]);
        assert_eq!(found[0].about, "Planning");
        assert_eq!(found[1].snippet.as_deref(), Some("the \u{1}plan\u{2}"));
        assert_eq!(found[2].snippet, None);
        assert!(results(&tree, "  ", &text, &View::default(), None).is_empty());
    }

    #[test]
    fn equal_times_sort_by_title_ignoring_case() {
        let tree = tree(vec![note("a", "beta", None, 1), note("b", "Alpha", None, 1)]);
        let ids: Vec<_> = results(&tree, "a", &HashMap::new(), &View::default(), None)
            .into_iter()
            .map(|r| r.note_id)
            .collect();
        assert_eq!(ids, ["b", "a"]);
    }

    #[test]
    fn filters_list_notes_without_a_query() {
        let note = |id: &str, tags: &[&str], read, folder| Note {
            tags: tags.iter().map(|t| t.to_string()).collect(),
            permissions: Some(Permissions { read, write: Permission::Owner }),
            ..note(id, id, folder, 1)
        };
        let tree = tree(vec![
            note("a", &["Work", "plan"], Permission::Guest, None),
            note("b", &["work"], Permission::Owner, Some("f")),
            note("c", &["plan"], Permission::Guest, Some("f")),
        ]);
        let ids = |view: &View, query| {
            let found = results(&tree, query, &HashMap::new(), view, Some(Some("f")));
            found.into_iter().map(|r| r.note_id).collect::<Vec<_>>().join("")
        };
        let mut view = View::default();
        toggle(&mut view.tags, "work".to_owned());
        assert_eq!(ids(&view, ""), "ab");
        toggle(&mut view.read, Permission::Guest);
        assert_eq!((ids(&view, ""), view.changes()), ("a".into(), 2));
        view.clear_filters();
        assert_eq!(ids(&view, ""), "");
        view.folder_only = true;
        assert_eq!(ids(&view, "plan"), "bc", "the folder is Planning");

        let choices = choices(&tree);
        assert_eq!(choices.tags, [("plan".into(), 2), ("Work".into(), 1), ("work".into(), 1)]);
        assert_eq!(choices.read, [Permission::Owner, Permission::Guest]);
        assert_eq!(choices.write, [Permission::Owner]);
    }

    #[test]
    fn snippets_split_into_text_and_matches() {
        assert_eq!(split_snippet("\u{1}多\u{2}語 \u{1}x\u{2}"), ("多語 x".into(), vec![0..3, 7..8]));
        assert_eq!(split_snippet("no match"), ("no match".into(), vec![]));
    }
}
