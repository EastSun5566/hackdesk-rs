//! Enter and Backspace in lists and quotes, as in CodeMirror's Markdown mode
//! (`insertNewlineContinueMarkup` and `deleteMarkupBackward`).
//!
//! Enter starts the next line with the marks of the lists and quotes the cursor is in, and numbers
//! the items after it again; on an item without text it leaves the list instead. Backspace after a
//! mark takes the mark away, and leaves spaces in place of a later item's so its text stays part of
//! the item before.

use crate::{Document, EditKind};
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::ops::Range;

/// Changes, and where the cursor goes after them.
type Edit = (Vec<(Range<usize>, String)>, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Document,
    Quote,
    Bullets,
    Numbers,
    Item,
    Fence,
    /// Any other block: a paragraph, a heading, …
    Other,
}

#[derive(Debug)]
struct Node {
    kind: Kind,
    /// From where its container's text starts on its first line, to the end of its last line that is
    /// not blank.
    range: Range<usize>,
    parent: usize,
    children: Vec<usize>,
}

/// The blocks of a text, in order. The first is the document.
struct Tree(Vec<Node>);

fn line_start(text: &str, offset: usize) -> usize {
    text[..offset].rfind('\n').map_or(0, |i| i + 1)
}

fn line_end(text: &str, offset: usize) -> usize {
    text[offset..].find('\n').map_or(text.len(), |i| offset + i)
}

