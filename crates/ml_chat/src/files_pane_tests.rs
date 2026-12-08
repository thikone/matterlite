// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn snippets_lose_their_marks_and_keep_the_matches_highlighted() {
    let (text, highlighted) = snippet_text("the \u{2}budget\u{3}\n    is\tdue");
    assert_eq!(text, "the budget is due");
    assert_eq!(highlighted, (4..10).collect::<Vec<_>>());
    assert_eq!(snippet_text("plain"), ("plain".to_owned(), Vec::new()));
}

#[test]
fn file_changes_reload_the_list() {
    assert!(affects_files(&StoreDelta::PostsChanged(Vec::new())));
    assert!(!affects_files(&StoreDelta::UserChanged("u".into())));
}
