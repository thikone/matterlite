// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn query_words_leave_out_modifiers_exclusions_quotes_and_wildcards() {
    assert_eq!(
        query_words(r#"Deploy* "release notes" -draft from:bob in:dev on:2026-12-01"#),
        vec!["deploy", "release", "notes"]
    );
    assert!(query_words("from:bob").is_empty());
}
