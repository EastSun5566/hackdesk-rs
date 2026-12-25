//! Where Vim's motions go, and what its text objects hold.

use super::operator::Operator;
use super::*;

/// Where a motion goes.
#[derive(Clone, Debug)]
pub(super) struct Target {
    pub to: usize,
    /// A text object starts here rather than at the cursor.
    pub from: Option<usize>,
    /// Up to whole lines.
    pub lines: bool,
    /// The character at `to` counts.
    pub inclusive: bool,
    /// Goes to the end of a word: `cw` leaves the space.
    word: bool,
    jump: bool,
}

impl Target {
    fn to(to: usize) -> Self {
        Self { to, from: None, lines: false, inclusive: false, word: false, jump: false }
    }
    fn lines(self) -> Self {
        Self { lines: true, ..self }
    }
    fn inclusive(self) -> Self {
        Self { inclusive: true, ..self }
    }
    fn jump(self) -> Self {
        Self { jump: true, ..self }
    }
}

/// What a key means as a motion.
enum Moved {
    /// It is none.
    NotAMotion,
    /// There is nowhere to go.
    Nowhere,
    To(Target),
}

fn times(count: usize, from: usize, step: impl Fn(usize) -> usize) -> usize {
    let mut at = from;
    for _ in 0..count {
        let next = step(at);
        if next == at {
            break;
        }
        at = next;
    }
    at
}

impl Vim {
    /// Runs `key` (after `first`) as a motion, if it is one: moves the cursor or the end of the
    /// selection, or lets the waiting operator work on the text up to there.
    pub(super) fn motion_key(
        &mut self,
        doc: &mut Document,
        screen: &mut dyn Screen,
        key: &str,
        first: Option<&str>,
    ) -> bool {
        let from = self.cursor(doc).0;
        let column_before = self.column;
        let target = match self.motion(doc, screen, first, key, from) {
            Moved::NotAMotion => return false,
            Moved::Nowhere => {
                self.finish(doc, false);
                return true;
            }
            Moved::To(target) => target,
        };
        let keeps_column = matches!((first, key), (None, "j" | "k" | "$"));
        if !keeps_column {
            self.column = None;
        } else if key == "$" {
            self.column = Some(usize::MAX);
        } else if self.column.is_none() {
            self.column = Some(column_before.unwrap_or_else(|| column(&doc.text, from)));
        }
        if target.jump && self.operator.is_none() {
            self.jumped(from);
        }
        if let Some(operator) = self.operator {
            self.operate_to(doc, operator, from, &target);
            return true;
        }
        if let State::Visual { anchor, shape, .. } = self.state {
            let anchor = target.from.filter(|_| anchor == from).unwrap_or(anchor);
            let to = match target.from {
                // A text object ends before `to`.
                Some(from) => before(&doc.text, target.to).max(from),
                None => target.to.min(line_last(&doc.text, target.to)),
            };
            let shape = if target.from.is_some() && target.lines { Shape::Lines } else { shape };
            self.select(doc, anchor, to, shape);
        } else {
            self.place(doc, target.to);
        }
        self.finish(doc, false);
        true
    }

    fn operate_to(&mut self, doc: &mut Document, operator: Operator, from: usize, target: &Target) {
        let text = &doc.text;
        let origin = target.from.unwrap_or(from);
        let (start, mut end) = (origin.min(target.to), origin.max(target.to));
        if target.inclusive && target.to >= origin {
            end = after(text, end);
        }
        let landing = if operator.is_yank() && target.lines { target.to.min(from) } else { start };
        if target.lines {
            let range = line_start(text, start)..line_end(text, end);
            return self.operate(doc, operator, &[range], Shape::Lines, landing);
        }
        if target.from.is_none() && target.to > from {
            end = clipped(text, start, end);
        }
        if operator == Operator::Change && target.word {
            let kept = text[start..end].trim_end();
            if !kept.is_empty() {
                end = start + kept.len();
            }
        }
        self.operate(doc, operator, std::slice::from_ref(&(start..end)), Shape::Chars, landing);
    }

