//! The Note Finder's results: which notes match a query, in what order, with which snippet.
//!
//! Ported from HackDesk's `applyNoteFinder` (`electron-note-finder.ts`). A note matches when its
//! title or folder contains the query, ignoring case, or when the note index found the query in
//! its text. Matches follow the sidebar's sort.

use crate::search::{MATCH_END, MATCH_START};
use crate::tree::{Sort, Tree};
use std::collections::HashMap;
use std::ops::Range;

/// One note in the results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FinderResult {
    pub note_id: String,
    pub title: String,
    /// The folder the note is in, or "Root".
    pub folder: String,
    /// Milliseconds since 1970.
    pub updated_at: Option<i64>,
    /// Text around the match in the note, when its text matched.
    pub snippet: Option<String>,
}

/// The notes of `tree` that match `query`. `text_matches` maps note ids to snippets for the notes
/// whose text matched. An empty query matches nothing: the sidebar then shows the tree.
pub fn results(
    tree: &Tree,
    query: &str,
    text_matches: &HashMap<String, String>,
    sort: Sort,
) -> Vec<FinderResult> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let folder =
        |id: Option<&str>| tree.path(id).iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join("/");
    let mut found: Vec<_> = tree
        .notes
        .iter()
        .map(|note| (note, folder(note.folder.as_deref())))
        .filter(|(note, folder)| {
            format!("{} {folder}", note.title).to_lowercase().contains(&query)
                || text_matches.contains_key(&note.id)
        })
        .collect();
    found.sort_by(|(a, _), (b, _)| sort.compare(a, b));
    found
        .into_iter()
        .map(|(note, folder)| FinderResult {
            note_id: note.id.clone(),
            title: note.title.clone(),
            folder: if folder.is_empty() { "Root".into() } else { folder },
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
    use crate::tree::{Folder, Note};

    fn note(id: &str, title: &str, folder: Option<&str>, updated: i64) -> Note {
        Note {
            id: id.into(),
            title: title.into(),
            folder: folder.map(Into::into),
            updated_at: Some(updated),
            created_at: None,
            kind: Default::default(),
        }
    }

    fn tree(notes: Vec<Note>) -> Tree {
        let folder = Folder { id: "f".into(), name: "Planning".into(), parent: None };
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
        let found = results(&tree, " PLAN ", &text, Sort::default());
        let ids: Vec<_> = found.iter().map(|r| r.note_id.as_str()).collect();
        assert_eq!(ids, ["b", "c", "a"]);
        assert_eq!(found[0].folder, "Planning");
        assert_eq!(found[1].snippet.as_deref(), Some("the \u{1}plan\u{2}"));
        assert_eq!(found[2].snippet, None);
        assert!(results(&tree, "  ", &text, Sort::default()).is_empty());
    }

    #[test]
    fn equal_times_sort_by_title_ignoring_case() {
        let tree = tree(vec![note("a", "beta", None, 1), note("b", "Alpha", None, 1)]);
        let ids: Vec<_> =
            results(&tree, "a", &HashMap::new(), Sort::default()).into_iter().map(|r| r.note_id).collect();
        assert_eq!(ids, ["b", "a"]);
    }

    #[test]
    fn snippets_split_into_text_and_matches() {
        assert_eq!(split_snippet("\u{1}多\u{2}語 \u{1}x\u{2}"), ("多語 x".into(), vec![0..3, 7..8]));
        assert_eq!(split_snippet("no match"), ("no match".into(), vec![]));
    }
}
