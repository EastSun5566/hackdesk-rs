//! The addresses of a note on hackmd.io, and links to it. Ported from HackDesk's `hackmd-path.ts`
//! and `electron-note-links.ts`.

use crate::{Note, PublishType};

const ORIGIN: &str = "https://hackmd.io";

/// The path in a publish link, if it is one of hackmd.io.
fn published_path(link: &str) -> Option<&str> {
    let path = link.strip_prefix(ORIGIN)?;
    path.starts_with('/').then_some(path)
}

/// Escapes a text for the brackets of a Markdown link.
pub fn escape_link_text(text: &str) -> String {
    text.replace('\\', "\\\\").replace('[', "\\[").replace(']', "\\]")
}

impl Note {
    /// `/@owner/permalink`, for a note with an owner.
    fn owned_path(&self) -> Option<String> {
        let some = |s: &Option<String>| s.clone().filter(|s| !s.is_empty());
        let owner = some(&self.user_path).or_else(|| some(&self.team_path))?;
        Some(format!("/@{owner}/{}", some(&self.permalink).unwrap_or_else(|| self.short_id.clone())))
    }

    /// The publish link's path; only a team's note goes by it.
    fn team_path_published(&self) -> Option<&str> {
        self.team_path.as_ref().filter(|team| !team.is_empty())?;
        published_path(&self.publish_link)
    }

    /// Where the note is read.
    pub fn url(&self) -> String {
        if let Some(path) = self.team_path_published() {
            return format!("{ORIGIN}{path}");
        }
        let path = self.owned_path().unwrap_or_else(|| {
            let mode = match self.publish_type {
                PublishType::Edit => "",
                PublishType::View => "s/",
                PublishType::Slide => "p/",
                PublishType::Book => "c/",
            };
            format!("/{mode}{}", self.short_id)
        });
        format!("{ORIGIN}{path}")
    }

    /// Where the note is edited.
    pub fn edit_url(&self) -> String {
        if let Some(path) = self.team_path_published() {
            return format!("{ORIGIN}{}/edit", path.strip_suffix("/edit").unwrap_or(path));
        }
        match self.owned_path() {
            Some(path) => format!("{ORIGIN}{path}/edit"),
            None => format!("{ORIGIN}/{}", self.short_id),
        }
    }

    /// A Markdown link to the note, by its title.
    pub fn markdown_link(&self) -> String {
        let title = self.title.trim();
        let title = if title.is_empty() { "Untitled" } else { title };
        format!("[{}]({})", escape_link_text(title), self.url())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note() -> Note {
        Note { short_id: "note-1".into(), user_path: Some("ada".into()), ..Default::default() }
    }

    #[test]
    fn a_note_is_at_its_owners_path() {
        let named = Note { permalink: Some("roadmap".into()), ..note() };
        assert_eq!(named.url(), "https://hackmd.io/@ada/roadmap");
        assert_eq!(named.edit_url(), "https://hackmd.io/@ada/roadmap/edit");
        let shared = Note { user_path: None, publish_type: PublishType::View, ..note() };
        assert_eq!(shared.url(), "https://hackmd.io/s/note-1");
        assert_eq!(shared.edit_url(), "https://hackmd.io/note-1");
    }

    #[test]
    fn a_teams_note_is_at_its_publish_link() {
        let team = |link: &str| Note {
            user_path: None,
            team_path: Some("lab".into()),
            publish_link: link.into(),
            ..note()
        };
        assert_eq!(team("https://hackmd.io/@lab/a?both#b").url(), "https://hackmd.io/@lab/a?both#b");
        assert_eq!(team("https://hackmd.io/@lab/a/edit").edit_url(), "https://hackmd.io/@lab/a/edit");
        // Another site's link is not trusted.
        assert_eq!(team("https://example.com/@lab/a").url(), "https://hackmd.io/@lab/note-1");
        assert_eq!(team("https://hackmd.io.example.com/a").url(), "https://hackmd.io/@lab/note-1");
    }

    #[test]
    fn a_title_is_escaped_in_a_markdown_link() {
        assert_eq!(escape_link_text(r"A [B]\C"), r"A \[B\]\\C");
        let named = |title: &str| Note { title: title.into(), ..note() }.markdown_link();
        assert_eq!(named("A [B]"), r"[A \[B\]](https://hackmd.io/@ada/note-1)");
        assert_eq!(named("   "), "[Untitled](https://hackmd.io/@ada/note-1)");
    }
}
