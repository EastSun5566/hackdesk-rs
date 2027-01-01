//! From one source line to the text that is drawn, and back.
//!
//! On the line with the cursor (the "active" line), the source is shown as typed, with its
//! Markdown punctuation dimmed. On every other line the punctuation found by the analysis is
//! hidden, or replaced: `-` by a bullet, `[x]` by a checkbox. Those are [`Atom`]s, things the
//! editor draws itself; each is one [`ATOM`] character in the text.
//!
//! Because the drawn text differs from the source, every `DisplayLine` keeps a list of `Piece`s
//! that map source bytes to display bytes. The editor uses it both ways:
//!
//! - `to_display`: where to draw the cursor or a selection for a source offset.
//! - `to_source`: which source offset a click on the drawn text means.
//!
//! All offsets here are byte offsets relative to the start of the line.

use crate::code::Token;
use crate::hfm::MarkKind;
use crate::{Active, Analysis, Atom, Inline, LineInfo, Math, Replacement};
use std::ops::Range;

/// The character that stands for an [`Atom`] in the drawn text.
pub const ATOM: &str = "\u{fffc}";

/// The look of a run of display text. `src/editor` turns it into a font, a size and colours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub strong: bool,
    /// Between normal and `strong`: a table's header, a spoiler's summary.
    pub semibold: bool,
    pub emphasis: bool,
    pub strikethrough: bool,
    pub code: bool,
    pub link: bool,
    /// The accent colour: footnotes, references, bare addresses.
    pub accent: bool,
    /// Markdown punctuation shown on the active line.
    pub syntax: bool,
    /// `==mark==`: a highlighter's background.
    pub highlight: bool,
    /// `<u>`.
    pub underline: bool,
    /// `++insert++`, underlined in the success colour.
    pub insert: bool,
    /// `<abbr>`, underlined with dots.
    pub abbr: bool,
    /// Text that is metadata rather than content: raw HTML tags, fence and container options.
    pub muted: bool,
    /// `||spoiler||` away from the cursor: blacked out, as hackmd.io does.
    pub spoiler: bool,
    /// `<kbd>`: a key cap.
    pub kbd: bool,
    /// Inline math that is not drawn as a formula: its source.
    pub math: bool,
    pub size: Size,
    /// An alert's title, in the colour of this alert.
    pub alert: Option<&'static str>,
    /// Colours of a `<span style>`, as 0xRRGGBB.
    pub color: Option<u32>,
    /// A colour of code.
    pub token: Option<Token>,
    pub background: Option<u32>,
    pub atom: Option<Atom>,
}

/// A run's size and place against the text around it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Size {
    #[default]
    Normal,
    /// `<small>`, a metadata tag, the `↵` for `<br>`.
    Small,
    Sub,
    Super,
}

/// A stretch of the source and the display text it became: the same text when `kept`, else nothing
/// or its replacement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub source: Range<usize>,
    pub display: Range<usize>,
    pub kept: bool,
}

#[derive(Clone, Debug, Default)]
pub struct DisplayLine {
    pub text: String,
    /// Consecutive runs that cover `text`: (byte length, style).
    pub runs: Vec<(usize, Style)>,
    pub pieces: Vec<Piece>,
    /// The formulas its [`Atom::Math`]s stand for.
    pub math: Vec<Math>,
    pub info: LineInfo,
}

