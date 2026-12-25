//! Pasting a web address over selected text makes the text a link, as CodeMirror's Markdown mode
//! does (`pasteURLAsLink`).

use crate::Document;
use crate::completions::in_front_matter;
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::ops::Range;

/// The address in pasted text that can become a link.
fn address(pasted: &str) -> Option<String> {
    if pasted.starts_with("www.") {
        return Some(format!("https://{pasted}"));
    }
    ["http://", "https://", "mailto:", "xmpp:"]
        .iter()
        .any(|scheme| pasted.starts_with(scheme))
        .then(|| pasted.to_owned())
}

/// Whether `range` is plain text of one block. Not so if code, a link, an image or HTML is in it or
/// touches it, nor if it takes only a part of a mark like `**`.
fn is_plain(text: &str, range: &Range<usize>) -> bool {
    let options = Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH;
    let touches = |other: &Range<usize>| other.start <= range.end && other.end >= range.start;
    for (event, node) in Parser::new_ext(text, options).into_offset_iter() {
        // A block's range goes on over the line end after it.
        let node = node.start..node.start + text[node.clone()].trim_end_matches('\n').len();
        if !touches(&node) {
            continue;
        }
        let mark = match &event {
            Event::Start(Tag::Emphasis) => 1,
            Event::Start(Tag::Strong | Tag::Strikethrough) => 2,
            Event::Start(Tag::CodeBlock(_) | Tag::Link { .. } | Tag::Image { .. } | Tag::HtmlBlock)
            | Event::Code(_)
            | Event::Html(_)
            | Event::InlineHtml(_)
            | Event::Rule
            | Event::TaskListMarker(_) => return false,
            Event::Start(_) => 0,
            _ => continue,
        };
        if node.start > range.start || node.end < range.end {
            return false;
        }
        if mark > 0 && (touches(&(node.start..node.start + mark)) || touches(&(node.end - mark..node.end))) {
            return false;
        }
    }
    let selected = &text[range.clone()];
    let quoted = selected.lines().skip(1).any(|line| line.trim_start().starts_with('>'));
    // Escapes, and addresses that are links already.
    let special = selected.contains('\\') || selected.contains("://") || text[..range.start].ends_with('\\');
    !quoted && !special && !in_front_matter(text, range.start)
}

impl Document {
    /// Makes the selected text a link to the pasted address, and keeps it selected. Returns false,
    /// and changes nothing, if `pasted` is not an address or the selection is not plain text.
    pub fn paste_link(&mut self, pasted: &str) -> bool {
        let selected = self.selection.clone();
        let Some(address) = address(pasted).filter(|_| !selected.is_empty()) else { return false };
        if !is_plain(&self.text, &selected) {
            return false;
        }
        let end = format!("]({address})");
        let changes = [(selected.start..selected.start, "["), (selected.end..selected.end, end.as_str())];
        self.change(&changes, selected.start + 1..selected.end + 1, crate::EditKind::Other);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pastes `pasted` over the text between the two `|` of `marked`.
    fn pasted(marked: &str, pasted: &str) -> Option<String> {
        let start = marked.find('|').unwrap();
        let end = marked.rfind('|').unwrap() - 1;
        let mut doc = Document::new(marked.replace('|', ""));
        // `|` is a table's too; tests with one give no table.
        doc.move_to(start, false);
        doc.move_to(end, true);
        let selected = doc.text[start..end].to_owned();
        doc.paste_link(pasted).then(|| {
            assert_eq!(doc.text[doc.selection.clone()], selected);
            doc.text.clone()
        })
    }

    #[test]
    fn an_address_over_text_makes_a_link() {
        const URL: &str = "https://a.b/c";
        assert_eq!(pasted("see |this|.", URL).unwrap(), "see [this](https://a.b/c).");
        assert_eq!(pasted("# |Title|\n\ntext", URL).unwrap(), "# [Title](https://a.b/c)\n\ntext");
        assert_eq!(pasted("- |item|\n- b", URL).unwrap(), "- [item](https://a.b/c)\n- b");
        assert_eq!(pasted("a |b **c** d| e", URL), None);
        assert_eq!(pasted("**one |two| three**", URL).unwrap(), "**one [two](https://a.b/c) three**");
        assert_eq!(pasted("|x|", "www.a.b").unwrap(), "[x](https://www.a.b)");
        assert_eq!(pasted("|x|", "mailto:a@b.c").unwrap(), "[x](mailto:a@b.c)");
    }

    #[test]
    fn other_pastes_replace_the_text() {
        const URL: &str = "https://a.b/c";
        assert_eq!(pasted("|x|", "a.b"), None);
        assert_eq!(pasted("||", URL), None);
        for plain_only in [
            "`a |b| c`",
            "```\n|code|\n```",
            "[a |b| c](d)",
            "![|b|](d)",
            "<b>|b|</b>",
            "**|b|**",
            "|one\n\ntwo|",
            "---\ntitle: |a|\n---\n",
            "> |a\n> b|",
            r"\|*a|",
        ] {
            assert_eq!(pasted(plain_only, URL), None, "{plain_only}");
        }
    }
}
