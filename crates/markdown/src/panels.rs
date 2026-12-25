//! The gaps around blocks drawn as panels.
//!
//! Ported from HackDesk's `block-spacing.ts`. Code fences, `:::` containers, front matter, and
//! blockquotes and alerts with their bar are panels. Markdown lets a panel start right under a
//! heading, a paragraph or another panel, so the editor adds a small gap on each side that touches
//! a non-blank line. A blank line already gives that space.

use std::collections::BTreeSet;
use std::ops::RangeInclusive;

/// Where gaps go: lines with a gap above them, and lines with a gap below them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Gaps {
    pub above: BTreeSet<usize>,
    pub below: BTreeSet<usize>,
}

/// The gaps that space `panels` from the lines they touch. Two touching panels get one gap, not
/// two. Lines count from 0.
pub(crate) fn gaps(lines: &[&str], mut panels: Vec<RangeInclusive<usize>>) -> Gaps {
    panels.sort_by_key(|p| (*p.start(), std::cmp::Reverse(*p.end())));
    let blank = |line: usize| lines[line].trim().is_empty();
    let mut gaps = Gaps::default();
    let mut outer_end = None;
    for panel in panels {
        let (start, end) = (*panel.start(), *panel.end());
        // A fence inside a container sits on the container's tint; a gap would cut a hole in it.
        if outer_end.is_some_and(|outer| end <= outer) {
            continue;
        }
        outer_end = Some(end);
        if start > 0 && !blank(start - 1) {
            gaps.above.insert(start);
        }
        if end + 1 < lines.len() && !blank(end + 1) {
            gaps.below.insert(end);
        }
    }
    // The gap above the next panel already separates the two.
    for line in &gaps.above {
        gaps.below.remove(&(line - 1));
    }
    gaps
}

#[cfg(test)]
mod tests {
    /// The lines with a gap above and below, counting from 1.
    fn gaps(lines: &[&str]) -> (Vec<usize>, Vec<usize>) {
        let lines = crate::analyze(&lines.join("\n")).lines;
        let with = |gap: fn(&crate::LineInfo) -> bool| {
            (1..).zip(&lines).filter(|(_, l)| gap(l)).map(|(n, _)| n).collect()
        };
        (with(|l| l.gap_above), with(|l| l.gap_below))
    }

    // block-spacing.test.ts: "spaces panels from touching lines, with one gap between touching panels"
    #[test]
    fn spaces_panels_from_touching_lines_with_one_gap_between_panels() {
        let lines = ["## Green", "```", ":::success", ":::", "```", ":::success", "Yay", ":::", "After"];
        assert_eq!(gaps(&lines), (vec![2, 6], vec![8]));
    }

    // block-spacing.test.ts: "adds nothing where a blank line already separates the panel"
    #[test]
    fn adds_nothing_where_a_blank_line_separates_the_panel() {
        assert_eq!(gaps(&["Intro", "", "```js", "a", "```", "", "Outro"]), (vec![], vec![]));
    }

    // block-spacing.test.ts: "spaces blockquotes and alerts from touching lines"
    #[test]
    fn spaces_blockquotes_and_alerts_from_touching_lines() {
        assert_eq!(gaps(&["Intro", "> quote", "> more", "> [!NOTE]"]), (vec![2], vec![]));
        let lazy = ["## Note", "> [!NOTE]", "> Text", "Lazy continuation stays in the quote", "", "Next"];
        assert_eq!(gaps(&lazy), (vec![2], vec![]));
        assert_eq!(gaps(&["> quote", "```", "code", "```"]), (vec![2], vec![]));
    }

    // block-spacing.test.ts: "leaves fences inside a container alone"
    #[test]
    fn leaves_fences_inside_a_container_alone() {
        assert_eq!(gaps(&[":::info", "```", "a", "```", ":::"]), (vec![], vec![]));
    }

    // Added in the port: front matter is a panel, and blocks in it are not.
    #[test]
    fn spaces_front_matter_and_ignores_blocks_inside_it() {
        assert_eq!(gaps(&["---", "> not a quote", "---", "Text"]), (vec![], vec![3]));
    }

    // Added in the port: a quote inside a quote shares its bar and its gap.
    #[test]
    fn spaces_a_nested_quote_once() {
        assert_eq!(gaps(&["Intro", "> > nested"]), (vec![2], vec![]));
    }

    // Added in the port: a `:::` line inside a fence opens no container, even with no closer.
    #[test]
    fn ignores_a_container_opener_inside_a_fence() {
        assert_eq!(gaps(&["Intro", "```", ":::info", "```", "After"]), (vec![2], vec![4]));
    }
}
