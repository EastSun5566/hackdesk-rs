//! Markdown analysis: what each source line is, and which source ranges are styled or hidden.
//!
//! The editor never turns Markdown into another document. It keeps the source text and asks this
//! module, after every edit, for three things:
//!
//! - `lines`: the block each source line belongs to (heading, quote, code, ...), which sets its
//!   font size and background.
//! - `spans`: inline styles over byte ranges of the source (bold, italic, link text, ...).
//! - `syntax`: byte ranges of Markdown punctuation (`**`, `# `, `](url)`, ...). [`display`] hides
//!   them on every line except the one with the cursor.
//!
//! The parser is pulldown-cmark. Its `into_offset_iter` gives each event the byte range it covers
//! in the source, which is the same approach Zed's `crates/markdown/src/parser.rs` takes.
//!
//! The rule for inline syntax is simple: for a tag such as `**bold**` or `[text](url)`, everything
//! between the tag's own range and the range of its children is syntax.

pub mod code;
pub mod csv;
pub mod display;
pub mod hfm;
pub mod index;
pub mod lists;
pub mod panels;
pub mod sections;
pub mod tables;

use code::{CodeFence, LineRole, code_fence};
use fancy_regex::Regex;
use hfm::{BlockKind, HiddenWidget, IconGlyph, LineDecorations, LineKind, MarkKind, TagName};
use lists::BulletStyle;
use pulldown_cmark::{Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};
use std::collections::HashMap;
use std::ops::{Range, RangeInclusive};
use std::rc::Rc;
use std::sync::LazyLock;

/// What kind of block a source line belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Block {
    #[default]
    Paragraph,
    /// An ATX heading, `# ` to `###### `.
    Heading(u8),
    /// A line inside a fenced or indented code block.
    Code,
    /// The opening or closing line of a fenced code block (```` ```js ````), or of front matter.
    Fence,
    /// A line of a code block made by indentation.
    IndentedCode,
    /// `---`, drawn as a rule.
    Rule,
}

/// Per-line facts. `quote_depth` is how many `>` the line is nested in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct LineInfo {
    pub block: Block,
    pub quote_depth: u8,
    /// The colour `[color=#…]` gives the bar of the quote the line is in, as 0xRRGGBB.
    pub quote_color: Option<u32>,
    /// The alert or container the line is in.
    pub panel: Option<Panel>,
    /// The fence or front matter the line is in.
    pub code: Option<CodeLine>,
    /// For the first line of a list item, how deep its marker is indented: two columns a level.
    pub list: Option<u8>,
    pub look: Look,
    /// Whether a small gap separates the line from the one above or below, where a panel touches
    /// text. See [`panels`].
    pub gap_above: bool,
    pub gap_below: bool,
}

/// How a line that is no block of its own stands out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Look {
    #[default]
    Plain,
    /// Quieter text: `$$` on its own.
    Subtle,
    /// Quieter text on a grey band: `[TOC]`, `###### tags:`, a table's source.
    Band,
    /// `{%youtube … %}` and the like.
    Embed,
}

/// A line of a panel of code: a fence, or front matter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CodeLine {
    /// The panel's lines, counting from 0.
    pub first: u32,
    pub last: u32,
    pub role: LineRole,
    /// The index in [`Analysis::fences`]; `None` for front matter.
    pub fence: Option<u32>,
}

/// Where the cursor is, for deciding what shows its source.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Active {
    selections: Vec<Range<usize>>,
    /// The lines of the selections' ends, in order.
    lines: Vec<usize>,
}

impl Active {
    pub fn new(selection: Range<usize>, line_ranges: &[Range<usize>]) -> Self {
        Self::many(vec![selection], line_ranges)
    }

    pub fn many(selections: Vec<Range<usize>>, line_ranges: &[Range<usize>]) -> Self {
        let line_of = |offset: usize| line_ranges.partition_point(|r| r.end < offset);
        let mut lines: Vec<_> = selections.iter().flat_map(|s| [line_of(s.start), line_of(s.end)]).collect();
        lines.sort_unstable();
        lines.dedup();
        Self { selections, lines }
    }

    /// Whether an end of a selection is on one of `lines`.
    pub fn on(&self, lines: &Range<usize>) -> bool {
        self.lines.get(self.lines.partition_point(|n| *n < lines.start)).is_some_and(|n| *n < lines.end)
    }

    fn touches(&self, range: &Range<usize>) -> bool {
        self.selections.iter().any(|s| s.start <= range.end && range.start <= s.end)
    }
}

impl LineInfo {
    /// Whether line `n` shows its source: the cursor is on it, or in the alert, container, fence
    /// or front matter it is part of. A container still being typed, with no closer, does not
    /// count, or editing below it would show the source of the rest of the note.
    pub fn shows_source(&self, n: usize, active: Option<&Active>) -> bool {
        let Some(active) = active else { return false };
        let within = |first: u32, last: u32| active.on(&(first as usize..last as usize + 1));
        active.on(&(n..n + 1))
            || self.code.is_some_and(|c| within(c.first, c.last))
            || self.panel.is_some_and(|p| {
                (p.kind == BlockKind::Alert || p.closer.is_some()) && within(p.first, p.last)
            })
    }
}

/// An alert (`> [!NOTE]`) or container (`:::info`) block. Lines count from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Panel {
    pub kind: BlockKind,
    /// `note`, `info`, …, lowercase.
    pub variant: &'static str,
    pub first: u32,
    pub last: u32,
    pub opener: u32,
    pub closer: Option<u32>,
}

