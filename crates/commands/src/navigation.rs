//! Navigation hints: while ⌘ (Ctrl on Windows and Linux) is held, each thing the keyboard can reach
//! shows a short code, and typing the code goes there.
//!
//! [`letters`] says which letters codes may use, [`codes`] gives each thing its code, and [`places`]
//! puts the codes next to the things without overlaps.

use crate::keys::{Overrides, resolve};
use hackdesk_settings::shortcut::{Platform, parse};
use std::collections::HashMap;

const ALPHABET: &str = "asdfghjklqwertyuiopzxcvbnm";
/// Letters that edit text or control the window on some system, whatever the user's shortcuts are.
const NATIVE: &str = "acvxyzfhmpqwer";

/// The letters that no shortcut uses with ⌘ (Ctrl) alone.
pub fn letters(platform: Platform, overrides: &Overrides, character_keys: bool) -> Vec<char> {
    let mut used: Vec<String> = NATIVE.chars().map(String::from).collect();
    for command in crate::all() {
        let keys = resolve(command, overrides, character_keys).unwrap_or_default();
        used.extend(parse(keys, platform).into_iter().filter_map(|shortcut| {
            let primary = match platform {
                Platform::Mac => shortcut.meta && !shortcut.ctrl,
                Platform::Other => shortcut.ctrl && !shortcut.meta,
            };
            (primary && !shortcut.shift && !shortcut.alt).then(|| shortcut.key.to_lowercase())
        }));
    }
    ALPHABET.chars().filter(|letter| !used.iter().any(|key| key.chars().eq([*letter]))).collect()
}

/// A code for each id, or `None` with too few letters for them. No code starts another one. An id keeps
/// the code it had before, so people can learn the codes of things they use often.
pub fn codes(
    ids: &[String],
    letters: &[char],
    before: &HashMap<String, String>,
) -> Option<HashMap<String, String>> {
    if letters.len() < 2 {
        return None;
    }
    let free = |given: &HashMap<String, String>, code: &str| {
        !given.values().any(|other| other.starts_with(code) || code.starts_with(other.as_str()))
    };
    let mut given: HashMap<String, String> = HashMap::new();
    for id in ids {
        if let Some(code) = before.get(id)
            && code.chars().all(|letter| letters.contains(&letter))
            && free(&given, code)
        {
            given.insert(id.clone(), code.clone());
        }
    }
    let missing: Vec<&String> = ids.iter().filter(|id| !given.contains_key(*id)).collect();
    let mut available = Vec::new();
    for length in 2..=4 {
        available = of_length(letters, length);
        available.retain(|code| free(&given, code));
        if available.len() >= missing.len() {
            break;
        }
    }
    if available.len() < missing.len() {
        // The kept codes may leave too few for the rest. Then all start over.
        return if before.is_empty() { None } else { codes(ids, letters, &HashMap::new()) };
    }
    given.extend(missing.into_iter().cloned().zip(available));
    Some(given)
}