impl DisplayLine {
    /// Build the display line for source line `line` (absolute byte range in `source`). With no
    /// `active`, no cursor reveals any source.
    pub fn build(
        source: &str,
        n: usize,
        line: Range<usize>,
        analysis: &Analysis,
        active: Option<&Active>,
    ) -> Self {
        let text = &source[line.clone()];
        let info = analysis.lines[n];
        let shown = info.shows_source(n, active);
        let local = |r: &Range<usize>| r.start.max(line.start) - line.start..r.end.min(line.end) - line.start;

        // Syntax on this line, merged where ranges overlap. Touching ranges stay apart, so a
        // replacement next to hidden syntax (`> ` then `[!TIP]`) is still drawn.
        struct Part {
            range: Range<usize>,
            replace: Option<Replacement>,
            shown: bool,
        }
        let mut syntax: Vec<Part> = Vec::new();
        for s in analysis.syntax_on(n) {
            let range = local(&s.range);
            let shown = match s.link.map(|i| &analysis.links[i as usize].range) {
                Some(link) => {
                    let one_line = line.start <= link.start && link.end <= line.end;
                    !one_line || active.is_some_and(|a| a.touches(link))
                }
                None => shown,
            };
            // An arrow after a link stands for no source: it is there or it is not.
            if range.is_empty() && shown {
                continue;
            }
            match syntax.last_mut() {
                Some(last) if range.start < last.range.end => {
                    last.range.end = last.range.end.max(range.end);
                }
                _ => syntax.push(Part { range, replace: s.replace, shown }),
            }
        }
        let spans: Vec<(Range<usize>, Inline)> =
            analysis.spans_on(n).map(|s| (local(&s.range), s.style)).collect();

        // Split the line into kept / hidden / replaced pieces of source.
        enum Kind {
            Keep { syntax: bool },
            Hide,
            Replace(Replacement),
        }
        let mut parts: Vec<(Range<usize>, Kind)> = Vec::new();
        let mut at = 0;
        for part in syntax {
            if at < part.range.start {
                parts.push((at..part.range.start, Kind::Keep { syntax: false }));
            }
            at = part.range.end;
            let kind = match (part.shown, part.replace) {
                // A formula's or an icon's source is text of its own, not punctuation.
                (true, Some(Replacement::Atom(Atom::Math(_) | Atom::Icon(_)))) => {
                    Kind::Keep { syntax: false }
                }
                (true, _) => Kind::Keep { syntax: true },
                (false, Some(r)) => Kind::Replace(r),
                (false, None) => Kind::Hide,
            };
            parts.push((part.range, kind));
        }
        if at < text.len() {
            parts.push((at..text.len(), Kind::Keep { syntax: false }));
        }

        // Where styles may change inside kept text.
        let mut cuts: Vec<usize> = spans.iter().flat_map(|(r, _)| [r.start, r.end]).collect();
        cuts.sort_unstable();
        cuts.dedup();

        let mut out = DisplayLine { info, ..Default::default() };
        for (range, kind) in parts {
            let start = out.text.len();
            let kept = matches!(kind, Kind::Keep { .. });
            match kind {
                Kind::Keep { syntax } => {
                    let mut a = range.start;
                    for b in
                        cuts.iter().copied().filter(|c| *c > range.start && *c < range.end).chain([range.end])
                    {
                        let mut style = style_at(&spans, a, shown);
                        // The marks of bold and italic text look like it. HackMD's own marks look
                        // like any text.
                        let mark = &text[range.clone()];
                        if syntax && !mark.is_empty() && mark.bytes().all(|c| matches!(c, b'*' | b'_')) {
                            style.strong |= mark.len() > 1;
                            style.emphasis |= mark.len() != 2;
                        }
                        style.syntax = syntax && !matches!(mark, "==" | "++" | "^" | "~" | "||");
                        out.push(&text[a..b], style);
                        a = b;
                    }
                }
                Kind::Hide => {}
                Kind::Replace(Replacement::Atom(Atom::Math(i))) => {
                    let atom = Atom::Math(out.math.len() as u32);
                    out.math.push(analysis.math[i as usize].clone());
                    out.push_replacement(Replacement::Atom(atom));
                }
                Kind::Replace(with) => out.push_replacement(with),
            }
            out.pieces.push(Piece { source: range, display: start..out.text.len(), kept });
        }
        out
    }

    pub(crate) fn push_replacement(&mut self, with: Replacement) {
        let atom = |atom| Style { atom: Some(atom), ..Default::default() };
        match with {
            Replacement::Text(text) => self.push(text, Style::default()),
            Replacement::Atom(kind) => self.push(ATOM, atom(kind)),
            Replacement::AlertTitle(variant) => {
                self.push(ATOM, atom(Atom::AlertIcon(variant)));
                self.push(alert_title(variant), Style { alert: Some(variant), ..Default::default() });
            }
            Replacement::Details { open } => {
                self.push(ATOM, atom(Atom::Disclosure { open }));
                self.push("Details", Style { semibold: true, ..Default::default() });
            }
        }
    }

