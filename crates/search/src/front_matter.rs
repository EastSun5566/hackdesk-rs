//! The YAML block at the top of a note.
//!
//! Ported from HackDesk's `src/lib/front-matter.ts`.

use crate::links::regex;
use regex::Regex;
use std::sync::LazyLock;

/// A note split into its leading `---` YAML block, if any, and the rest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrontMatter {
    pub yaml: Option<String>,
    pub body: String,
}

/// Splits a leading `---` YAML block from a note. Line endings in the result are always `\n`.
pub fn split_front_matter(markdown: &str) -> FrontMatter {
    static BLOCK: LazyLock<Regex> =
        LazyLock::new(|| regex(r"(?s)\A---\n(.*?)\n(?:---|\.\.\.)[ \t]*(?:\n|\z)"));
    let text = markdown.replace("\r\n", "\n").replace('\r', "\n");
    match BLOCK.captures(&text) {
        Some(found) => FrontMatter {
            yaml: Some(found[1].to_owned()),
            body: text[found.get(0).expect("the whole match").end()..].to_owned(),
        },
        None => FrontMatter { yaml: None, body: text },
    }
}

/// Whether a note's front matter marks it as slides: `type: slide`.
pub fn has_slide_type(markdown: &str) -> bool {
    static TYPE: LazyLock<Regex> = LazyLock::new(|| regex(r#"(?m)^type:\s*["']?slide["']?\s*$"#));
    markdown.starts_with("---") && split_front_matter(markdown).yaml.is_some_and(|yaml| TYPE.is_match(&yaml))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_leading_yaml_block_is_split_off() {
        let note = split_front_matter("---\r\ntitle: Plan\r\n---\r\nBody");
        assert_eq!(note, FrontMatter { yaml: Some("title: Plan".into()), body: "Body".into() });
        assert_eq!(split_front_matter("---\ntags: a\n...").body, "");
        assert_eq!(split_front_matter("Text\n---\na\n---\n").yaml, None);
    }

    #[test]
    fn a_note_says_it_is_slides_in_its_front_matter() {
        assert!(has_slide_type("---\ntitle: Talk\ntype: 'slide'\n---\n# Hi"));
        assert!(!has_slide_type("---\ntype: slides\n---\n"));
        assert!(!has_slide_type("# Hi\ntype: slide"));
    }
}