impl Tree {
    fn read(text: &str) -> Self {
        let options = Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH;
        let root = Node { kind: Kind::Document, range: 0..text.len(), parent: 0, children: Vec::new() };
        let mut nodes = vec![root];
        let mut open = vec![0];
        // How many tags inside a leaf block are open; they do not matter.
        let mut inline = 0;
        for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
            let kind = match event {
                Event::Start(_) if inline > 0 => {
                    inline += 1;
                    continue;
                }
                Event::Start(Tag::BlockQuote(_)) => Kind::Quote,
                Event::Start(Tag::List(None)) => Kind::Bullets,
                Event::Start(Tag::List(Some(_))) => Kind::Numbers,
                Event::Start(Tag::Item) => Kind::Item,
                Event::Start(Tag::CodeBlock(pulldown_cmark::CodeBlockKind::Fenced(_))) => Kind::Fence,
                Event::Start(_) => Kind::Other,
                Event::End(_) if inline > 1 => {
                    inline -= 1;
                    continue;
                }
                Event::End(_) => {
                    inline = 0;
                    open.pop();
                    continue;
                }
                // The text of an item in a tight list has no paragraph around it.
                Event::Text(_) | Event::Rule if inline == 0 => Kind::Other,
                _ => continue,
            };
            let parent = *open.last().expect("the document is open");
            let leaf = matches!(event, Event::Text(_) | Event::Rule);
            // An item starts where its list does, in what the list is in.
            let around = if kind == Kind::Item { nodes[parent].parent } else { parent };
            let from = nodes[around].content_start(text, range.start);
            let written = range.start + text[range.clone()].trim_end().len();
            let end = line_end(text, written.max(range.start));
            let id = nodes.len();
            nodes[parent].children.push(id);
            nodes.push(Node { kind, range: from..end, parent, children: Vec::new() });
            if !leaf {
                open.push(id);
                inline = usize::from(matches!(kind, Kind::Other | Kind::Fence));
            }
        }
        Self(nodes)
    }

    fn list_of(&self, item: usize) -> &Node {
        &self.0[self.0[item].parent]
    }

    /// The innermost block that starts before `offset` and holds it.
    fn at(&self, offset: usize) -> usize {
        let mut node = 0;
        loop {
            let holds = |&&n: &&usize| self.0[n].range.start < offset && offset <= self.0[n].range.end;
            match self.0[node].children.iter().find(holds) {
                Some(&next) => node = next,
                None => return node,
            }
        }
    }

    /// The block Backspace at `offset` works on: also the last item of a list that ended just
    /// before, on an indented line under it.
    fn at_for_delete(&self, offset: usize) -> usize {
        let mut node = self.at(offset);
        let mut end = offset;
        loop {
            let before = |&&n: &&usize| self.0[n].range.end <= end && self.0[n].range.start < end;
            let Some(&last) = self.0[node].children.iter().rev().find(before) else { return node };
            if !matches!(self.0[last].kind, Kind::Bullets | Kind::Numbers) {
                return node;
            }
            let Some(&item) = self.0[last].children.last() else { return node };
            (node, end) = (item, self.0[item].range.end);
        }
    }

    /// The quotes and list items around `node`, from the outside in. Empty in a code fence.
    fn marks(&self, node: usize, text: &str) -> Vec<Mark> {
        let mut around = Vec::new();
        let mut at = node;
        while at != 0 {
            match self.0[at].kind {
                Kind::Fence => return Vec::new(),
                Kind::Item | Kind::Quote => around.push(at),
                _ => {}
            }
            at = self.0[at].parent;
        }
        around.into_iter().rev().filter_map(|n| self.mark(n, text)).collect()
    }

    fn mark(&self, node: usize, text: &str) -> Option<Mark> {
        let start = self.0[node].range.start;
        let from = start - line_start(text, start);
        let line = &text[start..line_end(text, start)];
        let rest = line.trim_start_matches(' ');
        let before = line.len() - rest.len();
        if self.0[node].kind == Kind::Quote {
            let after = rest.strip_prefix('>')?.starts_with(' ');
            let to = from + before + 1 + usize::from(after);
            return Some(Mark {
                from,
                to,
                before: 0,
                after: usize::from(after),
                sign: ">".into(),
                item: None,
            });
        }
        let (sign, number) = match self.list_of(node).kind {
            Kind::Numbers => {
                let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
                let sign = rest[digits..].chars().next().filter(|c| ".)".contains(*c))?;
                (sign.to_string(), Some((rest[..digits].parse().ok()?, digits)))
            }
            _ => {
                let sign = rest.chars().next().filter(|c| "-+*".contains(*c))?;
                let task = &rest[1..];
                let box_at = task.len() - task.trim_start_matches(' ').len();
                let task = task.get(..box_at + 3).filter(|t| {
                    (1..=4).contains(&box_at)
                        && matches!(&t[box_at..], "[ ]" | "[x]" | "[X]")
                        && task[box_at + 3..].starts_with(' ')
                });
                (task.map_or(sign.to_string(), |_| format!("{sign}{}[ ]", " ".repeat(box_at))), None)
            }
        };
        let marked = before + sign.len() + number.map_or(0, |(_, digits)| digits);
        let mut after = line.len() - marked - line[marked..].trim_start_matches(' ').len();
        if number.is_none() && after == 0 {
            return None;
        }
        // Four spaces more are an indented code block in the item.
        if after > 4 || (after == 4 && number.is_some()) {
            after = 1.max(after - 4);
        }
        let item = Some((node, number.map(|(n, _)| n)));
        Some(Mark { from, to: from + marked + after, before, after, sign, item })
    }

    /// Whether blank lines separate the items of a list.
    fn is_loose(&self, list: &Node, text: &str) -> bool {
        let [first, second, ..] = list.children[..] else { return false };
        let end = self.0[first].range.end;
        let last_line = &text[line_start(text, end)..line_end(text, end)];
        let empty = last_line.chars().all(|c| c.is_whitespace() || c == '>');
        let between = text[end..self.0[second].range.start].matches('\n').count();
        between > usize::from(!empty)
    }

    /// Numbers the items after `item` again, one higher than now plus `by`, as long as they count up.
    fn renumber(&self, item: usize, by: i64, text: &str, changes: &mut Vec<(Range<usize>, String)>) {
        let items = &self.list_of(item).children;
        let from = items.iter().position(|n| *n == item).unwrap_or(0);
        let mut previous: Option<i64> = None;
        for &item in &items[from..] {
            let start = self.0[item].range.start;
            let line = &text[start..line_end(text, start)];
            let rest = line.trim_start();
            let start = start + line.len() - rest.len();
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            let Ok(number) = rest[..digits].parse::<i64>() else { return };
            if let Some(previous) = previous {
                if number != previous + 1 {
                    return;
                }
                changes.push((start..start + digits, (previous + 2 + by).to_string()));
            }
            previous = Some(number);
        }
    }
}

impl Node {
    /// Where on the line of `offset` the text of this block's child there starts. Only spaces are
    /// between the two.
    fn content_start(&self, text: &str, offset: usize) -> usize {
        let line = line_start(text, offset);
        let spaces = &text[line..offset];
        let start = line + spaces.trim_end_matches(' ').len();
        match self.kind {
            Kind::Quote => offset.min(start + usize::from(text[start..offset].starts_with(' '))),
            Kind::Item => {
                let first = &text[self.range.start..line_end(text, self.range.start)];
                let mark = first.trim_start_matches(' ');
                let digits = mark.bytes().take_while(u8::is_ascii_digit).count();
                let sign = first.len() - mark.len() + digits + 1;
                let after = first[sign.min(first.len())..].bytes().take_while(|b| *b == b' ').count();
                let after = if (1..=4).contains(&after) { after } else { 1 };
                let column = self.range.start - line_start(text, self.range.start) + sign + after;
                offset.min(start.max(line + column))
            }
            _ => start,
        }
    }
}