    fn jumped(&mut self, from: usize) {
        self.jumps.truncate(self.jump);
        self.jumps.retain(|at| *at != from);
        self.jumps.push(from);
        self.jump = self.jumps.len();
        self.marks.insert('\'', from);
    }

    /// `<C-o>` and `<C-i>`.
    pub(super) fn walk_jumps(&mut self, doc: &mut Document, back: bool, count: usize) {
        if back && self.jump == self.jumps.len() {
            // To come back here.
            self.jumps.push(doc.cursor());
        }
        let to = if back { self.jump.saturating_sub(count) } else { self.jump + count };
        if let Some(at) = self.jumps.get(to).copied() {
            self.jump = to;
            self.place(doc, at);
        }
    }

    /// The match of the search after (or before) `from`, going round at the ends of the text.
    pub(super) fn find_query(&self, text: &str, from: usize, forward: bool) -> Option<Range<usize>> {
        let query = self.query.as_ref()?;
        if forward {
            let rest = query.find_at(text, after(text, from)).filter(|m| m.start() > from);
            return rest.or_else(|| query.find(text)).map(|m| m.range());
        }
        let mut last = None;
        for found in query.find_iter(text) {
            if found.start() >= from && last.is_some() {
                break;
            }
            last = Some(found.range());
        }
        match last {
            Some(range) if range.start < from => Some(range),
            _ => query.find_iter(text).last().map(|m| m.range()),
        }
    }

    fn motion(
        &mut self,
        doc: &Document,
        screen: &mut dyn Screen,
        first: Option<&str>,
        key: &str,
        from: usize,
    ) -> Moved {
        let text = doc.text.as_str();
        let explicit = self.whole_count();
        let count = explicit.unwrap_or(1);
        let to = |at: usize| Moved::To(Target::to(at));
        let some = |target: Option<Target>| target.map_or(Moved::Nowhere, Moved::To);
        if let Some(first) = first {
            return self.motion_of_two(doc, screen, first, key, from);
        }
        match key {
            "h" => {
                some((from > line_start(text, from)).then(|| {
                    Target::to(times(count, from, |at| {
                        if at > line_start(text, at) { before(text, at) } else { at }
                    }))
                }))
            }
            "l" | " " => some((from < line_end(text, from)).then(|| {
                Target::to(times(
                    count,
                    from,
                    |at| if at < line_end(text, at) { after(text, at) } else { at },
                ))
            })),
            "j" | "k" => {
                let line = line_step(text, from, if key == "j" { count as isize } else { -(count as isize) });
                if line == line_start(text, from) {
                    return Moved::Nowhere;
                }
                let column = self.column.unwrap_or_else(|| column(text, from));
                Moved::To(Target::to(at_column(text, line, column)).lines())
            }
            "+" | "<CR>" | "_" | "-" => {
                let lines = match key {
                    "-" => -(count as isize),
                    "_" => count as isize - 1,
                    _ => count as isize,
                };
                Moved::To(Target::to(first_nonblank(text, line_step(text, from, lines))).lines())
            }
            "w" | "W" => Moved::To(Target {
                word: true,
                ..Target::to(times(count, from, |at| next_word(text, at, key == "W")))
            }),
            "e" | "E" => {
                Moved::To(Target::to(times(count, from, |at| word_end(text, at, key == "E"))).inclusive())
            }
            "b" | "B" => to(times(count, from, |at| previous_word(text, at, key == "B"))),
            "{" | "}" => {
                Moved::To(Target::to(times(count, from, |at| paragraph(text, at, key == "}"))).jump())
            }
            "(" | ")" => to(times(count, from, |at| sentence(text, at, key == ")"))),
            "0" => to(line_start(text, from)),
            "^" => to(first_nonblank(text, from)),
            "$" => {
                let line = line_step(text, from, count as isize - 1);
                let end = line_last(text, line);
                Moved::To(Target { inclusive: end < line_end(text, line), ..Target::to(end) })
            }
            "|" => to(at_column(text, from, count - 1)),
            "G" => {
                let line = line(text, explicit.unwrap_or(usize::MAX >> 1).min(text.len() + 1));
                Moved::To(Target::to(first_nonblank(text, line)).lines().jump())
            }
            "%" => match explicit {
                Some(percent) => {
                    let lines = text.matches('\n').count() + 1;
                    let line = line(text, (percent * lines).div_ceil(100).min(lines));
                    Moved::To(Target::to(first_nonblank(text, line)).lines().jump())
                }
                None => some(matching(text, from).map(|at| Target::to(at).inclusive().jump())),
            },
            "H" | "M" | "L" => {
                let part = ["H", "M", "L"].iter().position(|k| *k == key).unwrap_or(0) as f32 / 2.;
                let at = valid(text, screen.row_at(part));
                Moved::To(Target::to(first_nonblank(text, at)).lines().jump())
            }
            "<C-f>" | "<C-b>" => {
                let pages = count as f32 * if key == "<C-f>" { 1. } else { -1. };
                to(valid(text, screen.move_page(doc, from, pages)))
            }
            "<C-d>" | "<C-u>" => {
                let pages = if key == "<C-d>" { 0.5 } else { -0.5 };
                to(valid(text, screen.move_page(doc, from, pages)))
            }
            ";" | "," => {
                let Some((kind, wanted)) = self.find.clone() else { return Moved::Nowhere };
                let turned =
                    if kind.is_uppercase() { kind.to_ascii_lowercase() } else { kind.to_ascii_uppercase() };
                some(find_char(text, from, if key == ";" { kind } else { turned }, &wanted, count, true))
            }
            "n" | "N" => {
                let forward = self.query_forward == (key == "n");
                if self.query.is_none() {
                    return Moved::Nowhere;
                }
                self.marks_query = true;
                let mut at = from;
                for _ in 0..count {
                    match self.find_query(text, at, forward) {
                        Some(found) => at = found.start,
                        None => {
                            let query = self.query.as_ref().map(ToString::to_string).unwrap_or_default();
                            self.error = Some(format!("No match found {query}"));
                            return Moved::Nowhere;
                        }
                    }
                }
                Moved::To(Target::to(at).jump())
            }
            "*" | "#" => self.find_word(text, from, key == "*", true, count),
            _ => Moved::NotAMotion,
        }
    }