/// An inline style. Several may overlap (bold inside a link).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inline {
    Strong,
    Emphasis,
    Strikethrough,
    Code,
    Link,
    /// The address in `[text](address)`, seen only while its source shows.
    Address,
    /// The title of an alert, in the alert's colour.
    AlertTitle(&'static str),
    /// A `[name=…]` or `[time=…]` tag's value.
    Tag,
    /// Front matter: `key:`, and `# comment`.
    FrontMatterKey,
    FrontMatterComment,
    /// `<span style="color: …">` and `background-color`, as 0xRRGGBB.
    Color(u32),
    Background(u32),
    /// Text in a colour of code: `[x]`, `&amp;`, `\\*`.
    Token(code::Token),
    /// HackMD's own marks, like `==mark==` or `<kbd>`.
    Hfm(MarkKind),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub range: Range<usize>,
    pub style: Inline,
}

/// A piece of syntax to hide on inactive lines. `replace` is shown instead, if any (a bullet for
/// `-`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Syntax {
    pub range: Range<usize>,
    pub replace: Option<Replacement>,
    /// For the syntax of a link, its index in [`Analysis::links`]. It shows only while the cursor
    /// touches that link, not anywhere on its line: a line of links would otherwise turn into a
    /// wall of addresses.
    pub link: Option<u32>,
}

impl Syntax {
    fn hide(range: Range<usize>) -> Self {
        Self { range, replace: None, link: None }
    }

    fn replace(range: Range<usize>, with: Replacement) -> Self {
        Self { range, replace: Some(with), link: None }
    }
}

/// What is shown in place of hidden syntax.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replacement {
    Text(&'static str),
    Atom(Atom),
    /// An alert's icon and its default title.
    AlertTitle(&'static str),
    /// A spoiler without a summary: a disclosure mark and "Details".
    Details {
        open: bool,
    },
}

/// Something drawn inside a line that is not the line's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Atom {
    Bullet(BulletStyle),
    Number {
        value: u64,
        delimiter: char,
    },
    Checkbox(bool),
    /// The arrow after a link that opens it; an index in [`Analysis::links`].
    OpenLink(u32),
    AlertIcon(&'static str),
    /// The triangle of a spoiler.
    Disclosure {
        open: bool,
    },
    /// The triangle before a `<summary>`.
    Summary,
    /// The sign shown for `<br>`.
    LineBreak,
    /// A line break in text that is not in the note: what follows starts a new row.
    NewRow,
    /// The icon before a `[name=…]` or `[time=…]` tag's value.
    TagIcon(TagName),
    /// A formula; an index in [`Analysis::math`], or in a line's own
    /// [`math`](display::DisplayLine::math).
    Math(u32),
    /// A Font Awesome icon.
    Icon(IconGlyph),
}

/// A link, an image or a bare address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub range: Range<usize>,
    pub url: String,
}

/// A formula within a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Math {
    pub tex: String,
    /// `$$…$$`: larger, on a row of its own.
    pub display: bool,
}

/// What a block of source is drawn as.
#[derive(Clone, Debug, PartialEq)]
pub enum Rich {
    /// A ```` ```mermaid ```` fence.
    Mermaid(String),
    /// A ```` ```math ```` fence, or lines between two lines of `$$`.
    Math(String),
    /// A ```` ```csvpreview ```` fence.
    Csv(csv::Csv),
    /// A line that is an image.
    Image(hfm::Image),
}

/// A block drawn as something else than its text while the cursor is outside it. An image also
/// stays, under its source, while the cursor is in it.
#[derive(Clone, Debug, PartialEq)]
pub struct RichBlock {
    pub content: Rich,
    /// The source lines it covers, fences and `$$` included.
    pub lines: Range<usize>,
}

/// A GFM table, drawn as a grid while the cursor is outside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableBlock {
    /// The source lines it covers, header and delimiter included.
    pub lines: Range<usize>,
    /// Each shown row's cells as absolute byte ranges, header first, delimiter left out. Rows are
    /// cut or padded to the header's width; a padded cell is an empty range at the row's end.
    pub rows: Vec<Vec<Range<usize>>>,
}

#[derive(Debug, Default)]
pub struct Analysis {
    /// One entry per source line (lines split on `\n`).
    pub lines: Vec<LineInfo>,
    pub spans: Vec<Span>,
    pub syntax: Vec<Syntax>,
    pub blocks: Vec<RichBlock>,
    pub tables: Vec<TableBlock>,
    pub fences: Vec<CodeFence>,
    pub links: Vec<Link>,
    pub math: Vec<Math>,
    /// For each line, the indices into `spans` and `syntax` that touch it, so a line can be
    /// built without scanning the whole document.
    pub line_spans: Vec<Vec<u32>>,
    pub line_syntax: Vec<Vec<u32>>,
}

impl Analysis {
    /// Spans that touch line `n`.
    pub fn spans_on(&self, n: usize) -> impl Iterator<Item = &Span> {
        self.line_spans.get(n).into_iter().flatten().map(|&i| &self.spans[i as usize])
    }

    /// Syntax that touches line `n`, in source order.
    pub fn syntax_on(&self, n: usize) -> impl Iterator<Item = &Syntax> {
        self.line_syntax.get(n).into_iter().flatten().map(|&i| &self.syntax[i as usize])
    }
}

/// For each line, the indices of the ranges that overlap it.
fn index_by_line<'a>(
    lines: &[Range<usize>],
    ranges: impl Iterator<Item = &'a Range<usize>>,
) -> Vec<Vec<u32>> {
    let mut index = vec![Vec::new(); lines.len()];
    for (i, r) in ranges.enumerate() {
        let first = lines.partition_point(|l| l.end < r.start);
        for (n, line) in lines.iter().enumerate().skip(first) {
            if n > first && line.start >= r.end.max(r.start + 1) {
                break;
            }
            let touches = if r.is_empty() {
                line.start <= r.start && r.start <= line.end
            } else {
                r.start < line.end && r.end > line.start
            };
            if touches {
                index[n].push(i as u32);
            }
        }
    }
    index
}

/// Byte ranges of each line, without the `\n`. A text ending in `\n` has an empty last line.
pub fn line_ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0;
    for (i, _) in text.match_indices('\n') {
        ranges.push(start..i);
        start = i + 1;
    }
    ranges.push(start..text.len());
    ranges
}

