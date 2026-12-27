//! What Vim's operators and other commands do to the text.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Operator {
    Delete,
    Yank,
    Change,
    Indent,
    Outdent,
    /// `=`: nothing in Markdown has an indentation of its own.
    Reindent,
    SwapCase,
    LowerCase,
    UpperCase,
    Wrap {
        keep_cursor: bool,
    },
    Rot13,
}

impl Operator {
    fn named(first: Option<&str>, key: &str) -> Option<Self> {
        Some(match (first, key) {
            (None, "d") => Self::Delete,
            (None, "y") => Self::Yank,
            (None, "c") => Self::Change,
            (None, ">") => Self::Indent,
            (None, "<") => Self::Outdent,
            (None, "=") => Self::Reindent,
            (Some("g"), "~") => Self::SwapCase,
            (Some("g"), "u") => Self::LowerCase,
            (Some("g"), "U") => Self::UpperCase,
            (Some("g"), "q") => Self::Wrap { keep_cursor: false },
            (Some("g"), "w") => Self::Wrap { keep_cursor: true },
            (Some("g"), "?") => Self::Rot13,
            _ => return None,
        })
    }

    pub fn is_yank(self) -> bool {
        self == Self::Yank
    }

    /// The key that, pressed after the operator, means the whole line: `g~~` is `g~g~`.
    fn last_key(self) -> &'static str {
        match self {
            Self::Delete => "d",
            Self::Yank => "y",
            Self::Change => "c",
            Self::Indent => ">",
            Self::Outdent => "<",
            Self::Reindent => "=",
            Self::SwapCase => "~",
            Self::LowerCase => "u",
            Self::UpperCase => "U",
            Self::Wrap { keep_cursor: false } => "q",
            Self::Wrap { keep_cursor: true } => "w",
            Self::Rot13 => "?",
        }
    }
}

fn swap_case(c: char) -> String {
    if c.is_uppercase() { c.to_lowercase().collect() } else { c.to_uppercase().collect() }
}

fn rot13(c: char) -> char {
    let turn = |first: u8| char::from(first + (c as u8 - first + 13) % 26);
    match c {
        'a'..='z' => turn(b'a'),
        'A'..='Z' => turn(b'A'),
        _ => c,
    }
}

impl Vim {
    /// Runs one whole command: `key`, after `first` if it takes two.
    pub(super) fn command(
        &mut self,
        doc: &mut Document,
        screen: &mut dyn Screen,
        first: Option<&str>,
        key: &str,
    ) {
        if let Some(operator) = self.operator {
            let again = Operator::named(first, key) == Some(operator);
            if again || (first.is_none() && key == operator.last_key()) {
                return self.operate_on_lines(doc, operator);
            }
            if first.is_none() && matches!(key, "/" | "?") {
                return self.ask_search(key);
            }
            if !self.motion_key(doc, screen, key, first) {
                self.finish(doc, false);
            }
            return;
        }
        match self.state {
            State::Visual { anchor, head, shape } => {
                self.visual_command(doc, screen, first, key, (anchor, head, shape))
            }
            _ => self.normal_command(doc, screen, first, key),
        }
    }

    /// `dd`, `yy` and the like.
    fn operate_on_lines(&mut self, doc: &mut Document, operator: Operator) {
        let count = self.whole_count().unwrap_or(1);
        let at = doc.cursor();
        let last = line_step(&doc.text, at, count as isize - 1);
        let range = line_start(&doc.text, at)..line_end(&doc.text, last);
        self.operate(doc, operator, &[range], Shape::Lines, at);
    }

    fn ask_search(&mut self, key: &str) {
        self.old_query = self.query.clone();
        self.prompt = Some((
            Prompt { label: key.to_owned(), text: String::new() },
            Asked::Search { forward: key == "/" },
        ));
    }

