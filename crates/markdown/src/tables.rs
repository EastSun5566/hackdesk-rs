//! Tables as rows of cells, for the table widget: read a table's lines into cells and write
//! edited cells back as Markdown.
//!
//! Ported from the model helpers in HackDesk's `hackmd-tables.ts`.

use crate::display::{DisplayLine, Piece, Style};
use crate::{Atom, Replacement};
use fancy_regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

/// A table's cells. Cells keep their Markdown, escaped pipes included.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub header: Vec<String>,
    /// The delimiter row's cells as written (`:---`, `---:`). A missing or empty cell is written
    /// as `---`.
    pub delimiter: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Splits a table row into trimmed cells. Outer pipes are optional, empty cells stay, and an
/// escaped `\|` is part of its cell.
///
/// ```
/// use hackdesk_markdown::tables::split_row_cells;
/// assert_eq!(split_row_cells("| a |  | b \\| c |"), ["a", "", "b \\| c"]);
/// ```
pub fn split_row_cells(line: &str) -> Vec<String> {
    let mut source = line.trim();
    source = source.strip_prefix('|').unwrap_or(source);
    source = source.strip_suffix('|').unwrap_or(source);
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek().is_some() => {
                cell.push(c);
                cell.extend(chars.next());
            }
            '|' => cells.push(std::mem::take(&mut cell).trim().to_owned()),
            _ => cell.push(c),
        }
    }
    cells.push(cell.trim().to_owned());
    cells
}

/// The byte ranges of a row's cells, trimmed, split as `split_row_cells` splits them. An empty cell
/// is where its text would start.
///
/// ```
/// use hackdesk_markdown::tables::row_cell_ranges;
/// assert_eq!(row_cell_ranges("| a |  | b \\| c |"), [2..3, 6..6, 9..15]);
/// ```
pub fn row_cell_ranges(line: &str) -> Vec<Range<usize>> {
    let mut from = line.len() - line.trim_start().len();
    let mut to = line.trim_end().len();
    if line[from..to].starts_with('|') {
        from += 1;
    }
    if to > from && line[from..to].ends_with('|') {
        to -= 1;
    }
    let trim = |r: Range<usize>| {
        let cell = &line[r.clone()];
        if cell.trim().is_empty() {
            let start = r.start + cell.chars().next().map_or(0, char::len_utf8);
            return start..start;
        }
        r.start + cell.len() - cell.trim_start().len()..r.start + cell.trim_end().len()
    };
    let mut cells = Vec::new();
    let mut start = from;
    let mut chars = line[from..to].char_indices().map(|(i, c)| (from + i, c));
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '|' => {
                cells.push(trim(start..i));
                start = i + 1;
            }
            _ => {}
        }
    }
    cells.push(trim(start..to));
    cells
}

/// How a cell's Markdown is drawn in the table widget, as HackDesk draws it: inline code, links,
/// bold, strikethrough and italic, with their markers hidden. A link shows its text and, if it is a
/// web or mail address, an arrow that opens it: `Atom::OpenLink`, an index in [`cell_links`].
///
/// An escaped pipe is drawn as `|`, as it is on hackmd.io. HackDesk shows its backslash until the
/// cell is edited.
///
/// ```
/// use hackdesk_markdown::tables::cell_line;
/// assert_eq!(cell_line("**a** [plan](plan.md) \\| b").text, "a plan | b");
/// ```
pub fn cell_line(raw: &str) -> DisplayLine {
    let mut out = DisplayLine::default();
    let hide = |out: &mut DisplayLine, range: Range<usize>| {
        let at = out.text.len();
        out.pieces.push(Piece { source: range, display: at..at, kept: false });
    };
    let keep = |out: &mut DisplayLine, range: Range<usize>, style: Style| {
        let mut from = range.start;
        let pipes = raw[range.clone()].match_indices("\\|").map(|(at, _)| range.start + at);
        for end in pipes.chain([range.end]) {
            let start = out.text.len();
            out.push(&raw[from..end], style);
            out.pieces.push(Piece { source: from..end, display: start..out.text.len(), kept: true });
            if end < range.end {
                hide(out, end..end + 1);
            }
            from = end + 1;
        }
    };
    let mut cursor = 0;
    let mut links = 0;
    while let Some(token) = next_cell_token(raw, cursor) {
        if token.start > cursor {
            keep(&mut out, cursor..token.start, Style::default());
        }
        hide(&mut out, token.start..token.text.start);
        keep(&mut out, token.text.clone(), token.style);
        hide(&mut out, token.text.end..token.end);
        if token.address(raw).is_some() {
            let start = out.text.len();
            out.push_replacement(Replacement::Atom(Atom::OpenLink(links)));
            links += 1;
            let display = start..out.text.len();
            out.pieces.push(Piece { source: token.end..token.end, display, kept: false });
        }
        cursor = token.end;
    }
    if cursor < raw.len() {
        keep(&mut out, cursor..raw.len(), Style::default());
    }
    out
}

