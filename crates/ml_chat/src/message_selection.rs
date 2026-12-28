// SPDX-License-Identifier: AGPL-3.0-only

//! Which messages of a chat are selected (ReportedIssues.md CHAT-004), as a file manager
//! selects (user decision): Ctrl/Cmd+click adds or removes one message, Shift+click makes the
//! selection the range from the last Ctrl/Cmd+clicked message (or the newest one) to the
//! clicked one, Ctrl/Cmd+Shift+click adds such a range.
//!
//! A range is kept by its two ends in the timeline, not by its messages, so what lies between
//! them is selected whether it is loaded or not: a "not loaded" row in it is selected, and the
//! messages it loads are. Single messages are kept beside the ranges: those added outside them
//! and those removed inside.

use std::collections::BTreeSet;

use mm_store::Key;

/// The messages of one row of the timeline, oldest first: one for a post, several for system
/// messages shown combined.
pub type RowKeys = [Key];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageSelection {
    /// The row last Ctrl/Cmd+clicked, by its oldest and newest message: where a Shift+click's
    /// range starts.
    anchor: Option<(Key, Key)>,
    /// Ranges of the timeline, both ends included.
    ranges: Vec<(Key, Key)>,
    /// Messages selected outside the ranges.
    added: BTreeSet<Key>,
    /// Messages unselected inside them.
    removed: BTreeSet<Key>,
}

impl MessageSelection {
    /// Whether nothing is selected.
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty() && self.added.is_empty()
    }

    fn in_range(&self, key: &Key) -> bool {
        self.ranges
            .iter()
            .any(|(oldest, newest)| oldest <= key && key <= newest)
    }

    pub fn contains(&self, key: &Key) -> bool {
        self.added.contains(key) || (self.in_range(key) && !self.removed.contains(key))
    }

    /// Whether a row is selected: its messages are selected and unselected together.
    pub fn has_row(&self, row: &RowKeys) -> bool {
        row.first().is_some_and(|key| self.contains(key))
    }

    /// Whether a row is all that is selected.
    pub fn is_just(&self, row: &RowKeys) -> bool {
        let (Some(oldest), Some(newest)) = (row.first(), row.last()) else {
            return false;
        };
        self.has_row(row)
            && self.added.iter().all(|key| row.contains(key))
            && self
                .ranges
                .iter()
                .all(|range| range.0 == *oldest && range.1 == *newest)
    }

    /// Whether the messages not loaded between two loaded ones are selected: a range runs
    /// over both. `above` is the newest message loaded before them, `below` the oldest after.
    pub fn covers_gap(&self, above: Option<&Key>, below: Option<&Key>) -> bool {
        let (Some(above), Some(below)) = (above, below) else {
            return false;
        };
        self.ranges
            .iter()
            .any(|(oldest, newest)| oldest <= above && below <= newest)
    }

    /// Ctrl/Cmd+click on a row: selects it, or unselects it when it is selected; the next
    /// Shift+click's range starts at it.
    pub fn toggle(&mut self, row: &RowKeys) {
        let (Some(oldest), Some(newest)) = (row.first(), row.last()) else {
            return;
        };
        let selected = self.has_row(row);
        for key in row {
            if selected {
                self.added.remove(key);
                if self.in_range(key) {
                    self.removed.insert(key.clone());
                }
            } else {
                self.removed.remove(key);
                if !self.in_range(key) {
                    self.added.insert(key.clone());
                }
            }
        }
        // a range that was this row alone is gone with it
        if selected {
            let (removed, added) = (&mut self.removed, &self.added);
            self.ranges.retain(|range| {
                let alone = range.0 == *oldest && range.1 == *newest;
                if alone {
                    removed.retain(|key| !(range.0 <= *key && *key <= range.1));
                }
                !alone
            });
            if self.ranges.is_empty() && added.is_empty() {
                self.removed.clear();
            }
        }
        self.anchor = Some((oldest.clone(), newest.clone()));
    }

    /// The range from the anchor (or the chat's `newest` message) to a row, its ends included.
    fn range_to(&self, row: &RowKeys, newest: Option<&Key>) -> Option<(Key, Key)> {
        let (first, last) = (row.first()?, row.last()?);
        let (from, to) = match (&self.anchor, newest) {
            (Some((oldest, newest)), _) => (oldest, newest),
            (None, Some(newest)) => (newest, newest),
            (None, None) => (first, last),
        };
        Some((from.min(first).clone(), to.max(last).clone()))
    }

    /// Shift+click on a row: the selection becomes the range from the last Ctrl/Cmd+clicked
    /// row to it, or from the chat's `newest` message when no row was.
    pub fn select_range(&mut self, row: &RowKeys, newest: Option<&Key>) {
        let Some(range) = self.range_to(row, newest) else {
            return;
        };
        self.ranges = vec![range];
        self.added.clear();
        self.removed.clear();
    }

    /// Ctrl/Cmd+Shift+click on a row: that range is added to what is selected.
    pub fn add_range(&mut self, row: &RowKeys, newest: Option<&Key>) {
        let Some(range) = self.range_to(row, newest) else {
            return;
        };
        let within = |key: &Key| range.0 <= *key && *key <= range.1;
        self.removed.retain(|key| !within(key));
        self.added.retain(|key| !within(key));
        self.ranges.push(range);
    }

    /// Nothing is selected any more.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
#[path = "message_selection_tests.rs"]
mod tests;