    /// Lets `operator` work on `ranges`: one, or one for each line of a block. Afterwards the cursor
    /// is at `landing`, unless the operator has a better place.
    pub(super) fn operate(
        &mut self,
        doc: &mut Document,
        operator: Operator,
        ranges: &[Range<usize>],
        shape: Shape,
        landing: usize,
    ) {
        let count = self.whole_count().unwrap_or(1);
        let name = self.register;
        let start = ranges[0].start;
        let taken = || {
            let parts: Vec<_> = ranges.iter().map(|range| &doc.text[range.clone()]).collect();
            Register { text: parts.join("\n"), shape }
        };
        let was_visual = matches!(self.state, State::Visual { .. });
        if was_visual {
            let State::Visual { anchor, head, shape } = self.state else { return };
            self.last_visual = Some((anchor, head, shape));
            self.marks.insert('<', anchor.min(head));
            self.marks.insert('>', anchor.max(head));
        }
        let change = |doc: &mut Document, with: &dyn Fn(&str) -> String, to: usize| {
            let changes: Vec<_> =
                ranges.iter().map(|range| (range.clone(), with(&doc.text[range.clone()]))).collect();
            doc.apply(&changes, to..to);
        };
        self.state = State::Normal;
        let mut landing = landing;
        match operator {
            Operator::Yank => {
                let taken = taken();
                self.keep(name, true, taken);
            }
            Operator::Delete => {
                let taken = taken();
                self.keep(name, false, taken);
                if shape == Shape::Lines {
                    let Range { mut start, mut end } = ranges[0].clone();
                    if end < doc.text.len() {
                        end += 1;
                    } else {
                        start = start.saturating_sub(1);
                    }
                    doc.apply(&[(start..end, String::new())], start..start);
                    landing = first_nonblank(&doc.text, start.min(doc.text.len()));
                    if end > doc.text.len() + (end - start) && start > 0 {
                        landing = first_nonblank(&doc.text, line_start(&doc.text, doc.text.len()));
                    }
                } else {
                    change(doc, &|_| String::new(), start);
                    landing = start;
                }
            }
            Operator::Change => {
                let taken = taken();
                self.keep(name, false, taken);
                let mut others = Vec::new();
                doc.begin_group();
                let mut at = start;
                if shape == Shape::Lines {
                    let line = &doc.text[start..line_end(&doc.text, start)];
                    let indent = line.len() - line.trim_start().len();
                    at = if was_visual { start } else { start + indent };
                    doc.apply(&[(at..ranges[0].end, String::new())], at..at);
                } else {
                    let mut gone = 0;
                    for range in ranges {
                        others.push(range.start - gone);
                        gone += range.len();
                    }
                    others.remove(0);
                    change(doc, &|_| String::new(), start);
                }
                self.start_insert(doc, at, 1);
                self.set_others(others);
                return self.finish(doc, true);
            }
            Operator::Indent | Operator::Outdent => {
                doc.selection = start..ranges[ranges.len() - 1].end;
                doc.begin_group();
                for _ in 0..if was_visual { count } else { 1 } {
                    if operator == Operator::Indent { doc.indent() } else { doc.outdent() }
                }
                doc.end_group();
                landing = first_nonblank(&doc.text, valid(&doc.text, start));
            }
            Operator::Reindent => landing = first_nonblank(&doc.text, start),
            Operator::SwapCase => change(doc, &|text| text.chars().map(swap_case).collect(), landing),
            Operator::LowerCase => change(doc, &|text| text.to_lowercase(), landing),
            Operator::UpperCase => change(doc, &|text| text.to_uppercase(), landing),
            Operator::Rot13 => change(doc, &|text| text.chars().map(rot13).collect(), landing),
            Operator::Wrap { keep_cursor } => {
                let lines = line_start(&doc.text, start)..line_end(&doc.text, ranges[ranges.len() - 1].end);
                let wrapped = wrap(&doc.text[lines.clone()]);
                if !keep_cursor {
                    let end = lines.start + wrapped.len();
                    landing = lines.start + wrapped[..end - lines.start].rfind('\n').map_or(0, |i| i + 1);
                }
                doc.apply(&[(lines, wrapped)], landing..landing);
            }
        }
        let changes_case = matches!(
            operator,
            Operator::SwapCase | Operator::LowerCase | Operator::UpperCase | Operator::Rot13
        );
        if changes_case && shape == Shape::Lines && !was_visual && count == 1 {
            landing = first_nonblank(&doc.text, landing);
        }
        self.place(doc, landing);
        self.finish(doc, !operator.is_yank());
    }