/// The web and mail addresses a cell links to, in order.
pub fn cell_links(raw: &str) -> Vec<&str> {
    let mut cursor = 0;
    let tokens = std::iter::from_fn(|| {
        let token = next_cell_token(raw, cursor)?;
        cursor = token.end;
        Some(token)
    });
    tokens.filter_map(|token| token.address(raw)).collect()
}

struct CellToken {
    start: usize,
    end: usize,
    text: Range<usize>,
    style: Style,
}

impl CellToken {
    /// Where the link leads, if it is a web or mail address.
    fn address<'a>(&self, raw: &'a str) -> Option<&'a str> {
        // What is hidden after a link's text is `](address)`.
        let url = raw[self.text.end..self.end].strip_prefix("](")?.strip_suffix(')')?;
        crate::safe_external_link(url).filter(|_| self.style.link)
    }
}

/// The earliest inline token at or after `from`. On a tie the first pattern wins.
fn next_cell_token(raw: &str, from: usize) -> Option<CellToken> {
    static PATTERNS: LazyLock<[(Regex, Style); 5]> = LazyLock::new(|| {
        let r = |p: &str| Regex::new(p).expect("valid pattern");
        [
            (r(r"`([^`\n]+)`"), Style { code: true, ..Style::default() }),
            (r(r"\[([^\]\n]+)\]\(([^)\s]+)\)"), Style { link: true, ..Style::default() }),
            (r(r"\*\*([^*\n]+)\*\*"), Style { strong: true, ..Style::default() }),
            (r(r"~~([^~\n]+)~~"), Style { strikethrough: true, ..Style::default() }),
            // Italic text is the second group: the first is the character before the `*`.
            (r(r"(^|[^*])\*([^*\n]+)\*(?!\*)"), Style { emphasis: true, ..Style::default() }),
        ]
    });
    let mut best: Option<CellToken> = None;
    for (pattern, style) in PATTERNS.iter() {
        let Ok(Some(found)) = pattern.captures_from_pos(raw, from) else { continue };
        let whole = found.get(0).expect("the whole match");
        let text = found.get(if style.emphasis { 2 } else { 1 }).expect("the text group");
        let start =
            if style.emphasis { found.get(1).map_or(whole.start(), |p| p.end()) } else { whole.start() };
        if best.as_ref().is_none_or(|b| start < b.start) {
            best = Some(CellToken { start, end: whole.end(), text: text.range(), style: *style });
        }
    }
    best
}

/// Reads a table's lines, header first. `None` without a header and a delimiter row.
pub fn parse_table(lines: &[&str]) -> Option<Table> {
    let [header, delimiter, rows @ ..] = lines else {
        return None;
    };
    Some(Table {
        header: split_row_cells(header),
        delimiter: split_row_cells(delimiter),
        rows: rows.iter().map(|r| split_row_cells(r)).collect(),
    })
}

/// Writes a table as Markdown. Body rows wider than the header keep their extra cells: the widget
/// does not show them, but the note keeps them.
pub fn serialize_table(table: &Table) -> String {
    let row = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
    let mut lines = vec![
        row(table.header.iter().map(|c| escape_cell(c)).collect()),
        row((0..table.header.len())
            .map(|i| table.delimiter.get(i).filter(|d| !d.is_empty()).map_or("---", |d| d).to_owned())
            .collect()),
    ];
    for cells in &table.rows {
        let width = table.header.len().max(cells.len());
        lines.push(row((0..width).map(|i| escape_cell(cells.get(i).map_or("", |c| c))).collect()));
    }
    lines.join("\n")
}

/// A table's source after an edit.
#[derive(Debug, PartialEq, Eq)]
pub struct Edited {
    pub source: String,
    /// Where the edited cell is in it, spaces at the cell's ends included.
    pub cell: Range<usize>,
    /// Where the new text is in it.
    pub new: Range<usize>,
}