    fn motion_of_two(
        &mut self,
        doc: &Document,
        screen: &mut dyn Screen,
        first: &str,
        key: &str,
        from: usize,
    ) -> Moved {
        let text = doc.text.as_str();
        let explicit = self.whole_count();
        let count = explicit.unwrap_or(1);
        let some = |target: Option<Target>| target.map_or(Moved::Nowhere, Moved::To);
        match (first, key) {
            ("g", "g") => {
                Moved::To(Target::to(first_nonblank(text, line(text, explicit.unwrap_or(1)))).lines().jump())
            }
            ("g", "e" | "E") => Moved::To(
                Target::to(times(count, from, |at| previous_word_end(text, at, key == "E"))).inclusive(),
            ),
            ("g", "j" | "k" | "<Down>" | "<Up>") => {
                let rows = if matches!(key, "j" | "<Down>") { count as isize } else { -(count as isize) };
                Moved::To(Target::to(valid(text, screen.move_rows(doc, from, rows))))
            }
            ("g", "*" | "#") => self.find_word(text, from, key == "*", false, count),
            ("g", "n" | "N") => {
                let Some(query) = &self.query else { return Moved::Nowhere };
                let around = query.find_iter(text).map(|m| m.range()).find(|m| m.contains(&from));
                let found = around.or_else(|| self.find_query(text, from, key == "n"));
                some(found.map(|found| Target { from: Some(found.start), ..Target::to(found.end) }))
            }
            ("f" | "F" | "t" | "T", _) => {
                let (Some(kind), true) = (first.chars().next(), key.chars().count() == 1) else {
                    return Moved::Nowhere;
                };
                self.find = Some((kind, key.to_owned()));
                some(find_char(text, from, kind, key, count, false))
            }
            ("'" | "`", _) => {
                let mark = key.chars().next().map(|c| if c == '`' { '\'' } else { c });
                let Some(at) = mark.and_then(|mark| self.marks.get(&mark)).map(|at| valid(text, *at)) else {
                    self.error = Some("Mark not set".into());
                    return Moved::Nowhere;
                };
                Moved::To(match first {
                    "'" => Target::to(first_nonblank(text, at)).lines().jump(),
                    _ => Target::to(at).jump(),
                })
            }
            ("[" | "]", "'" | "`") => {
                let named = self.marks.iter().filter(|(name, _)| name.is_alphanumeric()).map(|(_, at)| *at);
                let next = if first == "]" {
                    named.filter(|at| *at > from).min()
                } else {
                    named.filter(|at| *at < from).max()
                };
                some(next.map(|at| Target { lines: key == "'", ..Target::to(at) }))
            }
            ("[" | "]", "(" | ")" | "{" | "}" | "[" | "]") => {
                let (open, close) = match key {
                    "(" | ")" => ('(', ')'),
                    "{" | "}" => ('{', '}'),
                    _ => ('[', ']'),
                };
                let around = enclosing(text, from, open, close);
                some(around.map(|(start, end)| Target::to(if first == "[" { start } else { end }).jump()))
            }
            ("i" | "a", _) => {
                let Some(name) = key.chars().next() else { return Moved::Nowhere };
                let found = object(text, from, name, first == "i", count);
                some(found.map(|(range, lines)| Target {
                    from: Some(range.start),
                    lines,
                    ..Target::to(range.end)
                }))
            }
            _ => Moved::NotAMotion,
        }
    }