    fn set_others(&mut self, others: Vec<usize>) {
        if let Some(session) = &mut self.session {
            session.others = others;
        }
    }

    /// Keeps text in a register, and in the clipboard if that is the register.
    fn keep(&mut self, name: Option<char>, yanked: bool, register: Register) {
        if matches!(name, Some('+' | '*')) {
            self.to_clipboard = Some(register.text.clone());
        }
        shared(|shared| shared.keep(name, yanked, register));
    }

    fn normal_command(
        &mut self,
        doc: &mut Document,
        screen: &mut dyn Screen,
        first: Option<&str>,
        key: &str,
    ) {
        let at = doc.cursor();
        let count = self.count.unwrap_or(1);
        // Commands that stand for others.
        let (operator, motion) = match (first, key) {
            (None, "s") => ("c", "l"),
            (None, "x") => ("d", "l"),
            (None, "X") => ("d", "h"),
            (None, "D") => ("d", "$"),
            (None, "C") => ("c", "$"),
            (None, "S") => ("c", "c"),
            (None, "Y") => ("y", "y"),
            _ => ("", ""),
        };
        if let Some(operator) = Operator::named(None, operator) {
            self.operator = Some(operator);
            self.operator_count = self.count.take();
            // On an empty line there is no character to take.
            if motion == "l" && operator == Operator::Change && is_empty_line(&doc.text, at) {
                self.start_insert(doc, at, 1);
                return self.finish(doc, true);
            }
            return self.command(doc, screen, None, motion);
        }
        if let Some(operator) = Operator::named(first, key) {
            self.operator = Some(operator);
            self.operator_count = self.count.take();
            return;
        }
        let edits = match (first, key) {
            (None, "i" | "<Ins>") => return self.insert_at(doc, at, count),
            (None, "a") => {
                let to = after(&doc.text, at).min(line_end(&doc.text, at));
                return self.insert_at(doc, to, count);
            }
            (None, "A") => return self.insert_at(doc, line_end(&doc.text, at), count),
            (None, "I") => {
                let line = &doc.text[line_start(&doc.text, at)..line_end(&doc.text, at)];
                let to = line_end(&doc.text, at) - line.trim_start().len();
                return self.insert_at(doc, to, count);
            }
            (Some("g"), "I") => return self.insert_at(doc, line_start(&doc.text, at), count),
            (Some("g"), "i") => return self.insert_at(doc, valid(&doc.text, self.last_insert), count),
            (None, "R") => {
                self.insert_at(doc, at, count);
                self.state = State::Replace;
                return;
            }
            (None, "o" | "O") => return self.open_line(doc, key == "o", count),
            (None, "~") => {
                let end = (0..count).fold(at, |at, _| after(&doc.text, at).min(line_end(&doc.text, at)));
                let swapped: String = doc.text[at..end].chars().map(swap_case).collect();
                let to = at + swapped.len();
                doc.apply(&[(at..end, swapped)], to..to);
                self.place(doc, to);
                true
            }
            (None, "J") | (Some("g"), "J") => {
                self.join(doc, at, count.max(2) - 1, first.is_some());
                true
            }
            (None, "p" | "P") | (Some("[" | "]"), "p") => {
                self.paste(doc, screen, key == "p" && first != Some("["), first.is_some(), count);
                true
            }
            (Some("r"), _) => {
                self.replace_chars(doc, at, key, count);
                true
            }
            (None, "u") => {
                self.step_history(doc, true, count);
                false
            }
            (None, "<C-r>") => {
                self.step_history(doc, false, count);
                false
            }
            (None, "<C-a>" | "<C-x>") => {
                self.add_to_number(doc, at, if key == "<C-a>" { count as i64 } else { -(count as i64) });
                true
            }
            (None, ".") => {
                let count = self.count;
                self.inputs.clear();
                return self.repeat_edit(doc, screen, count);
            }
            (Some("@"), _) => {
                self.inputs.clear();
                if let Some(name) = key.chars().next() {
                    self.play_macro(doc, screen, name, count);
                }
                return self.clear();
            }
            (None, "v" | "V" | "<C-v>") => {
                self.select(doc, at, at, visual_shape(key));
                false
            }
            (Some("g"), "v") => {
                if let Some((anchor, head, shape)) = self.last_visual {
                    self.select(doc, valid(&doc.text, anchor), valid(&doc.text, head), shape);
                }
                false
            }
            _ => return self.other_command(doc, screen, first, key),
        };
        self.finish(doc, edits);
    }

