// SPDX-License-Identifier: AGPL-3.0-only

use mm_model::PostId;

use super::*;

/// The message posted at `at`.
fn key(at: i64) -> Key {
    (at, PostId::new(format!("post{at}")))
}

fn row(at: i64) -> Vec<Key> {
    vec![key(at)]
}

/// Which of the messages 1 to 9 are selected.
fn selected(selection: &MessageSelection) -> Vec<i64> {
    (1..=9).filter(|at| selection.contains(&key(*at))).collect()
}

#[test]
fn ctrl_click_selects_and_unselects_one_message() {
    // ReportedIssues.md CHAT-004
    let mut selection = MessageSelection::default();
    assert!(selection.is_empty());
    selection.toggle(&row(3));
    selection.toggle(&row(7));
    assert_eq!(selected(&selection), [3, 7]);
    selection.toggle(&row(3));
    assert_eq!(selected(&selection), [7]);
    selection.toggle(&row(7));
    assert!(selection.is_empty());
}

#[test]
fn shift_click_selects_from_the_last_ctrl_clicked_message() {
    let mut selection = MessageSelection::default();
    selection.toggle(&row(2));
    selection.toggle(&row(5));
    // the range takes the place of what was selected (user decision: as a file manager)
    selection.select_range(&row(8), Some(&key(9)));
    assert_eq!(selected(&selection), [5, 6, 7, 8]);
    // another Shift+click reshapes it from the same message, also to the other side
    selection.select_range(&row(3), Some(&key(9)));
    assert_eq!(selected(&selection), [3, 4, 5]);
    // Ctrl+click then adds and removes single messages
    selection.toggle(&row(4));
    selection.toggle(&row(8));
    assert_eq!(selected(&selection), [3, 5, 8]);
    selection.toggle(&row(4));
    assert_eq!(selected(&selection), [3, 4, 5, 8]);
}

#[test]
fn without_a_ctrl_clicked_message_the_range_starts_at_the_newest() {
    let mut selection = MessageSelection::default();
    selection.select_range(&row(6), Some(&key(9)));
    assert_eq!(selected(&selection), [6, 7, 8, 9]);
    selection.select_range(&row(8), Some(&key(9)));
    assert_eq!(selected(&selection), [8, 9]);
}

#[test]
fn ctrl_shift_click_adds_a_range() {
    let mut selection = MessageSelection::default();
    selection.toggle(&row(1));
    selection.toggle(&row(4));
    selection.add_range(&row(6), Some(&key(9)));
    assert_eq!(selected(&selection), [1, 4, 5, 6]);
    // a message unselected in a range is selected again by a range over it
    selection.toggle(&row(5));
    selection.toggle(&row(5));
    selection.toggle(&row(5));
    assert_eq!(selected(&selection), [1, 4, 6]);
    selection.add_range(&row(7), Some(&key(9)));
    assert_eq!(selected(&selection), [1, 4, 5, 6, 7]);
}

#[test]
fn a_range_selects_what_is_not_loaded_in_it() {
    let mut selection = MessageSelection::default();
    selection.toggle(&row(2));
    selection.select_range(&row(8), None);
    // the messages 3 to 6 are not loaded: their row is selected, and they are when they load
    assert!(selection.covers_gap(Some(&key(2)), Some(&key(7))));
    assert!(selection.contains(&key(4)));
    // also with the message beside the gap unselected
    selection.toggle(&row(7));
    assert!(selection.covers_gap(Some(&key(2)), Some(&key(7))));
    // not a gap the range doesn't run over, nor one at the timeline's end
    assert!(!selection.covers_gap(Some(&key(1)), Some(&key(2))));
    assert!(!selection.covers_gap(Some(&key(8)), Some(&key(9))));
    assert!(!selection.covers_gap(None, Some(&key(2))));
    // single messages on both sides of a gap don't select it
    let mut singles = MessageSelection::default();
    singles.toggle(&row(2));
    singles.toggle(&row(7));
    assert!(!singles.covers_gap(Some(&key(2)), Some(&key(7))));
}

#[test]
fn combined_system_messages_are_selected_together() {
    let mut selection = MessageSelection::default();
    let combined = vec![key(4), key(5), key(6)];
    selection.toggle(&combined);
    assert_eq!(selected(&selection), [4, 5, 6]);
    // a range from the row takes all of it, whichever side it goes
    selection.select_range(&row(8), Some(&key(9)));
    assert_eq!(selected(&selection), [4, 5, 6, 7, 8]);
    selection.select_range(&row(2), Some(&key(9)));
    assert_eq!(selected(&selection), [2, 3, 4, 5, 6]);
    selection.toggle(&combined);
    assert_eq!(selected(&selection), [2, 3]);
    assert!(!selection.has_row(&combined));
}

#[test]
fn unselecting_the_only_message_of_a_range_leaves_nothing_selected() {
    // Esc then has no selection to clear first
    let mut selection = MessageSelection::default();
    selection.select_range(&row(9), Some(&key(9)));
    assert_eq!(selected(&selection), [9]);
    selection.toggle(&row(9));
    assert!(selection.is_empty());
    selection.clear();
    assert!(selection.is_empty());
}

#[test]
fn one_selected_message_is_told_from_several() {
    // ReportedIssues.md CHAT-004 step 2: a right-click on it opens its own post menu
    let mut selection = MessageSelection::default();
    assert!(!selection.is_just(&row(3)));
    selection.toggle(&row(3));
    assert!(selection.is_just(&row(3)));
    assert!(!selection.is_just(&row(4)));
    selection.toggle(&row(5));
    assert!(!selection.is_just(&row(3)));
    // a range of one message is that message alone
    selection.select_range(&row(5), Some(&key(9)));
    assert!(selection.is_just(&row(5)));
    selection.select_range(&row(6), Some(&key(9)));
    assert!(!selection.is_just(&row(5)));
}
