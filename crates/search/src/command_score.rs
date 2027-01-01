//! How well a menu's item matches what is typed: a port of cmdk's `command-score`, which HackDesk's
//! menus use. The letters typed must be in the item in the same order; the score is higher the more
//! of them go on from each other or start a word.

use std::collections::HashMap;

/// The next letter typed is the next letter of the item.
const CONTINUES: f64 = 1.;
/// The letter starts a word after a space, or after another sign.
const AFTER_SPACE: f64 = 0.9;
const AFTER_SIGN: f64 = 0.8;
/// The letter is somewhere in a word.
const IN_WORD: f64 = 0.17;
/// Two letters are swapped, or one is missing.
const SWAPPED: f64 = 0.1;
/// For every word or letter that is skipped.
const SKIPPED: f64 = 0.999;
const OTHER_CASE: f64 = 0.9999;
const MORE_FOLLOWS: f64 = 0.99;

struct Search {
    item: Vec<char>,
    typed: Vec<char>,
    item_lower: Vec<char>,
    typed_lower: Vec<char>,
    known: HashMap<(usize, usize), f64>,
}

/// The score of `item`, which can also be found by `keywords`. 0: it does not match.
pub fn command_score(item: &str, keywords: &[&str], typed: &str) -> f64 {
    let item = [&[item], keywords].concat().join(" ");
    let lower = |text: &str| -> Vec<char> {
        let space = |c: char| if c == '-' || c.is_whitespace() { ' ' } else { c };
        text.chars().map(|c| space(c.to_lowercase().next().unwrap_or(c))).collect()
    };
    let (item_lower, typed_lower) = (lower(&item), lower(typed));
    let (item, typed) = (item.chars().collect(), typed.chars().collect());
    Search { item, typed, item_lower, typed_lower, known: HashMap::new() }.score(0, 0)
}

fn is_sign(c: char) -> bool {
    "\\/_+.#\"@[({&".contains(c)
}

fn is_space(c: char) -> bool {
    c == '-' || c.is_whitespace()
}

impl Search {
    /// The score of the item from its letter `at`, for what was typed from `next` on.
    fn score(&mut self, at: usize, next: usize) -> f64 {
        if next == self.typed.len() {
            return if at == self.item.len() { 1. } else { MORE_FOLLOWS };
        }
        if let Some(known) = self.known.get(&(at, next)) {
            return *known;
        }
        let letter = self.typed_lower[next];
        let mut best = 0.;
        for found in at..self.item.len() {
            if self.item_lower[found] != letter {
                continue;
            }
            let mut score = self.score(found + 1, next + 1);
            let before = found.checked_sub(1);
            if score > best {
                if found == at {
                    score *= CONTINUES;
                } else if let Some(before) = before {
                    let skipped = &self.item[at..before];
                    let (factor, count) = match self.item[before] {
                        c if is_sign(c) => (AFTER_SIGN, skipped.iter().filter(|c| is_sign(**c)).count()),
                        c if is_space(c) => (AFTER_SPACE, skipped.iter().filter(|c| is_space(**c)).count()),
                        _ => (IN_WORD, found - at),
                    };
                    score *= factor;
                    if at > 0 {
                        score *= SKIPPED.powi(count as i32);
                    }
                }
                if self.item[found] != self.typed[next] {
                    score *= OTHER_CASE;
                }
            }
            let before = before.map(|before| self.item_lower[before]);
            let after = self.typed_lower.get(next + 1).copied();
            let swapped = score < SWAPPED && before == after;
            if after.is_some() && (swapped || after == Some(letter) && before != Some(letter)) {
                score = score.max(self.score(found + 1, next + 2) * SWAPPED);
            }
            best = f64::max(best, score);
        }
        self.known.insert((at, next), best);
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_starts_a_word_matches_better() {
        let score = |item, typed| command_score(item, &[], typed);
        assert_eq!(score("Make shorter", "x"), 0.);
        assert_eq!(score("fix", "fix"), 1.);
        assert!(score("Fix spelling", "fix") > score("Prefix", "fix"));
        assert!(score("Make shorter", "sho") > score("Translate to English", "s"));
        assert!(score("Make longer", "mkae") > 0., "swapped letters");
        assert!(command_score("Summarize", &["tldr"], "tldr") > 0.);
    }
}