    /// The commands that are the same in normal and visual mode.
    fn other_command(&mut self, doc: &mut Document, screen: &mut dyn Screen, first: Option<&str>, key: &str) {
        let count = self.count.unwrap_or(1);
        let at = self.cursor(doc).0;
        match (first, key) {
            (None, "/" | "?") => return self.ask_search(key),
            (None, ":") => {
                let visual = matches!(self.state, State::Visual { .. });
                let text = if visual { "'<,'>" } else { "" }.to_owned();
                self.prompt = Some((Prompt { label: ":".into(), text }, Asked::Command));
                return;
            }
            (Some("\""), _) => {
                self.register = key.chars().next();
                return;
            }
            (Some("m"), _) => {
                if let Some(name) = key.chars().next() {
                    self.marks.insert(name, at);
                }
            }
            (Some("q"), _) => {
                if let Some(name) = key.chars().next().filter(|c| c.is_ascii_alphanumeric()) {
                    self.recording = Some((name, Vec::new()));
                }
            }
            (None, "q") => {
                if let Some((name, mut inputs)) = self.recording.take() {
                    inputs.pop();
                    shared(|shared| shared.record(name, inputs));
                }
            }
            (None, "<C-o>" | "<C-i>") => self.walk_jumps(doc, key == "<C-o>", count),
            (None, "<C-e>" | "<C-y>") => {
                screen.scroll_rows(if key == "<C-e>" { count as isize } else { -(count as isize) })
            }
            (Some("z"), _) => {
                let part = match key {
                    "z" | "." => 0.5,
                    "t" | "<CR>" => 0.,
                    "b" | "-" => 1.,
                    _ => return self.finish(doc, false),
                };
                if matches!(key, "." | "<CR>" | "-") {
                    self.place(doc, first_nonblank(&doc.text, at));
                }
                screen.scroll_to_cursor(part);
            }
            _ => {
                if self.motion_key(doc, screen, key, first) {
                    return;
                }
            }
        }
        self.finish(doc, false);
    }

