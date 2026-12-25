//! Ported from HackDesk's plugins/hackdesk.outline/sections.test.ts.

use super::*;

fn outline(note: &str) -> Vec<String> {
    Sections::of(note).iter().map(|s| format!("{} {}", "#".repeat(s.level), s.title)).collect()
}

/// Moves the section called `title` before the one called `before`, or to the end.
fn moved(note: &str, title: &str, before: Option<&str>, level: Option<usize>) -> Option<String> {
    let sections = Sections::of(note);
    let find = |title: &str| sections.iter().position(|s| s.title == title).unwrap();
    let index = find(title);
    let gap = before.map_or(sections.len(), find);
    let moved = sections.move_to(note, index, gap, level.unwrap_or(sections[index].level))?;
    assert_eq!(moved.sections[moved.index].title, title);
    Some(apply(note, &moved.edits))
}

fn to(note: &str, title: &str, before: Option<&str>) -> String {
    moved(note, title, before, None).unwrap()
}

#[test]
fn sections_are_the_headings_as_they_read() {
    let note = "# **Bold** and [a link](x)\n\n## `code` #tag ##\n\nSetext\ntwo\n===\n\nSub\n---\n\n###### Six\n\n####### Seven\n#Not\n";
    assert_eq!(outline(note), ["# Bold and a link", "## code #tag", "# Setext two", "## Sub", "###### Six"]);
    assert_eq!(outline("#\n\n# <b>Hi</b> :tada:"), ["# ", "# Hi :tada:"]);
}

#[test]
fn headings_inside_something_else_are_left_out() {
    let note = [
        "---",
        "title: x",
        "# yaml",
        "---",
        "",
        "# A",
        "",
        "```",
        "# code",
        "```",
        "",
        "    # indented",
        "",
        "> # quote",
        "",
        "- # list",
        "",
        ":::info",
        "# in a box",
        "",
        "::::warning",
        "## nested",
        "::::",
        ":::",
        "",
        "<details>",
        "<summary>More</summary>",
        "",
        "## hidden",
        "",
        "</details>",
        "",
        "# B",
        "",
        ":::info",
        "# After a box without an end",
    ];
    assert_eq!(outline(&note.join("\n")), ["# A", "# B", "# After a box without an end"]);
}

#[test]
fn what_a_heading_says_opens_no_container() {
    assert_eq!(outline("# :::info\n\n## In between\n\n:::\n"), ["# :::info", "## In between"]);
}

#[test]
fn keys_tell_the_same_titles_apart_and_words_are_a_sections_own() {
    let sections = Sections::of("Intro\n\n# A\none two 中文\n\n---\n\n## A\nthree\n");
    let found: Vec<_> = sections.iter().map(|s| (s.key.as_str(), s.words)).collect();
    assert_eq!(found, [("1 A", 5), ("2 A", 2)]);
}

#[test]
fn sections_know_what_they_are_under() {
    let sections = Sections::of("# A\n## B\n### C\n## D\n# E\n");
    assert_eq!(sections.above(2), [1, 0]);
    assert_eq!(sections.above(4), []);
    assert_eq!([0, 1, 3].map(|i| sections.end(i)), [4, 3, 4]);
}

#[test]
fn where_a_section_can_go() {
    let sections = Sections::of("# A\n## B\n### C\n## D\n# E\n");
    assert_eq!(sections.levels_at(3, 2), Some(3..=3), "from the level below to one under the level above");
    assert_eq!(sections.levels_at(1, 5), Some(1..=2), "the end");
    assert_eq!(sections.levels_at(3, 3), Some(1..=4), "its own place");
    assert_eq!(sections.levels_at(4, 0), Some(1..=1), "the start");
    assert_eq!(sections.levels_at(1, 1), Some(2..=2), "without taking in the next section");
    // Never deeper than six.
    assert_eq!(Sections::of("# A\n# B\n###### C\n").levels_at(1, 1), Some(1..=1));
    assert_eq!(Sections::of("###### A\n###### B\n").levels_at(1, 1), Some(1..=6));
}

#[test]
fn a_move_takes_what_is_under_and_leaves_the_space_between() {
    let note = "---\nt: 1\n---\nIntro\n\n# A\na\n\n## A1\na1\n\n\n# B\nb\n\n# C\nc";
    assert_eq!(to(note, "A", None), "---\nt: 1\n---\nIntro\n\n# B\nb\n\n\n# C\nc\n\n# A\na\n\n## A1\na1");
    assert_eq!(
        to(note, "C", Some("A")),
        "---\nt: 1\n---\nIntro\n\n# C\nc\n\n\n# A\na\n\n## A1\na1\n\n# B\nb"
    );
    assert_eq!(to(note, "B", Some("B")), note);
}

