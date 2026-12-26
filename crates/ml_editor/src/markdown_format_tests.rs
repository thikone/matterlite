// SPDX-License-Identifier: AGPL-3.0-only
// The cases of the Mattermost webapp's `webapp/channels/src/utils/markdown/apply_markdown.test.tsx`
// @ 5b9537164d (Apache-2.0), as a table.

use super::*;

#[test]
fn the_webapps_cases_give_the_webapps_results() {
    use MarkdownMode::*;
    let cases = [
        // should add ordered list to selected newline
        (
            Numbered,
            "brown\nfox jumps over lazy dog",
            5,
            6,
            "1. brown\n2. fox jumps over lazy dog",
            8,
            12,
        ),
        // should add ordered list
        (
            Numbered,
            "brown\nfox jumps over lazy dog",
            0,
            10,
            "1. brown\n2. fox jumps over lazy dog",
            3,
            16,
        ),
        // should remove ordered list
        (
            Numbered,
            "0. brown\n1. fox jumps over lazy dog",
            0,
            0,
            "brown\n1. fox jumps over lazy dog",
            0,
            0,
        ),
        // should remove ordered list
        (
            Numbered,
            "0. brown\n1. fox jumps over lazy dog",
            0,
            13,
            "brown\nfox jumps over lazy dog",
            0,
            7,
        ),
        // should apply unordered list
        (
            Bulleted,
            "brown fox jumps over lazy dog",
            0,
            0,
            "- brown fox jumps over lazy dog",
            2,
            2,
        ),
        // should remove markdown, and not remove text similar to markdown signs from the string content
        (
            Bulleted,
            "- brown fox - jumps - over lazy dog",
            0,
            0,
            "brown fox - jumps - over lazy dog",
            0,
            0,
        ),
        // should remove markdown, and not remove text similar to markdown signs from the string content
        (
            Bulleted,
            "- brown fox - jumps - over lazy dog",
            0,
            0,
            "brown fox - jumps - over lazy dog",
            0,
            0,
        ),
        // heading markdown: should apply header
        (
            Heading,
            "brown fox jumps over lazy dog",
            0,
            10,
            "### brown fox jumps over lazy dog",
            4,
            14,
        ),
        // heading markdown: should remove header
        (
            Heading,
            "### brown fox jumps over lazy dog",
            9,
            14,
            "brown fox jumps over lazy dog",
            5,
            10,
        ),
        // heading markdown: should add multiline headings
        (
            Heading,
            "brown\nfox\njumps\nover lazy dog",
            8,
            15,
            "brown\n### fox\n### jumps\nover lazy dog",
            12,
            23,
        ),
        // heading markdown: should remove multiline headings
        (
            Heading,
            "brown\n### fox\n### jumps\nover lazy dog",
            12,
            23,
            "brown\nfox\njumps\nover lazy dog",
            8,
            15,
        ),
        // heading markdown: should remove multiline headings (selection includes first line)
        (
            Heading,
            "### brown\n### fox\n### jumps\nover lazy dog",
            1,
            23,
            "brown\nfox\njumps\nover lazy dog",
            0,
            11,
        ),
        // heading markdown: should add multiline headings (selection starts with new line)
        (
            Heading,
            "brown\nfox\njumps\nover lazy dog",
            5,
            14,
            "### brown\n### fox\n### jumps\nover lazy dog",
            9,
            26,
        ),
        // heading markdown: should apply quote
        (
            Quote,
            "brown fox jumps over lazy dog",
            0,
            0,
            "> brown fox jumps over lazy dog",
            2,
            2,
        ),
        // heading markdown: should apply quote
        (
            Quote,
            "brown fox jumps over lazy dog",
            0,
            10,
            "> brown fox jumps over lazy dog",
            2,
            12,
        ),
        // heading markdown: should remove quote
        (
            Quote,
            "> brown fox jumps over lazy dog",
            9,
            14,
            "brown fox jumps over lazy dog",
            7,
            12,
        ),
        // applyMarkdown returns correct markdown for bold hotkey
        (
            Bold,
            "Jalebi Fafda & Sambharo",
            7,
            12,
            "Jalebi **Fafda** & Sambharo",
            9,
            14,
        ),
        // applyMarkdown returns correct markdown for undo bold
        (
            Bold,
            "Jalebi **Fafda** & Sambharo",
            9,
            14,
            "Jalebi Fafda & Sambharo",
            7,
            12,
        ),
        // applyMarkdown returns correct markdown for italic hotkey
        (
            Italic,
            "Jalebi Fafda & Sambharo",
            7,
            12,
            "Jalebi *Fafda* & Sambharo",
            8,
            13,
        ),
        // applyMarkdown returns correct markdown for undo italic
        (
            Italic,
            "Jalebi *Fafda* & Sambharo",
            8,
            13,
            "Jalebi Fafda & Sambharo",
            7,
            12,
        ),
        // applyMarkdown returns correct markdown for bold hotkey and empty
        (
            Bold,
            "Jalebi Fafda & Sambharo",
            7,
            7,
            "Jalebi ****Fafda & Sambharo",
            9,
            9,
        ),
        // applyMarkdown returns correct markdown for italic hotkey and empty
        (
            Italic,
            "Jalebi Fafda & Sambharo",
            7,
            7,
            "Jalebi **Fafda & Sambharo",
            8,
            8,
        ),
        // applyMarkdown returns correct markdown for italic with bold
        (
            Italic,
            "Jalebi **Fafda** & Sambharo",
            9,
            14,
            "Jalebi ***Fafda*** & Sambharo",
            10,
            15,
        ),
        // applyMarkdown returns correct markdown for bold with italic
        (
            Bold,
            "Jalebi *Fafda* & Sambharo",
            8,
            13,
            "Jalebi ***Fafda*** & Sambharo",
            10,
            15,
        ),
        // applyMarkdown returns correct markdown for bold with italic+bold
        (
            Bold,
            "Jalebi ***Fafda*** & Sambharo",
            10,
            15,
            "Jalebi *Fafda* & Sambharo",
            8,
            13,
        ),
        // applyMarkdown returns correct markdown for italic with italic+bold
        (
            Italic,
            "Jalebi ***Fafda*** & Sambharo",
            10,
            15,
            "Jalebi **Fafda** & Sambharo",
            9,
            14,
        ),
        // should apply inline code markdown to the selection
        (
            Code,
            "Jalebi Fafda & Sambharo",
            7,
            12,
            "Jalebi `Fafda` & Sambharo",
            8,
            13,
        ),
        // should remove inline code markdown to the selection
        (
            Code,
            "Jalebi `Fafda` & Sambharo",
            8,
            13,
            "Jalebi Fafda & Sambharo",
            7,
            12,
        ),
        // should apply code block markdown to the full message (multi-lines)
        (
            Code,
            "Jalebi\nFafda\nSambharo",
            0,
            21,
            "```\nJalebi\nFafda\nSambharo\n```",
            4,
            25,
        ),
        // should remove code block markdown to the full message
        (
            Code,
            "```\nJalebi\nFafda\nSambharo\n```",
            4,
            25,
            "Jalebi\nFafda\nSambharo",
            0,
            21,
        ),
        // should apply code block markdown to the sub-message (multi-lines)
        (
            Code,
            "Jalebi\nFafda\nSambharo",
            4,
            10,
            "Jale```\nbi\nFaf\n```da\nSambharo",
            8,
            14,
        ),
        // should remove code block markdown to the sub-message
        (
            Code,
            "Jale```\nbi\nFaf\n```da\nSambharo",
            8,
            14,
            "Jalebi\nFafda\nSambharo",
            4,
            10,
        ),
    ];
    for (mode, text, start, end, expected, expected_start, expected_end) in cases {
        let formatted = apply(mode, text, start, end);
        assert_eq!(
            (formatted.text.as_str(), formatted.start, formatted.end),
            (expected, expected_start, expected_end),
            "{mode:?} on {text:?} at {start}..{end}"
        );
    }
}

