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

#[test]
fn the_type_filter_adds_its_extensions_as_ext_terms() {
    assert_eq!(file_terms("plan", FileType::All), "plan");
    assert_eq!(
        file_terms("plan", FileType::Spreadsheets),
        "plan ext:xls ext:xlsx ext:ods"
    );
    assert!(file_terms("q", FileType::Images).contains("ext:png"));
    assert_eq!(FileType::ALL.len(), 8);
    assert!(
        FileType::ALL[1..]
            .iter()
            .all(|file_type| !file_type.extensions().is_empty())
    );
}