/// Makes the cell at `row` (0 is the header) and `column` of the table `source` hold `text` with
/// `new` in the middle, and writes the whole table again. Column alignment, the lines' indents and
/// cells beyond the header stay. `None` if `source` has no such cell.
///
/// ```
/// use hackdesk_markdown::tables::edit_cell;
/// let edited = edit_cell("|a|b|\n|-|-|\n|1|", 1, 1, ["x", "|", ""]).unwrap();
/// assert_eq!(edited.source, "| a | b |\n| - | - |\n| 1 | x\\| |");
/// assert_eq!(&edited.source[edited.new], "\\|");
/// ```
pub fn edit_cell(source: &str, row: usize, column: usize, text: [&str; 3]) -> Option<Edited> {
    let lines: Vec<&str> = source.split('\n').collect();
    let mut table = parse_table(&lines)?;
    if column >= table.header.len() {
        return None;
    }
    let cells = if row == 0 { &mut table.header } else { table.rows.get_mut(row - 1)? };
    cells.resize(cells.len().max(column + 1), String::new());
    cells[column] = text.concat();
    // Escaping looks at one character back only, so what comes before is written the same alone.
    let [start, end] = [text[..1].concat(), text[..2].concat()].map(|t| escape_cell(&t).len());
    let len = escape_cell(&cells[column]).len();
    let source = write_like(&table, &lines);
    let line = if row == 0 { 0 } else { row + 1 };
    let line_start = source.split('\n').take(line).map(|l| l.len() + 1).sum::<usize>();
    let slot = row_cell_ranges(source.split('\n').nth(line)?).get(column)?.start;
    // Spaces typed at the start of the cell are part of it, though not of its trimmed range.
    let written = escape_cell(&text.concat());
    let spaces = if written.trim().is_empty() { 0 } else { written.len() - written.trim_start().len() };
    let at = line_start + slot - spaces;
    Some(Edited { source, cell: at..at + len, new: at + start..at + end })
}

/// The table `source` with an empty row at its end.
pub fn add_row(source: &str) -> Option<String> {
    let lines: Vec<&str> = source.split('\n').collect();
    let mut table = parse_table(&lines)?;
    table.rows.push(vec![String::new(); table.header.len()]);
    Some(write_like(&table, &lines))
}

/// Writes `table` with the indents of the lines it had. More lines get the last one's.
fn write_like(table: &Table, lines: &[&str]) -> String {
    let written = serialize_table(table);
    let indent = |n: usize| {
        let line = lines[n.min(lines.len() - 1)];
        &line[..line.len() - line.trim_start().len()]
    };
    let lines: Vec<_> = written.split('\n').enumerate().map(|(n, l)| format!("{}{l}", indent(n))).collect();
    lines.join("\n")
}