#[test]
fn a_move_leaves_the_lines_between_slides() {
    let deck = "# One\n1\n\n---\n\n# Two\n2\n\n----\n\n# Three\n3\n";
    assert_eq!(to(deck, "Three", Some("One")), "# Three\n3\n\n---\n\n# One\n1\n\n----\n\n# Two\n2\n");
    assert_eq!(to(deck, "One", None), "# Two\n2\n\n---\n\n# Three\n3\n\n----\n\n# One\n1\n");
    let nested = "# One\n\n----\n\n## Below\n\n---\n\n# Two\n\n----\n\n## Under\n";
    assert_eq!(
        to(nested, "Two", Some("One")),
        "# Two\n\n----\n\n## Under\n\n---\n\n# One\n\n----\n\n## Below\n"
    );
}

#[test]
fn only_what_moves_is_edited_when_all_spaces_are_the_same() {
    let note = "# A\n\n# B\n\n# C\n\n# D\n";
    let moved = Sections::of(note).move_to(note, 3, 0, 1).unwrap();
    assert_eq!(moved.edits, [(0..0, "# D\n\n".to_owned()), (13..18, String::new())]);
}

#[test]
fn a_comment_above_the_heading_moves_along() {
    let deck = "# One\n\n---\n\n<!-- .slide: data-background=\"x\" -->\n\n# Two\n";
    assert_eq!(
        to(deck, "Two", Some("One")),
        "<!-- .slide: data-background=\"x\" -->\n\n# Two\n\n---\n\n# One\n"
    );
}

#[test]
fn a_new_level_changes_only_the_number_signs() {
    let leveled = |note, title, before, level| moved(note, title, Some(before), Some(level)).unwrap();
    assert_eq!(leveled("# A\n\n# B #\n## B1\ntext\n", "B", "B", 2), "# A\n\n## B #\n### B1\ntext\n");
    assert_eq!(leveled("# A\n\n   ## B\ntext\n", "B", "A", 1), "   # B\ntext\n\n# A\n");
}

#[test]
fn an_underlined_heading_stays_until_its_level_changes() {
    let setext = "A\n===\n\nB\nmore\n---\ntext\n\n# C\n";
    assert_eq!(to(setext, "B more", None), "A\n===\n\n# C\n\nB\nmore\n---\ntext\n");
    let leveled = moved(setext, "B more", Some("B more"), Some(1)).unwrap();
    assert_eq!(leveled, "A\n===\n\n# B more\ntext\n\n# C\n");
}

#[test]
fn what_would_run_into_another_section_does_not_move() {
    assert_eq!(moved("# A\n\n# B\n```\ncode", "B", Some("A"), None), None);
    assert_eq!(moved("# A\n:::\n\n# B\n:::info\ntext", "B", Some("A"), None), None);
}

#[test]
fn every_word_and_space_is_kept_whatever_moves_where() {
    let mut text = "# A\na\n\n## A1\n\n---\n\n### A2\nx\n\n## A3\n# B\nb\n\n\n# C\n## C1\nlast".to_owned();
    let spaces = |note: &str| {
        let sections = Sections::of(note);
        let between = sections.windows(2).map(|w| note[w[0].range.end..w[1].range.start].to_owned());
        let mut spaces: Vec<String> = between.collect();
        spaces.sort();
        spaces
    };
    let before = spaces(&text);
    let mut seed: u64 = 7;
    let mut next = |limit: usize| {
        seed = seed * 48271 % 2_147_483_647;
        seed as usize % limit
    };
    let mut moves = 0;
    for _ in 0..300 {
        let sections = Sections::of(&text);
        let (index, gap) = (next(sections.len()), next(sections.len() + 1));
        let Some(levels) = sections.levels_at(index, gap) else { continue };
        let level = levels.start() + next(levels.end() - levels.start() + 1);
        let moved = sections.move_to(&text, index, gap, level).unwrap();
        moves += usize::from(!moved.edits.is_empty());
        text = apply(&text, &moved.edits);
        assert_eq!(spaces(&text), before);
        let after = Sections::of(&text);
        assert_eq!(after[0].range.start, 0);
        let mut titles: Vec<&str> = after.iter().map(|s| s.title.as_str()).collect();
        titles.sort_unstable();
        assert_eq!(titles, ["A", "A1", "A2", "A3", "B", "C", "C1"]);
    }
    assert!(moves > 100);
}
