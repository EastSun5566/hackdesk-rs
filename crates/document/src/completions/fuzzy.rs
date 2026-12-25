//! How well a label matches what is typed, scored as CodeMirror does it, so the options come in the
//! same order as in HackDesk.
//!
//! From best to worst: the label starts with the text, its words start with the letters (`sml` for
//! `see-my-link`), it holds the text somewhere, it holds the letters in order.

use std::ops::Range;

/// What a match loses for not being perfect.
const GAP: i32 = -1100;
const NOT_START: i32 = -700;
const CASE_FOLD: i32 = -200;
const BY_WORD: i32 = -100;
const NOT_FULL: i32 = -100;

/// Only this much of a label is looked at.
const LONGEST: usize = 200;

/// A letter and its other case.
#[derive(Clone, Copy)]
struct Letter {
    exact: char,
    folded: char,
}

impl Letter {
    fn new(exact: char) -> Self {
        let upper = exact.to_uppercase().next().unwrap_or(exact);
        let folded = if upper == exact { exact.to_lowercase().next().unwrap_or(exact) } else { upper };
        Self { exact, folded }
    }

    fn is(self, c: char) -> bool {
        c == self.exact || c == self.folded
    }
}

/// What has been typed.
pub(super) struct Matcher {
    letters: Vec<Letter>,
}

impl Matcher {
    pub fn new(typed: &str) -> Self {
        Self { letters: typed.chars().map(Letter::new).collect() }
    }

    /// The score of `label`, higher is better, and the parts of it that match.
    pub fn score(&self, label: &str) -> Option<(i32, Vec<Range<usize>>)> {
        let letters = &self.letters[..];
        let word: Vec<(usize, char)> = label.char_indices().collect();
        let (typed, length) = (letters.len(), word.len());
        if typed == 0 {
            return Some((NOT_FULL, Vec::new()));
        }
        if length < typed {
            return None;
        }
        let not_full = if length == typed { 0 } else { NOT_FULL };
        // The parts at these places in the label, joined where they touch.
        let parts = |places: &[usize]| {
            let mut parts: Vec<Range<usize>> = Vec::new();
            for &(at, c) in places.iter().map(|&i| &word[i]) {
                match parts.last_mut() {
                    Some(last) if last.end == at => last.end += c.len_utf8(),
                    _ => parts.push(at..at + c.len_utf8()),
                }
            }
            parts
        };
        let run = |start: usize| parts(&(start..start + typed).collect::<Vec<_>>());
        // Longer labels rank below shorter ones.
        let long = -(length as i32);

        if let [only] = letters {
            let first = word[0].1;
            let fold = if first == only.exact { 0 } else { CASE_FOLD };
            return only.is(first).then(|| (not_full + fold, run(0)));
        }
        let holds = |at: usize, same: fn(Letter, char) -> bool| {
            word[at..at + typed].iter().zip(letters).all(|((_, c), l)| same(*l, *c))
        };
        let exact = (0..=length - typed).find(|at| holds(*at, |l, c| l.exact == c));
        if exact == Some(0) {
            return Some((not_full, run(0)));
        }
        let seen = &word[..length.min(LONGEST)];
        let mut any = Vec::new();
        for (i, (_, c)) in seen.iter().enumerate() {
            if any.len() < typed && letters[any.len()].is(*c) {
                any.push(i);
            }
        }
        if exact.is_none() && any.len() < typed {
            return None;
        }

        let by_word = ByWord::new(seen, letters);
        if by_word.places.len() == typed && by_word.places[0] == 0 && by_word.adjacent {
            return Some((BY_WORD + by_word.fold() + long, parts(&by_word.places)));
        }
        let folded = (0..=length - typed).find(|at| holds(*at, Letter::is));
        if exact.is_none() && folded == Some(0) {
            return Some((CASE_FOLD + long + not_full, run(0)));
        }
        if let Some(at) = exact {
            return Some((NOT_START + long, run(at)));
        }
        if let Some(at) = folded {
            return Some((CASE_FOLD + NOT_START + long, run(at)));
        }
        if by_word.places.len() == typed {
            let gap = if by_word.adjacent { 0 } else { GAP };
            return Some((BY_WORD + by_word.fold() + NOT_START + gap + long, parts(&by_word.places)));
        }
        let start = if any[0] == 0 { 0 } else { NOT_START };
        (typed > 2).then(|| (start + CASE_FOLD + GAP + long, parts(&any)))
    }
}

/// The letters typed, as the first letters of the label's words.
struct ByWord {
    places: Vec<usize>,
    folded: bool,
    /// Whether no word was left out.
    adjacent: bool,
}

impl ByWord {
    fn new(word: &[(usize, char)], letters: &[Letter]) -> Self {
        let mut found = Self { places: Vec::new(), folded: false, adjacent: true };
        let has_lower = word.iter().any(|(_, c)| c.is_ascii_lowercase());
        let mut in_word = false;
        for (i, &(_, c)) in word.iter().enumerate() {
            let Some(letter) = letters.get(found.places.len()) else { break };
            let upper = c.is_uppercase();
            let part_of_word = upper || c.is_lowercase() || c.is_ascii_digit();
            if i == 0 || (upper && has_lower) || (!in_word && part_of_word) {
                if letter.is(c) {
                    found.folded |= c != letter.exact;
                    found.places.push(i);
                } else {
                    found.adjacent = false;
                }
            }
            in_word = part_of_word;
        }
        found
    }

    fn fold(&self) -> i32 {
        if self.folded { CASE_FOLD } else { 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(typed: &str, labels: &[&'static str]) -> Vec<&'static str> {
        let matcher = Matcher::new(typed);
        let mut found: Vec<_> = labels.iter().filter_map(|l| Some((matcher.score(l)?.0, *l))).collect();
        found.sort_by_key(|(score, _)| -score);
        found.into_iter().map(|(_, l)| l).collect()
    }

    fn matched(typed: &str, label: &str) -> Vec<String> {
        let (_, parts) = Matcher::new(typed).score(label).unwrap();
        parts.into_iter().map(|r| label[r].to_owned()).collect()
    }

    #[test]
    fn ranks_starts_words_middles_and_loose_letters() {
        assert_eq!(
            order("abc", &["xabc", "a-long-beach-code", "a_x_b_x_c", "abcd", "ABCD", "a-b-c"]),
            ["abcd", "a-b-c", "ABCD", "xabc", "a_x_b_x_c", "a-long-beach-code"]
        );
    }

    #[test]
    fn shorter_labels_come_first_among_loose_matches() {
        assert_eq!(order(":sm", &[":classical_building:", ":spam:", ":sum:"]), [":sum:", ":spam:"]);
        assert_eq!(order(":sm", &[":stadium:", ":spam:"]), [":spam:", ":stadium:"]);
    }

    #[test]
    fn one_letter_matches_only_the_start_and_two_must_touch() {
        assert_eq!(order("b", &["abc", "bcd", "Bcd"]), ["bcd", "Bcd"]);
        assert_eq!(order("ac", &["abc", "xac"]), ["xac"]);
    }

    #[test]
    fn tells_which_letters_match() {
        assert_eq!(matched("sml", "see-my-link"), ["s", "m", "l"]);
        assert_eq!(matched("LIN", "a-link"), ["lin"]);
        assert_eq!(matched(":sad", ":so_and_so:"), [":s", "a", "d"]);
        assert_eq!(matched("筆記", "我的筆記"), ["筆記"]);
    }
}