/// An open tag while walking events: where it started and the span of its children so far.
struct Open {
    tag_range: Range<usize>,
    children: Option<Range<usize>>,
    style: Option<Inline>,
    /// A link's address, and whether it is written inline: `[text](address)`.
    link: Option<(String, bool)>,
}

/// HackMD's decorations of the lines seen in the last analysis, by line text. An edit changes
/// few lines, so the next analysis finds most of them here. HackDesk's `hfm-document-index.ts`
/// caches the same way.
#[derive(Default)]
pub struct LineCache {
    lines: HashMap<String, Rc<LineDecorations>>,
    hits: usize,
}

impl LineCache {
    /// Lines found in the cache instead of being recognized again, since it was made.
    pub fn hits(&self) -> usize {
        self.hits
    }
}

pub fn analyze(text: &str) -> Analysis {
    analyze_cached(text, &mut LineCache::default())
}

/// `analyze`, reusing HackMD's decorations of lines that did not change since the last call.
pub fn analyze_cached(text: &str, cache: &mut LineCache) -> Analysis {
    let line_ranges = line_ranges(text);
    let mut out = Analysis { lines: vec![LineInfo::default(); line_ranges.len()], ..Default::default() };
    let line_of = |offset: usize| line_ranges.partition_point(|r| r.end < offset);
    // The lines `first` to `last` that a block's range covers. A range ends after its last line's
    // newline; step back into it.
    let lines_of =
        |range: &Range<usize>| line_of(range.start)..=line_of(range.end.saturating_sub(1).max(range.start));

    // Front matter is YAML: no Markdown or HackMD syntax is read inside it.
    let front_matter = index::front_matter_lines(text).map_or(0, |lines| *lines.end());
    front_matter_panel(text, &line_ranges[..front_matter], &mut out);
    let body = if front_matter == 0 { 0 } else { (line_ranges[front_matter - 1].end + 1).min(text.len()) };
    let mut panels: Vec<RangeInclusive<usize>> = Vec::new();
    if front_matter > 0 {
        panels.push(0..=front_matter - 1);
    }

    let options = Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_TABLES;
    let mut stack: Vec<Open> = Vec::new();
    let mut next_number = 1;
    let mut list_depth = 0_usize;
    let mut quote_depth = 0_usize;
    let numbers: HashMap<usize, (u64, char)> =
        lists::ordered_markers(text).into_iter().map(|m| (m.range.start, (m.value, m.delimiter))).collect();

    for (event, range) in Parser::new_ext(&text[body..], options).into_offset_iter() {
        let range = range.start + body..range.end + body;
        // Every event is a child of the innermost open tag: widen that tag's children range.
        if !matches!(event, Event::End(_))
            && let Some(open) = stack.last_mut()
        {
            let c = open.children.get_or_insert(range.clone());
            c.start = c.start.min(range.start);
            c.end = c.end.max(range.end);
        }

        match event {
            Event::Start(tag) => {
                let style = match &tag {
                    Tag::Strong => Some(Inline::Strong),
                    Tag::Emphasis => Some(Inline::Emphasis),
                    Tag::Strikethrough => Some(Inline::Strikethrough),
                    Tag::Link { .. } => Some(Inline::Link),
                    _ => None,
                };
                match &tag {
                    Tag::Heading { level, .. } => {
                        let lines = lines_of(&range);
                        let block = Block::Heading(heading_number(*level));
                        let (first, last) = (*lines.start(), *lines.end());
                        for info in &mut out.lines[lines] {
                            info.block = block;
                        }
                        // Hide the `#`s and the spaces after them, or the line under the title.
                        let start = range.start
                            + (text[range.clone()].len() - text[range.clone()].trim_start().len());
                        let hashes = text[start..].bytes().take_while(|b| *b == b'#').count();
                        if hashes > 0 {
                            let spaces = text[start + hashes..].bytes().take_while(|b| *b == b' ').count();
                            out.syntax.push(Syntax::hide(
                                line_ranges[first].start.max(range.start)..start + hashes + spaces,
                            ));
                        } else if last > first {
                            out.syntax.push(Syntax::hide(line_ranges[last].clone()));
                        }
                    }
                    Tag::CodeBlock(kind) => {
                        let lines = lines_of(&range);
                        let (first, last) = (*lines.start(), *lines.end());
                        if let pulldown_cmark::CodeBlockKind::Fenced(info) = kind {
                            let fence = code_fence(text, &line_ranges, first, last, &mut next_number);
                            for n in lines.clone() {
                                let role = fence.line_role(n + 1);
                                let content = matches!(role, LineRole::Content { .. });
                                out.lines[n].block = if content { Block::Code } else { Block::Fence };
                                out.lines[n].code = Some(CodeLine {
                                    first: first as u32,
                                    last: last as u32,
                                    role,
                                    fence: Some(out.fences.len() as u32),
                                });
                            }
                            if quote_depth == 0 {
                                panels.push(lines);
                            }
                            let inner = first + 1..if fence.closed { last } else { last + 1 };
                            let lines: Vec<&str> =
                                line_ranges[inner].iter().map(|r| &text[r.clone()]).collect();
                            if let Some(content) = rich_fence(info, || lines.join("\n")) {
                                out.blocks.push(RichBlock { content, lines: first..last + 1 });
                            }
                            out.fences.push(fence);
                        } else {
                            for info in &mut out.lines[lines] {
                                info.block = Block::IndentedCode;
                            }
                        }
                    }
                    Tag::Table(_) => {
                        let lines = lines_of(&range);
                        out.tables.push(table_block(text, &line_ranges, *lines.start()..*lines.end() + 1));
                    }
                    Tag::BlockQuote(_) => {
                        let lines = lines_of(&range);
                        for n in lines.clone() {
                            let info = &mut out.lines[n];
                            info.quote_depth += 1;
                            if let Some(marker) = quote_marker(text, line_ranges[n].clone(), info.quote_depth)
                            {
                                out.syntax.push(Syntax::hide(marker));
                            }
                        }
                        // Blocks nested in a quote share its bar; only the outermost quote is spaced.
                        if quote_depth == 0 {
                            panels.push(lines);
                        }
                        quote_depth += 1;
                    }
                    Tag::List(_) => list_depth += 1,
                    Tag::Item => {
                        // The item's range may start with the indentation before its marker.
                        let item = &text[range.clone()];
                        let start = range.start + item.len() - item.trim_start_matches([' ', '\t']).len();
                        let marker = list_marker(&text[start..range.end]);
                        if marker > 0 {
                            let n = line_of(start);
                            let indent = text[line_ranges[n].start..start].chars().count();
                            out.lines[n].list.get_or_insert((indent / 2).min(255) as u8);
                            let bullet = matches!(text.as_bytes()[start], b'-' | b'*' | b'+');
                            let after = &text[start + marker..line_ranges[n].end];
                            let spaces = after.len() - after.trim_start().len();
                            if bullet && is_task(after.trim_start()) {
                                // The checkbox stands in for the bullet.
                                out.syntax.push(Syntax::hide(start..start + marker + spaces));
                            } else if bullet {
                                let style = lists::bullet_style(list_depth.saturating_sub(1));
                                out.syntax.push(Syntax::replace(
                                    start..start + marker,
                                    Replacement::Atom(Atom::Bullet(style)),
                                ));
                            } else if let Some(&(value, delimiter)) = numbers.get(&start) {
                                let number = Atom::Number { value, delimiter };
                                out.syntax
                                    .push(Syntax::replace(start..start + marker, Replacement::Atom(number)));
                            }
                        }
                    }
                    _ => {}
                }
                let link = match tag {
                    Tag::Link { link_type, dest_url, .. } => {
                        Some((dest_url.into_string(), link_type == LinkType::Inline))
                    }
                    _ => None,
                };
                stack.push(Open { tag_range: range, children: None, style, link });
            }
            Event::End(end) => {
                match end {
                    TagEnd::List(_) => list_depth -= 1,
                    TagEnd::BlockQuote(_) => quote_depth -= 1,
                    _ => {}
                }
                let Some(open) = stack.pop() else { continue };
                let Some(style) = open.style else { continue };
                let tag = open.tag_range;
                // `[](url)` has no children: the whole tag is syntax.
                let content = open.children.unwrap_or(tag.start..tag.start);
                let link = open.link.map(|(url, shown)| {
                    out.links.push(Link { range: tag.clone(), url });
                    (out.links.len() - 1, shown)
                });
                // A link's syntax shows while the cursor is in the link; one that spans lines
                // always shows its source.
                let one_line = line_of(tag.start) == line_of(tag.end);
                let index = link.filter(|(_, inline)| *inline).map(|(i, _)| i as u32);
                for syntax in [tag.start..content.start, content.end..tag.end] {
                    if !syntax.is_empty() {
                        out.syntax.push(Syntax { range: syntax, replace: None, link: index });
                    }
                }
                if let Some((i, _)) = link
                    && one_line
                    && is_openable(&out.links[i].url)
                {
                    let arrow = Replacement::Atom(Atom::OpenLink(i as u32));
                    out.syntax.push(Syntax {
                        range: tag.end..tag.end,
                        replace: Some(arrow),
                        link: Some(i as u32),
                    });
                }
                if index.is_some() {
                    out.spans
                        .push(Span { range: address(text, content.end..tag.end), style: Inline::Address });
                }
                out.spans.push(Span { range: content, style });
                // Propagate this tag's whole range up as a child of its parent.
                if let Some(parent) = stack.last_mut() {
                    let c = parent.children.get_or_insert(tag.clone());
                    c.start = c.start.min(tag.start);
                    c.end = c.end.max(tag.end);
                }
            }
            Event::Rule => {
                let n = line_of(range.start);
                out.lines[n].block = Block::Rule;
                out.syntax.push(Syntax::hide(line_ranges[n].clone()));
            }
            Event::TaskListMarker(checked) => {
                let after = range.end..range.end + usize::from(text[range.end..].starts_with(' '));
                out.spans.push(Span { range: range.clone(), style: Inline::Token(code::Token::Number) });
                out.syntax.push(Syntax::replace(range, Replacement::Atom(Atom::Checkbox(checked))));
                if !after.is_empty() {
                    out.syntax.push(Syntax::hide(after));
                }
            }
            Event::Text(_) if escaped(text, range.start) => {
                let end = range.start + text[range.start..].chars().next().map_or(0, char::len_utf8);
                let style = Inline::Token(code::Token::Escape);
                out.spans.push(Span { range: range.start - 1..end, style });
                out.syntax.push(Syntax::hide(range.start - 1..range.start));
            }
            // `&amp;` is a text of its own that differs from its source.
            Event::Text(shown) if text[range.clone()].starts_with('&') && *shown != text[range.clone()] => {
                out.spans.push(Span { range, style: Inline::Token(code::Token::String) });
            }
            Event::Code(_) => {
                // Inline code has no children: count the backticks on each side.
                let ticks = text[range.clone()].bytes().take_while(|b| *b == b'`').count();
                let inner = range.start + ticks..range.end - ticks;
                out.syntax.push(Syntax::hide(range.start..inner.start));
                out.syntax.push(Syntax::hide(inner.end..range.end));
                out.spans.push(Span { range, style: Inline::Code });
            }
            _ => {}
        }
    }

    hackmd_syntax(text, &line_ranges, cache, &mut out);
    dollar_math(text, &line_ranges, &mut out);
    hackmd_panels(text, &line_ranges, &mut panels, &mut out);
    metadata_tags(text, &line_ranges, &mut out);
    let lines: Vec<&str> = line_ranges.iter().map(|r| &text[r.clone()]).collect();
    let gaps = panels::gaps(&lines, panels);
    for n in gaps.above {
        out.lines[n].gap_above = true;
    }
    for n in gaps.below {
        out.lines[n].gap_below = true;
    }
    // An empty range, the arrow after a link, comes before syntax that starts where it is.
    out.syntax.sort_by_key(|s| (s.range.start, s.range.end));
    out.line_spans = index_by_line(&line_ranges, out.spans.iter().map(|s| &s.range));
    out.line_syntax = index_by_line(&line_ranges, out.syntax.iter().map(|s| &s.range));
    out
}

