//! Vim's `:` commands: `:w`, `:12`, `:%s/old/new/g` and so on.

use super::*;

/// The commands, by name and by the shortest form that stands for them.
const COMMANDS: [(&str, &str); 14] = [
    ("write", "w"),
    ("undo", "u"),
    ("redo", "red"),
    ("substitute", "s"),
    ("startinsert", "start"),
    ("nohlsearch", "noh"),
    ("yank", "y"),
    ("delmarks", "delm"),
    ("delete", "d"),
    ("join", "j"),
    ("normal", "norm"),
    ("global", "g"),
    ("vglobal", "v"),
    ("sort", "sor"),
];

/// The lines a command works on, counted from 1.
struct Lines {
    first: usize,
    last: usize,
    given: bool,
}

impl Vim {
    fn line_number(text: &str, at: usize) -> usize {
        text[..line_start(text, at)].matches('\n').count() + 1
    }

    /// Reads a line address such as `12`, `.`, `$`, `'a` or `.+3`.
    fn address(&self, doc: &Document, input: &mut &str) -> Result<Option<usize>, String> {
        let rest = *input;
        let mut at = None;
        if let Some(rest) = rest.strip_prefix('.') {
            (at, *input) = (Some(Self::line_number(&doc.text, doc.cursor())), rest);
        } else if let Some(rest) = rest.strip_prefix('$') {
            (at, *input) = (Some(doc.text.matches('\n').count() + 1), rest);
        } else if let Some(rest) = rest.strip_prefix('\'') {
            let name = rest.chars().next().ok_or("Mark not set")?;
            let mark = self.marks.get(&name).ok_or("Mark not set")?;
            (at, *input) =
                (Some(Self::line_number(&doc.text, valid(&doc.text, *mark))), &rest[name.len_utf8()..]);
        } else if rest.starts_with(|c: char| c.is_ascii_digit()) {
            at = Some(number(input).unwrap_or(1));
        }
        while let Some(sign) = input.chars().next().filter(|c| matches!(c, '+' | '-')) {
            *input = &input[1..];
            let by = number(input).unwrap_or(1);
            let from = at.unwrap_or_else(|| Self::line_number(&doc.text, doc.cursor()));
            at = Some(if sign == '+' { from + by } else { from.saturating_sub(by) });
        }
        Ok(at)
    }

    fn lines(&self, doc: &Document, input: &mut &str) -> Result<Lines, String> {
        let here = Self::line_number(&doc.text, doc.cursor());
        let end = doc.text.matches('\n').count() + 1;
        if let Some(rest) = input.strip_prefix('%') {
            *input = rest;
            return Ok(Lines { first: 1, last: end, given: true });
        }
        let first = self.address(doc, input)?;
        let mut last = first;
        if let Some(rest) = input.strip_prefix(',') {
            *input = rest;
            last = self.address(doc, input)?.or(Some(here));
        }
        let (a, b) = (first.unwrap_or(here).clamp(1, end), last.or(first).unwrap_or(here).clamp(1, end));
        Ok(Lines { first: a.min(b), last: a.max(b), given: first.is_some() || last.is_some() })
    }

    pub(super) fn run_ex(&mut self, doc: &mut Document, screen: &mut dyn Screen, input: &str) {
        self.end_visual(doc);
        if let Err(error) = self.try_ex(doc, screen, input) {
            self.error = Some(error);
        }
    }