/// The mark of a quote or a list item, as columns of the line it is on.
struct Mark {
    from: usize,
    /// Where the text after it starts.
    to: usize,
    before: usize,
    after: usize,
    /// `>`, `-`, `.`, `- [ ]`, …
    sign: String,
    /// The list item, with its number in a numbered list.
    item: Option<(usize, Option<i64>)>,
}

impl Mark {
    /// Spaces as wide as the mark. A quote keeps its `>`.
    fn blank(&self, width: Option<usize>, trailing: bool) -> String {
        let mut blank = " ".repeat(self.before);
        if self.item.is_none() {
            blank.push('>');
        }
        match width {
            Some(width) => blank.extend(std::iter::repeat_n(' ', width.saturating_sub(blank.len()))),
            None => {
                let rest = (self.to - self.from).saturating_sub(blank.len() + self.after);
                blank.extend(std::iter::repeat_n(' ', rest + if trailing { self.after } else { 0 }));
            }
        }
        blank
    }

    /// The mark for the item `add` after this one.
    fn next(&self, add: i64) -> String {
        let number = self.item.and_then(|(_, n)| n).map_or(String::new(), |n| (n + add).to_string());
        format!("{}{number}{}{}", " ".repeat(self.before), self.sign, " ".repeat(self.after))
    }
}

/// The marks a blank line of the innermost list needs.
fn blank_line(marks: &[Mark], line: &str) -> String {
    let mut insert = String::new();
    let outer = &marks[..marks.len() - 1];
    for (i, mark) in outer.iter().enumerate() {
        let width =
            (i + 1 < outer.len()).then(|| columns(line, marks[i + 1].from).saturating_sub(insert.len()));
        insert += &mark.blank(width, i + 1 < outer.len());
    }
    insert
}

/// How wide the first `to` bytes of a line are, with tab stops of 4.
pub(crate) fn columns(line: &str, to: usize) -> usize {
    line[..to_boundary(line, to)].chars().fold(0, |n, c| if c == '\t' { n + 4 - n % 4 } else { n + 1 })
}

fn to_boundary(line: &str, at: usize) -> usize {
    let mut at = at.min(line.len());
    while !line.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn after(line: &str, at: usize) -> &str {
    &line[to_boundary(line, at)..]
}

fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}

impl Document {
    /// Starts a new line with the marks of the lists and quotes the cursor is in. Returns false, and
    /// does nothing, outside of them.
    pub fn continue_markup(&mut self) -> bool {
        let edit = if self.selection.is_empty() { self.continued() } else { None };
        self.make(edit)
    }

    /// Takes away the list or quote mark right before the cursor. Returns false, and does nothing,
    /// if there is none.
    pub fn delete_markup(&mut self) -> bool {
        let edit = if self.selection.is_empty() { self.without_mark() } else { None };
        self.make(edit)
    }

    fn make(&mut self, edit: Option<Edit>) -> bool {
        let Some((changes, cursor)) = edit else { return false };
        let changes: Vec<_> = changes.iter().map(|(range, new)| (range.clone(), new.as_str())).collect();
        self.change(&changes, cursor..cursor, EditKind::Other);
        true
    }