    fn visual_command(
        &mut self,
        doc: &mut Document,
        screen: &mut dyn Screen,
        first: Option<&str>,
        key: &str,
        (anchor, head, shape): (usize, usize, Shape),
    ) {
        let (start, end) = (anchor.min(head), anchor.max(head));
        let operator = match (first, key) {
            (None, "s") => Some(Operator::Change),
            (None, "x" | "X" | "D") => Some(Operator::Delete),
            (None, "C" | "R" | "S") => Some(Operator::Change),
            (None, "Y") => Some(Operator::Yank),
            (None, "u") => Some(Operator::LowerCase),
            (None, "U") => Some(Operator::UpperCase),
            (None, "~") => Some(Operator::SwapCase),
            _ => Operator::named(first, key),
        };
        if let Some(operator) = operator {
            let lines = matches!(key, "X" | "D" | "C" | "R" | "S" | "Y") && shape != Shape::Block;
            let shape = if lines || (key == "R" || key == "S") { Shape::Lines } else { shape };
            let ranges = match shape {
                Shape::Chars => vec![start..after(&doc.text, end)],
                Shape::Lines => vec![line_start(&doc.text, start)..line_end(&doc.text, end)],
                Shape::Block => self.block(&doc.text, anchor, head),
            };
            let landing = if shape == Shape::Block { ranges[0].start } else { start };
            return self.operate(doc, operator, &ranges, shape, landing);
        }
        let edits = match (first, key) {
            (None, "v" | "V" | "<C-v>") => {
                match visual_shape(key) {
                    new if new == shape => self.end_visual(doc),
                    new => self.select(doc, anchor, head, new),
                }
                false
            }
            (None, "o") => {
                self.select(doc, head, anchor, shape);
                false
            }
            (None, "O") => {
                // The other corner in this line.
                let (a, b) = (column(&doc.text, anchor), column(&doc.text, head));
                let anchor = at_column(&doc.text, anchor, b);
                let head = at_column(&doc.text, head, a);
                self.select(doc, anchor, head, shape);
                false
            }
            (None, "I" | "A") => {
                let mut places: Vec<usize> = match shape {
                    Shape::Block => {
                        let block = self.block(&doc.text, anchor, head);
                        block
                            .into_iter()
                            .map(|range| if key == "I" { range.start } else { range.end })
                            .collect()
                    }
                    _ if key == "A" => vec![after(&doc.text, end).min(line_end(&doc.text, end))],
                    _ => vec![line_start(&doc.text, start)],
                };
                self.end_visual(doc);
                let at = places.remove(0);
                self.insert_at(doc, at, 1);
                return self.set_others(places);
            }
            (None, "J") | (Some("g"), "J") => {
                let lines = doc.text[start..end].matches('\n').count().max(1);
                self.end_visual(doc);
                self.join(doc, start, lines, first.is_some());
                true
            }
            (None, "p" | "P") => {
                self.paste_over(doc, screen, start, end, shape);
                true
            }
            (Some("r"), _) => {
                let with = if key == "<CR>" { "\n" } else { key };
                let ranges = match shape {
                    Shape::Block => self.block(&doc.text, anchor, head),
                    _ => vec![doc.selection.clone()],
                };
                let changes: Vec<_> = ranges
                    .into_iter()
                    .map(|range| {
                        let old = &doc.text[range.clone()];
                        (range, old.chars().map(|c| if c == '\n' { "\n" } else { with }).collect())
                    })
                    .collect();
                doc.apply(&changes, start..start);
                self.end_visual(doc);
                self.place(doc, start);
                true
            }
            (None, "<C-a>" | "<C-x>") => {
                self.end_visual(doc);
                let count = self.count.unwrap_or(1) as i64;
                self.add_to_number(doc, start, if key == "<C-a>" { count } else { -count });
                true
            }
            (Some("g"), "v") => {
                if let Some((anchor, head, shape)) = self.last_visual {
                    self.last_visual = Some((start, end, shape));
                    self.select(doc, valid(&doc.text, anchor), valid(&doc.text, head), shape);
                }
                false
            }
            _ => return self.other_command(doc, screen, first, key),
        };
        self.finish(doc, edits);
    }

    fn insert_at(&mut self, doc: &mut Document, at: usize, count: usize) {
        self.start_insert(doc, at, count);
        self.finish(doc, true);
    }

    fn open_line(&mut self, doc: &mut Document, below: bool, count: usize) {
        let at = doc.cursor();
        let line = line_start(&doc.text, at)..line_end(&doc.text, at);
        let indent: String = doc.text[line.clone()].chars().take_while(|c| c.is_whitespace()).collect();
        doc.begin_group();
        let (at, new, to) = match below {
            true => (line.end, format!("\n{indent}"), line.end + 1 + indent.len()),
            false => (line.start, format!("{indent}\n"), line.start + indent.len()),
        };
        doc.apply(&[(at..at, new)], to..to);
        self.start_insert(doc, to, count);
        if let Some(session) = &mut self.session {
            session.new_line = Some(indent);
        }
        self.finish(doc, true);
    }

    /// Joins the line of `at` with the next `lines` ones.
    pub(super) fn join(&mut self, doc: &mut Document, at: usize, lines: usize, keep_spaces: bool) {
        let mut changes = Vec::new();
        let mut line = line_start(&doc.text, at);
        let mut to = at;
        for _ in 0..lines {
            let end = line_end(&doc.text, line);
            if end == doc.text.len() {
                break;
            }
            let next = &doc.text[end + 1..line_end(&doc.text, end + 1)];
            let space = if keep_spaces { 0 } else { next.len() - next.trim_start().len() };
            let glue = if keep_spaces || next.trim().is_empty() { "" } else { " " };
            let gone: usize =
                changes.iter().map(|(r, new): &(Range<usize>, String)| r.len() - new.len()).sum();
            to = end - gone;
            changes.push((end..end + 1 + space, glue.to_owned()));
            line = end + 1;
        }
        if !changes.is_empty() {
            doc.apply(&changes, to..to);
            self.place(doc, to);
        }
    }