/// A cell on one line, with its pipes escaped.
fn escape_cell(text: &str) -> String {
    let text = text.replace("\r\n", " ").replace('\n', " ");
    let mut out = String::with_capacity(text.len());
    let mut previous = None;
    for c in text.chars() {
        if c == '|' && previous != Some('\\') {
            out.push('\\');
        }
        out.push(c);
        previous = Some(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(cells: &[&str]) -> Vec<String> {
        cells.iter().map(|c| c.to_string()).collect()
    }

    // hackmd-tables.test.ts: "keeps empty cells and escaped pipes when splitting rows"
    #[test]
    fn keeps_empty_cells_and_escaped_pipes_when_splitting_rows() {
        assert_eq!(split_row_cells(r"| A |  | escaped \| pipe |"), ["A", "", r"escaped \| pipe"]);
    }

    // hackmd-tables.test.ts: "serializes uneven rows without dropping columns"
    #[test]
    fn serializes_uneven_rows_without_dropping_columns() {
        let table = Table {
            header: strings(&["Name", "Value", "Notes"]),
            delimiter: vec![],
            rows: vec![strings(&["Alpha", "1"]), strings(&["Beta", "2", "has | pipe"])],
        };
        assert_eq!(
            serialize_table(&table),
            [
                "| Name | Value | Notes |",
                "| --- | --- | --- |",
                "| Alpha | 1 |  |",
                r"| Beta | 2 | has \| pipe |"
            ]
            .join("\n")
        );
    }

    // hackmd-tables.test.ts: "keeps the delimiter cells as written"
    #[test]
    fn keeps_the_delimiter_cells_as_written() {
        let table = Table {
            header: strings(&["Left", "Center", "Right", "Plain"]),
            delimiter: strings(&[":---", ":---:", "---:", ""]),
            rows: vec![strings(&["a", "b", "c", "d"])],
        };
        assert_eq!(
            serialize_table(&table),
            ["| Left | Center | Right | Plain |", "| :--- | :---: | ---: | --- |", "| a | b | c | d |"]
                .join("\n")
        );
    }

    // hackmd-tables.test.ts: "keeps body cells beyond the header width"
    #[test]
    fn keeps_body_cells_beyond_the_header_width() {
        let table = Table {
            header: strings(&["A", "B"]),
            delimiter: vec![],
            rows: vec![strings(&["1", "2", "3", "surplus has | pipe"])],
        };
        assert_eq!(
            serialize_table(&table),
            ["| A | B |", "| --- | --- |", r"| 1 | 2 | 3 | surplus has \| pipe |"].join("\n")
        );
    }

    // Added in the port: an edit keeps what the grid does not show.
    #[test]
    fn an_edit_keeps_alignment_indents_and_extra_cells() {
        let source = "  | A | B |\n  | :- | -: |\n  | 1 | 2 | extra |\n  | short |";
        let edit = |row, column, text| edit_cell(source, row, column, text).unwrap();
        let one = edit(1, 0, ["one", " ", ""]);
        assert_eq!(one.source, "  | A | B |\n  | :- | -: |\n  | one  | 2 | extra |\n  | short |  |");
        assert_eq!((&one.source[one.cell], one.new.len()), ("one ", 1));
        // A cell its row lacks, a header, and spaces at the start.
        let added = edit(2, 1, ["", "x", ""]);
        assert!(added.source.ends_with("| short | x |"));
        assert_eq!((added.cell.clone(), added.source.len()), (added.new, added.cell.end + 2));
        let header = edit(0, 1, [" ", "|", "B"]);
        assert!(header.source.starts_with("  | A |  \\|B |\n"));
        assert_eq!((&header.source[header.cell], &header.source[header.new]), (" \\|B", "\\|"));
        let blank = edit(1, 1, ["", " ", ""]);
        assert_eq!((&blank.source[blank.cell], blank.new.len()), (" ", 1));
        assert_eq!(edit_cell(source, 1, 2, ["", "", ""]), None);
        assert_eq!(edit_cell("| A |", 0, 0, ["", "", ""]), None);
        assert!(add_row(source).unwrap().ends_with("  | short |  |\n  |  |  |"));
    }

    #[test]
    fn a_cells_links_open_web_and_mail_addresses() {
        let raw = "[a](https://a.io) [b](b.md) `[c](https://c.io)` [d](mailto:d@d.io)";
        assert_eq!(cell_links(raw), ["https://a.io", "mailto:d@d.io"]);
        let atoms: Vec<_> = cell_line(raw).runs.iter().filter_map(|(_, style)| style.atom).collect();
        assert_eq!(atoms, [Atom::OpenLink(0), Atom::OpenLink(1)]);
    }

    /// The drawn text of each styled run of a cell.
    fn styled(raw: &str, pick: fn(&Style) -> bool) -> Vec<String> {
        let line = cell_line(raw);
        let mut at = 0;
        let mut found = Vec::new();
        for (len, style) in &line.runs {
            if pick(style) {
                found.push(line.text[at..at + len].to_string());
            }
            at += len;
        }
        found
    }

    // MarkdownEditor.test.tsx: "renders table cell inline markdown without changing the source"
    #[test]
    fn renders_table_cell_inline_markdown_without_changing_the_source() {
        let raw = "**strong** *em* ~~gone~~ `code` [docs](https://example.com/docs)";
        assert_eq!(styled(raw, |s| s.strong), ["strong"]);
        assert_eq!(styled(raw, |s| s.emphasis), ["em"]);
        assert_eq!(styled(raw, |s| s.strikethrough), ["gone"]);
        assert_eq!(styled(raw, |s| s.code), ["code"]);
        assert_eq!(styled(raw, |s| s.link), ["docs"]);
        assert_eq!(cell_line(raw).text, "strong em gone code docs\u{fffc}");
    }

    // Added in the port: every drawn offset maps back into the cell's source.
    #[test]
    fn a_cell_maps_drawn_offsets_to_its_source() {
        let line = cell_line("a **b** c");
        assert_eq!(line.text, "a b c");
        assert_eq!(line.to_source(3), 5); // after "b"
        assert_eq!(line.to_source(5), 9);
        assert_eq!(line.to_display(4), 2);
        // `**` inside a word, and a lone `*`, stay text.
        assert_eq!(cell_line("2 * 3 = 6").text, "2 * 3 = 6");
        assert_eq!(cell_line("x*y*z").text, "xyz");
    }

    #[test]
    fn cell_ranges_follow_the_row_splitting() {
        let line = r"  a | b \| c |";
        let cells: Vec<_> = row_cell_ranges(line).into_iter().map(|r| &line[r]).collect();
        assert_eq!(cells, ["a", r"b \| c"]);
        assert_eq!(row_cell_ranges("|x|").first(), Some(&(1..2)));
        assert_eq!(row_cell_ranges("|").first(), Some(&(1..1)));
    }
}