fn of_length(letters: &[char], length: usize) -> Vec<String> {
    (0..length).fold(vec![String::new()], |codes, _| {
        codes.iter().flat_map(|code| letters.iter().map(move |letter| format!("{code}{letter}"))).collect()
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    fn right(&self) -> f32 {
        self.left + self.width
    }

    fn bottom(&self) -> f32 {
        self.top + self.height
    }

    /// Whether the two overlap or are less than 2 pixels apart.
    fn touches(&self, other: &Rect) -> bool {
        self.left < other.right() + 2.
            && self.right() + 2. > other.left
            && self.top < other.bottom() + 2.
            && self.bottom() + 2. > other.top
    }
}

/// How wide a character of a hint is, at most.
const CHARACTER: f32 = 6.;

/// Where each hint goes in a window of `size`: at the top right of its thing, or the nearest place above
/// or below that is free. A hint is the thing's rectangle, its code and its own shortcut.
pub fn places<'a>(
    hints: impl ExactSizeIterator<Item = (Rect, &'a str, Option<&'a str>)>,
    size: (f32, f32),
) -> Vec<Rect> {
    let count = hints.len();
    let mut placed: Vec<Rect> = Vec::with_capacity(count);
    for (target, code, shortcut) in hints {
        let wide = |text: &str| text.chars().count() as f32 * CHARACTER + 10.;
        let width = wide(code).max(shortcut.map_or(0., wide)).max(24.);
        let height = if shortcut.is_some() { 30. } else { 18. };
        let left = (target.right() - width).min(size.0 - width - 2.).max(2.);
        let first = (target.top - 6.).max(2.);
        let step = height + 2.;
        let further = (1..=count).flat_map(|i| [first + i as f32 * step, first - i as f32 * step]);
        let mut tops = [first, target.bottom() + 2., target.top - step].into_iter().chain(further);
        let at = |top: f32| Rect { left, top, width, height };
        let top = tops.find(|top| {
            *top >= 2. && top + height <= size.1 - 2. && !placed.iter().any(|other| at(*top).touches(other))
        });
        placed.push(at(top.unwrap_or(first)));
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(count: usize) -> Vec<String> {
        (0..count).map(|i| i.to_string()).collect()
    }

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    /// No code is, or starts, another one.
    fn assert_apart(codes: &HashMap<String, String>) {
        for (a, code) in codes {
            assert!(codes.iter().all(|(b, other)| a == b || !other.starts_with(code)), "{codes:?}");
        }
    }

    #[test]
    fn codes_have_two_letters_and_stay_with_their_things() {
        let first = codes(&["a".into(), "b".into(), "c".into()], &chars("ijk"), &HashMap::new()).unwrap();
        assert!(first.values().all(|code| code.len() == 2));
        assert_apart(&first);
        let next = codes(&["new".into(), "c".into(), "b".into()], &chars("ijk"), &first).unwrap();
        assert_eq!((&next["b"], &next["c"]), (&first["b"], &first["c"]));
        assert_apart(&next);
    }

    #[test]
    fn codes_start_over_when_the_old_ones_leave_no_room() {
        let letters = chars("dglui");
        let before = codes(&ids(25), &letters, &HashMap::new()).unwrap();
        let next = codes(&ids(27), &letters, &before).unwrap();
        assert_eq!(next.len(), 27);
        assert_apart(&next);
    }

    #[test]
    fn long_lists_get_longer_codes() {
        let before = HashMap::from([("0".to_owned(), "ii".to_owned())]);
        let some = codes(&ids(6), &chars("ij"), &before).unwrap();
        assert_eq!(some["0"], "ii");
        assert_apart(&some);
        assert_eq!(codes(&ids(9), &chars("ij"), &HashMap::new()).unwrap()["0"].len(), 4);
        assert_eq!(codes(&ids(17), &chars("ij"), &HashMap::new()), None);
        assert_eq!(codes(&ids(1), &chars("i"), &HashMap::new()), None);
    }

    #[test]
    fn letters_leave_out_what_shortcuts_use() {
        let usual: String = letters(Platform::Mac, &Overrides::new(), true).into_iter().collect();
        // As HackDesk shows on a Mac with its own shortcuts.
        assert_eq!(usual, "dglui");
        let changed = Overrides::from([("new-note".to_owned(), "mod+i,mod+shift+l".to_owned())]);
        let changed = letters(Platform::Mac, &changed, true);
        assert!(!changed.contains(&'i') && changed.contains(&'l'));
        let other = letters(Platform::Other, &Overrides::new(), true);
        assert!(codes(&ids(40), &other, &HashMap::new()).is_some());
    }

    #[test]
    fn hints_stay_in_the_window_and_apart() {
        let button = |i: usize| Rect { left: i as f32 * 28., top: 0., width: 24., height: 24. };
        let hints = (0..8).map(|i| (button(i), "ij", Some("Ctrl+Shift+R")));
        let placed = places(hints, (600., 400.));
        for (i, a) in placed.iter().enumerate() {
            assert!(a.top >= 2. && a.left >= 2.);
            assert!(placed.iter().enumerate().all(|(j, b)| i == j || !a.touches(b)));
        }
    }
}
