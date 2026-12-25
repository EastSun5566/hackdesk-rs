//! A note's headings as sections, and the edits that move one. The Outline view shows them.
//!
//! A section is a heading and the text up to the next one. What separates sections, such as blank
//! lines and the `---` between slides, belongs to none, so it stays where it is when one moves:
//!
//! ```
//! use hackdesk_markdown::sections::{Sections, apply};
//!
//! let note = "# One\n\n---\n\n# Two";
//! let moved = Sections::of(note).move_to(note, 1, 0, 1).unwrap();
//! assert_eq!(apply(note, &moved.edits), "# Two\n\n---\n\n# One");
//! ```

use crate::{index, line_ranges};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::collections::{HashMap, HashSet};
use std::ops::{Deref, Range, RangeInclusive};

const MAX_LEVEL: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// Stays the same when the section moves. Sections with the same title are told apart by their
    /// order.
    pub key: String,
    /// The heading as it reads: `**Bold** and [a link](x)` is "Bold and a link".
    pub title: String,
    /// 1 for `#`, up to 6.
    pub level: usize,
    /// From its heading, or a comment right above it such as a slide's, to the end of its text.
    pub range: Range<usize>,
    /// The heading's own lines.
    pub heading: Range<usize>,
    /// The words in it, without the sections under it.
    pub words: usize,
}

/// Text to put in place of a range.
pub type Edit = (Range<usize>, String);

/// A section's way to its new place.
#[derive(Debug)]
pub struct Moved {
    pub edits: Vec<Edit>,
    /// The sections after the edits, and which of them is the moved one.
    pub sections: Sections,
    pub index: usize,
}

/// The sections of a note, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sections(Vec<Section>);

impl Deref for Sections {
    type Target = [Section];

    fn deref(&self) -> &[Section] {
        &self.0
    }
}

struct Heading {
    level: usize,
    title: String,
    lines: Range<usize>,
}

impl Sections {
    /// Every heading of `note` but those in a quote, a list, a `:::` container or `<details>`.
    pub fn of(note: &str) -> Self {
        let lines = line_ranges(note);
        let body = index::front_matter_lines(note).map_or(0, |front| *front.end());
        let blocks = Blocks::read(note, &lines, body);
        let is_blank = |line: usize| note[lines[line].clone()].trim().is_empty();
        // The heading's line, or that of the first comment right above it.
        let first_line = |heading: &Heading| {
            let mut first = heading.lines.start;
            loop {
                let mut above = first;
                while above > body && is_blank(above - 1) {
                    above -= 1;
                }
                match blocks.comments.get(&above) {
                    Some(comment) => first = *comment,
                    None => return first,
                }
            }
        };
        let first_lines: Vec<usize> = blocks.headings.iter().map(first_line).collect();

        let mut seen: HashMap<String, usize> = HashMap::new();
        let sections =
            blocks.headings.into_iter().enumerate().map(|(i, Heading { level, title, lines: own })| {
                let mut end = first_lines.get(i + 1).copied().unwrap_or(lines.len());
                while end > own.end && (is_blank(end - 1) || blocks.rules.contains(&(end - 1))) {
                    end -= 1;
                }
                let count = seen.entry(title.clone()).or_default();
                *count += 1;
                let heading = lines[own.start].start..lines[own.end - 1].end;
                let range = lines[first_lines[i]].start..lines[end - 1].end;
                Section {
                    key: format!("{count} {title}"),
                    words: count_words(&title) + count_words(&note[heading.end..range.end]),
                    title,
                    level,
                    range,
                    heading,
                }
            });
        Self(sections.collect())
    }

    /// The sections that `index` is under, from the closest.
    pub fn above(&self, index: usize) -> Vec<usize> {
        let mut level = self[index].level;
        let mut above = Vec::new();
        for at in (0..index).rev() {
            if self[at].level < level {
                above.push(at);
                level = self[at].level;
            }
        }
        above
    }

    /// The index after a section and all the sections under it.
    pub fn end(&self, index: usize) -> usize {
        let under = self[index + 1..].iter().take_while(|s| s.level > self[index].level);
        index + 1 + under.count()
    }

    /// The levels a section can have before the section `gap`. It never skips a level, and never takes
    /// in the sections after it. `None` when it cannot go there.
    pub fn levels_at(&self, index: usize, gap: usize) -> Option<RangeInclusive<usize>> {
        let (end, level) = (self.end(index), self[index].level);
        let inside = gap > index && gap < end;
        let before = |i: usize| i.checked_sub(1).and_then(|i| self.get(i));
        let above = before(if inside || gap == end { index } else { gap });
        let below = self.get(if inside || gap == index { end } else { gap });
        let depth = self[index..end].iter().map(|s| s.level).max().unwrap_or(level) - level;
        let min = below.map_or(1, |s| s.level);
        let max = above.map_or(level, |s| s.level + 1).max(min).min(MAX_LEVEL - depth);
        (min <= max).then_some(min..=max)
    }

