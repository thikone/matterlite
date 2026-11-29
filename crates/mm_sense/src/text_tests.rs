// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn tokens_keep_identifiers_and_drop_possessives() {
    assert_eq!(
        tokens("The DMM6500's C# port, .NET and µC: it’s x-ray 5 5G"),
        [
            "the", "dmm6500", "c#", "port", "net", "and", "µc", "it", "x-ray", "5g"
        ]
    );
}

#[test]
fn terms_are_content_words_and_their_bigrams() {
    assert_eq!(
        terms("The ultrasonic cleaner is broken, really broken 2024 tank"),
        [
            "ultrasonic",
            "cleaner",
            "ultrasonic cleaner",
            "broken",
            "broken",
            "tank"
        ]
    );
    // Too long, a number or a stop word ends a bigram run.
    assert_eq!(
        terms("abcdefghijklmnopqrstuvwxyz pump 3.14 valve"),
        ["pump", "valve"]
    );
}

#[test]
fn cleaning_drops_code_links_and_urls() {
    assert_eq!(
        clean(
            "see ```\nfn main() {}\n``` and [the docs](http://x.y) ![img](a.png) at https://a.b/c  ok"
        ),
        "see [code] and the docs at [link] ok"
    );
    assert!(is_stop("code") && is_stop("link"));
    assert_eq!(word_count(" a  b\tc "), 3);
}