#[test]
fn a_link_takes_the_selection_or_the_word_and_selects_the_placeholder() {
    let link = |text: &str, start, end| {
        let formatted = apply(MarkdownMode::Link, text, start, end);
        let selected = formatted.text[formatted.start..formatted.end].to_owned();
        (formatted.text, selected)
    };
    assert_eq!(link("", 0, 0), ("[](url)".to_owned(), String::new()));
    assert_eq!(
        link("see docs", 4, 8),
        ("see [docs](url)".to_owned(), "url".to_owned())
    );
    // at the end of the text, after a word: an empty link after it
    assert_eq!(link("see", 3, 3), ("see [](url)".to_owned(), String::new()));
    // in a word: around it
    assert_eq!(link("see docs now", 6, 6).0, "see [docs](url) now");
    // again: taken away
    let added = apply(MarkdownMode::Link, "see docs", 4, 8);
    let back = apply(MarkdownMode::Link, &added.text, 5, 9);
    assert_eq!(back.text, "see docs");
}

#[test]
fn a_selection_starting_with_a_line_break_keeps_the_text_before_it_once() {
    // MatterLite: the webapp repeats the earlier lines here
    let formatted = apply(MarkdownMode::Quote, "one\ntwo\nthree", 7, 13);
    assert_eq!(formatted.text, "one\n> two\n> three");
}

#[test]
fn offsets_stay_on_characters_of_any_width() {
    let text = "héllo wörld";
    let formatted = apply(MarkdownMode::Bold, text, 7, text.len());
    assert_eq!(formatted.text, "héllo **wörld**");
    assert_eq!(&formatted.text[formatted.start..formatted.end], "wörld");
    // a numbered list of more lines than the webapp's three bytes a number count for
    let lines = (1..=12)
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let formatted = apply(MarkdownMode::Numbered, &lines, 0, lines.len());
    assert!(formatted.text.starts_with("1. 1\n2. 2"));
    assert!(formatted.text.ends_with("12. 12"));
    assert!(formatted.end <= formatted.text.len());
}