    fn register_to_paste(&self, screen: &mut dyn Screen) -> Register {
        match self.register {
            Some('+' | '*') => {
                let kept = shared(|shared| shared.get('+'));
                match screen.clipboard() {
                    Some(text) if text != kept.text => Register { text, shape: Shape::Chars },
                    _ => kept,
                }
            }
            name => shared(|shared| shared.get(name.unwrap_or('"'))),
        }
    }

    fn paste(
        &mut self,
        doc: &mut Document,
        screen: &mut dyn Screen,
        below: bool,
        match_indent: bool,
        count: usize,
    ) {
        let Register { mut text, shape } = self.register_to_paste(screen);
        if text.is_empty() {
            return;
        }
        let at = doc.cursor();
        let line = line_start(&doc.text, at)..line_end(&doc.text, at);
        if match_indent && shape == Shape::Lines {
            let indent = |line: &str| line.len() - line.trim_start().len();
            let (here, first) = (indent(&doc.text[line.clone()]), indent(&text));
            let lines = text.lines().map(|line| {
                let new = (here + indent(line)).saturating_sub(first);
                format!("{}{}\n", " ".repeat(new), line.trim_start())
            });
            text = lines.collect();
        }
        match shape {
            Shape::Lines => {
                text = text.repeat(count);
                let (at, text, first) = match below {
                    true => (line.end, format!("\n{}", text.trim_end_matches('\n')), line.end + 1),
                    false => (line.start, text, line.start),
                };
                doc.apply(&[(at..at, text)], at..at);
                self.place(doc, first_nonblank(&doc.text, first));
            }
            Shape::Chars => {
                text = text.repeat(count);
                let at = if below { after(&doc.text, at).min(line.end) } else { at };
                let end = at + text.len();
                let one_line = !text.contains('\n');
                doc.apply(&[(at..at, text)], at..at);
                let to = match (one_line, below) {
                    (true, true) => before(&doc.text, end),
                    (true, false) => end,
                    (false, _) => at,
                };
                self.place(doc, to);
            }
            Shape::Block => {
                let at = if below { after(&doc.text, at).min(line.end) } else { at };
                self.paste_block(doc, at, &text, count);
            }
        }
    }

    /// Puts each line of a block in a line of its own, at the column of `at`.
    fn paste_block(&mut self, doc: &mut Document, at: usize, text: &str, count: usize) {
        let to_column = column(&doc.text, at);
        let mut changes: Vec<(Range<usize>, String)> = Vec::new();
        let mut line = line_start(&doc.text, at);
        let mut past = String::new();
        for part in text.split('\n') {
            let part = part.repeat(count);
            if line > doc.text.len() {
                past += &format!("\n{}{part}", " ".repeat(to_column));
                continue;
            }
            let end = line_end(&doc.text, line);
            let long = doc.text[line..end].chars().count();
            let missing = to_column.saturating_sub(long);
            let place =
                if missing > 0 { end } else { (0..to_column).fold(line, |at, _| after(&doc.text, at)) };
            changes.push((place..place, " ".repeat(missing) + part.as_str()));
            line = end + 1;
        }
        if !past.is_empty() {
            let end = doc.text.len();
            match changes.last_mut() {
                Some((range, new)) if range.start == end => *new += &past,
                _ => changes.push((end..end, past)),
            }
        }
        doc.apply(&changes, at..at);
        self.place(doc, at);
    }

