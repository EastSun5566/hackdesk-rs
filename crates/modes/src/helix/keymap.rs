// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of
// the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
//! Helix's default keys, but for those that need a language server, a syntax tree, a shell, a debugger
//! or more than one view. From
//! `helix-term/src/keymap/default.rs`, so this file is under Helix's license.

use super::State;
use super::commands::Command;

/// All commands.
mod c {
    pub use super::super::{change::*, motion::*, select::*, typing::*, yank::*};
}

/// The keys with a space between them, what they do, and that in words.
type Keys = &'static [(&'static str, Command, &'static str)];

/// Keys that wait for another one, and what for.
const GROUPS: &[(&str, &str)] = &[
    ("g", "Goto"),
    ("m", "Match"),
    ("[", "Left bracket"),
    ("]", "Right bracket"),
    ("space", "Space"),
    ("z", "View"),
    ("Z", "View"),
];

const NORMAL: Keys = &[
    ("h", c::left, "Move left"),
    ("left", c::left, "Move left"),
    ("j", c::row_down, "Move down"),
    ("down", c::row_down, "Move down"),
    ("k", c::row_up, "Move up"),
    ("up", c::row_up, "Move up"),
    ("l", c::right, "Move right"),
    ("right", c::right, "Move right"),
    ("t", c::find_till_char, "Move till next occurrence of char"),
    ("f", c::find_next_char, "Move to next occurrence of char"),
    ("T", c::till_prev_char, "Move till previous occurrence of char"),
    ("F", c::find_prev_char, "Move to previous occurrence of char"),
    ("r", c::replace, "Replace with new char"),
    ("R", c::replace_with_yanked, "Replace with yanked text"),
    ("A-.", c::repeat_last_motion, "Repeat last motion"),
    ("~", c::switch_case, "Switch (toggle) case"),
    ("`", c::switch_to_lowercase, "Switch to lowercase"),
    ("A-`", c::switch_to_uppercase, "Switch to uppercase"),
    ("home", c::goto_line_start, "Goto line start"),
    ("end", c::goto_line_end, "Goto line end"),
    ("w", c::next_word_start, "Move to start of next word"),
    ("b", c::prev_word_start, "Move to start of previous word"),
    ("e", c::next_word_end, "Move to end of next word"),
    ("W", c::next_long_word_start, "Move to start of next long word"),
    ("B", c::prev_long_word_start, "Move to start of previous long word"),
    ("E", c::next_long_word_end, "Move to end of next long word"),
    ("v", c::select_mode, "Enter selection extend mode"),
    ("G", c::goto_line, "Goto line"),
    ("g g", c::goto_file_start, "Goto line number <n> else file start"),
    ("g |", c::goto_column, "Goto column"),
    ("g e", c::goto_last_line, "Goto last line"),
    ("g h", c::goto_line_start, "Goto line start"),
    ("g l", c::goto_line_end, "Goto line end"),
    ("g s", c::goto_first_nonwhitespace, "Goto first non-blank in line"),
    ("g t", c::goto_window_top, "Goto window top"),
    ("g c", c::goto_window_center, "Goto window center"),
    ("g b", c::goto_window_bottom, "Goto window bottom"),
    ("g k", c::line_up, "Move up"),
    ("g j", c::line_down, "Move down"),
    ("g .", c::goto_last_modification, "Goto last modification"),
    (":", c::command_mode, "Enter command mode"),
    ("i", c::insert_mode, "Insert before selection"),
    ("I", c::insert_at_line_start, "Insert at start of line"),
    ("a", c::append_mode, "Append after selection"),
    ("A", c::insert_at_line_end, "Insert at end of line"),
    ("o", c::open_below, "Open new line below selection"),
    ("O", c::open_above, "Open new line above selection"),
    ("d", c::delete_selection, "Delete selection"),
    ("A-d", c::delete_selection_noyank, "Delete selection without yanking"),
    ("c", c::change_selection, "Change selection"),
    ("A-c", c::change_selection_noyank, "Change selection without yanking"),
    ("C", c::copy_selection_on_next_line, "Copy selection on next line"),
    ("A-C", c::copy_selection_on_prev_line, "Copy selection on previous line"),
    ("s", c::select_regex, "Select all regex matches inside selections"),
    ("A-s", c::split_selection_on_newline, "Split selection on newlines"),
    ("A-minus", c::merge_selections, "Merge selections"),
    ("A-_", c::merge_consecutive_selections, "Merge consecutive selections"),
    ("S", c::split_selection, "Split selections on regex matches"),
    (";", c::collapse_selection, "Collapse selection into single cursor"),
    ("A-;", c::flip_selections, "Flip selection cursor and anchor"),
    ("%", c::select_all, "Select whole document"),
    ("x", c::extend_line_below, "Select current line, if already selected, extend to next line"),
    ("X", c::extend_to_line_bounds, "Extend selection to line bounds"),
    ("A-x", c::shrink_to_line_bounds, "Shrink selection to line bounds"),
    ("m m", c::match_brackets, "Goto matching bracket"),
    ("m s", c::surround_add, "Surround add"),
    ("m r", c::surround_replace, "Surround replace"),
    ("m d", c::surround_delete, "Surround delete"),
    ("m a", c::select_textobject_around, "Select around object"),
    ("m i", c::select_textobject_inner, "Select inside object"),
    ("[ p", c::goto_prev_paragraph, "Goto previous paragraph"),
    ("[ space", c::add_newline_above, "Add newline above"),
    ("] p", c::goto_next_paragraph, "Goto next paragraph"),
    ("] space", c::add_newline_below, "Add newline below"),
    ("/", c::search, "Search for regex pattern"),
    ("?", c::rsearch, "Reverse search for regex pattern"),
    ("n", c::search_next, "Select next search match"),
    ("N", c::search_prev, "Select previous search match"),
    ("*", c::search_selection_words, "Use current selection as the search pattern, with word boundaries"),
    ("A-*", c::search_selection, "Use current selection as search pattern"),
    ("u", c::undo, "Undo change"),
    ("U", c::redo, "Redo change"),
    ("A-u", c::undo, "Move backward in history"),
    ("A-U", c::redo, "Move forward in history"),
    ("y", c::yank, "Yank selection"),
    ("p", c::paste_after, "Paste after selection"),
    ("P", c::paste_before, "Paste before selection"),
    ("Q", c::record_macro, "Record macro"),
    ("q", c::replay_macro, "Replay macro"),
    (">", c::indent, "Indent selection"),
    ("<", c::unindent, "Unindent selection"),
    ("J", c::join_selections, "Join lines inside selection"),
    ("A-J", c::join_selections_space, "Join lines inside selection and select spaces"),
    ("K", c::keep_selections, "Keep selections matching regex"),
    ("A-K", c::remove_selections, "Remove selections matching regex"),
    (",", c::keep_primary_selection, "Keep primary selection"),
    ("A-,", c::remove_primary_selection, "Remove primary selection"),
    ("&", c::align_selections, "Align selections in column"),
    ("_", c::trim_selections, "Trim whitespace from selections"),
    ("(", c::rotate_selections_backward, "Rotate selections backward"),
    (")", c::rotate_selections_forward, "Rotate selections forward"),
    ("A-(", c::rotate_contents_backward, "Rotate selections contents backward"),
    ("A-)", c::rotate_contents_forward, "Rotate selection contents forward"),
    ("A-:", c::ensure_selections_forward, "Ensure all selections face forward"),
    ("esc", c::normal_mode, "Enter normal mode"),
    ("C-b", c::page_up, "Move page up"),
    ("pageup", c::page_up, "Move page up"),
    ("C-f", c::page_down, "Move page down"),
    ("pagedown", c::page_down, "Move page down"),
    ("C-u", c::half_page_up, "Move page and cursor half up"),
    ("C-d", c::half_page_down, "Move page and cursor half down"),
    ("C-c", c::toggle_comments, "Comment/uncomment selections"),
    ("C-i", c::jump_forward, "Jump forward on jumplist"),
    ("tab", c::jump_forward, "Jump forward on jumplist"),
    ("C-o", c::jump_backward, "Jump backward on jumplist"),
    ("C-s", c::save_selection, "Save current selection to jumplist"),
    ("space y", c::yank_to_clipboard, "Yank selections to clipboard"),
    ("space Y", c::yank_main_to_clipboard, "Yank main selection to clipboard"),
    ("space p", c::paste_clipboard_after, "Paste clipboard after selections"),
    ("space P", c::paste_clipboard_before, "Paste clipboard before selections"),
    ("space R", c::replace_with_clipboard, "Replace selections by clipboard content"),
    ("space c", c::toggle_comments, "Comment/uncomment selections"),
    ("space C", c::toggle_block_comments, "Block comment/uncomment selections"),
    ("z z", c::align_view_center, "Align view center"),
    ("z c", c::align_view_center, "Align view center"),
    ("z t", c::align_view_top, "Align view top"),
    ("z b", c::align_view_bottom, "Align view bottom"),
    ("z k", c::scroll_up, "Scroll view up"),
    ("z up", c::scroll_up, "Scroll view up"),
    ("z j", c::scroll_down, "Scroll view down"),
    ("z down", c::scroll_down, "Scroll view down"),
    ("z C-b", c::page_up, "Move page up"),
    ("z pageup", c::page_up, "Move page up"),
    ("z C-f", c::page_down, "Move page down"),
    ("z pagedown", c::page_down, "Move page down"),
    ("z C-u", c::half_page_up, "Move page and cursor half up"),
    ("z backspace", c::half_page_up, "Move page and cursor half up"),
    ("z C-d", c::half_page_down, "Move page and cursor half down"),
    ("z space", c::half_page_down, "Move page and cursor half down"),
    ("z /", c::search, "Search for regex pattern"),
    ("z ?", c::rsearch, "Reverse search for regex pattern"),
    ("z n", c::search_next, "Select next search match"),
    ("z N", c::search_prev, "Select previous search match"),
    ("\"", c::select_register, "Select register"),
    ("C-a", c::increment, "Increment item under cursor"),
    ("C-x", c::decrement, "Decrement item under cursor"),
];