    /// The sections in a range that are not under another one of them.
    fn outermost(&self, range: Range<usize>) -> Vec<usize> {
        let mut found = Vec::new();
        let mut at = range.start;
        while at < range.end {
            found.push(at);
            at = self.end(at);
        }
        found
    }

    /// The edits that move a section, with those under it, before the section `gap` (or to the end)
    /// and give it `level`. `None` when the headings would not come out as asked, as when the last
    /// section has a code fence without an end, which would take in what follows it.
    pub fn move_to(&self, note: &str, index: usize, gap: usize, level: usize) -> Option<Moved> {
        let end = self.end(index);
        let moved = &self[index..end];
        let own = self[index].level;
        let whole = moved[0].range.start..moved[moved.len() - 1].range.end;
        let relevel: Vec<Edit> = if level == own {
            Vec::new()
        } else {
            moved.iter().map(|s| with_level(note, s, s.level + level - own)).collect()
        };

        let edits = if (index..=end).contains(&gap) {
            relevel
        } else {
            let inner: Vec<Edit> = relevel
                .into_iter()
                .map(|(r, text)| (r.start - whole.start..r.end - whole.start, text))
                .collect();
            let text = apply(&note[whole.clone()], &inner);
            let up = gap < index;
            // The spaces between the moved section and those it passes keep their order. Those
            // sections move over by one, so each space takes the text of its neighbour.
            let after: Vec<usize> = if up {
                self.outermost(gap..index).into_iter().skip(1).chain([index]).collect()
            } else {
                self.outermost(end..gap)
            };
            let spaces: Vec<Range<usize>> =
                after.iter().map(|&i| self[i - 1].range.end..self[i].range.start).collect();
            let (first, last) = (&spaces[0], &spaces[spaces.len() - 1]);
            let swap = |(to, from): (&Range<usize>, &Range<usize>)| {
                let insert = &note[from.clone()];
                (note[to.clone()] != *insert).then(|| (to.clone(), insert.to_owned()))
            };
            let pairs = spaces.iter().zip(&spaces[1..]);
            let mut edits: Vec<Edit> = if up {
                pairs.filter_map(swap).collect()
            } else {
                pairs.filter_map(|(a, b)| swap((b, a))).collect()
            };
            if up {
                let start = self[gap].range.start;
                edits.insert(0, (start..start, text + &note[first.clone()]));
                edits.push((last.start..whole.end, String::new()));
            } else {
                let to = self[gap - 1].range.end;
                edits.insert(0, (whole.start..first.end, String::new()));
                edits.push((to..to, note[last.clone()].to_owned() + &text));
            }
            edits
        };

        let mut expected: Vec<(&str, usize)> =
            self[..index].iter().chain(&self[end..]).map(|s| (s.title.as_str(), s.level)).collect();
        let at = if gap <= index { gap } else { index.max(gap - moved.len().min(gap)) };
        expected.splice(at..at, moved.iter().map(|s| (s.title.as_str(), s.level + level - own)));
        let sections = Self::of(&apply(note, &edits));
        sections.iter().map(|s| (s.title.as_str(), s.level)).eq(expected).then_some(Moved {
            edits,
            sections,
            index: at,
        })
    }
}

/// The edit that gives a section's heading another level.
fn with_level(note: &str, section: &Section, level: usize) -> Edit {
    let source = &note[section.heading.clone()];
    let next = "#".repeat(level);
    let indent = source.len() - source.trim_start_matches(' ').len();
    let hashes = source[indent..].bytes().take_while(|b| *b == b'#').count();
    if hashes > 0 {
        let from = section.heading.start + indent;
        return (from..from + hashes, next);
    }
    // Underlined with `===` or `---`, which say only 1 and 2.
    let mut lines: Vec<&str> = source.lines().map(str::trim).collect();
    lines.pop();
    (section.heading.clone(), format!("{next} {}", lines.join(" ")))
}

/// `text` with every edit made. The edits are for the text as it is, and do not overlap.
pub fn apply(text: &str, edits: &[Edit]) -> String {
    let mut edits: Vec<&Edit> = edits.iter().collect();
    edits.sort_by_key(|(range, _)| range.start);
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (range, insert) in edits {
        out.push_str(&text[at..range.start]);
        out.push_str(insert);
        at = range.end;
    }
    out.push_str(&text[at..]);
    out
}

/// What of a note's blocks says where its sections are. Lines count from 0.
#[derive(Default)]
struct Blocks {
    headings: Vec<Heading>,
    /// Lines that are a `---`.
    rules: HashSet<usize>,
    /// Blocks that hold only a comment: the line after each, and its first.
    comments: HashMap<usize, usize>,
}

