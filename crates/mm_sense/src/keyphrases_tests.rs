// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::text::terms;

#[test]
fn subject_terms_leave_out_names_ratings_and_code() {
    let names = name_words(["Ann Lee", "Bob"]);
    assert!(subject_term("pump", &names));
    for term in [
        "ann", "pump lee", "crap", "foo_bar", "std::vec", "a.b.c", "main.cpp",
    ] {
        assert!(!subject_term(term, &names), "{term}");
    }
    assert!(subject_term("report.pdf", &names));
}

#[test]
fn keyphrases_prefer_terms_of_their_own_segment_and_bigrams() {
    let texts = [
        "the ultrasonic cleaner broke",
        "ultrasonic cleaner tank leaks",
        "ultrasonic cleaner again",
        "pizza tonight",
        "pizza place downtown",
        "pizza place opens",
    ];
    let terms: Vec<Vec<String>> = texts.iter().map(|t| terms(t)).collect();
    let docs = vec![
        vec![Span { start: 0, end: 3 }],
        vec![Span { start: 3, end: 6 }],
    ];
    let got = keyphrases(&docs, &terms, &HashSet::new(), 4, 15);
    assert_eq!(got[0], ["ultrasonic cleaner"]);
    assert_eq!(got[1], ["pizza place"]);
}