    pub(crate) fn push(&mut self, text: &str, style: Style) {
        if text.is_empty() {
            return;
        }
        self.text.push_str(text);
        match self.runs.last_mut() {
            Some((len, last)) if *last == style && style.atom.is_none() => *len += text.len(),
            _ => self.runs.push((text.len(), style)),
        }
    }

    /// Shows `text` at source offset `at` although it is not in the source, and returns where it is
    /// drawn. Its line breaks start new rows.
    pub fn insert(&mut self, at: usize, text: &str) -> Range<usize> {
        let (place, len) = (self.to_display(at), text.len());
        let run = self.cut_run(place);
        let new_row = Style { atom: Some(Atom::NewRow), ..Style::default() };
        let rows = text.split_inclusive('\n').flat_map(|row| {
            let words = row.trim_end_matches('\n').len();
            [(words, Style::default()), (row.len() - words, new_row)]
        });
        self.runs.splice(run..run, rows.filter(|(len, _)| *len > 0));

        // Source that is hidden or replaced stays in one piece, before the text.
        let piece = self.pieces.iter().position(|p| at < p.source.end).unwrap_or(self.pieces.len());
        let inside = self.pieces.get(piece).is_some_and(|p| p.source.start < at);
        if inside && self.pieces[piece].kept {
            let Piece { source, display, .. } = self.pieces[piece].clone();
            self.pieces[piece] = Piece { source: at..source.end, display: place..display.end, kept: true };
            let before = Piece { source: source.start..at, display: display.start..place, kept: true };
            self.pieces.insert(piece, before);
        }
        let piece = piece + usize::from(inside);
        for piece in &mut self.pieces[piece..] {
            piece.display = piece.display.start + len..piece.display.end + len;
        }
        self.pieces.insert(piece, Piece { source: at..at, display: place..place + len, kept: false });
        self.text.insert_str(place, text);
        place..place + len
    }

    /// Makes a run start at `place`, and returns its index.
    fn cut_run(&mut self, place: usize) -> usize {
        let mut start = 0;
        for i in 0..self.runs.len() {
            let (len, style) = self.runs[i];
            if place <= start {
                return i;
            }
            if place < start + len {
                self.runs.splice(i..=i, [(place - start, style), (start + len - place, style)]);
                return i + 1;
            }
            start += len;
        }
        self.runs.len()
    }

    /// The display offset where source offset `source` is drawn. Hidden source maps to the
    /// display position where it would have been.
    pub fn to_display(&self, source: usize) -> usize {
        for p in &self.pieces {
            if p.kept && p.source.start <= source && source <= p.source.end {
                return p.display.start + (source - p.source.start);
            }
            if p.source.start <= source && source < p.source.end {
                // Inside hidden or replaced source: before it, or after it.
                return if source == p.source.start { p.display.start } else { p.display.end };
            }
        }
        self.text.len()
    }

    /// The source offset for display offset `display` (from a click).
    pub fn to_source(&self, display: usize) -> usize {
        for p in &self.pieces {
            if p.kept && p.display.start <= display && display <= p.display.end {
                return p.source.start + (display - p.display.start);
            }
            if !p.display.is_empty() && p.display.start <= display && display <= p.display.end {
                // On a replacement such as `•`: before it, or after the source it replaced.
                return if display == p.display.start { p.source.start } else { p.source.end };
            }
        }
        self.pieces.last().map_or(0, |p| p.source.end)
    }
}

/// An alert's default title, as hackmd.io shows it.
fn alert_title(variant: &str) -> &'static str {
    match variant {
        "tip" => "Tip",
        "important" => "Important",
        "warning" => "Warning",
        "caution" => "Caution",
        _ => "Note",
    }
}