impl Blocks {
    fn read(note: &str, lines: &[Range<usize>], body: usize) -> Self {
        let Some(from) = lines.get(body).map(|l| l.start) else { return Self::default() };
        let text = &note[from..];
        let line_of = |at: usize| lines.partition_point(|l| l.end < at + from);
        let lines_of = |range: &Range<usize>| {
            let used = text[range.clone()].trim_end().len().max(1);
            line_of(range.start)..line_of(range.start + used - 1) + 1
        };
        let mut found = Self::default();
        let mut wrapped = Wrapped::default();
        let mut depth = 0;
        let mut heading: Option<Heading> = None;
        for (event, range) in Parser::new_ext(text, Options::ENABLE_TABLES).into_offset_iter() {
            match event {
                Event::Start(tag) => {
                    if depth == 0 {
                        let own = lines_of(&range);
                        let source = &text[range];
                        match tag {
                            Tag::Heading { level, .. } => {
                                heading =
                                    Some(Heading { level: number(level), title: String::new(), lines: own });
                            }
                            Tag::HtmlBlock => {
                                let html = source.trim();
                                if html.starts_with("<!--") && html.find("-->") == html.len().checked_sub(3) {
                                    found.comments.insert(own.end, own.start);
                                }
                                wrapped.html(html, &own);
                            }
                            Tag::Paragraph => wrapped.paragraph(source, own.start),
                            _ => {}
                        }
                    }
                    depth += 1;
                }
                Event::End(tag) => {
                    depth -= 1;
                    if let (TagEnd::Heading(_), Some(mut done)) = (tag, heading.take_if(|_| depth == 0)) {
                        done.title = done.title.trim().to_owned();
                        found.headings.push(done);
                    }
                }
                Event::Rule if depth == 0 => {
                    found.rules.insert(line_of(range.start));
                }
                Event::Text(text) | Event::Code(text) => {
                    if let Some(heading) = &mut heading {
                        heading.title.push_str(&text);
                    }
                }
                Event::SoftBreak | Event::HardBreak => {
                    if let Some(heading) = &mut heading {
                        heading.title.push(' ');
                    }
                }
                _ => {}
            }
        }
        found
            .headings
            .retain(|h| !wrapped.done.iter().any(|w| w.start < h.lines.start && h.lines.start < w.end));
        found
    }
}

/// The lines from each `:::` or `<details>` to its end. A heading in there is not a section: moving it
/// would tear them apart. One without an end is only text.
#[derive(Default)]
struct Wrapped {
    done: Vec<Range<usize>>,
    /// The colons and the line of each container still open.
    containers: Vec<(usize, usize)>,
    details: Vec<usize>,
}

impl Wrapped {
    fn html(&mut self, html: &str, lines: &Range<usize>) {
        let html = html.to_ascii_lowercase();
        for (at, name) in html.match_indices("details") {
            let word_ends = !html[at + name.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_');
            if word_ends && html[..at].ends_with('<') {
                self.details.push(lines.start);
            } else if word_ends
                && html[..at].ends_with("</")
                && let Some(from) = self.details.pop()
            {
                self.done.push(from..lines.end);
            }
        }
    }

    fn paragraph(&mut self, source: &str, first: usize) {
        for (line, text) in source.lines().enumerate() {
            let line = first + line;
            let rest = text.trim_start_matches(':');
            let colons = text.len() - rest.len();
            if colons < 3 {
                continue;
            }
            if !rest.trim().is_empty() {
                self.containers.push((colons, line));
            } else if let Some(open) = self.containers.iter().rposition(|(c, _)| *c <= colons) {
                let (_, from) = self.containers[open];
                self.containers.truncate(open);
                self.done.push(from..line + 1);
            }
        }
    }
}

fn number(level: HeadingLevel) -> usize {
    level as usize
}

/// How many words a text has. Each Chinese, Japanese or Korean character is one; other text is split
/// at spaces.
///
/// ```
/// assert_eq!(hackdesk_markdown::sections::count_words("one two 中文"), 4);
/// ```
pub fn count_words(text: &str) -> usize {
    let mut count = 0;
    let mut in_word = false;
    for c in text.chars() {
        let own_word = is_cjk(c);
        let continues = !own_word && !c.is_whitespace();
        count += usize::from(own_word || (continues && !in_word));
        in_word = continues;
    }
    count
}

fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{2e80}'..='\u{2fd5}' | '々' | '〇' | '〡'..='〩' | '〸'..='〻'
        | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}'
        | '\u{3041}'..='\u{3096}' | 'ゝ'..='ゟ' | 'ァ'..='ヺ' | 'ヽ'..='ヿ' | '\u{31f0}'..='\u{31ff}' | 'ｦ'..='ﾟ'
        | '\u{1100}'..='\u{11ff}' | '\u{3131}'..='\u{318e}' | '\u{a960}'..='\u{a97c}' | '\u{ac00}'..='\u{d7ff}')
}

#[cfg(test)]
mod tests;