/// What a fence shows in place of its text, if its language has a preview.
fn rich_fence(info: &str, text: impl Fn() -> String) -> Option<Rich> {
    match code::parse_fence_info(info).language.as_str() {
        "mermaid" => Some(Rich::Mermaid(text())),
        "math" | "tex" | "latex" => Some(Rich::Math(text())),
        "csvpreview" => {
            let options = info.trim_start().split_once(char::is_whitespace).map_or("", |(_, rest)| rest);
            Some(Rich::Csv(csv::parse_csv(&text(), options)))
        }
        _ => None,
    }
}

/// Finds the formulas between two lines that are `$$`. Code ends one that is still open.
fn dollar_math(text: &str, line_ranges: &[Range<usize>], out: &mut Analysis) {
    let mut opener = None;
    for (n, range) in line_ranges.iter().enumerate() {
        let info = &out.lines[n];
        if info.code.is_some() || info.block == Block::IndentedCode {
            opener = None;
        } else if text[range.clone()].trim() == "$$" {
            let Some(first) = opener.take() else {
                opener = Some(n);
                continue;
            };
            let source = &text[line_ranges[first].end..range.start];
            if !source.trim().is_empty() {
                let content = Rich::Math(source.trim().to_owned());
                out.blocks.push(RichBlock { content, lines: first..n + 1 });
            }
        }
    }
}