    fn continued(&self) -> Option<Edit> {
        let (text, pos) = (self.text.as_str(), self.cursor());
        let tree = Tree::read(text);
        let start = line_start(text, pos);
        let (line, column) = (&text[start..line_end(text, pos)], pos - start);
        let mut marks = tree.marks(tree.at(pos), text);
        while marks.pop_if(|mark| mark.from > column).is_some() {}
        let inner = marks.last()?;
        if inner.to - inner.after > column {
            return None;
        }
        let empty = is_blank(after(line, inner.to));
        let previous = start.checked_sub(1).map(|end| line_start(text, end)..end);

        if let Some((item, number)) = inner.item.filter(|_| empty) {
            let items = &tree.list_of(item).children;
            let ends = |n: usize| items.get(n).map(|i| tree.0[*i].range.end);
            let above_is_blank = previous
                .as_ref()
                .is_some_and(|line| text[line.clone()].chars().all(|c| c.is_whitespace() || c == '>'));
            // On the first item, after the second, or under a blank line: one list less.
            if ends(0).is_some_and(|end| end >= pos) || ends(1).is_some_and(|end| end < pos) || above_is_blank
            {
                let outer = marks.len().checked_sub(2).map(|i| &marks[i]);
                let list = outer.and_then(|mark| Some((mark, mark.item?)));
                let (from, insert) = match list {
                    Some((mark, _)) => (start + mark.from, mark.next(1)),
                    None => (start + outer.map_or(0, |mark| mark.to), String::new()),
                };
                let cursor = from + insert.len();
                let mut changes = vec![(from..pos, insert)];
                if number.is_some() {
                    tree.renumber(item, -2, text, &mut changes);
                }
                if let Some((_, (item, Some(_)))) = list {
                    tree.renumber(item, 0, text, &mut changes);
                }
                return Some((changes, cursor));
            }
            // The second item moves down, so the list gets blank lines between its items.
            let insert = blank_line(&marks, line) + "\n";
            return Some((vec![(start..start, insert.clone())], pos + insert.len()));
        }

        if inner.item.is_none()
            && empty
            && let Some(previous) = previous
        {
            // Two empty quoted lines in a row end the quote.
            let above = &text[previous.clone()];
            let written = above.trim_end();
            if written.ends_with('>') && written.len() - 1 == inner.from {
                let end = line_end(text, pos);
                let from = previous.start + inner.from;
                let changes =
                    vec![(from..previous.end, String::new()), (start + inner.from..end, String::new())];
                return Some((changes, start - (previous.end - from) + inner.from));
            }
        }

        let mut changes = Vec::new();
        if let Some((item, Some(_))) = inner.item {
            tree.renumber(item, 0, text, &mut changes);
        }
        let continued = inner.item.is_some_and(|(item, _)| tree.0[item].range.start < start);
        let marked = line.bytes().take_while(|b| b.is_ascii_whitespace() || b"0123456789.)-+*>".contains(b));
        let mut insert = String::new();
        if !continued || marked.count() >= inner.to {
            for (i, mark) in marks.iter().enumerate() {
                insert += &match marks.get(i + 1) {
                    None if !continued => mark.next(1),
                    None => mark.blank(None, true),
                    Some(next) => {
                        mark.blank(Some(columns(line, next.from).saturating_sub(insert.len())), true)
                    }
                };
            }
        }
        if inner.item.is_some_and(|(item, _)| tree.is_loose(tree.list_of(item), text)) {
            insert = blank_line(&marks, line) + "\n" + &insert;
        }
        let from = start + line[..column].trim_end().len();
        let cursor = from + 1 + insert.len();
        changes.push((from..pos, "\n".to_owned() + &insert));
        Some((changes, cursor))
    }