/// Keys that do something else while a selection is extended. Moving extends it anyway.
const SELECT: Keys = &[("v", c::normal_mode, "Enter normal mode")];

const INSERT: Keys = &[
    ("esc", c::normal_mode, "Enter normal mode"),
    ("C-s", c::commit_undo_checkpoint, "Commit changes to new checkpoint"),
    ("C-r", c::insert_register, "Insert register"),
    ("C-w", c::delete_word_backward, "Delete previous word"),
    ("A-backspace", c::delete_word_backward, "Delete previous word"),
    ("A-d", c::delete_word_forward, "Delete next word"),
    ("A-del", c::delete_word_forward, "Delete next word"),
    ("C-u", c::kill_to_line_start, "Delete till start of line"),
    ("C-k", c::kill_to_line_end, "Delete till end of line"),
    ("C-h", c::delete_char_backward, "Delete previous char"),
    ("backspace", c::delete_char_backward, "Delete previous char"),
    ("S-backspace", c::delete_char_backward, "Delete previous char"),
    ("C-d", c::delete_char_forward, "Delete next char"),
    ("del", c::delete_char_forward, "Delete next char"),
    ("C-j", c::insert_newline, "Insert newline char"),
    ("ret", c::insert_newline, "Insert newline char"),
    ("tab", c::insert_tab, "Insert tab char"),
    ("S-tab", c::insert_tab, "Insert tab char"),
    ("up", c::row_up, "Move up"),
    ("down", c::row_down, "Move down"),
    ("left", c::left, "Move left"),
    ("right", c::right, "Move right"),
    ("pageup", c::page_up, "Move page up"),
    ("pagedown", c::page_down, "Move page down"),
    ("home", c::goto_line_start, "Goto line start"),
    ("end", c::goto_line_end_newline, "Goto newline at line end"),
];