/// Adds HackMD's own syntax, line by line: its marks as spans, its delimiters as syntax, and
/// emoji shortcodes as syntax shown as the emoji. Code lines are left alone, except a fence's
/// options.
fn hackmd_syntax(text: &str, line_ranges: &[Range<usize>], cache: &mut LineCache, out: &mut Analysis) {
    // Lines not seen in this text drop out of the cache.
    let mut old = std::mem::take(&mut cache.lines);
    for (n, line) in line_ranges.iter().enumerate() {
        let info = out.lines[n];
        let block = info.block;
        let front_matter = info.code.is_some_and(|c| c.fence.is_none());
        if matches!(block, Block::Code | Block::IndentedCode) || front_matter {
            continue;
        }
        let source = &text[line.clone()];
        if let Some(image) = hfm::parse_image_line(source) {
            out.blocks.push(RichBlock { content: Rich::Image(image), lines: n..n + 1 });
        }
        let found = match cache.lines.get(source) {
            Some(found) => {
                cache.hits += 1;
                found.clone()
            }
            None => {
                let found = match old.remove(source) {
                    Some(found) => {
                        cache.hits += 1;
                        found
                    }
                    None => Rc::new(hfm::line_decorations(source)),
                };
                cache.lines.insert(source.to_owned(), found.clone());
                found
            }
        };
        let at = |r: &Range<usize>| line.start + r.start..line.start + r.end;
        for mark in &found.marks {
            if block == Block::Fence && mark.kind != MarkKind::FenceMeta {
                continue;
            }
            if mark.kind == MarkKind::Emoji {
                let name = &source[mark.range.start + 1..mark.range.end - 1];
                if let Some(emoji) = emojis::get_by_shortcode(name) {
                    out.syntax.push(Syntax::replace(at(&mark.range), Replacement::Text(emoji.as_str())));
                }
                continue;
            }
            if mark.kind == MarkKind::InlineMath {
                let range = at(&mark.range);
                // Dollars in inline code are code.
                if out.spans.iter().any(|s| s.style == Inline::Code && s.range.contains(&range.start)) {
                    continue;
                }
                let source = &source[mark.range.clone()];
                let display = source.starts_with("$$");
                let atom = Atom::Math(out.math.len() as u32);
                out.math.push(Math { tex: source.trim_matches('$').trim().to_owned(), display });
                out.syntax.push(Syntax::replace(range, Replacement::Atom(atom)));
            }
            for (property, color) in mark.style.iter().flat_map(|style| colors(style)) {
                let style =
                    if property == "color" { Inline::Color(color) } else { Inline::Background(color) };
                out.spans.push(Span { range: at(&mark.range), style });
            }
            if mark.kind == MarkKind::Autolink {
                let range = at(&mark.range);
                // The address of a Markdown link is part of that link, which has its own arrow.
                if out.links.iter().any(|l| l.range.contains(&range.start)) {
                    continue;
                }
                let link = out.links.len() as u32;
                out.syntax.push(Syntax {
                    range: range.end..range.end,
                    replace: Some(Replacement::Atom(Atom::OpenLink(link))),
                    link: Some(link),
                });
                out.links.push(Link { url: text[range.clone()].to_owned(), range });
            }
            out.spans.push(Span { range: at(&mark.range), style: Inline::Hfm(mark.kind) });
        }
        if block == Block::Fence {
            continue;
        }
        for (range, icon) in hfm::find_icons(source) {
            out.syntax.push(Syntax::replace(at(&range), Replacement::Atom(Atom::Icon(icon))));
        }
        for kind in &found.kinds {
            out.lines[n].look = match kind {
                LineKind::TagsLine | LineKind::Toc | LineKind::TableLine => Look::Band,
                LineKind::External(_) => Look::Embed,
                LineKind::MathBlock | LineKind::BlockquoteMeta => Look::Subtle,
                _ => continue,
            };
        }
        for hidden in &found.hidden {
            let replace = hidden.widget.map(|w| match w {
                HiddenWidget::LineBreak => Replacement::Atom(Atom::LineBreak),
                HiddenWidget::Disclosure => Replacement::Atom(Atom::Summary),
            });
            out.syntax.push(Syntax { range: at(&hidden.range), replace, link: None });
        }
    }
}