    fn try_ex(&mut self, doc: &mut Document, screen: &mut dyn Screen, input: &str) -> Result<(), String> {
        let mut rest = input.trim_start_matches([':', ' ']);
        let lines = self.lines(doc, &mut rest)?;
        rest = rest.trim_start();
        let name = rest.split(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or("");
        let mut arguments = &rest[name.len()..];
        if name.is_empty() && arguments.is_empty() {
            if lines.given {
                self.place(doc, first_nonblank(&doc.text, line(&doc.text, lines.first)));
            }
            return Ok(());
        }
        let unknown = || format!("Not an editor command \":{input}\"");
        let command = COMMANDS.iter().find(|(full, short)| full.starts_with(name) && name.starts_with(short));
        let command = command.filter(|_| !name.is_empty()).ok_or_else(unknown)?.0;
        let start = line(&doc.text, lines.first);
        let end = line_end(&doc.text, line(&doc.text, lines.last));
        match command {
            "write" => screen.run(crate::Command::Save),
            "undo" => self.step_history(doc, true, 1),
            "redo" => self.step_history(doc, false, 1),
            "nohlsearch" => self.marks_query = false,
            "startinsert" => {
                let at = if arguments == "!" { line_end(&doc.text, doc.cursor()) } else { doc.cursor() };
                self.start_insert(doc, at, 1);
            }
            "yank" => self.operate(doc, Operator::Yank, &[start..end], Shape::Lines, doc.cursor()),
            "delete" => self.operate(doc, Operator::Delete, &[start..end], Shape::Lines, start),
            "join" => self.join(doc, start, (lines.last - lines.first).max(1), false),
            "delmarks" => {
                if arguments.trim().is_empty() {
                    return Err("Argument required".into());
                }
                for name in arguments.chars() {
                    self.marks.remove(&name);
                }
            }
            "sort" => {
                let mut sorted: Vec<_> = doc.text[start..end].split('\n').collect();
                sorted.sort();
                if arguments.trim() == "!" {
                    sorted.reverse();
                }
                let sorted = sorted.join("\n");
                doc.apply(&[(start..end, sorted)], start..start);
                self.place(doc, start);
            }
            "normal" => {
                if lines.given {
                    self.place(doc, start);
                }
                let keys: Vec<_> = arguments.trim_start().chars().map(|c| Input::Key(c.into())).collect();
                self.replay(doc, screen, &keys);
            }
            "global" | "vglobal" => {
                let inverted = command == "vglobal" || arguments.starts_with('!');
                arguments = arguments.trim_start_matches('!');
                let whole = Lines { first: 1, last: doc.text.matches('\n').count() + 1, given: true };
                let lines = if lines.given { lines } else { whole };
                self.global(doc, screen, &lines, arguments, inverted)?;
            }
            "substitute" => self.substitute(doc, start..end, lines.last, arguments)?,
            _ => return Err(unknown()),
        }
        Ok(())
    }

    /// Runs a command on each line that a pattern matches, or does not match.
    fn global(
        &mut self,
        doc: &mut Document,
        screen: &mut dyn Screen,
        lines: &Lines,
        arguments: &str,
        inverted: bool,
    ) -> Result<(), String> {
        let parts = separated(arguments);
        let wanted = parts.first().filter(|part| !part.is_empty());
        let wanted = wanted.ok_or("Regular Expression missing from global")?;
        let query = pattern(wanted).ok().flatten().ok_or_else(|| format!("Invalid regex: {wanted}"))?;
        let command = parts.get(1..).unwrap_or(&[]).join("/");
        let mut numbers: Vec<_> = (lines.first..=lines.last)
            .filter(|number| {
                let start = line(&doc.text, *number);
                query.is_match(&doc.text[start..line_end(&doc.text, start)]) != inverted
            })
            .collect();
        doc.begin_group();
        // From the end, so that a command that deletes lines does not move the others.
        while let Some(number) = numbers.pop() {
            self.place(doc, line(&doc.text, number));
            self.try_ex(doc, screen, &format!("{number}{command}"))?;
        }
        doc.end_group();
        Ok(())
    }

    /// `:s/pattern/replacement/flags`
    fn substitute(
        &mut self,
        doc: &mut Document,
        mut range: Range<usize>,
        last: usize,
        arguments: &str,
    ) -> Result<(), String> {
        if !arguments.is_empty() && !arguments.starts_with('/') {
            return Err("Substitutions should be of the form :s/pattern/replace/".into());
        }
        let parts = separated(arguments);
        let mut trailing = parts.get(2).map(String::as_str).unwrap_or("").split(' ');
        let flags = trailing.next().unwrap_or("");
        if let Some(count) = trailing.next().and_then(|count| count.parse::<usize>().ok()) {
            range = line(&doc.text, last)..line_end(&doc.text, line(&doc.text, last + count - 1));
        }
        if let Some(wanted) = parts.first().filter(|part| !part.is_empty()) {
            let with_flags = format!("{}/{flags}", wanted.replace('/', "\\/"));
            self.query = pattern(&with_flags).map_err(|_| format!("Invalid regex: {wanted}"))?;
            self.marks_query = true;
        }
        let new = parts.get(1).map(|new| replacement(new));
        let new =
            new.or_else(|| self.replacement.clone()).ok_or("No previous substitute regular expression")?;
        self.replacement = Some(new.clone());
        let Some(query) = self.query.clone() else { return Ok(()) };

        let mut changes: Vec<(Range<usize>, String)> = Vec::new();
        let mut line_done = usize::MAX;
        for found in query.captures_iter(&doc.text) {
            let Some(whole) = found.get(0).map(|m| m.range()) else { continue };
            if whole.start < range.start || whole.start > range.end {
                continue;
            }
            let line = line_start(&doc.text, whole.start);
            if line == line_done && !flags.contains('g') {
                continue;
            }
            line_done = line;
            let mut text = String::new();
            found.expand(&new, &mut text);
            changes.push((whole, text));
        }
        let Some((last, new)) = changes.last() else {
            return Err(format!("No matches for {query}"));
        };
        // The cursor goes to the last line that changed.
        let moved: isize =
            changes[..changes.len() - 1].iter().map(|(r, n)| n.len() as isize - r.len() as isize).sum();
        let to = (last.start as isize + moved) as usize + new.len();
        doc.apply(&changes, to..to);
        self.place(doc, line_start(&doc.text, to));
        Ok(())
    }
}

/// Reads a number off the start of `input`.
fn number(input: &mut &str) -> Option<usize> {
    let digits = input.len() - input.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let number = input[..digits].parse().ok();
    *input = &input[digits..];
    number
}

/// The parts of `/one/two/three`. `\/` is a slash.
fn separated(text: &str) -> Vec<String> {
    let Some(separator) = text.trim_start().chars().next() else { return Vec::new() };
    let mut parts = vec![String::new()];
    let mut chars = text.trim_start().chars().skip(1).peekable();
    while let Some(c) = chars.next() {
        let Some(part) = parts.last_mut() else { break };
        if c == '\\' && chars.peek() == Some(&separator) {
            part.extend(chars.next());
        } else if c == '\\' {
            part.push(c);
            part.extend(chars.next());
        } else if c == separator {
            parts.push(String::new());
        } else {
            part.push(c);
        }
    }
    parts
}

/// The replacement as the `regex` crate writes it: `&` is the whole match, `$1` or `\1` a group.
fn replacement(text: &str) -> String {
    let mut to = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n') => to.push('\n'),
                Some('t') => to.push('\t'),
                Some('r') => to.push('\n'),
                Some(c) if c.is_ascii_digit() => to += &format!("${{{c}}}"),
                Some('$') => to += "$$",
                Some(c) => to.push(c),
                None => to.push('\\'),
            },
            '&' => to += "${0}",
            '$' => match chars.peek() {
                Some(c) if c.is_ascii_digit() => {
                    to += &format!("${{{c}}}");
                    chars.next();
                }
                Some('&') => {
                    to += "${0}";
                    chars.next();
                }
                _ => to += "$$",
            },
            c => to.push(c),
        }
    }
    to
}
