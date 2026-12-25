//! A HackMD book is a note whose headings and bulleted links are a table of contents. Headings and
//! bullets without a link are sections, bulleted links are chapters, and `---` is a divider.
//!
//! Ported from HackDesk's `src/lib/book.ts`.
//!
//! ```
//! let book = hackdesk_search::book::parse_book("## Start\n- [Setup](./setup.md)");
//! assert_eq!(book.chapters[0].title, "Setup");
//! ```

use crate::front_matter::split_front_matter;
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BookNode {
    Section {
        title: String,
        children: Vec<BookNode>,
    },
    /// A chapter, by its place in [`Book::chapters`].
    Chapter {
        index: usize,
        children: Vec<BookNode>,
    },
    Divider,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chapter {
    pub title: String,
    /// The link as it is written.
    pub target: String,
    /// It opens in the browser: `[target=_blank]` follows its link.
    pub new_tab: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Book {
    pub nodes: Vec<BookNode>,
    /// The chapters in reading order.
    pub chapters: Vec<Chapter>,
}

impl Book {
    /// The chapter of `next` with the same link as chapter `index` of this one, counting how often
    /// the link was there before.
    pub fn same_chapter(&self, index: usize, next: &Self) -> Option<usize> {
        let target = &self.chapters.get(index)?.target;
        let before = self.chapters[..index].iter().filter(|c| c.target == *target).count();
        let same = next.chapters.iter().enumerate().filter(|(_, c)| c.target == *target);
        same.map(|(at, _)| at).nth(before)
    }
}

const MAX_SECTION_DEPTH: usize = 3;
const MAX_DEPTH: usize = 4;

/// A node while the note is read. Its children are named by their places in the list of all nodes.
struct Draft {
    kind: Kind,
    children: Vec<usize>,
}

enum Kind {
    Heading(String),
    /// A bullet without a link. It is left out if nothing under it opens.
    Bullet(String),
    Chapter(usize),
    Divider,
}

/// A node that what follows can be put in.
#[derive(Clone, Copy)]
struct Open {
    node: usize,
    depth: usize,
    indent: usize,
}

#[derive(Default)]
struct Reader {
    drafts: Vec<Draft>,
    top: Vec<usize>,
    chapters: Vec<Chapter>,
    /// The headings around this line, and the bullets around it since the last heading.
    headings: Vec<Open>,
    bullets: Vec<Open>,
    /// Bullets inside a numbered list are not part of the contents.
    numbered: Option<usize>,
}

impl Reader {
    fn parent(&self) -> Option<Open> {
        self.bullets.last().or(self.headings.last()).copied()
    }

    fn add(&mut self, kind: Kind, parent: Option<Open>) -> usize {
        let node = self.drafts.len();
        self.drafts.push(Draft { kind, children: Vec::new() });
        match parent {
            Some(parent) => self.drafts[parent.node].children.push(node),
            None => self.top.push(node),
        }
        node
    }

    fn heading(&mut self, title: &str, level: usize) {
        let depth = level.min(MAX_SECTION_DEPTH);
        self.headings.retain(|open| open.depth < depth);
        let node = self.add(Kind::Heading(title.into()), self.headings.last().copied());
        self.headings.push(Open { node, depth, indent: 0 });
        self.bullets.clear();
        self.numbered = None;
    }

    fn bullet(&mut self, text: &str, indent: usize) {
        static LINK: LazyLock<Regex> =
            LazyLock::new(|| regex(r#"\[((?:\\.|[^\]\\])*)\]\(\s*<?([^)\s>]+)>?(?:\s+["'][^)]*["'])?\s*\)"#));
        self.bullets.retain(|open| open.indent < indent);
        let parent = self.parent();
        let depth = parent.map_or(0, |p| p.depth) + 1;
        let link = LINK.captures(text);
        if depth > if link.is_some() { MAX_DEPTH } else { MAX_SECTION_DEPTH } {
            return;
        }
        let kind = match link {
            Some(link) => {
                let (title, target) = (unescape(&link[1]).trim().to_owned(), link[2].to_owned());
                let after = &text[link.get(0).expect("the whole match").end()..];
                self.chapters.push(Chapter {
                    title: if title.is_empty() { target.clone() } else { title },
                    target,
                    new_tab: after.contains("[target=_blank]"),
                });
                Kind::Chapter(self.chapters.len() - 1)
            }
            None => Kind::Bullet(unescape(text).trim().to_owned()),
        };
        let node = self.add(kind, parent);
        self.bullets.push(Open { node, depth, indent });
    }

    fn build(&self, nodes: &[usize]) -> Vec<BookNode> {
        let build = |node: &usize| {
            let Draft { kind, children } = &self.drafts[*node];
            let children = self.build(children);
            Some(match kind {
                Kind::Divider => BookNode::Divider,
                Kind::Chapter(index) => BookNode::Chapter { index: *index, children },
                Kind::Bullet(_) if children.iter().all(|c| *c == BookNode::Divider) => return None,
                Kind::Heading(title) | Kind::Bullet(title) => {
                    BookNode::Section { title: title.clone(), children }
                }
            })
        };
        nodes.iter().filter_map(build).collect()
    }
}

/// Reads the table of contents of a book from its Markdown.
pub fn parse_book(markdown: &str) -> Book {
    static HEADING: LazyLock<Regex> = LazyLock::new(|| regex(r"^ {0,3}(#{1,6})\s+(.+?)\s*#*\s*$"));
    static UNDERLINE: LazyLock<Regex> = LazyLock::new(|| regex(r"^ {0,3}(=+|-+)\s*$"));
    static BULLET: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*[-*+]\s+(.*)$"));
    static NUMBERED: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*\d+[.)]\s"));
    static DIVIDER: LazyLock<Regex> = LazyLock::new(|| regex(r"^ {0,3}(?:-{3,}|\*{3,}|_{3,})\s*$"));
    static FENCE: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*(`{3,}|~{3,})"));

    let mut reader = Reader::default();
    let mut fence: Option<String> = None;
    // The line of text just read, which a `===` or `---` line below turns into a heading.
    let mut paragraph: Option<String> = None;
    for line in split_front_matter(markdown).body.split('\n') {
        let mark = FENCE.captures(line).map(|found| found[1].to_owned());
        if let Some(open) = &fence {
            if mark.is_some_and(|mark| mark.starts_with(&**open)) {
                fence = None;
            }
            continue;
        }
        let above = paragraph.take();
        if mark.is_some() {
            fence = mark;
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        if let (Some(underline), Some(title)) = (UNDERLINE.captures(line), above) {
            reader.heading(&title, if underline[1].starts_with('=') { 1 } else { 2 });
            continue;
        }
        if let Some(heading) = HEADING.captures(line) {
            reader.heading(&heading[2], heading[1].len());
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if DIVIDER.is_match(line) {
            // One that is not indented ends the list above it.
            reader.bullets.retain(|open| open.indent < indent);
            reader.add(Kind::Divider, reader.parent());
            continue;
        }
        if reader.numbered.is_some_and(|numbered| indent > numbered) {
            continue;
        }
        reader.numbered = NUMBERED.is_match(line).then_some(indent);
        if reader.numbered.is_some() {
            continue;
        }
        match BULLET.captures(line) {
            Some(bullet) => reader.bullet(&bullet[1], indent),
            None => paragraph = Some(line.trim().to_owned()),
        }
    }
    Book { nodes: reader.build(&reader.top), chapters: reader.chapters }
}

/// Takes out the backslashes before characters.
fn unescape(text: &str) -> String {
    static ESCAPED: LazyLock<Regex> = LazyLock::new(|| regex(r"\\(.)"));
    ESCAPED.replace_all(text, "$1").into_owned()
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

#[cfg(test)]
mod tests {
    //! Ported from HackDesk's `src/lib/book.test.ts`.

    use super::*;

    /// The tree as indented lines, which are easier to read.
    fn outline(book: &Book) -> Vec<String> {
        fn lines(book: &Book, nodes: &[BookNode], depth: usize, out: &mut Vec<String>) {
            for node in nodes {
                let (label, children) = match node {
                    BookNode::Divider => ("---".to_owned(), &[][..]),
                    BookNode::Section { title, children } => (format!("# {title}"), &children[..]),
                    BookNode::Chapter { index, children } => {
                        let Chapter { title, target, .. } = &book.chapters[*index];
                        (format!("{title} -> {target}"), &children[..])
                    }
                };
                out.push(format!("{}{label}", "  ".repeat(depth)));
                lines(book, children, depth + 1, out);
            }
        }
        let mut out = Vec::new();
        lines(book, &book.nodes, 0, &mut out);
        out
    }

    // "reads sections from headings and chapters from bulleted links"
    #[test]
    fn headings_are_sections_and_bulleted_links_are_chapters() {
        let book = parse_book(
            "Handbook\n===\n\nWelcome to the team.\n\n## Getting started\n\
             - [Setup](https://hackmd.io/@team/setup)\n  - [Accounts](/@team/accounts)\n\
             - [Tools](https://hackmd.io/abc123)\n\n### Deep dive\n* [Architecture](./architecture.md)\n\n\
             ## Reference\n+ [HackMD docs](https://hackmd.io/c/tutorials) [target=_blank]",
        );
        let expected = [
            "# Handbook",
            "  # Getting started",
            "    Setup -> https://hackmd.io/@team/setup",
            "      Accounts -> /@team/accounts",
            "    Tools -> https://hackmd.io/abc123",
            "    # Deep dive",
            "      Architecture -> ./architecture.md",
            "  # Reference",
            "    HackMD docs -> https://hackmd.io/c/tutorials",
        ];
        assert_eq!(outline(&book), expected);
        let titles: Vec<_> = book.chapters.iter().map(|c| (c.title.as_str(), c.new_tab)).collect();
        let expected = [
            ("Setup", false),
            ("Accounts", false),
            ("Tools", false),
            ("Architecture", false),
            ("HackMD docs", true),
        ];
        assert_eq!(titles, expected);
    }

    // "groups chapters under link-less bullets, dropping groups with nothing to open"
    #[test]
    fn bullets_without_a_link_group_what_is_under_them() {
        let book = parse_book(
            "- Part one\n  - [Intro](./intro.md)\n- Empty part\n  - just a note\n- [Outro](./outro.md)",
        );
        assert_eq!(outline(&book), ["# Part one", "  Intro -> ./intro.md", "Outro -> ./outro.md"]);
    }

    // "keeps sections three deep and chapters four deep"
    #[test]
    fn sections_go_three_deep_and_chapters_four() {
        let book = parse_book(
            "# One\n## Two\n### Three\n#### Four is still level three\n- [A](./a.md)\n  - [B](./b.md)\n    \
             - [Too deep](./c.md)",
        );
        let expected =
            ["# One", "  # Two", "    # Three", "    # Four is still level three", "      A -> ./a.md"];
        assert_eq!(outline(&book), expected);
        assert_eq!(book.chapters.len(), 1);
    }

    // "skips front matter, code, and numbered lists, and keeps dividers"
    #[test]
    fn front_matter_code_and_numbered_lists_are_no_contents() {
        let book = parse_book(
            "---\ntitle: Handbook\n---\n- [First](./first.md)\n\n---\n\n```md\n- [In code](./code.md)\n```\n\
             1. [Numbered](./numbered.md)\n   - [Nested in numbered](./nested.md)\n\
             - [Escaped \\] title](./second.md)\n- [](https://example.com/untitled)",
        );
        let expected = [
            "First -> ./first.md",
            "---",
            "Escaped ] title -> ./second.md",
            "https://example.com/untitled -> https://example.com/untitled",
        ];
        assert_eq!(outline(&book), expected);
    }

    #[test]
    fn a_chapter_is_found_again_by_its_link_after_an_edit() {
        let old = parse_book("- [A](a)\n- [B](b)\n- [A again](a)");
        let new = parse_book("- [New](n)\n- [A](a)\n- [Again](a)");
        assert_eq!([0, 1, 2, 3].map(|i| old.same_chapter(i, &new)), [Some(1), None, Some(2), None]);
    }
}