/// Marks the lines of alerts and containers, and hides their markers: an alert's `[!NOTE]`
/// becomes its title, a container's `:::info` and closing `:::` hide, a spoiler's `:::spoiler`
/// becomes a disclosure mark. A container still being typed, with no closer, keeps its opener.
fn hackmd_panels(
    text: &str,
    line_ranges: &[Range<usize>],
    panels: &mut Vec<RangeInclusive<usize>>,
    out: &mut Analysis,
) {
    let lines: Vec<&str> = line_ranges.iter().map(|r| &text[r.clone()]).collect();
    for block in hfm::block_ranges(&lines) {
        // A `:::` example inside code is code, not a container.
        let opener_info = out.lines[block.opener_line - 1];
        let code = opener_info.code.is_some() || opener_info.block == Block::IndentedCode;
        if block.kind == BlockKind::Table || code {
            continue;
        }
        // `block_ranges` counts lines from 1.
        let panel = Panel {
            kind: block.kind,
            variant: block.variant,
            first: block.start_line as u32 - 1,
            last: block.end_line as u32 - 1,
            opener: block.opener_line as u32 - 1,
            closer: block.closer.as_ref().map(|c| c.line as u32 - 1),
        };
        let lines_covered = panel.first as usize..=panel.last as usize;
        for info in &mut out.lines[lines_covered.clone()] {
            info.panel = Some(panel);
        }
        if block.kind == BlockKind::Container {
            panels.push(lines_covered);
        }
        let at = |line: u32, r: &Range<usize>| {
            let start = line_ranges[line as usize].start;
            start + r.start..start + r.end
        };
        let opener = &block.opener;
        let line = lines[panel.opener as usize];
        let hidden = match block.kind {
            BlockKind::Alert => vec![match &block.title {
                // A title of its own replaces the default one.
                Some(title) => {
                    let title = title.clone();
                    let style = Inline::AlertTitle(block.variant);
                    out.spans.push(Span { range: at(panel.opener, &title), style });
                    (opener.start..title.start, Some(Replacement::Atom(Atom::AlertIcon(block.variant))))
                }
                None => (opener.clone(), Some(Replacement::AlertTitle(block.variant))),
            }],
            _ if block.closer.is_none() => continue,
            _ if block.variant == "spoiler" => spoiler_opener(line, opener.clone()),
            _ => vec![(opener.clone(), None)],
        };
        if block.variant == "spoiler"
            && let Some(summary) = hfm::parse_spoiler_opener(line).and_then(|s| s.summary)
        {
            let style = Inline::Hfm(MarkKind::HtmlSummary);
            out.spans.push(Span { range: at(panel.opener, &summary), style });
        }
        out.syntax.extend(hidden.into_iter().map(|(r, replace)| Syntax {
            range: at(panel.opener, &r),
            replace,
            link: None,
        }));
        if let Some(closer) = &block.closer {
            out.syntax.push(Syntax::hide(at(closer.line as u32 - 1, &closer.range)));
        }
    }
}

/// What a spoiler opener hides, as HackDesk does: everything before its summary becomes a
/// disclosure mark, and its attributes hide. With no summary it reads "Details".
fn spoiler_opener(line: &str, opener: Range<usize>) -> Vec<(Range<usize>, Option<Replacement>)> {
    let Some(spoiler) = hfm::parse_spoiler_opener(line) else { return Vec::new() };
    let open = spoiler.open;
    let Some(summary) = spoiler.summary else {
        return vec![(opener, Some(Replacement::Details { open }))];
    };
    let mark = Replacement::Atom(Atom::Disclosure { open });
    let mut hidden = vec![(opener.start..summary.start, Some(mark))];
    match spoiler.params {
        Some(params) if params.start >= summary.end => hidden.push((summary.end..opener.end, None)),
        Some(params) if params.start > summary.start => hidden.push((params, None)),
        _ => {}
    }
    hidden
}

/// Shows `[name=…]` and `[time=…]` in lists and quotes as an icon and the value, hides
/// `[color=…]`, and paints the bar of the quote around it.
fn metadata_tags(text: &str, line_ranges: &[Range<usize>], out: &mut Analysis) {
    for (n, line) in line_ranges.iter().enumerate() {
        let info = out.lines[n];
        let code = info.code.is_some() || info.block == Block::IndentedCode;
        // The text of an item goes on over the lines under its marker.
        let in_item = || {
            (0..=n)
                .rev()
                .take_while(|&i| !text[line_ranges[i].clone()].trim().is_empty())
                .any(|i| out.lines[i].list.is_some())
        };
        let source = &text[line.clone()];
        if code || !source.contains('=') || !(info.quote_depth > 0 || in_item()) {
            continue;
        }
        for tag in hfm::find_metadata_tags(source) {
            let range = line.start + tag.range.start..line.start + tag.range.end;
            let value = range.end - 1 - tag.value.len()..range.end - 1;
            if tag.name != TagName::Color {
                let icon = Replacement::Atom(Atom::TagIcon(tag.name));
                out.syntax.push(Syntax::replace(range.start..value.start, icon));
                out.spans.push(Span { range: value.clone(), style: Inline::Tag });
                out.syntax.push(Syntax::hide(value.end..range.end));
                continue;
            }
            out.syntax.push(Syntax::hide(range));
            let quoted = |i: &usize| out.lines[*i].quote_depth > 0;
            if let Some(color) = css_color(&tag.value)
                && quoted(&n)
            {
                let first = (0..=n).rev().take_while(quoted).last().unwrap_or(n);
                let last = (n..line_ranges.len()).take_while(quoted).last().unwrap_or(n);
                for info in &mut out.lines[first..=last] {
                    info.quote_color.get_or_insert(color);
                }
            }
        }
    }
}

