// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

use TextMenuItem::*;

fn offer(selection: bool, editable: bool, paste: bool) -> Vec<Vec<TextMenuItem>> {
    offered(TextOffer {
        selection,
        editable,
        paste,
    })
}

#[test]
fn each_item_is_offered_only_when_it_can_be_done() {
    // ReportedIssues.md COMP-001
    assert_eq!(offer(false, false, false), vec![vec![SelectAll]]);
    assert_eq!(offer(false, false, true), vec![vec![SelectAll]]);
    assert_eq!(offer(true, false, true), vec![vec![Copy], vec![SelectAll]]);
    assert_eq!(offer(false, true, false), vec![vec![SelectAll]]);
    assert_eq!(offer(false, true, true), vec![vec![Paste], vec![SelectAll]]);
    assert_eq!(
        offer(true, true, false),
        vec![vec![Cut, Copy], vec![SelectAll]]
    );
    assert_eq!(
        offer(true, true, true),
        vec![vec![Cut, Copy, Paste], vec![SelectAll]]
    );
}

#[test]
fn the_fixed_keys_read_like_the_other_menus() {
    let expected = if cfg!(target_os = "macos") {
        "⌘C"
    } else {
        "Ctrl+C"
    };
    assert_eq!(Copy.fixed_shortcut().as_deref(), Some(expected));
}
