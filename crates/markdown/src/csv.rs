//! A ```` ```csvpreview ```` fence: comma-separated values, shown as a table.
//!
//! Ported from HackDesk's `csv.ts`. The fence's options are HackMD's: `header="true"` and
//! `delimiter=";"`.

use crate::hfm::html_attributes;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Csv {
    pub header: Option<Vec<String>>,
    pub rows: Vec<Vec<String>>,
}

/// Reads `text` as the options in `info` say.
///
/// ```
/// use hackdesk_markdown::csv::parse_csv;
/// let table = parse_csv("a;b\n1;\"2; 3\"", r#"header="true" delimiter=";""#);
/// assert_eq!(table.header.unwrap(), ["a", "b"]);
/// assert_eq!(table.rows, [["1", "2; 3"]]);
/// ```
pub fn parse_csv(text: &str, info: &str) -> Csv {
    let options = html_attributes(info);
    let delimiter = options.get("delimiter").filter(|d| !d.is_empty()).map_or(",", String::as_str);
    let mut rows = records(text.trim(), delimiter);
    for cell in rows.iter_mut().flatten() {
        *cell = cell.trim().to_owned();
    }
    rows.retain(|row| row.iter().any(|cell| !cell.is_empty()));
    let has_header = options.get("header").is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let header = (has_header && !rows.is_empty()).then(|| rows.remove(0));
    Csv { header, rows }
}

/// Splits into records of fields. A field in double quotes may hold the delimiter and line breaks,
/// and `""` for a quote.
fn records(mut rest: &str, delimiter: &str) -> Vec<Vec<String>> {
    let mut rows = vec![Vec::new()];
    loop {
        let mut field = String::new();
        if let Some(quoted) = rest.strip_prefix('"') {
            rest = quoted;
            loop {
                let (inside, after) = rest.split_once('"').unwrap_or((rest, ""));
                field.push_str(inside);
                rest = after;
                match rest.strip_prefix('"') {
                    Some(after) => (field.push('"'), rest = after).1,
                    None => break,
                }
            }
        }
        // The rest of the field, up to the delimiter or the end of the line.
        let line_end = rest.find('\n').unwrap_or(rest.len());
        let end = rest[..line_end].find(delimiter).unwrap_or(line_end);
        field.push_str(&rest[..end]);
        rows.last_mut().expect("starts with a row").push(field);
        rest = &rest[end..];
        if rest.is_empty() {
            return rows;
        } else if let Some(after) = rest.strip_prefix('\n') {
            rest = after;
            rows.push(Vec::new());
        } else {
            rest = &rest[delimiter.len()..];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(header: Option<&[&str]>, rows: &[&[&str]]) -> Csv {
        let own = |cells: &[&str]| cells.iter().map(|c| c.to_string()).collect::<Vec<_>>();
        Csv { header: header.map(own), rows: rows.iter().map(|r| own(r)).collect() }
    }

    #[test]
    fn reads_the_options_hackmd_notes_give_a_table_however_they_are_quoted() {
        let expected = table(Some(&["a", "b"]), &[&["1", "2"]]);
        assert_eq!(parse_csv("a;b\n1;2", r#"header="true" delimiter=";""#), expected);
        assert_eq!(parse_csv("a;b\n1;2", "HEADER='TRUE' delimiter=';'"), expected);
        assert_eq!(parse_csv("a|b\n1|2", "header=true delimiter=|"), expected);
        let rows = table(None, &[&["a", "b"], &["1", "2"]]);
        assert_eq!(parse_csv("a,b\n1,2", r#"header="false" delimiter="""#), rows);
    }

    #[test]
    fn trims_cells_and_leaves_out_empty_rows() {
        let rows = table(None, &[&["a", "b, c"], &["d", ""]]);
        assert_eq!(parse_csv("\n a ,\"b, c\" \n,\n\nd,\n", ""), rows);
        assert_eq!(parse_csv("", r#"header="true""#), table(None, &[]));
        assert_eq!(parse_csv(r#""say ""hi""",b"#, ""), table(None, &[&[r#"say "hi""#, "b"]]));
        // A quote never closed takes the rest.
        assert_eq!(parse_csv("\"a\nb", ""), table(None, &[&["a\nb"]]));
    }
}