    fn without_mark(&self) -> Option<Edit> {
        let (text, pos) = (self.text.as_str(), self.cursor());
        let tree = Tree::read(text);
        let start = line_start(text, pos);
        let (line, column) = (&text[start..line_end(text, pos)], pos - start);
        let marks = tree.marks(tree.at_for_delete(pos), text);
        let inner = marks.last()?;
        let one_space = inner.to - inner.after + usize::from(inner.after > 0);
        if column > one_space && line.get(one_space..column).is_some_and(is_blank) {
            return Some((vec![(start + one_space..pos, String::new())], start + one_space));
        }
        let first_line = inner.item.is_none_or(|(item, _)| start <= tree.0[item].range.start);
        let written = line.get(..inner.to).unwrap_or(line);
        if column != one_space || !(first_line || is_blank(written)) {
            return None;
        }
        let from = start + inner.from;
        let end = inner.to.min(line.len());
        if let Some((item, _)) = inner.item
            && tree.list_of(item).range.start < tree.0[item].range.start
            && line.get(inner.from..end).is_some_and(|mark| !is_blank(mark))
        {
            let insert = inner.blank(Some(columns(line, end) - columns(line, inner.from)), true);
            return Some((vec![(from..start + end, insert.clone())], from + insert.len()));
        }
        (from < pos).then(|| (vec![(from..pos, String::new())], from))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `|` is the cursor.
    fn document(marked: &str) -> Document {
        let at = marked.find('|').expect("a cursor");
        let mut doc = Document::new(marked.replacen('|', "", 1));
        doc.move_to(at, false);
        doc
    }

    fn shown(doc: &Document) -> String {
        let mut text = doc.text.clone();
        text.insert(doc.cursor(), '|');
        text
    }

    fn enter(marked: &str) -> String {
        let mut doc = document(marked);
        if doc.continue_markup() { shown(&doc) } else { "nothing".into() }
    }

    fn backspace(marked: &str) -> String {
        let mut doc = document(marked);
        if doc.delete_markup() { shown(&doc) } else { "nothing".into() }
    }

    // Many of these cases are from the tests of CodeMirror's `lang-markdown`.

    #[test]
    fn enter_starts_the_next_item() {
        assert_eq!(enter("- one|"), "- one\n- |");
        assert_eq!(enter("- one|two"), "- one\n- |two");
        assert_eq!(enter(" - one|"), " - one\n - |");
        assert_eq!(enter("- [x] done|"), "- [x] done\n- [ ] |");
        assert_eq!(enter("> quoted|"), "> quoted\n> |");
        assert_eq!(enter("> - one|"), "> - one\n> - |");
        assert_eq!(enter("- one\n  - two|"), "- one\n  - two\n  - |");
        assert_eq!(enter("- 中文|"), "- 中文\n- |");
        assert_eq!(enter("- foo |"), "- foo\n- |");
    }

    #[test]
    fn enter_numbers_the_items_after() {
        assert_eq!(enter("1. one|"), "1. one\n2. |");
        assert_eq!(enter("1. one|\n2. two\n3. three\n"), "1. one\n2. |\n3. two\n4. three\n");
        assert_eq!(enter("9) nine|"), "9) nine\n10) |");
        assert_eq!(enter("1. one|\n5. five"), "1. one\n2. |\n5. five", "only numbers that count up");
    }

    #[test]
    fn enter_on_an_empty_item_leaves_the_list() {
        assert_eq!(enter("- |"), "|");
        assert_eq!(enter("- one\n- two\n- |"), "- one\n- two\n|");
        assert_eq!(enter("- one\n- |"), "- one\n\n- |", "first it spreads a list of two");
        assert_eq!(enter("- one\n\n- |"), "- one\n\n|");
        assert_eq!(enter("- a\n  - b\n  - c\n  - |"), "- a\n  - b\n  - c\n- |");
        assert_eq!(enter("1. a\n2. b\n3. |\n4. c"), "1. a\n2. b\n|\n3. c");
        assert_eq!(enter("> - |"), "> |");
    }

    #[test]
    fn enter_keeps_blank_lines_between_items() {
        assert_eq!(enter("- one\n\n- two|"), "- one\n\n- two\n\n- |");
        assert_eq!(enter("> - one\n>\n> - two|"), "> - one\n>\n> - two\n>\n> - |");
    }

    #[test]
    fn enter_in_a_later_line_of_an_item_indents() {
        assert_eq!(enter("- one\n  more|"), "- one\n  more\n  |");
        assert_eq!(enter("- one\nlazy|"), "- one\nlazy\n|");
    }

    #[test]
    fn enter_on_a_second_empty_quoted_line_ends_the_quote() {
        assert_eq!(enter("> one\n> |"), "> one\n>\n> |");
        assert_eq!(enter("> one\n>\n> |"), "> one\n\n|");
    }

    #[test]
    fn enter_outside_marks_does_nothing() {
        assert_eq!(enter("text|"), "nothing");
        assert_eq!(enter("|- one"), "nothing");
        assert_eq!(enter("```\n- code|\n```"), "nothing");
        assert_eq!(enter("- one\n\ntext|"), "nothing");
        assert_eq!(enter("**|"), "nothing");
        assert_eq!(enter("---|"), "nothing");
    }

    #[test]
    fn backspace_takes_a_mark_away() {
        assert_eq!(backspace("- |one"), "|one");
        assert_eq!(backspace("- |"), "|");
        assert_eq!(backspace("> |one"), "|one");
        assert_eq!(backspace("> - |one"), "> |one");
        assert_eq!(backspace("- one\n- |two"), "- one\n  |two", "its text joins the item before");
        assert_eq!(backspace("- one\n  |"), "- one\n|");
        assert_eq!(backspace("1. one\n2. |"), "1. one\n   |");
        assert_eq!(backspace("-   |"), "- |", "extra spaces first");
    }

    #[test]
    fn backspace_elsewhere_does_nothing() {
        assert_eq!(backspace("- one|"), "nothing");
        assert_eq!(backspace("text|"), "nothing");
        assert_eq!(backspace("-|"), "nothing");
        assert_eq!(backspace("```\n- |\n```"), "nothing");
    }
}