    /// Pastes in place of the selection, which goes to the unnamed register.
    fn paste_over(
        &mut self,
        doc: &mut Document,
        screen: &mut dyn Screen,
        start: usize,
        end: usize,
        shape: Shape,
    ) {
        let Register { mut text, shape: pasted } = self.register_to_paste(screen);
        let ranges = match self.state {
            State::Visual { anchor, head, shape: Shape::Block } => self.block(&doc.text, anchor, head),
            _ => {
                let lines = line_start(&doc.text, start)..line_end(&doc.text, end);
                vec![if shape == Shape::Lines { lines } else { start..after(&doc.text, end) }]
            }
        };
        let parts: Vec<_> = ranges.iter().map(|range| &doc.text[range.clone()]).collect();
        let over = Register { text: parts.join("\n"), shape };
        if pasted == Shape::Lines {
            text = text.trim_end_matches('\n').to_owned();
            if shape != Shape::Lines {
                text = format!("\n{text}\n");
            }
        }
        let first = ranges[0].start;
        let last = first + text.len();
        let changes: Vec<_> = ranges
            .into_iter()
            .enumerate()
            .map(|(i, range)| (range, if i == 0 { text.clone() } else { String::new() }))
            .collect();
        doc.apply(&changes, first..first);
        self.end_visual(doc);
        shared(|shared| shared.set('"', over));
        self.place(doc, if pasted == Shape::Lines { first } else { before(&doc.text, last).max(first) });
    }

    fn replace_chars(&mut self, doc: &mut Document, at: usize, key: &str, count: usize) {
        let end = (0..count).fold(at, |to, _| after(&doc.text, to).min(line_end(&doc.text, at)));
        if key == "<CR>" {
            doc.apply(&[(at..end, "\n".into())], at + 1..at + 1);
            return self.place(doc, at + 1);
        }
        let chars = doc.text[at..end].chars().count();
        if chars > 0 && key.chars().count() == 1 {
            doc.apply(&[(at..end, key.repeat(chars))], at..at);
            self.place(doc, at + key.len() * (chars - 1));
        }
    }

    pub(super) fn step_history(&mut self, doc: &mut Document, undo: bool, count: usize) {
        for _ in 0..count {
            if undo { doc.undo() } else { doc.redo() }
        }
        self.place(doc, doc.selection.start);
    }

    /// Adds to the number at or after `at` in its line.
    fn add_to_number(&mut self, doc: &mut Document, at: usize, by: i64) {
        let line = line_start(&doc.text, at)..line_end(&doc.text, at);
        let Ok(number) = Regex::new(r"(-?)(?:0x([\da-fA-F]+)|0b([01]+)|(\d+))") else { return };
        let found = number.captures_iter(&doc.text[line.clone()]).find(|found| {
            let end = found.get(0).map_or(0, |m| m.end());
            at < line.start + end
        });
        let Some(found) = found else { return };
        let Some(whole) = found.get(0) else { return };
        let (prefix, digits, base) = match (found.get(2), found.get(3), found.get(4)) {
            (Some(hex), ..) => ("0x", hex.as_str(), 16),
            (_, Some(binary), _) => ("0b", binary.as_str(), 2),
            (.., Some(plain)) => ("", plain.as_str(), 10),
            _ => return,
        };
        let Ok(old) = i64::from_str_radix(&format!("{}{digits}", &found[1]), base) else { return };
        let new = old.saturating_add(by);
        let sign = if new < 0 { "-" } else { "" };
        let new = match base {
            16 => format!("{sign}{prefix}{:0width$x}", new.unsigned_abs(), width = digits.len()),
            2 => format!("{sign}{prefix}{:0width$b}", new.unsigned_abs(), width = digits.len()),
            _ => new.to_string(),
        };
        let range = line.start + whole.start()..line.start + whole.end();
        let to = range.start + new.len() - 1;
        doc.apply(&[(range, new)], to..to);
        self.place(doc, to);
    }
}

fn visual_shape(key: &str) -> Shape {
    match key {
        "V" => Shape::Lines,
        "<C-v>" => Shape::Block,
        _ => Shape::Chars,
    }
}

/// Wraps paragraphs at 80 columns, as `gq` does.
fn wrap(text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut open = false;
    for line in text.split('\n') {
        if line.trim().is_empty() {
            lines.push(line.to_owned());
            open = false;
            continue;
        }
        for (i, word) in line.split_whitespace().enumerate() {
            match lines.last_mut() {
                Some(last) if open && last.chars().count() + 1 + word.chars().count() <= 80 => {
                    last.push(' ');
                    last.push_str(word);
                }
                _ => {
                    let indent =
                        if i == 0 && !open { &line[..line.len() - line.trim_start().len()] } else { "" };
                    lines.push(format!("{indent}{word}"));
                }
            }
            open = true;
        }
    }
    lines.join("\n")
}