fn style_at(spans: &[(Range<usize>, Inline)], at: usize, active: bool) -> Style {
    let mut s = Style::default();
    for (_, inline) in spans.iter().filter(|(r, _)| r.contains(&at)) {
        match inline {
            Inline::Strong => s.strong = true,
            Inline::Emphasis => s.emphasis = true,
            Inline::Strikethrough => s.strikethrough = true,
            Inline::Code => s.code = true,
            Inline::Link => s.link = true,
            Inline::Address => s.link = true,
            Inline::AlertTitle(variant) if !active => s.alert = Some(variant),
            Inline::AlertTitle(_) => {}
            Inline::Tag if active => s.muted = true,
            Inline::Tag => (s.muted, s.size) = (true, Size::Small),
            Inline::FrontMatterKey => s.muted = true,
            Inline::FrontMatterComment => (s.muted, s.emphasis) = (true, true),
            Inline::Color(color) => s.color = Some(*color),
            Inline::Background(color) => s.background = Some(*color),
            Inline::Token(token) => s.token = Some(*token),
            Inline::Hfm(kind) => apply_mark(&mut s, *kind, active),
        }
    }
    s
}

/// How a HackMD mark looks, following HackDesk's editor theme.
fn apply_mark(s: &mut Style, kind: MarkKind, active: bool) {
    use MarkKind::*;
    match kind {
        Mark => s.highlight = true,
        Insert => s.insert = true,
        HtmlU => s.underline = true,
        Strong => s.strong = true,
        HtmlSummary => s.semibold = true,
        Emphasis => s.emphasis = true,
        Strike => s.strikethrough = true,
        HtmlKbd => s.kbd = true,
        HtmlAbbr => s.abbr = true,
        HtmlSmall => s.size = Size::Small,
        Subscript => s.size = Size::Sub,
        Superscript => s.size = Size::Super,
        RawHtml => (s.code, s.muted) = (true, true),
        InlineMath => (s.math, s.emphasis) = (true, true),
        Autolink => s.link = true,
        Ruby | FootnoteRef | FootnoteDef | AbbrDef | ReferenceDef | ReferenceLink | InlineFootnote
        | DefinitionLine => s.accent = true,
        FenceMeta | ContainerMeta => (s.muted, s.emphasis) = (true, true),
        InlineSpoiler => s.spoiler = !active,
        Emoji | HtmlQ | HtmlSpan => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{analyze, line_ranges};

    fn line(text: &str, n: usize, active: bool) -> DisplayLine {
        let a = analyze(text);
        let r = line_ranges(text)[n].clone();
        let active = active.then(|| Active::new(r.start..r.start, &line_ranges(text)));
        DisplayLine::build(text, n, r, &a, active.as_ref())
    }

    #[test]
    fn inactive_line_hides_syntax_and_maps_offsets() {
        let d = line("a **bold** b", 0, false);
        assert_eq!(d.text, "a bold b");
        // Display "b|old" (offset 3) is source "**b|old" (offset 5).
        assert_eq!(d.to_source(3), 5);
        assert_eq!(d.to_display(5), 3);
        // The hidden `**` before "bold" maps to the start of "bold".
        assert_eq!(d.to_display(2), 2);
        assert_eq!(d.to_display(3), 2);
        // The end of the line maps to the end of the source.
        assert_eq!(d.to_source(d.text.len()), 12);
    }

    #[test]
    fn text_that_is_not_in_the_source_can_be_shown() {
        let mut d = line("a **bold** b", 0, false);
        assert_eq!(d.insert(6, "ne\nw"), 4..8);
        assert_eq!(d.text, "a bone\nwld b");
        let runs: Vec<_> = d.runs.iter().map(|(len, s)| (*len, s.strong, s.atom)).collect();
        let (bold, new_row) = ((2, true, None), (1, false, Some(Atom::NewRow)));
        let words = (2, false, None);
        assert_eq!(runs, [words, bold, (2, false, None), new_row, (1, false, None), bold, words]);
        // A click on it is a click where it goes; the text after it is where it was in the source.
        assert_eq!((d.to_source(5), d.to_source(9)), (6, 7));
        assert_eq!((d.to_display(5), d.to_display(7), d.to_display(12)), (3, 9, 12));

        assert_eq!(d.insert(12, "!"), 12..13);
        assert_eq!(d.insert(0, "("), 0..1);
        assert_eq!(d.text, "(a bone\nwld b!");
        assert_eq!((d.to_display(0), d.to_display(7)), (1, 10));
        assert_eq!(line("", 0, false).insert(0, "x"), 0..1);
    }

    #[test]
    fn active_line_shows_source_with_dimmed_syntax() {
        let d = line("a **bold** b", 0, true);
        assert_eq!(d.text, "a **bold** b");
        let syntax: Vec<_> = d.runs.iter().map(|(len, s)| (*len, s.syntax, s.strong)).collect();
        assert_eq!(
            syntax,
            [(2, false, false), (2, true, true), (4, false, true), (2, true, true), (2, false, false)]
        );
        for i in 0..=d.text.len() {
            assert_eq!(d.to_source(i), i);
            assert_eq!(d.to_display(i), i);
        }
    }

    #[test]
    fn headings_link_and_bullets() {
        assert_eq!(line("## Title", 0, false).text, "Title");
        assert_eq!(line("see [HackMD](https://hackmd.io).", 0, false).text, format!("see HackMD{ATOM}."));
        let bullet = line("- item", 0, false);
        assert_eq!(bullet.text, format!("{ATOM}item"));
        // A click right after the bullet lands after the `- ` source marker.
        assert_eq!(bullet.to_source(ATOM.len()), 2);
    }

    #[test]
    fn cjk_and_emoji() {
        let d = line("中文**粗體**🙂", 0, false);
        assert_eq!(d.text, "中文粗體🙂");
        let after_bold_display = "中文粗體".len();
        let after_bold_source = "中文**粗體".len();
        assert_eq!(d.to_source(after_bold_display), after_bold_source);
        assert_eq!(d.to_display("中文**粗".len()), "中文粗".len());
    }

    #[test]
    fn runs_cover_the_text() {
        let d = line("**a** _b_ `c` [d](e) ~~f~~", 0, false);
        assert_eq!(d.text, "a b c d f");
        assert_eq!(d.runs.iter().map(|(l, _)| l).sum::<usize>(), d.text.len());
    }

    /// The style of the display text that `needle` is part of.
    fn style_of(d: &DisplayLine, needle: &str) -> Style {
        let at = d.text.find(needle).expect("needle is drawn");
        let mut end = 0;
        d.runs
            .iter()
            .find(|(len, _)| {
                end += len;
                end > at
            })
            .unwrap()
            .1
    }

    #[test]
    fn formulas_and_icons_replace_their_source_away_from_the_cursor() {
        let text = r#"a $x^2$ `$b$` $$y$$ <i class="fa fa-star"></i><i class="fa fa-star"></i>"#;
        let d = line(text, 0, false);
        assert_eq!(d.text, format!("a {ATOM} $b$ {ATOM} {ATOM}{ATOM}"));
        let math: Vec<_> = d.math.iter().map(|m| (m.tex.as_str(), m.display)).collect();
        assert_eq!(math, [("x^2", false), ("y", true)]);
        assert_eq!(d.runs.iter().filter(|(_, s)| matches!(s.atom, Some(Atom::Icon(_)))).count(), 2);
        // The second formula of the note is the first of its line.
        let two = format!("$z$\n{text}");
        assert_eq!(line(&two, 1, false).math, d.math);

        let d = line(text, 0, true);
        assert_eq!(d.text, text);
        assert!(style_of(&d, "$x^2$").math && !style_of(&d, "$x^2$").syntax);
    }

    #[test]
    fn hackmd_delimiters_hide_away_from_the_cursor() {
        let text = "==hi== ++in++ <kbd>K</kbd> a<br>b";
        let d = line(text, 0, false);
        assert_eq!(d.text, format!("hi in K a{ATOM}b"));
        assert!(style_of(&d, "hi").highlight);
        assert!(style_of(&d, "in").insert);
        assert!(style_of(&d, "K").kbd);
        let d = line(text, 0, true);
        assert_eq!(d.text, text);
        assert!(style_of(&d, "<kbd>").muted);
    }

    #[test]
    fn emoji_shortcodes_show_the_emoji_away_from_the_cursor() {
        let d = line("so :tada: at 10:30:45", 0, false);
        assert_eq!(d.text, "so 🎉 at 10:30:45");
        assert_eq!(d.to_source(d.text.find(" at").unwrap()), 9);
        assert_eq!(line("so :tada:", 0, true).text, "so :tada:");
    }

    #[test]
    fn a_spoiler_is_blacked_out_until_its_line_is_active() {
        assert!(style_of(&line("a ||secret||", 0, false), "secret").spoiler);
        assert!(!style_of(&line("a ||secret||", 0, true), "secret").spoiler);
    }

    #[test]
    fn hackmd_marks_take_the_theme_colours() {
        let d = line("see https://hackmd.io", 0, false);
        assert!(style_of(&d, "https").link);
    }

    #[test]
    fn code_keeps_its_text_but_a_fence_shows_its_options() {
        let text = "```js {title=\"a\"}\n==x== :tada:\n```";
        let code = line(text, 1, false);
        assert_eq!(code.text, "==x== :tada:");
        assert!(!style_of(&code, "x").highlight);
        let fence = line(text, 0, true);
        let meta = style_of(&fence, "{title");
        assert!(meta.muted && meta.emphasis);
        // Other marks on a fence line are not drawn: the info string is not Markdown.
        assert_eq!(line("```js :tada:\n```", 0, false).text, "```js :tada:");
    }

    #[test]
    fn an_alert_marker_becomes_its_title() {
        assert_eq!(line("> [!TIP]\n> text", 0, false).text, format!("{ATOM}Tip"));
        assert_eq!(line("> [!warning] Mind it\n> text", 0, false).text, format!("{ATOM}Mind it"));
        assert_eq!(line("> [!TIP]\n> text", 0, true).text, "> [!TIP]");
    }

    #[test]
    fn container_markers_hide_unless_still_being_typed() {
        let text = ":::info Title\nbody\n:::";
        assert_eq!(line(text, 0, false).text, "");
        assert_eq!(line(text, 2, false).text, "");
        assert_eq!(line(":::info\nbody", 0, false).text, ":::info");
        assert_eq!(line(":::spoiler Answer\nbody\n:::", 0, false).text, format!("{ATOM}Answer"));
        assert_eq!(
            line(":::spoiler Answer {state=\"open\"}\nbody\n:::", 0, false).text,
            format!("{ATOM}Answer")
        );
        assert_eq!(line(":::spoiler\nbody\n:::", 0, false).text, format!("{ATOM}Details"));
    }

    #[test]
    fn panel_lines_know_their_block() {
        let a = analyze("intro\n:::danger\nbody\n:::\n\n> [!NOTE]\n> a");
        let kinds: Vec<_> = a.lines.iter().map(|l| l.panel.map(|p| (p.variant, p.first, p.last))).collect();
        let danger = Some(("danger", 1, 3));
        let note = Some(("note", 5, 6));
        assert_eq!(kinds, [None, danger, danger, danger, None, note, note]);
        // Tables are drawn as tables, not panels.
        assert!(analyze("| a | b |\n| --- | --- |\n| 1 | 2 |").lines.iter().all(|l| l.panel.is_none()));
    }

    /// Which lines of `text` show their source with the cursor on line `cursor`.
    fn revealed(text: &str, cursor: usize) -> Vec<usize> {
        let ranges = line_ranges(text);
        let at = ranges[cursor].start;
        let active = Active::new(at..at, &ranges);
        let a = analyze(text);
        (0..a.lines.len()).filter(|&n| a.lines[n].shows_source(n, Some(&active))).collect()
    }

    #[test]
    fn a_whole_panel_shows_its_source_while_the_cursor_is_in_it() {
        let text = ":::info\nbody\n:::\nafter";
        assert_eq!(revealed(text, 1), [0, 1, 2]);
        assert_eq!(revealed(text, 3), [3]);
        assert_eq!(revealed("```js\na\nb\n```\nafter", 1), [0, 1, 2, 3]);
        assert_eq!(revealed("---\ntitle: a\n---\nafter", 1), [0, 1, 2]);
        // A container still being typed runs to the end of the note; only its line is revealed.
        assert_eq!(revealed(":::info\nbody\nmore", 1), [1]);
        // Without a cursor nothing is.
        assert!(!analyze(text).lines[0].shows_source(0, None));
    }

    #[test]
    fn a_selection_reveals_the_lines_of_its_ends() {
        let ranges = line_ranges("a\nb\nc\nd");
        assert_eq!(Active::new(0..5, &ranges).lines, [0, 2]);
    }

    fn atoms(d: &DisplayLine) -> Vec<Atom> {
        d.runs.iter().filter_map(|(_, s)| s.atom).collect()
    }

    #[test]
    fn list_markers_become_bullets_numbers_and_checkboxes() {
        use crate::lists::BulletStyle::*;
        let text = "- a\n  - b\n- [x] c\n- [ ] d\n\n1. e\n1. f";
        let marks: Vec<_> = (0..7).map(|n| atoms(&line(text, n, false))).collect();
        let number = |value| vec![Atom::Number { value, delimiter: '.' }];
        assert_eq!(marks[..2], [vec![Atom::Bullet(Disc)], vec![Atom::Bullet(Circle)]]);
        assert_eq!(marks[2..4], [vec![Atom::Checkbox(true)], vec![Atom::Checkbox(false)]]);
        assert_eq!(marks[5..], [number(1), number(2)]);
        assert_eq!(line(text, 2, false).text, format!("{ATOM}c"));
        assert_eq!(line(text, 2, true).text, "- [x] c");
        assert_eq!(analyze(text).lines[1].list, Some(1));
    }

    #[test]
    fn a_link_shows_its_source_only_while_the_cursor_touches_it() {
        let text = "see [a](https://a.io) and [b](https://b.io)";
        let ranges = line_ranges(text);
        let a = analyze(text);
        let at = |offset: usize| {
            let active = Active::new(offset..offset, &ranges);
            DisplayLine::build(text, 0, ranges[0].clone(), &a, Some(&active)).text
        };
        let arrow = ATOM;
        assert_eq!(at(0), format!("see a{arrow} and b{arrow}"));
        assert_eq!(at(6), format!("see [a](https://a.io) and b{arrow}"));
        // Only web, mail and note links open.
        assert_eq!(line("[a](b.txt)", 0, false).text, "a");
        assert_eq!(line("[a](./b.md#c)", 0, false).text, format!("a{arrow}"));
        assert_eq!(line("https://a.io", 0, false).text, format!("https://a.io{arrow}"));
    }

    #[test]
    fn metadata_tags_show_in_lists_and_quotes_only() {
        let text = "> a\n> [name=Ann] [color=teal]\n\n[name=Ann]";
        let d = line(text, 1, false);
        assert_eq!(d.text, format!("{ATOM}Ann "));
        assert_eq!(style_of(&d, "Ann").size, Size::Small);
        assert_eq!(line(text, 3, false).text, "[name=Ann]");
        let colors: Vec<_> = analyze(text).lines.iter().map(|l| l.quote_color).collect();
        assert_eq!(colors, [Some(0x008080), Some(0x008080), None, None]);
    }

    #[test]
    fn front_matter_is_a_panel_and_not_markdown() {
        let text = "---\ntitle: *a*\n---\n# Hi";
        let a = analyze(text);
        assert_eq!(a.lines[1].code.map(|c| (c.first, c.last, c.fence)), Some((0, 2, None)));
        assert_eq!(line(text, 0, false).text, "");
        let title = line(text, 1, false);
        assert_eq!(title.text, "title: *a*");
        assert!(style_of(&title, "title:").muted && !style_of(&title, "a*").emphasis);
        assert_eq!(a.lines[3].block, crate::Block::Heading(1));
    }

    #[test]
    fn rules_escapes_and_underlined_headings() {
        assert_eq!(line("a\n\n---", 2, false).text, "");
        assert_eq!(line(r"a \*b\* c", 0, false).text, "a *b* c");
        assert_eq!(line("Title\n===", 0, false).text, "Title");
        assert_eq!(line("Title\n===", 1, false).text, "");
        assert_eq!(analyze("Title\n---").lines[0].block, crate::Block::Heading(2));
    }

    #[test]
    fn span_colours_are_kept() {
        let d = line("<span style=\"color: #d14\">red</span>", 0, false);
        assert_eq!(style_of(&d, "red").color, Some(0xdd1144));
    }
}