/// Front matter as a panel of code, with its keys set apart from their values.
fn front_matter_panel(text: &str, lines: &[Range<usize>], out: &mut Analysis) {
    static KEY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(\s*-?\s*)([^\s:#][^:#]*?:)(?=\s|$)").expect("a valid pattern"));
    let last = lines.len().saturating_sub(1);
    for (n, line) in lines.iter().enumerate() {
        let role = match n {
            0 => LineRole::Header,
            _ if n == last => LineRole::Footer,
            _ => LineRole::Content { last: false, number: None },
        };
        let content = n > 0 && n < last;
        out.lines[n].block = if content { Block::Code } else { Block::Fence };
        out.lines[n].code = Some(CodeLine { first: 0, last: last as u32, role, fence: None });
        let source = &text[line.clone()];
        if !content {
            out.syntax.push(Syntax::hide(line.clone()));
        } else if let Ok(Some(key)) = KEY.captures(source)
            && let Some(key) = key.get(2)
        {
            let range = line.start + key.start()..line.start + key.end();
            out.spans.push(Span { range, style: Inline::FrontMatterKey });
        } else if source.trim_start().starts_with('#') {
            out.spans.push(Span { range: line.clone(), style: Inline::FrontMatterComment });
        }
    }
}

/// The colours in an inline style that `hfm::safe_style` let through: `color` and
/// `background-color`, as 0xRRGGBB.
fn colors(style: &str) -> Vec<(&str, u32)> {
    let declarations = style.split(';').filter_map(|d| d.split_once(':'));
    declarations.filter_map(|(name, value)| Some((name.trim(), css_color(value.trim())?))).collect()
}

fn css_color(value: &str) -> Option<u32> {
    let c: svgtypes::Color = value.to_lowercase().parse().ok()?;
    Some(u32::from_be_bytes([0, c.red, c.green, c.blue]))
}

/// Whether text at `start` follows a backslash that escapes it.
fn escaped(text: &str, start: usize) -> bool {
    start > 0
        && text.as_bytes()[start - 1] == b'\\'
        && text[start..].starts_with(|c: char| c.is_ascii_punctuation())
}

fn is_task(item: &str) -> bool {
    ["[ ]", "[x]", "[X]"].iter().any(|mark| {
        item.strip_prefix(mark).is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
    })
}

/// The address in a link's `](address "title")`.
fn address(text: &str, syntax: Range<usize>) -> Range<usize> {
    let source = &text[syntax.clone()];
    let start = source.find('(').map_or(source.len(), |i| i + 1);
    let len = source[start..].find([' ', ')']).unwrap_or(source.len() - start);
    syntax.start + start..syntax.start + start + len
}

/// Whether a link gets an arrow that opens it: a web or mail address, or a path to a note.
pub fn is_openable(url: &str) -> bool {
    safe_external_link(url).is_some() || relative_note_link(url).is_some()
}

/// `url`, if it is a web or mail address.
fn safe_external_link(url: &str) -> Option<&str> {
    let url = url.trim().trim_start_matches('<').trim_end_matches('>');
    let (scheme, rest) = url.split_once(':')?;
    let web = ["http", "https"].iter().any(|s| scheme.eq_ignore_ascii_case(s)) && rest.starts_with("//");
    let mail = scheme.eq_ignore_ascii_case("mailto") && !rest.is_empty();
    ((web && rest.len() > 2) || mail).then_some(url)
}

/// `url`, if it is a relative link to a Markdown note, such as `./plan.md` or `../notes/a.md#goals`.
pub fn relative_note_link(url: &str) -> Option<&str> {
    let url = url.trim().trim_start_matches('<').trim_end_matches('>');
    let path = &url[..url.find(['?', '#']).unwrap_or(url.len())];
    let scheme = url.split_once(':').is_some_and(|(s, _)| {
        s.starts_with(|c: char| c.is_ascii_alphabetic())
            && s.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    });
    let note = [".md", ".markdown"].iter().any(|e| path.to_lowercase().ends_with(e));
    (note && !scheme && !url.starts_with("//")).then_some(url)
}

/// The cells of the table on `lines`, cut or padded to the header's width.
fn table_block(text: &str, line_ranges: &[Range<usize>], lines: Range<usize>) -> TableBlock {
    let cells = |line: &Range<usize>| {
        tables::row_cell_ranges(&text[line.clone()])
            .into_iter()
            .map(|r| line.start + r.start..line.start + r.end)
            .collect::<Vec<_>>()
    };
    let header = cells(&line_ranges[lines.start]);
    let width = header.len();
    let mut rows = vec![header];
    for line in &line_ranges[lines.start + 2..lines.end] {
        let mut row = cells(line);
        row.resize(width, line.end..line.end);
        rows.push(row);
    }
    TableBlock { lines, rows }
}

fn heading_number(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// The range of the `depth`-th `>` (and one following space) on a line, if present.
fn quote_marker(text: &str, line: Range<usize>, depth: u8) -> Option<Range<usize>> {
    let bytes = text.as_bytes();
    let mut i = line.start;
    let mut seen = 0;
    while i < line.end {
        match bytes[i] {
            b' ' | b'\t' => i += 1,
            b'>' => {
                seen += 1;
                let start = i;
                i += 1;
                if i < line.end && bytes[i] == b' ' {
                    i += 1;
                }
                if seen == depth {
                    return Some(start..i);
                }
            }
            _ => return None,
        }
    }
    None
}

/// Length of a list item's marker and the space after it (`- `, `1. `), or 0.
fn list_marker(item: &str) -> usize {
    let b = item.as_bytes();
    let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
    let marker = match b.first() {
        Some(b'-' | b'*' | b'+') => 1,
        Some(_) if digits > 0 && matches!(b.get(digits), Some(b'.' | b')')) => digits + 1,
        _ => return 0,
    };
    if b.get(marker) == Some(&b' ') { marker + 1 } else { marker }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hidden(text: &str) -> Vec<&str> {
        analyze(text).syntax.iter().map(|s| &text[s.range.clone()]).filter(|s| !s.is_empty()).collect()
    }

    fn styled(text: &str, style: Inline) -> Vec<&str> {
        analyze(text).spans.iter().filter(|s| s.style == style).map(|s| &text[s.range.clone()]).collect()
    }

    #[test]
    fn inline_syntax_is_what_surrounds_the_content() {
        let t = "a **bold** _it_ ~~gone~~ `code` [link](https://hackmd.io)";
        assert_eq!(hidden(t), ["**", "**", "_", "_", "~~", "~~", "`", "`", "[", "](https://hackmd.io)"]);
        assert_eq!(styled(t, Inline::Strong), ["bold"]);
        assert_eq!(styled(t, Inline::Code), ["`code`"]);
        assert_eq!(styled(t, Inline::Link), ["link"]);
    }

    #[test]
    fn nested_inline_styles() {
        let t = "**bold _and italic_**";
        assert_eq!(hidden(t), ["**", "_", "_", "**"]);
        assert_eq!(styled(t, Inline::Strong), ["bold _and italic_"]);
    }

    #[test]
    fn headings_have_a_level_and_hide_their_hashes() {
        let t = "# One\ntext\n### Three";
        let a = analyze(t);
        let blocks: Vec<_> = a.lines.iter().map(|l| l.block).collect();
        assert_eq!(blocks, [Block::Heading(1), Block::Paragraph, Block::Heading(3)]);
        assert_eq!(hidden(t), ["# ", "### "]);
    }

    #[test]
    fn fenced_code_lines() {
        let t = "```js\nlet a = 1;\n```\nafter";
        let blocks: Vec<_> = analyze(t).lines.iter().map(|l| l.block).collect();
        assert_eq!(blocks, [Block::Fence, Block::Code, Block::Fence, Block::Paragraph]);
    }

    #[test]
    fn quotes_and_lists() {
        let t = "> quoted\n> > deeper\n\n- item\n1. one";
        let a = analyze(t);
        assert_eq!(a.lines[0].quote_depth, 1);
        assert_eq!(a.lines[1].quote_depth, 2);
        assert_eq!(hidden(t), ["> ", "> ", "> ", "- ", "1. "]);
        assert_eq!(a.lines.iter().map(|l| l.list).collect::<Vec<_>>(), [None, None, None, Some(0), Some(0)]);
    }

    #[test]
    fn an_indented_top_level_item_still_gets_a_bullet() {
        assert_eq!(hidden("# H\n\n  - item"), ["# ", "- "]);
    }

    #[test]
    fn mermaid_and_display_math_blocks() {
        let t = "intro\n```mermaid\ngraph LR\n  A --> B\n```\n$$\nx^2\n$$\ninline $$y$$ stays in its line\n\
                 ```csvpreview header=\"true\"\na,b\n1,2\n```\n![a photo](p.png =50%x)\n\
                 ```\n![](code.png)\n$$\n```\n$$\nnever closed";
        let mut blocks = analyze(t).blocks;
        blocks.sort_by_key(|b| b.lines.start);
        assert_eq!(blocks.len(), 4, "{blocks:?}");
        assert_eq!(blocks[0].lines, 1..5);
        assert_eq!(blocks[0].content, Rich::Mermaid("graph LR\n  A --> B".into()));
        assert_eq!(blocks[1].lines, 5..8);
        assert_eq!(blocks[1].content, Rich::Math("x^2".into()));
        assert_eq!(blocks[2].lines, 9..13);
        let Rich::Csv(table) = &blocks[2].content else { panic!("{:?}", blocks[2]) };
        assert_eq!(table.header.as_ref().unwrap(), &["a", "b"]);
        assert_eq!(blocks[3].lines, 13..14);
        let Rich::Image(image) = &blocks[3].content else { panic!("{:?}", blocks[3]) };
        assert_eq!((image.src.as_str(), image.width.unwrap().value), ("p.png", 50.));
    }

    #[test]
    fn cjk_offsets_are_byte_offsets() {
        let t = "中文**粗體**字";
        assert_eq!(styled(t, Inline::Strong), ["粗體"]);
        assert_eq!(hidden(t), ["**", "**"]);
    }

    #[test]
    fn the_line_cache_reuses_unchanged_lines_and_answers_the_same() {
        let before = "==a==\n:tada:\n\n==a==\nplain";
        let after = "==a==\n:tada: x\n\n==a==\nplain";
        let mut cache = LineCache::default();
        analyze_cached(before, &mut cache);
        let hits = cache.hits();
        let cached = analyze_cached(after, &mut cache);
        // Four of five lines are unchanged.
        assert_eq!(cache.hits() - hits, 4);
        let fresh = analyze(after);
        assert_eq!(cached.spans, fresh.spans);
        assert_eq!(cached.syntax, fresh.syntax);
        // The changed line's old decorations are gone.
        assert!(!cache.lines.contains_key(":tada:"));
    }

    #[test]
    fn tables_list_their_cells_header_first() {
        let text = "intro\n\n| A | B |\n| - | - |\n| 1 |\n| 2 | 3 | 4 |\n\n```\n| x | y |\n| - | - |\n```";
        let a = analyze(text);
        assert_eq!(a.tables.len(), 1, "a table in a code block is code");
        let table = &a.tables[0];
        assert_eq!(table.lines, 2..6);
        let cells: Vec<Vec<&str>> =
            table.rows.iter().map(|r| r.iter().map(|c| &text[c.clone()]).collect()).collect();
        assert_eq!(cells, [["A", "B"], ["1", ""], ["2", "3"]]);
        // The padded cell sits at the end of its row.
        assert_eq!(table.rows[1][1].start, text.find("| 1 |").unwrap() + 5);
    }
}