pub enum Found {
    Command(Command),
    /// More keys have to follow.
    Group,
    Nothing,
}

fn tables(state: State) -> [Keys; 2] {
    match state {
        State::Normal => [&[], NORMAL],
        State::Select => [SELECT, NORMAL],
        State::Insert => [&[], INSERT],
    }
}

/// `Z` is `z`, but it stays.
fn path(keys: &[String]) -> String {
    let path = keys.join(" ");
    path.strip_prefix('Z').map_or(path.clone(), |rest| format!("z{rest}"))
}

pub fn find(state: State, keys: &[String]) -> Found {
    let path = path(keys);
    let mut keys = tables(state).into_iter().flatten();
    match keys.clone().find(|(keys, ..)| *keys == path) {
        Some((_, command, _)) => Found::Command(*command),
        None if keys.any(|(keys, ..)| keys.starts_with(&(path.clone() + " "))) => Found::Group,
        None => Found::Nothing,
    }
}

pub fn has(state: State, key: &str) -> bool {
    !matches!(find(state, &[key.to_owned()]), Found::Nothing)
}

/// The keys that can follow.
pub fn help(state: State, keys: &[String]) -> Option<(String, String)> {
    let first = keys.first()?;
    let title = GROUPS.iter().find(|(key, _)| key == first)?.1;
    let start = path(keys) + " ";
    let mut lines: Vec<(String, &str)> = Vec::new();
    for (keys, _, about) in tables(state).into_iter().flatten() {
        let Some(key) = keys.strip_prefix(&start) else { continue };
        match lines.iter_mut().find(|(_, line)| line == about) {
            Some((keys, _)) => *keys += &format!(", {key}"),
            None => lines.push((key.to_owned(), about)),
        }
    }
    Some((title.to_owned(), aligned(&lines)))
}

/// Two columns.
pub fn aligned<K: AsRef<str>, A: AsRef<str>>(lines: &[(K, A)]) -> String {
    let width = lines.iter().map(|(key, _)| key.as_ref().chars().count()).max().unwrap_or(0);
    let line = |(key, about): &(K, A)| format!("{:width$}  {}", key.as_ref(), about.as_ref());
    lines.iter().map(line).collect::<Vec<_>>().join("\n")
}