    /// `*` and `#`: searches for the word at the cursor, or the next one in its line.
    fn find_word(&mut self, text: &str, from: usize, forward: bool, whole: bool, count: usize) -> Moved {
        let line = line_start(text, from)..line_end(text, from);
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let inside = &text[line.start..from];
        let start = match text[from..].chars().next() {
            Some(c) if is_word(c) => line.start + inside.trim_end_matches(is_word).len(),
            _ => match text[from..line.end].find(is_word) {
                Some(i) => from + i,
                None => {
                    self.error = Some("No word under cursor".into());
                    return Moved::Nowhere;
                }
            },
        };
        let word: String = text[start..].chars().take_while(|c| is_word(*c)).collect();
        shared(|shared| shared.remember_search(&word));
        let found = if whole { format!("\\b{word}\\b") } else { word };
        self.query = RegexBuilder::new(&found).multi_line(true).build().ok();
        self.query_forward = forward;
        self.marks_query = true;
        let mut at = start;
        for _ in 0..count {
            at = self.find_query(text, at, forward).map_or(at, |found| found.start);
        }
        Moved::To(Target::to(at).jump())
    }
}

/// `f`, `F`, `t` and `T`. When repeated, `t` does not stop where it is already.
fn find_char(text: &str, from: usize, kind: char, wanted: &str, count: usize, again: bool) -> Option<Target> {
    let forward = kind.is_lowercase();
    let till = matches!(kind, 't' | 'T');
    let start = match (again && till, forward) {
        (true, true) if text[after(text, from)..].starts_with(wanted) => after(text, from),
        (true, false) if text[before(text, from)..].starts_with(wanted) => before(text, from),
        _ => from,
    };
    let found = find_in_line(text, start, wanted, forward, count)?;
    let to = match (till, forward) {
        (false, _) => found,
        (true, true) => before(text, found),
        (true, false) => after(text, found),
    };
    Some(Target { inclusive: forward, ..Target::to(to) })
}

/// The end of a range to operate on: one that ends at the start of a line ends before the break.
fn clipped(text: &str, start: usize, end: usize) -> usize {
    let range = &text[start..end];
    let Some(line) = range.rfind('\n').filter(|i| range[*i..].trim().is_empty()) else { return end };
    let last = range[..line].rsplit('\n').next().unwrap_or("");
    if last.trim().is_empty() { start + line + 1 } else { start + line }
}
